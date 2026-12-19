//! Tradução da árvore do sketch para as instruções da máquina virtual.
use super::lex::err;
use super::parse::{Case, Decl, E, Func, Program as Ast, S, Ty, X, const_eval};
use super::vm::{Bop, FuncInfo, Op, Program, Tc};
use std::collections::HashMap;
use std::sync::Arc as Rc;

/// Funções nativas: o compilador só precisa do nome e do número.
pub trait Natives {
    fn id(&self, name: &str) -> Option<u16>;
    /// Classe de um objeto pré-declarado (Serial…), com o índice do objeto.
    fn builtin_object(&self, name: &str) -> Option<(&'static str, u32)>;
    /// Cria um objeto de biblioteca declarado no sketch; devolve o índice.
    fn new_object(&mut self, class: &str) -> u32;
}

#[derive(Clone)]
enum Loc {
    G(u32),
    L(u32),
}

#[derive(Clone)]
struct Sym {
    loc: Loc,
    tc: Tc,
    ty: Ty,
    /// dimensões (vazio = escalar); 0 = tamanho desconhecido (parâmetro)
    dims: Vec<usize>,
}

fn tc_of(t: &Ty) -> Tc {
    match t {
        Ty::Bool => Tc::Bool,
        Ty::Char => Tc::Char,
        Ty::I8 => Tc::I8,
        Ty::U8 => Tc::U8,
        Ty::I16 => Tc::I16,
        Ty::U16 => Tc::U16,
        Ty::I32 => Tc::I32,
        Ty::U32 => Tc::U32,
        Ty::I64 => Tc::I64,
        Ty::U64 => Tc::U64,
        Ty::F32 => Tc::F32,
        Ty::F64 => Tc::F64,
        Ty::Str => Tc::Str,
        Ty::Void | Ty::Obj(_) => Tc::Any,
    }
}

fn type_word(s: &str) -> Option<Ty> {
    Some(match s {
        "int" | "long" | "int32_t" => Ty::I32,
        "unsigned" | "uint32_t" | "size_t" => Ty::U32,
        "byte" | "uint8_t" => Ty::U8,
        "int8_t" => Ty::I8,
        "word" | "uint16_t" => Ty::U16,
        "int16_t" | "short" => Ty::I16,
        "char" => Ty::Char,
        "float" => Ty::F32,
        "double" => Ty::F64,
        "bool" | "boolean" => Ty::Bool,
        "String" => Ty::Str,
        "int64_t" => Ty::I64,
        "uint64_t" => Ty::U64,
        _ => return None,
    })
}

struct FuncSig {
    id: u32,
    ret: Ty,
}

struct Loop {
    breaks: Vec<usize>,
    continues: Vec<usize>,
    is_switch: bool,
}

pub struct Compiler<'a, N: Natives> {
    nat: &'a mut N,
    code: Vec<Op>,
    lines: Vec<u32>,
    strs: Vec<Rc<str>>,
    str_ids: HashMap<String, u32>,
    globals: HashMap<String, Sym>,
    global_tc: Vec<Tc>,
    scopes: Vec<HashMap<String, Sym>>,
    nlocals: u32,
    max_locals: u32,
    funcs: HashMap<String, FuncSig>,
    finfo: Vec<FuncInfo>,
    arrays: Vec<(Tc, usize)>,
    consts: Vec<(String, i64)>,
    loops: Vec<Loop>,
    line: u32,
    /// objetos: nome da variável → (classe, índice)
    objects: HashMap<String, (String, u32)>,
    /// código das inicializações globais e estáticas
    init: Vec<(Op, u32)>,
    in_init: bool,
}

type R<T> = Result<T, String>;

impl<'a, N: Natives> Compiler<'a, N> {
    pub fn new(nat: &'a mut N) -> Self {
        Compiler {
            nat,
            code: Vec::new(),
            lines: Vec::new(),
            strs: Vec::new(),
            str_ids: HashMap::new(),
            globals: HashMap::new(),
            global_tc: Vec::new(),
            scopes: Vec::new(),
            nlocals: 0,
            max_locals: 0,
            funcs: HashMap::new(),
            finfo: Vec::new(),
            arrays: Vec::new(),
            consts: Vec::new(),
            loops: Vec::new(),
            line: 0,
            objects: HashMap::new(),
            init: Vec::new(),
            in_init: false,
        }
    }

    fn emit(&mut self, op: Op) -> usize {
        if self.in_init {
            self.init.push((op, self.line));
            self.init.len() - 1
        } else {
            self.code.push(op);
            self.lines.push(self.line);
            self.code.len() - 1
        }
    }

