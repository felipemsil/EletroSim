//! Análise sintática do subconjunto de C/C++ usado nos sketches do Arduino.
use super::lex::{Tok, Token, err};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Void,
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
    Obj(String),
}

impl Ty {
    pub fn size(&self) -> i64 {
        match self {
            Ty::Bool | Ty::Char | Ty::I8 | Ty::U8 => 1,
            Ty::I16 | Ty::U16 => 2,
            Ty::I32 | Ty::U32 | Ty::F32 | Ty::Str => 4,
            Ty::I64 | Ty::U64 | Ty::F64 => 8,
            _ => 4,
        }
    }
    pub fn is_float(&self) -> bool {
        matches!(self, Ty::F32 | Ty::F64)
    }
}

/// Classes de biblioteca que o modo Arduino conhece.
pub const CLASSES: [&str; 6] = [
    "Servo",
    "ArduinoLEDMatrix",
    "LiquidCrystal",
    "Keypad",
    "HardwareSerial",
    "Stream",
];

#[derive(Clone, Debug)]
pub enum X {
    Int(i64),
    Float(f64),
    Char(i64),
    Str(String),
    Var(String),
    Index(Box<E>, Box<E>),
    Call(String, Vec<E>),
    Method(Box<E>, String, Vec<E>),
    Un(&'static str, Box<E>),
    Bin(&'static str, Box<E>, Box<E>),
    Assign(&'static str, Box<E>, Box<E>),
    Inc(bool, i64, Box<E>),
    Cond(Box<E>, Box<E>, Box<E>),
    Cast(Ty, Box<E>),
    SizeofTy(Ty),
    SizeofE(Box<E>),
    List(Vec<E>),
    Comma(Vec<E>),
}

#[derive(Clone, Debug)]
pub struct E {
    pub x: X,
    pub line: u32,
}

#[derive(Clone, Debug)]
pub struct Decl {
    pub ty: Ty,
    pub name: String,
    pub dims: Vec<Option<E>>,
    pub init: Option<E>,
    pub ctor: Option<Vec<E>>,
    pub is_static: bool,
    pub line: u32,
}

#[derive(Clone, Debug)]
pub struct Case {
    pub labels: Vec<Option<E>>,
    pub body: Vec<S>,
}

#[derive(Clone, Debug)]
pub enum S {
    Block(Vec<S>),
    Decl(Vec<Decl>),
    Expr(E),
    If(E, Box<S>, Option<Box<S>>),
    While(E, Box<S>),
    Do(Box<S>, E),
    For(Option<Box<S>>, Option<E>, Option<E>, Box<S>),
    Switch(E, Vec<Case>),
    Break(u32),
    Continue(u32),
    Return(Option<E>, u32),
    Empty,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub ty: Ty,
    pub name: String,
    pub is_array: bool,
}

#[derive(Clone, Debug)]
pub struct Func {
    pub ret: Ty,
    pub name: String,
    pub params: Vec<Param>,
    pub body: Vec<S>,
    pub line: u32,
}

#[derive(Default, Debug)]
pub struct Program {
    pub globals: Vec<Decl>,
    pub funcs: Vec<Func>,
    pub consts: Vec<(String, i64)>,
}

pub struct Parser {
    t: Vec<Token>,
    i: usize,
    type_names: HashSet<String>,
}

type R<T> = Result<T, String>;

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Parser {
        let mut type_names: HashSet<String> = CLASSES.iter().map(|s| s.to_string()).collect();
        type_names.insert("String".into());
        Parser {
            t: tokens,
            i: 0,
            type_names,
        }
    }

    fn peek(&self) -> &Tok {
        &self.t[self.i.min(self.t.len() - 1)].t
    }
    fn peek_at(&self, k: usize) -> &Tok {
        &self.t[(self.i + k).min(self.t.len() - 1)].t
    }
    fn line(&self) -> u32 {
        self.t[self.i.min(self.t.len() - 1)].line
    }
    fn next(&mut self) -> Tok {
        let t = self.peek().clone();
        if self.i < self.t.len() {
            self.i += 1;
        }
        t
    }
    fn is_p(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::P(q) if *q == p)
    }
    fn eat_p(&mut self, p: &str) -> bool {
        if self.is_p(p) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, p: &str) -> R<()> {
        if self.eat_p(p) {
            Ok(())
        } else {
            Err(err(
                self.line(),
                format!("esperado '{p}', encontrado {}", show(self.peek())),
            ))
        }
    }
    fn is_id(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Id(x) if x == s)
    }
    fn ident(&mut self) -> R<String> {
        match self.next() {
            Tok::Id(s) => Ok(s),
            t => Err(err(
                self.line(),
                format!("esperado um nome, encontrado {}", show(&t)),
            )),
        }
    }

