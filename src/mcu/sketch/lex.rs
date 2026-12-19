//! Léxico e pré-processador dos sketches (.ino).
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Id(String),
    Int(i64, bool),
    Float(f64),
    Str(String),
    Char(i64),
    P(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub t: Tok,
    pub line: u32,
}

const PUNCT: [&str; 48] = [
    "<<=", ">>=", "...", "->", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "+=",
    "-=", "*=", "/=", "%=", "&=", "|=", "^=", "::", "+", "-", "*", "/", "%", "<", ">", "=", "!",
    "~", "&", "|", "^", "?", ":", ";", ",", ".", "(", ")", "[", "]", "{", "}", "#",
];

pub fn err(line: u32, msg: impl Into<String>) -> String {
    format!("linha {line}: {}", msg.into())
}

/// Tokens de uma linha de código (sem pré-processador).
fn lex_text(src: &str, first_line: u32, out: &mut Vec<Token>) -> Result<(), String> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut line = first_line;
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Token {
                t: Tok::Id(src[s..i].to_string()),
                line,
            });
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            let s = i;
            let (radix, start) = if c == b'0' && i + 1 < b.len() && (b[i + 1] | 32) == b'x' {
                (16, i + 2)
            } else if c == b'0' && i + 1 < b.len() && (b[i + 1] | 32) == b'b' {
                (2, i + 2)
            } else {
                (10, i)
            };
            i = start;
            let mut is_float = false;
            while i < b.len() {
                let d = b[i];
                let ok = match radix {
                    16 => d.is_ascii_hexdigit(),
                    2 => d == b'0' || d == b'1',
                    _ => {
                        if d == b'.' || ((d | 32) == b'e' && i > s) {
                            is_float = true;
                            if (d | 32) == b'e'
                                && i + 1 < b.len()
                                && (b[i + 1] == b'-' || b[i + 1] == b'+')
                            {
                                i += 1;
                            }
                            true
                        } else {
                            d.is_ascii_digit()
                        }
                    }
                };
                if !ok {
                    break;
                }
                i += 1;
            }
            let body = &src[start..i];
            let mut unsigned = false;
            while i < b.len() && matches!(b[i] | 32, b'u' | b'l' | b'f') {
                if (b[i] | 32) == b'u' {
                    unsigned = true;
                }
                if (b[i] | 32) == b'f' && radix == 10 {
                    is_float = true;
                }
                i += 1;
            }
            let t = if is_float {
                Tok::Float(
                    body.parse()
                        .map_err(|_| err(line, format!("número inválido {}", &src[s..i])))?,
                )
            } else {
                let v = i64::from_str_radix(body, radix)
                    .or_else(|_| u64::from_str_radix(body, radix).map(|v| v as i64))
                    .map_err(|_| err(line, format!("número inválido {}", &src[s..i])))?;
                Tok::Int(v, unsigned)
            };
            out.push(Token { t, line });
            continue;
        }
        if c == b'"' || c == b'\'' {
            let q = c;
            i += 1;
            let mut s = String::new();
            let mut chars = src[i..].char_indices();
            let mut end = None;
            while let Some((k, ch)) = chars.next() {
                match ch {
                    '\\' => {
                        let (_, e) = chars.next().ok_or_else(|| err(line, "texto sem fim"))?;
                        s.push(match e {
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            '0' => '\0',
                            '\\' => '\\',
                            '\'' => '\'',
                            '"' => '"',
                            o => o,
                        });
                    }
                    '\n' => return Err(err(line, "texto sem aspas de fechamento")),
                    ch if ch as u32 == q as u32 => {
                        end = Some(i + k + 1);
                        break;
                    }
                    ch => s.push(ch),
                }
            }
            i = end.ok_or_else(|| err(line, "texto sem aspas de fechamento"))?;
            if q == b'"' {
                // "a" "b" juntos viram um texto só
                if let Some(Token {
                    t: Tok::Str(prev), ..
                }) = out.last_mut()
                {
                    prev.push_str(&s);
                    continue;
                }
                out.push(Token {
                    t: Tok::Str(s),
                    line,
                });
            } else {
                let v = s.chars().next().map(|c| c as i64).unwrap_or(0);
                out.push(Token {
                    t: Tok::Char(v),
                    line,
                });
            }
            continue;
        }
        let rest = &src[i..];
        match PUNCT.iter().find(|p| rest.starts_with(**p)) {
            Some(p) => {
                out.push(Token { t: Tok::P(p), line });
                i += p.len();
            }
            None => {
                let ch = rest.chars().next().unwrap();
                return Err(err(line, format!("caractere inesperado {ch:?}")));
            }
        }
    }
    Ok(())
}