    fn here(&self) -> usize {
        if self.in_init {
            self.init.len()
        } else {
            self.code.len()
        }
    }

    fn patch(&mut self, at: usize, to: usize) {
        let to = to as u32;
        let op = if self.in_init {
            &mut self.init[at].0
        } else {
            &mut self.code[at]
        };
        match op {
            Op::Jmp(a) | Op::Jz(a) | Op::Jnz(a) => *a = to,
            _ => {}
        }
    }

    fn str_id(&mut self, s: &str) -> u32 {
        if let Some(&k) = self.str_ids.get(s) {
            return k;
        }
        let k = self.strs.len() as u32;
        self.strs.push(Rc::from(s));
        self.str_ids.insert(s.to_string(), k);
        k
    }

    fn lookup(&self, name: &str) -> Option<Sym> {
        for s in self.scopes.iter().rev() {
            if let Some(v) = s.get(name) {
                return Some(v.clone());
            }
        }
        self.globals.get(name).cloned()
    }

    pub fn compile(mut self, ast: Ast) -> R<Program> {
        self.consts = ast.consts.clone();
        // assinaturas antes do corpo: dá para chamar funções definidas mais abaixo
        for f in &ast.funcs {
            let id = self.finfo.len() as u32;
            self.funcs.insert(
                f.name.clone(),
                FuncSig {
                    id,
                    ret: f.ret.clone(),
                },
            );
            self.finfo.push(FuncInfo {
                name: f.name.clone(),
                addr: 0,
                params: f
                    .params
                    .iter()
                    .map(|p| if p.is_array { Tc::Any } else { tc_of(&p.ty) })
                    .collect(),
                nlocals: 0,
            });
        }
        for need in ["setup", "loop"] {
            if !self.funcs.contains_key(need) {
                return Err(format!("o sketch precisa ter a função {need}()"));
            }
        }
        // entrada: inicializações, setup() e loop() para sempre
        let init_call = self.emit(Op::Call(0, 0));
        self.emit(Op::Pop);
        let setup = self.funcs["setup"].id;
        self.emit(Op::Call(setup, 0));
        self.emit(Op::Pop);
        let top = self.here();
        let lp = self.funcs["loop"].id;
        self.emit(Op::Call(lp, 0));
        self.emit(Op::Pop);
        if let Some(se) = self.funcs.get("serialEvent").map(|s| s.id) {
            self.emit(Op::Call(se, 0));
            self.emit(Op::Pop);
        }
        self.emit(Op::Jmp(top as u32));
        for g in &ast.globals {
            self.line = g.line;
            self.declare(g, true)?;
        }
        for f in &ast.funcs {
            self.func(f)?;
        }
        // função de inicialização (globais e estáticas)
        let init_id = self.finfo.len() as u32;
        let addr = self.code.len() as u32;
        for (op, line) in std::mem::take(&mut self.init) {
            self.code.push(op);
            self.lines.push(line);
        }
        // os saltos dentro do init foram numerados a partir de 0
        for k in addr as usize..self.code.len() {
            match &mut self.code[k] {
                Op::Jmp(a) | Op::Jz(a) | Op::Jnz(a) => *a += addr,
                _ => {}
            }
        }
        self.code.push(Op::PushI(0));
        self.lines.push(0);
        self.code.push(Op::Ret);
        self.lines.push(0);
        self.finfo.push(FuncInfo {
            name: "__init".into(),
            addr,
            params: vec![],
            nlocals: 8,
        });
        self.code[init_call] = Op::Call(init_id, 0);
        Ok(Program {
            code: self.code,
            strs: self.strs,
            funcs: self.finfo,
            nglobals: self.global_tc.len() as u32,
            global_tc: self.global_tc,
            arrays: self.arrays,
            lines: self.lines,
        })
    }

    fn func(&mut self, f: &Func) -> R<()> {
        self.line = f.line;
        let id = self.funcs[&f.name].id;
        self.finfo[id as usize].addr = self.code.len() as u32;
        self.scopes = vec![HashMap::new()];
        self.nlocals = 0;
        self.max_locals = 0;
        for p in &f.params {
            let slot = self.alloc_local();
            self.scopes[0].insert(
                p.name.clone(),
                Sym {
                    loc: Loc::L(slot),
                    tc: if p.is_array { Tc::Any } else { tc_of(&p.ty) },
                    ty: p.ty.clone(),
                    dims: if p.is_array { vec![0] } else { vec![] },
                },
            );
            if let Ty::Obj(c) = &p.ty {
                self.objects.insert(p.name.clone(), (c.clone(), u32::MAX));
            }
        }
        for s in &f.body {
            self.stmt(s)?;
        }
        self.emit(Op::PushI(0));
        self.emit(Op::Ret);
        self.finfo[id as usize].nlocals = self.max_locals.max(1);
        self.scopes.clear();
        Ok(())
    }