    fn starts_type(&self) -> bool {
        match self.peek() {
            Tok::Id(s) => is_type_word(s) || self.type_names.contains(s),
            _ => false,
        }
    }

    /// Lê um tipo (com const, unsigned, long…). Devolve (tipo, static).
    fn ty(&mut self) -> R<(Ty, bool)> {
        let mut is_static = false;
        let mut unsigned = false;
        let mut signed = false;
        let mut longs = 0;
        let mut short = false;
        let mut base: Option<Ty> = None;
        let line = self.line();
        loop {
            let Tok::Id(w) = self.peek().clone() else {
                break;
            };
            match w.as_str() {
                "const" | "volatile" | "inline" | "register" | "extern" | "constexpr"
                | "PROGMEM" => {}
                "static" => is_static = true,
                "unsigned" => unsigned = true,
                "signed" => signed = true,
                "long" => longs += 1,
                "short" => short = true,
                "int" => base = base.or(Some(Ty::I32)),
                "char" => base = Some(Ty::Char),
                "float" => base = Some(Ty::F32),
                "double" => base = Some(Ty::F64),
                "bool" | "boolean" => base = Some(Ty::Bool),
                "void" => base = Some(Ty::Void),
                "byte" | "uint8_t" => base = Some(Ty::U8),
                "int8_t" => base = Some(Ty::I8),
                "uint16_t" | "word" => base = Some(Ty::U16),
                "int16_t" => base = Some(Ty::I16),
                "uint32_t" | "size_t" => base = Some(Ty::U32),
                "int32_t" => base = Some(Ty::I32),
                "uint64_t" => base = Some(Ty::U64),
                "int64_t" => base = Some(Ty::I64),
                "String" => base = Some(Ty::Str),
                "auto" => base = Some(Ty::F64),
                s if self.type_names.contains(s) => {
                    base = Some(if CLASSES.contains(&s) {
                        Ty::Obj(s.to_string())
                    } else {
                        Ty::I32
                    });
                }
                "struct" | "class" | "union" | "typedef" | "template" => {
                    return Err(err(
                        line,
                        format!("'{w}' ainda não é aceito no modo Arduino"),
                    ));
                }
                _ => break,
            }
            self.i += 1;
        }
        let mut t = match base {
            Some(Ty::Char) if unsigned => Ty::U8,
            Some(Ty::Char) if signed => Ty::I8,
            Some(Ty::I32) | None if short => {
                if unsigned {
                    Ty::U16
                } else {
                    Ty::I16
                }
            }
            Some(Ty::I32) | None if longs >= 2 => {
                if unsigned {
                    Ty::U64
                } else {
                    Ty::I64
                }
            }
            Some(Ty::I32) | None if unsigned => Ty::U32,
            Some(Ty::F64) if longs > 0 => Ty::F64,
            Some(b) => b,
            None if longs > 0 || signed => Ty::I32,
            None => {
                return Err(err(
                    line,
                    format!("tipo esperado, encontrado {}", show(self.peek())),
                ));
            }
        };
        while self.eat_p("*") {
            t = match t {
                Ty::Char | Ty::I8 | Ty::U8 => Ty::Str,
                _ => {
                    return Err(err(
                        line,
                        "ponteiros ainda não são aceitos no modo Arduino (só char* para textos)",
                    ));
                }
            };
            while self.is_id("const") {
                self.i += 1;
            }
        }
        self.eat_p("&");
        Ok((t, is_static))
    }

