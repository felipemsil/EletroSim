//! Bancadas de teste declaradas dentro das definições de componentes.
//!
//! Ligação de cada pino (`pins`): número/texto força a tensão no pino; `{"current": "20m"}` injeta
//! corrente; `{"resistor": "1k", "to": "5"}` resistor até uma fonte; `"open"` (ou ausente) desconectado.
//! Grandezas em `expect` (faixa [mín, máx]): `V(P)`, `V(P,Q)`, `I(P)` (corrente que entra pelo pino)
//! e `I(elemento)` (elemento interno do modelo). Análise: ponto de operação DC por padrão;
//! `"tran": {"tstop": "1m", "step": "1u", "uic": true}` avalia ao final do transiente.
use crate::expr::{Values, evaluate};
use crate::library::{ComponentDef, value_text};
use crate::netlist::expand_instance;
use crate::sim::elements::Method;
use crate::sim::{Prim, Simulator};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug)]
pub struct TestOutcome {
    pub part: String,
    pub name: String,
    pub ok: bool,
    pub details: Vec<String>,
}

impl std::fmt::Display for TestOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mark = if self.ok { "OK " } else { "FALHOU" };
        write!(f, "[{mark}] {}: {}", self.part, self.name)?;
        for d in &self.details {
            write!(f, "\n        {d}")?;
        }
        Ok(())
    }
}

fn ev(v: &Value) -> Result<f64, String> {
    match v {
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
        other => evaluate(&value_text(other), &Values::new()),
    }
}

pub fn run_tests(cd: &ComponentDef) -> Vec<TestOutcome> {
    cd.tests.iter().map(|t| run_test(cd, t)).collect()
}

pub fn run_test(cd: &ComponentDef, test: &Value) -> TestOutcome {
    let name = test
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("teste")
        .to_string();
    let values = match simulate(cd, test) {
        Ok(v) => v,
        Err(e) => {
            return TestOutcome {
                part: cd.id.clone(),
                name,
                ok: false,
                details: vec![format!("erro na simulação: {e}")],
            };
        }
    };
    let mut ok = true;
    let mut details = Vec::new();
    for (q, rng) in test
        .get("expect")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
    {
        let Some(v) = values.get(&q) else {
            ok = false;
            details.push(format!("{q}: grandeza não reconhecida"));
            continue;
        };
        let r = rng.as_array().cloned().unwrap_or_default();
        let (lo, hi) = match (r.first().map(ev), r.get(1).map(ev)) {
            (Some(Ok(a)), Some(Ok(b))) => (a, b),
            _ => {
                ok = false;
                details.push(format!("{q}: faixa inválida"));
                continue;
            }
        };
        let good = lo <= *v && *v <= hi;
        ok &= good;
        details.push(format!(
            "{q} = {} (esperado {} … {}){}",
            crate::units::fmt_sig(*v, 6),
            crate::units::fmt_sig(lo, 6),
            crate::units::fmt_sig(hi, 6),
            if good { "" } else { "  <-- fora" }
        ));
    }
    TestOutcome {
        part: cd.id.clone(),
        name,
        ok,
        details,
    }
}

fn dc(v: f64) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("wave".into(), json!({"type": "dc", "value": v}));
    m
}

/// Quebra `V(A,K)` em (tipo, a, b).
fn parse_quantity(q: &str) -> Option<(char, String, Option<String>)> {
    let q = q.trim();
    let kind = q.chars().next()?;
    if kind != 'V' && kind != 'I' {
        return None;
    }
    let inner = q[1..].trim_start().strip_prefix('(')?.strip_suffix(')')?;
    let mut parts = inner.split(',').map(str::trim);
    let a = parts.next().filter(|s| !s.is_empty())?.to_string();
    let b = parts.next().map(String::from);
    if parts.next().is_some() || b.as_deref() == Some("") {
        return None;
    }
    Some((kind, a, b))
}

