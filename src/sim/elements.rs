//! Elementos primitivos do simulador (análise nodal modificada, MNA).
//!
//! Convenções, iguais às da versão em Python:
//! - cada elemento recebe os índices das incógnitas dos seus nós (-1 = terra);
//! - elementos com corrente de ramo (V, L, E) recebem `br`, o índice dessa incógnita;
//! - a corrente do elemento é positiva quando entra pelo primeiro nó e sai pelo segundo.
use super::wave::{Wave, num};
use serde_json::{Map, Value};
use std::any::Any;

pub const VT_300K: f64 = 0.025852;

pub type Params = Map<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dc,
    Tran,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Trap,
    Euler,
}

/// Onde cada elemento escreve sua contribuição para A·x = b.
pub struct Ctx<'a> {
    pub a: &'a mut [f64],
    pub b: &'a mut [f64],
    pub x: &'a [f64],
    pub n: usize,
    pub mode: Mode,
    pub t: f64,
    pub h: f64,
    pub method: Method,
    pub source_scale: f64,
    pub limited: bool,
}

impl Ctx<'_> {
    #[inline]
    pub fn v(&self, i: i32) -> f64 {
        if i < 0 { 0.0 } else { self.x[i as usize] }
    }
    /// Soma em A[r, c].
    #[inline]
    pub fn add(&mut self, r: i32, c: i32, val: f64) {
        if r >= 0 && c >= 0 {
            self.a[r as usize * self.n + c as usize] += val;
        }
    }
    /// Condutância entre as incógnitas a e b.
    pub fn g(&mut self, a: i32, b: i32, g: f64) {
        self.add(a, a, g);
        self.add(b, b, g);
        self.add(a, b, -g);
        self.add(b, a, -g);
    }
    /// Fonte de corrente `cur` saindo do nó a e entrando no nó b (pelo elemento).
    pub fn i(&mut self, a: i32, b: i32, cur: f64) {
        if a >= 0 {
            self.b[a as usize] -= cur;
        }
        if b >= 0 {
            self.b[b as usize] += cur;
        }
    }
    pub fn rhs(&mut self, r: i32, val: f64) {
        if r >= 0 {
            self.b[r as usize] += val;
        }
    }
    /// Lineariza correntes que *saem* de cada nó para dentro do dispositivo.
    pub fn nonlinear(&mut self, nodes: &[i32], cur: &[f64], jac: &[[f64; 3]]) {
        let volts: Vec<f64> = nodes.iter().map(|&n| self.v(n)).collect();
        for (r, &nr) in nodes.iter().enumerate() {
            if nr < 0 {
                continue;
            }
            let mut acc = cur[r];
            for (c, &nc) in nodes.iter().enumerate() {
                if nc >= 0 {
                    self.add(nr, nc, jac[r][c]);
                }
                acc -= jac[r][c] * volts[c];
            }
            self.b[nr as usize] -= acc;
        }
    }
}

/// Limitação de tensão de junção (estilo SPICE) para a convergência do Newton.
pub fn pnjlim(vnew: f64, vold: f64, vt: f64, vcrit: f64) -> (f64, bool) {
    if vnew > vcrit && (vnew - vold).abs() > 2.0 * vt {
        let v = if vold > 0.0 {
            let arg = 1.0 + (vnew - vold) / vt;
            if arg > 0.0 {
                vold + vt * arg.ln()
            } else {
                vcrit
            }
        } else {
            vt * (vnew / vt).ln()
        };
        return (v, true);
    }
    (vnew, false)
}

fn safe_exp(x: f64) -> f64 {
    if x > 80.0 {
        80f64.exp() * (1.0 + x - 80.0)
    } else {
        x.exp()
    }
}

fn p(params: &Params, key: &str, default: f64) -> f64 {
    num(params.get(key), default)
}

fn text(params: &Params, key: &str, default: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_lowercase()
}