    pub fn program(&mut self) -> R<Program> {
        let mut prog = Program::default();
        while *self.peek() != Tok::Eof {
            if self.eat_p(";") {
                continue;
            }
            if self.is_id("enum") {
                self.enum_decl(&mut prog.consts)?;
                continue;
            }
            if self.is_id("using") || self.is_id("namespace") {
                while !self.eat_p(";") && *self.peek() != Tok::Eof {
                    self.i += 1;
                }
                continue;
            }
            let line = self.line();
            let (ty, is_static) = self.ty()?;
            let name = self.ident()?;
            if self.is_p("(") && !matches!(ty, Ty::Obj(_)) {
                // função (ou protótipo)
                self.i += 1;
                let mut params = Vec::new();
                if !self.is_p(")") {
                    if self.is_id("void") && matches!(self.peek_at(1), Tok::P(")")) {
                        self.i += 1;
                    } else {
                        loop {
                            let (pt, _) = self.ty()?;
                            let pname = if let Tok::Id(_) = self.peek() {
                                self.ident()?
                            } else {
                                String::new()
                            };
                            let mut is_array = false;
                            while self.eat_p("[") {
                                while !self.eat_p("]") {
                                    self.i += 1;
                                }
                                is_array = true;
                            }
                            if self.eat_p("=") {
                                return Err(err(
                                    line,
                                    "parâmetros com valor padrão ainda não são aceitos",
                                ));
                            }
                            params.push(Param {
                                ty: pt,
                                name: pname,
                                is_array,
                            });
                            if !self.eat_p(",") {
                                break;
                            }
                        }
                    }
                }
                self.expect(")")?;
                if self.eat_p(";") {
                    continue; // protótipo
                }
                self.expect("{")?;
                let body = self.block_body()?;
                prog.funcs.push(Func {
                    ret: ty,
                    name,
                    params,
                    body,
                    line,
                });
                continue;
            }
            let decls = self.decl_rest(ty, is_static, name, line)?;
            prog.globals.extend(decls);
        }
        Ok(prog)
    }

    fn enum_decl(&mut self, consts: &mut Vec<(String, i64)>) -> R<()> {
        self.i += 1;
        if self.is_id("class") {
            self.i += 1;
        }
        if let Tok::Id(n) = self.peek().clone() {
            self.i += 1;
            self.type_names.insert(n);
        }
        if self.eat_p(":") {
            self.ty()?;
        }
        self.expect("{")?;
        let mut v = 0i64;
        while !self.eat_p("}") {
            let n = self.ident()?;
            if self.eat_p("=") {
                let e = self.cond()?;
                v = const_eval(&e, consts)
                    .ok_or_else(|| err(e.line, "valor do enum precisa ser constante"))?;
            }
            consts.push((n, v));
            v += 1;
            self.eat_p(",");
        }
        while !self.eat_p(";") && *self.peek() != Tok::Eof {
            self.i += 1;
        }
        Ok(())
    }

    fn decl_rest(&mut self, ty: Ty, is_static: bool, first: String, line: u32) -> R<Vec<Decl>> {
        let mut out = Vec::new();
        let mut name = first;
        loop {
            let mut dims = Vec::new();
            while self.eat_p("[") {
                if self.eat_p("]") {
                    dims.push(None);
                } else {
                    let e = self.expr()?;
                    self.expect("]")?;
                    dims.push(Some(e));
                }
            }
            let mut init = None;
            let mut ctor = None;
            if self.eat_p("=") {
                init = Some(if self.is_p("{") {
                    self.init_list()?
                } else {
                    self.assign()?
                });
            } else if self.is_p("(") {
                self.i += 1;
                let mut args = Vec::new();
                if !self.eat_p(")") {
                    loop {
                        args.push(self.assign()?);
                        if !self.eat_p(",") {
                            break;
                        }
                    }
                    self.expect(")")?;
                }
                ctor = Some(args);
            } else if self.is_p("{") {
                init = Some(self.init_list()?);
            }
            out.push(Decl {
                ty: ty.clone(),
                name,
                dims,
                init,
                ctor,
                is_static,
                line,
            });
            if !self.eat_p(",") {
                break;
            }
            while self.eat_p("*") {}
            name = self.ident()?;
        }
        self.expect(";")?;
        Ok(out)
    }

    fn init_list(&mut self) -> R<E> {
        let line = self.line();
        self.expect("{")?;
        let mut v = Vec::new();
        while !self.eat_p("}") {
            v.push(if self.is_p("{") {
                self.init_list()?
            } else {
                self.assign()?
            });
            if !self.eat_p(",") {
                self.expect("}")?;
                break;
            }
        }
        Ok(E {
            x: X::List(v),
            line,
        })
    }

