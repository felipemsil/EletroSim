//! Desenho dos símbolos a partir da definição JSON das peças (linhas, arcos, retângulos, textos),
//! com o que vem da simulação ao vivo: brilho de LEDs, leituras de instrumentos, telas de LCD.
use crate::library::{ComponentDef, shape_points};
use crate::schematic::transform_point;
use crate::sim::lcd::{Screen, char_for};
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2,
};
use serde_json::Value;
use std::collections::HashMap;

pub const STROKE_W: f32 = 1.5;
pub const LABEL_SIZE: f32 = 10.0;
const LCD_BG: Color32 = theme::hex(0x0d1a12);
const LCD_FG: Color32 = theme::hex(0x7dffa4);
const SCREEN_CELL: Color32 = theme::hex(0x8db334);
const SCREEN_INK: Color32 = theme::hex(0x1c2a0c);

/// Vista do esquemático: posição na tela do ponto (0, 0) e pixels por unidade.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub origin: Pos2,
    pub zoom: f32,
}

impl View {
    pub fn to_screen(&self, x: f32, y: f32) -> Pos2 {
        pos2(self.origin.x + x * self.zoom, self.origin.y + y * self.zoom)
    }
    pub fn to_world(&self, p: Pos2) -> (f32, f32) {
        (
            (p.x - self.origin.x) / self.zoom,
            (p.y - self.origin.y) / self.zoom,
        )
    }
}

/// Onde e como a peça está no esquema.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub rotation: i32,
    pub mirror: bool,
}

impl Placement {
    /// Ponto do símbolo (coordenadas locais) em coordenadas do esquema.
    pub fn map(&self, x: f32, y: f32) -> (f32, f32) {
        let (tx, ty) = transform_point(x, y, self.rotation, self.mirror);
        (self.x + tx, self.y + ty)
    }
}

/// Valores vindos da simulação para desenhar no símbolo.
#[derive(Clone, Debug, Default)]
pub struct LiveState {
    /// grupo de brilho -> (nível 0..1, cor)
    pub glows: HashMap<String, (f32, Color32)>,
    /// texto, x, y, alinhamento
    pub texts: Vec<(String, f32, f32, String)>,
    pub motor_angle: Option<f32>,
    /// retângulo (x, y, largura, altura) e conteúdo da tela
    pub screens: Vec<([f32; 4], Screen)>,
    /// retângulo e os 96 LEDs (12×8) acesos de uma matriz de LED
    pub matrices: Vec<([f32; 4], [u32; 3])>,
}

pub fn color_from(value: Option<&str>, default: Color32) -> Color32 {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return default;
    };
    let named = match v.to_lowercase().as_str() {
        "vermelho" | "red" => Some(0xff2a1a),
        "verde" | "green" => Some(0x25e03a),
        "amarelo" | "yellow" => Some(0xffe11a),
        "azul" | "blue" => Some(0x2a7bff),
        "branco" | "white" => Some(0xf4f8ff),
        "laranja" | "orange" => Some(0xff8c1a),
        _ => None,
    };
    if let Some(n) = named {
        return theme::hex(n);
    }
    let h = v.trim_start_matches('#');
    // #abc vale #aabbcc
    let long: String;
    let h = if h.len() == 3 {
        long = h.chars().flat_map(|c| [c, c]).collect();
        long.as_str()
    } else {
        h
    };
    if h.len() == 6 {
        if let Ok(n) = u32::from_str_radix(h, 16) {
            return theme::hex(n);
        }
    }
    default
}

/// Grupo de brilho de uma forma: "" para `glow: true`, o nome para `glow: "a"`.
pub fn glow_group(s: &Value) -> Option<String> {
    match s.get("glow") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(String::new()),
        Some(Value::String(g)) => Some(g.clone()),
        Some(v) => Some(v.to_string()),
    }
}

