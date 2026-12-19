//! Emulador do PIC18F4550 (núcleo PIC18, recriação a partir do comportamento documentado).
//!
//! Implementado:
//! - todas as instruções do conjunto padrão PIC18 (75), sem o conjunto estendido (XINST);
//! - memória de dados com banco de acesso, BSR, FSR0..2 com INDF/POSTINC/POSTDEC/PREINC/PLUSW;
//! - pilha de 31 níveis, registradores rápidos (shadow), leitura de tabela (TBLRD) e PROD;
//! - interrupções com e sem prioridade (IPEN), vetores 0x08 e 0x18;
//! - PORTA..PORTE com LAT/TRIS, pull-ups do PORTB (RBPU), INT0..INT2, mudança em RB4..RB7;
//! - Timer0 (8/16 bits, prescaler), Timer1, Timer2 (PR2, postscaler) e Timer3;
//! - PWM em CCP1 (RC2) e CCP2 (RC1 ou RB3 conforme CCP2MX), como tensão média;
//! - ADC de 10 bits (13 canais, PCFG, ADFM), EUSART (TX/RX por registrador) e EEPROM de dados.
//!
//! Não implementado: USB, MSSP (SPI/I2C), SPP, comparadores, watchdog, captura/comparação.
//!
//! Desempenho: laços de atraso `DECFSZ f / BRA $-2` e laços de espera que só leem entradas são
//! avançados de uma vez (as entradas não mudam dentro de um passo da simulação analógica).
use super::hexfile::HexData;
use std::collections::{HashMap, VecDeque};

// ----------------------------------------------------------------- registradores
pub const PORTA: usize = 0xF80;
pub const PORTE: usize = 0xF84;
pub const LATA: usize = 0xF89;
pub const LATE: usize = 0xF8D;
pub const TRISA: usize = 0xF92;
pub const TRISB: usize = 0xF93;
pub const TRISE: usize = 0xF96;
const PIE1: usize = 0xF9D;
const PIR1: usize = 0xF9E;
const IPR1: usize = 0xF9F;
const PIE2: usize = 0xFA0;
const PIR2: usize = 0xFA1;
const IPR2: usize = 0xFA2;
const EECON1: usize = 0xFA6;
const EEDATA: usize = 0xFA8;
const EEADR: usize = 0xFA9;
const RCSTA: usize = 0xFAB;
const TXSTA: usize = 0xFAC;
const TXREG: usize = 0xFAD;
const RCREG: usize = 0xFAE;
const T3CON: usize = 0xFB1;
const TMR3L: usize = 0xFB2;
const TMR3H: usize = 0xFB3;
const CMCON: usize = 0xFB4;
const CCP2CON: usize = 0xFBA;
const CCPR2L: usize = 0xFBB;
const CCP1CON: usize = 0xFBD;
const CCPR1L: usize = 0xFBE;
const ADCON2: usize = 0xFC0;
const ADCON1: usize = 0xFC1;
const ADCON0: usize = 0xFC2;
const ADRESL: usize = 0xFC3;
const ADRESH: usize = 0xFC4;
const T2CON: usize = 0xFCA;
const PR2: usize = 0xFCB;
const TMR2: usize = 0xFCC;
const T1CON: usize = 0xFCD;
const TMR1L: usize = 0xFCE;
const TMR1H: usize = 0xFCF;
const RCON: usize = 0xFD0;
const T0CON: usize = 0xFD5;
const TMR0L: usize = 0xFD6;
const TMR0H: usize = 0xFD7;
const STATUS: usize = 0xFD8;
const FSR2L: usize = 0xFD9;
const BSR: usize = 0xFE0;
const FSR1L: usize = 0xFE1;
const WREG: usize = 0xFE8;
const FSR0L: usize = 0xFE9;
const INTCON3: usize = 0xFF0;
const INTCON2: usize = 0xFF1;
const INTCON: usize = 0xFF2;
const PRODL: usize = 0xFF3;
const PRODH: usize = 0xFF4;
const TABLAT: usize = 0xFF5;
const TBLPTRL: usize = 0xFF6;
const TBLPTRH: usize = 0xFF7;
const TBLPTRU: usize = 0xFF8;
const PCL: usize = 0xFF9;
const PCLATH: usize = 0xFFA;
const PCLATU: usize = 0xFFB;
const STKPTR: usize = 0xFFC;
const TOSL: usize = 0xFFD;
const TOSU: usize = 0xFFF;

const C: u8 = 1;
const DC: u8 = 2;
const Z: u8 = 4;
const OV: u8 = 8;
const N: u8 = 16;

/// Endereço de registrador indireto → (FSRL, modo). Modo: 0 INDF, 1 POSTINC, 2 POSTDEC, 3 PREINC, 4 PLUSW.
fn indirect(addr: usize) -> Option<(usize, u8)> {
    let (lo, base) = match addr {
        0xFDB..=0xFDF => (FSR2L, 0xFDB),
        0xFE3..=0xFE7 => (FSR1L, 0xFE3),
        0xFEB..=0xFEF => (FSR0L, 0xFEB),
        _ => return None,
    };
    // base+0 PLUSW, +1 PREINC, +2 POSTDEC, +3 POSTINC, +4 INDF
    let mode = match addr - base {
        0 => 4,
        1 => 3,
        2 => 2,
        3 => 1,
        _ => 0,
    };
    Some((lo, mode))
}

fn irq_reg(a: usize) -> bool {
    matches!(
        a,
        INTCON | INTCON2 | INTCON3 | PIE1 | PIR1 | IPR1 | PIE2 | PIR2 | IPR2 | RCON
    )
}

/// Registradores lidos que mudam sozinhos (um laço que os lê não é "ocioso").
fn volatile(a: usize) -> bool {
    matches!(
        a,
        TMR0L
            | TMR0H
            | TMR1L
            | TMR1H
            | TMR2
            | TMR3L
            | TMR3H
            | PIR1
            | PIR2
            | INTCON
            | INTCON3
            | ADCON0
            | ADRESL
            | ADRESH
            | RCREG
            | RCSTA
            | TXSTA
            | EECON1
            | PCL
            | TOSL
            | 0xFFE
            | TOSU
            | STKPTR
    ) || indirect(a).is_some()
}

// ----------------------------------------------------------------- pinos
const PORT_PINS: [[Option<&str>; 8]; 5] = [
    [
        Some("RA0"),
        Some("RA1"),
        Some("RA2"),
        Some("RA3"),
        Some("RA4"),
        Some("RA5"),
        None,
        None,
    ],
    [
        Some("RB0"),
        Some("RB1"),
        Some("RB2"),
        Some("RB3"),
        Some("RB4"),
        Some("RB5"),
        Some("RB6"),
        Some("RB7"),
    ],
    [
        Some("RC0"),
        Some("RC1"),
        Some("RC2"),
        None,
        Some("RC4"),
        Some("RC5"),
        Some("RC6"),
        Some("RC7"),
    ],
    [
        Some("RD0"),
        Some("RD1"),
        Some("RD2"),
        Some("RD3"),
        Some("RD4"),
        Some("RD5"),
        Some("RD6"),
        Some("RD7"),
    ],
    [
        Some("RE0"),
        Some("RE1"),
        Some("RE2"),
        None,
        None,
        None,
        None,
        None,
    ],
];
/// canais analógicos AN0..AN12
const AN_PINS: [&str; 13] = [
    "RA0", "RA1", "RA2", "RA3", "RA5", "RE0", "RE1", "RE2", "RB2", "RB3", "RB1", "RB4", "RB0",
];