/// Interface comum dos elementos. Os que têm `static_matrix` contribuem para A só por
/// `stamp_matrix`, que o solver reaproveita entre passos.
pub trait Element: Any + Send {
    fn name(&self) -> &str;
    fn kind(&self) -> &'static str;
    fn nodes(&self) -> &[i32];
    fn n_branches(&self) -> usize {
        0
    }
    fn set_branch(&mut self, _br: usize) {}
    fn branch(&self) -> Option<usize> {
        None
    }
    fn nonlinear(&self) -> bool {
        false
    }
    fn static_matrix(&self) -> bool {
        true
    }
    fn stamp_matrix(&self, _ctx: &mut Ctx) {}
    fn stamp_rhs(&mut self, _ctx: &mut Ctx) {}
    fn stamp(&mut self, ctx: &mut Ctx) {
        self.stamp_matrix(ctx);
        self.stamp_rhs(ctx);
    }
    fn accept(&mut self, _x: &[f64], _mode: Mode, _h: f64) {}
    fn init_iteration(&mut self, _x: &[f64]) {}
    fn current(&self, _x: &[f64]) -> f64 {
        0.0
    }
    /// Limite de passo que muda durante a simulação (ex.: PWM ligado pelo firmware);
    /// o `step` se subdivide para respeitá-lo.
    fn step_limit(&self) -> Option<f64> {
        None
    }
    fn max_timestep(&self) -> Option<f64> {
        None
    }
    fn params(&self) -> &Params;
    /// Troca os parâmetros (ao vivo, durante a simulação).
    fn set_params(&mut self, params: Params) -> Result<(), String>;
    fn state(&self) -> Vec<f64> {
        Vec::new()
    }
    fn set_state(&mut self, _s: &[f64]) {}
    /// Verdadeiro se um estado discreto (chave por tensão, porta lógica, latch) mudou no último
    /// `accept`; o ponto de operação resolve de novo até nada mudar.
    fn take_changed(&mut self) -> bool {
        false
    }
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

macro_rules! common {
    ($kind:literal) => {
        fn name(&self) -> &str {
            &self.name
        }
        fn kind(&self) -> &'static str {
            $kind
        }
        fn nodes(&self) -> &[i32] {
            &self.idx
        }
        fn params(&self) -> &Params {
            &self.params
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
    };
}

#[inline]
fn vx(x: &[f64], n: i32) -> f64 {
    if n < 0 { 0.0 } else { x[n as usize] }
}

// ----------------------------------------------------------------------------- R
pub struct Resistor {
    name: String,
    idx: Vec<i32>,
    params: Params,
    r: f64,
}

impl Resistor {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = Resistor {
            name,
            idx,
            params: Params::new(),
            r: 1.0,
        };
        e.set_params(params)?;
        Ok(e)
    }
}

impl Element for Resistor {
    common!("R");
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        ctx.g(self.idx[0], self.idx[1], 1.0 / self.r);
    }
    fn current(&self, x: &[f64]) -> f64 {
        (vx(x, self.idx[0]) - vx(x, self.idx[1])) / self.r
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.r = p(&params, "R", 1e3).max(1e-9);
        self.params = params;
        Ok(())
    }
}

// ----------------------------------------------------------------------------- C
pub struct Capacitor {
    name: String,
    idx: Vec<i32>,
    params: Params,
    c: f64,
    v_prev: f64,
    i_prev: f64,
    geq: f64,
    ieq: f64,
    i_now: f64,
}

impl Capacitor {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let v0 = p(&params, "IC", 0.0);
        let mut e = Capacitor {
            name,
            idx,
            params: Params::new(),
            c: 0.0,
            v_prev: v0,
            i_prev: 0.0,
            geq: 0.0,
            ieq: 0.0,
            i_now: 0.0,
        };
        e.set_params(params)?;
        Ok(e)
    }
    fn companion(&self, ctx: &Ctx) -> (f64, f64) {
        if ctx.method == Method::Trap {
            let geq = 2.0 * self.c / ctx.h;
            (geq, -(geq * self.v_prev + self.i_prev))
        } else {
            let geq = self.c / ctx.h;
            (geq, -geq * self.v_prev)
        }
    }
}

impl Element for Capacitor {
    common!("C");
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        if ctx.mode == Mode::Tran {
            let g = self.companion(ctx).0;
            ctx.g(self.idx[0], self.idx[1], g);
        }
    }
    fn stamp_rhs(&mut self, ctx: &mut Ctx) {
        if ctx.mode != Mode::Tran {
            return;
        }
        let (geq, ieq) = self.companion(ctx);
        self.geq = geq;
        self.ieq = ieq;
        ctx.i(self.idx[0], self.idx[1], ieq);
    }
    fn accept(&mut self, x: &[f64], mode: Mode, _h: f64) {
        let v = vx(x, self.idx[0]) - vx(x, self.idx[1]);
        self.i_prev = if mode == Mode::Tran {
            self.geq * v + self.ieq
        } else {
            0.0
        };
        self.v_prev = v;
        self.i_now = self.i_prev;
    }
    fn current(&self, _x: &[f64]) -> f64 {
        self.i_now
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.c = p(&params, "C", 1e-6).max(1e-18);
        self.params = params;
        Ok(())
    }
    fn state(&self) -> Vec<f64> {
        vec![self.v_prev, self.i_prev]
    }
    fn set_state(&mut self, s: &[f64]) {
        if s.len() == 2 {
            self.v_prev = s[0];
            self.i_prev = s[1];
        }
    }
}

