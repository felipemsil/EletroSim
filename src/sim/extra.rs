//! Elementos especiais: transformador (`XFMR`), temporizador 555 (`TIMER555`) e servo (`SERVO`).
//!
//! - `XFMR` [P1, P2, S1, S2]: dois indutores acoplados (L1, L2, k) com a resistência de cada
//!   enrolamento (R1, R2). Não passa DC, como o real.
//! - `TIMER555` [GND, TRIG, OUT, RST, CV, THR, DIS, VCC]: comparadores em 2/3 e 1/3 da tensão
//!   em CV (divisor interno de 3 × 5 kΩ), latch SR, saída de VCC − 1,5 V / 0,1 V e
//!   transistor de descarga. Como as portas lógicas, o latch muda depois de cada passo aceito.
//! - `SERVO` [SIG, VCC, GND]: lê a largura do pulso alto em SIG (1 ms → 0°, 2 ms → 180°).
use super::elements::{Ctx, Element, Method, Mode, Params};
use super::wave::num;
use std::any::Any;

#[inline]
fn vx(x: &[f64], n: i32) -> f64 {
    if n < 0 { 0.0 } else { x[n as usize] }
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

// ------------------------------------------------------------------ transformador

pub struct Transformer {
    name: String,
    idx: Vec<i32>,
    params: Params,
    l1: f64,
    l2: f64,
    m: f64,
    rw: [f64; 2],
    br: [i32; 2],
    i_prev: [f64; 2],
    v_prev: [f64; 2],
}

impl Transformer {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = Transformer {
            name,
            idx,
            params: Params::new(),
            l1: 1.0,
            l2: 1.0,
            m: 0.0,
            rw: [1e-3; 2],
            br: [-1, -1],
            i_prev: [0.0; 2],
            v_prev: [0.0; 2],
        };
        e.set_params(params)?;
        Ok(e)
    }
    fn scale(ctx: &Ctx) -> f64 {
        if ctx.method == Method::Trap {
            2.0 / ctx.h
        } else {
            1.0 / ctx.h
        }
    }
}

impl Element for Transformer {
    common!("XFMR");
    fn n_branches(&self) -> usize {
        2
    }
    fn set_branch(&mut self, br: usize) {
        self.br = [br as i32, br as i32 + 1];
    }
    fn branch(&self) -> Option<usize> {
        Some(self.br[0] as usize)
    }
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        let ls = [[self.l1, self.m], [self.m, self.l2]];
        for w in 0..2 {
            let (a, b, k) = (self.idx[2 * w], self.idx[2 * w + 1], self.br[w]);
            ctx.add(a, k, 1.0);
            ctx.add(b, k, -1.0);
            ctx.add(k, a, 1.0);
            ctx.add(k, b, -1.0);
            ctx.add(k, k, -self.rw[w]);
            if ctx.mode == Mode::Tran {
                let s = Self::scale(ctx);
                for o in 0..2 {
                    ctx.add(k, self.br[o], -s * ls[w][o]);
                }
            }
        }
    }
    fn stamp_rhs(&mut self, ctx: &mut Ctx) {
        if ctx.mode != Mode::Tran {
            return;
        }
        let s = Self::scale(ctx);
        let ls = [[self.l1, self.m], [self.m, self.l2]];
        for w in 0..2 {
            let flux = ls[w][0] * self.i_prev[0] + ls[w][1] * self.i_prev[1];
            let veq = -s * flux
                - if ctx.method == Method::Trap {
                    self.v_prev[w]
                } else {
                    0.0
                };
            ctx.rhs(self.br[w], veq);
        }
    }
    fn accept(&mut self, x: &[f64], _mode: Mode, _h: f64) {
        for w in 0..2 {
            self.i_prev[w] = x[self.br[w] as usize];
            // tensão na parte indutiva (sem a queda na resistência do fio)
            self.v_prev[w] =
                vx(x, self.idx[2 * w]) - vx(x, self.idx[2 * w + 1]) - self.rw[w] * self.i_prev[w];
        }
    }
    fn current(&self, x: &[f64]) -> f64 {
        x[self.br[0] as usize]
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.l1 = num(params.get("L1"), 1.0).max(1e-12);
        self.l2 = num(params.get("L2"), 1.0).max(1e-12);
        let k = num(params.get("k"), 0.999).clamp(0.0, 0.999_999);
        self.m = k * (self.l1 * self.l2).sqrt();
        self.rw = [
            num(params.get("R1"), 1e-3).max(1e-6),
            num(params.get("R2"), 1e-3).max(1e-6),
        ];
        self.params = params;
        Ok(())
    }
    fn state(&self) -> Vec<f64> {
        vec![
            self.v_prev[0],
            self.v_prev[1],
            self.i_prev[0],
            self.i_prev[1],
        ]
    }
    fn set_state(&mut self, s: &[f64]) {
        if s.len() == 4 {
            self.v_prev = [s[0], s[1]];
            self.i_prev = [s[2], s[3]];
        }
    }
}

// ------------------------------------------------------------------ 555

const R555: f64 = 5e3;

pub struct Timer555 {
    name: String,
    idx: Vec<i32>,
    params: Params,
    rout: f64,
    q: bool,
    vcc: f64,
    changed: bool,
}

