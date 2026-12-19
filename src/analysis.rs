//! Análises não interativas sobre um esquemático (usadas pela interface, linha de comando e testes).
use crate::library::Library;
use crate::netlist::{Netlist, build_netlist};
use crate::schematic::Schematic;
use crate::sim::elements::Method;
use crate::sim::{OperatingPoint, Simulator, TransientResult};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub struct OpReport {
    pub net: Netlist,
    pub op: OperatingPoint,
}

impl OpReport {
    pub fn rows_voltages(&self) -> Vec<(String, f64)> {
        let mut rows: Vec<(String, f64)> = self
            .op
            .voltages
            .iter()
            .filter(|(n, _)| !n.contains('.'))
            .map(|(n, v)| (n.clone(), *v))
            .collect();
        rows.sort_by(|a, b| {
            (a.0.starts_with('N'), natural_key(&a.0))
                .cmp(&(b.0.starts_with('N'), natural_key(&b.0)))
        });
        rows
    }

    pub fn rows_currents(&self) -> Vec<(String, f64)> {
        let mut rows: Vec<(String, f64)> = self
            .op
            .currents
            .iter()
            .map(|(n, v)| (n.clone(), *v))
            .collect();
        rows.sort_by(|a, b| natural_key(&a.0).cmp(&natural_key(&b.0)));
        rows
    }
}

/// Ordena "N2" antes de "N10".
pub fn natural_key(s: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut digits = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                out.push((std::mem::take(&mut text), digits.parse().unwrap_or(0)));
                digits.clear();
            }
            text.push(c);
        }
    }
    out.push((text, digits.parse().unwrap_or(0)));
    out
}

pub fn run_op(sch: &Schematic, lib: &Library) -> Result<OpReport, String> {
    let net = build_netlist(sch, lib)?;
    let mut sim = Simulator::new(net.prims.clone())?;
    let op = sim.operating_point(0.0).map_err(|e| e.0)?;
    Ok(OpReport { net, op })
}

pub struct TranReport {
    pub net: Netlist,
    pub result: TransientResult,
    pub traces: Vec<(String, Vec<f64>)>,
}

impl TranReport {
    pub fn t(&self) -> &[f64] {
        &self.result.t
    }

    pub fn to_csv(&self) -> String {
        let mut s = String::from("t");
        for (n, _) in &self.traces {
            s += &format!(",{n}");
        }
        s.push('\n');
        for (i, t) in self.result.t.iter().enumerate() {
            s += &format!("{t:.9e}");
            for (_, y) in &self.traces {
                s += &format!(",{:.9e}", y[i]);
            }
            s.push('\n');
        }
        s
    }
}

/// Nome do traço → rede, para pontas de prova e canais de osciloscópio.
pub fn probe_nets(sch: &Schematic, lib: &Library, net: &Netlist) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut count: HashMap<&str, usize> = HashMap::new();
    for n in net.pin_net.values() {
        *count.entry(n.as_str()).or_default() += 1;
    }
    let mut put = |k: String, v: String| {
        if let Some(e) = out.iter_mut().find(|(n, _)| *n == k) {
            e.1 = v;
        } else {
            out.push((k, v));
        }
    };
    for inst in &sch.instances {
        let Ok(cd) = lib.get(&inst.part) else {
            continue;
        };
        for d in &cd.display {
            match d.get("type").and_then(Value::as_str) {
                Some("probe") => {
                    let pin = d.get("pin").and_then(Value::as_str).unwrap_or("");
                    if let Some(n) = net.net(&inst.ref_, pin) {
                        if count.get(n).copied().unwrap_or(0) > 1 {
                            let lp = d.get("label_param").and_then(Value::as_str).unwrap_or("");
                            let label = inst
                                .params
                                .get(lp)
                                .filter(|s| !s.is_empty())
                                .cloned()
                                .unwrap_or_else(|| inst.ref_.clone());
                            put(label, n.to_string());
                        }
                    }
                }
                Some("scope") => {
                    for c in d
                        .get("channels")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                    {
                        let c = c.as_str().unwrap_or("");
                        if let Some(n) = net.net(&inst.ref_, c) {
                            if n != "0" && count.get(n).copied().unwrap_or(0) > 1 {
                                put(format!("{}.{c}", inst.ref_), n.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

pub fn run_transient(
    sch: &Schematic,
    lib: &Library,
    tstop: f64,
    step: Option<f64>,
    uic: bool,
) -> Result<TranReport, String> {
    let net = build_netlist(sch, lib)?;
    let mut sim = Simulator::new(net.prims.clone())?;
    let result = sim
        .transient(tstop, step, Method::Trap, uic)
        .map_err(|e| e.0)?;
    let mut names = probe_nets(sch, lib, &net);
    if names.is_empty() {
        let named: Vec<&String> = net
            .nets
            .iter()
            .filter(|n| *n != "0" && !n.starts_with('N'))
            .collect();
        let pick: Vec<&String> = if named.is_empty() {
            net.nets.iter().filter(|n| *n != "0").collect()
        } else {
            named
        };
        names = pick.into_iter().map(|n| (n.clone(), n.clone())).collect();
    }
    let traces = names
        .into_iter()
        .filter_map(|(k, n)| result.v(&n).map(|y| (k, y)))
        .collect();
    Ok(TranReport {
        net,
        result,
        traces,
    })
}

/// Lista de materiais simples: peças agrupadas por tipo e valor.
pub fn bom(sch: &Schematic, lib: &Library) -> Vec<(String, String, Vec<String>)> {
    let mut groups: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for inst in &sch.instances {
        let Ok(cd) = lib.get(&inst.part) else {
            continue;
        };
        if cd.is_ground() || cd.net_label_param().is_some() || cd.category == "Instrumentos" {
            continue;
        }
        let value = cd
            .parameters
            .iter()
            .filter(|p| p.show)
            .map(|p| {
                let v = inst
                    .params
                    .get(&p.name)
                    .cloned()
                    .unwrap_or_else(|| p.default.clone());
                if p.unit.is_empty() {
                    v
                } else {
                    format!("{v}{}", p.unit)
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        groups
            .entry((cd.name.clone(), value))
            .or_default()
            .push(inst.ref_.clone());
    }
    groups
        .into_iter()
        .map(|((name, value), mut refs)| {
            refs.sort_by(|a, b| natural_key(a).cmp(&natural_key(b)));
            (name, value, refs)
        })
        .collect()
}
