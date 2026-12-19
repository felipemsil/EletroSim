//! Verificação de regras elétricas (ERC) do esquemático.
use crate::library::{ComponentDef, Library};
use crate::netlist::{build_connectivity, build_netlist, on_segment};
use crate::schematic::{Point, Schematic};
use crate::sim::Simulator;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Info,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Error => "erro",
            Level::Warning => "aviso",
            Level::Info => "info",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Issue {
    pub level: Level,
    pub message: String,
    pub refs: Vec<String>,
    pub point: Option<Point>,
}

fn issue(
    level: Level,
    message: impl Into<String>,
    refs: Vec<String>,
    point: Option<Point>,
) -> Issue {
    Issue {
        level,
        message: message.into(),
        refs,
        point,
    }
}

pub fn is_mcu(cd: &ComponentDef) -> bool {
    cd.model_elements()
        .iter()
        .any(|e| e.get("kind").and_then(Value::as_str) == Some("MCU"))
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub fn check(sch: &Schematic, lib: &Library, simulate: bool) -> Vec<Issue> {
    let mut issues = Vec::new();
    let missing = sch.missing_parts(lib);
    for m in &missing {
        let refs = sch
            .instances
            .iter()
            .filter(|i| &i.part == m)
            .map(|i| i.ref_.clone())
            .collect();
        issues.push(issue(
            Level::Error,
            format!("Componente '{m}' não existe na biblioteca"),
            refs,
            None,
        ));
    }
    if !missing.is_empty() {
        return issues;
    }
    let mut seen = HashSet::new();
    let mut dup = BTreeSet::new();
    for i in &sch.instances {
        if !seen.insert(&i.ref_) {
            dup.insert(i.ref_.clone());
        }
    }
    if !dup.is_empty() {
        for r in dup {
            issues.push(issue(
                Level::Error,
                format!("Referência duplicada: {r}"),
                vec![r],
                None,
            ));
        }
        return issues;
    }
    let conn = match build_connectivity(sch, lib) {
        Ok(c) => c,
        Err(e) => {
            issues.push(issue(Level::Error, e, vec![], None));
            return issues;
        }
    };
    for w in &conn.warnings {
        issues.push(issue(Level::Warning, capitalize(w), vec![], None));
    }
    let def = |part: &str| lib.get(part).expect("peça verificada");
    let active = sch.instances.iter().any(|i| {
        let cd = def(&i.part);
        !(cd.is_ground() || cd.net_label_param().is_some())
    });
    if active && !conn.pin_net.values().any(|n| n == "0") {
        issues.push(issue(
            Level::Warning,
            "O circuito não tem terra (GND): coloque o símbolo de terra",
            vec![],
            None,
        ));
    }

    // pinos soltos
    let mut count: HashMap<&str, usize> = HashMap::new();
    for n in conn.pin_net.values() {
        *count.entry(n.as_str()).or_default() += 1;
    }
    let wired: HashSet<&str> = conn.wire_net.iter().flatten().map(String::as_str).collect();
    for inst in &sch.instances {
        let cd = def(&inst.part);
        if is_mcu(cd) {
            continue; // pinos sem uso de um microcontrolador são normais
        }
        let pos: HashMap<String, Point> = inst.pin_positions(cd).into_iter().collect();
        for p in &cd.pins {
            let n = conn.pin_net[&(inst.ref_.clone(), p.name.clone())].as_str();
            let alone = count[n] == 1;
            if p.optional && alone && !wired.contains(n) {
                continue;
            }
            if alone && !wired.contains(n) {
                let msg = if let Some(lp) = cd.net_label_param() {
                    let shown = inst
                        .params
                        .get(lp)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| inst.ref_.clone());
                    format!("Rótulo {shown} sem ligação")
                } else if cd.is_ground() {
                    format!("Terra {} sem ligação", inst.ref_)
                } else {
                    format!("Pino {} de {} não está ligado a nada", p.name, inst.ref_)
                };
                issues.push(issue(
                    Level::Warning,
                    msg,
                    vec![inst.ref_.clone()],
                    pos.get(&p.name).copied(),
                ));
            } else if alone
                && wired.contains(n)
                && cd.net_label_param().is_none()
                && !cd.is_ground()
            {
                issues.push(issue(
                    Level::Warning,
                    format!(
                        "Pino {} de {} ligado a um fio que não leva a nenhum outro componente",
                        p.name, inst.ref_
                    ),
                    vec![inst.ref_.clone()],
                    pos.get(&p.name).copied(),
                ));
            }
        }
    }

    // pontas de fio soltas
    let pins_at: HashSet<Point> = sch
        .instances
        .iter()
        .flat_map(|i| i.pin_positions(def(&i.part)).into_iter().map(|(_, p)| p))
        .collect();
    for (wi, w) in sch.wires.iter().enumerate() {
        let (Some(first), Some(last)) = (w.points.first(), w.points.last()) else {
            continue;
        };
        for end in [*first, *last] {
            if pins_at.contains(&end) {
                continue;
            }
            let touches = sch.wires.iter().enumerate().any(|(wj, other)| {
                wj != wi && other.segments().any(|(a, b)| on_segment(end, a, b))
            });
            if !touches {
                issues.push(issue(
                    Level::Warning,
                    "Fio com ponta solta",
                    vec![],
                    Some(end),
                ));
            }
        }
    }

    if simulate && active && !issues.iter().any(|i| i.level == Level::Error) {
        let result = build_netlist(sch, lib)
            .and_then(|net| Simulator::new(net.prims))
            .and_then(|mut sim| sim.operating_point(0.0).map(|_| ()).map_err(|e| e.0));
        if let Err(e) = result {
            issues.push(issue(
                Level::Error,
                format!("O circuito não tem solução DC: {e}"),
                vec![],
                None,
            ));
        }
    }
    if issues.is_empty() {
        issues.push(issue(
            Level::Info,
            "Nenhum problema encontrado",
            vec![],
            None,
        ));
    }
    issues
}