/// Remove comentários mantendo as quebras de linha.
fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let b: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut in_str: Option<char> = None;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = in_str {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == q || c == '\n' {
                in_str = None;
            }
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            in_str = Some(c);
            out.push(c);
            i += 1;
        } else if c == '/' && i + 1 < b.len() && b[i + 1] == '/' {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && i + 1 < b.len() && b[i + 1] == '*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                if b[i] == '\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

#[derive(Clone)]
struct Macro {
    params: Option<Vec<String>>,
    body: Vec<Tok>,
}

pub struct Pre {
    pub tokens: Vec<Token>,
    pub includes: Vec<String>,
}

/// Pré-processa e separa em tokens: #include, #define (com e sem parâmetros),
/// #ifdef/#ifndef/#if/#else/#endif e #undef.
pub fn preprocess(src: &str, predefined: &[(&str, &str)]) -> Result<Pre, String> {
    let text = strip_comments(src)
        .replace("\\\r\n", " ")
        .replace("\\\n", " ");
    let mut macros: HashMap<String, Macro> = HashMap::new();
    for (k, v) in predefined {
        let mut t = Vec::new();
        lex_text(v, 0, &mut t)?;
        macros.insert(
            k.to_string(),
            Macro {
                params: None,
                body: t.into_iter().map(|x| x.t).collect(),
            },
        );
    }
    let mut raw = Vec::new();
    let mut includes = Vec::new();
    // pilha do #if: (este ramo vale, algum ramo já valeu)
    let mut cond: Vec<(bool, bool)> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let ln = n as u32 + 1;
        let active = cond.iter().all(|c| c.0);
        let t = line.trim_start();
        if let Some(d) = t.strip_prefix('#') {
            let d = d.trim_start();
            let (word, rest) = d.split_once(|c: char| c.is_whitespace()).unwrap_or((d, ""));
            let rest = rest.trim();
            match word {
                "ifdef" | "ifndef" => {
                    let def = macros.contains_key(rest.split_whitespace().next().unwrap_or(""));
                    let v = if word == "ifdef" { def } else { !def };
                    cond.push((v, v));
                }
                "if" => {
                    let v = eval_if(rest, &macros);
                    cond.push((v, v));
                }
                "elif" => {
                    let top = cond.last_mut().ok_or_else(|| err(ln, "#elif sem #if"))?;
                    let v = !top.1 && eval_if(rest, &macros);
                    top.0 = v;
                    top.1 |= v;
                }
                "else" => {
                    let top = cond.last_mut().ok_or_else(|| err(ln, "#else sem #if"))?;
                    top.0 = !top.1;
                    top.1 = true;
                }
                "endif" => {
                    cond.pop().ok_or_else(|| err(ln, "#endif sem #if"))?;
                }
                _ if !active => {}
                "include" => {
                    let name = rest
                        .trim_matches(|c| c == '<' || c == '>' || c == '"')
                        .to_string();
                    includes.push(name);
                }
                "define" => {
                    let name_end = rest
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .unwrap_or(rest.len());
                    let name = rest[..name_end].to_string();
                    let after = &rest[name_end..];
                    let (params, body) = if let Some(a) = after.strip_prefix('(') {
                        let close = a.find(')').ok_or_else(|| err(ln, "#define sem )"))?;
                        let ps = a[..close]
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        (Some(ps), &a[close + 1..])
                    } else {
                        (None, after)
                    };
                    let mut toks = Vec::new();
                    lex_text(body, ln, &mut toks)?;
                    macros.insert(
                        name,
                        Macro {
                            params,
                            body: toks.into_iter().map(|t| t.t).collect(),
                        },
                    );
                }
                "undef" => {
                    macros.remove(rest);
                }
                "pragma" | "error" | "warning" | "line" => {}
                _ => {}
            }
            continue;
        }
        if active {
            lex_text(line, ln, &mut raw)?;
        }
    }
    let mut tokens = Vec::with_capacity(raw.len());
    expand(&raw, &macros, &mut tokens, &mut Vec::new())?;
    let last = tokens.last().map(|t| t.line).unwrap_or(1);
    tokens.push(Token {
        t: Tok::Eof,
        line: last,
    });
    Ok(Pre { tokens, includes })
}