// ----------------------------------------------------------------------------- L
pub struct Inductor {
    name: String,
    idx: Vec<i32>,
    params: Params,
    l: f64,
    br: i32,
    i_prev: f64,
    v_prev: f64,
}

impl Inductor {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let i0 = p(&params, "IC", 0.0);
        let mut e = Inductor {
            name,
            idx,
            params: Params::new(),
            l: 0.0,
            br: -1,
            i_prev: i0,
            v_prev: 0.0,
        };
        e.set_params(params)?;
        Ok(e)
    }
    fn req(&self, ctx: &Ctx) -> f64 {
        if ctx.method == Method::Trap {
            2.0 * self.l / ctx.h
        } else {
            self.l / ctx.h
        }
    }
}

impl Element for Inductor {
    common!("L");
    fn n_branches(&self) -> usize {
        1
    }
    fn set_branch(&mut self, br: usize) {
        self.br = br as i32;
    }
    fn branch(&self) -> Option<usize> {
        Some(self.br as usize)
    }
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        let (a, b, k) = (self.idx[0], self.idx[1], self.br);
        ctx.add(a, k, 1.0);
        ctx.add(b, k, -1.0);
        ctx.add(k, a, 1.0);
        ctx.add(k, b, -1.0);
        if ctx.mode == Mode::Tran {
            let r = self.req(ctx);
            ctx.add(k, k, -r);
        }
    }
    fn stamp_rhs(&mut self, ctx: &mut Ctx) {
        if ctx.mode != Mode::Tran {
            return;
        }
        let req = self.req(ctx);
        let veq = -req * self.i_prev
            - if ctx.method == Method::Trap {
                self.v_prev
            } else {
                0.0
            };
        ctx.rhs(self.br, veq);
    }
    fn accept(&mut self, x: &[f64], _mode: Mode, _h: f64) {
        self.i_prev = x[self.br as usize];
        self.v_prev = vx(x, self.idx[0]) - vx(x, self.idx[1]);
    }
    fn current(&self, x: &[f64]) -> f64 {
        x[self.br as usize]
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.l = p(&params, "L", 1e-3).max(1e-15);
        self.params = params;
        Ok(())
    }
    fn state(&self) -> Vec<f64> {
        vec![self.v_prev, self.i_prev]
    }
    fn set_state(&mut self, s: &[f64]) {
        if s.len() == 2 {
            self.v_prev = s[0];
            self.i_prev = s[1];
        }
    }
}

// ----------------------------------------------------------------------------- V
pub struct VoltageSource {
    name: String,
    idx: Vec<i32>,
    params: Params,
    wave: Wave,
    br: i32,
}

impl VoltageSource {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = VoltageSource {
            name,
            idx,
            params: Params::new(),
            wave: Wave::Dc(0.0),
            br: -1,
        };
        e.set_params(params)?;
        Ok(e)
    }
    pub fn value(&self, t: f64) -> f64 {
        self.wave.value(t)
    }
    pub fn wave(&self) -> &Wave {
        &self.wave
    }
}

fn wave_of(params: &Params) -> Result<Wave, String> {
    match params.get("wave") {
        Some(w) => Wave::from_json(w),
        None => Ok(Wave::Dc(p(params, "value", 0.0))),
    }
}

impl Element for VoltageSource {
    common!("V");
    fn n_branches(&self) -> usize {
        1
    }
    fn set_branch(&mut self, br: usize) {
        self.br = br as i32;
    }
    fn branch(&self) -> Option<usize> {
        Some(self.br as usize)
    }
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        let (a, b, k) = (self.idx[0], self.idx[1], self.br);
        ctx.add(a, k, 1.0);
        ctx.add(b, k, -1.0);
        ctx.add(k, a, 1.0);
        ctx.add(k, b, -1.0);
    }
    fn stamp_rhs(&mut self, ctx: &mut Ctx) {
        let v = self.wave.value(ctx.t) * ctx.source_scale;
        ctx.rhs(self.br, v);
    }
    fn current(&self, x: &[f64]) -> f64 {
        x[self.br as usize]
    }
    fn max_timestep(&self) -> Option<f64> {
        self.wave.max_timestep()
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.wave = wave_of(&params)?;
        self.params = params;
        Ok(())
    }
}

