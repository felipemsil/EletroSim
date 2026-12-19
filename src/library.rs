//! Definição declarativa de componentes (arquivos JSON da biblioteca) e o registro de peças.
//!
//! O formato está documentado em `docs/FORMATO_COMPONENTE.md`. Resumo:
//! - `id`, `name`, `category`, `prefix` (ex.: "R", "D", "U")
//! - `parameters`: parâmetros editáveis (valores com prefixo: "4k7", "10u")
//! - `pins`: pontos de conexão (coordenadas locais, múltiplos de 10)
//! - `symbol`: primitivas de desenho (line, polyline, rect, circle, arc, polygon, text)
//! - `model`: elementos primitivos do simulador + nós internos (ou ground/net_label)
//! - `display` / `interactive`: comportamento visual durante a simulação
//! - `tests`: bancadas de teste automáticas (validam o modelo contra o datasheet)
//!
//! Locais pesquisados (nesta ordem; ids repetidos sobrescrevem os anteriores):
//! 1. biblioteca embutida no programa;
//! 2. `~/.eletrosim/components/**.json` (biblioteca do usuário);
//! 3. pastas extras em `ELETROSIM_LIBRARY_PATH` (separadas por `;` no Windows e `:` nos demais).

use crate::expr::{Values, evaluate, referenced_names};
use crate::mcu::CORES;
use crate::sim::elements::node_count;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/biblioteca.rs"));

pub const GRID: i32 = 10;
pub const LITERAL_KEYS: [&str; 3] = ["type", "core", "func"];
pub const SHAPE_KINDS: [&str; 7] = [
    "line", "polyline", "rect", "circle", "arc", "polygon", "text",
];
pub const DISPLAY_KINDS: [&str; 10] = [
    "led_matrix",
    "value",
    "glow",
    "scope",
    "probe",
    "motor",
    "mcu_status",
    "terminal",
    "lcd",
    "servo",
];
pub const INTERACTIVE_KINDS: [&str; 4] = ["toggle", "momentary", "adjust", "keypad"];

#[derive(Clone, Debug)]
pub struct Parameter {
    pub name: String,
    pub label: String,
    pub default: String,
    pub unit: String,
    pub kind: String,
    pub options: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub show: bool,
    pub description: String,
}

#[derive(Clone, Debug)]
pub struct Pin {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub label: String,
    pub optional: bool,
}

#[derive(Clone, Debug)]
pub struct ComponentDef {
    pub id: String,
    pub name: String,
    pub category: String,
    pub prefix: String,
    pub parameters: Vec<Parameter>,
    pub pins: Vec<Pin>,
    pub symbol: Vec<Value>,
    pub model: Map<String, Value>,
    pub description: String,
    pub keywords: Vec<String>,
    pub datasheet: String,
    pub display: Vec<Value>,
    pub interactive: Option<Map<String, Value>>,
    pub tests: Vec<Value>,
    pub source: String,
    pub raw: Value,
}

