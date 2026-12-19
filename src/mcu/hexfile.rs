//! Leitura e escrita de arquivos Intel HEX (saída do MPLAB XC8, MPASM etc.).
use std::collections::BTreeMap;

/// {endereço de byte: valor}
pub type HexData = BTreeMap<u32, u8>;

pub fn parse_hex(text: &str) -> Result<HexData, String> {
    let mut data = HexData::new();
    let mut upper: u32 = 0;
    for (n, line) in text.lines().enumerate() {
        let n = n + 1;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(hex) = line.strip_prefix(':') else {
            return Err(format!("linha {n}: não começa com ':'"));
        };
        if hex.len() % 2 != 0 || !hex.is_ascii() {
            return Err(format!("linha {n}: caracteres inválidos"));
        }
        let raw: Result<Vec<u8>, _> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
            .collect();
        let raw = raw.map_err(|_| format!("linha {n}: caracteres inválidos"))?;
        if raw.len() < 5 || raw.len() != raw[0] as usize + 5 {
            return Err(format!("linha {n}: tamanho de registro inválido"));
        }
        if raw.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 {
            return Err(format!("linha {n}: checksum inválido"));
        }
        let (count, addr, kind) = (
            raw[0] as usize,
            (raw[1] as u32) << 8 | raw[2] as u32,
            raw[3],
        );
        let payload = &raw[4..4 + count];
        match kind {
            0x00 => {
                for (i, b) in payload.iter().enumerate() {
                    data.insert(upper + addr + i as u32, *b);
                }
            }
            0x01 => break,
            0x02 if payload.len() >= 2 => {
                upper = ((payload[0] as u32) << 8 | payload[1] as u32) << 4
            }
            0x04 if payload.len() >= 2 => {
                upper = ((payload[0] as u32) << 8 | payload[1] as u32) << 16
            }
            _ => {}
        }
    }
    Ok(data)
}

pub fn write_hex(data: &HexData) -> String {
    let mut lines = Vec::new();
    let record = |lines: &mut Vec<String>, kind: u8, addr: u32, payload: &[u8]| {
        let mut rec = vec![payload.len() as u8, (addr >> 8) as u8, addr as u8, kind];
        rec.extend_from_slice(payload);
        let sum = rec.iter().fold(0u8, |a, b| a.wrapping_add(*b));
        rec.push(sum.wrapping_neg());
        lines.push(format!(
            ":{}",
            rec.iter().map(|b| format!("{b:02X}")).collect::<String>()
        ));
    };
    let addrs: Vec<u32> = data.keys().copied().collect();
    let mut upper: i64 = -1;
    let mut i = 0;
    while i < addrs.len() {
        let start = addrs[i];
        if (start >> 16) as i64 != upper {
            upper = (start >> 16) as i64;
            record(&mut lines, 0x04, 0, &[(upper >> 8) as u8, upper as u8]);
        }
        let mut chunk = vec![data[&start]];
        while i + chunk.len() < addrs.len()
            && addrs[i + chunk.len()] == start + chunk.len() as u32
            && chunk.len() < 16
            && ((start + chunk.len() as u32) >> 16) as i64 == upper
        {
            chunk.push(data[&(start + chunk.len() as u32)]);
        }
        record(&mut lines, 0x00, start & 0xFFFF, &chunk);
        i += chunk.len();
    }
    lines.push(":00000001FF".into());
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ida_e_volta() {
        let mut d = HexData::new();
        for i in 0..40u32 {
            d.insert(i, i as u8 * 3);
        }
        d.insert(0x300005, 0x81);
        let txt = write_hex(&d);
        assert_eq!(parse_hex(&txt).unwrap(), d);
        assert!(parse_hex(":0100000000FE").is_err());
    }
}