fn eval_if(expr: &str, macros: &HashMap<String, Macro>) -> bool {
    let e = expr.trim();
    if let Some(inner) = e.strip_prefix("defined") {
        let name = inner.trim().trim_matches(|c| c == '(' || c == ')').trim();
        return macros.contains_key(name);
    }
    if let Some(inner) = e.strip_prefix("!defined") {
        let name = inner.trim().trim_matches(|c| c == '(' || c == ')').trim();
        return !macros.contains_key(name);
    }
    if let Ok(v) = e.parse::<i64>() {
        return v != 0;
    }
    if let Some(m) = macros.get(e)
        && let [Tok::Int(v, _)] = m.body.as_slice()
    {
        return *v != 0;
    }
    false
}

fn expand(
    src: &[Token],
    macros: &HashMap<String, Macro>,
    out: &mut Vec<Token>,
    busy: &mut Vec<String>,
) -> Result<(), String> {
    if busy.len() > 32 {
        return Err("macro com expansão recursiva demais".into());
    }
    let mut i = 0;
    while i < src.len() {
        let tk = &src[i];
        if let Tok::Id(name) = &tk.t
            && let Some(m) = macros.get(name)
            && !busy.contains(name)
        {
            match &m.params {
                None => {
                    let body: Vec<Token> = m
                        .body
                        .iter()
                        .map(|t| Token {
                            t: t.clone(),
                            line: tk.line,
                        })
                        .collect();
                    busy.push(name.clone());
                    expand(&body, macros, out, busy)?;
                    busy.pop();
                    i += 1;
                    continue;
                }
                Some(params) => {
                    if src.get(i + 1).map(|t| &t.t) == Some(&Tok::P("(")) {
                        // junta os argumentos respeitando parênteses
                        let mut args: Vec<Vec<Token>> = vec![Vec::new()];
                        let mut lvl = 0;
                        let mut j = i + 2;
                        while j < src.len() {
                            match &src[j].t {
                                Tok::P("(") => lvl += 1,
                                Tok::P(")") if lvl == 0 => break,
                                Tok::P(")") => lvl -= 1,
                                Tok::P(",") if lvl == 0 => {
                                    args.push(Vec::new());
                                    j += 1;
                                    continue;
                                }
                                _ => {}
                            }
                            args.last_mut().unwrap().push(src[j].clone());
                            j += 1;
                        }
                        if params.is_empty() && args.len() == 1 && args[0].is_empty() {
                            args.clear();
                        }
                        let mut body = Vec::new();
                        for t in &m.body {
                            if let Tok::Id(p) = t
                                && let Some(k) = params.iter().position(|x| x == p)
                            {
                                body.push(Token {
                                    t: Tok::P("("),
                                    line: tk.line,
                                });
                                body.extend(args.get(k).cloned().unwrap_or_default());
                                body.push(Token {
                                    t: Tok::P(")"),
                                    line: tk.line,
                                });
                            } else {
                                body.push(Token {
                                    t: t.clone(),
                                    line: tk.line,
                                });
                            }
                        }
                        busy.push(name.clone());
                        expand(&body, macros, out, busy)?;
                        busy.pop();
                        i = j + 1;
                        continue;
                    }
                }
            }
        }
        out.push(tk.clone());
        i += 1;
    }
    Ok(())
}