/// Converte um valor JSON no texto equivalente ao `str()` do Python (padrões de parâmetros).
pub fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => String::new(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

impl ComponentDef {
    pub fn pin(&self, name: &str) -> Option<&Pin> {
        self.pins.iter().find(|p| p.name == name)
    }

    pub fn param(&self, name: &str) -> Option<&Parameter> {
        self.parameters.iter().find(|p| p.name == name)
    }

    pub fn default_params(&self) -> BTreeMap<String, String> {
        self.parameters
            .iter()
            .map(|p| (p.name.clone(), p.default.clone()))
            .collect()
    }

    pub fn is_ground(&self) -> bool {
        self.model.get("ground").is_some_and(truthy)
    }

    pub fn net_label_param(&self) -> Option<&str> {
        self.model.get("net_label").and_then(Value::as_str)
    }

    pub fn model_elements(&self) -> &[Value] {
        self.model
            .get("elements")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn internal_nodes(&self) -> Vec<String> {
        self.model
            .get("internal_nodes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn merged(&self, values: &BTreeMap<String, String>) -> Vec<(String, String)> {
        self.parameters
            .iter()
            .map(|p| {
                (
                    p.name.clone(),
                    values
                        .get(&p.name)
                        .cloned()
                        .unwrap_or_else(|| p.default.clone()),
                )
            })
            .collect()
    }

    /// Avalia os parâmetros numéricos (com padrões) de uma instância.
    pub fn numeric_params(&self, values: &BTreeMap<String, String>) -> Result<Values, String> {
        let mut out = Values::new();
        for (p, (_, v)) in self.parameters.iter().zip(self.merged(values)) {
            match p.kind.as_str() {
                "number" => {
                    let x = evaluate(&v, &out).map_err(|e| format!("{}: {e}", p.name))?;
                    out.insert(p.name.clone(), x);
                }
                "bool" => {
                    let on = matches!(
                        v.to_lowercase().as_str(),
                        "1" | "true" | "sim" | "yes" | "1.0"
                    );
                    out.insert(p.name.clone(), if on { 1.0 } else { 0.0 });
                }
                "choice" => {
                    if let Ok(x) = evaluate(&v, &out) {
                        out.insert(p.name.clone(), x);
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    pub fn text_params(&self, values: &BTreeMap<String, String>) -> HashMap<String, String> {
        self.merged(values).into_iter().collect()
    }

    /// Caixa (x, y, largura, altura) do símbolo em coordenadas locais.
    pub fn bbox(&self) -> (f32, f32, f32, f32) {
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for s in &self.symbol {
            for (x, y) in shape_points(s) {
                xs.push(x);
                ys.push(y);
            }
        }
        for p in &self.pins {
            xs.push(p.x as f32);
            ys.push(p.y as f32);
        }
        if xs.is_empty() {
            return (-10.0, -10.0, 20.0, 20.0);
        }
        let (x0, x1) = (
            xs.iter().cloned().fold(f32::MAX, f32::min),
            xs.iter().cloned().fold(f32::MIN, f32::max),
        );
        let (y0, y1) = (
            ys.iter().cloned().fold(f32::MAX, f32::min),
            ys.iter().cloned().fold(f32::MIN, f32::max),
        );
        (x0, y0, x1 - x0, y1 - y0)
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn f(v: &Value) -> f32 {
    v.as_f64().unwrap_or(0.0) as f32
}

fn nums(v: Option<&Value>) -> Vec<f32> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(f).collect())
        .unwrap_or_default()
}

fn points(v: Option<&Value>) -> Vec<(f32, f32)> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    p.as_array()
                        .filter(|p| p.len() >= 2)
                        .map(|p| (f(&p[0]), f(&p[1])))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn shape_points(s: &Value) -> Vec<(f32, f32)> {
    if let Some(l) = s.get("line") {
        let n = nums(Some(l));
        if n.len() >= 4 {
            return vec![(n[0], n[1]), (n[2], n[3])];
        }
    }
    if s.get("polyline").is_some() {
        return points(s.get("polyline"));
    }
    if s.get("polygon").is_some() {
        return points(s.get("polygon"));
    }
    if let Some(r) = s.get("rect") {
        let n = nums(Some(r));
        if n.len() >= 4 {
            return vec![(n[0], n[1]), (n[0] + n[2], n[1] + n[3])];
        }
    }
    for k in ["circle", "arc"] {
        if let Some(c) = s.get(k) {
            let n = nums(Some(c));
            if n.len() >= 3 {
                return vec![(n[0] - n[2], n[1] - n[2]), (n[0] + n[2], n[1] + n[2])];
            }
        }
    }
    if s.get("text").is_some() {
        return vec![(
            s.get("x").map(f).unwrap_or(0.0),
            s.get("y").map(f).unwrap_or(0.0),
        )];
    }
    Vec::new()
}

// ------------------------------------------------------------------------ carga
pub fn load_definition(path: &Path) -> Result<ComponentDef, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let text = std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
    let data: Value =
        serde_json::from_str(&text).map_err(|e| format!("{name}: JSON inválido: {e}"))?;
    parse_definition(data, &path.display().to_string())
}

fn s(v: Option<&Value>, default: &str) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => default.to_string(),
        Some(other) => value_text(other),
    }
}

fn opt_num(v: Option<&Value>) -> Result<Option<f64>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_f64()),
        Some(other) => evaluate(&value_text(other), &Values::new()).map(Some),
    }
}

pub fn parse_definition(data: Value, source: &str) -> Result<ComponentDef, String> {
    let id = data
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("?")
        .to_string();
    let where_ = if source.is_empty() {
        id.clone()
    } else {
        source.to_string()
    };
    let missing = |what: &str| format!("{where_}: campo obrigatório ausente ou inválido: {what}");
    let obj = data.as_object().ok_or_else(|| missing("objeto"))?;
    let mut params = Vec::new();
    for p in obj
        .get("parameters")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let name = p
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| missing("parameters[].name"))?
            .to_string();
        params.push(Parameter {
            label: s(p.get("label"), &name),
            default: s(p.get("default"), ""),
            unit: s(p.get("unit"), ""),
            kind: s(p.get("type"), "number"),
            options: p
                .get("options")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(value_text).collect())
                .unwrap_or_default(),
            min: opt_num(p.get("min")).map_err(|e| format!("{where_}: {e}"))?,
            max: opt_num(p.get("max")).map_err(|e| format!("{where_}: {e}"))?,
            show: p.get("show").is_some_and(truthy),
            description: s(p.get("description"), ""),
            name,
        });
    }
    let mut pins = Vec::new();
    for p in obj
        .get("pins")
        .and_then(Value::as_array)
        .ok_or_else(|| missing("pins"))?
    {
        let name = p
            .get("name")
            .map(value_text)
            .ok_or_else(|| missing("pins[].name"))?;
        let coord = |k: &str| -> Result<i32, String> {
            p.get(k)
                .and_then(Value::as_f64)
                .map(|v| v as i32)
                .ok_or_else(|| missing(&format!("pins[].{k}")))
        };
        pins.push(Pin {
            x: coord("x")?,
            y: coord("y")?,
            label: s(p.get("label"), ""),
            optional: p.get("optional").is_some_and(truthy),
            name,
        });
    }
    let arr = |k: &str| {
        obj.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let d = ComponentDef {
        id: obj
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| missing("id"))?
            .to_string(),
        name: obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| missing("name"))?
            .to_string(),
        category: s(obj.get("category"), "Diversos"),
        prefix: s(obj.get("prefix"), "U"),
        parameters: params,
        pins,
        symbol: arr("symbol"),
        model: obj
            .get("model")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        description: s(obj.get("description"), ""),
        keywords: arr("keywords").iter().map(value_text).collect(),
        datasheet: s(obj.get("datasheet"), ""),
        display: arr("display"),
        interactive: obj.get("interactive").and_then(Value::as_object).cloned(),
        tests: arr("tests"),
        source: source.to_string(),
        raw: data.clone(),
    };
    let errors = validate_definition(&d);
    if !errors.is_empty() {
        return Err(format!("{where_}:\n  - {}", errors.join("\n  - ")));
    }
    Ok(d)
}

fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
        && id.chars().any(|c| c.is_alphanumeric())
}

/// Retorna a lista de problemas encontrados (vazia = válido).
pub fn validate_definition(d: &ComponentDef) -> Vec<String> {
    let mut errs = Vec::new();
    if !id_ok(&d.id) {
        errs.push(format!(
            "id inválido {:?} (use letras, números, _ ou -)",
            d.id
        ));
    }
    let names: Vec<&str> = d.pins.iter().map(|p| p.name.as_str()).collect();
    if names.is_empty() {
        errs.push("componente sem pinos".into());
    }
    let mut uniq = names.clone();
    uniq.sort();
    uniq.dedup();
    if uniq.len() != names.len() {
        errs.push("nomes de pinos duplicados".into());
    }
    for p in &d.pins {
        if p.x % GRID != 0 || p.y % GRID != 0 {
            errs.push(format!(
                "pino {} fora da grade de {GRID} ({},{})",
                p.name, p.x, p.y
            ));
        }
    }
    let pnames: Vec<&str> = d.parameters.iter().map(|p| p.name.as_str()).collect();
    let mut pu = pnames.clone();
    pu.sort();
    pu.dedup();
    if pu.len() != pnames.len() {
        errs.push("nomes de parâmetros duplicados".into());
    }
    for p in &d.parameters {
        if !["number", "choice", "text", "bool", "file"].contains(&p.kind.as_str()) {
            errs.push(format!(
                "parâmetro {}: tipo {:?} desconhecido",
                p.name, p.kind
            ));
        }
        if p.kind == "choice" && !p.options.contains(&p.default) {
            errs.push(format!(
                "parâmetro {}: padrão {:?} não está em options",
                p.name, p.default
            ));
        }
    }
    let empty = BTreeMap::new();
    let numeric = match d.numeric_params(&empty) {
        Ok(n) => n,
        Err(e) => {
            errs.push(format!("valor padrão inválido: {e}"));
            Values::new()
        }
    };
    for sh in &d.symbol {
        let n = SHAPE_KINDS.iter().filter(|k| sh.get(**k).is_some()).count();
        if n != 1 {
            errs.push(format!("forma de símbolo inválida: {sh}"));
        }
    }
    let m = &d.model;
    if d.is_ground() || m.get("net_label").is_some_and(truthy) {
        if let Some(nl) = d.net_label_param() {
            if !pnames.contains(&nl) {
                errs.push(format!(
                    "net_label aponta para parâmetro inexistente {nl:?}"
                ));
            }
        }
    } else {
        let internal = d.internal_nodes();
        if internal.iter().any(|n| names.contains(&n.as_str())) {
            errs.push("nó interno com o mesmo nome de um pino".into());
        }
        let text = d.text_params(&empty);
        let mut enames = Vec::new();
        for e in d.model_elements() {
            let kind = e.get("kind").and_then(Value::as_str).unwrap_or("");
            let ename = e
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            enames.push(ename.clone());
            let Some(need) = node_count(kind) else {
                errs.push(format!("elemento {ename}: tipo {kind:?} desconhecido"));
                continue;
            };
            let nodes: Vec<String> = e
                .get("nodes")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(value_text).collect())
                .unwrap_or_default();
            match need {
                None if kind == "LOGIC" => {
                    if nodes.len() < 2 {
                        errs.push(format!(
                            "elemento {ename}: LOGIC precisa de entradas e saídas"
                        ));
                    }
                }
                None => {
                    let core = e
                        .get("params")
                        .and_then(|p| p.get("core"))
                        .map(value_text)
                        .unwrap_or_default()
                        .to_lowercase();
                    if !CORES.contains(&core.as_str()) {
                        errs.push(format!("elemento {ename}: microcontrolador desconhecido"));
                    } else {
                        let core_pins = crate::mcu::core_pins(&core).unwrap_or_default();
                        // cada nó é o pino do núcleo de mesmo nome ou um nó interno da placa
                        if nodes.len() != core_pins.len()
                            || nodes
                                .iter()
                                .zip(&core_pins)
                                .any(|(n, p)| n != p && !internal.contains(n))
                        {
                            errs.push(format!(
                                "elemento {ename}: os nós precisam ser os pinos {}",
                                core_pins.join(", ")
                            ));
                        }
                    }
                }
                Some(n) if nodes.len() != n => {
                    errs.push(format!("elemento {ename}: {kind} precisa de {n} nós"))
                }
                _ => {}
            }
            for n in &nodes {
                if n != "0" && !names.contains(&n.as_str()) && !internal.contains(n) {
                    errs.push(format!(
                        "elemento {ename}: nó {n:?} não é pino nem nó interno"
                    ));
                }
            }
            if let Err(err) =
                eval_model_params(e.get("params").unwrap_or(&Value::Null), &numeric, &text)
            {
                errs.push(format!("elemento {ename}: {err}"));
            }
        }
        let mut eu = enames.clone();
        eu.sort();
        eu.dedup();
        if enames.iter().any(String::is_empty) || eu.len() != enames.len() {
            errs.push("elementos do modelo precisam de 'name' único e não vazio".into());
        }
        if d.model_elements().is_empty() {
            errs.push("modelo sem elementos (use 'ground' ou 'net_label' para terminais)".into());
        }
    }
    for disp in &d.display {
        let t = disp.get("type").and_then(Value::as_str).unwrap_or("");
        if !DISPLAY_KINDS.contains(&t) {
            errs.push(format!("display com tipo desconhecido: {t:?}"));
        }
    }
    if let Some(i) = &d.interactive {
        let t = i.get("type").and_then(Value::as_str).unwrap_or("");
        if !INTERACTIVE_KINDS.contains(&t) {
            errs.push(format!("interactive.type desconhecido: {t:?}"));
        }
        if t == "keypad" {
            let keys = i
                .get("keys")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if keys.is_empty() {
                errs.push("interactive keypad precisa de keys".into());
            }
            for k in keys {
                let p = k.get("param").and_then(Value::as_str).unwrap_or("");
                if !pnames.contains(&p) {
                    errs.push(format!("tecla com parâmetro inexistente: {p:?}"));
                }
            }
        } else {
            let p = i.get("param").and_then(Value::as_str).unwrap_or("");
            if !pnames.contains(&p) {
                errs.push("interactive.param precisa ser um parâmetro existente".into());
            }
        }
    }
    errs
}