impl Timer555 {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        if idx.len() != 8 {
            return Err(format!(
                "{name}: o 555 tem 8 nós [GND, TRIG, OUT, RST, CV, THR, DIS, VCC]"
            ));
        }
        let mut e = Timer555 {
            name,
            idx,
            params: Params::new(),
            rout: 10.0,
            q: false,
            vcc: 0.0,
            changed: false,
        };
        e.set_params(params)?;
        Ok(e)
    }
    pub fn output_high(&self) -> bool {
        self.q
    }

    fn n(&self, k: usize) -> i32 {
        self.idx[k]
    }
}

impl Element for Timer555 {
    fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    common!("TIMER555");
    fn static_matrix(&self) -> bool {
        false
    }
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        let (gnd, out, cv, dis, vcc) = (self.n(0), self.n(2), self.n(4), self.n(6), self.n(7));
        // divisor interno: VCC –5k– CV –10k– GND
        ctx.g(vcc, cv, 1.0 / R555);
        ctx.g(cv, gnd, 0.5 / R555);
        // corrente de repouso (~3 mA a 5 V)
        ctx.g(vcc, gnd, 1.0 / 1.7e3);
        ctx.g(out, gnd, 1.0 / self.rout);
        ctx.g(dis, gnd, if self.q { 1e-9 } else { 1.0 / 10.0 });
    }
    fn stamp_rhs(&mut self, ctx: &mut Ctx) {
        let level = if self.q {
            (self.vcc - 1.5).max(0.0)
        } else {
            0.1
        };
        ctx.i(self.n(0), self.n(2), level / self.rout);
    }
    fn accept(&mut self, x: &[f64], _mode: Mode, _h: f64) {
        let g = vx(x, self.n(0));
        let idx = self.idx.clone();
        let v = |k: usize| vx(x, idx[k]) - g;
        self.vcc = v(7);
        let upper = v(4);
        let lower = upper / 2.0;
        let old = self.q;
        if v(3) < 0.7 {
            self.q = false;
        } else if v(1) < lower {
            self.q = true;
        } else if v(5) > upper {
            self.q = false;
        }
        if old != self.q {
            self.changed = true;
        }
    }
    fn max_timestep(&self) -> Option<f64> {
        Some(20e-6)
    }
    fn current(&self, x: &[f64]) -> f64 {
        let g = vx(x, self.n(0));
        let level = if self.q {
            (self.vcc - 1.5).max(0.0)
        } else {
            0.1
        };
        (level - (vx(x, self.n(2)) - g)) / self.rout
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.rout = num(params.get("ROUT"), 10.0).max(1e-3);
        self.params = params;
        Ok(())
    }
    fn state(&self) -> Vec<f64> {
        vec![self.q as u8 as f64, self.vcc]
    }
    fn set_state(&mut self, s: &[f64]) {
        if s.len() == 2 {
            self.q = s[0] >= 0.5;
            self.vcc = s[1];
        }
    }
}

// ------------------------------------------------------------------ servo

pub struct Servo {
    name: String,
    idx: Vec<i32>,
    params: Params,
    high: bool,
    t: f64,
    rise: f64,
    /// ângulo em graus (0–180)
    pub angle: f64,
    vth: f64,
    rsup: f64,
}

impl Servo {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let mut e = Servo {
            name,
            idx,
            params: Params::new(),
            high: false,
            t: 0.0,
            rise: 0.0,
            angle: 90.0,
            vth: 1.5,
            rsup: 500.0,
        };
        e.set_params(params)?;
        Ok(e)
    }
}

impl Element for Servo {
    common!("SERVO");
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        let (sig, vcc, gnd) = (self.idx[0], self.idx[1], self.idx[2]);
        ctx.g(sig, gnd, 1e-6);
        ctx.g(vcc, gnd, 1.0 / self.rsup);
    }
    fn accept(&mut self, x: &[f64], mode: Mode, h: f64) {
        if mode != Mode::Tran {
            return;
        }
        self.t += h;
        let v = vx(x, self.idx[0]) - vx(x, self.idx[2]);
        let now = v > self.vth;
        if now && !self.high {
            self.rise = self.t;
        } else if !now && self.high {
            let w = self.t - self.rise;
            if (0.3e-3..=3e-3).contains(&w) {
                self.angle = ((w - 1e-3) / 1e-3 * 180.0).clamp(0.0, 180.0);
            }
        }
        self.high = now;
    }
    fn max_timestep(&self) -> Option<f64> {
        Some(20e-6)
    }
    fn current(&self, x: &[f64]) -> f64 {
        (vx(x, self.idx[1]) - vx(x, self.idx[2])) / self.rsup
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.vth = num(params.get("VTH"), 1.5);
        self.rsup = num(params.get("RSUP"), 500.0).max(1.0);
        self.params = params;
        Ok(())
    }
    fn state(&self) -> Vec<f64> {
        vec![self.high as u8 as f64, self.t, self.rise, self.angle]
    }
    fn set_state(&mut self, s: &[f64]) {
        if s.len() == 4 {
            self.high = s[0] >= 0.5;
            self.t = s[1];
            self.rise = s[2];
            self.angle = s[3];
        }
    }
}
