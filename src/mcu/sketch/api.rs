//! Funções do Arduino (pinos, tempo, Serial, Servo, LCD…) ligadas ao circuito simulado.
use super::compile::Natives;
use super::vm::{Host, Tc, V, Vm, conv, fmt_float, to_text};
use crate::mcu::pic18::PinOut;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc as Rc;

/// Uma placa do modo Arduino.
pub struct BoardDef {
    pub id: &'static str,
    pub name: &'static str,
    /// (nome do pino no componente, número no Arduino)
    pub pins: &'static [(&'static str, i64)],
    /// pinos com ADC
    pub adc: &'static [i64],
    pub dac: &'static [i64],
    pub pwm: &'static [i64],
    pub vdd: f64,
    pub clock: f64,
    pub op_time: f64,
    pub adc_bits: u32,
    pub pwm_freq: f64,
    pub defines: &'static [(&'static str, &'static str)],
}

const COMMON: [(&str, &str); 37] = [
    ("HIGH", "1"),
    ("LOW", "0"),
    ("INPUT", "0"),
    ("OUTPUT", "1"),
    ("INPUT_PULLUP", "2"),
    ("INPUT_PULLDOWN", "3"),
    ("RISING", "4"),
    ("FALLING", "5"),
    ("CHANGE", "6"),
    ("DEC", "10"),
    ("HEX", "16"),
    ("OCT", "8"),
    ("BIN", "2"),
    ("LSBFIRST", "0"),
    ("MSBFIRST", "1"),
    ("PI", "3.14159265358979323846"),
    ("HALF_PI", "1.57079632679489661923"),
    ("TWO_PI", "6.283185307179586476925"),
    ("DEG_TO_RAD", "0.017453292519943295769236907684886"),
    ("RAD_TO_DEG", "57.295779513082320876798154814105"),
    ("EULER", "2.718281828459045235360287471352"),
    ("PROGMEM", ""),
    ("IRAM_ATTR", ""),
    ("ICACHE_RAM_ATTR", ""),
    ("ARDUINO", "10819"),
    ("DEFAULT", "1"),
    ("EXTERNAL", "0"),
    ("INTERNAL", "3"),
    ("AR_DEFAULT", "1"),
    ("NO_KEY", "0"),
    ("SERIAL_8N1", "0"),
    ("UINT8_MAX", "255"),
    ("INT16_MAX", "32767"),
    ("UINT16_MAX", "65535"),
    ("INT32_MAX", "2147483647"),
    ("UINT32_MAX", "4294967295"),
    ("LONG_MAX", "2147483647"),
];

pub static UNO_R4: BoardDef = BoardDef {
    id: "arduino_uno_r4",
    name: "Arduino Uno R4",
    pins: &[
        ("D0", 0),
        ("D1", 1),
        ("D2", 2),
        ("D3", 3),
        ("D4", 4),
        ("D5", 5),
        ("D6", 6),
        ("D7", 7),
        ("D8", 8),
        ("D9", 9),
        ("D10", 10),
        ("D11", 11),
        ("D12", 12),
        ("D13", 13),
        ("A0", 14),
        ("A1", 15),
        ("A2", 16),
        ("A3", 17),
        ("A4", 18),
        ("A5", 19),
    ],
    adc: &[14, 15, 16, 17, 18, 19],
    dac: &[14],
    pwm: &[3, 5, 6, 9, 10, 11],
    vdd: 5.0,
    clock: 48e6,
    op_time: 0.1e-6,
    adc_bits: 10,
    pwm_freq: 490.0,
    defines: &[
        ("ARDUINO_UNOR4_MINIMA", "1"),
        ("ARDUINO_ARCH_RENESAS", "1"),
        ("LED_BUILTIN", "13"),
        ("A0", "14"),
        ("A1", "15"),
        ("A2", "16"),
        ("A3", "17"),
        ("A4", "18"),
        ("A5", "19"),
        ("SDA", "18"),
        ("SCL", "19"),
        ("DAC", "14"),
    ],
};

pub static ESP32: BoardDef = BoardDef {
    id: "esp32_devkit",
    name: "ESP32 DevKit",
    pins: &[
        ("GPIO0", 0),
        ("GPIO1", 1),
        ("GPIO2", 2),
        ("GPIO3", 3),
        ("GPIO4", 4),
        ("GPIO5", 5),
        ("GPIO12", 12),
        ("GPIO13", 13),
        ("GPIO14", 14),
        ("GPIO15", 15),
        ("GPIO16", 16),
        ("GPIO17", 17),
        ("GPIO18", 18),
        ("GPIO19", 19),
        ("GPIO21", 21),
        ("GPIO22", 22),
        ("GPIO23", 23),
        ("GPIO25", 25),
        ("GPIO26", 26),
        ("GPIO27", 27),
        ("GPIO32", 32),
        ("GPIO33", 33),
        ("GPIO34", 34),
        ("GPIO35", 35),
        ("GPIO36", 36),
        ("GPIO39", 39),
    ],
    adc: &[0, 2, 4, 12, 13, 14, 15, 25, 26, 27, 32, 33, 34, 35, 36, 39],
    dac: &[25, 26],
    pwm: &[
        0, 2, 4, 5, 12, 13, 14, 15, 16, 17, 18, 19, 21, 22, 23, 25, 26, 27, 32, 33,
    ],
    vdd: 3.3,
    clock: 240e6,
    op_time: 0.02e-6,
    adc_bits: 12,
    pwm_freq: 1000.0,
    defines: &[
        ("ESP32", "1"),
        ("ARDUINO_ARCH_ESP32", "1"),
        ("LED_BUILTIN", "2"),
        ("A0", "36"),
        ("A3", "39"),
        ("A4", "32"),
        ("A5", "33"),
        ("A6", "34"),
        ("A7", "35"),
        ("A10", "4"),
        ("A11", "0"),
        ("A12", "2"),
        ("A13", "15"),
        ("A14", "13"),
        ("A15", "12"),
        ("A16", "14"),
        ("A17", "27"),
        ("A18", "25"),
        ("A19", "26"),
        ("DAC1", "25"),
        ("DAC2", "26"),
        ("SDA", "21"),
        ("SCL", "22"),
        ("TX", "1"),
        ("RX", "3"),
    ],
};

pub fn board(id: &str) -> Option<&'static BoardDef> {
    match id {
        "arduino_uno_r4" => Some(&UNO_R4),
        "esp32_devkit" => Some(&ESP32),
        _ => None,
    }
}

pub fn defines(b: &BoardDef) -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<_> = COMMON.to_vec();
    v.extend_from_slice(b.defines);
    v
}

