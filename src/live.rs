//! Simulação interativa em tempo real: o esquema roda enquanto você mexe nas chaves, botões e
//! potenciômetros; fios ganham a cor da tensão, LEDs acendem, instrumentos mostram leituras.
use crate::expr::evaluate;
use crate::library::{ComponentDef, Library};
use crate::netlist::{Netlist, build_netlist, expand_instance, resolve_firmware};
use crate::schematic::Schematic;
use crate::sim::elements::Method;
use crate::sim::mcu::Mcu;
use crate::sim::{Simulator, is_ground, lcd::Lcd};
use crate::symbol::{LiveState, color_from};
use crate::theme;
use crate::units::{format_value, parse_value};
use eframe::egui::Color32;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Passo máximo; fontes variáveis pedem passos menores.
pub const DEFAULT_DT: f64 = 1e-3;
const BUDGET: Duration = Duration::from_millis(22);
/// Amostras guardadas por canal de osciloscópio.
const SCOPE_SAMPLES: usize = 4000;

/// (passo fixo ou None para automático, velocidade relativa ao tempo real)
pub fn sim_settings(settings: &serde_json::Map<String, Value>) -> (Option<f64>, f64) {
    let dt = settings
        .get("dt")
        .map(crate::library::value_text)
        .unwrap_or_else(|| "auto".into());
    let dt = dt.trim().to_lowercase();
    let dt_v = if dt.is_empty() || dt == "auto" {
        None
    } else {
        parse_value(&dt).ok().filter(|v| *v > 0.0)
    };
    let speed = settings
        .get("speed")
        .map(crate::library::value_text)
        .and_then(|s| s.trim().parse::<f64>().ok())
        .unwrap_or(1.0);
    (dt_v, speed.max(1e-6))
}

struct Display {
    ref_: String,
    spec: Value,
    full: f64,
}

/// Janela de osciloscópio: últimos valores dos canais.
pub struct Scope {
    pub channels: Vec<(String, Option<usize>)>,
    pub t: VecDeque<f64>,
    pub data: Vec<VecDeque<f64>>,
    pub open: bool,
    /// tempo visível (s)
    pub window: f64,
}

/// Terminal serial ligado à UART de um microcontrolador.
pub struct Terminal {
    pub element: String,
    pub text: String,
    pub input: String,
    pub open: bool,
}

pub struct Live {
    pub sim: Simulator,
    pub net: Netlist,
    pub dt: f64,
    pub speed: f64,
    pub paused: bool,
    /// fração do tempo real atingida no último quadro
    pub ratio: f64,
    displays: Vec<Display>,
    pub scopes: BTreeMap<String, Scope>,
    pub terminals: BTreeMap<String, Terminal>,
    motor_angles: HashMap<String, f32>,
    vmax: f64,
    pub lives: HashMap<String, LiveState>,
    pub wire_colors: Vec<Option<Color32>>,
    pub net_volts: HashMap<String, f64>,
}