fn literal(v: &Value, text: &HashMap<String, String>) -> Value {
    if let Value::String(s) = v {
        if s.len() >= 2 && s.starts_with('{') && s.ends_with('}') {
            if let Some(t) = text.get(&s[1..s.len() - 1]) {
                return Value::String(t.clone());
            }
        }
    }
    v.clone()
}

fn num_value(x: f64) -> Value {
    serde_json::Number::from_f64(x)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

/// Avalia recursivamente os parâmetros de um elemento do modelo.
pub fn eval_model_params(
    params: &Value,
    numeric: &Values,
    text: &HashMap<String, String>,
) -> Result<Value, String> {
    Ok(match params {
        Value::Null => Value::Object(Map::new()),
        Value::Object(o) => {
            let mut out = Map::new();
            for (k, v) in o {
                let nv = if LITERAL_KEYS.contains(&k.as_str()) {
                    literal(v, text)
                } else {
                    eval_model_params(v, numeric, text)?
                };
                out.insert(k.clone(), nv);
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|v| eval_model_params(v, numeric, text))
                .collect::<Result<_, _>>()?,
        ),
        Value::String(s) => {
            let missing: Vec<String> = referenced_names(s)
                .into_iter()
                .filter(|n| !numeric.contains_key(n))
                .collect();
            if !missing.is_empty() && !text.is_empty() {
                if let Some(m) = missing.iter().find(|m| !text.contains_key(*m)) {
                    return Err(format!("parâmetro desconhecido {{{m}}} em {s:?}"));
                }
                return Ok(literal(params, text));
            }
            num_value(evaluate(s, numeric)?)
        }
        Value::Number(n) => Value::Number(n.clone()),
        Value::Bool(b) => num_value(if *b { 1.0 } else { 0.0 }),
    })
}

// ------------------------------------------------------------------- registro
pub fn user_dir() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".eletrosim").join("components"))
}