/// Nomes das funções nativas (o número é a posição).
const NATIVES: &[&str] = &[
    "pinMode",
    "digitalWrite",
    "digitalRead",
    "analogRead",
    "analogWrite",
    "analogReadResolution",
    "analogWriteResolution",
    "analogReference",
    "analogReadMilliVolts",
    "analogSetAttenuation",
    "delay",
    "delayMicroseconds",
    "millis",
    "micros",
    "yield",
    "tone",
    "noTone",
    "shiftOut",
    "shiftIn",
    "pulseIn",
    "attachInterrupt",
    "detachInterrupt",
    "digitalPinToInterrupt",
    "interrupts",
    "noInterrupts",
    "random",
    "randomSeed",
    "map",
    "constrain",
    "min",
    "max",
    "abs",
    "fabs",
    "sq",
    "sqrt",
    "pow",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "exp",
    "log",
    "log10",
    "floor",
    "ceil",
    "round",
    "fmod",
    "isnan",
    "isinf",
    "radians",
    "degrees",
    "bit",
    "bitRead",
    "lowByte",
    "highByte",
    "isDigit",
    "isAlpha",
    "isAlphaNumeric",
    "isSpace",
    "isUpperCase",
    "isLowerCase",
    "toupper",
    "tolower",
    "sprintf",
    "snprintf",
    "dtostrf",
    "itoa",
    "strlen",
    "strcmp",
    "strcpy",
    "strcat",
    "atoi",
    "atof",
    "ledcSetup",
    "ledcAttachPin",
    "ledcAttach",
    "ledcWrite",
    "ledcDetachPin",
    "ledcDetach",
    "ledcWriteTone",
    "dacWrite",
    "touchRead",
    "String",
    "Serial.begin",
    "Serial.end",
    "Serial.print",
    "Serial.println",
    "Serial.write",
    "Serial.printf",
    "Serial.available",
    "Serial.read",
    "Serial.peek",
    "Serial.flush",
    "Serial.parseInt",
    "Serial.parseFloat",
    "Serial.readString",
    "Serial.readStringUntil",
    "Serial.setTimeout",
    "Serial.availableForWrite",
    "Servo.new",
    "Servo.attach",
    "Servo.detach",
    "Servo.write",
    "Servo.writeMicroseconds",
    "Servo.read",
    "Servo.readMicroseconds",
    "Servo.attached",
    "Servo.setPeriodHertz",
    "ArduinoLEDMatrix.new",
    "ArduinoLEDMatrix.begin",
    "ArduinoLEDMatrix.end",
    "ArduinoLEDMatrix.loadFrame",
    "ArduinoLEDMatrix.renderBitmap",
    "ArduinoLEDMatrix.clear",
    "LiquidCrystal.new",
    "LiquidCrystal.begin",
    "LiquidCrystal.clear",
    "LiquidCrystal.home",
    "LiquidCrystal.setCursor",
    "LiquidCrystal.print",
    "LiquidCrystal.write",
    "LiquidCrystal.cursor",
    "LiquidCrystal.noCursor",
    "LiquidCrystal.blink",
    "LiquidCrystal.noBlink",
    "LiquidCrystal.display",
    "LiquidCrystal.noDisplay",
    "LiquidCrystal.scrollDisplayLeft",
    "LiquidCrystal.scrollDisplayRight",
    "LiquidCrystal.leftToRight",
    "LiquidCrystal.rightToLeft",
    "LiquidCrystal.autoscroll",
    "LiquidCrystal.noAutoscroll",
    "LiquidCrystal.createChar",
    "String.length",
    "String.charAt",
    "String.substring",
    "String.indexOf",
    "String.lastIndexOf",
    "String.toInt",
    "String.toFloat",
    "String.toDouble",
    "String.c_str",
    "String.equals",
    "String.equalsIgnoreCase",
    "String.startsWith",
    "String.endsWith",
    "String.compareTo",
    "String.trim",
    "String.toUpperCase",
    "String.toLowerCase",
    "String.replace",
    "String.concat",
    "String.remove",
    "String.setCharAt",
    "String.isEmpty",
];

/// Objetos pré-declarados.
const SERIALS: [(&str, u32); 4] = [
    ("Serial", 0),
    ("Serial1", 1),
    ("Serial2", 2),
    ("SerialUSB", 3),
];

#[derive(Default, Clone)]
pub struct Pin {
    /// 0 entrada, 1 saída, 2 pull-up, 3 pull-down
    pub mode: u8,
    pub out: bool,
    /// (fração, período em s)
    pub pwm: Option<(f64, f64)>,
    pub dac: Option<f64>,
    pub servo_us: Option<f64>,
    /// (período, até quando)
    pub tone: Option<(f64, f64)>,
}

pub enum Obj {
    Serial,
    Servo {
        pin: Option<usize>,
        min: f64,
        max: f64,
        us: f64,
    },
    Lcd(Lcd),
    Matrix,
}

pub struct Lcd {
    rs: usize,
    rw: Option<usize>,
    en: usize,
    data: Vec<usize>,
    display: u8,
    entry: u8,
    rows: i64,
}

pub struct Board {
    pub def: &'static BoardDef,
    pub pins: Vec<Pin>,
    pub volts: Vec<f64>,
    prev_in: Vec<bool>,
    irq: Vec<Option<(u32, i64)>>,
    pub uart_out: Vec<u8>,
    pub uart_in: VecDeque<u8>,
    pub objects: Vec<Obj>,
    rng: u64,
    adc_bits: u32,
    pwm_bits: u32,
    pub port_log: Option<Vec<(u8, u8, u8)>>,
    /// canais LEDC do ESP32: canal → (frequência, bits)
    ledc: HashMap<i64, (f64, u32)>,
    ledc_pins: HashMap<usize, i64>,
    /// matriz de 12×8 LEDs do Uno R4 WiFi: 96 bits, linha a linha
    pub led_matrix: [u32; 3],
}

impl Board {
    pub fn new(def: &'static BoardDef) -> Board {
        let n = def.pins.len();
        Board {
            def,
            pins: vec![Pin::default(); n],
            volts: vec![0.0; n],
            prev_in: vec![false; n],
            irq: vec![None; n],
            uart_out: Vec::new(),
            uart_in: VecDeque::new(),
            objects: SERIALS.iter().map(|_| Obj::Serial).collect(),
            rng: 0x2545_F491_4F6C_DD1D,
            adc_bits: def.adc_bits,
            pwm_bits: 8,
            port_log: None,
            ledc: HashMap::new(),
            ledc_pins: HashMap::new(),
            led_matrix: [0; 3],
        }
    }

