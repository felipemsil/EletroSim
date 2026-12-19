//! Conectividade do esquemático e expansão em elementos primitivos do simulador.
use crate::library::{ComponentDef, Library, eval_model_params};
use crate::schematic::{Point, Schematic};
use crate::sim::Prim;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Key {
    Pin(String, String),
    Wire(usize),
    Label(String),
}

#[derive(Default)]
struct Uf {
    p: HashMap<Key, Key>,
    order: Vec<Key>,
}

impl Uf {
    fn find(&mut self, a: &Key) -> Key {
        if !self.p.contains_key(a) {
            self.p.insert(a.clone(), a.clone());
            self.order.push(a.clone());
        }
        let mut a = a.clone();
        loop {
            let parent = self.p[&a].clone();
            if parent == a {
                return a;
            }
            let grand = self.p[&parent].clone();
            self.p.insert(a.clone(), grand.clone());
            a = grand;
        }
    }

    fn union(&mut self, a: &Key, b: &Key) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.p.insert(rb, ra);
        }
    }
}

pub fn on_segment(p: Point, a: Point, b: Point) -> bool {
    let ((x, y), (x1, y1), (x2, y2)) = (p, a, b);
    if (x2 - x1) as i64 * (y - y1) as i64 - (y2 - y1) as i64 * (x - x1) as i64 != 0 {
        return false;
    }
    x1.min(x2) <= x && x <= x1.max(x2) && y1.min(y2) <= y && y <= y1.max(y2)
}