impl Live {
    /// Monta o circuito e começa a simulação. Devolve também avisos para o registro.
    pub fn start(sch: &Schematic, lib: &Library) -> Result<(Live, Vec<(bool, String)>), String> {
        let missing = sch.missing_parts(lib);
        if !missing.is_empty() {
            return Err(format!(
                "Componentes ausentes na biblioteca: {}",
                missing.join(", ")
            ));
        }
        if sch.instances.is_empty() {
            return Err("O esquema está vazio.".into());
        }
        let net = build_netlist(sch, lib)?;
        let mut sim = Simulator::new(net.prims.clone())?;
        let (dt_fixed, speed) = sim_settings(&sch.settings);
        let dt = dt_fixed.unwrap_or_else(|| {
            let mut dt = DEFAULT_DT;
            for el in &sim.elements {
                if let Some(m) = el.max_timestep() {
                    if m > 0.0 {
                        dt = dt.min(m);
                    }
                }
            }
            dt.max(1e-8)
        });
        sim.start_transient(false).map_err(|e| e.0)?;
        let mut msgs: Vec<(bool, String)> = net
            .warnings
            .iter()
            .map(|w| (false, format!("Aviso: {w}")))
            .collect();
        for el in &sim.elements {
            if let Some(m) = el.as_any().downcast_ref::<Mcu>() {
                let r = el.name().split('.').next().unwrap_or("").to_string();
                if m.firmware.is_none() {
                    if m.error.contains("nenhum") {
                        msgs.push((
                            false,
                            format!(
                                "{r}: nenhum firmware escolhido; o microcontrolador fica parado"
                            ),
                        ));
                    } else {
                        msgs.push((true, format!("{r}: {}", m.error)));
                    }
                }
            }
        }
        let mut live = Live {
            sim,
            net,
            dt,
            speed,
            paused: false,
            ratio: 1.0,
            displays: vec![],
            scopes: BTreeMap::new(),
            terminals: BTreeMap::new(),
            motor_angles: HashMap::new(),
            vmax: 0.0,
            lives: HashMap::new(),
            wire_colors: vec![],
            net_volts: HashMap::new(),
        };
        live.prepare(sch, lib);
        live.refresh(sch, 0.0);
        Ok((live, msgs))
    }

    fn node(&self, net: &str) -> Option<usize> {
        if is_ground(net) {
            None
        } else {
            self.sim.node_index.get(net).copied()
        }
    }

    /// Lê os mostradores das peças (instrumentos, LEDs, LCD, osciloscópios, terminais).
    fn prepare(&mut self, sch: &Schematic, lib: &Library) {
        self.displays.clear();
        for inst in &sch.instances {
            let Ok(cd) = lib.get(&inst.part) else {
                continue;
            };
            if cd.display.is_empty() {
                continue;
            }
            let numeric = cd.numeric_params(&inst.params).unwrap_or_default();
            for d in &cd.display {
                match d.get("type").and_then(Value::as_str).unwrap_or("") {
                    "terminal" => {
                        let name = format!("{}.CPU", inst.ref_);
                        if self.sim.element(&name).is_some() {
                            self.terminals.entry(inst.ref_.clone()).or_insert(Terminal {
                                element: name,
                                text: String::new(),
                                input: String::new(),
                                open: false,
                            });
                        }
                    }
                    "scope" => {
                        let chans: Vec<(String, Option<usize>)> = d
                            .get("channels")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(Value::as_str)
                                    .map(String::from)
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default()
                            .into_iter()
                            .map(|c| {
                                let idx = self.net.net(&inst.ref_, &c).and_then(|n| self.node(n));
                                (c, idx)
                            })
                            .collect();
                        let n = chans.len();
                        let sc = self.scopes.entry(inst.ref_.clone()).or_insert(Scope {
                            channels: vec![],
                            t: VecDeque::new(),
                            data: vec![],
                            open: true,
                            window: 0.02,
                        });
                        sc.channels = chans;
                        sc.data = (0..n).map(|_| VecDeque::new()).collect();
                        sc.t.clear();
                    }
                    _ => {
                        let full = match d.get("full") {
                            Some(v) => {
                                evaluate(&crate::library::value_text(v), &numeric).unwrap_or(1.0)
                            }
                            None => 1.0,
                        };
                        self.displays.push(Display {
                            ref_: inst.ref_.clone(),
                            spec: d.clone(),
                            full,
                        });
                    }
                }
            }
        }
    }

