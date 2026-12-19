//! Solver MNA: ponto de operação DC e análise transiente (incremental ou completa).
pub mod elements;
pub mod extra;
pub mod lcd;
pub mod linalg;
pub mod logic;
pub mod mcu;
pub mod wave;

use elements::*;
use linalg::Lu;
use std::collections::HashMap;

pub const GROUND_NAMES: [&str; 4] = ["0", "gnd", "GND", "terra"];

pub fn is_ground(name: &str) -> bool {
    GROUND_NAMES.contains(&name)
}

/// Elemento primitivo já expandido (nós por nome, parâmetros numéricos).
#[derive(Clone, Debug, PartialEq)]
pub struct Prim {
    pub kind: String,
    pub name: String,
    pub nodes: Vec<String>,
    pub params: Params,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConvergenceError(pub String);

impl std::fmt::Display for ConvergenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ConvergenceError {}

fn make(
    kind: &str,
    name: String,
    idx: Vec<i32>,
    params: Params,
) -> Result<Box<dyn Element>, String> {
    Ok(match kind {
        "R" => Box::new(Resistor::new(name, idx, params)?),
        "C" => Box::new(Capacitor::new(name, idx, params)?),
        "L" => Box::new(Inductor::new(name, idx, params)?),
        "V" => Box::new(VoltageSource::new(name, idx, params)?),
        "I" => Box::new(CurrentSource::new(name, idx, params)?),
        "D" => Box::new(Diode::new(name, idx, params)?),
        "SW" => Box::new(Switch::new(name, idx, params)?),
        "VSW" => Box::new(VSwitch::new(name, idx, params)?),
        "E" => Box::new(Vcvs::new(name, idx, params)?),
        "G" => Box::new(Vccs::new(name, idx, params)?),
        "Q" => Box::new(Bjt::new(name, idx, params)?),
        "M" => Box::new(Mosfet::new(name, idx, params)?),
        "LCD" => Box::new(lcd::Lcd::new(name, idx, params)?),
        "MCU" => Box::new(mcu::Mcu::new(name, idx, params)?),
        "LOGIC" => Box::new(logic::Logic::new(name, idx, params)?),
        "XFMR" => Box::new(extra::Transformer::new(name, idx, params)?),
        "TIMER555" => Box::new(extra::Timer555::new(name, idx, params)?),
        "SERVO" => Box::new(extra::Servo::new(name, idx, params)?),
        other => return Err(format!("tipo de elemento desconhecido: {other}")),
    })
}

const SINGULAR: &str = "matriz singular: verifique fontes de tensão em paralelo ou laços de indutores/fontes de tensão";

pub struct Simulator {
    pub prims: Vec<Prim>,
    pub gmin: f64,
    pub node_index: HashMap<String, usize>,
    pub node_names: Vec<String>,
    pub elements: Vec<Box<dyn Element>>,
    by_name: HashMap<String, usize>,
    pub n_nodes: usize,
    pub size: usize,
    nonlinear: bool,
    statics: Vec<usize>,
    dynamics: Vec<usize>,
    version: u64,
    lin_key: Option<(Mode, u64, Method, u64, u64)>,
    lin_a: Vec<f64>,
    lin_lu: Option<Lu>,
    pub x: Vec<f64>,
    pub t: f64,
    /// Iterações de Newton gastas desde a criação (estatística para a barra de status).
    pub iterations: u64,
}

impl Simulator {
    pub fn new(prims: Vec<Prim>) -> Result<Self, String> {
        Self::with_gmin(prims, 1e-12)
    }