    fn alloc_local(&mut self) -> u32 {
        let s = self.nlocals;
        self.nlocals += 1;
        self.max_locals = self.max_locals.max(self.nlocals);
        s
    }

    fn eval_dim(&self, e: &Option<E>) -> R<Option<usize>> {
        match e {
            None => Ok(None),
            Some(e) => const_eval(e, &self.consts)
                .map(|v| Some(v.max(0) as usize))
                .ok_or_else(|| err(e.line, "o tamanho do vetor precisa ser constante")),
        }
    }

    /// Declara uma variável (global ou local) e gera a inicialização.
    fn declare(&mut self, d: &Decl, global: bool) -> R<()> {
        self.line = d.line;
        if let Ty::Obj(class) = &d.ty {
            if !d.dims.is_empty() {
                return Err(err(
                    d.line,
                    format!("vetores de {class} ainda não são aceitos"),
                ));
            }
            let id = self.nat.new_object(class);
            self.objects.insert(d.name.clone(), (class.clone(), id));
            // o construtor roda na inicialização
            let ctor = format!("{class}.new");
            let nid = self
                .nat
                .id(&ctor)
                .ok_or_else(|| err(d.line, format!("{class} não suportado")))?;
            let was = self.in_init;
            self.in_init = true;
            self.emit(Op::PushO(id));
            let args = d.ctor.clone().unwrap_or_default();
            for a in &args {
                self.expr(a)?;
            }
            self.emit(Op::Native(nid, args.len() as u8 + 1));
            self.emit(Op::Pop);
            self.in_init = was;
            let sym = Sym {
                loc: Loc::G(u32::MAX),
                tc: Tc::Any,
                ty: d.ty.clone(),
                dims: vec![],
            };
            if global {
                self.globals.insert(d.name.clone(), sym);
            } else {
                self.scopes.last_mut().unwrap().insert(d.name.clone(), sym);
            }
            return Ok(());
        }
        let tc = tc_of(&d.ty);
        let static_local = !global && d.is_static;
        let as_global = global || static_local;
        let loc = if as_global {
            let k = self.global_tc.len() as u32;
            self.global_tc
                .push(if d.dims.is_empty() { tc } else { Tc::Any });
            Loc::G(k)
        } else {
            Loc::L(self.alloc_local())
        };
        let mut dims = Vec::new();
        for de in &d.dims {
            dims.push(self.eval_dim(de)?);
        }
        let sym_dims: Vec<usize>;
        // inicializações globais e estáticas rodam uma vez, no início
        let was = self.in_init;
        if as_global {
            self.in_init = true;
        }
        if dims.is_empty() {
            sym_dims = vec![];
            let sym = Sym {
                loc: loc.clone(),
                tc,
                ty: d.ty.clone(),
                dims: vec![],
            };
            self.insert_sym(&d.name, sym, global);
            match &d.init {
                Some(e) => self.expr(e)?,
                None => {
                    let op = match tc {
                        Tc::F32 | Tc::F64 => Op::PushF(0.0),
                        Tc::Str => Op::PushS(self.str_id("")),
                        Tc::Char => Op::PushC(0),
                        _ => Op::PushI(0),
                    };
                    self.emit(op);
                }
            }
            self.store(&loc, tc);
            self.emit(Op::Pop);
        } else {
            // vetor: tamanho a partir da lista ou do texto quando falta
            let mut flat = Vec::new();
            let mut text_len = None;
            if let Some(init) = &d.init {
                match &init.x {
                    X::List(_) => flatten(init, &mut flat),
                    X::Str(s) => text_len = Some(s.len() + 1),
                    _ => return Err(err(d.line, "inicialize o vetor com { … }")),
                }
            }
            let mut real: Vec<usize> = dims.iter().map(|d| d.unwrap_or(0)).collect();
            if dims[0].is_none() {
                let inner: usize = real[1..].iter().product::<usize>().max(1);
                real[0] = match text_len {
                    Some(n) => n,
                    None => flat.len().div_ceil(inner),
                };
            }
            let total: usize = real.iter().product::<usize>().max(1);
            let h = self.arrays.len() as u32;
            self.arrays.push((tc, total));
            sym_dims = real;
            let sym = Sym {
                loc: loc.clone(),
                tc: Tc::Any,
                ty: d.ty.clone(),
                dims: sym_dims.clone(),
            };
            self.insert_sym(&d.name, sym, global);
            // a variável guarda o vetor; a declaração reinicia o conteúdo
            match (&d.init, text_len) {
                (Some(E { x: X::Str(s), .. }), Some(_)) => {
                    for b in s.bytes() {
                        self.emit(Op::PushC(b as i64));
                    }
                    self.emit(Op::InitArr(h, s.len() as u32));
                }
                _ => {
                    for e in &flat {
                        self.expr(e)?;
                    }
                    self.emit(Op::InitArr(h, flat.len() as u32));
                }
            }
            self.emit(Op::PushA(h));
            self.store(&loc, Tc::Any);
            self.emit(Op::Pop);
        }
        let _ = sym_dims;
        self.in_init = was;
        Ok(())
    }

