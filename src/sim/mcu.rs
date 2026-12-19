//! Elemento do simulador que liga um microcontrolador emulado aos nós do circuito.
//!
//! Cada pino de I/O vira, a cada passo:
//! - saída: fonte de tensão (0 ou VDD, ou a média do PWM) com resistência de saída de 25 Ω;
//! - entrada com pull-up: 20 kΩ para VDD;
//! - entrada: alta impedância.
//!
//! Depois de cada passo aceito, as tensões dos pinos são lidas e a CPU executa o tempo do passo.
use super::elements::{Ctx, Element, Mode, Params};
use super::wave::num;
use crate::mcu::Core;
use crate::mcu::firmware::{Firmware, load_firmware};
use crate::mcu::pic18::PinOut;
use serde_json::Value;
use std::any::Any;

const R_OUT: f64 = 25.0;
const R_PULLUP: f64 = 20e3;

pub struct Mcu {
    name: String,
    idx: Vec<i32>,
    params: Params,
    pub vdd: f64,
    pub error: String,
    pub firmware: Option<Firmware>,
    pub core: Core,
    pub pins: Vec<&'static str>,
    out: Vec<PinOut>,
    /// LCDs ligados direto às portas: (elemento, pino do LCD, porta, bit)
    watchers: Vec<(usize, usize, usize, u8)>,
    deliveries: Vec<(usize, usize, u8)>,
}

/// Lê o sketch (.ino) do modo Arduino.
fn load_sketch(path: &str) -> Result<(Firmware, String), String> {
    let p = std::path::PathBuf::from(path.trim());
    if path.trim().is_empty() {
        return Err("nenhum firmware escolhido".into());
    }
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if !matches!(ext.as_str(), "ino" | "cpp" | "c") {
        return Err("no modo Arduino o firmware é o sketch .ino".into());
    }
    let src = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let f = Firmware {
        data: Default::default(),
        path: p.clone(),
        hex_path: p,
        xtal: None,
        compiled: true,
    };
    Ok((f, String::from_utf8_lossy(&src).to_string()))
}

impl Mcu {
    pub fn new(name: String, idx: Vec<i32>, params: Params) -> Result<Self, String> {
        let core_id = params
            .get("core")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        if !crate::mcu::CORES.contains(&core_id.as_str()) {
            return Err(format!("{name}: microcontrolador desconhecido {core_id:?}"));
        }
        let vdd_default = if core_id == "rp2040" { 3.3 } else { 5.0 };
        let vdd = num(params.get("VDD"), vdd_default);
        let vdd = if vdd > 0.0 { vdd } else { vdd_default };
        let fw_path = params
            .get("firmware")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let chip = match core_id.as_str() {
            "pic16f877a" => "16F877A",
            "rp2040" => "RP2040",
            _ => "18F4550",
        };
        let is_arduino = matches!(core_id.as_str(), "arduino_uno_r4" | "esp32_devkit");
        let mut sketch_src = None;
        let (firmware, error) = if is_arduino {
            match load_sketch(&fw_path) {
                Ok((f, src)) => {
                    sketch_src = Some(src);
                    (Some(f), String::new())
                }
                Err(e) => (None, e),
            }
        } else {
            match load_firmware(&fw_path, chip) {
                Ok(f) => (Some(f), String::new()),
                Err(e) => (None, e),
            }
        };
        let fosc_txt = match params.get("fosc") {
            // sem mudar a caixa: "20M" é mega e "20m" seria mili
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            _ => "auto".into(),
        };
        let fosc = if fosc_txt.is_empty() || fosc_txt.eq_ignore_ascii_case("auto") {
            firmware
                .as_ref()
                .and_then(|f| f.xtal)
                .unwrap_or(match core_id.as_str() {
                    "pic16f877a" => 20e6,
                    "rp2040" => 125e6,
                    _ => 48e6,
                })
        } else {
            crate::units::parse_value(&fosc_txt).map_err(|e| format!("{name}: fosc: {e}"))?
        };
        let mut core = Core::new(&core_id, fosc, vdd)
            .ok_or_else(|| format!("{name}: microcontrolador desconhecido {core_id:?}"))?;
        let (mut firmware, mut error) = (firmware, error);
        if let (Core::Arduino(a), Some(src)) = (&mut core, &sketch_src) {
            if let Err(e) = a.load_source(src) {
                error = e;
                firmware = None;
            }
        } else if let Some(f) = &firmware {
            core.load_bytes(&f.data);
        }
        let pins = crate::mcu::core_pins(&core_id).unwrap_or_default();
        if pins.len() != idx.len() {
            return Err(format!(
                "{name}: esperados {} pinos, recebidos {}",
                pins.len(),
                idx.len()
            ));
        }
        let mut m = Mcu {
            name,
            idx,
            params,
            vdd,
            error,
            firmware,
            core,
            pins,
            out: Vec::new(),
            watchers: Vec::new(),
            deliveries: Vec::new(),
        };
        m.out = m.core.pin_outputs();
        Ok(m)
    }

