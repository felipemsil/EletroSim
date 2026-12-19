//! Emulador do PIC16F877A (núcleo PIC16 de 14 bits, recriado a partir do comportamento documentado).
//!
//! A CPU (35 instruções, bancos RP0/RP1, IRP + FSR/INDF, pilha de 8 níveis, vetor de interrupção
//! 0x0004) é deste arquivo. Os periféricos são os do PIC18F4550 (`pic18.rs`), que têm os mesmos
//! registradores com outros endereços: cada acesso aos registradores do PIC16 é traduzido.
//!
//! Implementado: PORTA..PORTE com TRIS, pull-ups do PORTB (OPTION_REG), INT (RB0) e mudança em
//! RB4..RB7, Timer0 (OPTION_REG), Timer1, Timer2, PWM em CCP1 (RC2) e CCP2 (RC1), ADC de 10 bits
//! (AN0..AN7, PCFG e ADFM do ADCON1), USART (TX/RX) e EEPROM de dados (EECON1/EECON2).
//! Não implementado: MSSP (SPI/I2C), PSP, comparadores, watchdog, captura/comparação, escrita na flash.
use super::hexfile::HexData;
use super::pic18::{self, Pic18, PinOut};

pub const PROGRAM_WORDS: usize = 0x2000;

// registradores do PIC18 usados como periféricos
const P18_PORTA: usize = 0xF80;
const P18_TRISA: usize = 0xF92;
const P18_INTCON: usize = 0xFF2;
const P18_INTCON2: usize = 0xFF1;
const P18_T0CON: usize = 0xFD5;
const P18_TMR0L: usize = 0xFD6;
const P18_ADCON0: usize = 0xFC2;
const P18_ADCON1: usize = 0xFC1;
const P18_ADCON2: usize = 0xFC0;

const C: u8 = 1;
const DC: u8 = 2;
const Z: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Loc {
    Indf,
    Pcl,
    Status,
    Fsr,
    Pclath,
    Option,
    Adcon0,
    Adcon1,
    Eecon2,
    /// registrador de periférico no endereço do PIC18
    P18(usize),
    /// memória geral (índice já sem espelhos)
    Gpr(usize),
    Unimpl,
}

/// Endereço de 9 bits (banco + 7 bits) → onde está o registrador.
fn map(a: usize) -> Loc {
    let bank = a >> 7;
    let off = a & 0x7F;
    match off {
        0x00 => return Loc::Indf,
        0x02 => return Loc::Pcl,
        0x03 => return Loc::Status,
        0x04 => return Loc::Fsr,
        0x0A => return Loc::Pclath,
        0x0B => return Loc::P18(P18_INTCON),
        // 0x70..0x7F: os mesmos 16 bytes em todos os bancos
        0x70..=0x7F => return Loc::Gpr(0x70 + off - 0x70),
        _ => {}
    }
    match (bank, off) {
        (0 | 2, 0x01) => Loc::P18(P18_TMR0L),
        (1 | 3, 0x01) => Loc::Option,
        (0, 0x05..=0x09) => Loc::P18(P18_PORTA + off - 0x05),
        (2, 0x06) => Loc::P18(P18_PORTA + 1),
        (1, 0x05..=0x09) => Loc::P18(P18_TRISA + off - 0x05),
        (3, 0x06) => Loc::P18(P18_TRISA + 1),
        (0, 0x0C) => Loc::P18(0xF9E), // PIR1
        (0, 0x0D) => Loc::P18(0xFA1), // PIR2
        (0, 0x0E) => Loc::P18(0xFCE), // TMR1L
        (0, 0x0F) => Loc::P18(0xFCF), // TMR1H
        (0, 0x10) => Loc::P18(0xFCD), // T1CON
        (0, 0x11) => Loc::P18(0xFCC), // TMR2
        (0, 0x12) => Loc::P18(0xFCA), // T2CON
        (0, 0x15) => Loc::P18(0xFBE), // CCPR1L
        (0, 0x16) => Loc::P18(0xFBF), // CCPR1H
        (0, 0x17) => Loc::P18(0xFBD), // CCP1CON
        (0, 0x18) => Loc::P18(0xFAB), // RCSTA
        (0, 0x19) => Loc::P18(0xFAD), // TXREG
        (0, 0x1A) => Loc::P18(0xFAE), // RCREG
        (0, 0x1B) => Loc::P18(0xFBB), // CCPR2L
        (0, 0x1C) => Loc::P18(0xFBC), // CCPR2H
        (0, 0x1D) => Loc::P18(0xFBA), // CCP2CON
        (0, 0x1E) => Loc::P18(0xFC4), // ADRESH
        (0, 0x1F) => Loc::Adcon0,
        (0, 0x20..=0x6F) => Loc::Gpr(off),
        (1, 0x0C) => Loc::P18(0xF9D), // PIE1
        (1, 0x0D) => Loc::P18(0xFA0), // PIE2
        (1, 0x0E) => Loc::Gpr(0x1F0), // PCON (sem efeito)
        (1, 0x12) => Loc::P18(0xFCB), // PR2
        (1, 0x18) => Loc::P18(0xFAC), // TXSTA
        (1, 0x19) => Loc::P18(0xFAF), // SPBRG
        (1, 0x1C) => Loc::P18(0xFB4), // CMCON
        (1, 0x1E) => Loc::P18(0xFC3), // ADRESL
        (1, 0x1F) => Loc::Adcon1,
        (1, 0x20..=0x6F) => Loc::Gpr(0x80 + off),
        (2, 0x0C) => Loc::P18(0xFA8), // EEDATA
        (2, 0x0D) => Loc::P18(0xFA9), // EEADR
        (2, 0x0E) => Loc::Gpr(0x1F1), // EEDATH
        (2, 0x0F) => Loc::Gpr(0x1F2), // EEADRH
        (2, 0x10..=0x6F) => Loc::Gpr(0x100 + off),
        (3, 0x0C) => Loc::P18(0xFA6), // EECON1
        (3, 0x0D) => Loc::Eecon2,
        (3, 0x10..=0x6F) => Loc::Gpr(0x180 + off),
        _ => Loc::Unimpl,
    }
}