    /// Avança a simulação pelo tempo real que passou (limitado a um orçamento por quadro).
    pub fn tick(&mut self, sch: &Schematic, elapsed: f64) -> Result<(), String> {
        if self.paused {
            return Ok(());
        }
        let elapsed = elapsed.min(0.2);
        let t_start = self.sim.t;
        let target = t_start + elapsed * self.speed;
        let deadline = Instant::now() + BUDGET;
        let scope_idx: Vec<(String, Vec<Option<usize>>)> = self
            .scopes
            .iter()
            .map(|(r, s)| (r.clone(), s.channels.iter().map(|c| c.1).collect()))
            .collect();
        while self.sim.t < target - self.dt * 1e-6 && Instant::now() < deadline {
            let h = self.dt.min((target - self.sim.t).max(self.dt * 1e-3));
            self.sim.step(h, Method::Trap).map_err(|e| e.0)?;
            for (r, idx) in &scope_idx {
                let sc = self.scopes.get_mut(r).unwrap();
                sc.t.push_back(self.sim.t);
                for (k, i) in idx.iter().enumerate() {
                    sc.data[k].push_back(i.map(|i| self.sim.x[i]).unwrap_or(0.0));
                }
                while sc.t.len() > SCOPE_SAMPLES {
                    sc.t.pop_front();
                    for d in sc.data.iter_mut() {
                        d.pop_front();
                    }
                }
            }
        }
        self.ratio = ((self.sim.t - t_start) / (target - t_start).max(1e-12)).min(1.0);
        self.pump_uart();
        self.refresh(sch, elapsed);
        Ok(())
    }

    fn pump_uart(&mut self) {
        for term in self.terminals.values_mut() {
            let Some(el) = self.sim.element_mut(&term.element) else {
                continue;
            };
            let Some(m) = el.as_any_mut().downcast_mut::<Mcu>() else {
                continue;
            };
            let data = m.core.uart_drain();
            if data.is_empty() {
                continue;
            }
            term.open = true;
            for b in data {
                match b {
                    b'\r' => {}
                    b'\n' => term.text.push('\n'),
                    0x20..=0x7e => term.text.push(b as char),
                    _ => term.text.push_str(&format!("<{b:02X}>")),
                }
            }
            if term.text.len() > 20000 {
                let cut = term.text.len() - 16000;
                let cut = (cut..term.text.len())
                    .find(|&i| term.text.is_char_boundary(i))
                    .unwrap_or(0);
                term.text.drain(..cut);
            }
        }
    }

    /// Envia texto digitado no terminal para a UART do microcontrolador.
    pub fn uart_send(&mut self, ref_: &str, data: &[u8]) {
        let Some(term) = self.terminals.get(ref_) else {
            return;
        };
        if let Some(el) = self.sim.element_mut(&term.element) {
            if let Some(m) = el.as_any_mut().downcast_mut::<Mcu>() {
                m.core.uart_push(data);
            }
        }
    }