    fn insert_sym(&mut self, name: &str, sym: Sym, global: bool) {
        if global {
            self.globals.insert(name.to_string(), sym);
        } else {
            self.scopes
                .last_mut()
                .unwrap()
                .insert(name.to_string(), sym);
        }
    }

    fn store(&mut self, loc: &Loc, tc: Tc) {
        match loc {
            Loc::G(k) => self.emit(Op::StoreG(*k, tc)),
            Loc::L(k) => self.emit(Op::StoreL(*k, tc)),
        };
    }

    fn load(&mut self, loc: &Loc) {
        match loc {
            Loc::G(k) => self.emit(Op::LoadG(*k)),
            Loc::L(k) => self.emit(Op::LoadL(*k)),
        };
    }

    // ------------------------------------------------------------ comandos
    fn stmt(&mut self, s: &S) -> R<()> {
        match s {
            S::Empty => {}
            S::Block(v) => {
                self.scopes.push(HashMap::new());
                let saved = self.nlocals;
                for s in v {
                    self.stmt(s)?;
                }
                self.nlocals = saved;
                self.scopes.pop();
            }
            S::Decl(ds) => {
                for d in ds {
                    self.declare(d, false)?;
                }
            }
            S::Expr(e) => {
                self.line = e.line;
                self.expr(e)?;
                self.emit(Op::Pop);
            }
            S::If(c, a, b) => {
                self.line = c.line;
                self.expr(c)?;
                let jz = self.emit(Op::Jz(0));
                self.scoped(a)?;
                match b {
                    Some(b) => {
                        let jmp = self.emit(Op::Jmp(0));
                        let here = self.here();
                        self.patch(jz, here);
                        self.scoped(b)?;
                        let end = self.here();
                        self.patch(jmp, end);
                    }
                    None => {
                        let here = self.here();
                        self.patch(jz, here);
                    }
                }
            }
            S::While(c, body) => {
                let top = self.here();
                self.line = c.line;
                self.expr(c)?;
                let jz = self.emit(Op::Jz(0));
                self.loops.push(Loop {
                    breaks: vec![],
                    continues: vec![],
                    is_switch: false,
                });
                self.scoped(body)?;
                self.emit(Op::Jmp(top as u32));
                let end = self.here();
                self.patch(jz, end);
                self.close_loop(top, end);
            }
            S::Do(body, c) => {
                let top = self.here();
                self.loops.push(Loop {
                    breaks: vec![],
                    continues: vec![],
                    is_switch: false,
                });
                self.scoped(body)?;
                let cont = self.here();
                self.line = c.line;
                self.expr(c)?;
                self.emit(Op::Jnz(top as u32));
                let end = self.here();
                self.close_loop(cont, end);
            }
            S::For(init, cond, step, body) => {
                self.scopes.push(HashMap::new());
                let saved = self.nlocals;
                if let Some(i) = init {
                    self.stmt(i)?;
                }
                let top = self.here();
                let mut jz = None;
                if let Some(c) = cond {
                    self.line = c.line;
                    self.expr(c)?;
                    jz = Some(self.emit(Op::Jz(0)));
                }
                self.loops.push(Loop {
                    breaks: vec![],
                    continues: vec![],
                    is_switch: false,
                });
                self.scoped(body)?;
                let cont = self.here();
                if let Some(st) = step {
                    self.expr(st)?;
                    self.emit(Op::Pop);
                }
                self.emit(Op::Jmp(top as u32));
                let end = self.here();
                if let Some(j) = jz {
                    self.patch(j, end);
                }
                self.close_loop(cont, end);
                self.nlocals = saved;
                self.scopes.pop();
            }
            S::Switch(e, cases) => self.switch(e, cases)?,
            S::Break(line) => {
                let at = self.emit(Op::Jmp(0));
                let l = self
                    .loops
                    .last_mut()
                    .ok_or_else(|| err(*line, "break fora de laço ou switch"))?;
                l.breaks.push(at);
            }
            S::Continue(line) => {
                let at = self.emit(Op::Jmp(0));
                let l = self
                    .loops
                    .iter_mut()
                    .rev()
                    .find(|l| !l.is_switch)
                    .ok_or_else(|| err(*line, "continue fora de laço"))?;
                l.continues.push(at);
            }
            S::Return(e, line) => {
                self.line = *line;
                match e {
                    Some(e) => self.expr(e)?,
                    None => {
                        self.emit(Op::PushI(0));
                    }
                }
                self.emit(Op::Ret);
            }
        }
        Ok(())
    }