pub fn library_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = user_dir().into_iter().collect();
    if let Some(extra) = std::env::var_os("ELETROSIM_LIBRARY_PATH") {
        dirs.extend(std::env::split_paths(&extra).filter(|p| !p.as_os_str().is_empty()));
    }
    dirs
}

fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            json_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "json") {
            out.push(p);
        }
    }
}

#[derive(Clone, Default)]
pub struct Library {
    pub dirs: Vec<PathBuf>,
    pub builtin: bool,
    pub parts: BTreeMap<String, ComponentDef>,
    pub errors: Vec<String>,
}

impl Library {
    /// Biblioteca embutida + pastas do usuário.
    pub fn load_default() -> Self {
        Self::with_dirs(true, library_dirs())
    }

    /// Só a biblioteca embutida (usado nos testes, para não depender da máquina).
    pub fn builtin_only() -> Self {
        Self::with_dirs(true, Vec::new())
    }

    pub fn with_dirs(builtin: bool, dirs: Vec<PathBuf>) -> Self {
        let mut lib = Library {
            dirs,
            builtin,
            ..Default::default()
        };
        lib.reload();
        lib
    }

    pub fn reload(&mut self) {
        self.parts.clear();
        self.errors.clear();
        if self.builtin {
            for (rel, text) in BUILTIN_PARTS {
                let parsed = serde_json::from_str::<Value>(text)
                    .map_err(|e| format!("{rel}: JSON inválido: {e}"))
                    .and_then(|v| parse_definition(v, &format!("biblioteca/{rel}")));
                match parsed {
                    Ok(cd) => {
                        self.parts.insert(cd.id.clone(), cd);
                    }
                    Err(e) => self.errors.push(e),
                }
            }
        }
        for d in self.dirs.clone() {
            let mut files = Vec::new();
            json_files(&d, &mut files);
            for f in files {
                match load_definition(&f) {
                    Ok(cd) => {
                        self.parts.insert(cd.id.clone(), cd);
                    }
                    Err(e) => self.errors.push(e),
                }
            }
        }
    }

