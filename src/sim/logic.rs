//! Portas lógicas e flip-flops (elemento `LOGIC`).
//!
//! Cada entrada é alta impedância e é lida com histerese (limiar VDD/2 ± 10 % de VDD).
//! Cada saída é uma fonte de 0 V ou VDD com resistência de saída `ROUT` (equivalente de Norton).
//! As saídas mudam depois de cada passo aceito, então cada porta atrasa um passo de tempo,
//! como um atraso de propagação. No ponto de operação o solver repete até as saídas pararem.
//!
//! Funções (`func`) e ordem dos nós:
//! - `and`, `or`, `nand`, `nor`, `xor`, `xnor`: [E1, E2, …, S] (2 ou mais entradas)
//! - `not`, `buf`: [E, S]
//! - `dff`: [D, CLK, Q, /Q] — copia D na subida do clock
//! - `jkff`: [J, K, CLK, Q, /Q] — na subida: 00 mantém, 10 liga, 01 desliga, 11 inverte
//! - `tff`: [T, CLK, Q, /Q] — inverte na subida do clock quando T = 1
//! - `srlatch`: [S, R, Q, /Q] — S liga, R desliga (S e R juntos: Q = 0)
//! - `counter4`: [CLK, RST, Q0, Q1, Q2, Q3] — conta na subida do clock; RST = 1 zera
//! - `dffsr`: [D, CLK, /PRE, /CLR, Q, /Q] — flip-flop D com preset e clear ativos em 0 (74HC74)
//! - `bcd7seg`: [A, B, C, D, LT, BI, LE, a, b, c, d, e, f, g] — decodificador BCD para 7 segmentos
//!   (CD4511): LT = 0 acende tudo, BI = 0 apaga, LE = 1 trava o número; acima de 9 apaga
use super::elements::{Ctx, Element, Mode, Params};
use super::wave::num;
use serde_json::Value;
use std::any::Any;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Func {
    And,
    Or,
    Nand,
    Nor,
    Xor,
    Xnor,
    Not,
    Buf,
    Dff,
    Jkff,
    Tff,
    SrLatch,
    Counter4,
    Bcd7seg,
    DffSr,
}

impl Func {
    fn parse(s: &str) -> Option<Func> {
        Some(match s {
            "and" => Func::And,
            "or" => Func::Or,
            "nand" => Func::Nand,
            "nor" => Func::Nor,
            "xor" => Func::Xor,
            "xnor" => Func::Xnor,
            "not" => Func::Not,
            "buf" => Func::Buf,
            "dff" => Func::Dff,
            "jkff" => Func::Jkff,
            "tff" => Func::Tff,
            "srlatch" => Func::SrLatch,
            "counter4" => Func::Counter4,
            "bcd7seg" => Func::Bcd7seg,
            "dffsr" => Func::DffSr,
            _ => return None,
        })
    }
    /// (entradas, saídas); `None` em entradas = qualquer número a partir de 2.
    fn shape(self) -> (Option<usize>, usize) {
        match self {
            Func::And | Func::Or | Func::Nand | Func::Nor | Func::Xor | Func::Xnor => (None, 1),
            Func::Not | Func::Buf => (Some(1), 1),
            Func::Dff => (Some(2), 2),
            Func::Jkff => (Some(3), 2),
            Func::Tff => (Some(2), 2),
            Func::SrLatch => (Some(2), 2),
            Func::Counter4 => (Some(2), 4),
            Func::Bcd7seg => (Some(7), 7),
            Func::DffSr => (Some(4), 2),
        }
    }
}

pub struct Logic {
    name: String,
    idx: Vec<i32>,
    params: Params,
    func: Func,
    n_in: usize,
    vdd: f64,
    rout: f64,
    inputs: Vec<bool>,
    clk_prev: bool,
    primed: bool,
    /// estado interno: Q (flip-flops) ou contagem (contador)
    q: u8,
    pub outputs: Vec<bool>,
    changed: bool,
}