/// Canais analógicos pelo PCFG do PIC16F877A (AN0 em diante; referências externas ignoradas).
fn analog_channels(pcfg: u8) -> i32 {
    match pcfg & 0x0F {
        0b0000 | 0b0001 | 0b1000 => 8,
        0b1001..=0b1011 => 6,
        0b0010 | 0b0011 | 0b1100 => 5,
        0b1101 => 4,
        0b0100 | 0b0101 => 4,
        0b1111 => 4,
        0b1110 => 1,
        _ => 0,
    }
}

pub struct Pic16 {
    pub p: Pic18,
    prog: Vec<u16>,
    gpr: Vec<u8>,
    w: u8,
    status: u8,
    fsr: u8,
    pclath: u8,
    option: u8,
    adcon0_hi: u8,
    adcon1: u8,
    pub pc: u16,
    stack: [u16; 8],
    sp: usize,
    sleeping: bool,
    pub loaded: bool,
    frac: f64,
}

impl Pic16 {
    pub const NAME: &'static str = "PIC16F877A";

    pub fn new(fosc: f64, vdd: f64) -> Self {
        let mut c = Pic16 {
            p: Pic18::new_variant(fosc, vdd, true),
            prog: vec![0x3FFF; PROGRAM_WORDS],
            gpr: vec![0; 0x200],
            w: 0,
            status: 0x18,
            fsr: 0,
            pclath: 0,
            option: 0xFF,
            adcon0_hi: 0,
            adcon1: 0,
            pc: 0,
            stack: [0; 8],
            sp: 0,
            sleeping: false,
            loaded: false,
            frac: 0.0,
        };
        c.reset();
        c
    }

    pub fn fosc(&self) -> f64 {
        self.p.fosc
    }

    /// Hex do PIC16: palavras de 14 bits em endereços de byte 2·n; EEPROM em 0x4200 (palavra 0x2100).
    pub fn load_bytes(&mut self, data: &HexData) {
        self.prog.fill(0x3FFF);
        let mut any = false;
        for (&a, &v) in data {
            let a = a as usize;
            if a < 2 * PROGRAM_WORDS {
                let w = &mut self.prog[a / 2];
                *w = if a.is_multiple_of(2) {
                    (*w & 0x3F00) | v as u16
                } else {
                    (*w & 0x00FF) | ((v as u16 & 0x3F) << 8)
                };
                any = true;
            } else if (0x4200..0x4400).contains(&a) && a.is_multiple_of(2) {
                self.p.eeprom_mut()[(a - 0x4200) / 2] = v;
            }
        }
        self.loaded = any;
        if any {
            self.p.mark_loaded();
        }
        self.reset();
    }