    fn block_body(&mut self) -> R<Vec<S>> {
        let mut v = Vec::new();
        while !self.eat_p("}") {
            if *self.peek() == Tok::Eof {
                return Err(err(self.line(), "faltou fechar '}'"));
            }
            v.push(self.stmt()?);
        }
        Ok(v)
    }

    fn stmt(&mut self) -> R<S> {
        let line = self.line();
        if self.eat_p("{") {
            return Ok(S::Block(self.block_body()?));
        }
        if self.eat_p(";") {
            return Ok(S::Empty);
        }
        if let Tok::Id(w) = self.peek().clone() {
            match w.as_str() {
                "if" => {
                    self.i += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    let a = self.stmt()?;
                    let b = if self.is_id("else") {
                        self.i += 1;
                        Some(Box::new(self.stmt()?))
                    } else {
                        None
                    };
                    return Ok(S::If(c, Box::new(a), b));
                }
                "while" => {
                    self.i += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    return Ok(S::While(c, Box::new(self.stmt()?)));
                }
                "do" => {
                    self.i += 1;
                    let body = self.stmt()?;
                    if !self.is_id("while") {
                        return Err(err(self.line(), "esperado 'while' depois do 'do'"));
                    }
                    self.i += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    self.expect(";")?;
                    return Ok(S::Do(Box::new(body), c));
                }
                "for" => {
                    self.i += 1;
                    self.expect("(")?;
                    let init = if self.eat_p(";") {
                        None
                    } else if self.starts_type() {
                        let (ty, st) = self.ty()?;
                        let n = self.ident()?;
                        Some(Box::new(S::Decl(self.decl_rest(ty, st, n, line)?)))
                    } else {
                        let e = self.expr()?;
                        self.expect(";")?;
                        Some(Box::new(S::Expr(e)))
                    };
                    let cond = if self.is_p(";") {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.expect(";")?;
                    let step = if self.is_p(")") {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.expect(")")?;
                    return Ok(S::For(init, cond, step, Box::new(self.stmt()?)));
                }
                "switch" => {
                    self.i += 1;
                    self.expect("(")?;
                    let e = self.expr()?;
                    self.expect(")")?;
                    self.expect("{")?;
                    let mut cases: Vec<Case> = Vec::new();
                    while !self.eat_p("}") {
                        if self.is_id("case") || self.is_id("default") {
                            let label = if self.is_id("case") {
                                self.i += 1;
                                Some(self.cond()?)
                            } else {
                                self.i += 1;
                                None
                            };
                            self.expect(":")?;
                            match cases.last_mut() {
                                Some(c) if c.body.is_empty() => c.labels.push(label),
                                _ => cases.push(Case {
                                    labels: vec![label],
                                    body: Vec::new(),
                                }),
                            }
                        } else {
                            let s = self.stmt()?;
                            match cases.last_mut() {
                                Some(c) => c.body.push(s),
                                None => return Err(err(line, "comando antes do primeiro 'case'")),
                            }
                        }
                    }
                    return Ok(S::Switch(e, cases));
                }
                "break" => {
                    self.i += 1;
                    self.expect(";")?;
                    return Ok(S::Break(line));
                }
                "continue" => {
                    self.i += 1;
                    self.expect(";")?;
                    return Ok(S::Continue(line));
                }
                "return" => {
                    self.i += 1;
                    let e = if self.is_p(";") {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.expect(";")?;
                    return Ok(S::Return(e, line));
                }
                "enum" => {
                    return Err(err(line, "declare o enum fora das funções"));
                }
                _ => {}
            }
        }
        if self.starts_type()
            && !matches!(self.peek_at(1), Tok::P("(") | Tok::P(".") | Tok::P("::"))
        {
            let (ty, st) = self.ty()?;
            let n = self.ident()?;
            return Ok(S::Decl(self.decl_rest(ty, st, n, line)?));
        }
        let e = self.expr()?;
        self.expect(";")?;
        Ok(S::Expr(e))
    }

    // ------------------------------------------------------------ expressões
    pub fn expr(&mut self) -> R<E> {
        let first = self.assign()?;
        if !self.is_p(",") {
            return Ok(first);
        }
        let line = first.line;
        let mut v = vec![first];
        while self.eat_p(",") {
            v.push(self.assign()?);
        }
        Ok(E {
            x: X::Comma(v),
            line,
        })
    }

    fn assign(&mut self) -> R<E> {
        let lhs = self.cond()?;
        let op = match self.peek() {
            Tok::P(p)
                if matches!(
                    *p,
                    "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
                ) =>
            {
                *p
            }
            _ => return Ok(lhs),
        };
        self.i += 1;
        let rhs = if self.is_p("{") {
            self.init_list()?
        } else {
            self.assign()?
        };
        let line = lhs.line;
        Ok(E {
            x: X::Assign(op, Box::new(lhs), Box::new(rhs)),
            line,
        })
    }

    fn cond(&mut self) -> R<E> {
        let c = self.bin(0)?;
        if self.eat_p("?") {
            let a = self.assign()?;
            self.expect(":")?;
            let b = self.assign()?;
            let line = c.line;
            return Ok(E {
                x: X::Cond(Box::new(c), Box::new(a), Box::new(b)),
                line,
            });
        }
        Ok(c)
    }

    fn bin(&mut self, level: usize) -> R<E> {
        const LEVELS: [&[&str]; 10] = [
            &["||"],
            &["&&"],
            &["|"],
            &["^"],
            &["&"],
            &["==", "!="],
            &["<", "<=", ">", ">="],
            &["<<", ">>"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut l = self.bin(level + 1)?;
        loop {
            let op = match self.peek() {
                Tok::P(p) if LEVELS[level].contains(p) => *p,
                _ => break,
            };
            self.i += 1;
            let r = self.bin(level + 1)?;
            let line = l.line;
            l = E {
                x: X::Bin(op, Box::new(l), Box::new(r)),
                line,
            };
        }
        Ok(l)
    }

    fn unary(&mut self) -> R<E> {
        let line = self.line();
        let op = match self.peek() {
            Tok::P(p) if matches!(*p, "-" | "+" | "!" | "~" | "++" | "--" | "*" | "&") => *p,
            Tok::Id(s) if s == "sizeof" => {
                self.i += 1;
                let paren = self.eat_p("(");
                let e = if paren && self.starts_type() {
                    let (t, _) = self.ty()?;
                    E {
                        x: X::SizeofTy(t),
                        line,
                    }
                } else {
                    let inner = self.unary()?;
                    E {
                        x: X::SizeofE(Box::new(inner)),
                        line,
                    }
                };
                if paren {
                    self.expect(")")?;
                }
                return self.postfix(e);
            }
            _ => return self.postfix_start(),
        };
        self.i += 1;
        let e = self.unary()?;
        Ok(match op {
            "++" => E {
                x: X::Inc(true, 1, Box::new(e)),
                line,
            },
            "--" => E {
                x: X::Inc(true, -1, Box::new(e)),
                line,
            },
            "+" => e,
            "*" | "&" => return Err(err(line, "ponteiros ainda não são aceitos no modo Arduino")),
            o => E {
                x: X::Un(o, Box::new(e)),
                line,
            },
        })
    }

    fn postfix_start(&mut self) -> R<E> {
        let line = self.line();
        // conversão (tipo) expr
        if self.is_p("(") {
            let save = self.i;
            self.i += 1;
            if self.starts_type() {
                let (t, _) = self.ty()?;
                if self.eat_p(")") {
                    let e = self.unary()?;
                    return Ok(E {
                        x: X::Cast(t, Box::new(e)),
                        line,
                    });
                }
            }
            self.i = save;
        }
        let e = self.primary()?;
        self.postfix(e)
    }

    fn primary(&mut self) -> R<E> {
        let line = self.line();
        let x = match self.next() {
            Tok::Int(v, _) => X::Int(v),
            Tok::Float(v) => X::Float(v),
            Tok::Char(v) => X::Char(v),
            Tok::Str(s) => X::Str(s),
            Tok::P("(") => {
                let e = self.expr()?;
                self.expect(")")?;
                return Ok(e);
            }
            Tok::Id(name) => {
                if matches!(
                    name.as_str(),
                    "static_cast" | "reinterpret_cast" | "const_cast"
                ) {
                    self.expect("<")?;
                    let (t, _) = self.ty()?;
                    self.expect(">")?;
                    self.expect("(")?;
                    let e = self.expr()?;
                    self.expect(")")?;
                    return Ok(E {
                        x: X::Cast(t, Box::new(e)),
                        line,
                    });
                }
                // Classe::constante (ex.: Keypad::... ) vira só o nome
                let mut name = name;
                while self.eat_p("::") {
                    name = self.ident()?;
                }
                if self.is_p("(") {
                    self.i += 1;
                    let mut args = Vec::new();
                    if !self.eat_p(")") {
                        loop {
                            args.push(self.assign()?);
                            if !self.eat_p(",") {
                                break;
                            }
                        }
                        self.expect(")")?;
                    }
                    X::Call(name, args)
                } else if let Some(v) = binary_literal(&name) {
                    X::Int(v)
                } else {
                    X::Var(name)
                }
            }
            t => {
                return Err(err(
                    line,
                    format!("expressão esperada, encontrado {}", show(&t)),
                ));
            }
        };
        Ok(E { x, line })
    }

    fn postfix(&mut self, mut e: E) -> R<E> {
        loop {
            let line = self.line();
            if self.eat_p("[") {
                let idx = self.expr()?;
                self.expect("]")?;
                e = E {
                    x: X::Index(Box::new(e), Box::new(idx)),
                    line,
                };
            } else if self.eat_p(".") || self.eat_p("->") {
                let m = self.ident()?;
                let mut args = Vec::new();
                if self.eat_p("(") {
                    if !self.eat_p(")") {
                        loop {
                            args.push(self.assign()?);
                            if !self.eat_p(",") {
                                break;
                            }
                        }
                        self.expect(")")?;
                    }
                }
                e = E {
                    x: X::Method(Box::new(e), m, args),
                    line,
                };
            } else if self.eat_p("++") {
                e = E {
                    x: X::Inc(false, 1, Box::new(e)),
                    line,
                };
            } else if self.eat_p("--") {
                e = E {
                    x: X::Inc(false, -1, Box::new(e)),
                    line,
                };
            } else {
                return Ok(e);
            }
        }
    }
}

fn is_type_word(s: &str) -> bool {
    matches!(
        s,
        "const"
            | "volatile"
            | "static"
            | "unsigned"
            | "signed"
            | "long"
            | "short"
            | "int"
            | "char"
            | "float"
            | "double"
            | "bool"
            | "boolean"
            | "void"
            | "byte"
            | "word"
            | "uint8_t"
            | "int8_t"
            | "uint16_t"
            | "int16_t"
            | "uint32_t"
            | "int32_t"
            | "uint64_t"
            | "int64_t"
            | "size_t"
            | "String"
            | "inline"
            | "register"
            | "extern"
            | "constexpr"
            | "auto"
    )
}

/// B1010 (constantes binárias do Arduino).
fn binary_literal(s: &str) -> Option<i64> {
    let d = s.strip_prefix('B')?;
    if d.is_empty() || d.len() > 8 || !d.chars().all(|c| c == '0' || c == '1') {
        return None;
    }
    i64::from_str_radix(d, 2).ok()
}

pub fn const_eval(e: &E, consts: &[(String, i64)]) -> Option<i64> {
    Some(match &e.x {
        X::Int(v) | X::Char(v) => *v,
        X::Var(n) => consts.iter().rev().find(|c| &c.0 == n)?.1,
        X::Un("-", a) => -const_eval(a, consts)?,
        X::Un("~", a) => !const_eval(a, consts)?,
        X::Bin(op, a, b) => {
            let (a, b) = (const_eval(a, consts)?, const_eval(b, consts)?);
            match *op {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "/" if b != 0 => a / b,
                "%" if b != 0 => a % b,
                "<<" => a << (b & 63),
                ">>" => a >> (b & 63),
                "|" => a | b,
                "&" => a & b,
                "^" => a ^ b,
                _ => return None,
            }
        }
        X::Cast(_, a) => const_eval(a, consts)?,
        _ => return None,
    })
}

fn show(t: &Tok) -> String {
    match t {
        Tok::Id(s) => format!("'{s}'"),
        Tok::Int(v, _) => v.to_string(),
        Tok::Float(v) => v.to_string(),
        Tok::Str(s) => format!("\"{s}\""),
        Tok::Char(c) => format!("'{}'", char::from_u32(*c as u32).unwrap_or('?')),
        Tok::P(p) => format!("'{p}'"),
        Tok::Eof => "o fim do arquivo".into(),
    }
}
