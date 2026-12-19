//! Máquina virtual que executa o sketch compilado, com o relógio do Arduino.
use std::sync::Arc as Rc;

/// Valor em tempo de execução.
#[derive(Clone, Debug)]
pub enum V {
    I(i64),
    /// char (imprime como caractere)
    C(i64),
    F(f64),
    S(Rc<str>),
    /// vetor (índice no heap)
    A(u32),
    /// objeto de biblioteca (Serial, Servo, LCD…)
    O(u32),
    /// referência a função (para attachInterrupt)
    Fn(u32),
}

impl V {
    pub fn int(&self) -> i64 {
        match self {
            V::I(v) | V::C(v) => *v,
            V::F(f) => *f as i64,
            V::S(s) => s.trim().parse::<f64>().map(|f| f as i64).unwrap_or(0),
            V::A(k) | V::O(k) | V::Fn(k) => *k as i64,
        }
    }
    pub fn float(&self) -> f64 {
        match self {
            V::I(v) | V::C(v) => *v as f64,
            V::F(f) => *f,
            V::S(s) => s.trim().parse().unwrap_or(0.0),
            _ => 0.0,
        }
    }
    pub fn truthy(&self) -> bool {
        match self {
            V::I(v) | V::C(v) => *v != 0,
            V::F(f) => *f != 0.0,
            V::S(s) => !s.is_empty(),
            _ => true,
        }
    }
}

/// Tipo de armazenamento (para converter ao guardar).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tc {
    Bool,
    Char,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Str,
    Any,
}

impl Tc {
    pub fn zero(self) -> V {
        match self {
            Tc::F32 | Tc::F64 => V::F(0.0),
            Tc::Str => V::S(Rc::from("")),
            Tc::Char => V::C(0),
            _ => V::I(0),
        }
    }
    pub fn size(self) -> i64 {
        match self {
            Tc::Bool | Tc::Char | Tc::I8 | Tc::U8 => 1,
            Tc::I16 | Tc::U16 => 2,
            Tc::I64 | Tc::U64 | Tc::F64 => 8,
            _ => 4,
        }
    }
}

pub fn fmt_float(f: f64, dec: usize) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    format!("{f:.dec$}")
}

pub fn to_text(v: &V) -> String {
    match v {
        V::I(i) => i.to_string(),
        V::C(c) => char::from_u32(*c as u8 as u32).unwrap_or('?').to_string(),
        V::F(f) => fmt_float(*f, 2),
        V::S(s) => s.to_string(),
        V::A(_) | V::O(_) | V::Fn(_) => String::new(),
    }
}