/// PIC16F877A: as mesmas portas, com RC3 e sem pinos só de entrada.
const PORT_PINS16: [[Option<&str>; 8]; 5] = [
    [
        Some("RA0"),
        Some("RA1"),
        Some("RA2"),
        Some("RA3"),
        Some("RA4"),
        Some("RA5"),
        None,
        None,
    ],
    [
        Some("RB0"),
        Some("RB1"),
        Some("RB2"),
        Some("RB3"),
        Some("RB4"),
        Some("RB5"),
        Some("RB6"),
        Some("RB7"),
    ],
    [
        Some("RC0"),
        Some("RC1"),
        Some("RC2"),
        Some("RC3"),
        Some("RC4"),
        Some("RC5"),
        Some("RC6"),
        Some("RC7"),
    ],
    [
        Some("RD0"),
        Some("RD1"),
        Some("RD2"),
        Some("RD3"),
        Some("RD4"),
        Some("RD5"),
        Some("RD6"),
        Some("RD7"),
    ],
    [
        Some("RE0"),
        Some("RE1"),
        Some("RE2"),
        None,
        None,
        None,
        None,
        None,
    ],
];

fn table(pic16: bool) -> &'static [[Option<&'static str>; 8]; 5] {
    if pic16 { &PORT_PINS16 } else { &PORT_PINS }
}

/// Nomes dos pinos de I/O, na ordem usada pelo elemento do simulador.
pub fn pins() -> Vec<&'static str> {
    pins_of(false)
}

/// Pinos de I/O do PIC16F877A (com RC3).
pub fn pins16() -> Vec<&'static str> {
    pins_of(true)
}

fn pins_of(pic16: bool) -> Vec<&'static str> {
    table(pic16)
        .iter()
        .flat_map(|p| p.iter().flatten().copied())
        .collect()
}

/// (porta, bit) de um pino.
pub fn pin_index(name: &str) -> Option<(usize, u8)> {
    pin_index_of(false, name)
}

pub fn pin_index_of(pic16: bool, name: &str) -> Option<(usize, u8)> {
    for (port, pp) in table(pic16).iter().enumerate() {
        for (bit, p) in pp.iter().enumerate() {
            if *p == Some(name) {
                return Some((port, bit as u8));
            }
        }
    }
    None
}

fn input_only(name: &str) -> bool {
    name == "RC4" || name == "RC5"
}

// ----------------------------------------------------------------- decodificação
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Nop,
    Sleep,
    Clrwdt,
    Push,
    Pop,
    Daw,
    Tblrd,
    Tblwt,
    Retfie,
    Return,
    Reset,
    Movlb,
    Mulwf,
    Decf,
    Sublw,
    Iorlw,
    Xorlw,
    Andlw,
    Retlw,
    Mullw,
    Movlw,
    Addlw,
    Iorwf,
    Andwf,
    Xorwf,
    Comf,
    Addwfc,
    Addwf,
    Incf,
    Decfsz,
    Rrcf,
    Rlcf,
    Swapf,
    Incfsz,
    Rrncf,
    Rlncf,
    Infsnz,
    Dcfsnz,
    Movf,
    Subfwb,
    Subwfb,
    Subwf,
    Cpfslt,
    Cpfseq,
    Cpfsgt,
    Tstfsz,
    Setf,
    Clrf,
    Negf,
    Movwf,
    Btg,
    Bsf,
    Bcf,
    Btfss,
    Btfsc,
    Movff,
    Bra,
    Rcall,
    Bcond,
    Call,
    Lfsr,
    Goto,
    Nop2,
}
use Op::*;

#[derive(Clone, Copy, Debug)]
struct Ins {
    op: Op,
    x: i32,
    y: i32,
    a: bool,
    size: u32,
}

const fn ins(op: Op, x: i32, y: i32, a: bool, size: u32) -> Ins {
    Ins { op, x, y, a, size }
}

fn two_word(op: Op) -> bool {
    matches!(op, Movff | Call | Lfsr | Goto)
}

fn decode(w: u32, w2: u32) -> Ins {
    let hi = w >> 12;
    let f = (w & 0xFF) as i32;
    let d = ((w >> 9) & 1) as i32;
    let a = (w >> 8) & 1 == 1;
    match hi {
        0x0 => {
            match w {
                0x0000 => return ins(Nop, 0, 0, false, 2),
                0x0003 => return ins(Sleep, 0, 0, false, 2),
                0x0004 => return ins(Clrwdt, 0, 0, false, 2),
                0x0005 => return ins(Push, 0, 0, false, 2),
                0x0006 => return ins(Pop, 0, 0, false, 2),
                0x0007 => return ins(Daw, 0, 0, false, 2),
                0x0008..=0x000B => return ins(Tblrd, (w & 3) as i32, 0, false, 2),
                0x000C..=0x000F => return ins(Tblwt, (w & 3) as i32, 0, false, 2),
                0x0010 | 0x0011 => return ins(Retfie, (w & 1) as i32, 0, false, 2),
                0x0012 | 0x0013 => return ins(Return, (w & 1) as i32, 0, false, 2),
                0x00FF => return ins(Reset, 0, 0, false, 2),
                _ => {}
            }
            if w >> 4 == 0x010 {
                return ins(Movlb, (w & 0xF) as i32, 0, false, 2);
            }
            if w & 0xFE00 == 0x0200 {
                return ins(Mulwf, f, 0, a, 2);
            }
            if w & 0xFC00 == 0x0400 {
                return ins(Decf, f, d, a, 2);
            }
            let op = match w >> 8 {
                0x08 => Sublw,
                0x09 => Iorlw,
                0x0A => Xorlw,
                0x0B => Andlw,
                0x0C => Retlw,
                0x0D => Mullw,
                0x0E => Movlw,
                0x0F => Addlw,
                _ => return ins(Nop, 0, 0, false, 2),
            };
            ins(op, f, 0, false, 2)
        }
        0x1..=0x5 => {
            const T: [[Op; 4]; 5] = [
                [Iorwf, Andwf, Xorwf, Comf],
                [Addwfc, Addwf, Incf, Decfsz],
                [Rrcf, Rlcf, Swapf, Incfsz],
                [Rrncf, Rlncf, Infsnz, Dcfsnz],
                [Movf, Subfwb, Subwfb, Subwf],
            ];
            ins(T[hi as usize - 1][((w >> 10) & 3) as usize], f, d, a, 2)
        }
        0x6 => {
            const T: [Op; 8] = [Cpfslt, Cpfseq, Cpfsgt, Tstfsz, Setf, Clrf, Negf, Movwf];
            ins(T[((w >> 9) & 7) as usize], f, 1, a, 2)
        }
        0x7..=0xB => {
            let op = [Btg, Bsf, Bcf, Btfss, Btfsc][hi as usize - 7];
            ins(op, f, ((w >> 9) & 7) as i32, a, 2)
        }
        0xC => ins(Movff, (w & 0xFFF) as i32, (w2 & 0xFFF) as i32, false, 4),
        0xD => {
            let mut n = (w & 0x7FF) as i32;
            if n & 0x400 != 0 {
                n -= 0x800;
            }
            ins(if w & 0x800 != 0 { Rcall } else { Bra }, n, 0, false, 2)
        }
        0xE => {
            let sub = (w >> 8) & 0xF;
            match sub {
                0..=7 => {
                    let n = if f & 0x80 != 0 { f - 256 } else { f };
                    ins(Bcond, n, sub as i32, false, 2)
                }
                0xC | 0xD => ins(
                    Call,
                    ((((w2 & 0xFFF) << 8) | f as u32) << 1) as i32,
                    (sub & 1) as i32,
                    false,
                    4,
                ),
                0xE => ins(
                    Lfsr,
                    ((w >> 4) & 3) as i32,
                    (((w & 0xF) << 8) | (w2 & 0xFF)) as i32,
                    false,
                    4,
                ),
                0xF => ins(
                    Goto,
                    ((((w2 & 0xFFF) << 8) | f as u32) << 1) as i32,
                    0,
                    false,
                    4,
                ),
                _ => ins(Nop, 0, 0, false, 2),
            }
        }
        _ => ins(Nop2, 0, 0, false, 2),
    }
}

