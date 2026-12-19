//! Expressões de parâmetros das definições de componentes, como `"{R}*(1-{pos})"` ou `"{Vf}/2"`.
//!
//! Cada `{nome}` vale o número do parâmetro. Aceita números com prefixo (`2*4k7`, `10u/2`),
//! `+ - * / ** %`, parênteses, `min max abs sqrt exp log log10 sin cos` e `pi`. É um interpretador
//! próprio, sem nenhum `eval`.
use crate::units::parse_value;
use std::collections::{BTreeSet, HashMap};

pub type Values = HashMap<String, f64>;

/// Nomes citados como `{nome}` no texto.
pub fn referenced_names(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(a) = rest.find('{') {
        let after = &rest[a + 1..];
        if let Some(b) = after.find('}') {
            let name = &after[..b];
            if is_ident(name) {
                out.insert(name.to_string());
            }
            rest = &after[b + 1..];
        } else {
            break;
        }
    }
    out
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(ch) if ch.is_ascii_alphabetic() || ch == '_')
        && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Avalia um valor de parâmetro: número, número com prefixo ou expressão.
pub fn evaluate(text: &str, params: &Values) -> Result<f64, String> {
    let s = text.trim();
    if let Ok(v) = parse_value(s) {
        return Ok(v);
    }
    let mut p = Parser {
        src: text,
        chars: s.chars().collect(),
        pos: 0,
        params,
    };
    let v = p.expr()?;
    p.skip_ws();
    if p.pos != p.chars.len() {
        return Err(format!("expressão inválida: {text:?}"));
    }
    if v.is_nan() {
        return Err(format!("resultado indefinido em {text:?}"));
    }
    Ok(v)
}

struct Parser<'a> {
    src: &'a str,
    chars: Vec<char>,
    pos: usize,
    params: &'a Values,
}

impl Parser<'_> {
    fn err(&self) -> String {
        format!("expressão inválida: {:?}", self.src)
    }
    fn skip_ws(&mut self) {
        while self.pos < self.chars.len() && self.chars[self.pos].is_whitespace() {
            self.pos += 1;
        }
    }
    fn peek(&mut self) -> Option<char> {
        self.skip_ws();
        self.chars.get(self.pos).copied()
    }
    fn eat(&mut self, s: &str) -> bool {
        self.skip_ws();
        let n = s.chars().count();
        if self.chars.len() >= self.pos + n
            && self.chars[self.pos..self.pos + n]
                .iter()
                .copied()
                .eq(s.chars())
        {
            self.pos += n;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Result<f64, String> {
        let mut v = self.term()?;
        loop {
            if self.eat("+") {
                v += self.term()?;
            } else if self.eat("-") {
                v -= self.term()?;
            } else {
                return Ok(v);
            }
        }
    }
    fn term(&mut self) -> Result<f64, String> {
        let mut v = self.unary()?;
        loop {
            self.skip_ws();
            if self.chars.get(self.pos) == Some(&'*') && self.chars.get(self.pos + 1) != Some(&'*')
            {
                self.pos += 1;
                v *= self.unary()?;
            } else if self.eat("/") {
                let d = self.unary()?;
                if d == 0.0 {
                    return Err(format!("divisão por zero em {:?}", self.src));
                }
                v /= d;
            } else if self.eat("%") {
                let d = self.unary()?;
                if d == 0.0 {
                    return Err(format!("divisão por zero em {:?}", self.src));
                }
                v -= d * (v / d).floor();
            } else {
                return Ok(v);
            }
        }
    }
    fn unary(&mut self) -> Result<f64, String> {
        if self.eat("-") {
            return Ok(-self.unary()?);
        }
        if self.eat("+") {
            return self.unary();
        }
        self.power()
    }
    fn power(&mut self) -> Result<f64, String> {
        let base = self.atom()?;
        if self.eat("**") {
            let e = self.unary()?;
            return Ok(base.powf(e));
        }
        Ok(base)
    }
    fn atom(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some('(') => {
                self.pos += 1;
                let v = self.expr()?;
                if !self.eat(")") {
                    return Err(self.err());
                }
                Ok(v)
            }
            Some('{') => {
                let start = self.pos + 1;
                let end = self.chars[start..]
                    .iter()
                    .position(|&c| c == '}')
                    .ok_or_else(|| self.err())?
                    + start;
                let name: String = self.chars[start..end].iter().collect();
                self.pos = end + 1;
                self.params
                    .get(&name)
                    .copied()
                    .ok_or_else(|| format!("parâmetro desconhecido {{{name}}} em {:?}", self.src))
            }
            Some(c) if c.is_ascii_digit() || c == '.' => self.number(),
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let start = self.pos;
                while self.pos < self.chars.len()
                    && (self.chars[self.pos].is_ascii_alphanumeric() || self.chars[self.pos] == '_')
                {
                    self.pos += 1;
                }
                let name: String = self.chars[start..self.pos].iter().collect();
                if name == "pi" {
                    return Ok(std::f64::consts::PI);
                }
                if !self.eat("(") {
                    return Err(format!("construção não permitida em {:?}", self.src));
                }
                let mut args = Vec::new();
                if !self.eat(")") {
                    loop {
                        args.push(self.expr()?);
                        if self.eat(")") {
                            break;
                        }
                        if !self.eat(",") {
                            return Err(self.err());
                        }
                    }
                }
                call(&name, &args)
                    .ok_or_else(|| format!("construção não permitida em {:?}", self.src))
            }
            _ => Err(self.err()),
        }
    }
    fn number(&mut self) -> Result<f64, String> {
        let c = &self.chars;
        let start = self.pos;
        let mut i = self.pos;
        while i < c.len() && c[i].is_ascii_digit() {
            i += 1;
        }
        let int_end = i;
        // 4k7, 2R2: prefixo no lugar da vírgula
        if int_end > start
            && i + 1 < c.len()
            && "RkKMGmunpµ".contains(c[i])
            && c[i + 1].is_ascii_digit()
        {
            let mut j = i + 1;
            while j < c.len() && c[j].is_ascii_digit() {
                j += 1;
            }
            let next_ok = j >= c.len()
                || !(c[j].is_alphanumeric() || c[j] == '_' || c[j] == '.' || c[j] == '(');
            if next_ok {
                let txt: String = c[start..j].iter().collect();
                self.pos = j;
                return parse_value(&txt).map_err(|_| self.err());
            }
        }
        if i < c.len() && c[i] == '.' {
            i += 1;
            while i < c.len() && c[i].is_ascii_digit() {
                i += 1;
            }
        }
        if i < c.len() && (c[i] == 'e' || c[i] == 'E') {
            let mut j = i + 1;
            if j < c.len() && (c[j] == '+' || c[j] == '-') {
                j += 1;
            }
            let e = j;
            while j < c.len() && c[j].is_ascii_digit() {
                j += 1;
            }
            if j > e {
                i = j;
            }
        }
        let txt: String = c[start..i].iter().collect();
        let mut v: f64 = txt.parse().map_err(|_| self.err())?;
        // prefixo de engenharia logo depois do número (10u, 2.2n, 1meg)
        let not_word =
            |k: usize| k >= c.len() || !(c[k].is_alphanumeric() || c[k] == '_' || c[k] == '(');
        let rest: String = c[i..c.len().min(i + 3)].iter().collect();
        if (rest == "meg" || rest == "MEG") && not_word(i + 3) {
            v *= 1e6;
            i += 3;
        } else if i < c.len() && "fpnuµmkKMGT".contains(c[i]) && not_word(i + 1) {
            v *= parse_value(&format!("1{}", c[i])).unwrap_or(1.0);
            i += 1;
        }
        self.pos = i;
        Ok(v)
    }
}