#[derive(Clone, Debug, Default)]
pub struct Connectivity {
    pub pin_net: BTreeMap<(String, String), String>,
    pub wire_net: Vec<Option<String>>,
    pub junctions: Vec<Point>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Netlist {
    pub prims: Vec<Prim>,
    pub pin_net: BTreeMap<(String, String), String>,
    pub wire_net: Vec<Option<String>>,
    pub nets: Vec<String>,
    pub instance_prims: BTreeMap<String, Vec<String>>,
    pub warnings: Vec<String>,
    pub junctions: Vec<Point>,
}

impl Netlist {
    pub fn net(&self, ref_: &str, pin: &str) -> Option<&str> {
        self.pin_net
            .get(&(ref_.to_string(), pin.to_string()))
            .map(String::as_str)
    }
}

/// Redes de cada pino e fio, junções e avisos.
pub fn build_connectivity(sch: &Schematic, lib: &Library) -> Result<Connectivity, String> {
    let mut uf = Uf::default();
    let mut pin_pos: Vec<((String, String), Point)> = Vec::new();
    let mut warnings = Vec::new();
    let mut seen = BTreeSet::new();
    let mut dup = BTreeSet::new();
    for i in &sch.instances {
        if !seen.insert(i.ref_.clone()) {
            dup.insert(i.ref_.clone());
        }
    }
    if !dup.is_empty() {
        return Err(format!(
            "referências duplicadas: {}",
            dup.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    for inst in &sch.instances {
        let cd = lib.get(&inst.part)?;
        for (name, pos) in inst.pin_positions(cd) {
            uf.find(&Key::Pin(inst.ref_.clone(), name.clone()));
            pin_pos.push(((inst.ref_.clone(), name), pos));
        }
        if cd.is_ground() {
            for p in &cd.pins {
                uf.union(
                    &Key::Label("0".into()),
                    &Key::Pin(inst.ref_.clone(), p.name.clone()),
                );
            }
        } else if let Some(lp) = cd.net_label_param() {
            let mut label = inst
                .params
                .get(lp)
                .filter(|s| !s.is_empty())
                .cloned()
                .or_else(|| cd.param(lp).map(|p| p.default.clone()))
                .unwrap_or_default()
                .trim()
                .to_string();
            if !label.is_empty() {
                if ["GND", "0", "TERRA"].contains(&label.to_uppercase().as_str()) {
                    label = "0".into();
                }
                for p in &cd.pins {
                    uf.union(
                        &Key::Label(label.clone()),
                        &Key::Pin(inst.ref_.clone(), p.name.clone()),
                    );
                }
            }
        }
    }

    // pontos de interesse: pinos e vértices de fios
    let mut point_keys: BTreeMap<Point, Vec<Key>> = BTreeMap::new();
    let mut point_order: Vec<Point> = Vec::new();
    let mut add_point = |pk: &mut BTreeMap<Point, Vec<Key>>, pt: Point, k: Key| {
        if !pk.contains_key(&pt) {
            point_order.push(pt);
        }
        pk.entry(pt).or_default().push(k);
    };
    for ((r, n), pos) in &pin_pos {
        add_point(&mut point_keys, *pos, Key::Pin(r.clone(), n.clone()));
    }
    for (wi, w) in sch.wires.iter().enumerate() {
        uf.find(&Key::Wire(wi));
        for pt in &w.points {
            add_point(&mut point_keys, *pt, Key::Wire(wi));
        }
    }
    for keys in point_keys.values() {
        for k in &keys[1..] {
            uf.union(&keys[0], k);
        }
    }
    // qualquer ponto sobre um segmento de fio se conecta a ele
    for (wi, w) in sch.wires.iter().enumerate() {
        if w.points.len() < 2 {
            continue;
        }
        let me = Key::Wire(wi);
        for (a, b) in w.segments() {
            for (pt, keys) in &point_keys {
                if on_segment(*pt, a, b) {
                    for k in keys {
                        if *k != me {
                            uf.union(&me, k);
                        }
                    }
                }
            }
        }
    }
    // junções (para desenhar o ponto): pontos com 3+ ligações
    let mut junctions = Vec::new();
    for (pt, keys) in &point_keys {
        let mut n = 0;
        for w in &sch.wires {
            for (a, b) in w.segments() {
                if on_segment(*pt, a, b) {
                    n += if *pt == a || *pt == b { 1 } else { 2 };
                }
            }
        }
        n += keys.iter().filter(|k| matches!(k, Key::Pin(..))).count();
        if n >= 3 {
            junctions.push(*pt);
        }
    }

    // nomes de rede
    let mut root_label: HashMap<Key, String> = HashMap::new();
    for key in uf.order.clone() {
        if let Key::Label(name) = &key {
            let r = uf.find(&key);
            match root_label.get(&r) {
                Some(existing) if existing != name => {
                    let mut names = vec![existing.clone(), name.clone()];
                    names.sort();
                    if names.iter().any(|n| n == "0") {
                        root_label.insert(r, "0".into());
                    }
                    warnings.push(format!(
                        "rótulos diferentes na mesma rede: {}",
                        names.join(", ")
                    ));
                }
                Some(_) => {}
                None => {
                    root_label.insert(r, name.clone());
                }
            }
        }
    }
    let mut groups: HashMap<Key, Point> = HashMap::new();
    for ((r, n), pos) in &pin_pos {
        let root = uf.find(&Key::Pin(r.clone(), n.clone()));
        groups
            .entry(root)
            .and_modify(|m| *m = (*m).min(*pos))
            .or_insert(*pos);
    }
    let mut auto: Vec<(Point, Key)> = groups
        .iter()
        .filter(|(r, _)| !root_label.contains_key(*r))
        .map(|(r, p)| (*p, r.clone()))
        .collect();
    auto.sort();
    let mut names = root_label.clone();
    for (n, (_, r)) in auto.into_iter().enumerate() {
        names.insert(r, format!("N{}", n + 1));
    }
    let mut pin_net = BTreeMap::new();
    for ((r, n), _) in &pin_pos {
        let root = uf.find(&Key::Pin(r.clone(), n.clone()));
        pin_net.insert((r.clone(), n.clone()), names[&root].clone());
    }
    let wire_net = (0..sch.wires.len())
        .map(|wi| names.get(&uf.find(&Key::Wire(wi))).cloned())
        .collect();
    Ok(Connectivity {
        pin_net,
        wire_net,
        junctions,
        warnings,
    })
}

pub fn build_netlist(sch: &Schematic, lib: &Library) -> Result<Netlist, String> {
    let conn = build_connectivity(sch, lib)?;
    let mut prims = Vec::new();
    let mut inst_prims = BTreeMap::new();
    for inst in &sch.instances {
        let cd = lib.get(&inst.part)?;
        if cd.is_ground() || cd.net_label_param().is_some() {
            continue;
        }
        let pin_nets: HashMap<String, String> = cd
            .pins
            .iter()
            .map(|p| {
                (
                    p.name.clone(),
                    conn.pin_net[&(inst.ref_.clone(), p.name.clone())].clone(),
                )
            })
            .collect();
        let mut prims_i = expand_instance(cd, &inst.ref_, &inst.params, &pin_nets)?;
        resolve_firmware(&mut prims_i, sch.base_dir.as_deref());
        inst_prims.insert(
            inst.ref_.clone(),
            prims_i.iter().map(|p| p.name.clone()).collect(),
        );
        prims.extend(prims_i);
    }
    let nets: Vec<String> = conn
        .pin_net
        .values()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut warnings = conn.warnings;
    if !prims.is_empty() && !nets.iter().any(|n| n == "0") {
        warnings.push("o circuito não tem terra (GND); a referência será arbitrária".into());
    }
    Ok(Netlist {
        prims,
        pin_net: conn.pin_net,
        wire_net: conn.wire_net,
        nets,
        instance_prims: inst_prims,
        warnings,
        junctions: conn.junctions,
    })
}

/// Firmware com caminho relativo: relativo à pasta do projeto.
pub fn resolve_firmware(prims: &mut [Prim], base_dir: Option<&Path>) {
    for p in prims {
        if let Some(Value::String(fw)) = p.params.get("firmware") {
            if !fw.trim().is_empty()
                && !Path::new(fw).is_absolute()
                && !fw.starts_with('/')
                && !fw.starts_with('\\')
            {
                let base = base_dir
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
                let full = crate::schematic::absolute(&base.join(fw.replace('\\', "/")));
                p.params
                    .insert("firmware".into(), Value::String(full.display().to_string()));
            }
        }
    }
}

pub fn expand_instance(
    cd: &ComponentDef,
    ref_: &str,
    params: &BTreeMap<String, String>,
    pin_nets: &HashMap<String, String>,
) -> Result<Vec<Prim>, String> {
    let numeric = cd
        .numeric_params(params)
        .map_err(|e| format!("{ref_}: {e}"))?;
    let text = cd.text_params(params);
    let mut out = Vec::new();
    for e in cd.model_elements() {
        let nodes = e
            .get("nodes")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(crate::library::value_text).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|n| {
                if n == "0" {
                    "0".to_string()
                } else if let Some(net) = pin_nets.get(&n) {
                    net.clone()
                } else {
                    format!("{ref_}.{n}")
                }
            })
            .collect();
        let p = eval_model_params(e.get("params").unwrap_or(&Value::Null), &numeric, &text)
            .map_err(|err| format!("{ref_}: {err}"))?;
        out.push(Prim {
            kind: e
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            name: format!(
                "{ref_}.{}",
                e.get("name").and_then(Value::as_str).unwrap_or("")
            ),
            nodes,
            params: p.as_object().cloned().unwrap_or_default(),
        });
    }
    Ok(out)
}