// ----------------------------------------------------------------------------- I
pub struct CurrentSource {
    name: String,
    idx: Vec<i32>,
    params: Params,
    wave: Wave,
    now: f64,
}

impl CurrentSource {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = CurrentSource {
            name,
            idx,
            params: Params::new(),
            wave: Wave::Dc(0.0),
            now: 0.0,
        };
        e.set_params(params)?;
        Ok(e)
    }
    pub fn wave(&self) -> &Wave {
        &self.wave
    }
}

impl Element for CurrentSource {
    common!("I");
    fn stamp_rhs(&mut self, ctx: &mut Ctx) {
        self.now = self.wave.value(ctx.t) * ctx.source_scale;
        ctx.i(self.idx[0], self.idx[1], self.now);
    }
    fn current(&self, _x: &[f64]) -> f64 {
        self.now
    }
    fn max_timestep(&self) -> Option<f64> {
        self.wave.max_timestep()
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.wave = wave_of(&params)?;
        self.params = params;
        Ok(())
    }
}

// ----------------------------------------------------------------------------- D
/// Diodo de Shockley com ruptura reversa opcional (zener).
pub struct Diode {
    name: String,
    idx: Vec<i32>,
    params: Params,
    is: f64,
    vt: f64,
    vcrit: f64,
    bv: Option<(f64, f64, f64)>,
    vd: f64,
}

impl Diode {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = Diode {
            name,
            idx,
            params: Params::new(),
            is: 1e-14,
            vt: VT_300K,
            vcrit: 0.6,
            bv: None,
            vd: 0.0,
        };
        e.set_params(params)?;
        Ok(e)
    }
    fn iv(&self, vd: f64) -> (f64, f64) {
        let e = safe_exp(vd / self.vt);
        let mut i = self.is * (e - 1.0);
        let mut g = self.is * e / self.vt;
        if let Some((bv, ibv, nbv)) = self.bv {
            let eb = safe_exp(-(vd + bv) / nbv);
            i -= ibv * eb;
            g += ibv * eb / nbv;
        }
        (i, g + 1e-12)
    }
}

impl Element for Diode {
    common!("D");
    fn nonlinear(&self) -> bool {
        true
    }
    fn static_matrix(&self) -> bool {
        false
    }
    fn stamp(&mut self, ctx: &mut Ctx) {
        let raw = ctx.v(self.idx[0]) - ctx.v(self.idx[1]);
        let (mut vd, mut lim) = pnjlim(raw, self.vd, self.vt, self.vcrit);
        if let Some((bv, _, _)) = self.bv {
            let (vneg, lim2) = pnjlim(-(vd + bv), -(self.vd + bv), self.vt, self.vcrit);
            if lim2 {
                vd = -vneg - bv;
                lim = true;
            }
        }
        ctx.limited |= lim;
        self.vd = vd;
        let (i, g) = self.iv(vd);
        ctx.g(self.idx[0], self.idx[1], g);
        ctx.i(self.idx[0], self.idx[1], i - g * vd);
    }
    fn init_iteration(&mut self, x: &[f64]) {
        self.vd = vx(x, self.idx[0]) - vx(x, self.idx[1]);
    }
    fn current(&self, x: &[f64]) -> f64 {
        self.iv(vx(x, self.idx[0]) - vx(x, self.idx[1])).0
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.is = p(&params, "IS", 1e-14).max(1e-40);
        self.vt = p(&params, "N", 1.0) * VT_300K;
        self.vcrit = self.vt * (self.vt / (std::f64::consts::SQRT_2 * self.is)).ln();
        let bv = p(&params, "BV", 0.0);
        self.bv = (bv != 0.0).then(|| {
            (
                bv,
                p(&params, "IBV", 1e-3),
                p(&params, "NBV", 1.0) * VT_300K,
            )
        });
        self.params = params;
        Ok(())
    }
}

// ----------------------------------------------------------------------------- SW
/// Chave manual: `closed` (0/1) alterável durante a simulação.
pub struct Switch {
    name: String,
    idx: Vec<i32>,
    params: Params,
    r: f64,
}

impl Switch {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = Switch {
            name,
            idx,
            params: Params::new(),
            r: 1e9,
        };
        e.set_params(params)?;
        Ok(e)
    }
}