    pub fn with_gmin(prims: Vec<Prim>, gmin: f64) -> Result<Self, String> {
        let mut node_index = HashMap::new();
        let mut node_names = Vec::new();
        let mut elements: Vec<Box<dyn Element>> = Vec::new();
        let mut by_name = HashMap::new();
        for p in &prims {
            let nn = node_count(&p.kind)
                .ok_or_else(|| format!("tipo de elemento desconhecido: {}", p.kind))?;
            if let Some(nn) = nn {
                if p.nodes.len() != nn {
                    return Err(format!(
                        "{}: {} precisa de {} nós, recebeu {}",
                        p.name,
                        p.kind,
                        nn,
                        p.nodes.len()
                    ));
                }
            }
            let idx: Vec<i32> = p
                .nodes
                .iter()
                .map(|n| {
                    if is_ground(n) {
                        -1
                    } else {
                        *node_index.entry(n.clone()).or_insert_with(|| {
                            node_names.push(n.clone());
                            node_names.len() - 1
                        }) as i32
                    }
                })
                .collect();
            if by_name.contains_key(&p.name) {
                return Err(format!("nome de elemento duplicado: {}", p.name));
            }
            by_name.insert(p.name.clone(), elements.len());
            elements.push(make(&p.kind, p.name.clone(), idx, p.params.clone())?);
        }
        let n_nodes = node_index.len();
        let mut k = n_nodes;
        for el in elements.iter_mut() {
            let nb = el.n_branches();
            if nb > 0 {
                el.set_branch(k);
                k += nb;
            }
        }
        let size = k;
        let nonlinear = elements.iter().any(|e| e.nonlinear());
        let statics = (0..elements.len())
            .filter(|&i| elements[i].static_matrix())
            .collect();
        let dynamics = (0..elements.len())
            .filter(|&i| !elements[i].static_matrix())
            .collect();
        let mut sim = Simulator {
            prims,
            gmin,
            node_index,
            node_names,
            elements,
            by_name,
            n_nodes,
            size,
            nonlinear,
            statics,
            dynamics,
            version: 0,
            lin_key: None,
            lin_a: Vec::new(),
            lin_lu: None,
            x: vec![0.0; size],
            t: 0.0,
            iterations: 0,
        };
        sim.link_devices();
        Ok(sim)
    }

    /// Liga pinos do LCD a portas de microcontroladores na mesma rede (escritas em ordem).
    fn link_devices(&mut self) {
        let mcus: Vec<usize> = (0..self.elements.len())
            .filter(|&i| self.elements[i].kind() == "MCU")
            .collect();
        if mcus.is_empty() {
            return;
        }
        for i in 0..self.elements.len() {
            if self.elements[i].kind() != "LCD" {
                continue;
            }
            let nodes = self.elements[i].nodes().to_vec();
            for &m in &mcus {
                if let Some(mcu) = self.elements[m].as_any_mut().downcast_mut::<mcu::Mcu>() {
                    mcu.watch_nodes(i, &nodes[2..], 2);
                }
            }
        }
    }

