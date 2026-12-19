//! Raspberry Pi RP2040 (o chip do Raspberry Pi Pico): dois núcleos Cortex-M0+.
//!
//! Roda o .uf2 (ou .bin/.elf) gerado pelo Pico SDK ou pelo Arduino. O boot2 da flash não é
//! executado: a CPU começa direto na tabela de vetores em 0x1000_0100, como o boot2 faria.
//!
//! Emulados: GPIO (SIO, funções e pull-ups/pull-downs), interrupções dos pinos, timer de 64 bits
//! com 4 alarmes, UART0/UART1 (terminal serial), ADC de 12 bits (GP26-GP29 e sensor de
//! temperatura), PWM (8 fatias), divisor e FIFO entre núcleos, spinlocks, DMA (transferência
//! imediata), relógios e PLLs (para a frequência certa) e as funções da ROM (memória, flash e
//! ponto flutuante). Sem PIO, USB, I2C e SPI de verdade: esses respondem como sem dispositivo.
use super::armv6m::{ArmBus, Cpu};
use super::hexfile::HexData;
use super::pic18::PinOut;
use std::collections::{HashMap, VecDeque};

pub const NAME: &str = "RP2040";
const FLASH_SIZE: usize = 2 * 1024 * 1024;
const SRAM_SIZE: usize = 264 * 1024;
const XOSC_HZ: f64 = 12e6;
const ROSC_HZ: f64 = 6.5e6;
const NGPIO: usize = 30;
/// PWM mais rápido que 5 kHz sai como média; mais lento, pulso a pulso.
const PWM_PULSE_MIN_PERIOD: f64 = 1.0 / 5000.0;

/// Pinos do núcleo, na ordem dos nós do elemento `MCU`.
pub fn pins() -> Vec<&'static str> {
    const P: [&str; NGPIO] = [
        "GP0", "GP1", "GP2", "GP3", "GP4", "GP5", "GP6", "GP7", "GP8", "GP9", "GP10", "GP11",
        "GP12", "GP13", "GP14", "GP15", "GP16", "GP17", "GP18", "GP19", "GP20", "GP21", "GP22",
        "GP23", "GP24", "GP25", "GP26", "GP27", "GP28", "GP29",
    ];
    P.to_vec()
}

pub fn pin_number(name: &str) -> Option<usize> {
    let n: usize = name.strip_prefix("GP")?.parse().ok()?;
    (n < NGPIO).then_some(n)
}

// ------------------------------------------------------------------ funções da ROM
const HOOK_BASE: u32 = 0x1000;
const H_LOOKUP: u32 = 0;
const FUNC_TABLE: u32 = 0x100;
const DATA_TABLE: u32 = 0x200;
const SF_TABLE: u32 = 0x400;
const SD_TABLE: u32 = 0x500;
const COPYRIGHT: u32 = 0x600;
/// funções simples (id, código de duas letras)
const ROM_FUNCS: [(u32, &[u8; 2]); 18] = [
    (1, b"P3"),
    (2, b"R3"),
    (3, b"L3"),
    (4, b"T3"),
    (5, b"MS"),
    (6, b"S4"),
    (7, b"MC"),
    (8, b"C4"),
    (9, b"IF"),
    (10, b"EX"),
    (11, b"RE"),
    (12, b"RP"),
    (13, b"FC"),
    (14, b"CX"),
    (15, b"UB"),
    (16, b"DT"),
    (17, b"DE"),
    (18, b"WV"),
];
const H_FLOAT: u32 = 32;
const H_DOUBLE: u32 = 64;

fn hook_addr(id: u32) -> u32 {
    HOOK_BASE + 4 * id
}

struct Uart {
    rx: VecDeque<u8>,
    cr: u32,
    lcr_h: u32,
    ibrd: u32,
    fbrd: u32,
    imsc: u32,
    ifls: u32,
    dmacr: u32,
}

impl Uart {
    fn new() -> Uart {
        Uart {
            rx: VecDeque::new(),
            cr: 0x300,
            lcr_h: 0,
            ibrd: 0,
            fbrd: 0,
            imsc: 0,
            ifls: 0x12,
            dmacr: 0,
        }
    }
    fn ris(&self) -> u32 {
        let rx = !self.rx.is_empty();
        (rx as u32) << 4 | 1 << 5 | (rx as u32) << 6
    }
}

#[derive(Clone, Copy, Default)]
struct PwmSlice {
    csr: u32,
    div: u32,
    cc: u32,
    top: u32,
    /// ciclo (do clk_sys) em que o contador estava em zero
    start: f64,
    last_wraps: u64,
}