pub fn conv(v: V, tc: Tc) -> V {
    match tc {
        Tc::Any => v,
        Tc::Bool => V::I(v.truthy() as i64),
        Tc::Char => V::C(v.int() as u8 as i64),
        Tc::I8 => V::I(v.int() as i8 as i64),
        Tc::U8 => V::I(v.int() as u8 as i64),
        Tc::I16 => V::I(v.int() as i16 as i64),
        Tc::U16 => V::I(v.int() as u16 as i64),
        Tc::I32 => V::I(v.int() as i32 as i64),
        Tc::U32 => V::I(v.int() as u32 as i64),
        Tc::I64 => V::I(v.int()),
        Tc::U64 => V::I(v.int()),
        Tc::F32 => V::F(v.float() as f32 as f64),
        Tc::F64 => V::F(v.float()),
        Tc::Str => match v {
            V::S(_) => v,
            V::A(_) | V::O(_) | V::Fn(_) => v,
            o => V::S(Rc::from(to_text(&o))),
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bop {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

#[derive(Clone, Debug)]
pub enum Op {
    PushI(i64),
    PushC(i64),
    PushF(f64),
    PushS(u32),
    Fn(u32),
    PushA(u32),
    PushO(u32),
    LoadG(u32),
    StoreG(u32, Tc),
    LoadL(u32),
    StoreL(u32, Tc),
    /// arr idx → elem
    LoadIdx(u32),
    /// arr idx v → v
    StoreIdx(u32),
    IncG(u32, Tc, i64, bool),
    IncL(u32, Tc, i64, bool),
    IncIdx(i64, bool, u32),
    /// reinicia o vetor do heap com n valores da pilha
    InitArr(u32, u32),
    Bin(Bop),
    Neg,
    Not,
    BitNot,
    Cast(Tc),
    Truthy,
    Jmp(u32),
    Jz(u32),
    Jnz(u32),
    Dup,
    Dup2,
    Pop,
    Call(u32, u8),
    Native(u16, u8),
    Ret,
    Halt,
}

pub struct FuncInfo {
    pub name: String,
    pub addr: u32,
    pub params: Vec<Tc>,
    pub nlocals: u32,
}

pub struct Arr {
    pub tc: Tc,
    pub data: Vec<V>,
}

struct Frame {
    ret: u32,
    base: u32,
    isr: bool,
}

pub struct Program {
    pub code: Vec<Op>,
    pub strs: Vec<Rc<str>>,
    pub funcs: Vec<FuncInfo>,
    pub nglobals: u32,
    pub global_tc: Vec<Tc>,
    pub arrays: Vec<(Tc, usize)>,
    pub lines: Vec<u32>,
}

/// O que a VM precisa do lado da placa.
pub trait Host {
    fn native(&mut self, vm: &mut Vm, id: u16, args: Vec<V>) -> Result<V, String>;
}

pub struct Vm {
    pub prog: Rc<Program>,
    pub globals: Vec<V>,
    pub stack: Vec<V>,
    locals: Vec<V>,
    frames: Vec<Frame>,
    pub pc: u32,
    pub arrays: Vec<Arr>,
    /// relógio do sketch (s)
    pub t: f64,
    /// dormindo em delay() até este instante
    pub wake: f64,
    /// tempo gasto por instrução da VM
    pub op_time: f64,
    pub error: Option<String>,
    pub irq_enabled: bool,
    pub pending_isr: Vec<u32>,
    in_isr: bool,
}

impl Vm {
    pub fn new(prog: Program, op_time: f64) -> Vm {
        let arrays = prog
            .arrays
            .iter()
            .map(|&(tc, n)| Arr {
                tc,
                data: vec![tc.zero(); n],
            })
            .collect();
        let globals = prog.global_tc.iter().map(|tc| tc.zero()).collect();
        Vm {
            prog: Rc::new(prog),
            globals,
            stack: Vec::new(),
            locals: Vec::new(),
            frames: Vec::new(),
            pc: 0,
            arrays,
            t: 0.0,
            wake: 0.0,
            op_time,
            error: None,
            irq_enabled: true,
            pending_isr: Vec::new(),
            in_isr: false,
        }
    }

    pub fn line(&self) -> u32 {
        self.prog
            .lines
            .get(self.pc.saturating_sub(1) as usize)
            .copied()
            .unwrap_or(0)
    }

    fn pop(&mut self) -> V {
        self.stack.pop().unwrap_or(V::I(0))
    }

    fn fail(&mut self, msg: String) {
        let line = self.line();
        self.error = Some(if line > 0 {
            format!("linha {line}: {msg}")
        } else {
            msg
        });
    }

    fn enter(&mut self, f: u32, argc: usize, isr: bool) -> Result<(), String> {
        if self.frames.len() > 400 {
            return Err("chamadas demais aninhadas (recursão sem fim?)".into());
        }
        let prog = self.prog.clone();
        let info = &prog.funcs[f as usize];
        let base = self.locals.len();
        self.locals
            .resize(base + info.nlocals.max(argc as u32) as usize, V::I(0));
        for k in (0..argc).rev() {
            let v = self.pop();
            let tc = info.params.get(k).copied().unwrap_or(Tc::Any);
            self.locals[base + k] = conv(v, tc);
        }
        self.frames.push(Frame {
            ret: self.pc,
            base: base as u32,
            isr,
        });
        self.pc = info.addr;
        Ok(())
    }

    /// Executa até `until` (s) ou até dormir.
    pub fn run<H: Host>(&mut self, host: &mut H, until: f64) {
        while self.t < until && self.error.is_none() {
            if !self.in_isr && self.irq_enabled && !self.pending_isr.is_empty() {
                let f = self.pending_isr.remove(0);
                if let Err(e) = self.enter(f, 0, true) {
                    self.fail(e);
                    return;
                }
                self.in_isr = true;
                continue;
            }
            if self.wake > self.t && !self.in_isr {
                self.t = self.wake.min(until);
                continue;
            }
            if let Err(e) = self.step(host) {
                self.fail(e);
                return;
            }
        }
    }

    fn step<H: Host>(&mut self, host: &mut H) -> Result<(), String> {
        let prog = self.prog.clone();
        let mut n = 0;
        // executa um lote curto antes de olhar o relógio de novo
        while n < 64 {
            n += 1;
            let op = &prog.code[self.pc as usize];
            self.pc += 1;
            self.t += self.op_time;
            match op {
                Op::PushI(v) => self.stack.push(V::I(*v)),
                Op::PushC(v) => self.stack.push(V::C(*v)),
                Op::PushF(v) => self.stack.push(V::F(*v)),
                Op::PushS(k) => self.stack.push(V::S(prog.strs[*k as usize].clone())),
                Op::Fn(f) => self.stack.push(V::Fn(*f)),
                Op::PushA(h) => self.stack.push(V::A(*h)),
                Op::PushO(h) => self.stack.push(V::O(*h)),
                Op::LoadG(k) => self.stack.push(self.globals[*k as usize].clone()),
                Op::StoreG(k, tc) => {
                    let v = conv(self.pop(), *tc);
                    self.globals[*k as usize] = v.clone();
                    self.stack.push(v);
                }
                Op::LoadL(k) => {
                    let b = self.frames.last().map(|f| f.base).unwrap_or(0);
                    self.stack.push(self.locals[(b + k) as usize].clone());
                }
                Op::StoreL(k, tc) => {
                    let b = self.frames.last().map(|f| f.base).unwrap_or(0);
                    let v = conv(self.pop(), *tc);
                    self.locals[(b + k) as usize] = v.clone();
                    self.stack.push(v);
                }
                Op::LoadIdx(line) => {
                    let i = self.pop().int();
                    let a = self.pop();
                    let v = self.elem(&a, i, *line)?;
                    self.stack.push(v);
                }
                Op::StoreIdx(line) => {
                    let v = self.pop();
                    let i = self.pop().int();
                    let a = self.pop();
                    let v = self.set_elem(&a, i, v, *line)?;
                    self.stack.push(v);
                }
                Op::IncG(k, tc, d, post) => {
                    let old = self.globals[*k as usize].clone();
                    let new = conv(inc(&old, *d), *tc);
                    self.globals[*k as usize] = new.clone();
                    self.stack.push(if *post { old } else { new });
                }
                Op::IncL(k, tc, d, post) => {
                    let b = self.frames.last().map(|f| f.base).unwrap_or(0) as usize;
                    let old = self.locals[b + *k as usize].clone();
                    let new = conv(inc(&old, *d), *tc);
                    self.locals[b + *k as usize] = new.clone();
                    self.stack.push(if *post { old } else { new });
                }
                Op::IncIdx(d, post, line) => {
                    let i = self.pop().int();
                    let a = self.pop();
                    let old = self.elem(&a, i, *line)?;
                    let new = self.set_elem(&a, i, inc(&old, *d), *line)?;
                    self.stack.push(if *post { old } else { new });
                }
                Op::InitArr(h, nv) => {
                    let nv = *nv as usize;
                    let at = self.stack.len().saturating_sub(nv);
                    let vals: Vec<V> = self.stack.drain(at..).collect();
                    let arr = &mut self.arrays[*h as usize];
                    let tc = arr.tc;
                    for (k, slot) in arr.data.iter_mut().enumerate() {
                        *slot = match vals.get(k) {
                            Some(v) => conv(v.clone(), tc),
                            None => tc.zero(),
                        };
                    }
                }
                Op::Bin(b) => {
                    let r = self.pop();
                    let l = self.pop();
                    self.stack.push(binop(*b, &l, &r));
                }
                Op::Neg => {
                    let v = self.pop();
                    self.stack.push(match v {
                        V::F(f) => V::F(-f),
                        o => V::I(-o.int()),
                    });
                }
                Op::Not => {
                    let v = self.pop();
                    self.stack.push(V::I(!v.truthy() as i64));
                }
                Op::BitNot => {
                    let v = self.pop();
                    self.stack.push(V::I(!v.int()));
                }
                Op::Cast(tc) => {
                    let v = self.pop();
                    self.stack.push(conv(v, *tc));
                }
                Op::Truthy => {
                    let v = self.pop();
                    self.stack.push(V::I(v.truthy() as i64));
                }
                Op::Jmp(a) => self.pc = *a,
                Op::Jz(a) => {
                    if !self.pop().truthy() {
                        self.pc = *a;
                    }
                }
                Op::Jnz(a) => {
                    if self.pop().truthy() {
                        self.pc = *a;
                    }
                }
                Op::Dup => {
                    let v = self.stack.last().cloned().unwrap_or(V::I(0));
                    self.stack.push(v);
                }
                Op::Dup2 => {
                    let n = self.stack.len();
                    if n >= 2 {
                        let a = self.stack[n - 2].clone();
                        let b = self.stack[n - 1].clone();
                        self.stack.push(a);
                        self.stack.push(b);
                    }
                }
                Op::Pop => {
                    self.stack.pop();
                }
                Op::Call(f, argc) => self.enter(*f, *argc as usize, false)?,
                Op::Native(id, argc) => {
                    let at = self.stack.len().saturating_sub(*argc as usize);
                    let args: Vec<V> = self.stack.drain(at..).collect();
                    let v = host.native(self, *id, args)?;
                    self.stack.push(v);
                    if self.wake > self.t || self.error.is_some() {
                        return Ok(());
                    }
                }
                Op::Ret => {
                    let v = self.pop();
                    let fr = self.frames.pop().ok_or("retorno sem chamada")?;
                    self.locals.truncate(fr.base as usize);
                    self.pc = fr.ret;
                    if fr.isr {
                        self.in_isr = false;
                        return Ok(());
                    }
                    self.stack.push(v);
                }
                Op::Halt => {
                    self.pc -= 1;
                    self.wake = f64::INFINITY;
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    pub fn arr_index(&self, a: &V, i: i64, line: u32) -> Result<(usize, usize), String> {
        let V::A(h) = a else {
            return Err(format!("linha {line}: isso não é um vetor"));
        };
        let len = self.arrays[*h as usize].data.len();
        if i < 0 || i as usize >= len {
            return Err(format!(
                "linha {line}: índice {i} fora do vetor (tamanho {len})"
            ));
        }
        Ok((*h as usize, i as usize))
    }

    fn elem(&self, a: &V, i: i64, line: u32) -> Result<V, String> {
        if let V::S(s) = a {
            return Ok(V::C(
                s.as_bytes().get(i.max(0) as usize).copied().unwrap_or(0) as i64,
            ));
        }
        let (h, i) = self.arr_index(a, i, line)?;
        Ok(self.arrays[h].data[i].clone())
    }

    fn set_elem(&mut self, a: &V, i: i64, v: V, line: u32) -> Result<V, String> {
        let (h, i) = self.arr_index(a, i, line)?;
        let tc = self.arrays[h].tc;
        let v = conv(v, tc);
        self.arrays[h].data[i] = v.clone();
        Ok(v)
    }

    /// Texto de um vetor de char (até o 0) ou de uma String.
    pub fn text_of(&self, v: &V) -> String {
        match v {
            V::A(h) => {
                let arr = &self.arrays[*h as usize];
                if matches!(arr.tc, Tc::Char | Tc::U8 | Tc::I8) {
                    arr.data
                        .iter()
                        .map(|c| c.int() as u8)
                        .take_while(|&c| c != 0)
                        .map(|c| c as char)
                        .collect()
                } else {
                    String::new()
                }
            }
            o => to_text(o),
        }
    }

    /// Escreve um texto num vetor de char (com 0 no fim).
    pub fn write_text(&mut self, v: &V, text: &str) {
        if let V::A(h) = v {
            let arr = &mut self.arrays[*h as usize];
            let n = arr.data.len();
            for (k, slot) in arr.data.iter_mut().enumerate() {
                *slot = V::C(text.as_bytes().get(k).copied().unwrap_or(0) as i64);
                if k + 1 == n {
                    *slot = V::C(0);
                }
            }
        }
    }
}

fn inc(v: &V, d: i64) -> V {
    match v {
        V::F(f) => V::F(f + d as f64),
        V::C(c) => V::C(c + d),
        o => V::I(o.int() + d),
    }
}

pub fn binop(b: Bop, l: &V, r: &V) -> V {
    use Bop::*;
    if let (V::S(_), _) | (_, V::S(_)) = (l, r) {
        let (a, c) = (to_text(l), to_text(r));
        return match b {
            Add => V::S(Rc::from(format!("{a}{c}"))),
            Eq => V::I((a == c) as i64),
            Ne => V::I((a != c) as i64),
            Lt => V::I((a < c) as i64),
            Gt => V::I((a > c) as i64),
            Le => V::I((a <= c) as i64),
            Ge => V::I((a >= c) as i64),
            _ => V::I(0),
        };
    }
    if matches!(l, V::F(_)) || matches!(r, V::F(_)) {
        let (a, c) = (l.float(), r.float());
        return match b {
            Add => V::F(a + c),
            Sub => V::F(a - c),
            Mul => V::F(a * c),
            Div => V::F(a / c),
            Rem => V::F(a % c),
            Lt => V::I((a < c) as i64),
            Le => V::I((a <= c) as i64),
            Gt => V::I((a > c) as i64),
            Ge => V::I((a >= c) as i64),
            Eq => V::I((a == c) as i64),
            Ne => V::I((a != c) as i64),
            _ => binop(b, &V::I(a as i64), &V::I(c as i64)),
        };
    }
    let (a, c) = (l.int(), r.int());
    V::I(match b {
        Add => a.wrapping_add(c),
        Sub => a.wrapping_sub(c),
        Mul => a.wrapping_mul(c),
        Div => {
            if c == 0 {
                0
            } else {
                a.wrapping_div(c)
            }
        }
        Rem => {
            if c == 0 {
                0
            } else {
                a.wrapping_rem(c)
            }
        }
        And => a & c,
        Or => a | c,
        Xor => a ^ c,
        Shl => a.wrapping_shl(c as u32 & 63),
        Shr => a.wrapping_shr(c as u32 & 63),
        Lt => (a < c) as i64,
        Le => (a <= c) as i64,
        Gt => (a > c) as i64,
        Ge => (a >= c) as i64,
        Eq => (a == c) as i64,
        Ne => (a != c) as i64,
    })
}