    pub fn led_matrix(&self) -> Option<[u32; 3]> {
        match &self.core {
            crate::mcu::Core::Arduino(a) => a.led_matrix(),
            _ => None,
        }
    }

    pub fn status_text(&self) -> String {
        match &self.firmware {
            None if self.error.contains("nenhum") => "SEM FIRMWARE".into(),
            None => "ERRO NO FIRMWARE".into(),
            Some(_) => format!("{} MHz", crate::units::fmt_sig(self.core.fosc() / 1e6, 6)),
        }
    }

    /// Registra os pinos de um dispositivo digital (LCD) ligados direto a este MCU.
    /// `nodes[k]` é o nó do pino `first + k` do dispositivo.
    pub fn watch_nodes(&mut self, element: usize, nodes: &[i32], first: usize) {
        for (k, &n) in nodes.iter().enumerate() {
            if n < 0 {
                continue;
            }
            if let Some(p) = self.idx.iter().position(|&m| m == n) {
                let (port, bit) = self.core.pin_index(self.pins[p]).unwrap();
                self.watchers.push((element, first + k, port, bit));
                if self.core.port_log().is_none() {
                    *self.core.port_log() = Some(Vec::new());
                }
            }
        }
        // E (pino 4 do LCD) por último em cada escrita: dados antes do strobe
        self.watchers.sort_by_key(|w| (w.0, w.1 == 4));
    }

    pub fn take_deliveries(&mut self) -> Vec<(usize, usize, u8)> {
        std::mem::take(&mut self.deliveries)
    }
}

impl Element for Mcu {
    fn name(&self) -> &str {
        &self.name
    }
    fn kind(&self) -> &'static str {
        "MCU"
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
    fn static_matrix(&self) -> bool {
        false
    }
    fn step_limit(&self) -> Option<f64> {
        self.core.step_limit()
    }
    fn stamp(&mut self, ctx: &mut Ctx) {
        let vdd = self.vdd;
        for (&n, o) in self.idx.iter().zip(&self.out) {
            if n < 0 {
                continue;
            }
            let (g, v) = match *o {
                PinOut::Input => continue,
                PinOut::PullUp => (1.0 / R_PULLUP, vdd),
                PinOut::PullDown => (1.0 / R_PULLUP, 0.0),
                PinOut::Digital(b) => (1.0 / R_OUT, if b { vdd } else { 0.0 }),
                PinOut::Analog(f) => (1.0 / R_OUT, f * vdd),
            };
            ctx.g(n, -1, g);
            ctx.i(-1, n, g * v);
        }
    }
    fn accept(&mut self, x: &[f64], mode: Mode, h: f64) {
        let volts: Vec<(&'static str, f64)> = self
            .pins
            .iter()
            .zip(&self.idx)
            .map(|(&p, &n)| (p, if n < 0 { 0.0 } else { x[n as usize] }))
            .collect();
        self.core.set_inputs(&volts);
        if mode == Mode::Tran && h > 0.0 {
            if let Some(log) = self.core.port_log().as_mut() {
                log.clear();
            }
            self.core.run_time(h);
            if let Some(log) = self.core.port_log().clone() {
                for (port, lat, tris) in log {
                    for &(el, pin, p, b) in &self.watchers {
                        if p == port as usize && tris >> b & 1 == 0 {
                            self.deliveries.push((el, pin, lat >> b & 1));
                        }
                    }
                }
            }
        }
        self.out = self.core.pin_outputs();
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