    pub fn pin_names(&self) -> Vec<&'static str> {
        self.def.pins.iter().map(|p| p.0).collect()
    }

    fn idx(&self, num: i64) -> Result<usize, String> {
        self.def
            .pins
            .iter()
            .position(|p| p.1 == num)
            .ok_or_else(|| format!("o pino {num} não existe na {}", self.def.name))
    }

    fn level_in(&self, k: usize) -> bool {
        let p = &self.pins[k];
        if p.mode == 1
            && p.pwm.is_none()
            && p.servo_us.is_none()
            && p.tone.is_none()
            && p.dac.is_none()
        {
            return p.out;
        }
        self.volts[k] > self.def.vdd * 0.5
    }

    fn log(&mut self, k: usize) {
        if self.port_log.is_none() {
            return;
        }
        let port = k / 8;
        let mut lat = 0u8;
        let mut tris = 0xFFu8;
        for b in 0..8 {
            if let Some(p) = self.pins.get(port * 8 + b) {
                if p.out {
                    lat |= 1 << b;
                }
                if p.mode == 1 {
                    tris &= !(1 << b);
                }
            }
        }
        if let Some(l) = self.port_log.as_mut() {
            l.push((port as u8, lat, tris));
        }
    }

    fn write(&mut self, k: usize, level: bool) {
        let p = &mut self.pins[k];
        p.pwm = None;
        p.tone = None;
        p.dac = None;
        p.servo_us = None;
        if p.mode != 1 {
            // no Arduino, digitalWrite numa entrada liga/desliga o pull-up
            p.mode = if level { 2 } else { 0 };
        }
        p.out = level;
        self.log(k);
    }

    fn set_output(&mut self, k: usize) {
        if self.pins[k].mode != 1 {
            self.pins[k].mode = 1;
            self.log(k);
        }
    }

    /// Novas tensões nos pinos: atualiza leituras e interrupções.
    pub fn set_inputs(&mut self, vm: &mut Vm, volts: &[(&'static str, f64)]) {
        for (name, v) in volts {
            if let Some(k) = self.def.pins.iter().position(|p| p.0 == *name) {
                self.volts[k] = *v;
            }
        }
        for k in 0..self.pins.len() {
            let now = self.level_in(k);
            let before = self.prev_in[k];
            self.prev_in[k] = now;
            if let Some((f, mode)) = self.irq[k] {
                let fire = match mode {
                    4 => now && !before,
                    5 => !now && before,
                    6 => now != before,
                    1 => now,
                    0 => !now,
                    _ => false,
                };
                if fire && !vm.pending_isr.contains(&f) {
                    vm.pending_isr.push(f);
                }
            }
        }
    }

    pub fn pin_outputs(&self, t: f64) -> Vec<PinOut> {
        self.pins
            .iter()
            .map(|p| {
                if let Some(d) = p.dac {
                    return PinOut::Analog(d);
                }
                if let Some(us) = p.servo_us {
                    return PinOut::Digital((t % 0.02) < us * 1e-6);
                }
                if let Some((period, until)) = p.tone {
                    if t < until {
                        return PinOut::Digital((t % period) < period / 2.0);
                    }
                    return PinOut::Digital(false);
                }
                if let Some((duty, period)) = p.pwm {
                    if period < 1.0 / 5000.0 {
                        return PinOut::Analog(duty);
                    }
                    return PinOut::Digital((t % period) < duty * period);
                }
                match p.mode {
                    1 => PinOut::Digital(p.out),
                    2 => PinOut::PullUp,
                    3 => PinOut::PullDown,
                    _ => PinOut::Input,
                }
            })
            .collect()
    }

    pub fn step_limit(&self) -> Option<f64> {
        let mut lim: Option<f64> = None;
        let mut take = |h: f64| lim = Some(lim.map_or(h, |l: f64| l.min(h)));
        for p in &self.pins {
            if p.servo_us.is_some() {
                take(20e-6);
            }
            if let Some((period, _)) = p.tone {
                take((period / 16.0).max(5e-6));
            }
            if let Some((d, period)) = p.pwm
                && period >= 1.0 / 5000.0
                && d > 0.0
                && d < 1.0
            {
                take((period / 64.0).max(10e-6));
            }
        }
        lim
    }

    fn pwm_write(&mut self, k: usize, frac: f64, freq: f64) {
        let p = &mut self.pins[k];
        p.mode = 1;
        p.tone = None;
        p.servo_us = None;
        p.dac = None;
        if frac <= 0.0 || frac >= 1.0 {
            p.pwm = None;
            p.out = frac >= 1.0;
        } else {
            p.pwm = Some((frac, 1.0 / freq.max(1.0)));
            p.out = true;
        }
        self.log(k);
    }

    fn rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    fn serial_text(&mut self, s: &str) {
        self.uart_out.extend_from_slice(s.as_bytes());
    }

    // ------------------------------------------------------------ LCD (HD44780)
    fn lcd_pulse(&mut self, en: usize) {
        self.write(en, true);
        self.write(en, false);
    }

    fn lcd_send(&mut self, obj: usize, value: u8, rs: bool) {
        let (rs_pin, rw, en, data) = match &self.objects[obj] {
            Obj::Lcd(l) => (l.rs, l.rw, l.en, l.data.clone()),
            _ => return,
        };
        self.write(rs_pin, rs);
        if let Some(rw) = rw {
            self.write(rw, false);
        }
        if data.len() == 8 {
            for (b, &p) in data.iter().enumerate() {
                self.write(p, value >> b & 1 != 0);
            }
            self.lcd_pulse(en);
        } else {
            for nib in [value >> 4, value & 15] {
                for (b, &p) in data.iter().enumerate() {
                    self.write(p, nib >> b & 1 != 0);
                }
                self.lcd_pulse(en);
            }
        }
    }

    fn lcd_nibble(&mut self, obj: usize, nib: u8) {
        let (en, data) = match &self.objects[obj] {
            Obj::Lcd(l) => (l.en, l.data.clone()),
            _ => return,
        };
        for (b, &p) in data.iter().enumerate() {
            self.write(p, nib >> b & 1 != 0);
        }
        self.lcd_pulse(en);
    }

    fn lcd_mut(&mut self, obj: usize) -> Option<&mut Lcd> {
        match self.objects.get_mut(obj) {
            Some(Obj::Lcd(l)) => Some(l),
            _ => None,
        }
    }
}

impl Natives for Board {
    fn id(&self, name: &str) -> Option<u16> {
        NATIVES
            .iter()
            .position(|n| *n == name)
            .map(|k| k as u16)
            .or_else(|| {
                // Serial1, Serial2… usam as funções do Serial
                name.split_once('.').and_then(|(c, m)| {
                    if c.starts_with("Serial") || c == "HardwareSerial" || c == "Stream" {
                        NATIVES
                            .iter()
                            .position(|n| *n == format!("Serial.{m}"))
                            .map(|k| k as u16)
                    } else {
                        None
                    }
                })
            })
    }
    fn builtin_object(&self, name: &str) -> Option<(&'static str, u32)> {
        SERIALS
            .iter()
            .find(|s| s.0 == name)
            .map(|s| ("Serial", s.1))
    }
    fn new_object(&mut self, class: &str) -> u32 {
        let o = match class {
            "Servo" => Obj::Servo {
                pin: None,
                min: 544.0,
                max: 2400.0,
                us: 1500.0,
            },
            "LiquidCrystal" => Obj::Lcd(Lcd {
                rs: 0,
                rw: None,
                en: 0,
                data: vec![],
                display: 0x0C,
                entry: 0x06,
                rows: 2,
            }),
            "ArduinoLEDMatrix" => Obj::Matrix,
            _ => Obj::Serial,
        };
        self.objects.push(o);
        self.objects.len() as u32 - 1
    }
}

fn arg(a: &[V], k: usize) -> V {
    a.get(k).cloned().unwrap_or(V::I(0))
}

fn ok_i(v: i64) -> Result<V, String> {
    Ok(V::I(v))
}

fn obj_of(a: &[V]) -> usize {
    match a.first() {
        Some(V::O(k)) => *k as usize,
        _ => usize::MAX,
    }
}

fn s(v: impl Into<String>) -> V {
    V::S(Rc::from(v.into()))
}

/// printf simplificado: %d %i %u %ld %lu %x %X %o %c %s %f %e %g %%, com largura, precisão e 0/-.
pub fn printf(vm: &Vm, fmt: &str, args: &[V]) -> String {
    let mut out = String::new();
    let mut it = fmt.chars().peekable();
    let mut k = 0;
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut flags = String::new();
        while let Some(&f) = it.peek() {
            if "-+0 #".contains(f) {
                flags.push(f);
                it.next();
            } else {
                break;
            }
        }
        let mut width = String::new();
        while let Some(&d) = it.peek() {
            if d.is_ascii_digit() {
                width.push(d);
                it.next();
            } else {
                break;
            }
        }
        let mut prec: Option<usize> = None;
        if it.peek() == Some(&'.') {
            it.next();
            let mut p = String::new();
            while let Some(&d) = it.peek() {
                if d.is_ascii_digit() {
                    p.push(d);
                    it.next();
                } else {
                    break;
                }
            }
            prec = Some(p.parse().unwrap_or(0));
        }
        while matches!(it.peek(), Some('l' | 'h' | 'z')) {
            it.next();
        }
        let Some(spec) = it.next() else { break };
        if spec == '%' {
            out.push('%');
            continue;
        }
        let a = arg(args, k);
        k += 1;
        let body = match spec {
            'd' | 'i' => a.int().to_string(),
            'u' => (a.int() as u32).to_string(),
            'x' => format!("{:x}", a.int() as u32),
            'X' => format!("{:X}", a.int() as u32),
            'o' => format!("{:o}", a.int() as u32),
            'c' => char::from_u32(a.int() as u8 as u32)
                .unwrap_or('?')
                .to_string(),
            's' => vm.text_of(&a),
            'f' | 'F' => fmt_float(a.float(), prec.unwrap_or(6)),
            'e' | 'E' => format!("{:.*e}", prec.unwrap_or(6), a.float()),
            'g' | 'G' => {
                let v = a.float();
                let t = format!("{v}");
                t
            }
            _ => String::new(),
        };
        let w: usize = width.parse().unwrap_or(0);
        let body =
            if flags.contains('+') && matches!(spec, 'd' | 'i' | 'f') && !body.starts_with('-') {
                format!("+{body}")
            } else {
                body
            };
        if body.len() < w {
            let pad = w - body.len();
            if flags.contains('-') {
                out.push_str(&body);
                out.push_str(&" ".repeat(pad));
            } else if flags.contains('0') && !matches!(spec, 's' | 'c') {
                let (sign, digits) = if let Some(d) = body.strip_prefix('-') {
                    ("-", d)
                } else {
                    ("", body.as_str())
                };
                out.push_str(sign);
                out.push_str(&"0".repeat(pad));
                out.push_str(digits);
            } else {
                out.push_str(&" ".repeat(pad));
                out.push_str(&body);
            }
        } else {
            out.push_str(&body);
        }
    }
    out
}