fn visible(s: &Value, closed: Option<bool>) -> bool {
    let Some(state) = s
        .get("state")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    match closed {
        None => state != "closed",
        Some(c) => (state == "closed") == c,
    }
}

fn nums(v: Option<&Value>) -> Vec<f32> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
        .unwrap_or_default()
}

fn pts(v: Option<&Value>) -> Vec<(f32, f32)> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    p.as_array().filter(|p| p.len() >= 2).map(|p| {
                        (
                            p[0].as_f64().unwrap_or(0.0) as f32,
                            p[1].as_f64().unwrap_or(0.0) as f32,
                        )
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn glow_rect(cd: &ComponentDef, group: &str) -> Option<(f32, f32, f32, f32)> {
    let p: Vec<(f32, f32)> = cd
        .symbol
        .iter()
        .filter(|s| glow_group(s).as_deref() == Some(group))
        .flat_map(shape_points)
        .collect();
    if p.is_empty() {
        return None;
    }
    let x0 = p.iter().map(|q| q.0).fold(f32::MAX, f32::min);
    let x1 = p.iter().map(|q| q.0).fold(f32::MIN, f32::max);
    let y0 = p.iter().map(|q| q.1).fold(f32::MAX, f32::min);
    let y1 = p.iter().map(|q| q.1).fold(f32::MIN, f32::max);
    Some((x0, y0, x1 - x0, y1 - y0))
}

fn substitute(text: &str, params: &HashMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j)
                if after[..j]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !after[..j].is_empty() =>
            {
                let key = &after[..j];
                out.push_str(
                    params
                        .get(key)
                        .map(String::as_str)
                        .unwrap_or(&rest[i..i + j + 2]),
                );
                rest = &after[j + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Retângulo, na tela, da caixa do símbolo (sem rótulos).
pub fn symbol_rect(view: &View, cd: &ComponentDef, at: &Placement) -> Rect {
    let (x, y, w, h) = cd.bbox();
    let a = at.map(x, y);
    let b = at.map(x + w, y + h);
    Rect::from_two_pos(view.to_screen(a.0, a.1), view.to_screen(b.0, b.1))
}

/// Desenha o símbolo. `stroke` troca a cor do traço (seleção); `alpha` < 1 para o fantasma.
#[allow(clippy::too_many_arguments)]
pub fn draw_symbol(
    p: &egui::Painter,
    view: &View,
    cd: &ComponentDef,
    params: &HashMap<String, String>,
    at: &Placement,
    stroke: Option<Color32>,
    live: Option<&LiveState>,
    closed: Option<bool>,
    alpha: f32,
) {
    let z = view.zoom;
    let stroke_c = stroke.unwrap_or(theme::STROKE);
    let fade = |c: Color32| {
        if alpha < 1.0 {
            c.gamma_multiply(alpha)
        } else {
            c
        }
    };
    let sp = |x: f32, y: f32| {
        let (a, b) = at.map(x, y);
        view.to_screen(a, b)
    };
    // halos de brilho
    let glows: Vec<(String, f32, Color32)> = live
        .map(|l| {
            l.glows
                .iter()
                .filter(|(_, (lvl, _))| *lvl > 0.02)
                .map(|(g, (lvl, c))| (g.clone(), *lvl, *c))
                .collect()
        })
        .unwrap_or_default();
    let halo_k = if glows.len() <= 1 { 1.6 } else { 0.7 };
    for (group, lvl, gcol) in &glows {
        if let Some((x, y, w, h)) = glow_rect(cd, group) {
            let c = sp(x + w / 2.0, y + h / 2.0);
            let radius = (w.max(h) * halo_k + 6.0) * z;
            for k in 0..8 {
                let f = 1.0 - k as f32 / 8.0;
                p.circle_filled(
                    c,
                    radius * f,
                    gcol.gamma_multiply(0.09 * lvl * (1.0 - f * 0.5)),
                );
            }
        }
    }
    let mut texts: Vec<(String, Pos2, f32, Color32, String)> = Vec::new();
    for s in &cd.symbol {
        if !visible(s, closed) {
            continue;
        }
        let color = fade(color_from(s.get("color").and_then(Value::as_str), stroke_c));
        let width = STROKE_W * z * s.get("width").and_then(Value::as_f64).unwrap_or(1.0) as f32;
        let st = Stroke::new(width.max(0.6), color);
        let dash = s.get("dash").and_then(Value::as_bool).unwrap_or(false);
        let group = glow_group(s);
        let glow_fill = group
            .as_ref()
            .and_then(|g| glows.iter().find(|(n, _, _)| n == g))
            .map(|(_, lvl, c)| c.gamma_multiply(0.25 + 0.75 * lvl));
        let fill = match (glow_fill, s.get("fill")) {
            (Some(c), _) => Some(c),
            (None, Some(Value::Bool(true))) => Some(color),
            (None, Some(Value::String(f))) => Some(fade(color_from(Some(f), theme::BODY))),
            _ if s.get("rect").is_some() || s.get("polygon").is_some() || group.is_some() => {
                Some(fade(theme::BODY))
            }
            _ => None,
        };
        let path = |points: Vec<Pos2>, closed_path: bool| {
            if dash {
                let mut pts = points.clone();
                if closed_path {
                    pts.push(points[0]);
                }
                p.extend(Shape::dashed_line(&pts, st, 4.0 * z, 3.0 * z));
            } else if closed_path {
                p.add(Shape::closed_line(points, st));
            } else {
                p.add(Shape::line(points, st));
            }
        };
        if let Some(l) = s.get("line") {
            let n = nums(Some(l));
            if n.len() >= 4 {
                path(vec![sp(n[0], n[1]), sp(n[2], n[3])], false);
            }
        } else if s.get("polyline").is_some() {
            let q: Vec<Pos2> = pts(s.get("polyline"))
                .into_iter()
                .map(|(x, y)| sp(x, y))
                .collect();
            if q.len() >= 2 {
                path(q, false);
            }
        } else if s.get("polygon").is_some() {
            let q: Vec<Pos2> = pts(s.get("polygon"))
                .into_iter()
                .map(|(x, y)| sp(x, y))
                .collect();
            if q.len() >= 3 {
                if let Some(f) = fill {
                    p.add(Shape::convex_polygon(q.clone(), f, Stroke::NONE));
                }
                path(q, true);
            }
        } else if let Some(r) = s.get("rect") {
            let n = nums(Some(r));
            if n.len() >= 4 {
                let rect = Rect::from_two_pos(sp(n[0], n[1]), sp(n[0] + n[2], n[1] + n[3]));
                // "radius": cantos arredondados (em unidades do esquema)
                let radius = s
                    .get("radius")
                    .and_then(Value::as_f64)
                    .map(|r| r as f32 * z)
                    .unwrap_or(1.2 * z);
                if let Some(f) = fill {
                    p.rect_filled(rect, radius, f);
                }
                if dash {
                    path(
                        vec![
                            rect.left_top(),
                            rect.right_top(),
                            rect.right_bottom(),
                            rect.left_bottom(),
                        ],
                        true,
                    );
                } else {
                    p.rect_stroke(rect, radius, st, StrokeKind::Middle);
                }
            }
        } else if let Some(c) = s.get("circle") {
            let n = nums(Some(c));
            if n.len() >= 3 {
                let center = sp(n[0], n[1]);
                if let Some(f) = fill {
                    p.circle_filled(center, n[2] * z, f);
                }
                p.circle_stroke(center, n[2] * z, st);
            }
        } else if let Some(a) = s.get("arc") {
            let n = nums(Some(a));
            if n.len() >= 5 {
                // como no Qt: ângulos em graus, anti-horário a partir das 3 h (y para baixo)
                let (cx, cy, r, start, span) = (n[0], n[1], n[2], n[3], n[4]);
                let steps = ((span.abs() / 8.0).ceil() as usize).max(4);
                let q: Vec<Pos2> = (0..=steps)
                    .map(|i| {
                        let ang = (start + span * i as f32 / steps as f32).to_radians();
                        sp(cx + r * ang.cos(), cy - r * ang.sin())
                    })
                    .collect();
                path(q, false);
            }
        } else if let Some(t) = s.get("text") {
            let txt = substitute(&crate::library::value_text(t), params);
            let x = s.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let y = s.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let size = s.get("size").and_then(Value::as_f64).unwrap_or(8.0) as f32;
            let align = s
                .get("align")
                .and_then(Value::as_str)
                .unwrap_or("center")
                .to_string();
            texts.push((txt, sp(x, y), size, color, align));
        }
    }
    if let Some(l) = live {
        for (r, scr) in &l.screens {
            let a = sp(r[0], r[1]);
            let b = sp(r[0] + r[2], r[1] + r[3]);
            draw_char_screen(p, Rect::from_two_pos(a, b), scr);
        }
        for (r, bits) in &l.matrices {
            let (cw, ch) = (r[2] / 12.0, r[3] / 8.0);
            for k in 0..96usize {
                if bits[k / 32] >> (31 - k % 32) & 1 == 1 {
                    let (cx, cy) = (r[0] + (k % 12) as f32 * cw + cw / 2.0, r[1] + (k / 12) as f32 * ch + ch / 2.0);
                    let c = sp(cx, cy);
                    p.circle_filled(c, cw.min(ch) * 0.9 * z, Color32::from_rgba_unmultiplied(255, 60, 40, 70));
                    p.rect_filled(Rect::from_center_size(c, vec2(cw * 0.55 * z, ch * 0.55 * z)), 0.5 * z, theme::hex(0xff4a32));
                }
            }
        }
        if let Some(ang) = l.motor_angle {
            let c = sp(0.0, 0.0);
            let rad = ang.to_radians();
            let dir = vec2(rad.sin(), -rad.cos());
            let s = Stroke::new(2.2 * z, theme::LIVE_TEXT);
            p.line_segment([c + dir * 7.0 * z, c + dir * 13.0 * z], s);
            p.line_segment([c - dir * 7.0 * z, c - dir * 13.0 * z], s);
        }
    }
    // textos sempre na horizontal
    if z * 8.0 >= 3.5 {
        for (txt, pt, size, color, align) in texts {
            draw_text(p, &txt, pt, size * z, color, &align, false);
        }
    }
    if let Some(l) = live {
        for (txt, x, y, align) in &l.texts {
            draw_lcd(p, txt, sp(*x, *y), z, align);
        }
    }
}

pub fn draw_text(
    p: &egui::Painter,
    txt: &str,
    pt: Pos2,
    size: f32,
    color: Color32,
    align: &str,
    mono: bool,
) {
    if txt.is_empty() || size < 2.0 {
        return;
    }
    let font = if mono {
        FontId::monospace(size)
    } else {
        FontId::proportional(size)
    };
    let anchor = match align {
        "left" => Align2::LEFT_CENTER,
        "right" => Align2::RIGHT_CENTER,
        _ => Align2::CENTER_CENTER,
    };
    p.text(pt, anchor, txt, font, color);
}

/// Leitura de instrumento: visor estilo LCD, verde sobre fundo escuro.
pub fn draw_lcd(p: &egui::Painter, txt: &str, pt: Pos2, zoom: f32, align: &str) {
    let size = 8.5 * zoom;
    if size < 3.0 {
        return;
    }
    let galley = p.layout_no_wrap(txt.to_owned(), FontId::monospace(size), LCD_FG);
    let w = galley.size().x + 8.0 * zoom;
    let h = galley.size().y + 2.0 * zoom;
    let x0 = match align {
        "left" => pt.x,
        "right" => pt.x - w,
        _ => pt.x - w / 2.0,
    };
    let r = Rect::from_min_size(pos2(x0, pt.y - h / 2.0), vec2(w, h));
    p.rect_filled(r, 2.5 * zoom, LCD_BG);
    p.rect_stroke(
        r,
        2.5 * zoom,
        Stroke::new(0.8, theme::hex(0x2f4a38)),
        StrokeKind::Inside,
    );
    p.galley(r.center() - galley.size() / 2.0, galley, LCD_FG);
}

/// Tela de LCD de caracteres (HD44780): células 5x8 com o texto, a CGRAM e o cursor.
pub fn draw_char_screen(p: &egui::Painter, rect: Rect, scr: &Screen) {
    let nr = scr.rows.len().max(1);
    let nc = scr.rows.first().map(|r| r.len()).unwrap_or(1).max(1);
    let (cw, ch) = (rect.width() / nc as f32, rect.height() / nr as f32);
    let dot = (cw / 6.2).min(ch / 9.4);
    let (gw, gh) = (dot * 5.6, dot * 8.6);
    let blink_phase = (p.ctx().input(|i| i.time) % 0.9) < 0.45;
    for (r, codes) in scr.rows.iter().enumerate() {
        for (c, &code) in codes.iter().enumerate() {
            let cx = rect.min.x + c as f32 * cw + (cw - gw) / 2.0;
            let cy = rect.min.y + r as f32 * ch + (ch - gh) / 2.0;
            let cell = Rect::from_min_size(pos2(cx, cy), vec2(gw, gh));
            p.rect_filled(cell, 0.0, SCREEN_CELL);
            if !scr.on {
                continue;
            }
            if code < 0x10 {
                let base = (code as usize & 7) * 8;
                for (row, b) in scr.cgram[base..base + 8].iter().enumerate() {
                    for col in 0..5 {
                        if b >> (4 - col) & 1 == 1 {
                            let d = Rect::from_min_size(
                                pos2(
                                    cx + col as f32 * gw / 5.0 + dot * 0.06,
                                    cy + row as f32 * gh / 8.0 + dot * 0.06,
                                ),
                                vec2(gw / 5.0 - dot * 0.12, gh / 8.0 - dot * 0.12),
                            );
                            p.rect_filled(d, 0.0, SCREEN_INK);
                        }
                    }
                }
            } else {
                let t = char_for(code);
                if t == "█" {
                    p.rect_filled(cell, 0.0, SCREEN_INK);
                } else if !t.trim().is_empty() && gh > 4.0 {
                    p.text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        t,
                        FontId::monospace(gh * 0.86),
                        SCREEN_INK,
                    );
                }
            }
            if scr.cursor == Some((r, c)) {
                if scr.blink && blink_phase {
                    p.rect_filled(cell, 0.0, SCREEN_INK);
                } else if scr.underline {
                    p.rect_filled(
                        Rect::from_min_size(pos2(cx, cy + gh - gh / 8.0), vec2(gw, gh / 8.0)),
                        0.0,
                        SCREEN_INK,
                    );
                }
            }
        }
    }
}

/// Texto do parâmetro como aparece no esquema ("4,7 kΩ" vira "4.7kΩ").
pub fn format_param(cd: &ComponentDef, name: &str, value: &str) -> String {
    let Some(p) = cd.param(name) else {
        return value.to_string();
    };
    match p.kind.as_str() {
        "bool" => String::new(),
        "file" => {
            let v = value.trim();
            if v.is_empty() {
                "(sem firmware)".into()
            } else {
                std::path::Path::new(&v.replace('\\', "/"))
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| v.into())
            }
        }
        "number" | "" => match crate::expr::evaluate(value, &Default::default()) {
            Ok(v) => format!("{}{}", crate::units::format_value(v, "", 4), p.unit),
            Err(_) => format!("{value}{}", p.unit),
        },
        _ => value.to_string(),
    }
}