    fn scoped(&mut self, s: &S) -> R<()> {
        self.scopes.push(HashMap::new());
        let saved = self.nlocals;
        self.stmt(s)?;
        self.nlocals = saved;
        self.scopes.pop();
        Ok(())
    }

    fn close_loop(&mut self, cont: usize, end: usize) {
        let l = self.loops.pop().unwrap();
        for b in l.breaks {
            self.patch(b, end);
        }
        for c in l.continues {
            self.patch(c, cont);
        }
    }

    fn switch(&mut self, e: &E, cases: &[Case]) -> R<()> {
        self.line = e.line;
        let tmp = self.alloc_local();
        self.expr(e)?;
        self.emit(Op::StoreL(tmp, Tc::Any));
        self.emit(Op::Pop);
        let mut jumps = Vec::new();
        let mut default = None;
        for (k, c) in cases.iter().enumerate() {
            for l in &c.labels {
                match l {
                    Some(v) => {
                        self.emit(Op::LoadL(tmp));
                        self.expr(v)?;
                        self.emit(Op::Bin(Bop::Eq));
                        jumps.push((self.emit(Op::Jnz(0)), k));
                    }
                    None => default = Some(k),
                }
            }
        }
        let to_default = self.emit(Op::Jmp(0));
        self.loops.push(Loop {
            breaks: vec![],
            continues: vec![],
            is_switch: true,
        });
        let mut starts = Vec::new();
        self.scopes.push(HashMap::new());
        for c in cases {
            starts.push(self.here());
            for s in &c.body {
                self.stmt(s)?;
            }
        }
        self.scopes.pop();
        let end = self.here();
        for (at, k) in jumps {
            self.patch(at, starts[k]);
        }
        self.patch(to_default, default.map(|k| starts[k]).unwrap_or(end));
        let l = self.loops.pop().unwrap();
        for b in l.breaks {
            self.patch(b, end);
        }
        // continue dentro do switch vai para o laço de fora
        if let Some(outer) = self.loops.iter_mut().rev().find(|l| !l.is_switch) {
            outer.continues.extend(l.continues);
        }
        Ok(())
    }

    // ------------------------------------------------------------ expressões
    fn static_ty(&self, e: &E) -> Option<Ty> {
        match &e.x {
            X::Str(_) => Some(Ty::Str),
            X::Var(n) => {
                if self.objects.contains_key(n) {
                    return self.objects.get(n).map(|o| Ty::Obj(o.0.clone()));
                }
                let s = self.lookup(n)?;
                if s.dims.is_empty() { Some(s.ty) } else { None }
            }
            X::Index(b, _) => {
                if let X::Var(n) = &b.x
                    && let Some(s) = self.lookup(n)
                {
                    if !s.dims.is_empty() {
                        return Some(s.ty);
                    }
                    if s.ty == Ty::Str {
                        return Some(Ty::Char);
                    }
                }
                if let X::Index(bb, _) = &b.x
                    && let X::Var(n) = &bb.x
                {
                    return self.lookup(n).map(|s| s.ty);
                }
                None
            }
            X::Call(n, _) => {
                if let Some(t) = type_word(n) {
                    return Some(t);
                }
                self.funcs.get(n).map(|f| f.ret.clone())
            }
            X::Cast(t, _) => Some(t.clone()),
            X::Bin("+", a, b) => {
                let (ta, tb) = (self.static_ty(a), self.static_ty(b));
                if ta == Some(Ty::Str) || tb == Some(Ty::Str) {
                    Some(Ty::Str)
                } else {
                    None
                }
            }
            X::Method(o, m, _) => {
                if self.static_ty(o) == Some(Ty::Str)
                    && matches!(
                        m.as_str(),
                        "substring" | "c_str" | "toUpperCase" | "toLowerCase"
                    )
                {
                    return Some(Ty::Str);
                }
                None
            }
            _ => None,
        }
    }