/// Texto de print(): números com base ou casas decimais.
fn print_text(vm: &Vm, v: &V, fmt: Option<&V>) -> String {
    match (v, fmt) {
        (V::F(f), Some(d)) => fmt_float(*f, d.int().clamp(0, 12) as usize),
        (V::I(i), Some(b)) | (V::C(i), Some(b)) => {
            let base = b.int();
            let u = *i as u32;
            match base {
                16 => format!("{u:X}"),
                2 => format!("{u:b}"),
                8 => format!("{u:o}"),
                _ => i.to_string(),
            }
        }
        (V::A(_), _) => vm.text_of(v),
        _ => to_text(v),
    }
}

impl Host for Board {
    fn native(&mut self, vm: &mut Vm, id: u16, a: Vec<V>) -> Result<V, String> {
        let name = NATIVES.get(id as usize).copied().unwrap_or("");
        let t = vm.t;
        let f0 = || arg(&a, 0).float();
        match name {
            "pinMode" => {
                let k = self.idx(arg(&a, 0).int())?;
                let m = arg(&a, 1).int();
                let p = &mut self.pins[k];
                p.mode = match m {
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 0,
                };
                p.pwm = None;
                p.servo_us = None;
                p.tone = None;
                p.dac = None;
                if m == 2 {
                    p.out = true;
                }
                self.log(k);
                ok_i(0)
            }
            "digitalWrite" => {
                let k = self.idx(arg(&a, 0).int())?;
                self.write(k, arg(&a, 1).truthy());
                vm.t += 1e-6;
                ok_i(0)
            }
            "digitalRead" => {
                let k = self.idx(arg(&a, 0).int())?;
                ok_i(self.level_in(k) as i64)
            }
            "analogRead" => {
                let num = arg(&a, 0).int();
                // analogRead(0) no Uno quer dizer A0
                let num = if self.def.id == "arduino_uno_r4" && (0..=5).contains(&num) {
                    num + 14
                } else {
                    num
                };
                if !self.def.adc.contains(&num) {
                    return Err(format!(
                        "o pino {num} não tem entrada analógica na {}",
                        self.def.name
                    ));
                }
                let k = self.idx(num)?;
                // como o conversor real: V·2ⁿ/Vref, truncado, no máximo 2ⁿ−1
                let steps = (1u64 << self.adc_bits) as f64;
                vm.t += 10e-6;
                ok_i(
                    ((self.volts[k] / self.def.vdd).max(0.0) * steps)
                        .floor()
                        .min(steps - 1.0) as i64,
                )
            }
            "analogReadMilliVolts" => {
                let k = self.idx(arg(&a, 0).int())?;
                ok_i((self.volts[k].clamp(0.0, self.def.vdd) * 1000.0) as i64)
            }
            "analogWrite" => {
                let num = arg(&a, 0).int();
                let k = self.idx(num)?;
                let full = ((1u64 << self.pwm_bits) - 1) as f64;
                let v = arg(&a, 1).int();
                if self.def.dac.contains(&num) && self.def.id == "arduino_uno_r4" {
                    self.pins[k].mode = 1;
                    self.pins[k].dac = Some((v as f64 / full).clamp(0.0, 1.0));
                    return ok_i(0);
                }
                let freq = self.def.pwm_freq;
                self.pwm_write(k, v as f64 / full, freq);
                ok_i(0)
            }
            "analogReadResolution" => {
                self.adc_bits = arg(&a, 0).int().clamp(8, 16) as u32;
                ok_i(0)
            }
            "analogWriteResolution" => {
                self.pwm_bits = arg(&a, 0).int().clamp(1, 16) as u32;
                ok_i(0)
            }
            "analogReference" | "analogSetAttenuation" | "yield" => ok_i(0),
            "delay" => {
                vm.wake = t + arg(&a, 0).float().max(0.0) / 1e3;
                ok_i(0)
            }
            "delayMicroseconds" => {
                vm.wake = t + arg(&a, 0).float().max(0.0) / 1e6;
                ok_i(0)
            }
            "millis" => ok_i((t * 1e3) as u64 as u32 as i64),
            "micros" => ok_i((t * 1e6) as u64 as u32 as i64),
            "tone" => {
                let k = self.idx(arg(&a, 0).int())?;
                let freq = arg(&a, 1).float().max(1.0);
                let until = if a.len() > 2 {
                    t + arg(&a, 2).float() / 1e3
                } else {
                    f64::INFINITY
                };
                let p = &mut self.pins[k];
                p.mode = 1;
                p.pwm = None;
                p.tone = Some((1.0 / freq, until));
                ok_i(0)
            }
            "noTone" => {
                let k = self.idx(arg(&a, 0).int())?;
                self.pins[k].tone = None;
                self.pins[k].out = false;
                ok_i(0)
            }
            "shiftOut" => {
                let dp = self.idx(arg(&a, 0).int())?;
                let cp = self.idx(arg(&a, 1).int())?;
                let msb = arg(&a, 2).int() == 1;
                let v = arg(&a, 3).int();
                for i in 0..8 {
                    let b = if msb { 7 - i } else { i };
                    self.write(dp, v >> b & 1 != 0);
                    self.write(cp, true);
                    self.write(cp, false);
                }
                ok_i(0)
            }
            "shiftIn" => ok_i(0),
            "pulseIn" => Err("pulseIn() ainda não é simulado no modo Arduino".into()),
            "attachInterrupt" => {
                let k = self.idx(arg(&a, 0).int())?;
                let V::Fn(f) = arg(&a, 1) else {
                    return Err("attachInterrupt precisa do nome de uma função".into());
                };
                self.irq[k] = Some((f, arg(&a, 2).int()));
                self.prev_in[k] = self.level_in(k);
                ok_i(0)
            }
            "detachInterrupt" => {
                let k = self.idx(arg(&a, 0).int())?;
                self.irq[k] = None;
                ok_i(0)
            }
            "digitalPinToInterrupt" => ok_i(arg(&a, 0).int()),
            "interrupts" => {
                vm.irq_enabled = true;
                ok_i(0)
            }
            "noInterrupts" => {
                vm.irq_enabled = false;
                ok_i(0)
            }
            "random" => {
                let (lo, hi) = if a.len() >= 2 {
                    (arg(&a, 0).int(), arg(&a, 1).int())
                } else {
                    (0, arg(&a, 0).int())
                };
                if hi <= lo {
                    return ok_i(lo);
                }
                let r = self.rand() % (hi - lo) as u64;
                ok_i(lo + r as i64)
            }
            "randomSeed" => {
                self.rng = (arg(&a, 0).int() as u64) | 1;
                ok_i(0)
            }
            "map" => {
                let (x, il, ih, ol, oh) =
                    (arg(&a, 0), arg(&a, 1), arg(&a, 2), arg(&a, 3), arg(&a, 4));
                if [&x, &il, &ih, &ol, &oh]
                    .iter()
                    .any(|v| matches!(v, V::F(_)))
                {
                    let (x, il, ih, ol, oh) =
                        (x.float(), il.float(), ih.float(), ol.float(), oh.float());
                    return Ok(V::F((x - il) * (oh - ol) / (ih - il) + ol));
                }
                let (x, il, ih, ol, oh) = (x.int(), il.int(), ih.int(), ol.int(), oh.int());
                if ih == il {
                    return ok_i(ol);
                }
                ok_i((x - il) * (oh - ol) / (ih - il) + ol)
            }
            "constrain" => {
                let (x, lo, hi) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
                if x.float() < lo.float() {
                    Ok(lo)
                } else if x.float() > hi.float() {
                    Ok(hi)
                } else {
                    Ok(x)
                }
            }
            "min" | "max" => {
                let (x, y) = (arg(&a, 0), arg(&a, 1));
                let pick_x = if name == "min" {
                    x.float() <= y.float()
                } else {
                    x.float() >= y.float()
                };
                Ok(if pick_x { x } else { y })
            }
            "abs" => Ok(match arg(&a, 0) {
                V::F(f) => V::F(f.abs()),
                o => V::I(o.int().abs()),
            }),
            "fabs" => Ok(V::F(f0().abs())),
            "sq" => Ok(match arg(&a, 0) {
                V::F(f) => V::F(f * f),
                o => V::I(o.int() * o.int()),
            }),
            "sqrt" => Ok(V::F(f0().sqrt())),
            "pow" => Ok(V::F(f0().powf(arg(&a, 1).float()))),
            "sin" => Ok(V::F(f0().sin())),
            "cos" => Ok(V::F(f0().cos())),
            "tan" => Ok(V::F(f0().tan())),
            "asin" => Ok(V::F(f0().asin())),
            "acos" => Ok(V::F(f0().acos())),
            "atan" => Ok(V::F(f0().atan())),
            "atan2" => Ok(V::F(f0().atan2(arg(&a, 1).float()))),
            "exp" => Ok(V::F(f0().exp())),
            "log" => Ok(V::F(f0().ln())),
            "log10" => Ok(V::F(f0().log10())),
            "floor" => Ok(V::F(f0().floor())),
            "ceil" => Ok(V::F(f0().ceil())),
            "round" => ok_i(f0().round() as i64),
            "fmod" => Ok(V::F(f0() % arg(&a, 1).float())),
            "isnan" => ok_i(f0().is_nan() as i64),
            "isinf" => ok_i(f0().is_infinite() as i64),
            "radians" => Ok(V::F(f0().to_radians())),
            "degrees" => Ok(V::F(f0().to_degrees())),
            "bit" => ok_i(1i64 << (arg(&a, 0).int() & 63)),
            "bitRead" => ok_i(arg(&a, 0).int() >> (arg(&a, 1).int() & 63) & 1),
            "lowByte" => ok_i(arg(&a, 0).int() & 0xFF),
            "highByte" => ok_i(arg(&a, 0).int() >> 8 & 0xFF),
            "isDigit" | "isAlpha" | "isAlphaNumeric" | "isSpace" | "isUpperCase"
            | "isLowerCase" => {
                let c = char::from_u32(arg(&a, 0).int() as u32).unwrap_or('\0');
                ok_i(match name {
                    "isDigit" => c.is_ascii_digit(),
                    "isAlpha" => c.is_ascii_alphabetic(),
                    "isAlphaNumeric" => c.is_ascii_alphanumeric(),
                    "isSpace" => c.is_ascii_whitespace(),
                    "isUpperCase" => c.is_ascii_uppercase(),
                    _ => c.is_ascii_lowercase(),
                } as i64)
            }
            "toupper" => Ok(V::C((arg(&a, 0).int() as u8).to_ascii_uppercase() as i64)),
            "tolower" => Ok(V::C((arg(&a, 0).int() as u8).to_ascii_lowercase() as i64)),
            "sprintf" | "snprintf" => {
                let (fmt_at, limit) = if name == "snprintf" {
                    (2, Some(arg(&a, 1).int().max(0) as usize))
                } else {
                    (1, None)
                };
                let fmt = vm.text_of(&arg(&a, fmt_at));
                let mut text = printf(vm, &fmt, &a[(fmt_at + 1).min(a.len())..]);
                let n = text.len() as i64;
                if let Some(l) = limit {
                    text.truncate(l.saturating_sub(1));
                }
                vm.write_text(&arg(&a, 0), &text);
                ok_i(n)
            }
            "dtostrf" => {
                let w = arg(&a, 1).int();
                let p = arg(&a, 2).int().clamp(0, 12) as usize;
                let body = fmt_float(f0(), p);
                let text = if (body.len() as i64) < w.abs() {
                    let pad = " ".repeat((w.unsigned_abs() as usize) - body.len());
                    if w < 0 {
                        format!("{body}{pad}")
                    } else {
                        format!("{pad}{body}")
                    }
                } else {
                    body
                };
                vm.write_text(&arg(&a, 3), &text);
                Ok(arg(&a, 3))
            }
            "itoa" => {
                let base = arg(&a, 2).int();
                let v = arg(&a, 0).int();
                let text = match base {
                    16 => format!("{:x}", v as u32),
                    2 => format!("{:b}", v as u32),
                    8 => format!("{:o}", v as u32),
                    _ => v.to_string(),
                };
                vm.write_text(&arg(&a, 1), &text);
                Ok(arg(&a, 1))
            }
            "strlen" => ok_i(vm.text_of(&arg(&a, 0)).len() as i64),
            "strcmp" => {
                let (x, y) = (vm.text_of(&arg(&a, 0)), vm.text_of(&arg(&a, 1)));
                ok_i(match x.cmp(&y) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    _ => 1,
                })
            }
            "strcpy" => {
                let text = vm.text_of(&arg(&a, 1));
                vm.write_text(&arg(&a, 0), &text);
                Ok(arg(&a, 0))
            }
            "strcat" => {
                let text = vm.text_of(&arg(&a, 0)) + &vm.text_of(&arg(&a, 1));
                vm.write_text(&arg(&a, 0), &text);
                Ok(arg(&a, 0))
            }
            "atoi" => ok_i(parse_int_prefix(&vm.text_of(&arg(&a, 0)))),
            "atof" => Ok(V::F(parse_float_prefix(&vm.text_of(&arg(&a, 0))))),
            "ledcSetup" => {
                let ch = arg(&a, 0).int();
                let freq = arg(&a, 1).float();
                let bits = arg(&a, 2).int().clamp(1, 20) as u32;
                self.ledc.insert(ch, (freq, bits));
                Ok(V::F(freq))
            }
            "ledcAttachPin" => {
                let k = self.idx(arg(&a, 0).int())?;
                self.ledc_pins.insert(k, arg(&a, 1).int());
                self.set_output(k);
                ok_i(0)
            }
            "ledcAttach" => {
                // API nova (núcleo 3.x): ledcAttach(pino, freq, bits); o canal é o próprio pino
                let pin = arg(&a, 0).int();
                let k = self.idx(pin)?;
                let ch = 1000 + pin;
                self.ledc.insert(
                    ch,
                    (arg(&a, 1).float(), arg(&a, 2).int().clamp(1, 20) as u32),
                );
                self.ledc_pins.insert(k, ch);
                self.set_output(k);
                ok_i(1)
            }
            "ledcWrite" | "ledcWriteTone" => {
                let x = arg(&a, 0).int();
                // ledcWrite(canal, duty) no núcleo 2.x; ledcWrite(pino, duty) no 3.x
                let ch = if self.ledc.contains_key(&x) {
                    x
                } else {
                    1000 + x
                };
                let pins: Vec<usize> = self
                    .ledc_pins
                    .iter()
                    .filter(|(_, c)| **c == ch)
                    .map(|(k, _)| *k)
                    .collect();
                let (freq, bits) = self.ledc.get(&ch).copied().unwrap_or((5000.0, 8));
                for k in pins {
                    if name == "ledcWriteTone" {
                        let f = arg(&a, 1).float();
                        let p = &mut self.pins[k];
                        p.pwm = None;
                        p.tone = if f > 0.0 {
                            Some((1.0 / f, f64::INFINITY))
                        } else {
                            None
                        };
                    } else {
                        let full = ((1u64 << bits) - 1) as f64;
                        self.pwm_write(k, arg(&a, 1).float() / full, freq);
                    }
                }
                ok_i(0)
            }
            "ledcDetachPin" | "ledcDetach" => {
                let k = self.idx(arg(&a, 0).int())?;
                self.ledc_pins.remove(&k);
                self.pins[k].pwm = None;
                ok_i(0)
            }
            "dacWrite" => {
                let num = arg(&a, 0).int();
                if !self.def.dac.contains(&num) {
                    return Err(format!("o pino {num} não tem DAC"));
                }
                let k = self.idx(num)?;
                self.pins[k].mode = 1;
                self.pins[k].dac = Some((arg(&a, 1).int().clamp(0, 255) as f64) / 255.0);
                ok_i(0)
            }
            "touchRead" => ok_i(60),
            "String" => {
                let v = arg(&a, 0);
                Ok(s(match (&v, a.get(1)) {
                    (V::F(_), None) => print_text(vm, &v, Some(&V::I(2))),
                    (_, Some(f)) => print_text(vm, &v, Some(f)),
                    _ => vm.text_of(&v),
                }))
            }
            // ---------------------------------------------------- Serial
            "Serial.begin" | "Serial.end" | "Serial.flush" | "Serial.setTimeout" => ok_i(0),
            "Serial.print" | "Serial.println" => {
                let mut text = match a.get(1) {
                    Some(v) => print_text(vm, v, a.get(2)),
                    None => String::new(),
                };
                if name == "Serial.println" {
                    text.push_str("\r\n");
                }
                let n = text.len() as i64;
                self.serial_text(&text);
                ok_i(n)
            }
            "Serial.printf" => {
                let fmt = vm.text_of(&arg(&a, 1));
                let text = printf(vm, &fmt, &a[2.min(a.len())..]);
                self.serial_text(&text);
                ok_i(text.len() as i64)
            }
            "Serial.write" => {
                match arg(&a, 1) {
                    V::S(t) => self.serial_text(&t),
                    v @ V::A(_) => {
                        let t = vm.text_of(&v);
                        self.serial_text(&t);
                    }
                    v => self.uart_out.push(v.int() as u8),
                }
                ok_i(1)
            }
            "Serial.available" => ok_i(self.uart_in.len() as i64),
            "Serial.availableForWrite" => ok_i(64),
            "Serial.read" => ok_i(self.uart_in.pop_front().map(|b| b as i64).unwrap_or(-1)),
            "Serial.peek" => ok_i(self.uart_in.front().map(|b| *b as i64).unwrap_or(-1)),
            "Serial.parseInt" | "Serial.parseFloat" => {
                while self
                    .uart_in
                    .front()
                    .is_some_and(|c| !(c.is_ascii_digit() || *c == b'-' || *c == b'.'))
                {
                    self.uart_in.pop_front();
                }
                let mut t = String::new();
                while let Some(&c) = self.uart_in.front() {
                    if c.is_ascii_digit()
                        || (c == b'-' && t.is_empty())
                        || (c == b'.' && name == "Serial.parseFloat")
                    {
                        t.push(c as char);
                        self.uart_in.pop_front();
                    } else {
                        break;
                    }
                }
                if name == "Serial.parseInt" {
                    ok_i(t.parse().unwrap_or(0))
                } else {
                    Ok(V::F(t.parse().unwrap_or(0.0)))
                }
            }
            "Serial.readString" => {
                let t: Vec<u8> = self.uart_in.drain(..).collect();
                Ok(s(String::from_utf8_lossy(&t).to_string()))
            }
            "Serial.readStringUntil" => {
                let stop = arg(&a, 1).int() as u8;
                let mut t = Vec::new();
                while let Some(c) = self.uart_in.pop_front() {
                    if c == stop {
                        break;
                    }
                    t.push(c);
                }
                Ok(s(String::from_utf8_lossy(&t).to_string()))
            }
            // ---------------------------------------------------- Servo
            "Servo.new" | "Servo.setPeriodHertz" => ok_i(0),
            "Servo.attach" => {
                let o = obj_of(&a);
                let k = self.idx(arg(&a, 1).int())?;
                if let Some(Obj::Servo { pin, min, max, us }) = self.objects.get_mut(o) {
                    *pin = Some(k);
                    if a.len() >= 4 {
                        *min = arg(&a, 2).float();
                        *max = arg(&a, 3).float();
                    }
                    let p = &mut self.pins[k];
                    p.mode = 1;
                    p.pwm = None;
                    p.servo_us = Some(*us);
                }
                ok_i(1)
            }
            "Servo.detach" => {
                let o = obj_of(&a);
                if let Some(Obj::Servo { pin, .. }) = self.objects.get_mut(o)
                    && let Some(k) = pin.take()
                {
                    self.pins[k].servo_us = None;
                    self.pins[k].out = false;
                }
                ok_i(0)
            }
            "Servo.write" | "Servo.writeMicroseconds" => {
                let o = obj_of(&a);
                let v = arg(&a, 1).float();
                if let Some(Obj::Servo { pin, min, max, us }) = self.objects.get_mut(o) {
                    *us = if name == "Servo.write" && v < 200.0 {
                        *min + (v.clamp(0.0, 180.0) / 180.0) * (*max - *min)
                    } else {
                        v.clamp(*min, *max)
                    };
                    if let Some(k) = pin {
                        self.pins[*k].servo_us = Some(*us);
                    }
                }
                ok_i(0)
            }
            "Servo.read" | "Servo.readMicroseconds" | "Servo.attached" => {
                let o = obj_of(&a);
                if let Some(Obj::Servo { pin, min, max, us }) = self.objects.get(o) {
                    return ok_i(match name {
                        "Servo.read" => (((us - min) / (max - min)) * 180.0).round() as i64,
                        "Servo.readMicroseconds" => *us as i64,
                        _ => pin.is_some() as i64,
                    });
                }
                ok_i(0)
            }
            // ---------------------------------------------------- matriz de LED do Uno R4 WiFi
            "ArduinoLEDMatrix.new" | "ArduinoLEDMatrix.begin" | "ArduinoLEDMatrix.end" | "ArduinoLEDMatrix.clear" => {
                if self.def.id != "arduino_uno_r4" {
                    return Err(format!("a {} não tem matriz de LED", self.def.name));
                }
                if name != "ArduinoLEDMatrix.new" {
                    self.led_matrix = [0; 3];
                }
                ok_i(1)
            }
            "ArduinoLEDMatrix.loadFrame" => {
                // três uint32: 96 LEDs, linha a linha, o bit mais alto primeiro
                let mut f = [0u32; 3];
                if let V::A(h) = arg(&a, 1) {
                    for (k, v) in vm.arrays[h as usize].data.iter().take(3).enumerate() {
                        f[k] = v.int() as u32;
                    }
                }
                self.led_matrix = f;
                ok_i(0)
            }
            "ArduinoLEDMatrix.renderBitmap" => {
                // bitmap[8][12] de 0/1 (aceita vetor plano ou vetor de linhas)
                let rows = if a.len() > 2 { arg(&a, 2).int().clamp(0, 8) } else { 8 } as usize;
                let cols = if a.len() > 3 { arg(&a, 3).int().clamp(0, 12) } else { 12 } as usize;
                let mut cells = vec![0i64; 96];
                if let V::A(h) = arg(&a, 1) {
                    let data = &vm.arrays[h as usize].data;
                    if data.iter().any(|v| matches!(v, V::A(_))) {
                        for (r, row) in data.iter().take(rows).enumerate() {
                            if let V::A(hr) = row {
                                for (c, v) in vm.arrays[*hr as usize].data.iter().take(cols).enumerate() {
                                    cells[r * 12 + c] = v.int();
                                }
                            }
                        }
                    } else {
                        for r in 0..rows {
                            for c in 0..cols {
                                cells[r * 12 + c] = data.get(r * cols + c).map(|v| v.int()).unwrap_or(0);
                            }
                        }
                    }
                }
                let mut f = [0u32; 3];
                for (k, &on) in cells.iter().enumerate() {
                    if on != 0 {
                        f[k / 32] |= 1 << (31 - k % 32);
                    }
                }
                self.led_matrix = f;
                ok_i(0)
            }
            // ---------------------------------------------------- LCD
            "LiquidCrystal.new" => {
                let o = obj_of(&a);
                let nums: Vec<i64> = a[1..].iter().map(|v| v.int()).collect();
                let idx = |b: &Board, n: i64| b.idx(n);
                let (rs, rw, en, data) = match nums.len() {
                    6 => (nums[0], None, nums[1], nums[2..6].to_vec()),
                    7 => (nums[0], Some(nums[1]), nums[2], nums[3..7].to_vec()),
                    10 => (nums[0], None, nums[1], nums[2..10].to_vec()),
                    11 => (nums[0], Some(nums[1]), nums[2], nums[3..11].to_vec()),
                    n => {
                        return Err(format!(
                            "LiquidCrystal com {n} pinos: use (rs, en, d4, d5, d6, d7)"
                        ));
                    }
                };
                let rs = idx(self, rs)?;
                let en = idx(self, en)?;
                let rw = match rw {
                    Some(r) => Some(idx(self, r)?),
                    None => None,
                };
                let data = data
                    .iter()
                    .map(|&n| idx(self, n))
                    .collect::<Result<Vec<_>, _>>()?;
                for &p in [rs, en].iter().chain(rw.iter()).chain(data.iter()) {
                    self.pins[p].mode = 1;
                }
                if let Some(l) = self.lcd_mut(o) {
                    l.rs = rs;
                    l.rw = rw;
                    l.en = en;
                    l.data = data;
                }
                ok_i(0)
            }
            "LiquidCrystal.begin" => {
                let o = obj_of(&a);
                let rows = arg(&a, 2).int().max(1);
                let eight = match self.lcd_mut(o) {
                    Some(l) => {
                        l.rows = rows;
                        l.data.len() == 8
                    }
                    None => return ok_i(0),
                };
                let lines = if rows > 1 { 0x08 } else { 0 };
                if eight {
                    for _ in 0..3 {
                        self.lcd_send(o, 0x30, false);
                    }
                    self.lcd_send(o, 0x30 | lines, false);
                } else {
                    for _ in 0..3 {
                        self.lcd_nibble(o, 0x03);
                    }
                    self.lcd_nibble(o, 0x02);
                    self.lcd_send(o, 0x20 | lines, false);
                }
                self.lcd_send(o, 0x0C, false);
                self.lcd_send(o, 0x01, false);
                self.lcd_send(o, 0x06, false);
                vm.t += 2e-3;
                ok_i(0)
            }
            "LiquidCrystal.clear" | "LiquidCrystal.home" => {
                let o = obj_of(&a);
                self.lcd_send(o, if name.ends_with("clear") { 0x01 } else { 0x02 }, false);
                vm.t += 1.6e-3;
                ok_i(0)
            }
            "LiquidCrystal.setCursor" => {
                let o = obj_of(&a);
                let col = arg(&a, 1).int().clamp(0, 39) as u8;
                let row = arg(&a, 2).int().clamp(0, 3) as usize;
                let off = [0x00u8, 0x40, 0x14, 0x54][row];
                self.lcd_send(o, 0x80 | (off + col), false);
                ok_i(0)
            }
            "LiquidCrystal.print" | "LiquidCrystal.write" => {
                let o = obj_of(&a);
                let v = arg(&a, 1);
                let text = if name.ends_with("write") && !matches!(v, V::S(_) | V::A(_)) {
                    vec![v.int() as u8]
                } else {
                    print_text(vm, &v, a.get(2)).into_bytes()
                };
                for b in &text {
                    self.lcd_send(o, *b, true);
                }
                vm.t += 40e-6 * text.len() as f64;
                ok_i(text.len() as i64)
            }
            "LiquidCrystal.cursor"
            | "LiquidCrystal.noCursor"
            | "LiquidCrystal.blink"
            | "LiquidCrystal.noBlink"
            | "LiquidCrystal.display"
            | "LiquidCrystal.noDisplay" => {
                let o = obj_of(&a);
                let Some(l) = self.lcd_mut(o) else {
                    return ok_i(0);
                };
                let bit = match name {
                    "LiquidCrystal.cursor" | "LiquidCrystal.noCursor" => 0x02,
                    "LiquidCrystal.blink" | "LiquidCrystal.noBlink" => 0x01,
                    _ => 0x04,
                };
                if name.contains(".no") {
                    l.display &= !bit;
                } else {
                    l.display |= bit;
                }
                let v = 0x08 | l.display;
                self.lcd_send(o, v, false);
                ok_i(0)
            }
            "LiquidCrystal.scrollDisplayLeft" => {
                self.lcd_send(obj_of(&a), 0x18, false);
                ok_i(0)
            }
            "LiquidCrystal.scrollDisplayRight" => {
                self.lcd_send(obj_of(&a), 0x1C, false);
                ok_i(0)
            }
            "LiquidCrystal.leftToRight"
            | "LiquidCrystal.rightToLeft"
            | "LiquidCrystal.autoscroll"
            | "LiquidCrystal.noAutoscroll" => {
                let o = obj_of(&a);
                let Some(l) = self.lcd_mut(o) else {
                    return ok_i(0);
                };
                match name {
                    "LiquidCrystal.leftToRight" => l.entry |= 0x02,
                    "LiquidCrystal.rightToLeft" => l.entry &= !0x02,
                    "LiquidCrystal.autoscroll" => l.entry |= 0x01,
                    _ => l.entry &= !0x01,
                }
                let v = 0x04 | (l.entry & 3);
                self.lcd_send(o, v, false);
                ok_i(0)
            }
            "LiquidCrystal.createChar" => {
                let o = obj_of(&a);
                let loc = (arg(&a, 1).int() & 7) as u8;
                self.lcd_send(o, 0x40 | (loc << 3), false);
                let bytes: Vec<u8> = match arg(&a, 2) {
                    V::A(h) => vm.arrays[h as usize]
                        .data
                        .iter()
                        .take(8)
                        .map(|v| v.int() as u8)
                        .collect(),
                    _ => vec![0; 8],
                };
                for b in bytes {
                    self.lcd_send(o, b, true);
                }
                self.lcd_send(o, 0x80, false);
                ok_i(0)
            }
            // ---------------------------------------------------- String
            _ if name.starts_with("String.") => string_method(vm, &name[7..], &a),
            _ => Err(format!("{name}() ainda não é simulado no modo Arduino")),
        }
    }
}

