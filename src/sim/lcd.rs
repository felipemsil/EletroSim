//! Controlador de LCD alfanumérico compatível com HD44780 (16x2, 20x4...).
//!
//! Só lê os pinos (entradas de alta impedância). Os comandos são aceitos na borda de descida
//! de E, em modo de 8 ou 4 bits, como no controlador real. A leitura (RW = 1) não devolve dados:
//! o firmware enxerga o controlador sempre livre.
use super::elements::{Ctx, Element, Mode, Params};
use super::wave::num;
use std::any::Any;

pub const PIN_ORDER: [&str; 13] = [
    "VSS", "VDD", "RS", "RW", "E", "D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7",
];
const RS: usize = 2;
const RW: usize = 3;
const E: usize = 4;

pub struct Lcd {
    name: String,
    idx: Vec<i32>,
    params: Params,
    pub cols: usize,
    pub rows: usize,
    pub ddram: [u8; 80],
    pub cgram: [u8; 64],
    pub ac: u8,
    cg_mode: bool,
    inc: bool,
    entry_shift: bool,
    pub display_on: bool,
    pub cursor_on: bool,
    pub blink_on: bool,
    eight_bit: bool,
    two_lines: bool,
    shift: i32,
    nibble: Option<u8>,
    pub powered: bool,
    levels: [u8; 13],
    /// Escritas de porta de um microcontrolador ligado direto: (pino do LCD, nível), em ordem.
    pub pending: Vec<(usize, u8)>,
}

/// Conteúdo visível do display.
#[derive(Clone, Debug)]
pub struct Screen {
    pub on: bool,
    pub rows: Vec<Vec<u8>>,
    pub cgram: [u8; 64],
    pub cursor: Option<(usize, usize)>,
    pub underline: bool,
    pub blink: bool,
}

impl Lcd {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let cols = num(params.get("cols"), 16.0).max(1.0) as usize;
        let rows = num(params.get("rows"), 2.0).max(1.0) as usize;
        let mut l = Lcd {
            name,
            idx,
            params,
            cols,
            rows,
            ddram: [b' '; 80],
            cgram: [0; 64],
            ac: 0,
            cg_mode: false,
            inc: true,
            entry_shift: false,
            display_on: false,
            cursor_on: false,
            blink_on: false,
            eight_bit: true,
            two_lines: false,
            shift: 0,
            nibble: None,
            powered: false,
            levels: [0; 13],
            pending: Vec::new(),
        };
        l.reset();
        Ok(l)
    }

    pub fn reset(&mut self) {
        self.ddram = [b' '; 80];
        self.cgram = [0; 64];
        self.ac = 0;
        self.cg_mode = false;
        self.inc = true;
        self.entry_shift = false;
        self.display_on = false;
        self.cursor_on = false;
        self.blink_on = false;
        self.eight_bit = true;
        self.two_lines = false;
        self.shift = 0;
        self.nibble = None;
        self.powered = false;
        self.levels = [0; 13];
    }

    fn set_level(&mut self, k: usize, lvl: u8) {
        let prev = self.levels[k];
        self.levels[k] = lvl;
        if k == E && prev == 1 && lvl == 0 {
            self.strobe();
        }
    }

    fn strobe(&mut self) {
        let lv = self.levels;
        if lv[RW] != 0 {
            if !self.eight_bit {
                self.nibble = if self.nibble.is_some() { None } else { Some(0) };
            }
            return;
        }
        let byte = if self.eight_bit {
            (0..8).map(|i| lv[5 + i] << i).sum::<u8>()
        } else {
            let half = (0..4).map(|i| lv[9 + i] << i).sum::<u8>();
            match self.nibble.take() {
                None => {
                    self.nibble = Some(half);
                    return;
                }
                Some(hi) => hi << 4 | half,
            }
        };
        if lv[RS] != 0 {
            self.write_data(byte)
        } else {
            self.command(byte)
        }
    }

    pub fn command(&mut self, c: u8) {
        if c & 0x80 != 0 {
            self.cg_mode = false;
            self.ac = c & 0x7F;
        } else if c & 0x40 != 0 {
            self.cg_mode = true;
            self.ac = c & 0x3F;
        } else if c & 0x20 != 0 {
            let eight = c & 0x10 != 0;
            if eight != self.eight_bit {
                self.nibble = None;
            }
            self.eight_bit = eight;
            self.two_lines = c & 0x08 != 0;
        } else if c & 0x10 != 0 {
            let right = c & 0x04 != 0;
            if c & 0x08 != 0 {
                self.shift += if right { -1 } else { 1 };
            } else {
                self.move_cursor(right);
            }
        } else if c & 0x08 != 0 {
            self.display_on = c & 0x04 != 0;
            self.cursor_on = c & 0x02 != 0;
            self.blink_on = c & 0x01 != 0;
        } else if c & 0x04 != 0 {
            self.inc = c & 0x02 != 0;
            self.entry_shift = c & 0x01 != 0;
        } else if c & 0x02 != 0 {
            self.ac = 0;
            self.cg_mode = false;
            self.shift = 0;
        } else if c & 0x01 != 0 {
            self.ddram = [b' '; 80];
            self.ac = 0;
            self.cg_mode = false;
            self.inc = true;
            self.shift = 0;
        }
    }

    pub fn write_data(&mut self, b: u8) {
        if self.cg_mode {
            self.cgram[(self.ac & 0x3F) as usize] = b & 0x1F;
            self.ac = if self.inc {
                self.ac.wrapping_add(1)
            } else {
                self.ac.wrapping_sub(1)
            } & 0x3F;
            return;
        }
        let i = self.ram_index(self.ac);
        self.ddram[i] = b;
        self.move_cursor(self.inc);
        if self.entry_shift {
            self.shift += if self.inc { 1 } else { -1 };
        }
    }

    fn ram_index(&self, addr: u8) -> usize {
        let addr = addr as usize;
        if self.two_lines {
            let (line, off) = if addr >= 0x40 {
                (1, addr - 0x40)
            } else {
                (0, addr)
            };
            line * 40 + off.min(39)
        } else {
            addr.min(79)
        }
    }

    fn move_cursor(&mut self, forward: bool) {
        let a = self.ac;
        self.ac = if self.two_lines {
            if forward {
                if a == 0x27 {
                    0x40
                } else if a >= 0x67 {
                    0
                } else {
                    a + 1
                }
            } else if a == 0 {
                0x67
            } else if a == 0x40 {
                0x27
            } else {
                a - 1
            }
        } else if forward {
            (a + 1) % 80
        } else {
            (a + 79) % 80
        };
    }

    pub fn screen(&self) -> Screen {
        let mut rows = Vec::new();
        let mut cursor = None;
        for r in 0..self.rows {
            let line = if self.two_lines {
                Some(r % 2)
            } else if r == 0 {
                Some(0)
            } else {
                None
            };
            let Some(line) = line.filter(|_| self.powered) else {
                rows.push(vec![0x20; self.cols]);
                continue;
            };
            let first = (r / 2) * self.cols;
            let size = if self.two_lines { 40 } else { 80 } as i64;
            let mut codes = Vec::with_capacity(self.cols);
            for c in 0..self.cols {
                let off = (first as i64 + c as i64 + self.shift as i64).rem_euclid(size) as usize;
                codes.push(if self.two_lines {
                    self.ddram[line * 40 + off]
                } else {
                    self.ddram[off]
                });
                if !self.cg_mode && (self.cursor_on || self.blink_on) {
                    let addr = if self.two_lines {
                        0x40 * line + off
                    } else {
                        off
                    };
                    if addr == self.ac as usize {
                        cursor = Some((r, c));
                    }
                }
            }
            rows.push(codes);
        }
        Screen {
            on: self.powered && self.display_on,
            rows,
            cgram: self.cgram,
            cursor,
            underline: self.cursor_on,
            blink: self.blink_on,
        }
    }

    /// Linhas visíveis como texto (para testes e linha de comando).
    pub fn text(&self) -> Vec<String> {
        self.screen()
            .rows
            .iter()
            .map(|row| row.iter().map(|&c| char_for(c)).collect())
            .collect()
    }

    pub fn pin_nodes(&self) -> &[i32] {
        &self.idx
    }
}