    pub fn reset(&mut self) {
        let ee: Vec<u8> = self.p.eeprom_mut().to_vec();
        let (fosc, vdd) = (self.p.fosc, self.p.vdd);
        let uart: Vec<u8> = self.p.uart_drain();
        let port_log = self.p.port_log.take();
        self.p = Pic18::new_variant(fosc, vdd, true);
        self.p.eeprom_mut().copy_from_slice(&ee);
        self.p.port_log = port_log;
        self.p.uart_out = uart;
        if self.loaded {
            self.p.mark_loaded();
        }
        self.gpr.fill(0);
        self.w = 0;
        self.status = 0x18;
        self.fsr = 0;
        self.pclath = 0;
        self.pc = 0;
        self.sp = 0;
        self.sleeping = false;
        // INTCON do PIC16 começa em 0; OPTION_REG em 0xFF; ADCON1 = 0 (PORTA/PORTE analógicos)
        self.p.set_raw(P18_INTCON, 0);
        self.p.set_raw(0xFF0, 0xC0); // INTCON3: sem INT1/INT2
        self.write_option(0xFF);
        self.write_adcon1(0x00);
        self.adcon0_hi = 0;
    }

    // ------------------------------------------------------------ pinos e UART
    pub fn set_inputs(&mut self, volts: &[(&'static str, f64)]) {
        self.p.set_inputs(volts);
    }
    pub fn pin_outputs(&mut self) -> Vec<PinOut> {
        self.p.pin_outputs()
    }
    pub fn uart_push(&mut self, data: &[u8]) {
        self.p.uart_push(data);
    }
    pub fn uart_drain(&mut self) -> Vec<u8> {
        self.p.uart_drain()
    }

    // ------------------------------------------------------------ registradores traduzidos
    fn write_option(&mut self, v: u8) {
        self.option = v;
        // TMR0 sempre ligado, em 8 bits; T0CS, T0SE, PSA e PS iguais aos do T0CON do PIC18
        self.p.write(P18_T0CON, 0xC0 | (v & 0x3F));
        // RBPU e INTEDG ficam nos mesmos bits do INTCON2 do PIC18
        let i2 = self.p.raw(P18_INTCON2);
        self.p.set_raw(P18_INTCON2, (i2 & 0x3F) | (v & 0xC0));
    }

    fn write_adcon1(&mut self, v: u8) {
        self.adcon1 = v & 0xCF;
        let n = analog_channels(v);
        let pcfg18: u8 = (15 - n).clamp(0, 15) as u8;
        self.p.write(P18_ADCON1, pcfg18);
        let a2 = self.p.raw(P18_ADCON2);
        self.p.write(P18_ADCON2, (a2 & 0x7F) | (v & 0x80));
    }

    fn bank_addr(&self, f: u8) -> usize {
        ((self.status as usize >> 5 & 3) << 7) | (f as usize & 0x7F)
    }

    fn indirect_addr(&self) -> usize {
        ((self.status as usize >> 7 & 1) << 8) | self.fsr as usize
    }

    fn read_at(&mut self, a: usize) -> u8 {
        match map(a) {
            Loc::Indf => {
                let ia = self.indirect_addr();
                if matches!(map(ia), Loc::Indf) {
                    0
                } else {
                    self.read_at(ia)
                }
            }
            Loc::Pcl => self.pc as u8,
            Loc::Status => self.status,
            Loc::Fsr => self.fsr,
            Loc::Pclath => self.pclath,
            Loc::Option => self.option,
            Loc::Adcon0 => {
                let a0 = self.p.read(P18_ADCON0);
                self.adcon0_hi | ((a0 >> 2) & 7) << 3 | ((a0 >> 1) & 1) << 2 | (a0 & 1)
            }
            Loc::Adcon1 => self.adcon1,
            Loc::Eecon2 => 0,
            Loc::P18(r) => self.p.read(r),
            Loc::Gpr(i) => self.gpr[i],
            Loc::Unimpl => 0,
        }
    }

    fn write_at(&mut self, a: usize, v: u8) {
        match map(a) {
            Loc::Indf => {
                let ia = self.indirect_addr();
                if !matches!(map(ia), Loc::Indf) {
                    self.write_at(ia, v);
                }
            }
            Loc::Pcl => {
                self.pc = ((self.pclath as u16 & 0x1F) << 8 | v as u16) & 0x1FFF;
            }
            Loc::Status => self.status = (self.status & 0x18) | (v & 0xE7),
            Loc::Fsr => self.fsr = v,
            Loc::Pclath => self.pclath = v & 0x1F,
            Loc::Option => self.write_option(v),
            Loc::Adcon0 => {
                self.adcon0_hi = v & 0xC0;
                let chs = (v >> 3) & 7;
                self.p
                    .write(P18_ADCON0, chs << 2 | ((v >> 2) & 1) << 1 | (v & 1));
            }
            Loc::Adcon1 => self.write_adcon1(v),
            Loc::Eecon2 => {}
            Loc::P18(r) => self.p.write(r, v),
            Loc::Gpr(i) => self.gpr[i] = v,
            Loc::Unimpl => {}
        }
    }

    /// Lê/escreve no registrador `f` do banco atual (para os testes e o depurador).
    pub fn file(&mut self, f: u8) -> u8 {
        let a = self.bank_addr(f);
        self.read_at(a)
    }

    pub fn wreg(&self) -> u8 {
        self.w
    }

    // ------------------------------------------------------------ execução
    fn flags(&mut self, z: Option<bool>, c: Option<bool>, dc: Option<bool>) {
        let mut s = self.status;
        if let Some(z) = z {
            s = if z { s | Z } else { s & !Z };
        }
        if let Some(c) = c {
            s = if c { s | C } else { s & !C };
        }
        if let Some(dc) = dc {
            s = if dc { s | DC } else { s & !DC };
        }
        self.status = s;
    }

    fn push(&mut self, v: u16) {
        self.stack[self.sp % 8] = v;
        self.sp = (self.sp + 1) % 8;
    }

    fn pop(&mut self) -> u16 {
        self.sp = (self.sp + 7) % 8;
        self.stack[self.sp]
    }

    fn add(&mut self, a: u8, b: u8) -> u8 {
        let r = a as u16 + b as u16;
        self.flags(
            Some(r as u8 == 0),
            Some(r > 0xFF),
            Some((a & 0xF) + (b & 0xF) > 0xF),
        );
        r as u8
    }

    /// k − w (SUBLW) ou f − w (SUBWF): C = 1 quando não há empréstimo.
    fn sub(&mut self, a: u8, w: u8) -> u8 {
        let r = a.wrapping_sub(w);
        self.flags(Some(r == 0), Some(a >= w), Some((a & 0xF) >= (w & 0xF)));
        r
    }

    /// Executa o equivalente a `seconds` de CPU.
    pub fn run_time(&mut self, seconds: f64) -> i64 {
        let total = seconds * self.p.fosc / 4.0 + self.frac;
        let cycles = total as i64;
        self.frac = total - cycles as f64;
        self.run(cycles)
    }

    pub fn run(&mut self, budget: i64) -> i64 {
        if !self.loaded {
            self.p.add_cycles(budget);
            return budget;
        }
        let mut done = 0i64;
        while done < budget {
            if self.sleeping {
                // acorda com qualquer interrupção habilitada (com ou sem GIE)
                let step = (budget - done).min(256);
                self.p.add_cycles(step);
                done += step;
                if self.p.wake_wanted() {
                    self.sleeping = false;
                }
                continue;
            }
            if self.p.raw(P18_INTCON) & 0x80 != 0 && self.p.irq_wanted() {
                let i = self.p.raw(P18_INTCON);
                self.p.set_raw(P18_INTCON, i & 0x7F);
                self.push(self.pc);
                self.pc = 0x0004;
                self.p.add_cycles(2);
                done += 2;
                continue;
            }
            let op = self.prog[self.pc as usize & (PROGRAM_WORDS - 1)];
            self.pc = (self.pc + 1) & 0x1FFF;
            let cyc = self.exec(op);
            self.p.add_cycles(cyc);
            done += cyc;
        }
        done
    }

    fn exec(&mut self, op: u16) -> i64 {
        let f = (op & 0x7F) as u8;
        let d = op & 0x80 != 0;
        let k8 = (op & 0xFF) as u8;
        let store = |me: &mut Self, v: u8| {
            if d {
                let a = me.bank_addr(f);
                me.write_at(a, v);
            } else {
                me.w = v;
            }
        };
        let rd = |me: &mut Self| {
            let a = me.bank_addr(f);
            me.read_at(a)
        };
        match op >> 12 {
            0b00 => match (op >> 8) & 0xF {
                0x0 => {
                    if op & 0x80 != 0 {
                        // MOVWF
                        let a = self.bank_addr(f);
                        let w = self.w;
                        self.write_at(a, w);
                    } else {
                        match op & 0x7F {
                            0x08 => {
                                self.pc = self.pop();
                                return 2;
                            }
                            0x09 => {
                                self.pc = self.pop();
                                let i = self.p.raw(P18_INTCON);
                                self.p.set_raw(P18_INTCON, i | 0x80);
                                return 2;
                            }
                            0x63 => {
                                self.status &= !0x08; // PD = 0
                                self.status |= 0x10;
                                self.sleeping = true;
                            }
                            0x64 => self.status |= 0x18, // CLRWDT
                            0x62 => {
                                let w = self.w;
                                self.write_option(w);
                            }
                            _ => {} // NOP
                        }
                    }
                }
                0x1 => {
                    // CLRW / CLRF
                    if d {
                        let a = self.bank_addr(f);
                        self.write_at(a, 0);
                    } else {
                        self.w = 0;
                    }
                    self.flags(Some(true), None, None);
                }
                0x2 => {
                    let v = rd(self);
                    let w = self.w;
                    let r = self.sub(v, w);
                    store(self, r);
                }
                0x3 => {
                    let r = rd(self).wrapping_sub(1);
                    self.flags(Some(r == 0), None, None);
                    store(self, r);
                }
                0x4 => {
                    let r = rd(self) | self.w;
                    self.flags(Some(r == 0), None, None);
                    store(self, r);
                }
                0x5 => {
                    let r = rd(self) & self.w;
                    self.flags(Some(r == 0), None, None);
                    store(self, r);
                }
                0x6 => {
                    let r = rd(self) ^ self.w;
                    self.flags(Some(r == 0), None, None);
                    store(self, r);
                }
                0x7 => {
                    let v = rd(self);
                    let w = self.w;
                    let r = self.add(v, w);
                    store(self, r);
                }
                0x8 => {
                    let r = rd(self);
                    self.flags(Some(r == 0), None, None);
                    store(self, r);
                }
                0x9 => {
                    let r = !rd(self);
                    self.flags(Some(r == 0), None, None);
                    store(self, r);
                }
                0xA => {
                    let r = rd(self).wrapping_add(1);
                    self.flags(Some(r == 0), None, None);
                    store(self, r);
                }
                0xB => {
                    let r = rd(self).wrapping_sub(1);
                    store(self, r);
                    if r == 0 {
                        self.pc = (self.pc + 1) & 0x1FFF;
                        return 2;
                    }
                }
                0xC => {
                    let v = rd(self);
                    let c = self.status & C;
                    let r = v >> 1 | c << 7;
                    self.flags(None, Some(v & 1 != 0), None);
                    store(self, r);
                }
                0xD => {
                    let v = rd(self);
                    let c = self.status & C;
                    let r = v << 1 | c;
                    self.flags(None, Some(v & 0x80 != 0), None);
                    store(self, r);
                }
                0xE => {
                    let v = rd(self);
                    store(self, v.rotate_left(4));
                }
                _ => {
                    let r = rd(self).wrapping_add(1);
                    store(self, r);
                    if r == 0 {
                        self.pc = (self.pc + 1) & 0x1FFF;
                        return 2;
                    }
                }
            },
            0b01 => {
                let b = (op >> 7) & 7;
                let a = self.bank_addr(f);
                match (op >> 10) & 3 {
                    0 => {
                        let v = self.read_at(a) & !(1 << b);
                        self.write_at(a, v);
                    }
                    1 => {
                        let v = self.read_at(a) | (1 << b);
                        self.write_at(a, v);
                    }
                    2 => {
                        if self.read_at(a) >> b & 1 == 0 {
                            self.pc = (self.pc + 1) & 0x1FFF;
                            return 2;
                        }
                    }
                    _ => {
                        if self.read_at(a) >> b & 1 == 1 {
                            self.pc = (self.pc + 1) & 0x1FFF;
                            return 2;
                        }
                    }
                }
            }
            0b10 => {
                let target = ((self.pclath as u16 & 0x18) << 8) | (op & 0x7FF);
                if op & 0x800 == 0 {
                    self.push(self.pc);
                }
                self.pc = target;
                return 2;
            }
            _ => match (op >> 8) & 0xF {
                0x0..=0x3 => self.w = k8,
                0x4..=0x7 => {
                    self.w = k8;
                    self.pc = self.pop();
                    return 2;
                }
                0x8 => {
                    self.w |= k8;
                    let z = self.w == 0;
                    self.flags(Some(z), None, None);
                }
                0x9 => {
                    self.w &= k8;
                    let z = self.w == 0;
                    self.flags(Some(z), None, None);
                }
                0xA => {
                    self.w ^= k8;
                    let z = self.w == 0;
                    self.flags(Some(z), None, None);
                }
                0xC | 0xD => {
                    let w = self.w;
                    self.w = self.sub(k8, w);
                }
                _ => {
                    let w = self.w;
                    self.w = self.add(k8, w);
                }
            },
        }
        1
    }
}

/// Nomes dos pinos de I/O do PIC16F877A, na ordem do elemento do simulador.
pub fn pins() -> Vec<&'static str> {
    pic18::pins16()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(words: &[u16]) -> Pic16 {
        let mut data: HexData = HexData::new();
        for (k, w) in words.iter().enumerate() {
            data.insert(2 * k as u32, (*w & 0xFF) as u8);
            data.insert(2 * k as u32 + 1, (*w >> 8) as u8);
        }
        let mut c = Pic16::new(4e6, 5.0);
        c.load_bytes(&data);
        c
    }

    #[test]
    fn soma_com_carry_e_banco() {
        // MOVLW 0xF0; MOVWF 0x20; MOVLW 0x20; ADDWF 0x20,F; BSF STATUS,RP0; MOVWF 0x20 (banco 1 → 0xA0)
        let mut c = load(&[0x30F0, 0x00A0, 0x3020, 0x07A0, 0x1683, 0x00A0, 0x2806]);
        c.run(20);
        assert_eq!(c.gpr[0x20], 0x10);
        assert_eq!(c.gpr[0xA0], 0x20);
        assert!(c.status & C != 0);
    }

    #[test]
    fn porta_b_como_saida() {
        // BSF STATUS,RP0; CLRF TRISB; BCF STATUS,RP0; MOVLW 0x55; MOVWF PORTB; GOTO $
        let mut c = load(&[0x1683, 0x0186, 0x1283, 0x3055, 0x0086, 0x2805]);
        c.run(20);
        let outs = c.pin_outputs();
        let names = pins();
        let rb: Vec<bool> = (0..8)
            .map(|k| {
                outs[names.iter().position(|n| *n == format!("RB{k}")).unwrap()]
                    == PinOut::Digital(true)
            })
            .collect();
        assert_eq!(rb, vec![true, false, true, false, true, false, true, false]);
    }

    #[test]
    fn call_return_e_decfsz() {
        // 0: MOVLW 5; 1: MOVWF 0x21; 2: CALL 5; 3: GOTO 3; 4: NOP
        // 5: INCF 0x22,F; 6: DECFSZ 0x21,F; 7: GOTO 5; 8: RETURN
        let mut c = load(&[
            0x3005, 0x00A1, 0x2005, 0x2803, 0x0000, 0x0AA2, 0x0BA1, 0x2805, 0x0008,
        ]);
        c.run(200);
        assert_eq!(c.gpr[0x22], 5);
        assert_eq!(c.pc, 3);
    }

    #[test]
    fn interrupcao_do_timer0() {
        // 0: GOTO 0x10; 4: INCF 0x23,F; 5: BCF INTCON,T0IF; 6: RETFIE
        // 0x10: BSF STATUS,RP0; MOVLW 0x08 (PSA, TMR0 1:1); MOVWF OPTION; BCF STATUS,RP0;
        //       MOVLW 0xA0 (GIE, T0IE); MOVWF INTCON; GOTO $
        let mut words = vec![0u16; 0x20];
        words[0] = 0x2810;
        words[4] = 0x0AA3;
        words[5] = 0x110B;
        words[6] = 0x0009;
        let main = [0x1683u16, 0x3008, 0x0081, 0x1283, 0x30A0, 0x008B, 0x2816];
        words[0x10..0x17].copy_from_slice(&main);
        let mut c = load(&words);
        c.run(256 * 5 + 50);
        assert!(c.gpr[0x23] >= 4, "{}", c.gpr[0x23]);
    }
}