    /// Endereço de um vetor indexado: empilha (vetor, índice achatado).
    fn index_addr(&mut self, e: &E) -> R<()> {
        let X::Index(base, idx) = &e.x else {
            unreachable!()
        };
        // a[i][j] em vetor 2D
        if let X::Index(b2, i1) = &base.x
            && let X::Var(n) = &b2.x
            && let Some(s) = self.lookup(n)
            && s.dims.len() >= 2
        {
            self.load(&s.loc);
            self.expr(i1)?;
            let stride: usize = s.dims[1..].iter().product();
            self.emit(Op::PushI(stride as i64));
            self.emit(Op::Bin(Bop::Mul));
            self.expr(idx)?;
            self.emit(Op::Bin(Bop::Add));
            return Ok(());
        }
        self.expr(base)?;
        self.expr(idx)?;
        Ok(())
    }

    fn expr(&mut self, e: &E) -> R<()> {
        self.line = e.line;
        match &e.x {
            X::Int(v) => {
                self.emit(Op::PushI(*v));
            }
            X::Char(v) => {
                self.emit(Op::PushC(*v));
            }
            X::Float(v) => {
                self.emit(Op::PushF(*v));
            }
            X::Str(s) => {
                let k = self.str_id(s);
                self.emit(Op::PushS(k));
            }
            X::Var(n) => self.var(n, e.line)?,
            X::Index(..) => {
                self.index_addr(e)?;
                self.emit(Op::LoadIdx(e.line));
            }
            X::Call(name, args) => self.call(name, args, e.line)?,
            X::Method(obj, m, args) => self.method(obj, m, args, e.line)?,
            X::Un(op, a) => {
                self.expr(a)?;
                self.emit(match *op {
                    "-" => Op::Neg,
                    "!" => Op::Not,
                    _ => Op::BitNot,
                });
            }
            X::Bin(op, a, b) => match *op {
                "&&" | "||" => {
                    self.expr(a)?;
                    let j = if *op == "&&" {
                        self.emit(Op::Jz(0))
                    } else {
                        self.emit(Op::Jnz(0))
                    };
                    self.expr(b)?;
                    self.emit(Op::Truthy);
                    let jend = self.emit(Op::Jmp(0));
                    let short = self.here();
                    self.patch(j, short);
                    self.emit(Op::PushI(if *op == "&&" { 0 } else { 1 }));
                    let end = self.here();
                    self.patch(jend, end);
                }
                o => {
                    self.expr(a)?;
                    self.expr(b)?;
                    self.emit(Op::Bin(bop(o)));
                }
            },
            X::Assign(op, l, r) => self.assign(op, l, r, e.line)?,
            X::Inc(pre, d, target) => self.inc(*pre, *d, target, e.line)?,
            X::Cond(c, a, b) => {
                self.expr(c)?;
                let jz = self.emit(Op::Jz(0));
                self.expr(a)?;
                let j = self.emit(Op::Jmp(0));
                let here = self.here();
                self.patch(jz, here);
                self.expr(b)?;
                let end = self.here();
                self.patch(j, end);
            }
            X::Cast(t, a) => {
                self.expr(a)?;
                self.emit(Op::Cast(tc_of(t)));
            }
            X::SizeofTy(t) => {
                self.emit(Op::PushI(t.size()));
            }
            X::SizeofE(a) => {
                let n = self
                    .size_of(a)
                    .ok_or_else(|| err(e.line, "não sei o tamanho disso"))?;
                self.emit(Op::PushI(n));
            }
            X::List(_) => return Err(err(e.line, "lista { … } só na declaração de um vetor")),
            X::Comma(v) => {
                for (k, x) in v.iter().enumerate() {
                    self.expr(x)?;
                    if k + 1 < v.len() {
                        self.emit(Op::Pop);
                    }
                }
            }
        }
        Ok(())
    }

    fn size_of(&self, e: &E) -> Option<i64> {
        match &e.x {
            X::Var(n) => {
                let s = self.lookup(n)?;
                let n: usize = s.dims.iter().product::<usize>().max(1);
                Some(n as i64 * s.ty.size())
            }
            X::Index(b, _) => {
                if let X::Var(n) = &b.x {
                    let s = self.lookup(n)?;
                    let inner: usize = s.dims.get(1..).map(|d| d.iter().product()).unwrap_or(1);
                    return Some(inner.max(1) as i64 * s.ty.size());
                }
                self.static_ty(e).map(|t| t.size())
            }
            _ => self.static_ty(e).map(|t| t.size()),
        }
    }