impl Element for Switch {
    common!("SW");
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        ctx.g(self.idx[0], self.idx[1], 1.0 / self.r);
    }
    fn current(&self, x: &[f64]) -> f64 {
        (vx(x, self.idx[0]) - vx(x, self.idx[1])) / self.r
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        let closed = p(&params, "closed", 0.0) >= 0.5;
        self.r = if closed {
            p(&params, "RON", 0.01)
        } else {
            p(&params, "ROFF", 1e9)
        }
        .max(1e-9);
        self.params = params;
        Ok(())
    }
}

// ----------------------------------------------------------------------------- VSW
/// Chave controlada por |V(cp, cn)| com histerese. Muda de estado só entre passos aceitos.
pub struct VSwitch {
    name: String,
    idx: Vec<i32>,
    params: Params,
    vt: f64,
    vh: f64,
    ron: f64,
    roff: f64,
    inv: bool,
    pub closed: bool,
    changed: bool,
}

impl VSwitch {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = VSwitch {
            name,
            idx,
            params: Params::new(),
            vt: 0.0,
            vh: 0.0,
            ron: 0.1,
            roff: 1e9,
            inv: false,
            closed: false,
            changed: false,
        };
        e.set_params(params)?;
        Ok(e)
    }
    fn r(&self) -> f64 {
        if self.closed != self.inv {
            self.ron
        } else {
            self.roff
        }
    }
}

impl Element for VSwitch {
    common!("VSW");
    fn static_matrix(&self) -> bool {
        false
    }
    fn stamp(&mut self, ctx: &mut Ctx) {
        ctx.g(self.idx[0], self.idx[1], 1.0 / self.r());
    }
    fn accept(&mut self, x: &[f64], _mode: Mode, _h: f64) {
        let vc = vx(x, self.idx[2]) - vx(x, self.idx[3]);
        if self.closed && vc.abs() < self.vt - self.vh {
            self.closed = false;
            self.changed = true;
        } else if !self.closed && vc.abs() > self.vt + self.vh {
            self.closed = true;
            self.changed = true;
        }
    }
    fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    fn current(&self, x: &[f64]) -> f64 {
        (vx(x, self.idx[0]) - vx(x, self.idx[1])) / self.r()
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.vt = p(&params, "VT", 0.0);
        self.vh = p(&params, "VH", 0.0);
        self.ron = p(&params, "RON", 0.1).max(1e-9);
        self.roff = p(&params, "ROFF", 1e9).max(1e-9);
        self.inv = p(&params, "INV", 0.0) >= 0.5;
        self.params = params;
        Ok(())
    }
    fn state(&self) -> Vec<f64> {
        vec![f64::from(self.closed as u8)]
    }
    fn set_state(&mut self, s: &[f64]) {
        if let Some(v) = s.first() {
            self.closed = *v >= 0.5;
        }
    }
}

// ----------------------------------------------------------------------------- E
pub struct Vcvs {
    name: String,
    idx: Vec<i32>,
    params: Params,
    gain: f64,
    br: i32,
}

impl Vcvs {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = Vcvs {
            name,
            idx,
            params: Params::new(),
            gain: 1.0,
            br: -1,
        };
        e.set_params(params)?;
        Ok(e)
    }
}

impl Element for Vcvs {
    common!("E");
    fn n_branches(&self) -> usize {
        1
    }
    fn set_branch(&mut self, br: usize) {
        self.br = br as i32;
    }
    fn branch(&self) -> Option<usize> {
        Some(self.br as usize)
    }
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        let (a, b, cp, cn, k) = (self.idx[0], self.idx[1], self.idx[2], self.idx[3], self.br);
        ctx.add(a, k, 1.0);
        ctx.add(b, k, -1.0);
        ctx.add(k, a, 1.0);
        ctx.add(k, b, -1.0);
        ctx.add(k, cp, -self.gain);
        ctx.add(k, cn, self.gain);
    }
    fn current(&self, x: &[f64]) -> f64 {
        x[self.br as usize]
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.gain = p(&params, "gain", 1.0);
        self.params = params;
        Ok(())
    }
}

// ----------------------------------------------------------------------------- G
pub struct Vccs {
    name: String,
    idx: Vec<i32>,
    params: Params,
    gm: f64,
}

impl Vccs {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = Vccs {
            name,
            idx,
            params: Params::new(),
            gm: 1.0,
        };
        e.set_params(params)?;
        Ok(e)
    }
}

