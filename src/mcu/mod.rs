//! Microcontroladores emulados.
pub mod firmware;
pub mod hexfile;
pub mod pic16;
pub mod pic18;

use hexfile::HexData;
use pic18::PinOut;

/// Núcleos disponíveis (identificador usado no parâmetro `core` dos componentes).
pub const CORES: [&str; 2] = ["pic18f4550", "pic16f877a"];

/// Pinos de I/O de um núcleo, na ordem dos nós do elemento `MCU`.
pub fn core_pins(core: &str) -> Option<Vec<&'static str>> {
    match core {
        "pic18f4550" => Some(pic18::pins()),
        "pic16f877a" => Some(pic16::pins()),
        _ => None,
    }
}

/// Um núcleo emulado qualquer.
pub enum Core {
    Pic18(pic18::Pic18),
    Pic16(Box<pic16::Pic16>),
}

impl Core {
    pub fn new(core: &str, fosc: f64, vdd: f64) -> Option<Core> {
        match core {
            "pic18f4550" => Some(Core::Pic18(pic18::Pic18::new(fosc, vdd))),
            "pic16f877a" => Some(Core::Pic16(Box::new(pic16::Pic16::new(fosc, vdd)))),
            _ => None,
        }
    }
    /// Nome do chip para o compilador (XC8): "18F4550", "16F877A".
    pub fn chip(&self) -> &'static str {
        match self {
            Core::Pic18(_) => &pic18::Pic18::NAME[3..],
            Core::Pic16(_) => &pic16::Pic16::NAME[3..],
        }
    }
    pub fn fosc(&self) -> f64 {
        match self {
            Core::Pic18(c) => c.fosc,
            Core::Pic16(c) => c.fosc(),
        }
    }
    pub fn load_bytes(&mut self, data: &HexData) {
        match self {
            Core::Pic18(c) => c.load_bytes(data),
            Core::Pic16(c) => c.load_bytes(data),
        }
    }
    pub fn set_inputs(&mut self, volts: &[(&'static str, f64)]) {
        match self {
            Core::Pic18(c) => c.set_inputs(volts),
            Core::Pic16(c) => c.set_inputs(volts),
        }
    }
    pub fn pin_outputs(&mut self) -> Vec<PinOut> {
        match self {
            Core::Pic18(c) => c.pin_outputs(),
            Core::Pic16(c) => c.pin_outputs(),
        }
    }
    pub fn run_time(&mut self, seconds: f64) -> i64 {
        match self {
            Core::Pic18(c) => c.run_time(seconds),
            Core::Pic16(c) => c.run_time(seconds),
        }
    }
    pub fn uart_push(&mut self, data: &[u8]) {
        match self {
            Core::Pic18(c) => c.uart_push(data),
            Core::Pic16(c) => c.uart_push(data),
        }
    }
    pub fn uart_drain(&mut self) -> Vec<u8> {
        match self {
            Core::Pic18(c) => c.uart_drain(),
            Core::Pic16(c) => c.uart_drain(),
        }
    }
    /// Registro das escritas nas portas (para os LCDs ligados direto ao microcontrolador).
    pub fn port_log(&mut self) -> &mut Option<Vec<(u8, u8, u8)>> {
        match self {
            Core::Pic18(c) => &mut c.port_log,
            Core::Pic16(c) => &mut c.p.port_log,
        }
    }
    pub fn pin_index(&self, name: &str) -> Option<(usize, u8)> {
        pic18::pin_index_of(matches!(self, Core::Pic16(_)), name)
    }
}