    fn var(&mut self, n: &str, line: u32) -> R<()> {
        if let Some((_, id)) = self.objects.get(n) {
            let id = *id;
            if id == u32::MAX {
                // parâmetro do tipo objeto
                let s = self.lookup(n).unwrap();
                self.load(&s.loc);
            } else {
                self.emit(Op::PushO(id));
            }
            return Ok(());
        }
        if let Some(s) = self.lookup(n) {
            self.load(&s.loc);
            return Ok(());
        }
        if let Some(c) = self.consts.iter().rev().find(|c| c.0 == n) {
            self.emit(Op::PushI(c.1));
            return Ok(());
        }
        if let Some(f) = self.funcs.get(n) {
            let id = f.id;
            self.emit(Op::Fn(id));
            return Ok(());
        }
        if let Some((_, id)) = self.nat.builtin_object(n) {
            self.emit(Op::PushO(id));
            return Ok(());
        }
        match n {
            "true" => self.emit(Op::PushI(1)),
            "false" | "NULL" | "nullptr" => self.emit(Op::PushI(0)),
            _ => return Err(err(line, format!("'{n}' não foi declarado"))),
        };
        Ok(())
    }

    fn call(&mut self, name: &str, args: &[E], line: u32) -> R<()> {
        // conversões no estilo função: int(x), float(x), String(x)…
        if let Some(t) = type_word(name)
            && !self.funcs.contains_key(name)
        {
            if t == Ty::Str {
                let id = self.nat.id("String").unwrap();
                for a in args {
                    self.expr(a)?;
                }
                self.emit(Op::Native(id, args.len() as u8));
                return Ok(());
            }
            match args.first() {
                Some(a) => self.expr(a)?,
                None => {
                    self.emit(Op::PushI(0));
                }
            }
            self.emit(Op::Cast(tc_of(&t)));
            return Ok(());
        }
        match name {
            "F" | "PSTR" | "makeKeymap" if args.len() == 1 => return self.expr(&args[0]),
            "bitSet" | "bitClear" | "bitWrite" if args.len() >= 2 => {
                // macros que mudam a variável: x = …
                let val = match name {
                    "bitSet" => E { x: X::Int(1), line },
                    "bitClear" => E { x: X::Int(0), line },
                    _ => args
                        .get(2)
                        .cloned()
                        .ok_or_else(|| err(line, "bitWrite(x, n, b)"))?,
                };
                let target = args[0].clone();
                let bit = args[1].clone();
                let shifted = E {
                    x: X::Bin("<<", Box::new(E { x: X::Int(1), line }), Box::new(bit)),
                    line,
                };
                let cleared = E {
                    x: X::Bin(
                        "&",
                        Box::new(target.clone()),
                        Box::new(E {
                            x: X::Un("~", Box::new(shifted.clone())),
                            line,
                        }),
                    ),
                    line,
                };
                let cond = E {
                    x: X::Cond(
                        Box::new(val),
                        Box::new(shifted),
                        Box::new(E { x: X::Int(0), line }),
                    ),
                    line,
                };
                let new = E {
                    x: X::Bin("|", Box::new(cleared), Box::new(cond)),
                    line,
                };
                return self.assign("=", &target, &new, line);
            }
            _ => {}
        }
        if let Some(f) = self.funcs.get(name) {
            let id = f.id;
            let want = self.finfo[id as usize].params.len();
            if want != args.len() {
                return Err(err(
                    line,
                    format!(
                        "{name}() espera {want} argumento(s), recebeu {}",
                        args.len()
                    ),
                ));
            }
            for a in args {
                self.expr(a)?;
            }
            self.emit(Op::Call(id, args.len() as u8));
            return Ok(());
        }
        let id = self.nat.id(name).ok_or_else(|| {
            err(
                line,
                format!("função {name}() não existe ou ainda não é simulada no modo Arduino"),
            )
        })?;
        for a in args {
            self.expr(a)?;
        }
        self.emit(Op::Native(id, args.len() as u8));
        Ok(())
    }