fn simulate(cd: &ComponentDef, test: &Value) -> Result<HashMap<String, f64>, String> {
    let ref_ = "DUT";
    let pins = test
        .get("pins")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let pin_nets: HashMap<String, String> = cd
        .pins
        .iter()
        .map(|p| (p.name.clone(), format!("p_{}", p.name)))
        .collect();
    let params: BTreeMap<String, String> = test
        .get("params")
        .and_then(Value::as_object)
        .map(|o| o.iter().map(|(k, v)| (k.clone(), value_text(v))).collect())
        .unwrap_or_default();
    let mut prims = expand_instance(cd, ref_, &params, &pin_nets)?;
    let mut ammeters = HashMap::new();
    for p in &cd.pins {
        let conn = pins
            .get(&p.name)
            .cloned()
            .unwrap_or(Value::String("open".into()));
        if conn.as_str() == Some("open") {
            continue;
        }
        let drv = format!("drv_{}", p.name);
        let am = format!("TB.AM_{}", p.name);
        prims.push(Prim {
            kind: "V".into(),
            name: am.clone(),
            nodes: vec![drv.clone(), pin_nets[&p.name].clone()],
            params: dc(0.0),
        });
        ammeters.insert(p.name.clone(), am);
        if let Some(i) = conn.get("current") {
            prims.push(Prim {
                kind: "I".into(),
                name: format!("TB.I_{}", p.name),
                nodes: vec!["0".into(), drv],
                params: dc(ev(i)?),
            });
        } else if let Some(r) = conn.get("resistor") {
            let src = format!("src_{}", p.name);
            let mut rp = Map::new();
            rp.insert("R".into(), json!(ev(r)?));
            prims.push(Prim {
                kind: "R".into(),
                name: format!("TB.R_{}", p.name),
                nodes: vec![src.clone(), drv],
                params: rp,
            });
            let to = conn.get("to").map(ev).transpose()?.unwrap_or(0.0);
            prims.push(Prim {
                kind: "V".into(),
                name: format!("TB.V_{}", p.name),
                nodes: vec![src, "0".into()],
                params: dc(to),
            });
        } else {
            prims.push(Prim {
                kind: "V".into(),
                name: format!("TB.V_{}", p.name),
                nodes: vec![drv, "0".into()],
                params: dc(ev(&conn)?),
            });
        }
    }
    let mut sim = Simulator::new(prims)?;
    if let Some(tran) = test.get("tran") {
        let tstop = ev(tran.get("tstop").ok_or("tran sem tstop")?)?;
        let step = match tran.get("step") {
            Some(s) => ev(s)?,
            None => tstop / 1000.0,
        };
        let uic = tran.get("uic").and_then(Value::as_bool).unwrap_or(false);
        sim.start_transient(uic).map_err(|e| e.0)?;
        sim.advance_to(tstop, step, Method::Trap).map_err(|e| e.0)?;
    } else {
        sim.operating_point(0.0).map_err(|e| e.0)?;
    }
    let mut values = HashMap::new();
    for q in test
        .get("expect")
        .and_then(Value::as_object)
        .map(|o| o.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let Some((kind, a, b)) = parse_quantity(&q) else {
            continue;
        };
        if kind == 'V' {
            if pin_nets.contains_key(&a) && b.as_ref().is_none_or(|b| pin_nets.contains_key(b)) {
                let va = sim.voltage(&pin_nets[&a]).unwrap_or(0.0);
                let vb = b
                    .map(|b| sim.voltage(&pin_nets[&b]).unwrap_or(0.0))
                    .unwrap_or(0.0);
                values.insert(q, va - vb);
            }
        } else if let Some(am) = ammeters.get(&a) {
            if let Some(i) = sim.current(am) {
                values.insert(q, i);
            }
        } else if let Some(i) = sim.current(&format!("{ref_}.{a}")) {
            values.insert(q, i);
        }
    }
    Ok(values)
}