/// Estado elétrico de um pino.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PinOut {
    /// entrada (alta impedância)
    Input,
    /// entrada com pull-up
    PullUp,
    /// entrada com pull-down (RP2040)
    PullDown,
    /// saída digital 0/1
    Digital(bool),
    /// saída analógica (fração de VDD, para o PWM)
    Analog(f64),
}

pub const PROGRAM_BYTES: usize = 0x8000;
const EEPROM_BYTES: usize = 256;

pub struct Pic18 {
    pub fosc: f64,
    pub vdd: f64,
    prog: Vec<u8>,
    eeprom: Vec<u8>,
    /// bytes de CONFIG1L..CONFIG7H (0..13)
    config: HashMap<u32, u8>,
    pub loaded: bool,
    pub uart_out: Vec<u8>,
    pub cycles_total: u64,
    pin_level: [u8; 5],
    pin_volts: HashMap<&'static str, f64>,
    /// quando ativo: (porta, LAT, TRIS) a cada escrita
    pub port_log: Option<Vec<(u8, u8, u8)>>,
    ram: Vec<u8>,
    pub pc: u32,
    stack: Vec<u32>,
    shadow: (u8, u8, u8),
    tmr0: u32,
    tmr0h_buf: u8,
    tmr1: u32,
    tmr3: u32,
    tmr2: u32,
    acc0: i64,
    acc1: i64,
    acc2: i64,
    acc3: i64,
    post2: u32,
    adc_left: i64,
    pending: i64,
    until_event: i64,
    irq_check: bool,
    sleeping: bool,
    rx: VecDeque<u8>,
    rb_last: u8,
    int_prev: [u8; 3],
    dcache: Vec<Option<Ins>>,
    idle_cache: HashMap<(u32, u32), bool>,
    frac: f64,
    pc_written: bool,
    /// usado como periféricos do PIC16F877A (outra tabela de pinos)
    pic16: bool,
}

impl Pic18 {
    pub const NAME: &'static str = "PIC18F4550";

    pub fn new(fosc: f64, vdd: f64) -> Self {
        Self::new_variant(fosc, vdd, false)
    }

    /// `pic16`: só os periféricos e os pinos, para o núcleo do PIC16F877A (ver `pic16.rs`).
    pub fn new_variant(fosc: f64, vdd: f64, pic16: bool) -> Self {
        let mut p = Pic18 {
            fosc,
            vdd,
            prog: vec![0xFF; PROGRAM_BYTES],
            eeprom: vec![0xFF; EEPROM_BYTES],
            config: HashMap::from([(5, 0x83)]),
            loaded: false,
            uart_out: Vec::new(),
            cycles_total: 0,
            pin_level: [0; 5],
            pin_volts: pins_of(pic16).into_iter().map(|p| (p, 0.0)).collect(),
            port_log: None,
            ram: vec![0; 4096],
            pc: 0,
            stack: Vec::new(),
            shadow: (0, 0, 0),
            tmr0: 0,
            tmr0h_buf: 0,
            tmr1: 0,
            tmr3: 0,
            tmr2: 0,
            acc0: 0,
            acc1: 0,
            acc2: 0,
            acc3: 0,
            post2: 0,
            adc_left: 0,
            pending: 0,
            until_event: 1,
            irq_check: true,
            sleeping: false,
            rx: VecDeque::new(),
            rb_last: 0,
            int_prev: [0; 3],
            dcache: vec![None; PROGRAM_BYTES / 2],
            idle_cache: HashMap::new(),
            frac: 0.0,
            pc_written: false,
            pic16,
        };
        p.reset();
        p
    }

    // ================================================================ firmware
    pub fn load_bytes(&mut self, data: &HexData) {
        self.prog.fill(0xFF);
        let mut any = false;
        self.config = HashMap::from([(5, 0x83)]);
        for (&a, &v) in data {
            if (a as usize) < PROGRAM_BYTES {
                self.prog[a as usize] = v;
                any = true;
            } else if a < 0x200000 {
                any = true;
            } else if (0x300000..0x30000E).contains(&a) {
                self.config.insert(a - 0x300000, v);
            } else if (0xF00000..0xF00100).contains(&a) {
                self.eeprom[(a - 0xF00000) as usize] = v;
            }
        }
        self.loaded = any;
        self.reset();
    }

    fn cfg(&self, k: u32) -> u8 {
        self.config.get(&k).copied().unwrap_or(0xFF)
    }

    // ================================================================ reset
    pub fn reset(&mut self) {
        self.ram = vec![0; 4096];
        let r = &mut self.ram;
        for a in [TRISA, TRISB, 0xF94, 0xF95] {
            r[a] = 0xFF;
        }
        r[TRISE] = 0x07;
        r[INTCON2] = 0xF5;
        r[INTCON3] = 0xC0;
        r[T0CON] = 0xFF;
        r[IPR1] = 0xFF;
        r[IPR2] = 0xFF;
        r[RCON] = 0x1C;
        r[PR2] = 0xFF;
        r[CMCON] = 0x07;
        r[TXSTA] = 0x02;
        r[PIR1] = 0x10;
        let pbaden = (self.config.get(&5).copied().unwrap_or(0x83) >> 1) & 1;
        r[ADCON1] = if pbaden != 0 { 0x00 } else { 0x07 };
        self.pc = 0;
        self.stack.clear();
        self.shadow = (0, 0, 0);
        self.tmr0 = 0;
        self.tmr0h_buf = 0;
        self.tmr1 = 0;
        self.tmr3 = 0;
        self.tmr2 = 0;
        self.acc0 = 0;
        self.acc1 = 0;
        self.acc2 = 0;
        self.acc3 = 0;
        self.post2 = 0;
        self.adc_left = 0;
        self.pending = 0;
        self.until_event = 0;
        self.irq_check = true;
        self.sleeping = false;
        self.rx.clear();
        self.rb_last = 0;
        self.int_prev = [0; 3];
        self.dcache = vec![None; PROGRAM_BYTES / 2];
        self.idle_cache.clear();
        self.recompute_events();
    }