impl Element for Vccs {
    common!("G");
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        let (a, b, cp, cn) = (self.idx[0], self.idx[1], self.idx[2], self.idx[3]);
        let gm = self.gm;
        ctx.add(a, cp, gm);
        ctx.add(a, cn, -gm);
        ctx.add(b, cp, -gm);
        ctx.add(b, cn, gm);
    }
    fn current(&self, x: &[f64]) -> f64 {
        self.gm * (vx(x, self.idx[2]) - vx(x, self.idx[3]))
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.gm = p(&params, "gm", 1.0);
        self.params = params;
        Ok(())
    }
}

// ----------------------------------------------------------------------------- Q
/// Transistor bipolar (Ebers-Moll de transporte, com efeito Early). Nós: C, B, E.
pub struct Bjt {
    name: String,
    idx: Vec<i32>,
    params: Params,
    pol: f64,
    is: f64,
    bf: f64,
    br: f64,
    vtf: f64,
    vtr: f64,
    vaf: f64,
    vcrit: f64,
    vbe: f64,
    vbc: f64,
}

impl Bjt {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = Bjt {
            name,
            idx,
            params: Params::new(),
            pol: 1.0,
            is: 1e-14,
            bf: 100.0,
            br: 1.0,
            vtf: VT_300K,
            vtr: VT_300K,
            vaf: 0.0,
            vcrit: 0.6,
            vbe: 0.0,
            vbc: 0.0,
        };
        e.set_params(params)?;
        Ok(e)
    }

    /// (ic, ib, dic/dvbe, dic/dvbc, dib/dvbe, dib/dvbc)
    fn eval(&self, vbe: f64, vbc: f64) -> [f64; 6] {
        let (ef, er) = (safe_exp(vbe / self.vtf), safe_exp(vbc / self.vtr));
        let (if_, gf) = (self.is * (ef - 1.0), self.is * ef / self.vtf);
        let (ir, gr) = (self.is * (er - 1.0), self.is * er / self.vtr);
        let (mut early, mut dearly) = (1.0, 0.0);
        if self.vaf > 0.0 {
            early = (1.0 - vbc / self.vaf).max(0.05);
            dearly = if early > 0.05 { -1.0 / self.vaf } else { 0.0 };
        }
        let it = (if_ - ir) * early;
        let ic = it - ir / self.br;
        let ib = if_ / self.bf + ir / self.br;
        [
            ic,
            ib,
            gf * early,
            -gr * early + (if_ - ir) * dearly - gr / self.br,
            gf / self.bf,
            gr / self.br,
        ]
    }

    /// Correntes de coletor e de base.
    pub fn currents(&self, x: &[f64]) -> (f64, f64) {
        let (c, b, e) = (vx(x, self.idx[0]), vx(x, self.idx[1]), vx(x, self.idx[2]));
        let r = self.eval(self.pol * (b - e), self.pol * (b - c));
        (self.pol * r[0], self.pol * r[1])
    }
}

impl Element for Bjt {
    common!("Q");
    fn nonlinear(&self) -> bool {
        true
    }
    fn static_matrix(&self) -> bool {
        false
    }
    fn stamp(&mut self, ctx: &mut Ctx) {
        let pol = self.pol;
        let (c, b, e) = (self.idx[0], self.idx[1], self.idx[2]);
        let (vb, vc, ve) = (ctx.v(b), ctx.v(c), ctx.v(e));
        let (vbe, l1) = pnjlim(pol * (vb - ve), self.vbe, self.vtf, self.vcrit);
        let (vbc, l2) = pnjlim(pol * (vb - vc), self.vbc, self.vtf, self.vcrit);
        ctx.limited |= l1 || l2;
        self.vbe = vbe;
        self.vbc = vbc;
        let [ic, ib, a1, a2, b1, b2] = self.eval(vbe, vbc);
        // derivadas em relação a (Vc, Vb, Ve); pol² = 1
        let jc = [-a2, a1 + a2, -a1];
        let jb = [-b2, b1 + b2, -b1];
        let je = [-(jc[0] + jb[0]), -(jc[1] + jb[1]), -(jc[2] + jb[2])];
        let mut cur = [pol * ic, pol * ib, -pol * (ic + ib)];
        // correntes avaliadas nas tensões limitadas: leva ao ponto real
        let vlin = [vc, vb, ve];
        let vlim = [vb - pol * vbc, vb, vb - pol * vbe];
        let jac = [jc, jb, je];
        for r in 0..3 {
            cur[r] += (0..3).map(|k| jac[r][k] * (vlin[k] - vlim[k])).sum::<f64>();
        }
        ctx.nonlinear(&[c, b, e], &cur, &jac);
    }
    fn init_iteration(&mut self, x: &[f64]) {
        let (c, b, e) = (vx(x, self.idx[0]), vx(x, self.idx[1]), vx(x, self.idx[2]));
        self.vbe = self.pol * (b - e);
        self.vbc = self.pol * (b - c);
    }
    fn current(&self, x: &[f64]) -> f64 {
        self.currents(x).0
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.pol = if text(&params, "type", "npn") == "pnp" {
            -1.0
        } else {
            1.0
        };
        self.is = p(&params, "IS", 1e-14).max(1e-40);
        self.bf = p(&params, "BF", 100.0).max(1e-3);
        self.br = p(&params, "BR", 1.0).max(1e-3);
        self.vtf = p(&params, "NF", 1.0) * VT_300K;
        self.vtr = p(&params, "NR", 1.0) * VT_300K;
        self.vaf = p(&params, "VAF", 0.0);
        self.vcrit = self.vtf * (self.vtf / (std::f64::consts::SQRT_2 * self.is)).ln();
        self.params = params;
        Ok(())
    }
}

