//! Cores do EletroSim: moldura em grafite azulado, igual à tela de início do PneumaCAD, com o laranja do logo como destaque,
//! e o esquema no estilo planta azul de desenho técnico: fundo azul, peças brancas e fios azul-claro.
use eframe::egui;
use egui::Color32;

pub const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// Moldura
pub const CHROME: Color32 = hex(0x222933);
pub const RIBBON: Color32 = hex(0x262d38);
pub const RIBBON_LINE: Color32 = hex(0x3a4350);
pub const HOVER: Color32 = hex(0x323a47);
pub const PRESSED: Color32 = hex(0x3a4350);
pub const TEXT: Color32 = hex(0xe6e8eb);
pub const TEXT_MUTED: Color32 = hex(0x9ca4af);
pub const DISABLED: Color32 = hex(0x666e79);
pub const FIELD: Color32 = hex(0x1c222b);
pub const BUTTON: Color32 = hex(0x373f4e);
pub const SELECTED_ROW: Color32 = hex(0x6b4d1f);
pub const EDGE: Color32 = hex(0x3a4350);
/// Laranja do "E" do logo.
pub const ACCENT: Color32 = hex(0xf7a111);
pub const ACCENT_INK: Color32 = hex(0x241500);
pub const DRAWER: Color32 = hex(0x2a313b);
pub const STATUS_BAR: Color32 = hex(0x1c222b);
pub const START_CENTER: Color32 = hex(0x222933);
pub const CARD: Color32 = hex(0x2a313b);
pub const CARD_HOVER: Color32 = hex(0x313945);
pub const ERROR: Color32 = hex(0xff6b6b);
pub const WARNING: Color32 = hex(0xf2c14e);
pub const OK: Color32 = hex(0x5fd38d);
pub const PLAY: Color32 = hex(0x22c55e);
pub const STOP: Color32 = hex(0xef4444);

// Esquemático
/// Fundo e pontos da miniatura na tela de início.
pub const THUMB: Color32 = hex(0x0f2440);
pub const THUMB_DOT: Color32 = hex(0x1d3b63);
pub const CANVAS: Color32 = hex(0x0f2440);
pub const GRID_MINOR: Color32 = hex(0x142d4f);
pub const GRID_MAJOR: Color32 = hex(0x1d3b63);
pub const STROKE: Color32 = hex(0xf2f6fb);
pub const BODY: Color32 = hex(0x15304f);
pub const WIRE: Color32 = hex(0x7fd8ff);
pub const REF_TEXT: Color32 = hex(0xffd27a);
pub const VALUE_TEXT: Color32 = hex(0xa9c0d8);
pub const LIVE_TEXT: Color32 = hex(0xffd27a);
pub const SELECTED: Color32 = hex(0xffb02e);
pub const PIN_HOVER: Color32 = hex(0xff5c8a);
pub const V_NEG: Color32 = hex(0x4a8dff);
pub const V_ZERO: Color32 = hex(0x8a93a0);
pub const V_POS: Color32 = hex(0xff5a4f);
pub const OPEN_END: Color32 = hex(0xff7a7a);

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