    /// Recalcula o que é desenhado: estados ao vivo das peças e cores dos fios.
    pub fn refresh(&mut self, _sch: &Schematic, elapsed: f64) {
        let mut lives: HashMap<String, LiveState> = HashMap::new();
        for d in &self.displays {
            let live = lives.entry(d.ref_.clone()).or_default();
            let spec = &d.spec;
            let get = |k: &str| spec.get(k).and_then(Value::as_str).unwrap_or("");
            let num = |k: &str| spec.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let r = &d.ref_;
            match get("type") {
                "value" => {
                    let txt = if get("quantity") == "current" {
                        let v = self
                            .sim
                            .current(&format!("{r}.{}", get("element")))
                            .unwrap_or(0.0);
                        format_value(
                            v,
                            if get("unit").is_empty() {
                                "A"
                            } else {
                                get("unit")
                            },
                            4,
                        )
                    } else {
                        let pins: Vec<&str> = spec
                            .get("pins")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        let v = |pin: Option<&&str>| {
                            pin.and_then(|p| self.net.net(r, p))
                                .and_then(|n| self.sim.voltage(n))
                                .unwrap_or(0.0)
                        };
                        format_value(
                            v(pins.first()) - v(pins.get(1)),
                            if get("unit").is_empty() {
                                "V"
                            } else {
                                get("unit")
                            },
                            4,
                        )
                    };
                    let align = if get("align").is_empty() {
                        "center"
                    } else {
                        get("align")
                    };
                    live.texts
                        .push((txt, num("x"), num("y"), align.to_string()));
                }
                "glow" => {
                    let i = self
                        .sim
                        .current(&format!("{r}.{}", get("element")))
                        .unwrap_or(0.0);
                    let lvl = if d.full != 0.0 {
                        (i / d.full).clamp(0.0, 1.0)
                    } else {
                        0.0
                    } as f32;
                    let cp = get("color_param");
                    let color_txt = if cp.is_empty() {
                        get("color").to_string()
                    } else {
                        _sch.find(r)
                            .and_then(|i| i.params.get(cp).cloned())
                            .unwrap_or_default()
                    };
                    let color = color_from(Some(&color_txt), theme::hex(0xffd23f));
                    let group = spec
                        .get("group")
                        .map(crate::library::value_text)
                        .unwrap_or_default();
                    live.glows.insert(group, (lvl, color));
                }
                "lcd" => {
                    let el = if get("element").is_empty() {
                        "LCD"
                    } else {
                        get("element")
                    };
                    if let Some(e) = self.sim.element(&format!("{r}.{el}")) {
                        if let Some(l) = e.as_any().downcast_ref::<Lcd>() {
                            let rect = spec
                                .get("rect")
                                .and_then(Value::as_array)
                                .map(|a| {
                                    a.iter()
                                        .map(|v| v.as_f64().unwrap_or(0.0) as f32)
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            let rect = if rect.len() >= 4 {
                                [rect[0], rect[1], rect[2], rect[3]]
                            } else {
                                [0.0, 0.0, 160.0, 36.0]
                            };
                            live.screens.push((rect, l.screen()));
                        }
                    }
                }
                "led_matrix" => {
                    if let Some(e) = self.sim.element(&format!("{r}.CPU")) {
                        if let Some(m) = e.as_any().downcast_ref::<Mcu>() {
                            if let Some(bits) = m.led_matrix() {
                                let v: Vec<f32> = spec
                                    .get("rect")
                                    .and_then(Value::as_array)
                                    .map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect())
                                    .unwrap_or_default();
                                if v.len() >= 4 {
                                    live.matrices.push(([v[0], v[1], v[2], v[3]], bits));
                                }
                            }
                        }
                    }
                }
                "mcu_status" => {
                    if let Some(e) = self.sim.element(&format!("{r}.CPU")) {
                        if let Some(m) = e.as_any().downcast_ref::<Mcu>() {
                            live.texts
                                .push((m.status_text(), num("x"), num("y"), "center".into()));
                        }
                    }
                }
                "motor" => {
                    let i = self
                        .sim
                        .current(&format!("{r}.{}", get("element")))
                        .unwrap_or(0.0);
                    let frac = if d.full != 0.0 {
                        (i / d.full).clamp(-1.0, 1.0)
                    } else {
                        0.0
                    } as f32;
                    let a = self.motor_angles.entry(r.clone()).or_insert(0.0);
                    *a = (*a + 720.0 * frac * elapsed as f32).rem_euclid(360.0);
                    live.motor_angle = Some(*a);
                }
                "servo" => {
                    let el = self.sim.element(&format!("{r}.{}", get("element")));
                    if let Some(sv) =
                        el.and_then(|e| e.as_any().downcast_ref::<crate::sim::extra::Servo>())
                    {
                        live.motor_angle = Some(sv.angle as f32 - 90.0);
                        live.texts.push((
                            format!("{:.0}°", sv.angle),
                            num("x"),
                            num("y"),
                            "center".into(),
                        ));
                    }
                }
                _ => {}
            }
        }
        self.lives = lives;
        // tensões das redes e cores dos fios, com escala que sobe na hora e desce devagar
        self.net_volts = self
            .net
            .nets
            .iter()
            .filter_map(|n| self.sim.voltage(n).map(|v| (n.clone(), v)))
            .collect();
        let peak = self.net_volts.values().fold(0.0f64, |m, v| m.max(v.abs()));
        self.vmax = peak.max(self.vmax * 0.98).max(1e-3);
        let vmax = self.vmax;
        self.wire_colors = self
            .net
            .wire_net
            .iter()
            .map(|n| {
                n.as_ref()
                    .and_then(|n| self.net_volts.get(n))
                    .map(|v| theme::voltage_color(*v, vmax))
            })
            .collect();
    }

    /// Reaplica ao vivo os parâmetros de uma peça (chave, botão, potenciômetro, valor editado).
    pub fn apply_params(
        &mut self,
        sch: &Schematic,
        lib: &Library,
        ref_: &str,
    ) -> Result<(), String> {
        let Some(inst) = sch.find(ref_) else {
            return Ok(());
        };
        if !self.net.instance_prims.contains_key(ref_) {
            return Ok(());
        }
        let cd = lib.get(&inst.part)?;
        let pin_nets: HashMap<String, String> = cd
            .pins
            .iter()
            .filter_map(|p| {
                self.net
                    .net(ref_, &p.name)
                    .map(|n| (p.name.clone(), n.to_string()))
            })
            .collect();
        let mut prims = expand_instance(cd, ref_, &inst.params, &pin_nets)?;
        resolve_firmware(&mut prims, sch.base_dir.as_deref());
        for p in prims {
            if let Some(el) = self.sim.element_mut(&p.name) {
                if el.params() != &p.params {
                    el.set_params(p.params)?;
                }
            }
        }
        self.sim.invalidate();
        self.prepare(sch, lib);
        Ok(())
    }

    pub fn reset_scope(&mut self, ref_: &str) {
        if let Some(s) = self.scopes.get_mut(ref_) {
            s.t.clear();
            for d in s.data.iter_mut() {
                d.clear();
            }
        }
    }
}

/// Tecla de um teclado matricial (`interactive.type = "keypad"`) sob o ponto local (x, y):
/// `"keys": [{"param": "k1", "rect": [x, y, largura, altura]}, ...]`.
pub fn keypad_key(cd: &ComponentDef, x: f32, y: f32) -> Option<String> {
    let it = cd.interactive.as_ref()?;
    for k in it.get("keys")?.as_array()? {
        let r: Vec<f32> = k
            .get("rect")?
            .as_array()?
            .iter()
            .filter_map(Value::as_f64)
            .map(|v| v as f32)
            .collect();
        if r.len() == 4 && x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3] {
            return k.get("param").and_then(Value::as_str).map(String::from);
        }
    }
    None
}

