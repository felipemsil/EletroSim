//! Cores do EletroSim: a mesma moldura escura do PneumaCAD, com o laranja do logo como destaque,
//! e as cores do esquemático escuro da versão em Python.
use eframe::egui;
use egui::Color32;

pub const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// Moldura
pub const CHROME: Color32 = hex(0x0b0f13);
pub const RIBBON: Color32 = hex(0x121920);
pub const RIBBON_LINE: Color32 = hex(0x2a3540);
pub const HOVER: Color32 = hex(0x26323e);
pub const PRESSED: Color32 = hex(0x31404e);
pub const TEXT: Color32 = hex(0xe8ecef);
pub const TEXT_MUTED: Color32 = hex(0x9aa7b3);
pub const DISABLED: Color32 = hex(0x66717d);
pub const FIELD: Color32 = hex(0x0f1419);
pub const BUTTON: Color32 = hex(0x26323e);
pub const SELECTED_ROW: Color32 = hex(0x6b4d1f);
pub const EDGE: Color32 = hex(0x31404e);
/// Laranja do "E" do logo.
pub const ACCENT: Color32 = hex(0xf7a111);
pub const ACCENT_INK: Color32 = hex(0x241500);
pub const DRAWER: Color32 = hex(0x161d25);
pub const STATUS_BAR: Color32 = hex(0x0b0f13);
pub const START_CENTER: Color32 = hex(0x0f1419);
pub const CARD: Color32 = hex(0x1c2530);
pub const CARD_HOVER: Color32 = hex(0x24303d);
pub const ERROR: Color32 = hex(0xff6b6b);
pub const WARNING: Color32 = hex(0xf2c14e);
pub const OK: Color32 = hex(0x5fd38d);
pub const PLAY: Color32 = hex(0x22c55e);
pub const STOP: Color32 = hex(0xef4444);

// Esquemático
pub const CANVAS: Color32 = hex(0x11171d);
pub const GRID_MINOR: Color32 = hex(0x1a222a);
pub const GRID_MAJOR: Color32 = hex(0x26303a);
pub const STROKE: Color32 = hex(0xe0866f);
pub const BODY: Color32 = hex(0x2a2f36);
pub const WIRE: Color32 = hex(0x58c470);
pub const REF_TEXT: Color32 = hex(0x93b8ff);
pub const VALUE_TEXT: Color32 = hex(0xc3c9d2);
pub const LIVE_TEXT: Color32 = hex(0x45c6d6);
pub const SELECTED: Color32 = hex(0xffb02e);
pub const PIN_HOVER: Color32 = hex(0xff5c8a);
pub const V_NEG: Color32 = hex(0x4a8dff);
pub const V_ZERO: Color32 = hex(0x8a93a0);
pub const V_POS: Color32 = hex(0xff5a4f);
pub const OPEN_END: Color32 = hex(0xf08a62);

/// Cinza (0 V) até azul (negativo) ou vermelho (positivo), como na versão em Python.
pub fn voltage_color(v: f64, vmax: f64) -> Color32 {
    if vmax <= 1e-9 {
        return V_ZERO;
    }
    let f = (v / vmax).clamp(-1.0, 1.0);
    let b = if f > 0.0 { V_POS } else { V_NEG };
    let k = f.abs().powf(0.7) as f32;
    mix(V_ZERO, b, k)
}

pub fn mix(a: Color32, b: Color32, k: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Aplica o tema ao egui inteiro.
pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = CHROME;
    v.window_fill = RIBBON;
    v.extreme_bg_color = FIELD;
    v.faint_bg_color = RIBBON;
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = SELECTED_ROW;
    v.selection.stroke = egui::Stroke::new(1.0, ACCENT);
    v.override_text_color = Some(TEXT);
    v.window_stroke = egui::Stroke::new(1.0, RIBBON_LINE);
    v.widgets.noninteractive.bg_fill = RIBBON;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, RIBBON_LINE);
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, TEXT_MUTED);
    v.widgets.inactive.bg_fill = BUTTON;
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, TEXT);
    v.widgets.hovered.bg_fill = HOVER;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, EDGE);
    v.widgets.active.bg_fill = PRESSED;
    v.widgets.active.weak_bg_fill = PRESSED;
    v.widgets.open.weak_bg_fill = PRESSED;
    ctx.set_visuals(v);
}