    pub fn get(&self, id: &str) -> Result<&ComponentDef, String> {
        self.parts
            .get(id)
            .ok_or_else(|| format!("componente {id:?} não está na biblioteca"))
    }

    pub fn contains(&self, id: &str) -> bool {
        self.parts.contains_key(id)
    }

    pub fn categories(&self) -> BTreeMap<String, Vec<&ComponentDef>> {
        let mut cats: BTreeMap<String, Vec<&ComponentDef>> = BTreeMap::new();
        for cd in self.parts.values() {
            cats.entry(cd.category.clone()).or_default().push(cd);
        }
        for v in cats.values_mut() {
            v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        }
        cats
    }

    pub fn search(&self, text: &str) -> Vec<&ComponentDef> {
        let t = text.to_lowercase();
        let words: Vec<&str> = t.split_whitespace().collect();
        let mut out: Vec<&ComponentDef> = self
            .parts
            .values()
            .filter(|cd| {
                let hay = format!(
                    "{} {} {} {} {}",
                    cd.id,
                    cd.name,
                    cd.category,
                    cd.description,
                    cd.keywords.join(" ")
                )
                .to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect();
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biblioteca_embutida_carrega_sem_erros() {
        let lib = Library::builtin_only();
        assert!(lib.errors.is_empty(), "{:#?}", lib.errors);
        assert_eq!(lib.parts.len(), BUILTIN_PARTS.len());
        assert!(lib.contains("resistor") && lib.contains("pic18f4550") && lib.contains("lcd_16x2"));
        assert!(!lib.search("led").is_empty());
    }

    #[test]
    fn parametros_do_led() {
        let lib = Library::builtin_only();
        let led = lib.get("led").unwrap();
        let n = led.numeric_params(&BTreeMap::new()).unwrap();
        assert!((n["Inom"] - 0.02).abs() < 1e-12);
        let e = &led.model_elements()[0];
        let p = eval_model_params(&e["params"], &n, &led.text_params(&BTreeMap::new())).unwrap();
        assert!(p["IS"].as_f64().unwrap() > 0.0);
    }
}