    fn method(&mut self, obj: &E, m: &str, args: &[E], line: u32) -> R<()> {
        let class = match self.static_ty(obj) {
            Some(Ty::Obj(c)) => c,
            Some(Ty::Str) => "String".to_string(),
            _ => match &obj.x {
                X::Var(n) => match self.nat.builtin_object(n) {
                    Some((c, _)) => c.to_string(),
                    None => return Err(err(line, format!("'{n}' não tem o método {m}()"))),
                },
                _ => return Err(err(line, format!("não sei chamar {m}() aqui"))),
            },
        };
        let name = format!("{class}.{m}");
        let id = self.nat.id(&name).ok_or_else(|| {
            err(
                line,
                format!("{name}() ainda não é simulado no modo Arduino"),
            )
        })?;
        self.expr(obj)?;
        for a in args {
            self.expr(a)?;
        }
        self.emit(Op::Native(id, args.len() as u8 + 1));
        // métodos de String que mudam o próprio texto
        if class == "String"
            && matches!(
                m,
                "trim"
                    | "toUpperCase"
                    | "toLowerCase"
                    | "replace"
                    | "concat"
                    | "remove"
                    | "setCharAt"
            )
            && is_lvalue(obj)
        {
            // a nativa devolve o texto novo; guarda de volta e devolve 0
            self.store_into(obj, line)?;
            self.emit(Op::Pop);
            self.emit(Op::PushI(0));
        }
        Ok(())
    }

    /// Guarda o topo da pilha num lugar (variável ou elemento), deixando o valor.
    fn store_into(&mut self, target: &E, line: u32) -> R<()> {
        match &target.x {
            X::Var(n) => {
                let s = self
                    .lookup(n)
                    .ok_or_else(|| err(line, format!("'{n}' não foi declarado")))?;
                if !s.dims.is_empty() {
                    return Err(err(
                        line,
                        format!("não dá para atribuir a um vetor inteiro ('{n}')"),
                    ));
                }
                self.store(&s.loc, s.tc);
                Ok(())
            }
            _ => Err(err(line, "isso não pode receber valor")),
        }
    }

    fn assign(&mut self, op: &str, l: &E, r: &E, line: u32) -> R<()> {
        let bin = if op == "=" {
            None
        } else {
            Some(bop(&op[..op.len() - 1]))
        };
        match &l.x {
            X::Var(n) => {
                let s = self
                    .lookup(n)
                    .ok_or_else(|| err(line, format!("'{n}' não foi declarado")))?;
                if !s.dims.is_empty() {
                    return Err(err(
                        line,
                        format!("não dá para atribuir a um vetor inteiro ('{n}')"),
                    ));
                }
                if let Some(b) = bin {
                    self.load(&s.loc);
                    self.expr(r)?;
                    self.emit(Op::Bin(b));
                } else {
                    self.expr(r)?;
                }
                self.store(&s.loc, s.tc);
            }
            X::Index(..) => {
                self.index_addr(l)?;
                if let Some(b) = bin {
                    self.emit(Op::Dup2);
                    self.emit(Op::LoadIdx(line));
                    self.expr(r)?;
                    self.emit(Op::Bin(b));
                } else {
                    self.expr(r)?;
                }
                self.emit(Op::StoreIdx(line));
            }
            _ => return Err(err(line, "o lado esquerdo do = precisa ser uma variável")),
        }
        Ok(())
    }

    fn inc(&mut self, pre: bool, d: i64, t: &E, line: u32) -> R<()> {
        match &t.x {
            X::Var(n) => {
                let s = self
                    .lookup(n)
                    .ok_or_else(|| err(line, format!("'{n}' não foi declarado")))?;
                match s.loc {
                    Loc::G(k) => self.emit(Op::IncG(k, s.tc, d, !pre)),
                    Loc::L(k) => self.emit(Op::IncL(k, s.tc, d, !pre)),
                };
            }
            X::Index(..) => {
                self.index_addr(t)?;
                self.emit(Op::IncIdx(d, !pre, line));
            }
            _ => return Err(err(line, "++ e -- só em variáveis")),
        }
        Ok(())
    }
}

fn is_lvalue(e: &E) -> bool {
    matches!(e.x, X::Var(_))
}

fn flatten(e: &E, out: &mut Vec<E>) {
    match &e.x {
        X::List(v) => {
            for x in v {
                flatten(x, out);
            }
        }
        _ => out.push(e.clone()),
    }
}

fn bop(o: &str) -> Bop {
    match o {
        "+" => Bop::Add,
        "-" => Bop::Sub,
        "*" => Bop::Mul,
        "/" => Bop::Div,
        "%" => Bop::Rem,
        "&" => Bop::And,
        "|" => Bop::Or,
        "^" => Bop::Xor,
        "<<" => Bop::Shl,
        ">>" => Bop::Shr,
        "<" => Bop::Lt,
        "<=" => Bop::Le,
        ">" => Bop::Gt,
        ">=" => Bop::Ge,
        "==" => Bop::Eq,
        _ => Bop::Ne,
    }
}