// ----------------------------------------------------------------------------- M
/// MOSFET nível 1 (Shichman-Hodges). Nós: D, G, S (corpo ligado ao source).
pub struct Mosfet {
    name: String,
    idx: Vec<i32>,
    params: Params,
    pol: f64,
    vt: f64,
    kp: f64,
    lambda: f64,
    vgs: f64,
    vds: f64,
}

impl Mosfet {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = Mosfet {
            name,
            idx,
            params: Params::new(),
            pol: 1.0,
            vt: 2.0,
            kp: 0.1,
            lambda: 0.0,
            vgs: 0.0,
            vds: 0.0,
        };
        e.set_params(params)?;
        Ok(e)
    }

    /// (id, gm, gds) para vds ≥ 0.
    fn ids(vgs: f64, vds: f64, vt: f64, kp: f64, lam: f64) -> (f64, f64, f64) {
        let vov = vgs - vt;
        if vov <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        if vds < vov {
            let i = kp * (vov * vds - vds * vds / 2.0) * (1.0 + lam * vds);
            let gm = kp * vds * (1.0 + lam * vds);
            let gds =
                kp * (vov - vds) * (1.0 + lam * vds) + kp * (vov * vds - vds * vds / 2.0) * lam;
            (i, gm, gds)
        } else {
            (
                kp / 2.0 * vov * vov * (1.0 + lam * vds),
                kp * vov * (1.0 + lam * vds),
                kp / 2.0 * vov * vov * lam,
            )
        }
    }
}

impl Element for Mosfet {
    common!("M");
    fn nonlinear(&self) -> bool {
        true
    }
    fn static_matrix(&self) -> bool {
        false
    }
    fn stamp(&mut self, ctx: &mut Ctx) {
        let pol = self.pol;
        let (d, g, s) = (self.idx[0], self.idx[1], self.idx[2]);
        let (vd, vg, vs) = (ctx.v(d), ctx.v(g), ctx.v(s));
        let (mut vgs, mut vds) = (pol * (vg - vs), pol * (vd - vs));
        let mut lim = false;
        if (vgs - self.vgs).abs() > 1.0 {
            vgs = self.vgs + (vgs - self.vgs).signum();
            lim = true;
        }
        if (vds - self.vds).abs() > 2.0 {
            vds = self.vds + 2.0 * (vds - self.vds).signum();
            lim = true;
        }
        ctx.limited |= lim;
        self.vgs = vgs;
        self.vds = vds;
        let (mut i, mut jd) = if vds >= 0.0 {
            let (i, gm, gds) = Self::ids(vgs, vds, self.vt, self.kp, self.lambda);
            (i, [gds, gm, -(gm + gds)])
        } else {
            let (i2, gm, gds) = Self::ids(vgs - vds, -vds, self.vt, self.kp, self.lambda);
            (-i2, [gm + gds, -gm, -gds])
        };
        let gmin = 1e-12;
        jd[0] += gmin;
        jd[2] -= gmin;
        i += gmin * vds;
        let vreal = [vd, vg, vs];
        let vlim = [vs + pol * vds, vs + pol * vgs, vs];
        let cur_d = pol * i + (0..3).map(|k| jd[k] * (vreal[k] - vlim[k])).sum::<f64>();
        let jac = [jd, [0.0; 3], [-jd[0], -jd[1], -jd[2]]];
        ctx.nonlinear(&[d, g, s], &[cur_d, 0.0, -cur_d], &jac);
    }
    fn init_iteration(&mut self, x: &[f64]) {
        let (d, g, s) = (vx(x, self.idx[0]), vx(x, self.idx[1]), vx(x, self.idx[2]));
        self.vgs = self.pol * (g - s);
        self.vds = self.pol * (d - s);
    }
    fn current(&self, x: &[f64]) -> f64 {
        let (d, g, s) = (vx(x, self.idx[0]), vx(x, self.idx[1]), vx(x, self.idx[2]));
        let (vgs, vds) = (self.pol * (g - s), self.pol * (d - s));
        if vds >= 0.0 {
            self.pol * Self::ids(vgs, vds, self.vt, self.kp, self.lambda).0
        } else {
            -self.pol * Self::ids(vgs - vds, -vds, self.vt, self.kp, self.lambda).0
        }
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.pol = if text(&params, "type", "nmos") == "pmos" {
            -1.0
        } else {
            1.0
        };
        self.vt = self.pol * p(&params, "VTO", 2.0);
        self.kp = p(&params, "KP", 0.1);
        self.lambda = p(&params, "LAMBDA", 0.0);
        self.params = params;
        Ok(())
    }
}