impl Logic {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let f = params
            .get("func")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        let func =
            Func::parse(&f).ok_or_else(|| format!("{name}: função lógica desconhecida {f:?}"))?;
        let (ins, outs) = func.shape();
        let n_in = idx.len().saturating_sub(outs);
        match ins {
            Some(k) if k != n_in => {
                return Err(format!(
                    "{name}: {f} espera {} nós, recebeu {}",
                    k + outs,
                    idx.len()
                ));
            }
            None if n_in < 2 => {
                return Err(format!("{name}: {f} precisa de pelo menos 2 entradas"));
            }
            _ => {}
        }
        let mut e = Logic {
            name,
            idx,
            params: Params::new(),
            func,
            n_in,
            vdd: 5.0,
            rout: 25.0,
            inputs: vec![false; n_in],
            clk_prev: false,
            primed: false,
            q: 0,
            outputs: vec![false; outs],
            changed: false,
        };
        e.set_params(params)?;
        e.compute();
        Ok(e)
    }

    fn compute(&mut self) {
        let i = &self.inputs;
        let ones = i.iter().filter(|b| **b).count();
        let new: Vec<bool> = match self.func {
            Func::And => vec![ones == i.len()],
            Func::Or => vec![ones > 0],
            Func::Nand => vec![ones != i.len()],
            Func::Nor => vec![ones == 0],
            Func::Xor => vec![ones % 2 == 1],
            Func::Xnor => vec![ones % 2 == 0],
            Func::Not => vec![!i[0]],
            Func::Buf => vec![i[0]],
            Func::SrLatch => {
                if i[1] {
                    self.q = 0;
                } else if i[0] {
                    self.q = 1;
                }
                let both = i[0] && i[1];
                vec![self.q == 1, self.q == 0 && !both]
            }
            Func::Counter4 => (0..4).map(|b| self.q >> b & 1 == 1).collect(),
            Func::Bcd7seg => {
                if !i[6] {
                    self.q = i[0] as u8 | (i[1] as u8) << 1 | (i[2] as u8) << 2 | (i[3] as u8) << 3;
                }
                // segmentos a..g de 0 a 9 (bit 0 = a)
                const SEG: [u8; 10] = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f];
                let bits = if !i[4] {
                    0x7f
                } else if !i[5] {
                    0
                } else {
                    SEG.get(self.q as usize).copied().unwrap_or(0)
                };
                (0..7).map(|b| bits >> b & 1 == 1).collect()
            }
            Func::Dff | Func::Jkff | Func::Tff => vec![self.q == 1, self.q == 0],
            Func::DffSr => {
                let (pre, clr) = (!i[2], !i[3]);
                if pre && clr {
                    vec![true, true]
                } else {
                    if pre {
                        self.q = 1;
                    } else if clr {
                        self.q = 0;
                    }
                    vec![self.q == 1, self.q == 0]
                }
            }
        };
        if new != self.outputs {
            self.outputs = new;
            self.changed = true;
        }
    }

    fn clock_edge(&mut self) {
        let i = self.inputs.clone();
        match self.func {
            Func::Dff => self.q = i[0] as u8,
            Func::DffSr => {
                if i[2] && i[3] {
                    self.q = i[0] as u8
                }
            }
            Func::Jkff => {
                self.q = match (i[0], i[1]) {
                    (false, false) => self.q,
                    (true, false) => 1,
                    (false, true) => 0,
                    (true, true) => 1 - self.q,
                }
            }
            Func::Tff => {
                if i[0] {
                    self.q = 1 - self.q
                }
            }
            Func::Counter4 => self.q = (self.q + 1) & 0x0f,
            _ => {}
        }
    }

    fn clk_index(&self) -> Option<usize> {
        match self.func {
            Func::Dff | Func::Tff | Func::DffSr => Some(1),
            Func::Jkff => Some(2),
            Func::Counter4 => Some(0),
            _ => None,
        }
    }
}

impl Element for Logic {
    fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn kind(&self) -> &'static str {
        "LOGIC"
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
    fn stamp_matrix(&self, ctx: &mut Ctx) {
        let g = 1.0 / self.rout;
        for k in 0..self.outputs.len() {
            ctx.add(self.idx[self.n_in + k], self.idx[self.n_in + k], g);
        }
    }
    fn stamp_rhs(&mut self, ctx: &mut Ctx) {
        let g = 1.0 / self.rout;
        for (k, on) in self.outputs.iter().enumerate() {
            if *on {
                ctx.rhs(self.idx[self.n_in + k], g * self.vdd);
            }
        }
    }
    fn accept(&mut self, x: &[f64], _mode: Mode, _h: f64) {
        let vt = self.vdd / 2.0;
        let vh = 0.1 * self.vdd;
        for k in 0..self.n_in {
            let n = self.idx[k];
            let v = if n < 0 { 0.0 } else { x[n as usize] };
            if v > vt + vh {
                self.inputs[k] = true;
            } else if v < vt - vh {
                self.inputs[k] = false;
            }
        }
        if self.func == Func::Counter4 && self.inputs[1] {
            self.q = 0;
        } else if let Some(c) = self.clk_index() {
            let clk = self.inputs[c];
            if self.primed && clk && !self.clk_prev {
                self.clock_edge();
            }
            self.clk_prev = clk;
        }
        self.primed = true;
        self.compute();
    }
    fn current(&self, x: &[f64]) -> f64 {
        // corrente que sai pela primeira saída
        let n = self.idx[self.n_in];
        let v = if n < 0 { 0.0 } else { x[n as usize] };
        let target = if self.outputs[0] { self.vdd } else { 0.0 };
        (target - v) / self.rout
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        let vdd = num(params.get("VDD"), 5.0);
        self.vdd = if vdd > 0.0 { vdd } else { 5.0 };
        self.rout = num(params.get("ROUT"), 25.0).max(1e-3);
        self.params = params;
        Ok(())
    }
    fn state(&self) -> Vec<f64> {
        let mut s = vec![
            self.q as f64,
            self.clk_prev as u8 as f64,
            self.primed as u8 as f64,
        ];
        s.extend(self.inputs.iter().map(|b| *b as u8 as f64));
        s
    }
    fn set_state(&mut self, s: &[f64]) {
        if s.len() >= 3 + self.n_in {
            self.q = s[0] as u8;
            self.clk_prev = s[1] >= 0.5;
            self.primed = s[2] >= 0.5;
            for k in 0..self.n_in {
                self.inputs[k] = s[3 + k] >= 0.5;
            }
            self.compute();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Func;
    #[test]
    fn shapes() {
        assert_eq!(Func::parse("jkff").unwrap().shape(), (Some(3), 2));
        assert!(Func::parse("xyz").is_none());
    }
}