    // ------------------------------------------------------------------ núcleo
    fn linear_matrix(
        &mut self,
        mode: Mode,
        t: f64,
        h: f64,
        method: Method,
        gmin: f64,
    ) -> Result<(), ConvergenceError> {
        let hk = if mode == Mode::Tran { h.to_bits() } else { 0 };
        let key = (mode, hk, method, gmin.to_bits(), self.version);
        if self.lin_key == Some(key) {
            return Ok(());
        }
        let n = self.size;
        let mut a = vec![0.0; n * n];
        let mut b = vec![0.0; n];
        let x = vec![0.0; n];
        {
            let mut ctx = Ctx {
                a: &mut a,
                b: &mut b,
                x: &x,
                n,
                mode,
                t,
                h,
                method,
                source_scale: 1.0,
                limited: false,
            };
            for &i in &self.statics {
                self.elements[i].stamp_matrix(&mut ctx);
            }
        }
        for i in 0..self.n_nodes {
            a[i * n + i] += gmin;
        }
        self.lin_lu = None;
        if self.dynamics.is_empty() && n > 0 {
            let lu = Lu::factor(a.clone(), n).map_err(|_| ConvergenceError(SINGULAR.into()))?;
            self.lin_lu = Some(lu);
        }
        self.lin_a = a;
        self.lin_key = Some(key);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn newton(
        &mut self,
        mode: Mode,
        t: f64,
        h: f64,
        method: Method,
        x0: &[f64],
        max_iter: usize,
        gmin: f64,
        scale: f64,
    ) -> Result<Vec<f64>, ConvergenceError> {
        let mut x = x0.to_vec();
        for el in self.elements.iter_mut() {
            el.init_iteration(&x);
        }
        let n = self.size;
        if n == 0 {
            return Ok(x);
        }
        self.linear_matrix(mode, t, h, method, gmin)?;
        let mut a = self.lin_a.clone();
        for _ in 0..max_iter {
            self.iterations += 1;
            let mut b = vec![0.0; n];
            if !self.dynamics.is_empty() {
                a.copy_from_slice(&self.lin_a);
            }
            let limited;
            {
                let mut ctx = Ctx {
                    a: &mut a,
                    b: &mut b,
                    x: &x,
                    n,
                    mode,
                    t,
                    h,
                    method,
                    source_scale: scale,
                    limited: false,
                };
                for &i in &self.statics {
                    self.elements[i].stamp_rhs(&mut ctx);
                }
                for &i in &self.dynamics {
                    self.elements[i].stamp(&mut ctx);
                }
                limited = ctx.limited;
            }
            let x_new = match &self.lin_lu {
                Some(lu) => lu.solve(&b),
                None => Lu::factor(a.clone(), n)
                    .map_err(|_| ConvergenceError(SINGULAR.into()))?
                    .solve(&b),
            };
            if x_new.iter().any(|v| !v.is_finite()) {
                return Err(ConvergenceError("solução não finita".into()));
            }
            if !self.nonlinear {
                return Ok(x_new);
            }
            let nn = self.n_nodes;
            let converged = !limited
                && x_new.iter().zip(&x).enumerate().all(|(i, (a, b))| {
                    let base = if i < nn { 1e-6 } else { 1e-9 };
                    (a - b).abs() <= base + 1e-3 * a.abs().max(b.abs())
                });
            x = x_new;
            if converged {
                return Ok(x);
            }
        }
        Err(ConvergenceError(format!(
            "Newton não convergiu em {max_iter} iterações (t={}s)",
            crate::units::fmt_sig(t, 6)
        )))
    }

    /// Avisa que parâmetros mudaram (a matriz linear será remontada).
    pub fn invalidate(&mut self) {
        self.version += 1;
    }

    fn accept(&mut self, x: Vec<f64>, mode: Mode, t: f64, h: f64) {
        // microcontroladores primeiro: as escritas nas portas durante o passo chegam, em ordem,
        // aos dispositivos digitais ligados direto (LCD) antes de eles lerem as tensões finais
        let mut deliveries = Vec::new();
        for el in self.elements.iter_mut() {
            if let Some(m) = el.as_any_mut().downcast_mut::<mcu::Mcu>() {
                m.accept(&x, mode, h);
                deliveries.extend(m.take_deliveries());
            }
        }
        for (target, pin, lvl) in deliveries {
            if let Some(l) = self.elements[target]
                .as_any_mut()
                .downcast_mut::<lcd::Lcd>()
            {
                l.pending.push((pin, lvl));
            }
        }
        for el in self.elements.iter_mut() {
            if el.kind() != "MCU" {
                el.accept(&x, mode, h);
            }
        }
        self.x = x;
        self.t = t;
    }

    // ------------------------------------------------------------------ DC
    pub fn operating_point(&mut self, t: f64) -> Result<OperatingPoint, ConvergenceError> {
        let x0 = vec![0.0; self.size];
        let x = match self.newton(Mode::Dc, t, 0.0, Method::Euler, &x0, 150, self.gmin, 1.0) {
            Ok(x) => x,
            Err(_) => self.gmin_stepping(t)?,
        };
        self.accept(x.clone(), Mode::Dc, t, 0.0);
        // portas lógicas: repete até as saídas pararem de mudar (cadeias de portas, latches)
        let mut x = x;
        for _ in 0..64 {
            let mut changed = false;
            for el in self.elements.iter_mut() {
                changed |= el.take_changed();
            }
            if !changed {
                break;
            }
            x = self.newton(Mode::Dc, t, 0.0, Method::Euler, &x, 150, self.gmin, 1.0)?;
            self.accept(x.clone(), Mode::Dc, t, 0.0);
        }
        Ok(OperatingPoint::new(self, &x))
    }

    fn gmin_stepping(&mut self, t: f64) -> Result<Vec<f64>, ConvergenceError> {
        let mut x = vec![0.0; self.size];
        let mut ok = true;
        for k in 0..11 {
            let g = 10f64.powf(-2.0 - k as f64);
            match self.newton(Mode::Dc, t, 0.0, Method::Euler, &x, 150, g, 1.0) {
                Ok(nx) => x = nx,
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            return Ok(x);
        }
        let mut x = vec![0.0; self.size];
        for k in 0..20 {
            let s = 0.05 + (1.0 - 0.05) * k as f64 / 19.0;
            x = self.newton(Mode::Dc, t, 0.0, Method::Euler, &x, 200, self.gmin, s)?;
        }
        Ok(x)
    }

    // ------------------------------------------------------------------ transiente
    pub fn suggested_step(&self, tstop: f64) -> f64 {
        let mut h = tstop / 500.0;
        for el in &self.elements {
            if let Some(m) = el.max_timestep() {
                if m > 0.0 {
                    h = h.min(m);
                }
            }
        }
        h
    }

    /// Prepara a análise transiente. Com `uic` o ponto de operação é pulado.
    pub fn start_transient(&mut self, uic: bool) -> Result<(), ConvergenceError> {
        if uic {
            self.x = vec![0.0; self.size];
        } else {
            self.operating_point(0.0)?;
        }
        self.t = 0.0;
        Ok(())
    }

    /// Avança um passo de tamanho h (com subdivisão automática se falhar).
    pub fn step(&mut self, h: f64, method: Method) -> Result<(), ConvergenceError> {
        let target = self.t + h;
        while self.t < target - 1e-18 {
            let limit = self
                .elements
                .iter()
                .filter_map(|e| e.step_limit())
                .fold(f64::INFINITY, f64::min);
            let mut hh = h.min(target - self.t).min(limit.max(1e-9));
            let mut done = None;
            for _ in 0..12 {
                let x0 = self.x.clone();
                match self.newton(Mode::Tran, self.t + hh, hh, method, &x0, 60, self.gmin, 1.0) {
                    Ok(x) => {
                        done = Some(x);
                        break;
                    }
                    Err(_) => hh /= 4.0,
                }
            }
            let x = done.ok_or_else(|| {
                ConvergenceError(format!(
                    "passo de tempo não convergiu em t={}s",
                    crate::units::fmt_sig(self.t, 6)
                ))
            })?;
            let t = self.t + hh;
            self.accept(x, Mode::Tran, t, hh);
        }
        Ok(())
    }

    pub fn advance_to(
        &mut self,
        t_end: f64,
        h: f64,
        method: Method,
    ) -> Result<(), ConvergenceError> {
        while self.t < t_end - h * 1e-6 {
            self.step(h.min(t_end - self.t), method)?;
        }
        Ok(())
    }

    pub fn transient(
        &mut self,
        tstop: f64,
        h: Option<f64>,
        method: Method,
        uic: bool,
    ) -> Result<TransientResult, ConvergenceError> {
        let h = h
            .filter(|v| *v > 0.0)
            .unwrap_or_else(|| self.suggested_step(tstop));
        self.start_transient(uic)?;
        let mut res = TransientResult {
            t: vec![0.0],
            xs: vec![self.x.clone()],
            currents: vec![self.currents()],
            node_index: self.node_index.clone(),
            names: self.names(),
        };
        let n = (tstop / h).round() as usize;
        for i in 1..=n {
            self.advance_to(i as f64 * h, h, method)?;
            res.t.push(self.t);
            res.xs.push(self.x.clone());
            res.currents.push(self.currents());
        }
        Ok(res)
    }

    // ------------------------------------------------------------------ consultas
    fn names(&self) -> HashMap<String, usize> {
        self.by_name.clone()
    }

    pub fn currents(&self) -> Vec<f64> {
        self.elements.iter().map(|e| e.current(&self.x)).collect()
    }

    pub fn voltage(&self, node: &str) -> Option<f64> {
        if is_ground(node) {
            return Some(0.0);
        }
        self.node_index.get(node).map(|&i| self.x[i])
    }

    pub fn current(&self, element: &str) -> Option<f64> {
        self.by_name
            .get(element)
            .map(|&i| self.elements[i].current(&self.x))
    }

    pub fn element(&self, name: &str) -> Option<&dyn Element> {
        self.by_name.get(name).map(|&i| self.elements[i].as_ref())
    }

    pub fn element_mut(&mut self, name: &str) -> Option<&mut Box<dyn Element>> {
        let i = *self.by_name.get(name)?;
        Some(&mut self.elements[i])
    }

    /// Altera um parâmetro ao vivo (ex.: chave aberta/fechada).
    pub fn set_param(
        &mut self,
        element: &str,
        key: &str,
        value: serde_json::Value,
    ) -> Result<(), String> {
        let el = self
            .element_mut(element)
            .ok_or_else(|| format!("elemento inexistente: {element}"))?;
        let mut p = el.params().clone();
        p.insert(key.to_string(), value);
        el.set_params(p)?;
        self.invalidate();
        Ok(())
    }

    /// Estado salvo (tempo, tensões, correntes de ramo e estados internos) para reconstruir o
    /// circuito sem perder a simulação.
    pub fn export_state(&self) -> SimState {
        SimState {
            t: self.t,
            nodes: self
                .node_index
                .iter()
                .map(|(n, &i)| (n.clone(), self.x[i]))
                .collect(),
            branches: self
                .elements
                .iter()
                .filter_map(|e| e.branch().map(|b| (e.name().to_string(), self.x[b])))
                .collect(),
            elements: self
                .elements
                .iter()
                .map(|e| (e.name().to_string(), e.state()))
                .collect(),
        }
    }

    pub fn import_state(&mut self, s: &SimState) {
        self.t = s.t;
        for (n, v) in &s.nodes {
            if let Some(&i) = self.node_index.get(n) {
                self.x[i] = *v;
            }
        }
        for (name, v) in &s.branches {
            if let Some(&i) = self.by_name.get(name) {
                if let Some(b) = self.elements[i].branch() {
                    self.x[b] = *v;
                }
            }
        }
        for (name, st) in &s.elements {
            if let Some(&i) = self.by_name.get(name) {
                self.elements[i].set_state(st);
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SimState {
    pub t: f64,
    pub nodes: HashMap<String, f64>,
    pub branches: HashMap<String, f64>,
    pub elements: HashMap<String, Vec<f64>>,
}

pub struct OperatingPoint {
    pub voltages: HashMap<String, f64>,
    pub currents: HashMap<String, f64>,
}

impl OperatingPoint {
    fn new(sim: &Simulator, x: &[f64]) -> Self {
        OperatingPoint {
            voltages: sim
                .node_index
                .iter()
                .map(|(n, &i)| (n.clone(), x[i]))
                .collect(),
            currents: sim
                .elements
                .iter()
                .map(|e| (e.name().to_string(), e.current(x)))
                .collect(),
        }
    }
    pub fn v(&self, node: &str) -> f64 {
        if is_ground(node) {
            0.0
        } else {
            self.voltages.get(node).copied().unwrap_or(f64::NAN)
        }
    }
    pub fn i(&self, element: &str) -> f64 {
        self.currents.get(element).copied().unwrap_or(f64::NAN)
    }
}

pub struct TransientResult {
    pub t: Vec<f64>,
    pub xs: Vec<Vec<f64>>,
    currents: Vec<Vec<f64>>,
    node_index: HashMap<String, usize>,
    names: HashMap<String, usize>,
}

impl TransientResult {
    pub fn v(&self, node: &str) -> Option<Vec<f64>> {
        if is_ground(node) {
            return Some(vec![0.0; self.t.len()]);
        }
        let i = *self.node_index.get(node)?;
        Some(self.xs.iter().map(|x| x[i]).collect())
    }
    pub fn i(&self, element: &str) -> Option<Vec<f64>> {
        let i = *self.names.get(element)?;
        Some(self.currents.iter().map(|c| c[i]).collect())
    }
}

#[cfg(test)]
mod tests;