/// Nova configuração de uma peça interativa após um clique (ou None se o clique não muda nada).
/// `button`: 0 = principal (liga, aumenta), 1 = secundário (diminui).
pub fn interact_value(
    cd: &ComponentDef,
    current: &str,
    button: u8,
    pressed: bool,
) -> Option<String> {
    let it = cd.interactive.as_ref()?;
    let kind = it.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "toggle" if pressed => Some(
            if ["1", "1.0", "true"].contains(&current.trim().to_lowercase().as_str()) {
                "0"
            } else {
                "1"
            }
            .into(),
        ),
        "momentary" => Some(if pressed { "1" } else { "0" }.into()),
        "adjust" if pressed => {
            let num = |k: &str, d: f64| {
                it.get(k)
                    .and_then(|v| {
                        v.as_f64()
                            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    })
                    .unwrap_or(d)
            };
            let step = num("step", 0.05);
            let v = evaluate(current, &Default::default()).unwrap_or(0.0)
                + if button == 0 { step } else { -step };
            let v = v.clamp(num("min", 0.0), num("max", 1.0));
            Some(crate::units::fmt_sig(v, 4))
        }
        _ => None,
    }
}

/// Estado aberta/fechada de chaves e botões, para desenhar a alavanca.
pub fn closed_state(cd: &ComponentDef, params: &BTreeMap<String, String>) -> Option<bool> {
    let it = cd.interactive.as_ref()?;
    let kind = it.get("type").and_then(Value::as_str)?;
    if kind != "toggle" && kind != "momentary" {
        return None;
    }
    let param = it.get("param").and_then(Value::as_str)?;
    let v = params
        .get(param)
        .cloned()
        .or_else(|| cd.param(param).map(|p| p.default.clone()))
        .unwrap_or_else(|| "0".into());
    Some(["1", "1.0", "true", "sim"].contains(&v.trim().to_lowercase().as_str()))
}