    // ================================================================ pinos
    /// Atualiza as tensões dos pinos (chamado a cada passo da simulação).
    pub fn set_inputs(&mut self, volts: &[(&'static str, f64)]) {
        self.sync();
        let vdd = self.vdd;
        let mut levels = self.pin_level;
        for &(name, v) in volts {
            let Some((port, bit)) = pin_index_of(self.pic16, name) else {
                continue;
            };
            self.pin_volts.insert(name, v);
            let mask = 1u8 << bit;
            let cur = levels[port] & mask;
            let hi = if cur == 0 {
                v > 0.6 * vdd
            } else {
                v > 0.4 * vdd
            };
            if hi {
                levels[port] |= mask;
            } else {
                levels[port] &= !mask;
            }
        }
        let rb = levels[1];
        let trisb = self.ram[TRISB];
        let i2 = self.ram[INTCON2];
        let edges = [i2 >> 6 & 1, i2 >> 5 & 1, i2 >> 4 & 1];
        for k in 0..3 {
            let now = rb >> k & 1;
            let prev = self.int_prev[k];
            if trisb >> k & 1 != 0 && now != prev && now == edges[k] {
                match k {
                    0 => self.ram[INTCON] |= 0x02,
                    1 => self.ram[INTCON3] |= 0x01,
                    _ => self.ram[INTCON3] |= 0x02,
                }
                self.irq_check = true;
            }
            self.int_prev[k] = now;
        }
        if (rb ^ self.rb_last) & 0xF0 & trisb != 0 {
            self.ram[INTCON] |= 0x01;
            self.irq_check = true;
        }
        self.rb_last = rb;
        self.pin_level = levels;
    }

    /// Bits AN0..AN12 configurados como analógicos (PCFG em ADCON1).
    fn analog_mask(&self) -> u32 {
        let pcfg = (self.ram[ADCON1] & 0xF) as i32;
        let n = if pcfg <= 2 { 13 } else { 15 - pcfg };
        (1u32 << n.max(0)) - 1
    }

    fn digital_read_mask(&self, port: usize) -> u8 {
        let am = self.analog_mask();
        let mut mask = 0u8;
        for (ch, pin) in AN_PINS.iter().enumerate() {
            if am >> ch & 1 != 0 {
                let (p, b) = pin_index_of(self.pic16, pin).unwrap();
                if p == port {
                    mask |= 1 << b;
                }
            }
        }
        mask
    }

    /// Estado elétrico de cada pino, na ordem de [`pins`].
    pub fn pin_outputs(&mut self) -> Vec<PinOut> {
        self.sync();
        let r = &self.ram;
        let rbpu = r[INTCON2] & 0x80 == 0;
        let pwm = self.pwm_outputs();
        pins_of(self.pic16)
            .into_iter()
            .map(|name| {
                let (port, bit) = pin_index_of(self.pic16, name).unwrap();
                let tris = r[TRISA + port] >> bit & 1;
                if let Some(&(_, d)) = pwm.iter().find(|(p, _)| *p == name) {
                    PinOut::Analog(d)
                } else if name == "RC6" && r[RCSTA] & 0x80 != 0 && r[TXSTA] & 0x20 != 0 {
                    PinOut::Digital(true)
                } else if tris != 0 || (!self.pic16 && input_only(name)) {
                    if port == 1 && rbpu {
                        PinOut::PullUp
                    } else {
                        PinOut::Input
                    }
                } else {
                    PinOut::Digital(r[LATA + port] >> bit & 1 != 0)
                }
            })
            .collect()
    }

    fn pwm_outputs(&self) -> Vec<(&'static str, f64)> {
        let r = &self.ram;
        let mut out = Vec::new();
        if r[T2CON] & 0x04 == 0 {
            return out;
        }
        let period = 4.0 * (r[PR2] as f64 + 1.0);
        let ccp2 = if self.config.get(&5).copied().unwrap_or(0x83) & 1 != 0 {
            "RC1"
        } else {
            "RB3"
        };
        for (con, ccpr, pin) in [(CCP1CON, CCPR1L, "RC2"), (CCP2CON, CCPR2L, ccp2)] {
            if r[con] & 0x0C == 0x0C {
                let (port, bit) = pin_index_of(self.pic16, pin).unwrap();
                if r[TRISA + port] >> bit & 1 == 0 {
                    let duty = ((r[ccpr] as u32) << 2 | (r[con] as u32 >> 4 & 3)) as f64;
                    out.push((pin, (duty / period).clamp(0.0, 1.0)));
                }
            }
        }
        out
    }

    // ================================================================ para o núcleo PIC16
    /// Soma ciclos de instrução aos periféricos (timers, ADC), como se a CPU PIC18 rodasse.
    pub(crate) fn add_cycles(&mut self, n: i64) {
        self.pending += n;
        self.cycles_total += n.max(0) as u64;
        if self.pending >= self.until_event {
            self.sync();
        }
    }

    /// Há interrupção habilitada e pendente (GIE, PEIE, PIE/PIR, INTCON)?
    pub(crate) fn irq_wanted(&mut self) -> bool {
        self.sync();
        self.irq_pending() != 0
    }

    /// Alguma interrupção pendente e habilitada, mesmo com GIE em 0 (acorda do SLEEP).
    pub(crate) fn wake_wanted(&mut self) -> bool {
        self.sync();
        self.wake_pending()
    }

    pub(crate) fn raw(&self, addr: usize) -> u8 {
        self.ram[addr]
    }

    pub(crate) fn set_raw(&mut self, addr: usize, v: u8) {
        self.ram[addr] = v;
        self.irq_check = true;
    }

    pub(crate) fn eeprom_mut(&mut self) -> &mut [u8] {
        &mut self.eeprom
    }

    pub(crate) fn mark_loaded(&mut self) {
        self.loaded = true;
    }

    // ================================================================ UART
    pub fn uart_push(&mut self, data: &[u8]) {
        self.rx.extend(data);
        self.update_rcif();
    }

    pub fn uart_drain(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.uart_out)
    }

    fn update_rcif(&mut self) {
        if !self.rx.is_empty() && self.ram[RCSTA] & 0x90 == 0x90 {
            self.ram[PIR1] |= 0x20;
        } else {
            self.ram[PIR1] &= !0x20;
        }
        self.irq_check = true;
    }

    // ================================================================ memória de dados
    #[inline]
    fn addr(&self, f: i32, a: bool) -> usize {
        let f = f as usize;
        if a {
            ((self.ram[BSR] & 0x0F) as usize) << 8 | f
        } else if f < 0x60 {
            f
        } else {
            0xF00 | f
        }
    }

    pub fn read(&mut self, addr: usize) -> u8 {
        if addr < 0xF60 {
            self.ram[addr]
        } else {
            self.sread(addr)
        }
    }

    pub fn write(&mut self, addr: usize, v: u8) {
        if addr < 0xF60 {
            self.ram[addr] = v;
        } else {
            self.swrite(addr, v);
        }
    }

    fn fsr(&self, lo: usize) -> usize {
        ((self.ram[lo + 1] & 0x0F) as usize) << 8 | self.ram[lo] as usize
    }

    fn set_fsr(&mut self, lo: usize, v: usize) {
        let v = v & 0xFFF;
        self.ram[lo] = v as u8;
        self.ram[lo + 1] = (v >> 8) as u8;
    }

    fn do_indirect(&mut self, lo: usize, mode: u8) -> usize {
        let mut p = self.fsr(lo);
        match mode {
            1 => self.set_fsr(lo, p + 1),
            2 => self.set_fsr(lo, p.wrapping_sub(1)),
            3 => {
                p = (p + 1) & 0xFFF;
                self.set_fsr(lo, p);
            }
            4 => {
                let w = self.ram[WREG] as i8 as i32;
                p = ((p as i32 + w) & 0xFFF) as usize;
            }
            _ => {}
        }
        p
    }

    fn sread(&mut self, addr: usize) -> u8 {
        if let Some((lo, mode)) = indirect(addr) {
            let p = self.do_indirect(lo, mode);
            return if indirect(p).is_some() {
                0
            } else {
                self.read(p)
            };
        }
        if (PORTA..=PORTE).contains(&addr) {
            let port = addr - PORTA;
            return self.pin_level[port] & !self.digital_read_mask(port);
        }
        match addr {
            TMR0L | TMR0H | TMR1L | TMR1H | TMR2 | TMR3L | TMR3H | PIR1 | PIR2 | INTCON
            | ADCON0 => {
                self.sync();
                match addr {
                    TMR0L => {
                        self.tmr0h_buf = (self.tmr0 >> 8) as u8;
                        self.tmr0 as u8
                    }
                    TMR0H => self.tmr0h_buf,
                    TMR1L => self.tmr1 as u8,
                    TMR1H => (self.tmr1 >> 8) as u8,
                    TMR3L => self.tmr3 as u8,
                    TMR3H => (self.tmr3 >> 8) as u8,
                    TMR2 => self.tmr2 as u8,
                    _ => self.ram[addr],
                }
            }
            PCL => {
                self.ram[PCLATH] = (self.pc >> 8) as u8;
                self.ram[PCLATU] = ((self.pc >> 16) & 0x1F) as u8;
                self.pc as u8
            }
            0xFFD..=0xFFF => {
                let tos = self.stack.last().copied().unwrap_or(0);
                (tos >> (8 * (addr - TOSL))) as u8
            }
            STKPTR => self.stack.len() as u8 | (self.ram[STKPTR] & 0xC0),
            RCREG => {
                let v = self.rx.pop_front().unwrap_or(0);
                self.update_rcif();
                v
            }
            _ => self.ram[addr],
        }
    }

    fn log_port(&mut self, port: usize) {
        if let Some(log) = self.port_log.as_mut() {
            log.push((port as u8, self.ram[LATA + port], self.ram[TRISA + port]));
        }
    }

    fn swrite(&mut self, addr: usize, v: u8) {
        if let Some((lo, mode)) = indirect(addr) {
            let p = self.do_indirect(lo, mode);
            if indirect(p).is_none() {
                self.write(p, v);
            }
            return;
        }
        if (PORTA..=PORTE).contains(&addr) {
            let port = addr - PORTA;
            self.ram[LATA + port] = v;
            self.log_port(port);
            return;
        }
        if self.port_log.is_some()
            && ((LATA..=LATE).contains(&addr) || (TRISA..=TRISE).contains(&addr))
        {
            self.ram[addr] = v;
            let port = if addr <= LATE {
                addr - LATA
            } else {
                addr - TRISA
            };
            self.log_port(port);
            return;
        }
        match addr {
            PCL => {
                self.pc =
                    ((self.ram[PCLATU] as u32) << 16 | (self.ram[PCLATH] as u32) << 8 | v as u32)
                        & 0x1FFFFE;
                self.pc_written = true;
            }
            TMR0L | TMR0H | TMR1L | TMR1H | TMR2 | TMR3L | TMR3H | T0CON | T1CON | T2CON
            | T3CON | PR2 | ADCON0 | PIR1 | PIR2 | INTCON => {
                self.sync();
                let r = &mut self.ram;
                match addr {
                    TMR0L => {
                        self.tmr0 = if r[T0CON] & 0x40 != 0 {
                            (self.tmr0 & 0xFF00) | v as u32
                        } else {
                            (self.tmr0h_buf as u32) << 8 | v as u32
                        };
                        self.acc0 = 0;
                    }
                    TMR0H => self.tmr0h_buf = v,
                    TMR1L => self.tmr1 = (self.tmr1 & 0xFF00) | v as u32,
                    TMR1H => self.tmr1 = (v as u32) << 8 | (self.tmr1 & 0xFF),
                    TMR3L => self.tmr3 = (self.tmr3 & 0xFF00) | v as u32,
                    TMR3H => self.tmr3 = (v as u32) << 8 | (self.tmr3 & 0xFF),
                    TMR2 => self.tmr2 = v as u32,
                    ADCON0 => {
                        let start = v & 0x03 == 0x03 && r[ADCON0] & 0x02 == 0;
                        r[addr] = v;
                        if start {
                            self.adc_left = 30;
                        }
                        if v & 0x02 == 0 {
                            self.adc_left = 0;
                        }
                    }
                    PIR1 => r[addr] = (v & !0x30) | (r[PIR1] & 0x30),
                    _ => r[addr] = v,
                }
                self.recompute_events();
                self.irq_check = true;
            }
            TXREG => {
                if self.ram[RCSTA] & 0x80 != 0 && self.ram[TXSTA] & 0x20 != 0 {
                    self.uart_out.push(v);
                }
                self.ram[addr] = v;
            }
            TXSTA => self.ram[addr] = v | 0x02,
            RCSTA => {
                self.ram[addr] = v;
                self.update_rcif();
            }
            EECON1 => {
                let r = &mut self.ram;
                r[addr] = v & !0x03;
                if v & 0x01 != 0 {
                    let a = r[EEADR] as usize;
                    r[EEDATA] = if v & 0x80 != 0 {
                        self.prog.get(a).copied().unwrap_or(0xFF)
                    } else {
                        self.eeprom[a]
                    };
                }
                if v & 0x02 != 0 && v & 0x04 != 0 && v & 0xC0 == 0 {
                    self.eeprom[r[EEADR] as usize] = r[EEDATA];
                    r[PIR2] |= 0x10;
                    self.irq_check = true;
                }
            }
            0xFFD..=0xFFF => {
                if let Some(top) = self.stack.last_mut() {
                    let sh = 8 * (addr - TOSL);
                    *top = (*top & !(0xFF << sh)) | ((v as u32) << sh);
                }
            }
            STKPTR => {
                let depth = (v & 0x1F) as usize;
                self.stack.resize(depth, 0);
            }
            _ => {
                self.ram[addr] = v;
                if irq_reg(addr) {
                    self.irq_check = true;
                }
            }
        }
    }

    // ================================================================ periféricos
    fn recompute_events(&mut self) {
        let r = &self.ram;
        let mut nxt: i64 = 1 << 30;
        let t0 = r[T0CON];
        if t0 & 0x80 != 0 && t0 & 0x20 == 0 {
            let ps: i64 = if t0 & 0x08 != 0 { 1 } else { 2 << (t0 & 7) };
            let (top, cur) = if t0 & 0x40 != 0 {
                (0x100, (self.tmr0 & 0xFF) as i64)
            } else {
                (0x10000, self.tmr0 as i64)
            };
            nxt = nxt.min((top - cur) * ps - self.acc0);
        }
        let t1 = r[T1CON];
        if t1 & 0x01 != 0 && t1 & 0x02 == 0 {
            let ps = 1i64 << (t1 >> 4 & 3);
            nxt = nxt.min((0x10000 - self.tmr1 as i64) * ps - self.acc1);
        }
        let t3 = r[T3CON];
        if t3 & 0x01 != 0 && t3 & 0x02 == 0 {
            let ps = 1i64 << (t3 >> 4 & 3);
            nxt = nxt.min((0x10000 - self.tmr3 as i64) * ps - self.acc3);
        }
        let t2 = r[T2CON];
        if t2 & 0x04 != 0 {
            let ps = [1i64, 4, 16, 16][(t2 & 3) as usize];
            let per = r[PR2] as i64 + 1;
            let tm = self.tmr2 as i64;
            let left = if tm < per { per - tm } else { 0x100 - tm + per };
            nxt = nxt.min(left * ps - self.acc2);
        }
        if self.adc_left > 0 {
            nxt = nxt.min(self.adc_left);
        }
        self.until_event = nxt.max(1);
    }

    /// Aplica aos periféricos os ciclos acumulados.
    fn sync(&mut self) {
        let n = self.pending;
        if n <= 0 {
            return;
        }
        self.pending = 0;
        let t0 = self.ram[T0CON];
        if t0 & 0x80 != 0 && t0 & 0x20 == 0 {
            let ps: i64 = if t0 & 0x08 != 0 { 1 } else { 2 << (t0 & 7) };
            self.acc0 += n;
            let inc = self.acc0 / ps;
            self.acc0 %= ps;
            if inc > 0 {
                let ovf = if t0 & 0x40 != 0 {
                    let v = (self.tmr0 & 0xFF) as i64 + inc;
                    self.tmr0 = (self.tmr0 & 0xFF00) | (v & 0xFF) as u32;
                    v > 0xFF
                } else {
                    let v = self.tmr0 as i64 + inc;
                    self.tmr0 = (v & 0xFFFF) as u32;
                    v > 0xFFFF
                };
                if ovf {
                    self.ram[INTCON] |= 0x04;
                    self.irq_check = true;
                }
            }
        }
        let t1 = self.ram[T1CON];
        if t1 & 0x01 != 0 && t1 & 0x02 == 0 {
            self.acc1 += n;
            let ps = 1i64 << (t1 >> 4 & 3);
            let inc = self.acc1 / ps;
            self.acc1 %= ps;
            let v = self.tmr1 as i64 + inc;
            self.tmr1 = (v & 0xFFFF) as u32;
            if v > 0xFFFF {
                self.ram[PIR1] |= 0x01;
                self.irq_check = true;
            }
        }
        let t3 = self.ram[T3CON];
        if t3 & 0x01 != 0 && t3 & 0x02 == 0 {
            self.acc3 += n;
            let ps = 1i64 << (t3 >> 4 & 3);
            let inc = self.acc3 / ps;
            self.acc3 %= ps;
            let v = self.tmr3 as i64 + inc;
            self.tmr3 = (v & 0xFFFF) as u32;
            if v > 0xFFFF {
                self.ram[PIR2] |= 0x02;
                self.irq_check = true;
            }
        }
        let t2 = self.ram[T2CON];
        if t2 & 0x04 != 0 {
            self.acc2 += n;
            let ps = [1i64, 4, 16, 16][(t2 & 3) as usize];
            let inc = self.acc2 / ps;
            self.acc2 %= ps;
            let per = self.ram[PR2] as i64 + 1;
            if inc > 0 {
                let mut v = self.tmr2 as i64 + inc;
                let matches;
                if (self.tmr2 as i64) < per {
                    matches = if v >= per { v / per } else { 0 };
                    self.tmr2 = (if matches > 0 { v % per } else { v }) as u32;
                } else if v >= 0x100 {
                    v -= 0x100;
                    matches = if v >= per { v / per } else { 0 };
                    self.tmr2 = (if matches > 0 { v % per } else { v }) as u32;
                } else {
                    matches = 0;
                    self.tmr2 = v as u32;
                }
                if matches > 0 {
                    let post = (t2 >> 3 & 0xF) as u32 + 1;
                    self.post2 += matches as u32;
                    if self.post2 >= post {
                        self.post2 %= post;
                        self.ram[PIR1] |= 0x02;
                        self.irq_check = true;
                    }
                }
            }
        }
        if self.adc_left > 0 {
            self.adc_left -= n;
            if self.adc_left <= 0 {
                self.adc_left = 0;
                self.adc_finish();
            }
        }
        self.recompute_events();
    }

    fn adc_finish(&mut self) {
        let ch = (self.ram[ADCON0] >> 2 & 0x0F) as usize;
        let v = if ch < AN_PINS.len() {
            self.pin_volts.get(AN_PINS[ch]).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        let code = ((v / self.vdd * 1023.0).round() as i64).clamp(0, 1023) as u32;
        let r = &mut self.ram;
        if r[ADCON2] & 0x80 != 0 {
            r[ADRESH] = (code >> 8) as u8;
            r[ADRESL] = code as u8;
        } else {
            r[ADRESH] = (code >> 2) as u8;
            r[ADRESL] = ((code & 3) << 6) as u8;
        }
        r[ADCON0] &= !0x02;
        r[PIR1] |= 0x40;
        self.irq_check = true;
    }

    // ================================================================ interrupções
    /// 0 = nenhuma, 1 = alta prioridade (0x08), 2 = baixa prioridade (0x18).
    fn irq_pending(&self) -> u8 {
        let r = &self.ram;
        let (intcon, intcon3, intcon2) = (r[INTCON], r[INTCON3], r[INTCON2]);
        let (p1, p2) = (r[PIE1] & r[PIR1], r[PIE2] & r[PIR2]);
        if r[RCON] & 0x80 == 0 {
            if intcon & 0x80 == 0 {
                return 0;
            }
            let core = (intcon >> 3 & intcon & 0x07) != 0 || (intcon3 >> 3 & intcon3 & 0x03) != 0;
            return u8::from(core || (intcon & 0x40 != 0 && (p1 != 0 || p2 != 0)));
        }
        let (mut hi, mut lo) = (false, false);
        for (en, fl, prio) in [
            (intcon >> 5 & 1, intcon >> 2 & 1, intcon2 >> 2 & 1),
            (intcon >> 4 & 1, intcon >> 1 & 1, 1),
            (intcon >> 3 & 1, intcon & 1, intcon2 & 1),
            (intcon3 >> 3 & 1, intcon3 & 1, intcon3 >> 6 & 1),
            (intcon3 >> 4 & 1, intcon3 >> 1 & 1, intcon3 >> 7 & 1),
        ] {
            if en != 0 && fl != 0 {
                hi |= prio != 0;
                lo |= prio == 0;
            }
        }
        let (ip1, ip2) = (r[IPR1], r[IPR2]);
        if p1 & ip1 != 0 || p2 & ip2 != 0 {
            hi = true;
        }
        if p1 & !ip1 != 0 || p2 & !ip2 != 0 {
            lo = true;
        }
        if hi && intcon & 0x80 != 0 {
            return 1;
        }
        if lo && intcon & 0x80 != 0 && intcon & 0x40 != 0 {
            return 2;
        }
        0
    }

    fn take_irq(&mut self, kind: u8) {
        self.push(self.pc);
        self.shadow = (self.ram[WREG], self.ram[STATUS], self.ram[BSR]);
        if kind == 1 {
            self.ram[INTCON] &= 0x7F;
            self.pc = 0x08;
        } else {
            self.ram[INTCON] &= 0xBF;
            self.pc = 0x18;
        }
        self.sleeping = false;
    }

    fn push(&mut self, v: u32) {
        if self.stack.len() >= 31 {
            self.ram[STKPTR] |= 0x80;
            return;
        }
        self.stack.push(v);
    }

    fn pop(&mut self) -> u32 {
        match self.stack.pop() {
            Some(v) => v,
            None => {
                self.ram[STKPTR] |= 0x40;
                0
            }
        }
    }

    // ================================================================ execução
    /// Executa o equivalente a `seconds` de tempo de CPU; devolve ciclos executados.
    pub fn run_time(&mut self, seconds: f64) -> i64 {
        let total = seconds * self.fosc / 4.0 + self.frac;
        let cycles = total as i64;
        self.frac = total - cycles as f64;
        self.run(cycles)
    }

    fn fetch(&mut self, pc: u32) -> Ins {
        let pcu = pc as usize;
        if pcu < PROGRAM_BYTES {
            if let Some(d) = self.dcache[pcu >> 1] {
                return d;
            }
        }
        let p = &self.prog;
        let (w, w2) = if pcu + 3 < PROGRAM_BYTES {
            (
                p[pcu] as u32 | (p[pcu + 1] as u32) << 8,
                p[pcu + 2] as u32 | (p[pcu + 3] as u32) << 8,
            )
        } else if pcu + 1 < PROGRAM_BYTES {
            (p[pcu] as u32 | (p[pcu + 1] as u32) << 8, 0xFFFF)
        } else {
            (0xFFFF, 0xFFFF)
        };
        let d = decode(w, w2);
        if pcu < PROGRAM_BYTES {
            self.dcache[pcu >> 1] = Some(d);
        }
        d
    }

    fn skip_len(&mut self, pc: u32) -> u32 {
        if two_word(self.fetch(pc).op) { 4 } else { 2 }
    }

    fn skip(&mut self, cyc: &mut i64) {
        let sk = self.skip_len(self.pc);
        self.pc += sk;
        *cyc += (sk / 2) as i64;
    }

    fn rel(&self, n: i32) -> u32 {
        (self.pc as i64 + 2 * n as i64) as u32
    }

    /// Executa até `budget` ciclos de instrução.
    pub fn run(&mut self, budget: i64) -> i64 {
        if !self.loaded {
            self.pending += budget;
            self.cycles_total += budget.max(0) as u64;
            self.sync();
            return budget;
        }
        let mut done: i64 = 0;
        while done < budget {
            if self.irq_check {
                self.sync();
                let kind = self.irq_pending();
                if kind != 0 {
                    self.take_irq(kind);
                    done += 2;
                    self.pending += 2;
                    continue;
                }
                self.irq_check = false;
            }
            if self.sleeping {
                let rest = budget - done;
                self.pending += rest;
                done = budget;
                self.sync();
                if self.wake_pending() {
                    self.sleeping = false;
                }
                break;
            }
            let pc = self.pc;
            let Ins { op, x, y, a, size } = self.fetch(pc);
            self.pc = pc + size;
            let mut cyc: i64 = 1;
            match op {
                Decfsz => {
                    let addr = self.addr(x, a);
                    let mut v = self.read(addr).wrapping_sub(1);
                    let nxt = self.fetch(self.pc);
                    if y != 0
                        && v != 0
                        && nxt.op == Bra
                        && (self.pc as i64 + 2 + 2 * nxt.x as i64) == pc as i64
                        && !self.irq_check
                    {
                        let k = (v as i64)
                            .min((budget - done - 1) / 3)
                            .min((self.until_event - self.pending - 1) / 3);
                        if k > 0 {
                            v -= k as u8;
                            cyc += 3 * k;
                        }
                    }
                    if y != 0 {
                        self.write(addr, v);
                    } else {
                        self.ram[WREG] = v;
                    }
                    if v == 0 {
                        self.skip(&mut cyc);
                    }
                }
                Bra => {
                    self.pc = self.rel(x);
                    cyc = 2;
                    if x < 0 {
                        cyc += self.idle_skip(self.pc, pc, budget - done - 2);
                    }
                }
                Goto => {
                    let target = x as u32;
                    cyc = if target <= pc {
                        2 + self.idle_skip(target, pc, budget - done - 2)
                    } else {
                        2
                    };
                    self.pc = target;
                }
                Btfss | Btfsc => {
                    let addr = self.addr(x, a);
                    let bit = self.read(addr) >> y & 1;
                    if (bit == 1) == (op == Btfss) {
                        self.skip(&mut cyc);
                    }
                }
                Bsf | Bcf | Btg => {
                    let addr = self.addr(x, a);
                    let mut v = self.read(addr);
                    match op {
                        Bsf => v |= 1 << y,
                        Bcf => v &= !(1 << y),
                        _ => v ^= 1 << y,
                    }
                    self.write(addr, v);
                }
                Movlw => self.ram[WREG] = x as u8,
                Movwf => {
                    let addr = self.addr(x, a);
                    let w = self.ram[WREG];
                    self.write(addr, w);
                }
                Movf => {
                    let addr = self.addr(x, a);
                    let v = self.read(addr);
                    self.zn(v);
                    if y != 0 {
                        self.write(addr, v);
                    } else {
                        self.ram[WREG] = v;
                    }
                }
                Movff => {
                    let v = self.read(x as usize);
                    self.write(y as usize, v);
                    cyc = 2;
                }
                Clrf => {
                    let addr = self.addr(x, a);
                    self.write(addr, 0);
                    self.ram[STATUS] |= Z;
                }
                Setf => {
                    let addr = self.addr(x, a);
                    self.write(addr, 0xFF);
                }
                Call => {
                    self.push(self.pc);
                    if y != 0 {
                        self.shadow = (self.ram[WREG], self.ram[STATUS], self.ram[BSR]);
                    }
                    self.pc = x as u32;
                    cyc = 2;
                }
                Rcall => {
                    self.push(self.pc);
                    self.pc = self.rel(x);
                    cyc = 2;
                }
                Return => {
                    self.pc = self.pop();
                    if x != 0 {
                        (self.ram[WREG], self.ram[STATUS], self.ram[BSR]) = self.shadow;
                    }
                    cyc = 2;
                }
                Retlw => {
                    self.ram[WREG] = x as u8;
                    self.pc = self.pop();
                    cyc = 2;
                }
                Bcond => {
                    let st = self.ram[STATUS];
                    let shift = [2, 2, 0, 0, 3, 3, 4, 4][y as usize];
                    let flag = st >> shift & 1;
                    let want = if y % 2 == 0 { 1 } else { 0 };
                    if flag == want {
                        self.pc = self.rel(x);
                        cyc = 2;
                        if x < 0 {
                            cyc += self.idle_skip(self.pc, pc, budget - done - 2);
                        }
                    }
                }
                Lfsr => {
                    self.set_fsr([FSR0L, FSR1L, FSR2L][x as usize & 3], y as usize);
                    cyc = 2;
                }
                Movlb => self.ram[BSR] = x as u8,
                Addwf | Addwfc | Subwf | Subwfb | Subfwb | Incf | Decf | Negf => {
                    let addr = self.addr(x, a);
                    let f = self.read(addr);
                    let w = self.ram[WREG];
                    let c = self.ram[STATUS] & 1;
                    let v = match op {
                        Addwf => self.add(f, w, 0),
                        Addwfc => self.add(f, w, c),
                        Subwf => self.add(f, !w, 1),
                        Subwfb => self.add(f, !w, c),
                        Subfwb => self.add(w, !f, c),
                        Incf => self.add(f, 1, 0),
                        Decf => self.add(f, 0xFE, 1),
                        _ => self.add(0, !f, 1),
                    };
                    if y != 0 || op == Negf {
                        self.write(addr, v);
                    } else {
                        self.ram[WREG] = v;
                    }
                }
                Andwf | Iorwf | Xorwf | Comf | Rlcf | Rrcf | Rlncf | Rrncf | Swapf => {
                    let addr = self.addr(x, a);
                    let f = self.read(addr);
                    let w = self.ram[WREG];
                    let v = match op {
                        Andwf => f & w,
                        Iorwf => f | w,
                        Xorwf => f ^ w,
                        Comf => !f,
                        Rlcf => {
                            let v = (f << 1) | (self.ram[STATUS] & 1);
                            self.ram[STATUS] = (self.ram[STATUS] & !1) | (f >> 7);
                            v
                        }
                        Rrcf => {
                            let v = (f >> 1) | ((self.ram[STATUS] & 1) << 7);
                            self.ram[STATUS] = (self.ram[STATUS] & !1) | (f & 1);
                            v
                        }
                        Rlncf => f.rotate_left(1),
                        Rrncf => f.rotate_right(1),
                        _ => f.rotate_left(4),
                    };
                    if op != Swapf {
                        self.zn(v);
                    }
                    if y != 0 {
                        self.write(addr, v);
                    } else {
                        self.ram[WREG] = v;
                    }
                }
                Incfsz | Infsnz | Dcfsnz => {
                    let addr = self.addr(x, a);
                    let f = self.read(addr);
                    let v = if op == Dcfsnz {
                        f.wrapping_sub(1)
                    } else {
                        f.wrapping_add(1)
                    };
                    if y != 0 {
                        self.write(addr, v);
                    } else {
                        self.ram[WREG] = v;
                    }
                    if (v == 0) == (op == Incfsz) {
                        self.skip(&mut cyc);
                    }
                }
                Cpfseq | Cpfsgt | Cpfslt | Tstfsz => {
                    let addr = self.addr(x, a);
                    let f = self.read(addr);
                    let w = self.ram[WREG];
                    let take = match op {
                        Cpfseq => f == w,
                        Cpfsgt => f > w,
                        Cpfslt => f < w,
                        _ => f == 0,
                    };
                    if take {
                        self.skip(&mut cyc);
                    }
                }
                Addlw | Sublw | Andlw | Iorlw | Xorlw => {
                    let w = self.ram[WREG];
                    let k = x as u8;
                    let v = match op {
                        Addlw => self.add(w, k, 0),
                        Sublw => self.add(k, !w, 1),
                        _ => {
                            let v = match op {
                                Andlw => w & k,
                                Iorlw => w | k,
                                _ => w ^ k,
                            };
                            self.zn(v);
                            v
                        }
                    };
                    self.ram[WREG] = v;
                }
                Mulwf | Mullw => {
                    let f = if op == Mulwf {
                        let addr = self.addr(x, a);
                        self.read(addr)
                    } else {
                        x as u8
                    };
                    let prod = f as u16 * self.ram[WREG] as u16;
                    self.ram[PRODL] = prod as u8;
                    self.ram[PRODH] = (prod >> 8) as u8;
                }
                Tblrd | Tblwt => {
                    let r = &self.ram;
                    let mut ptr =
                        (r[TBLPTRU] as u32) << 16 | (r[TBLPTRH] as u32) << 8 | r[TBLPTRL] as u32;
                    if x == 3 {
                        ptr = (ptr + 1) & 0x3FFFFF;
                    }
                    if op == Tblrd {
                        self.ram[TABLAT] = self.table_read(ptr);
                    }
                    if x == 1 {
                        ptr = (ptr + 1) & 0x3FFFFF;
                    } else if x == 2 {
                        ptr = ptr.wrapping_sub(1) & 0x3FFFFF;
                    }
                    self.ram[TBLPTRL] = ptr as u8;
                    self.ram[TBLPTRH] = (ptr >> 8) as u8;
                    self.ram[TBLPTRU] = (ptr >> 16) as u8;
                    cyc = 2;
                }
                Retfie => {
                    self.pc = self.pop();
                    if x != 0 {
                        (self.ram[WREG], self.ram[STATUS], self.ram[BSR]) = self.shadow;
                    }
                    if self.ram[RCON] & 0x80 != 0 && self.ram[INTCON] & 0x80 != 0 {
                        self.ram[INTCON] |= 0x40;
                    } else {
                        self.ram[INTCON] |= 0x80;
                    }
                    self.irq_check = true;
                    cyc = 2;
                }
                Nop | Nop2 | Clrwdt => {}
                Daw => {
                    let mut w = self.ram[WREG] as u32;
                    let mut st = self.ram[STATUS];
                    if (w & 0x0F) > 9 || st & DC != 0 {
                        w += 6;
                    }
                    if (w >> 4) > 9 || st & C != 0 || w > 0xFF {
                        w += 0x60;
                        st |= C;
                    }
                    self.ram[WREG] = w as u8;
                    self.ram[STATUS] = st;
                }
                Push => self.push(self.pc),
                Pop => {
                    self.pop();
                }
                Sleep => self.sleeping = true,
                Reset => {
                    self.reset();
                    done += 1;
                    continue;
                }
            }
            if self.pc_written {
                self.pc_written = false;
                cyc = 2;
            }
            done += cyc;
            self.pending += cyc;
            if self.pending >= self.until_event {
                self.sync();
            }
        }
        self.cycles_total += done.max(0) as u64;
        self.sync();
        done
    }

    fn wake_pending(&self) -> bool {
        let r = &self.ram;
        (r[INTCON] >> 3 & r[INTCON] & 0x07) != 0 || r[PIE1] & r[PIR1] != 0 || r[PIE2] & r[PIR2] != 0
    }

    fn table_read(&self, ptr: u32) -> u8 {
        if (ptr as usize) < PROGRAM_BYTES {
            return self.prog[ptr as usize];
        }
        match ptr {
            0x300000..=0x30000D => self.cfg(ptr - 0x300000),
            0x3FFFFE => 0x00,
            0x3FFFFF => 0x12,
            _ => 0xFF,
        }
    }

    fn zn(&mut self, v: u8) {
        let mut st = self.ram[STATUS] & !(Z | N);
        if v == 0 {
            st |= Z;
        }
        if v & 0x80 != 0 {
            st |= N;
        }
        self.ram[STATUS] = st;
    }

    fn add(&mut self, a: u8, b: u8, c: u8) -> u8 {
        let s = a as u32 + b as u32 + c as u32;
        let r = s as u8;
        let mut st = self.ram[STATUS] & 0xE0;
        if s > 0xFF {
            st |= C;
        }
        if (a & 0x0F) + (b & 0x0F) + c > 0x0F {
            st |= DC;
        }
        if (a ^ r) & (b ^ r) & 0x80 != 0 {
            st |= OV;
        }
        if r == 0 {
            st |= Z;
        }
        if r & 0x80 != 0 {
            st |= N;
        }
        self.ram[STATUS] = st;
        r
    }

    // ================================================================ laços ociosos
    /// Se o laço [target, branch_pc] só lê entradas estáveis, consome o resto do passo.
    fn idle_skip(&mut self, target: u32, branch_pc: u32, available: i64) -> i64 {
        if available <= 0 || self.irq_check {
            return 0;
        }
        let ok = match self.idle_cache.get(&(target, branch_pc)) {
            Some(&v) => v,
            None => {
                let v = self.is_idle_loop(target, branch_pc);
                self.idle_cache.insert((target, branch_pc), v);
                v
            }
        };
        if !ok {
            return 0;
        }
        let mut consumed = 0;
        while consumed < available {
            let step = (available - consumed).min((self.until_event - self.pending).max(1));
            self.pending += step;
            consumed += step;
            if self.pending >= self.until_event {
                self.sync();
            }
            if self.irq_check {
                self.sync();
                if self.irq_pending() != 0 {
                    break;
                }
                self.irq_check = false;
            }
        }
        consumed
    }

    fn is_idle_loop(&mut self, target: u32, branch_pc: u32) -> bool {
        if branch_pc < target || branch_pc - target > 16 {
            return false;
        }
        let mut pc = target;
        while pc <= branch_pc {
            let Ins { op, x, y, a, size } = self.fetch(pc);
            let allowed = matches!(
                op,
                Btfss
                    | Btfsc
                    | Movf
                    | Tstfsz
                    | Cpfseq
                    | Cpfsgt
                    | Cpfslt
                    | Andlw
                    | Iorlw
                    | Xorlw
                    | Movlw
                    | Nop
                    | Nop2
                    | Bcond
                    | Bra
                    | Goto
                    | Andwf
                    | Iorwf
                    | Xorwf
                    | Comf
                    | Sublw
                    | Addlw
            );
            if !allowed {
                return false;
            }
            if matches!(
                op,
                Movf | Tstfsz
                    | Cpfseq
                    | Cpfsgt
                    | Cpfslt
                    | Btfss
                    | Btfsc
                    | Andwf
                    | Iorwf
                    | Xorwf
                    | Comf
            ) {
                if a {
                    return false;
                }
                let addr = if x < 0x60 {
                    x as usize
                } else {
                    0xF00 | x as usize
                };
                if volatile(addr) {
                    return false;
                }
                if matches!(op, Andwf | Iorwf | Xorwf | Comf) && y != 0 {
                    return false;
                }
            }
            if matches!(op, Bcond | Bra) && pc != branch_pc {
                let dest = pc as i64 + 2 + 2 * x as i64;
                if target as i64 <= dest && dest <= branch_pc as i64 {
                    return false;
                }
            }
            if op == Goto && pc != branch_pc {
                return false;
            }
            pc += size;
        }
        true
    }

    /// Acesso de leitura à RAM (para testes e depuração).
    pub fn ram(&self, addr: usize) -> u8 {
        self.ram[addr]
    }
    pub fn wreg(&self) -> u8 {
        self.ram[WREG]
    }
    pub fn status(&self) -> u8 {
        self.ram[STATUS]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(words: &[u16]) -> Pic18 {
        let mut d = HexData::new();
        for (i, w) in words.iter().enumerate() {
            d.insert(2 * i as u32, *w as u8);
            d.insert(2 * i as u32 + 1, (*w >> 8) as u8);
        }
        let mut p = Pic18::new(4e6, 5.0);
        p.load_bytes(&d);
        p
    }

    #[test]
    fn soma_e_porta() {
        // MOVLW 0x0F; CLRF TRISB(acesso); ADDLW 0x01; MOVWF LATB; BRA $
        let p_words = [0x0E0F, 0x6A93, 0x0F01, 0x6E8A, 0xD7FF];
        let mut p = load(&p_words);
        p.run(10);
        assert_eq!(p.ram(LATA + 1), 0x10);
        assert_eq!(p.status() & DC, DC);
        let out = p.pin_outputs();
        let rb4 = pins().iter().position(|n| *n == "RB4").unwrap();
        assert_eq!(out[rb4], PinOut::Digital(true));
    }

    #[test]
    fn laco_de_atraso_e_rapido() {
        // MOVLW 200; MOVWF 0x20; DECFSZ 0x20,F; BRA $-2; BRA $
        let mut p = load(&[0x0EC8, 0x6E20, 0x2E20, 0xD7FE, 0xD7FF]);
        let done = p.run(1000);
        assert_eq!(done, 1000);
        assert_eq!(p.ram(0x20), 0);
    }
}