impl PwmSlice {
    fn divider(&self) -> f64 {
        let int = self.div >> 4 & 0xFF;
        let int = if int == 0 { 256.0 } else { int as f64 };
        int + (self.div & 15) as f64 / 16.0
    }
    fn period_counts(&self) -> f64 {
        let n = (self.top & 0xFFFF) as f64 + 1.0;
        if self.csr & 2 != 0 { 2.0 * n } else { n }
    }
    /// período em ciclos de clk_sys
    fn period_cycles(&self) -> f64 {
        self.period_counts() * self.divider()
    }
    fn counter(&self, cycles: f64) -> u32 {
        let n = (self.top & 0xFFFF) as f64 + 1.0;
        let pos = ((cycles - self.start) / self.divider()).max(0.0) % self.period_counts();
        let pos = pos.floor();
        if self.csr & 2 != 0 && pos >= n {
            (2.0 * n - 1.0 - pos) as u32
        } else {
            pos as u32
        }
    }
    fn level(&self, chan: usize, cycles: f64) -> bool {
        let cc = if chan == 0 {
            self.cc & 0xFFFF
        } else {
            self.cc >> 16
        };
        let inv = self.csr >> (2 + chan) & 1 != 0;
        (self.counter(cycles) < cc) ^ inv
    }
    fn duty(&self, chan: usize) -> f64 {
        let cc = if chan == 0 {
            self.cc & 0xFFFF
        } else {
            self.cc >> 16
        };
        let n = (self.top & 0xFFFF) as f64 + 1.0;
        let d = (cc as f64 / n).min(1.0);
        if self.csr >> (2 + chan) & 1 != 0 {
            1.0 - d
        } else {
            d
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Divider {
    dividend: u32,
    divisor: u32,
    quot: u32,
    rem: u32,
    dirty: bool,
}

impl Divider {
    fn run(&mut self, signed: bool) {
        let (a, b) = (self.dividend, self.divisor);
        if b == 0 {
            self.rem = a;
            self.quot = if signed && (a as i32) < 0 {
                1
            } else {
                u32::MAX
            };
        } else if signed {
            let (a, b) = (a as i32, b as i32);
            self.quot = a.wrapping_div(b) as u32;
            self.rem = a.wrapping_rem(b) as u32;
        } else {
            self.quot = a / b;
            self.rem = a % b;
        }
        self.dirty = true;
    }
}

/// Memória e periféricos (tudo menos as CPUs).
pub struct Bus {
    rom: Vec<u8>,
    pub flash: Vec<u8>,
    sram: Vec<u8>,
    xip_sram: Vec<u8>,
    usb_ram: Vec<u8>,
    regs: HashMap<u32, u32>,
    vdd: f64,
    /// ciclos de clk_sys desde o início
    pub cycles: f64,
    pub clk_sys: f64,
    /// tempo do timer em µs
    time_us: f64,
    time_offset: u64,
    timer_latch: u32,
    alarm: [u32; 4],
    armed: u32,
    timer_intr: u32,
    timer_inte: u32,
    timer_intf: u32,
    resets: u32,
    clk_ctrl: [u32; 10],
    clk_div: [u32; 10],
    fc0_src: u32,
    pll: [[u32; 4]; 2],
    io_ctrl: [u32; NGPIO],
    pads: [u32; NGPIO],
    sio_out: u32,
    sio_oe: u32,
    gpio_in: u32,
    volts: [f64; NGPIO],
    gpio_edge: [u32; 4],
    io_inte: [[u32; 4]; 2],
    io_intf: [[u32; 4]; 2],
    uart: [Uart; 2],
    pub uart_out: Vec<u8>,
    adc_cs: u32,
    adc_result: u32,
    adc_fcs: u32,
    adc_fifo: VecDeque<u16>,
    adc_div: u32,
    adc_inte: u32,
    adc_next: f64,
    pwm: [PwmSlice; 8],
    pwm_intr: u32,
    pwm_inte: u32,
    div: [Divider; 2],
    /// fifo[k]: mensagens para o núcleo k
    fifo: [VecDeque<u32>; 2],
    fifo_err: [u32; 2],
    spinlocks: u32,
    interp: [[u32; 16]; 2],
    spi_rx: [u32; 2],
    i2c_raw: [u32; 2],
    i2c_abort: [u32; 2],
    dma: [[u32; 4]; 12],
    dma_intr: u32,
    dma_inte: [u32; 2],
    dma_intf: [u32; 2],
    /// núcleo 1 no boot da ROM: sequência recebida e pedido de lançamento
    core1_seq: Vec<u32>,
    pub core1_launch: Option<(u32, u32, u32)>,
    pub core1_running: bool,
    pub core1_reset: bool,
    pub reboot: bool,
    pub port_log: Option<Vec<(u8, u8, u8)>>,
    lines: [u32; 2],
    dirty: bool,
}

impl Bus {
    fn new(vdd: f64) -> Bus {
        let mut b = Bus {
            rom: vec![0; 0x4000],
            flash: vec![0xFF; FLASH_SIZE],
            sram: vec![0; SRAM_SIZE],
            xip_sram: vec![0; 0x4000],
            usb_ram: vec![0; 0x1000],
            regs: HashMap::new(),
            vdd,
            cycles: 0.0,
            clk_sys: ROSC_HZ,
            time_us: 0.0,
            time_offset: 0,
            timer_latch: 0,
            alarm: [0; 4],
            armed: 0,
            timer_intr: 0,
            timer_inte: 0,
            timer_intf: 0,
            resets: 0x01FF_FFFF,
            clk_ctrl: [0; 10],
            clk_div: [1 << 8; 10],
            fc0_src: 0,
            pll: [[1, 0x2D, 0, 0x77000]; 2],
            io_ctrl: [0x1F; NGPIO],
            pads: [0x56; NGPIO],
            sio_out: 0,
            sio_oe: 0,
            gpio_in: 0,
            volts: [0.0; NGPIO],
            gpio_edge: [0; 4],
            io_inte: [[0; 4]; 2],
            io_intf: [[0; 4]; 2],
            uart: [Uart::new(), Uart::new()],
            uart_out: Vec::new(),
            adc_cs: 0,
            adc_result: 0,
            adc_fcs: 0,
            adc_fifo: VecDeque::new(),
            adc_div: 0,
            adc_inte: 0,
            adc_next: 0.0,
            pwm: [PwmSlice {
                div: 0x10,
                top: 0xFFFF,
                ..Default::default()
            }; 8],
            pwm_intr: 0,
            pwm_inte: 0,
            div: [Divider::default(); 2],
            fifo: [VecDeque::new(), VecDeque::new()],
            fifo_err: [0; 2],
            spinlocks: 0,
            interp: [[0; 16]; 2],
            spi_rx: [0; 2],
            i2c_raw: [0; 2],
            i2c_abort: [0; 2],
            dma: [[0; 4]; 12],
            dma_intr: 0,
            dma_inte: [0; 2],
            dma_intf: [0; 2],
            core1_seq: Vec::new(),
            core1_launch: None,
            core1_running: false,
            core1_reset: false,
            reboot: false,
            port_log: None,
            lines: [0; 2],
            dirty: true,
        };
        b.build_rom();
        b
    }

    fn build_rom(&mut self) {
        let rom = &mut self.rom;
        let w16 = |rom: &mut Vec<u8>, a: u32, v: u16| {
            rom[a as usize..a as usize + 2].copy_from_slice(&v.to_le_bytes())
        };
        let w32 = |rom: &mut Vec<u8>, a: u32, v: u32| {
            rom[a as usize..a as usize + 4].copy_from_slice(&v.to_le_bytes())
        };
        w32(rom, 0, 0x2004_2000);
        w32(rom, 4, hook_addr(18) | 1);
        rom[0x10] = b'M';
        rom[0x11] = b'u';
        rom[0x12] = 1;
        rom[0x13] = 3; // versão da ROM (RP2040-B2)
        w16(rom, 0x14, FUNC_TABLE as u16);
        w16(rom, 0x16, DATA_TABLE as u16);
        w16(rom, 0x18, (hook_addr(H_LOOKUP) | 1) as u16);
        let mut a = FUNC_TABLE;
        for (id, code) in ROM_FUNCS {
            w16(rom, a, u16::from_le_bytes(*code));
            w16(rom, a + 2, (hook_addr(id) | 1) as u16);
            a += 4;
        }
        w16(rom, a, 0);
        let data: [(&[u8; 2], u32); 4] = [
            (b"SF", SF_TABLE),
            (b"SD", SD_TABLE),
            (b"CR", COPYRIGHT),
            (b"GR", COPYRIGHT + 0x40),
        ];
        let mut a = DATA_TABLE;
        for (code, ptr) in data {
            w16(rom, a, u16::from_le_bytes(*code));
            w16(rom, a + 2, ptr as u16);
            a += 4;
        }
        w16(rom, a, 0);
        for k in 0..32 {
            w32(rom, SF_TABLE + 4 * k, hook_addr(H_FLOAT + k) | 1);
            w32(rom, SD_TABLE + 4 * k, hook_addr(H_DOUBLE + k) | 1);
        }
        let text = b"(C) 2020 Raspberry Pi Trading Ltd (EletroSim)\0";
        rom[COPYRIGHT as usize..COPYRIGHT as usize + text.len()].copy_from_slice(text);
        w32(rom, COPYRIGHT + 0x40, 0x7a4b_1e3d);
        // os ganchos são BKPT, caso alguém leia como código
        for k in 0..128 {
            w16(rom, hook_addr(k), 0xBE00);
        }
    }

    // ------------------------------------------------------------ relógios
    fn pll_hz(&self, k: usize) -> f64 {
        let [cs, pwr, fbdiv, prim] = self.pll[k];
        if pwr & 1 != 0 || fbdiv == 0 {
            return 0.0;
        }
        if cs & (1 << 8) != 0 {
            return XOSC_HZ; // bypass
        }
        let refdiv = (cs & 0x3F).max(1) as f64;
        let pd1 = (prim >> 16 & 7).max(1) as f64;
        let pd2 = (prim >> 12 & 7).max(1) as f64;
        XOSC_HZ / refdiv * (fbdiv & 0xFFF) as f64 / (pd1 * pd2)
    }

    fn div_of(&self, k: usize) -> f64 {
        let v = self.clk_div[k];
        let int = v >> 8;
        let int = if int == 0 { 1 << 16 } else { int };
        int as f64 + (v & 0xFF) as f64 / 256.0
    }

    fn clk_ref_hz(&self) -> f64 {
        let ctrl = self.clk_ctrl[4];
        let src = match ctrl & 3 {
            0 => ROSC_HZ,
            1 => match ctrl >> 5 & 3 {
                0 => self.pll_hz(1),
                _ => XOSC_HZ,
            },
            _ => XOSC_HZ,
        };
        let int = (self.clk_div[4] >> 8 & 3).max(1) as f64;
        src / int
    }

    fn update_clk_sys(&mut self) {
        let ctrl = self.clk_ctrl[5];
        let src = if ctrl & 1 == 0 {
            self.clk_ref_hz()
        } else {
            match ctrl >> 5 & 7 {
                0 => self.pll_hz(0),
                1 => self.pll_hz(1),
                2 => ROSC_HZ,
                3 => XOSC_HZ,
                _ => XOSC_HZ,
            }
        };
        let hz = src / self.div_of(5);
        self.clk_sys = if hz > 1e3 { hz } else { XOSC_HZ };
    }

    fn fc0_khz(&self) -> u32 {
        let hz = match self.fc0_src {
            1 => self.pll_hz(0),
            2 => self.pll_hz(1),
            3 | 4 => ROSC_HZ,
            5 => XOSC_HZ,
            8 => self.clk_ref_hz(),
            9 => self.clk_sys,
            10 => {
                if self.clk_ctrl[6] >> 5 & 7 == 0 {
                    self.clk_sys
                } else {
                    self.pll_hz(0)
                }
            }
            11 | 12 => 48e6,
            13 => 46875.0,
            _ => 0.0,
        };
        (hz / 1e3) as u32
    }

    // ------------------------------------------------------------ tempo
    fn now_us(&self) -> u64 {
        self.time_us as u64 + self.time_offset
    }

    fn check_alarms(&mut self) {
        if self.armed == 0 {
            return;
        }
        let low = self.now_us() as u32;
        for k in 0..4 {
            if self.armed >> k & 1 != 0 && (low.wrapping_sub(self.alarm[k]) as i32) >= 0 {
                self.armed &= !(1 << k);
                self.timer_intr |= 1 << k;
                self.dirty = true;
            }
        }
    }

    /// µs até o próximo alarme armado.
    fn next_alarm_us(&self) -> Option<f64> {
        let low = self.now_us() as u32;
        (0..4)
            .filter(|k| self.armed >> k & 1 != 0)
            .map(|k| self.alarm[k].wrapping_sub(low) as i32 as f64)
            .map(|d| d.max(0.0) + 1.0 - self.time_us.fract())
            .reduce(f64::min)
    }

    pub fn advance(&mut self, cycles: f64) {
        self.cycles += cycles;
        self.time_us += cycles / self.clk_sys * 1e6;
        self.check_alarms();
        self.tick_pwm();
        self.tick_adc();
    }

    fn tick_pwm(&mut self) {
        let mut any = false;
        for k in 0..8 {
            let s = &mut self.pwm[k];
            if s.csr & 1 == 0 {
                continue;
            }
            let wraps = ((self.cycles - s.start) / s.period_cycles()).max(0.0) as u64;
            if wraps != s.last_wraps {
                s.last_wraps = wraps;
                self.pwm_intr |= 1 << k;
                any = true;
            }
        }
        if any && self.pwm_inte != 0 {
            self.dirty = true;
        }
    }

    fn adc_sample(&self, ch: u32) -> u16 {
        let v = match ch {
            0..=3 => self.volts[26 + ch as usize],
            _ => 0.706,
        };
        ((v / self.vdd * 4096.0).clamp(0.0, 4095.0)) as u16
    }

    fn adc_convert(&mut self) {
        let ch = self.adc_cs >> 12 & 7;
        let r = self.adc_sample(ch);
        self.adc_result = r as u32;
        if self.adc_fcs & 1 != 0 {
            let v = if self.adc_fcs & 2 != 0 { r >> 4 } else { r };
            if self.adc_fifo.len() < 4 {
                self.adc_fifo.push_back(v);
            } else {
                self.adc_fcs |= 1 << 11;
            }
        }
        let rr = self.adc_cs >> 16 & 0x1F;
        if rr != 0 {
            let mut next = ch;
            for _ in 0..5 {
                next = (next + 1) % 5;
                if rr >> next & 1 != 0 {
                    break;
                }
            }
            self.adc_cs = (self.adc_cs & !(7 << 12)) | next << 12;
        }
        self.dirty = true;
    }

    fn tick_adc(&mut self) {
        if self.adc_cs & 8 == 0 || self.adc_cs & 1 == 0 {
            return;
        }
        // amostra a cada (1 + DIV) ciclos de 48 MHz, no mínimo 96
        let int = (self.adc_div >> 8) as f64 + (self.adc_div & 0xFF) as f64 / 256.0;
        let period_us = (1.0 + int).max(96.0) / 48.0;
        let mut n = 0;
        while self.adc_next <= self.time_us && n < 8 {
            self.adc_convert();
            self.adc_next += period_us;
            n += 1;
        }
        if self.adc_next < self.time_us {
            self.adc_next = self.time_us;
        }
    }

    // ------------------------------------------------------------ GPIO
    fn uart_of_pin(n: usize) -> usize {
        ((n >> 2) + 1) >> 1 & 1
    }

    /// (saída, habilitada, analógica) do pino.
    fn pin_drive(&self, n: usize) -> (bool, bool, Option<f64>) {
        let ctrl = self.io_ctrl[n];
        let (mut out, mut oe, mut analog) = match ctrl & 0x1F {
            5 => (self.sio_out >> n & 1 != 0, self.sio_oe >> n & 1 != 0, None),
            4 => {
                let s = &self.pwm[n >> 1 & 7];
                let ch = n & 1;
                if s.csr & 1 == 0 {
                    (s.csr >> (2 + ch) & 1 != 0, true, None)
                } else if s.period_cycles() / self.clk_sys < PWM_PULSE_MIN_PERIOD {
                    (false, true, Some(s.duty(ch)))
                } else {
                    (s.level(ch, self.cycles), true, None)
                }
            }
            2 if n.is_multiple_of(4) => (true, self.uart[Self::uart_of_pin(n)].cr & 1 != 0, None),
            _ => (false, false, None),
        };
        match ctrl >> 8 & 3 {
            1 => {
                out = !out;
                analog = analog.map(|d| 1.0 - d);
            }
            2 => {
                out = false;
                analog = None;
            }
            3 => {
                out = true;
                analog = None;
            }
            _ => {}
        }
        match ctrl >> 12 & 3 {
            1 => oe = !oe,
            2 => oe = false,
            3 => oe = true,
            _ => {}
        }
        if self.pads[n] & 0x80 != 0 {
            oe = false;
        }
        (out, oe, analog)
    }

    fn read_gpio_in(&self) -> u32 {
        let mut v = 0;
        for n in 0..NGPIO {
            if self.pads[n] & 0x40 == 0 {
                continue;
            }
            let (out, oe, analog) = self.pin_drive(n);
            let bit = if oe && analog.is_none() {
                out
            } else {
                self.volts[n] > self.vdd * 0.5
            };
            v |= (bit as u32) << n;
        }
        v
    }

    fn log_ports(&mut self, old_out: u32, old_oe: u32) {
        if let Some(log) = self.port_log.as_mut() {
            for p in 0..4 {
                let sh = 8 * p;
                if (old_out ^ self.sio_out) >> sh & 0xFF != 0
                    || (old_oe ^ self.sio_oe) >> sh & 0xFF != 0
                {
                    log.push((
                        p as u8,
                        (self.sio_out >> sh) as u8,
                        !(self.sio_oe >> sh) as u8,
                    ));
                }
            }
        }
    }

    fn gpio_intr(&self, reg: usize) -> u32 {
        let mut v = self.gpio_edge[reg];
        for k in 0..8 {
            let n = reg * 8 + k;
            if n >= NGPIO {
                break;
            }
            let high = self.gpio_in >> n & 1 != 0;
            v |= if high { 2 } else { 1 } << (4 * k);
        }
        v
    }

    fn update_lines(&mut self) {
        let mut common = 0u32;
        common |= (self.timer_intr | self.timer_intf) & self.timer_inte & 0xF;
        if self.pwm_intr & self.pwm_inte != 0 {
            common |= 1 << 4;
        }
        for (k, u) in self.uart.iter().enumerate() {
            if u.ris() & u.imsc & 0x7FF != 0 {
                common |= 1 << (20 + k);
            }
        }
        let adc_irq = self.adc_fifo.len() as u32 >= (self.adc_fcs >> 24 & 0xF).max(1);
        if adc_irq && self.adc_inte & 1 != 0 {
            common |= 1 << 22;
        }
        for k in 0..2 {
            let mut l = common;
            if (self.dma_intr | self.dma_intf[k]) & self.dma_inte[k] != 0 {
                l |= 1 << (11 + k);
            }
            let mut io = false;
            for r in 0..4 {
                if (self.gpio_intr(r) | self.io_intf[k][r]) & self.io_inte[k][r] != 0 {
                    io = true;
                }
            }
            if io {
                l |= 1 << 13;
            }
            if !self.fifo[k].is_empty() || self.fifo_err[k] != 0 {
                l |= 1 << (15 + k);
            }
            self.lines[k] = l;
        }
        self.dirty = false;
    }

    // ------------------------------------------------------------ memória
    fn mem_slice(&mut self, a: u32) -> Option<(&mut Vec<u8>, usize)> {
        match a >> 24 {
            0x00 if a < 0x4000 => Some((&mut self.rom, a as usize)),
            0x10..=0x13 => Some((&mut self.flash, a as usize & (FLASH_SIZE - 1))),
            0x15 => Some((&mut self.xip_sram, a as usize & 0x3FFF)),
            0x20 | 0x21 => {
                let off = (a & 0x00FF_FFFF) as usize;
                if off < SRAM_SIZE {
                    Some((&mut self.sram, off))
                } else {
                    None
                }
            }
            0x50 if (0x5010_0000..0x5010_1000).contains(&a) => {
                Some((&mut self.usb_ram, (a & 0xFFF) as usize))
            }
            _ => None,
        }
    }

    fn rd32(&mut self, core: usize, a: u32) -> u32 {
        if let Some((m, o)) = self.mem_slice(a) {
            return u32::from_le_bytes([m[o], m[o + 1], m[o + 2], m[o + 3]]);
        }
        self.io_read(core, a & !3)
    }

    fn wr32(&mut self, core: usize, a: u32, v: u32) {
        if a >> 24 == 0x10 || a >> 24 == 0x00 {
            return; // flash e ROM só pela ROM
        }
        if let Some((m, o)) = self.mem_slice(a) {
            m[o..o + 4].copy_from_slice(&v.to_le_bytes());
            return;
        }
        self.io_write(core, a & !3, v);
    }

    // ------------------------------------------------------------ periféricos
    fn io_read(&mut self, core: usize, a: u32) -> u32 {
        if a >> 28 == 0xD {
            return self.sio_read(core, a & 0xFFF);
        }
        if a >> 28 == 4 || a >> 28 == 5 {
            let base = a & !0x3000;
            return self.periph_read(base, true);
        }
        match a {
            0x1400_0008 => 0x3, // XIP_STAT
            0x1800_0028 => 0x6, // SSI_SR
            _ => *self.regs.get(&a).unwrap_or(&0),
        }
    }

    fn io_write(&mut self, core: usize, a: u32, v: u32) {
        if a >> 28 == 0xD {
            self.sio_write(core, a & 0xFFF, v);
            return;
        }
        if a >> 28 == 4 || a >> 28 == 5 {
            let alias = a >> 12 & 3;
            let base = a & !0x3000;
            let v = if alias == 0 {
                v
            } else {
                let old = self.periph_read(base, false);
                match alias {
                    1 => old ^ v,
                    2 => old | v,
                    _ => old & !v,
                }
            };
            self.periph_write(base, v, alias);
            self.dirty = true;
            return;
        }
        self.regs.insert(a, v);
    }

    fn sio_read(&mut self, core: usize, off: u32) -> u32 {
        match off {
            0x000 => core as u32,
            0x004 => self.read_gpio_in(),
            0x008 => 0x02, // QSPI: CS alto (BOOTSEL solto)
            0x010 => self.sio_out,
            0x020 => self.sio_oe,
            0x050 => {
                let other = 1 - core;
                (!self.fifo[core].is_empty() as u32)
                    | ((self.fifo[other].len() < 8) as u32) << 1
                    | self.fifo_err[core]
            }
            0x058 => match self.fifo[core].pop_front() {
                Some(v) => {
                    self.dirty = true;
                    v
                }
                None => {
                    self.fifo_err[core] |= 8;
                    0
                }
            },
            0x05C => self.spinlocks,
            0x060 | 0x068 => self.div[core].dividend,
            0x064 | 0x06C => self.div[core].divisor,
            0x070 => {
                self.div[core].dirty = false;
                self.div[core].quot
            }
            0x074 => self.div[core].rem,
            0x078 => 1 | (self.div[core].dirty as u32) << 1,
            0x080..=0x0FF => self.interp[core][(((off - 0x80) / 4) & 15) as usize],
            0x100..=0x17C => {
                let k = (off - 0x100) / 4;
                if self.spinlocks >> k & 1 != 0 {
                    0
                } else {
                    self.spinlocks |= 1 << k;
                    1 << k
                }
            }
            _ => 0,
        }
    }

    fn sio_write(&mut self, core: usize, off: u32, v: u32) {
        let mask = (1u32 << NGPIO) - 1;
        let (old_out, old_oe) = (self.sio_out, self.sio_oe);
        match off {
            0x010 => self.sio_out = v & mask,
            0x014 => self.sio_out |= v & mask,
            0x018 => self.sio_out &= !v,
            0x01C => self.sio_out ^= v & mask,
            0x020 => self.sio_oe = v & mask,
            0x024 => self.sio_oe |= v & mask,
            0x028 => self.sio_oe &= !v,
            0x02C => self.sio_oe ^= v & mask,
            0x050 => self.fifo_err[core] &= !(v & 0xC),
            0x054 => {
                let other = 1 - core;
                if other == 1 && !self.core1_running {
                    self.core1_bootrom(v);
                } else if self.fifo[other].len() < 8 {
                    self.fifo[other].push_back(v);
                } else {
                    self.fifo_err[core] |= 4;
                }
                self.dirty = true;
            }
            0x060 => {
                self.div[core].dividend = v;
                self.div[core].run(false);
            }
            0x064 => {
                self.div[core].divisor = v;
                self.div[core].run(false);
            }
            0x068 => {
                self.div[core].dividend = v;
                self.div[core].run(true);
            }
            0x06C => {
                self.div[core].divisor = v;
                self.div[core].run(true);
            }
            0x070 => {
                self.div[core].quot = v;
                self.div[core].dirty = true;
            }
            0x074 => {
                self.div[core].rem = v;
                self.div[core].dirty = true;
            }
            0x080..=0x0FF => self.interp[core][(((off - 0x80) / 4) & 15) as usize] = v,
            0x100..=0x17C => self.spinlocks &= !(1 << ((off - 0x100) / 4)),
            _ => {}
        }
        if self.sio_out != old_out || self.sio_oe != old_oe {
            self.log_ports(old_out, old_oe);
        }
    }

    /// Protocolo do boot do núcleo 1 na ROM: ecoa cada palavra e lança com 0,0,1,VTOR,SP,PC.
    fn core1_bootrom(&mut self, v: u32) {
        if self.core1_seq.len() > 16 {
            self.core1_seq.drain(..10);
        }
        self.core1_seq.push(v);
        self.fifo[0].push_back(v);
        let s = &self.core1_seq;
        if s.len() >= 6 {
            let t = &s[s.len() - 6..];
            if t[0] == 0 && t[1] == 0 && t[2] == 1 {
                self.core1_launch = Some((t[3], t[4], t[5]));
                self.core1_running = true;
                self.core1_seq.clear();
            }
        }
    }

    fn periph_read(&mut self, a: u32, side: bool) -> u32 {
        let off = a & 0xFFF;
        match a & !0xFFF {
            0x4000_0000 => match off {
                0x0 => 0x2000_2927,
                0x4 => 0x2,
                0x40 => 0x0e0d_0a0d,
                _ => 0,
            },
            0x4000_8000 => self.clocks_read(off),
            0x4000_C000 => match off {
                0x0 => self.resets,
                0x8 => !self.resets & 0x01FF_FFFF,
                _ => self.reg(a),
            },
            0x4001_0000 => match off {
                0xC => 0x1_FFFF,
                _ => self.reg(a),
            },
            0x4001_4000 => self.io_read_bank(off),
            0x4001_C000 => match off {
                0x4..=0x78 => self.pads[(off as usize - 4) / 4],
                _ => self.reg(a),
            },
            0x4002_4000 => match off {
                0x4 => 0x8000_1000,
                _ => self.reg(a),
            },
            0x4002_8000 | 0x4002_C000 => {
                let k = if a & 0x4000 != 0 { 1 } else { 0 };
                match off {
                    0x0 => self.pll[k][0] | 1 << 31,
                    0x4 => self.pll[k][1],
                    0x8 => self.pll[k][2],
                    0xC => self.pll[k][3],
                    _ => 0,
                }
            }
            0x4003_4000 | 0x4003_8000 => {
                self.uart_read(if a & 0x4000 != 0 { 0 } else { 1 }, off, side)
            }
            0x4003_C000 | 0x4004_0000 => {
                let k = if a & !0xFFF == 0x4003_C000 { 0 } else { 1 };
                match off {
                    0x8 => {
                        if side && self.spi_rx[k] > 0 {
                            self.spi_rx[k] -= 1;
                        }
                        0
                    }
                    0xC => 0x3 | ((self.spi_rx[k] > 0) as u32) << 2,
                    0x18 => 0x8,
                    _ => self.reg(a),
                }
            }
            0x4004_4000 | 0x4004_8000 => {
                self.i2c_read(if a & 0x4000 != 0 { 0 } else { 1 }, off, side)
            }
            0x4004_C000 => self.adc_read(off, side),
            0x4005_0000 => self.pwm_read(off),
            0x4005_4000 => self.timer_read(off),
            0x4005_8000 => match off {
                0x2C => {
                    let v = self.reg(a);
                    if v & (1 << 9) != 0 { v | 1 << 10 } else { v }
                }
                0x8 => 0,
                _ => self.reg(a),
            },
            0x4006_0000 => match off {
                0x18 => 0x8000_1000,
                _ => self.reg(a),
            },
            0x4006_C000 => match off {
                0x0 => 1,
                _ => 0,
            },
            0x5000_0000 => self.dma_read(off),
            0x5020_0000 | 0x5030_0000 => match off {
                0x4 => 0x0F00_0F00, // FSTAT: FIFOs vazias
                _ => self.reg(a),
            },
            _ => self.reg(a),
        }
    }

    fn reg(&self, a: u32) -> u32 {
        *self.regs.get(&a).unwrap_or(&0)
    }

    fn periph_write(&mut self, a: u32, v: u32, alias: u32) {
        let off = a & 0xFFF;
        match a & !0xFFF {
            0x4000_8000 => self.clocks_write(off, v),
            0x4000_C000 => match off {
                0x0 => self.resets = v & 0x01FF_FFFF,
                _ => {
                    self.regs.insert(a, v);
                }
            },
            0x4001_0000 => {
                if off == 0x4 {
                    let old = self.reg(a);
                    if old & (1 << 16) != 0 && v & (1 << 16) == 0 {
                        // núcleo 1 sai do reset: esvazia a FIFO e avisa com um 0
                        self.core1_reset = true;
                        self.core1_launch = None;
                        self.core1_running = false;
                        self.core1_seq.clear();
                        self.fifo[1].clear();
                        self.fifo[0].push_back(0);
                    }
                }
                self.regs.insert(a, v);
            }
            0x4001_4000 => self.io_write_bank(off, v, alias),
            0x4001_C000 => match off {
                0x4..=0x78 => self.pads[(off as usize - 4) / 4] = v & 0xFF,
                _ => {
                    self.regs.insert(a, v);
                }
            },
            0x4002_8000 | 0x4002_C000 => {
                let k = if a & 0x4000 != 0 { 1 } else { 0 };
                if off <= 0xC {
                    self.pll[k][(off / 4) as usize] = v;
                }
                self.update_clk_sys();
            }
            0x4003_4000 | 0x4003_8000 => {
                self.uart_write(if a & 0x4000 != 0 { 0 } else { 1 }, off, v)
            }
            0x4003_C000 | 0x4004_0000 => {
                let k = if a & !0xFFF == 0x4003_C000 { 0 } else { 1 };
                if off == 0x8 {
                    self.spi_rx[k] = (self.spi_rx[k] + 1).min(8);
                } else {
                    self.regs.insert(a, v);
                }
            }
            0x4004_4000 | 0x4004_8000 => {
                self.i2c_write(if a & 0x4000 != 0 { 0 } else { 1 }, off, v)
            }
            0x4004_C000 => self.adc_write(off, v),
            0x4005_0000 => self.pwm_write(off, v),
            0x4005_4000 => self.timer_write(off, v, alias),
            0x4005_8000 => {
                if off == 0 && v & (1 << 31) != 0 {
                    self.reboot = true;
                }
                self.regs.insert(a, v);
            }
            0x5000_0000 => self.dma_write(off, v),
            _ => {
                self.regs.insert(a, v);
            }
        }
    }

    fn clocks_read(&mut self, off: u32) -> u32 {
        match off {
            0x00..=0x77 => {
                let k = (off / 0xC) as usize;
                match off % 0xC {
                    0 => self.clk_ctrl[k],
                    4 => self.clk_div[k],
                    _ => match k {
                        4 => 1 << (self.clk_ctrl[4] & 3),
                        5 => 1 << (self.clk_ctrl[5] & 1),
                        _ => 1,
                    },
                }
            }
            0x94 => self.fc0_src,
            0x98 => 0x10, // FC0_STATUS: DONE
            0x9C => self.fc0_khz() << 5,
            _ => self.reg(0x4000_8000 | off),
        }
    }

    fn clocks_write(&mut self, off: u32, v: u32) {
        match off {
            0x00..=0x77 => {
                let k = (off / 0xC) as usize;
                match off % 0xC {
                    0 => self.clk_ctrl[k] = v,
                    4 => self.clk_div[k] = v,
                    _ => {}
                }
                self.update_clk_sys();
            }
            0x94 => self.fc0_src = v & 0xFF,
            _ => {
                self.regs.insert(0x4000_8000 | off, v);
            }
        }
    }

    fn io_read_bank(&mut self, off: u32) -> u32 {
        match off {
            0x000..=0x0EF => {
                let n = (off / 8) as usize;
                if n >= NGPIO {
                    return 0;
                }
                if off % 8 == 4 {
                    self.io_ctrl[n]
                } else {
                    let (out, oe, _) = self.pin_drive(n);
                    let inp = self.volts[n] > self.vdd * 0.5;
                    (out as u32) << 8
                        | (out as u32) << 9
                        | (oe as u32) << 12
                        | (oe as u32) << 13
                        | (inp as u32) << 17
                        | (inp as u32) << 19
                }
            }
            0x0F0..=0x0FC => self.gpio_intr(((off - 0xF0) / 4) as usize),
            0x100..=0x15C => {
                let core = if off >= 0x130 { 1 } else { 0 };
                let base = if core == 1 { 0x130 } else { 0x100 };
                let rel = off - base;
                let r = (rel % 0x10 / 4) as usize;
                match rel / 0x10 {
                    0 => self.io_inte[core][r],
                    1 => self.io_intf[core][r],
                    _ => (self.gpio_intr(r) | self.io_intf[core][r]) & self.io_inte[core][r],
                }
            }
            _ => self.reg(0x4001_4000 | off),
        }
    }

    fn io_write_bank(&mut self, off: u32, v: u32, alias: u32) {
        match off {
            0x000..=0x0EF => {
                let n = (off / 8) as usize;
                if n < NGPIO && off % 8 == 4 {
                    self.io_ctrl[n] = v;
                }
            }
            0x0F0..=0x0FC => {
                // W1C nas bordas (o alias de CLR não faz sentido aqui)
                let r = ((off - 0xF0) / 4) as usize;
                let w = if alias == 0 {
                    v
                } else {
                    self.gpio_intr(r) & !v
                };
                self.gpio_edge[r] &= !(w & 0xCCCC_CCCC);
            }
            0x100..=0x15C => {
                let core = if off >= 0x130 { 1 } else { 0 };
                let base = if core == 1 { 0x130 } else { 0x100 };
                let rel = off - base;
                let r = (rel % 0x10 / 4) as usize;
                match rel / 0x10 {
                    0 => self.io_inte[core][r] = v,
                    1 => self.io_intf[core][r] = v,
                    _ => {}
                }
            }
            _ => {
                self.regs.insert(0x4001_4000 | off, v);
            }
        }
    }

    fn uart_read(&mut self, k: usize, off: u32, side: bool) -> u32 {
        let u = &mut self.uart[k];
        match off {
            0x00 => {
                if side {
                    self.dirty = true;
                    u.rx.pop_front().unwrap_or(0) as u32
                } else {
                    0
                }
            }
            0x18 => 0x80 | ((u.rx.is_empty() as u32) << 4),
            0x24 => u.ibrd,
            0x28 => u.fbrd,
            0x2C => u.lcr_h,
            0x30 => u.cr,
            0x34 => u.ifls,
            0x38 => u.imsc,
            0x3C => u.ris(),
            0x40 => u.ris() & u.imsc,
            0x48 => u.dmacr,
            0xFE0 => 0x11,
            0xFE4 => 0x10,
            0xFE8 => 0x34,
            0xFEC => 0x00,
            _ => 0,
        }
    }

    fn uart_write(&mut self, k: usize, off: u32, v: u32) {
        let u = &mut self.uart[k];
        match off {
            0x00 => self.uart_out.push(v as u8),
            0x24 => u.ibrd = v,
            0x28 => u.fbrd = v,
            0x2C => u.lcr_h = v,
            0x30 => u.cr = v,
            0x34 => u.ifls = v,
            0x38 => u.imsc = v,
            0x48 => u.dmacr = v,
            _ => {}
        }
    }

    fn i2c_read(&mut self, k: usize, off: u32, side: bool) -> u32 {
        let base = if k == 0 { 0x4004_4000 } else { 0x4004_8000 };
        match off {
            0x2C => self.i2c_raw[k] & self.reg(base | 0x30),
            0x34 => self.i2c_raw[k] | 0x10, // TX_EMPTY
            0x40 => {
                if side {
                    self.i2c_raw[k] = 0;
                    self.i2c_abort[k] = 0;
                }
                0
            }
            0x54 => {
                if side {
                    self.i2c_raw[k] &= !(1 << 6);
                    self.i2c_abort[k] = 0;
                }
                0
            }
            0x60 => {
                if side {
                    self.i2c_raw[k] &= !(1 << 9);
                }
                0
            }
            0x70 => 0x6,
            0x74 | 0x78 => 0,
            0x80 => self.i2c_abort[k],
            0x9C => self.reg(base | 0x6C) & 1,
            0xF4 => 0x00FF_FFEF,
            0xF8 => 0x3230_312A,
            0xFC => 0x4457_0140,
            _ => self.reg(base | off),
        }
    }

    fn i2c_write(&mut self, k: usize, off: u32, v: u32) {
        let base = if k == 0 { 0x4004_4000 } else { 0x4004_8000 };
        if off == 0x10 {
            // sem dispositivo no barramento: o endereço não é reconhecido
            self.i2c_raw[k] |= 1 << 6 | 1 << 9;
            self.i2c_abort[k] = 1;
            return;
        }
        self.regs.insert(base | off, v);
    }

    fn adc_read(&mut self, off: u32, side: bool) -> u32 {
        match off {
            0x0 => self.adc_cs | 1 << 8,
            0x4 => self.adc_result,
            0x8 => {
                let n = self.adc_fifo.len() as u32;
                (self.adc_fcs & 0x0F00_0F0F)
                    | ((n == 0) as u32) << 8
                    | ((n >= 4) as u32) << 9
                    | n << 16
            }
            0xC => {
                if side {
                    self.dirty = true;
                    match self.adc_fifo.pop_front() {
                        Some(v) => v as u32,
                        None => {
                            self.adc_fcs |= 1 << 10;
                            0
                        }
                    }
                } else {
                    self.adc_fifo.front().copied().unwrap_or(0) as u32
                }
            }
            0x10 => self.adc_div,
            0x14 => (self.adc_fifo.len() as u32 >= (self.adc_fcs >> 24 & 0xF).max(1)) as u32,
            0x18 => self.adc_inte,
            _ => 0,
        }
    }

    fn adc_write(&mut self, off: u32, v: u32) {
        match off {
            0x0 => {
                let was_many = self.adc_cs & 8 != 0;
                self.adc_cs = v & !4;
                if v & 4 != 0 && v & 1 != 0 {
                    self.adc_convert();
                }
                if v & 8 != 0 && !was_many {
                    self.adc_next = self.time_us;
                }
            }
            0x8 => {
                // UNDER e OVER se limpam escrevendo 1
                let keep = self.adc_fcs & (3 << 10) & !(v & (3 << 10));
                self.adc_fcs = (v & 0x0F00_000F) | keep;
            }
            0x10 => self.adc_div = v,
            0x18 => self.adc_inte = v,
            _ => {}
        }
    }

    fn pwm_read(&mut self, off: u32) -> u32 {
        if off < 0xA0 {
            let s = &self.pwm[(off / 0x14) as usize];
            return match off % 0x14 {
                0x0 => s.csr,
                0x4 => s.div,
                0x8 => {
                    if s.csr & 1 != 0 {
                        s.counter(self.cycles)
                    } else {
                        0
                    }
                }
                0xC => s.cc,
                _ => s.top,
            };
        }
        match off {
            0xA0 => (0..8).map(|k| (self.pwm[k].csr & 1) << k).sum(),
            0xA4 => self.pwm_intr,
            0xA8 => self.pwm_inte,
            0xB0 => self.pwm_intr & self.pwm_inte,
            _ => 0,
        }
    }

    fn pwm_write(&mut self, off: u32, v: u32) {
        let now = self.cycles;
        if off < 0xA0 {
            let s = &mut self.pwm[(off / 0x14) as usize];
            match off % 0x14 {
                0x0 => {
                    if v & 1 != 0 && s.csr & 1 == 0 {
                        s.start = now;
                        s.last_wraps = 0;
                    }
                    s.csr = v & 0x3F;
                }
                0x4 => s.div = v & 0xFFF,
                0x8 => {
                    s.start = now - (v & 0xFFFF) as f64 * s.divider();
                    s.last_wraps = 0;
                }
                0xC => s.cc = v,
                _ => s.top = v & 0xFFFF,
            }
            return;
        }
        match off {
            0xA0 => {
                for k in 0..8 {
                    let on = v >> k & 1 != 0;
                    let s = &mut self.pwm[k];
                    if on && s.csr & 1 == 0 {
                        s.start = now;
                        s.last_wraps = 0;
                    }
                    s.csr = (s.csr & !1) | on as u32;
                }
            }
            0xA4 => self.pwm_intr &= !v,
            0xA8 => self.pwm_inte = v & 0xFF,
            _ => {}
        }
    }

    fn timer_read(&mut self, off: u32) -> u32 {
        let now = self.now_us();
        match off {
            0x08 => self.timer_latch,
            0x0C => {
                self.timer_latch = (now >> 32) as u32;
                now as u32
            }
            0x10..=0x1C => self.alarm[((off - 0x10) / 4) as usize],
            0x20 => self.armed,
            0x24 => (now >> 32) as u32,
            0x28 => now as u32,
            0x34 => self.timer_intr,
            0x38 => self.timer_inte,
            0x3C => self.timer_intf,
            0x40 => (self.timer_intr | self.timer_intf) & self.timer_inte,
            _ => 0,
        }
    }

    fn timer_write(&mut self, off: u32, v: u32, alias: u32) {
        match off {
            0x00 => {
                let low = self.now_us() & 0xFFFF_FFFF;
                self.set_time((v as u64) << 32 | low);
            }
            0x04 => {
                let high = self.now_us() & !0xFFFF_FFFF;
                self.set_time(high | v as u64);
            }
            0x10..=0x1C => {
                let k = ((off - 0x10) / 4) as usize;
                self.alarm[k] = v;
                self.armed |= 1 << k;
                self.check_alarms();
            }
            0x20 => {
                let w = if alias == 0 { v } else { !v & self.armed };
                self.armed &= !w;
            }
            0x34 => {
                let w = if alias == 0 { v } else { !v & self.timer_intr };
                self.timer_intr &= !w;
            }
            0x38 => self.timer_inte = v & 0xF,
            0x3C => self.timer_intf = v & 0xF,
            _ => {}
        }
    }

    fn set_time(&mut self, t: u64) {
        let base = self.time_us as u64;
        self.time_offset = t.wrapping_sub(base);
    }

    fn dma_read(&mut self, off: u32) -> u32 {
        if off < 0x300 {
            let ch = (off / 0x40) as usize;
            let r = off % 0x40;
            let idx = match r {
                0x00 | 0x14 | 0x28 | 0x3C => 0,
                0x04 | 0x18 | 0x2C | 0x34 => 1,
                0x08 | 0x1C | 0x24 | 0x38 => 2,
                _ => 3,
            };
            return self.dma[ch][idx];
        }
        match off {
            0x400 => self.dma_intr,
            0x404 => self.dma_inte[0],
            0x408 => self.dma_intf[0],
            0x40C => (self.dma_intr | self.dma_intf[0]) & self.dma_inte[0],
            0x414 => self.dma_inte[1],
            0x418 => self.dma_intf[1],
            0x41C => (self.dma_intr | self.dma_intf[1]) & self.dma_inte[1],
            _ => 0,
        }
    }

    fn dma_write(&mut self, off: u32, v: u32) {
        if off < 0x300 {
            let ch = (off / 0x40) as usize;
            let r = off % 0x40;
            let (idx, trig) = match r {
                0x00 | 0x14 | 0x28 => (0, false),
                0x3C => (0, true),
                0x04 | 0x18 | 0x34 => (1, false),
                0x2C => (1, true),
                0x08 | 0x24 | 0x38 => (2, false),
                0x1C => (2, true),
                0x0C => (3, true),
                _ => (3, false),
            };
            self.dma[ch][idx] = v;
            if trig {
                self.dma_run(ch);
            }
            return;
        }
        match off {
            0x400 => self.dma_intr &= !v,
            0x404 => self.dma_inte[0] = v,
            0x408 => self.dma_intf[0] = v,
            0x40C => self.dma_intr &= !v,
            0x414 => self.dma_inte[1] = v,
            0x418 => self.dma_intf[1] = v,
            0x41C => self.dma_intr &= !v,
            0x430 => {
                for ch in 0..12 {
                    if v >> ch & 1 != 0 {
                        self.dma_run(ch);
                    }
                }
            }
            _ => {}
        }
    }

    /// Transferência imediata (sem esperar DREQ).
    fn dma_run(&mut self, first: usize) {
        let mut ch = first;
        for _ in 0..12 {
            let [mut rd, mut wr, count, ctrl] = self.dma[ch];
            if ctrl & 1 == 0 || count == 0 {
                return;
            }
            let size = 1u32 << (ctrl >> 2 & 3);
            for _ in 0..count.min(1 << 20) {
                match size {
                    1 => {
                        let b = self.read8(0, rd);
                        self.write8(0, wr, b);
                    }
                    2 => {
                        let h = self.read16(0, rd);
                        self.write16(0, wr, h);
                    }
                    _ => {
                        let w = self.read32(0, rd);
                        self.write32(0, wr, w);
                    }
                }
                if ctrl & (1 << 4) != 0 {
                    rd = rd.wrapping_add(size);
                }
                if ctrl & (1 << 5) != 0 {
                    wr = wr.wrapping_add(size);
                }
            }
            self.dma[ch] = [rd, wr, 0, ctrl];
            if ctrl & (1 << 21) == 0 {
                self.dma_intr |= 1 << ch;
            }
            let chain = (ctrl >> 11 & 15) as usize;
            if chain == ch || chain >= 12 {
                return;
            }
            ch = chain;
        }
    }

    // ------------------------------------------------------------ ROM em Rust
    fn mem_copy(&mut self, core: usize, dst: u32, src: u32, n: u32) {
        for k in 0..n {
            let b = self.read8(core, src.wrapping_add(k));
            self.write8(core, dst.wrapping_add(k), b);
        }
    }

    fn rom_lookup(&mut self, core: usize, table: u32, code: u32) -> u32 {
        let mut a = table;
        loop {
            let c = self.read16(core, a) as u32;
            if c == 0 {
                return 0;
            }
            if c == code & 0xFFFF {
                return self.read16(core, a + 2) as u32;
            }
            a += 4;
        }
    }
}

fn f(x: u32) -> f32 {
    f32::from_bits(x)
}

fn d(lo: u32, hi: u32) -> f64 {
    f64::from_bits((hi as u64) << 32 | lo as u64)
}

fn dbits(v: f64) -> (u32, u32) {
    let b = v.to_bits();
    (b as u32, (b >> 32) as u32)
}

fn cmp_flags(cpu: &mut Cpu, a: f64, b: f64) {
    if a.is_nan() || b.is_nan() {
        cpu.set_flags_nzcv(false, false, true, true);
    } else if a == b {
        cpu.set_flags_nzcv(false, true, true, false);
    } else if a < b {
        cpu.set_flags_nzcv(true, false, false, false);
    } else {
        cpu.set_flags_nzcv(false, false, true, false);
    }
}

fn to_i32(v: f64) -> u32 {
    if v.is_nan() {
        0
    } else {
        v.floor().clamp(i32::MIN as f64, i32::MAX as f64) as i32 as u32
    }
}

fn to_u32(v: f64) -> u32 {
    if v.is_nan() {
        0
    } else {
        v.floor().clamp(0.0, u32::MAX as f64) as u32
    }
}

fn to_i64(v: f64) -> u64 {
    if v.is_nan() {
        0
    } else {
        v.floor().clamp(i64::MIN as f64, i64::MAX as f64) as i64 as u64
    }
}

fn to_u64(v: f64) -> u64 {
    if v.is_nan() {
        0
    } else {
        v.floor().clamp(0.0, u64::MAX as f64) as u64
    }
}

impl Bus {
    /// Funções de ponto flutuante da ROM (tabela SF, índice = deslocamento/4).
    fn float_fn(cpu: &mut Cpu, k: u32) {
        let (a, b) = (cpu.r[0], cpu.r[1]);
        let r = |v: f32| v.to_bits();
        let res: u32 = match k {
            0 => r(f(a) + f(b)),
            1 => r(f(a) - f(b)),
            2 => r(f(a) * f(b)),
            3 => r(f(a) / f(b)),
            4 | 5 => {
                cmp_flags(cpu, f(a) as f64, f(b) as f64);
                return;
            }
            6 => r(f(a).sqrt()),
            7 => to_i32(f(a) as f64),
            8 => to_i32(f(a) as f64 * 2f64.powi(b as i32)),
            9 => to_u32(f(a) as f64),
            10 => to_u32(f(a) as f64 * 2f64.powi(b as i32)),
            11 => r(a as i32 as f32),
            12 => r((a as i32 as f64 / 2f64.powi(b as i32)) as f32),
            13 => r(a as f32),
            14 => r((a as f64 / 2f64.powi(b as i32)) as f32),
            15 => r(f(a).cos()),
            16 => r(f(a).sin()),
            17 => r(f(a).tan()),
            18 => {
                let x = f(a);
                cpu.r[1] = x.cos().to_bits();
                r(x.sin())
            }
            19 => r(f(a).exp()),
            20 => r(f(a).ln()),
            21 => {
                let (x, y) = (f(a), f(b));
                if x.is_nan() || y.is_nan() {
                    1
                } else if x == y {
                    0
                } else if x < y {
                    u32::MAX
                } else {
                    1
                }
            }
            22 => r(f(a).atan2(f(b))),
            23 => r(((b as u64) << 32 | a as u64) as i64 as f32),
            24 => {
                let n = cpu.r[2] as i32;
                r((((b as u64) << 32 | a as u64) as i64 as f64 / 2f64.powi(n)) as f32)
            }
            25 => r(((b as u64) << 32 | a as u64) as f32),
            26 => {
                let n = cpu.r[2] as i32;
                r((((b as u64) << 32 | a as u64) as f64 / 2f64.powi(n)) as f32)
            }
            27..=30 => {
                let x = f(a) as f64;
                let x = if k == 28 || k == 30 {
                    x * 2f64.powi(b as i32)
                } else {
                    x
                };
                let v = if k <= 28 { to_i64(x) } else { to_u64(x) };
                cpu.r[1] = (v >> 32) as u32;
                v as u32
            }
            31 => {
                let (lo, hi) = dbits(f(a) as f64);
                cpu.r[1] = hi;
                lo
            }
            _ => 0,
        };
        cpu.r[0] = res;
    }

    /// Funções de precisão dupla da ROM (tabela SD).
    fn double_fn(cpu: &mut Cpu, k: u32) {
        let x = d(cpu.r[0], cpu.r[1]);
        let y = d(cpu.r[2], cpu.r[3]);
        let put = |cpu: &mut Cpu, v: f64| {
            let (lo, hi) = dbits(v);
            cpu.r[0] = lo;
            cpu.r[1] = hi;
        };
        let i64_of = |cpu: &Cpu| ((cpu.r[1] as u64) << 32 | cpu.r[0] as u64) as i64;
        match k {
            0 => put(cpu, x + y),
            1 => put(cpu, x - y),
            2 => put(cpu, x * y),
            3 => put(cpu, x / y),
            4 | 5 => cmp_flags(cpu, x, y),
            6 => put(cpu, x.sqrt()),
            7 => cpu.r[0] = to_i32(x),
            8 => cpu.r[0] = to_i32(x * 2f64.powi(cpu.r[2] as i32)),
            9 => cpu.r[0] = to_u32(x),
            10 => cpu.r[0] = to_u32(x * 2f64.powi(cpu.r[2] as i32)),
            11 => put(cpu, cpu.r[0] as i32 as f64),
            12 => put(cpu, cpu.r[0] as i32 as f64 / 2f64.powi(cpu.r[1] as i32)),
            13 => put(cpu, cpu.r[0] as f64),
            14 => put(cpu, cpu.r[0] as f64 / 2f64.powi(cpu.r[1] as i32)),
            15 => put(cpu, x.cos()),
            16 => put(cpu, x.sin()),
            17 => put(cpu, x.tan()),
            18 => {
                let (lo, hi) = dbits(x.cos());
                put(cpu, x.sin());
                cpu.r[2] = lo;
                cpu.r[3] = hi;
            }
            19 => put(cpu, x.exp()),
            20 => put(cpu, x.ln()),
            21 => {
                cpu.r[0] = if x.is_nan() || y.is_nan() {
                    1
                } else if x == y {
                    0
                } else if x < y {
                    u32::MAX
                } else {
                    1
                }
            }
            22 => put(cpu, x.atan2(y)),
            23 => {
                let v = i64_of(cpu) as f64;
                put(cpu, v)
            }
            24 => {
                let v = i64_of(cpu) as f64 / 2f64.powi(cpu.r[2] as i32);
                put(cpu, v)
            }
            25 => {
                let v = i64_of(cpu) as u64 as f64;
                put(cpu, v)
            }
            26 => {
                let v = i64_of(cpu) as u64 as f64 / 2f64.powi(cpu.r[2] as i32);
                put(cpu, v)
            }
            27..=30 => {
                let s = if k == 28 || k == 30 {
                    x * 2f64.powi(cpu.r[2] as i32)
                } else {
                    x
                };
                let v = if k <= 28 { to_i64(s) } else { to_u64(s) };
                cpu.r[0] = v as u32;
                cpu.r[1] = (v >> 32) as u32;
            }
            31 => cpu.r[0] = (x as f32).to_bits(),
            _ => {}
        }
    }
}

impl ArmBus for Bus {
    fn read32(&mut self, core: usize, a: u32) -> u32 {
        self.rd32(core, a)
    }
    fn read16(&mut self, core: usize, a: u32) -> u16 {
        if let Some((m, o)) = self.mem_slice(a) {
            return u16::from_le_bytes([m[o], m[o + 1]]);
        }
        (self.io_read(core, a & !3) >> ((a & 2) * 8)) as u16
    }
    fn read8(&mut self, core: usize, a: u32) -> u8 {
        if let Some((m, o)) = self.mem_slice(a) {
            return m[o];
        }
        (self.io_read(core, a & !3) >> ((a & 3) * 8)) as u8
    }
    fn write32(&mut self, core: usize, a: u32, v: u32) {
        self.wr32(core, a, v)
    }
    fn write16(&mut self, core: usize, a: u32, v: u16) {
        if a >> 24 == 0x10 || a >> 24 == 0x00 {
            return;
        }
        if let Some((m, o)) = self.mem_slice(a) {
            m[o..o + 2].copy_from_slice(&v.to_le_bytes());
            return;
        }
        self.io_write(core, a & !3, (v as u32) * 0x1_0001);
    }
    fn write8(&mut self, core: usize, a: u32, v: u8) {
        if a >> 24 == 0x10 || a >> 24 == 0x00 {
            return;
        }
        if let Some((m, o)) = self.mem_slice(a) {
            m[o] = v;
            return;
        }
        self.io_write(core, a & !3, (v as u32) * 0x0101_0101);
    }
    fn fetch16(&mut self, core: usize, a: u32) -> u16 {
        match a >> 24 {
            0x10..=0x13 => {
                let o = a as usize & (FLASH_SIZE - 1);
                u16::from_le_bytes([self.flash[o], self.flash[o + 1]])
            }
            0x20 => {
                let o = (a & 0xFF_FFFF) as usize;
                if o + 1 < SRAM_SIZE {
                    u16::from_le_bytes([self.sram[o], self.sram[o + 1]])
                } else {
                    0xDE00
                }
            }
            _ => self.read16(core, a),
        }
    }

    fn hook(&mut self, cpu: &mut Cpu, a: u32) -> bool {
        if !(HOOK_BASE..HOOK_BASE + 4 * 128).contains(&a) || a & 3 != 0 {
            return false;
        }
        let id = (a - HOOK_BASE) / 4;
        let core = cpu.id;
        let (r0, r1, r2, r3) = (cpu.r[0], cpu.r[1], cpu.r[2], cpu.r[3]);
        match id {
            H_LOOKUP => cpu.r[0] = self.rom_lookup(core, r0, r1),
            1 => cpu.r[0] = r0.count_ones(),
            2 => cpu.r[0] = r0.reverse_bits(),
            3 => cpu.r[0] = r0.leading_zeros(),
            4 => cpu.r[0] = r0.trailing_zeros(),
            5 | 6 => {
                // memset(ptr, c, n) devolve ptr
                for k in 0..r2 {
                    self.write8(core, r0.wrapping_add(k), r1 as u8);
                }
            }
            7 | 8 => self.mem_copy(core, r0, r1, r2),
            9 | 10 | 13 | 14 => {}
            11 => {
                // flash_range_erase(offset, count, block_size, block_cmd)
                let start = (r0 as usize).min(FLASH_SIZE);
                let end = (r0 as usize + r1 as usize).min(FLASH_SIZE);
                self.flash[start..end].fill(0xFF);
                let _ = r3;
            }
            12 => {
                // flash_range_program(offset, data, count)
                for k in 0..r2 {
                    let o = r0 as usize + k as usize;
                    if o < FLASH_SIZE {
                        let b = self.read8(core, r1.wrapping_add(k));
                        self.flash[o] &= b;
                    }
                }
            }
            15 => {
                // reset_to_usb_boot: sem USB aqui, o chip para
                cpu.halted = true;
                return true;
            }
            16 => {
                // debug_trampoline: chama r7 (não usado pelo SDK em execução normal)
            }
            18 => {
                cpu.halted = true;
                return true;
            }
            H_FLOAT..=63 => Self::float_fn(cpu, id - H_FLOAT),
            H_DOUBLE..=95 => Self::double_fn(cpu, id - H_DOUBLE),
            _ => {}
        }
        cpu.return_from_hook();
        true
    }

    fn irq_lines(&self, core: usize) -> u32 {
        self.lines[core]
    }
}

/// O chip inteiro.
pub struct Rp2040 {
    pub cpu: [Cpu; 2],
    pub bus: Bus,
    pub loaded: bool,
    frac: f64,
    boot_vtor: u32,
}

impl Rp2040 {
    pub fn new(vdd: f64) -> Rp2040 {
        let mut c1 = Cpu::new(1);
        c1.halted = true;
        let mut c0 = Cpu::new(0);
        c0.halted = true;
        Rp2040 {
            cpu: [c0, c1],
            bus: Bus::new(vdd),
            loaded: false,
            frac: 0.0,
            boot_vtor: 0x1000_0100,
        }
    }

    pub fn fosc(&self) -> f64 {
        self.bus.clk_sys
    }

    pub fn load_bytes(&mut self, data: &HexData) {
        let mut lowest = u32::MAX;
        for (&a, &v) in data {
            match a >> 24 {
                0x10..=0x13 => self.bus.flash[a as usize & (FLASH_SIZE - 1)] = v,
                0x20 | 0x21 => {
                    let o = (a & 0xFF_FFFF) as usize;
                    if o < SRAM_SIZE {
                        self.bus.sram[o] = v;
                    }
                }
                _ => continue,
            }
            lowest = lowest.min(a);
        }
        if lowest == u32::MAX {
            return;
        }
        self.loaded = true;
        let sp_ok = |sp: u32| (0x2000_0000..=0x2004_2000).contains(&sp);
        self.boot_vtor = if lowest >> 24 == 0x20 {
            lowest
        } else if sp_ok(self.word(0x1000_0100)) {
            0x1000_0100
        } else {
            0x1000_0000
        };
        self.reset();
    }

    fn word(&mut self, a: u32) -> u32 {
        self.bus.read32(0, a)
    }

    pub fn reset(&mut self) {
        let vt = self.boot_vtor;
        let sp = self.word(vt);
        let pc = self.word(vt + 4);
        self.cpu[0].boot(vt, sp, pc);
        self.cpu[1] = Cpu::new(1);
        self.cpu[1].halted = true;
        self.bus.core1_running = false;
        self.bus.core1_launch = None;
        self.bus.core1_seq.clear();
        if !self.loaded {
            self.cpu[0].halted = true;
        }
    }

    pub fn set_inputs(&mut self, volts: &[(&'static str, f64)]) {
        let old = self.bus.gpio_in;
        for (name, v) in volts {
            if let Some(n) = pin_number(name) {
                self.bus.volts[n] = *v;
            }
        }
        let new = self.bus.read_gpio_in();
        self.bus.gpio_in = new;
        let rise = new & !old;
        let fall = old & !new;
        for n in 0..NGPIO {
            let (r, sh) = (n / 8, 4 * (n % 8));
            if rise >> n & 1 != 0 {
                self.bus.gpio_edge[r] |= 8 << sh;
            }
            if fall >> n & 1 != 0 {
                self.bus.gpio_edge[r] |= 4 << sh;
            }
        }
        self.bus.dirty = true;
    }

    pub fn pin_outputs(&mut self) -> Vec<PinOut> {
        self.bus.gpio_in = self.bus.read_gpio_in();
        (0..NGPIO)
            .map(|n| {
                let (out, oe, analog) = self.bus.pin_drive(n);
                if oe {
                    match analog {
                        Some(d) => PinOut::Analog(d),
                        None => PinOut::Digital(out),
                    }
                } else {
                    let p = self.bus.pads[n];
                    match (p & 8 != 0, p & 4 != 0) {
                        (true, false) => PinOut::PullUp,
                        (false, true) => PinOut::PullDown,
                        _ => PinOut::Input,
                    }
                }
            })
            .collect()
    }

    /// Passo máximo para o circuito ver cada pulso dos PWMs lentos (64 passos por período).
    pub fn step_limit(&self) -> Option<f64> {
        let b = &self.bus;
        let mut lim: Option<f64> = None;
        for n in 0..NGPIO {
            if b.io_ctrl[n] & 0x1F != 4 {
                continue;
            }
            let s = &b.pwm[n >> 1 & 7];
            let period = s.period_cycles() / b.clk_sys;
            if s.csr & 1 != 0 && period >= PWM_PULSE_MIN_PERIOD {
                let h = (period / 64.0).max(10e-6);
                lim = Some(lim.map_or(h, |l: f64| l.min(h)));
            }
        }
        lim
    }

    pub fn uart_push(&mut self, data: &[u8]) {
        self.bus.uart[0].rx.extend(data);
        self.bus.dirty = true;
    }

    pub fn uart_drain(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bus.uart_out)
    }

    pub fn pin_index(&self, name: &str) -> Option<(usize, u8)> {
        pin_number(name).map(|n| (n / 8, (n % 8) as u8))
    }

    /// Roda `seconds` de tempo simulado; devolve os ciclos executados.
    pub fn run_time(&mut self, seconds: f64) -> i64 {
        if !self.loaded {
            return 0;
        }
        let total = seconds * self.bus.clk_sys + self.frac;
        let mut done = 0.0;
        const SLICE: f64 = 200.0;
        while done + 1.0 <= total {
            if self.bus.reboot {
                self.bus.reboot = false;
                self.reset();
            }
            if let Some((vt, sp, pc)) = self.bus.core1_launch.take() {
                self.cpu[1].boot(vt, sp, pc);
            }
            if self.bus.core1_reset {
                self.bus.core1_reset = false;
                self.cpu[1] = Cpu::new(1);
                self.cpu[1].halted = true;
            }
            let slice = SLICE.min(total - done);
            let mut active = false;
            for c in 0..2 {
                active |= self.run_core(c, slice);
            }
            let mut step = slice;
            if !active {
                // todos dormindo: pula até o próximo evento
                let mut skip = total - done;
                if let Some(us) = self.bus.next_alarm_us() {
                    skip = skip.min(us * self.bus.clk_sys / 1e6);
                }
                for c in 0..2 {
                    if !self.cpu[c].halted
                        && let Some(cy) = self.cpu[c].systick_cycles_left()
                    {
                        skip = skip.min(cy as f64);
                    }
                }
                if self.bus.adc_cs & 9 == 9 {
                    skip = skip.min(slice * 4.0);
                }
                if self.bus.pwm_inte != 0 {
                    skip = skip.min(slice * 4.0);
                }
                step = skip.max(slice).min(total - done);
            }
            for c in 0..2 {
                if !self.cpu[c].halted {
                    self.cpu[c].tick_systick(step as u32);
                }
            }
            self.bus.advance(step);
            done += step;
        }
        self.frac = total - done;
        done as i64
    }

    /// Executa um núcleo por `slice` ciclos; devolve `true` se ele ficou acordado.
    fn run_core(&mut self, c: usize, slice: f64) -> bool {
        if self.cpu[c].halted {
            return false;
        }
        let mut used = 0.0;
        while used < slice {
            let bus = &mut self.bus;
            if bus.dirty {
                bus.update_lines();
            }
            let cpu = &mut self.cpu[c];
            if cpu.sleeping {
                if cpu.event {
                    cpu.event = false;
                    cpu.sleeping = false;
                } else if cpu.wake_pending(bus) {
                    cpu.sleeping = false;
                } else {
                    return used > 0.0;
                }
            }
            cpu.check_irq(bus);
            used += cpu.step(bus) as f64;
            if cpu.halted {
                return false;
            }
            if cpu.sev_out {
                cpu.sev_out = false;
                self.cpu[1 - c].event = true;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcu::firmware::parse_uf2;

    fn chip() -> Rp2040 {
        let bytes = std::fs::read("exemplos/firmware/pico_teste.uf2").unwrap();
        let mut c = Rp2040::new(3.3);
        c.load_bytes(&parse_uf2(&bytes).unwrap());
        c
    }

    #[test]
    fn firmware_de_teste_roda_nos_dois_nucleos() {
        let mut c = chip();
        let volts: Vec<(&'static str, f64)> = vec![("GP26", 1.65)];
        c.set_inputs(&volts);
        let mut text = String::new();
        let mut led = Vec::new();
        let mut gp10 = Vec::new();
        for _ in 0..1100 {
            c.run_time(1e-3);
            text.push_str(&String::from_utf8_lossy(&c.uart_drain()));
            let o = c.pin_outputs();
            led.push(matches!(o[25], PinOut::Digital(true)));
            gp10.push(matches!(o[10], PinOut::Digital(true)));
        }

        assert!(text.contains("RP2040 OK"), "{text}");
        assert!(text.contains("DIV 142 6"), "{text}");
        assert!(text.contains("FMUL 337"), "{text}");
        assert!(text.contains("CORE1"), "{text}");
        assert!((c.fosc() - 125e6).abs() < 1.0);
        // LED em GP25 troca a cada 250 ms: 4 trocas em 1,1 s
        let changes = led.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(changes, 4, "{:?}", &led[..20]);
        assert!(gp10.windows(2).any(|w| w[0] != w[1]), "núcleo 1 parado");
        // ADC de 1,65 V → 2048 → 0x80 nos pinos GP2..GP9
        let o = c.pin_outputs();
        let v: u32 = (0..8)
            .map(|k| (matches!(o[2 + k], PinOut::Digital(true)) as u32) << k)
            .sum();
        assert!((0x7F..=0x80).contains(&v), "{v:#x}");
        match o[16] {
            PinOut::Digital(_) => {}
            ref x => panic!("GP16 {x:?}"),
        }
    }

    #[test]
    fn pwm_lento_sai_como_pulsos() {
        let mut c = chip();
        c.run_time(0.05);
        let mut high = 0;
        for _ in 0..2000 {
            c.run_time(10e-6);
            if matches!(c.pin_outputs()[18], PinOut::Digital(true)) {
                high += 1;
            }
        }
        // 20 ms de janela: 1,5 ms em alto ≈ 150 de 2000 amostras
        assert!((140..=160).contains(&high), "{high}");
    }
}