fn parse_int_prefix(t: &str) -> i64 {
    let t = t.trim_start();
    let end = t
        .char_indices()
        .take_while(|(k, c)| c.is_ascii_digit() || (*k == 0 && (*c == '-' || *c == '+')))
        .count();
    t[..end].parse().unwrap_or(0)
}

fn parse_float_prefix(t: &str) -> f64 {
    let t = t.trim_start();
    let end = t
        .char_indices()
        .take_while(|(k, c)| {
            c.is_ascii_digit() || *c == '.' || (*k == 0 && (*c == '-' || *c == '+'))
        })
        .count();
    t[..end].parse().unwrap_or(0.0)
}

fn string_method(vm: &Vm, m: &str, a: &[V]) -> Result<V, String> {
    let me = vm.text_of(&arg(a, 0));
    let txt = |k: usize| vm.text_of(&arg(a, k));
    let find = |_hay: &str, k: usize| -> String {
        match arg(a, k) {
            V::C(c) => (c as u8 as char).to_string(),
            _ => txt(k),
        }
    };
    Ok(match m {
        "length" => V::I(me.len() as i64),
        "isEmpty" => V::I(me.is_empty() as i64),
        "charAt" => V::C(
            me.as_bytes()
                .get(arg(a, 1).int().max(0) as usize)
                .copied()
                .unwrap_or(0) as i64,
        ),
        "substring" => {
            let from = (arg(a, 1).int().max(0) as usize).min(me.len());
            let to = if a.len() > 2 {
                (arg(a, 2).int().max(0) as usize).min(me.len())
            } else {
                me.len()
            };
            let (x, y) = (from.min(to), from.max(to));
            s(me.get(x..y).unwrap_or(""))
        }
        "indexOf" | "lastIndexOf" => {
            let needle = find(&me, 1);
            let r = if m == "indexOf" {
                let from = if a.len() > 2 {
                    arg(a, 2).int().max(0) as usize
                } else {
                    0
                };
                me.get(from..)
                    .and_then(|h| h.find(&needle))
                    .map(|p| p + from)
            } else {
                me.rfind(&needle)
            };
            V::I(r.map(|p| p as i64).unwrap_or(-1))
        }
        "toInt" => V::I(parse_int_prefix(&me)),
        "toFloat" | "toDouble" => V::F(parse_float_prefix(&me)),
        "c_str" => s(me),
        "equals" => V::I((me == txt(1)) as i64),
        "equalsIgnoreCase" => V::I(me.eq_ignore_ascii_case(&txt(1)) as i64),
        "startsWith" => V::I(me.starts_with(&txt(1)) as i64),
        "endsWith" => V::I(me.ends_with(&txt(1)) as i64),
        "compareTo" => V::I(match me.cmp(&txt(1)) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            _ => 1,
        }),
        "trim" => s(me.trim()),
        "toUpperCase" => s(me.to_uppercase()),
        "toLowerCase" => s(me.to_lowercase()),
        "replace" => s(me.replace(&find(&me, 1), &find(&me, 2))),
        "concat" => s(format!("{me}{}", to_text(&conv(arg(a, 1), Tc::Str)))),
        "remove" => {
            let from = (arg(a, 1).int().max(0) as usize).min(me.len());
            let n = if a.len() > 2 {
                arg(a, 2).int().max(0) as usize
            } else {
                me.len()
            };
            let to = (from + n).min(me.len());
            s(format!("{}{}", &me[..from], &me[to..]))
        }
        "setCharAt" => {
            let k = arg(a, 1).int().max(0) as usize;
            let mut b = me.into_bytes();
            if k < b.len() {
                b[k] = arg(a, 2).int() as u8;
            }
            s(String::from_utf8_lossy(&b).to_string())
        }
        _ => return Err(format!("String.{m}() ainda não é simulado no modo Arduino")),
    })
}