/// Texto equivalente a um código da ROM A00 do HD44780 ("" para caracteres da CGRAM).
pub fn char_for(code: u8) -> String {
    match code {
        0..=0x0F => String::new(),
        0x5C => "¥".into(),
        0x7E => "→".into(),
        0x7F => "←".into(),
        0xA5 => "·".into(),
        0xDF => "°".into(),
        0xE4 => "µ".into(),
        0xF4 => "Ω".into(),
        0xFF => "█".into(),
        0x20..=0x7D => (code as char).to_string(),
        _ => " ".into(),
    }
}

impl Element for Lcd {
    fn name(&self) -> &str {
        &self.name
    }
    fn kind(&self) -> &'static str {
        "LCD"
    }
    fn nodes(&self) -> &[i32] {
        &self.idx
    }
    fn params(&self) -> &Params {
        &self.params
    }
    fn set_params(&mut self, params: Params) -> Result<(), String> {
        self.params = params;
        Ok(())
    }
    fn stamp(&mut self, _ctx: &mut Ctx) {}
    fn accept(&mut self, x: &[f64], mode: Mode, _h: f64) {
        let v: Vec<f64> = self
            .idx
            .iter()
            .map(|&n| if n < 0 { 0.0 } else { x[n as usize] })
            .collect();
        let (vss, vdd) = (v[0], v[1]);
        let supply = vdd - vss;
        let powered = supply > 2.7;
        if powered && !self.powered {
            self.reset();
            self.powered = true;
        } else if !powered {
            self.powered = false;
            self.pending.clear();
            return;
        }
        if mode == Mode::Tran {
            for (k, lvl) in std::mem::take(&mut self.pending) {
                self.set_level(k, lvl);
            }
        }
        let th = vss + supply / 2.0;
        for k in RS..PIN_ORDER.len() {
            self.set_level(k, u8::from(v[k] > th));
        }
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modo_4_bits_escreve_texto() {
        let mut l = Lcd::new("L".into(), vec![-1; 13], Params::new()).unwrap();
        l.powered = true;
        let mut send = |l: &mut Lcd, rs: u8, byte: u8| {
            for half in [byte >> 4, byte & 15] {
                l.levels[RS] = rs;
                for i in 0..4 {
                    l.levels[9 + i] = half >> i & 1;
                }
                l.set_level(E, 1);
                l.set_level(E, 0);
            }
        };
        // entrar em 4 bits: o primeiro comando chega em 8 bits (só a metade alta conta)
        l.levels[RS] = 0;
        for i in 0..8 {
            l.levels[5 + i] = 0x20 >> i & 1;
        }
        l.set_level(E, 1);
        l.set_level(E, 0);
        send(&mut l, 0, 0x28);
        send(&mut l, 0, 0x0C);
        send(&mut l, 0, 0x01);
        for b in b"Ola" {
            send(&mut l, 1, *b);
        }
        send(&mut l, 0, 0xC0);
        send(&mut l, 1, b'X');
        let t = l.text();
        assert_eq!(t[0].trim_end(), "Ola");
        assert_eq!(t[1].trim_end(), "X");
        assert!(l.screen().on);
    }
}
