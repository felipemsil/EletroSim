//! Exportação da netlist em formato SPICE (compatível com ngspice/LTspice na maioria dos casos).
use crate::netlist::Netlist;
use crate::sim::Prim;
use crate::sim::wave::{Wave, num};
use crate::units::fmt_sig;
use serde_json::Value;

fn g(v: f64) -> String {
    fmt_sig(v, 6)
}

fn n(name: &str) -> String {
    name.replace(['.', ' '], "_")
        .replace('+', "p")
        .replace('-', "m")
}

fn node(x: &str) -> String {
    if ["0", "GND", "gnd"].contains(&x) {
        "0".into()
    } else {
        n(x)
    }
}

fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(|v| num(Some(v), 0.0) != 0.0)
}

pub fn prim_to_spice(p: &Prim, models: &mut Vec<String>) -> String {
    let name = n(&p.name);
    let nodes = p
        .nodes
        .iter()
        .map(|x| node(x))
        .collect::<Vec<_>>()
        .join(" ");
    let q = &p.params;
    let get = |k: &str, d: f64| num(q.get(k), d);
    let ic = |k: &str| {
        if truthy(q.get(k)) {
            format!(" IC={}", g(get(k, 0.0)))
        } else {
            String::new()
        }
    };
    match p.kind.as_str() {
        "R" => format!("R{name} {nodes} {}", g(get("R", 1.0))),
        "C" => format!("C{name} {nodes} {}{}", g(get("C", 1e-6)), ic("IC")),
        "L" => format!("L{name} {nodes} {}{}", g(get("L", 1e-3)), ic("IC")),
        "V" | "I" => {
            let w = q
                .get("wave")
                .map(Wave::from_json)
                .and_then(Result::ok)
                .unwrap_or(Wave::Dc(0.0));
            format!("{}{name} {nodes} {}", p.kind, w.spice())
        }
        "D" => {
            let extra = if truthy(q.get("BV")) {
                format!(" BV={} IBV={}", g(get("BV", 0.0)), g(get("IBV", 1e-3)))
            } else {
                String::new()
            };
            models.push(format!(
                ".model D_{name} D(IS={} N={}{extra})",
                g(get("IS", 1e-14)),
                g(get("N", 1.0))
            ));
            format!("D{name} {nodes} D_{name}")
        }
        "SW" => {
            let ron = get("RON", 0.01);
            let r = if get("closed", 0.0) >= 0.5 {
                ron
            } else {
                get("ROFF", 1e9)
            };
            format!(
                "R{name} {nodes} {} ; chave ({})",
                g(r),
                if r == ron { "fechada" } else { "aberta" }
            )
        }
        "VSW" => {
            let (mut ron, mut roff) = (get("RON", 0.1), get("ROFF", 1e9));
            // Contato NF (INV=1): a chave SPICE não tem lógica invertida, então RON e ROFF trocam de lugar.
            if get("INV", 0.0) >= 0.5 {
                std::mem::swap(&mut ron, &mut roff);
            }
            models.push(format!(
                ".model SW_{name} SW(RON={} ROFF={} VT={} VH={})",
                g(ron),
                g(roff),
                g(get("VT", 0.0)),
                g(get("VH", 0.0))
            ));
            format!("S{name} {nodes} SW_{name} OFF")
        }
        "E" => format!("E{name} {nodes} {}", g(get("gain", 1.0))),
        "G" => format!("G{name} {nodes} {}", g(get("gm", 1.0))),
        "Q" => {
            let typ = q
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("npn")
                .to_uppercase();
            let vaf = if truthy(q.get("VAF")) {
                format!(" VAF={}", g(get("VAF", 0.0)))
            } else {
                String::new()
            };
            models.push(format!(
                ".model Q_{name} {typ}(IS={} BF={} BR={}{vaf})",
                g(get("IS", 1e-14)),
                g(get("BF", 100.0)),
                g(get("BR", 1.0))
            ));
            format!("Q{name} {nodes} Q_{name}")
        }
        "M" => {
            let typ = q
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("nmos")
                .to_uppercase();
            models.push(format!(
                ".model M_{name} {typ}(LEVEL=1 VTO={} KP={} LAMBDA={})",
                g(get("VTO", 2.0)),
                g(get("KP", 0.1)),
                g(get("LAMBDA", 0.0))
            ));
            let ns: Vec<String> = p.nodes.iter().map(|x| node(x)).collect();
            let (d, gg, s) = (&ns[0], &ns[1], &ns[2]);
            format!("M{name} {d} {gg} {s} {s} M_{name} W=1u L=1u")
        }
        k => format!("* elemento {k} {name} não suportado na exportação"),
    }
}

pub fn to_spice(net: &Netlist, title: &str, tran: Option<(f64, f64)>) -> String {
    let mut lines = vec![format!("* {title}"), "* Gerado pelo EletroSim".to_string()];
    let mut models = Vec::new();
    for p in &net.prims {
        lines.push(prim_to_spice(p, &mut models));
    }
    lines.extend(models);
    match tran {
        Some((tstop, step)) => lines.push(format!(".tran {} {}", g(step), g(tstop))),
        None => lines.push(".op".into()),
    }
    lines.push(".end".into());
    lines.join("\n") + "\n"
}