fn call(name: &str, a: &[f64]) -> Option<f64> {
    Some(match (name, a.len()) {
        ("min", n) if n >= 1 => a.iter().copied().fold(f64::INFINITY, f64::min),
        ("max", n) if n >= 1 => a.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        ("abs", 1) => a[0].abs(),
        ("sqrt", 1) => a[0].sqrt(),
        ("exp", 1) => a[0].exp(),
        ("log", 1) => a[0].ln(),
        ("log", 2) => a[0].ln() / a[1].ln(),
        ("log10", 1) => a[0].log10(),
        ("sin", 1) => a[0].sin(),
        ("cos", 1) => a[0].cos(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressoes() {
        let mut p = Values::new();
        p.insert("R".into(), 1000.0);
        p.insert("pos".into(), 0.25);
        p.insert("Inom".into(), 0.02);
        p.insert("Vf".into(), 2.0);
        p.insert("N".into(), 2.0);
        let ev = |s: &str| evaluate(s, &p).unwrap();
        assert_eq!(ev("{R}*(1-{pos})"), 750.0);
        assert_eq!(ev("2*4k7"), 9400.0);
        assert!((ev("10u/2") - 5e-6).abs() < 1e-18);
        assert_eq!(ev("-2**2"), -4.0);
        assert_eq!(ev("2**3**2"), 512.0);
        assert_eq!(ev("7 % 3"), 1.0);
        assert_eq!(ev("-7 % 3"), 2.0);
        assert_eq!(ev("max(1, {R}, 3)"), 1000.0);
        assert!((ev("pi") - std::f64::consts::PI).abs() < 1e-15);
        let is = ev("{Inom}/exp({Vf}/({N}*0.025852))");
        assert!((is - 0.02 / (2.0f64 / (2.0 * 0.025852)).exp()).abs() < 1e-25);
        assert_eq!(ev("1.8e-14"), 1.8e-14);
        assert!(evaluate("{X}+1", &p).is_err());
        assert!(evaluate("__import__('os')", &p).is_err());
        assert!(evaluate("1/0", &p).is_err());
        assert_eq!(
            referenced_names("{a}+{b_2}*{a}")
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["a", "b_2"]
        );
    }
}