/// Primitivos conhecidos: tipo → número de nós (`None` = definido pelo elemento, como no MCU).
pub fn element_types() -> &'static [(&'static str, Option<usize>, &'static str)] {
    &[
        ("R", Some(2), "Resistor. nós [a,b]. params: R"),
        (
            "C",
            Some(2),
            "Capacitor. nós [a,b]. params: C, IC (opcional)",
        ),
        ("L", Some(2), "Indutor. nós [a,b]. params: L, IC (opcional)"),
        (
            "V",
            Some(2),
            "Fonte de tensão. nós [+,-]. params: wave {type: dc|sine|pulse|pwl, ...}",
        ),
        (
            "I",
            Some(2),
            "Fonte de corrente (sai de a, entra em b por dentro da fonte). nós [a,b]. params: wave",
        ),
        (
            "D",
            Some(2),
            "Diodo. nós [anodo,catodo]. params: IS, N, BV, IBV, NBV",
        ),
        (
            "SW",
            Some(2),
            "Chave manual. nós [a,b]. params: closed (0/1), RON, ROFF",
        ),
        (
            "VSW",
            Some(4),
            "Chave por tensão |V(cp,cn)|. nós [a,b,cp,cn]. params: VT, VH, RON, ROFF, INV (1 = NF)",
        ),
        (
            "E",
            Some(4),
            "Fonte de tensão controlada por tensão. nós [a,b,cp,cn]. params: gain",
        ),
        (
            "G",
            Some(4),
            "Fonte de corrente controlada por tensão. nós [a,b,cp,cn]. params: gm",
        ),
        (
            "Q",
            Some(3),
            "BJT. nós [C,B,E]. params: type (npn|pnp), IS, BF, BR, NF, NR, VAF",
        ),
        (
            "M",
            Some(3),
            "MOSFET nível 1. nós [D,G,S]. params: type (nmos|pmos), VTO, KP, LAMBDA",
        ),
        (
            "LCD",
            Some(13),
            "Controlador de LCD alfanumérico HD44780 (só entradas). nós [VSS,VDD,RS,RW,E,D0..D7]. params: cols, rows",
        ),
        (
            "LOGIC",
            None,
            "Porta lógica ou flip-flop. nós: entradas e depois saídas. params: func (and|or|nand|nor|xor|xnor|not|buf|dff|jkff|tff|srlatch|counter4|bcd7seg), VDD, ROUT",
        ),
        (
            "XFMR",
            Some(4),
            "Transformador (indutores acoplados). nós [P1,P2,S1,S2]. params: L1, L2, k, R1, R2 (resistência dos enrolamentos)",
        ),
        (
            "TIMER555",
            Some(8),
            "Temporizador 555. nós [GND,TRIG,OUT,RST,CV,THR,DIS,VCC]. params: ROUT",
        ),
        (
            "SERVO",
            Some(3),
            "Servo de modelismo: lê o pulso em SIG (1 ms = 0°, 2 ms = 180°). nós [SIG,VCC,GND]. params: VTH, RSUP",
        ),
        (
            "MCU",
            None,
            "Microcontrolador emulado. nós: pinos de I/O na ordem do núcleo. params: core, firmware (.hex/.c), fosc, VDD",
        ),
    ]
}

pub fn node_count(kind: &str) -> Option<Option<usize>> {
    element_types()
        .iter()
        .find(|(k, _, _)| *k == kind)
        .map(|(_, n, _)| *n)
}
