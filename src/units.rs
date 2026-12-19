//! Valores com prefixos de engenharia ("4k7", "10u", "1M", "2.2nF"), como na versão em Python.
//!
//! `M` é mega (convenção do usuário) e `m` é mili; `meg` também é aceito.

fn prefix(p: &str) -> Option<f64> {
    Some(match p {
        "f" => 1e-15,
        "p" => 1e-12,
        "n" => 1e-9,
        "u" | "µ" | "μ" => 1e-6,
        "m" => 1e-3,
        "k" | "K" => 1e3,
        "M" | "meg" | "Meg" | "MEG" => 1e6,
        "G" => 1e9,
        "T" => 1e12,
        _ => return None,
    })
}

const UNITS: [&str; 11] = ["ohms", "ohm", "Ω", "Hz", "V", "A", "F", "H", "s", "W", "%"];

fn is_unit(rest: &str) -> bool {
    let r = rest.trim();
    r.is_empty() || UNITS.iter().any(|u| u.eq_ignore_ascii_case(r))
}

/// Lê um número decimal no começo de `s`; devolve o número e o resto.
fn leading_number(s: &str) -> Option<(f64, &str)> {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let digits_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut any = i > digits_start;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let f = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        any |= i > f;
    }
    if !any {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let e = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > e {
            i = j;
        }
    }
    s[..i].parse().ok().map(|v| (v, &s[i..]))
}

/// Converte texto com prefixo de engenharia em número: `"4k7"` → 4700, `"1M"` → 1e6, `"10uF"` → 1e-5.
pub fn parse_value(text: &str) -> Result<f64, String> {
    let s = text.trim().replace(',', ".");
    if s.is_empty() {
        return Err("valor vazio".into());
    }
    // notação com o prefixo no lugar da vírgula: 4k7, 2R2, 1M5
    if let Some(pos) = s.find(|c: char| "RkKMGmunp".contains(c)) {
        let (whole, rest) = s.split_at(pos);
        let pre = &rest[..1];
        let after = &rest[1..];
        let frac_len = after.bytes().take_while(|c| c.is_ascii_digit()).count();
        if !whole.is_empty()
            && whole.bytes().all(|c| c.is_ascii_digit())
            && frac_len > 0
            && is_unit(&after[frac_len..])
        {
            let mult = if pre == "R" {
                1.0
            } else {
                prefix(pre).unwrap()
            };
            let v: f64 = format!("{whole}.{}", &after[..frac_len])
                .parse()
                .map_err(|_| format!("valor inválido: {text:?}"))?;
            return Ok(v * mult);
        }
    }
    let (num, rest) = leading_number(&s).ok_or_else(|| format!("valor inválido: {text:?}"))?;
    let rest = rest.trim_start();
    for p in ["meg", "MEG"] {
        if let Some(r) = rest.strip_prefix(p) {
            if is_unit(r) {
                return Ok(num * 1e6);
            }
        }
    }
    let mut chars = rest.chars();
    if let Some(c) = chars.next() {
        let mut buf = [0u8; 4];
        if let Some(m) = prefix(c.encode_utf8(&mut buf)) {
            let after = chars.as_str();
            if is_unit(after) {
                return Ok(num * m);
            }
        }
    }
    if is_unit(rest) {
        return Ok(num);
    }
    Err(format!("valor inválido: {text:?}"))
}

const FMT: [(f64, &str); 10] = [
    (1e12, "T"),
    (1e9, "G"),
    (1e6, "M"),
    (1e3, "k"),
    (1.0, ""),
    (1e-3, "m"),
    (1e-6, "µ"),
    (1e-9, "n"),
    (1e-12, "p"),
    (1e-15, "f"),
];

/// Formata com `digits` algarismos significativos, sem zeros à direita (como o `%g` do Python).
pub fn fmt_sig(v: f64, digits: usize) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if !v.is_finite() {
        return format!("{v}");
    }
    let exp = v.abs().log10().floor() as i32;
    if exp < -4 || exp >= digits as i32 {
        let s = format!("{:.*e}", digits.saturating_sub(1), v);
        let (m, e) = s.split_once('e').unwrap();
        let m = if m.contains('.') {
            m.trim_end_matches('0').trim_end_matches('.')
        } else {
            m
        };
        let e: i32 = e.parse().unwrap();
        return format!("{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    }
    let decimals = (digits as i32 - 1 - exp).max(0) as usize;
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// Formata com prefixo de engenharia: 4700 → `"4.7k"`; com unidade, `"4.7 kΩ"`.
pub fn format_value(value: f64, unit: &str, digits: usize) -> String {
    if value == 0.0 {
        return if unit.is_empty() {
            "0".into()
        } else {
            format!("0 {unit}")
        };
    }
    if !value.is_finite() {
        return format!("{value}{unit}");
    }
    let a = value.abs();
    let (mult, pre) = FMT
        .iter()
        .copied()
        .find(|(m, _)| a >= m * 0.9995)
        .unwrap_or((1e-15, "f"));
    let num = fmt_sig(value / mult, digits);
    if unit.is_empty() {
        format!("{num}{pre}")
    } else {
        format!("{num} {pre}{unit}").trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixos() {
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b.abs().max(1e-30);
        assert!(close(parse_value("4k7").unwrap(), 4700.0));
        assert!(close(parse_value("1M").unwrap(), 1e6));
        assert!(close(parse_value("1m").unwrap(), 1e-3));
        assert!(close(parse_value("2R2").unwrap(), 2.2));
        assert!(close(parse_value("10u").unwrap(), 1e-5));
        assert!(close(parse_value("10µF").unwrap(), 1e-5));
        assert!(close(parse_value("2.2n").unwrap(), 2.2e-9));
        assert!(close(parse_value("1meg").unwrap(), 1e6));
        assert!(close(parse_value("1.8e-14").unwrap(), 1.8e-14));
        assert!(close(parse_value("5V").unwrap(), 5.0));
        assert!(close(parse_value("1k Ω").unwrap(), 1000.0));
        assert!(close(parse_value("0,5").unwrap(), 0.5));
        assert!(close(parse_value("-3").unwrap(), -3.0));
        assert!(parse_value("abc").is_err());
        assert!(parse_value("1x").is_err());
        assert!(parse_value("{R}/2").is_err());
        assert_eq!(format_value(4700.0, "", 3), "4.7k");
        assert_eq!(format_value(4700.0, "Ω", 3), "4.7 kΩ");
        assert_eq!(format_value(1e-5, "F", 3), "10 µF");
        assert_eq!(format_value(0.0, "V", 3), "0 V");
        assert_eq!(fmt_sig(0.000123, 3), "0.000123");
        assert_eq!(fmt_sig(1e-9, 3), "1e-09");
    }
}
