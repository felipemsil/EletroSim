//! Gráfico simples de formas de onda (transiente e osciloscópio), desenhado direto com o egui.
use crate::theme;
use crate::units::format_value;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};

pub const COLORS: [Color32; 8] = [
    theme::hex(0xf7a111),
    theme::hex(0x4fd3e6),
    theme::hex(0x5fd38d),
    theme::hex(0xff6b8a),
    theme::hex(0xb59cff),
    theme::hex(0xf2d04d),
    theme::hex(0x5b9bf0),
    theme::hex(0xe070d8),
];

/// Passo "redondo" (1, 2 ou 5 × 10^n) para dividir `span` em cerca de `n` partes.
fn nice_step(span: f64, n: f64) -> f64 {
    let raw = (span / n).max(1e-30);
    let mag = 10f64.powf(raw.log10().floor());
    let f = raw / mag;
    let k = if f < 1.5 {
        1.0
    } else if f < 3.5 {
        2.0
    } else if f < 7.5 {
        5.0
    } else {
        10.0
    };
    k * mag
}

/// Desenha os traços (`t` e um vetor de valores por traço) com eixos, grade e legenda.
/// Com o mouse em cima, mostra os valores no instante apontado.
pub fn plot(
    ui: &mut egui::Ui,
    t: &[f64],
    traces: &[(String, &[f64], Color32)],
    x_range: Option<(f64, f64)>,
    unit: &str,
    height: f32,
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, theme::hex(0x161b21));
    let area = Rect::from_min_max(rect.min + vec2(62.0, 10.0), rect.max - vec2(12.0, 26.0));
    if t.len() < 2 || traces.is_empty() {
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Sem dados ainda",
            FontId::proportional(13.0),
            theme::TEXT_MUTED,
        );
        return;
    }
    let (x0, x1) = x_range.unwrap_or((t[0], *t.last().unwrap()));
    let x1 = if x1 > x0 { x1 } else { x0 + 1e-9 };
    let first = t.partition_point(|v| *v < x0).saturating_sub(1);
    let mut y0 = f64::MAX;
    let mut y1 = f64::MIN;
    for (_, y, _) in traces {
        for v in &y[first.min(y.len())..] {
            if v.is_finite() {
                y0 = y0.min(*v);
                y1 = y1.max(*v);
            }
        }
    }
    if y0 > y1 {
        y0 = 0.0;
        y1 = 1.0;
    }
    let pad = ((y1 - y0) * 0.08).max(1e-3_f64.max(y1.abs().max(y0.abs()) * 0.02));
    let (y0, y1) = (y0 - pad, y1 + pad);
    let sx = |x: f64| area.min.x + ((x - x0) / (x1 - x0)) as f32 * area.width();
    let sy = |y: f64| area.max.y - ((y - y0) / (y1 - y0)) as f32 * area.height();
    // grade e rótulos
    let grid = Stroke::new(1.0, theme::hex(0x262e38));
    let label = FontId::proportional(10.5);
    let xs = nice_step(x1 - x0, 8.0);
    let mut x = (x0 / xs).ceil() * xs;
    while x <= x1 + xs * 1e-6 {
        let px = sx(x);
        p.line_segment([pos2(px, area.min.y), pos2(px, area.max.y)], grid);
        p.text(
            pos2(px, area.max.y + 4.0),
            Align2::CENTER_TOP,
            format_value(x, "s", 3),
            label.clone(),
            theme::TEXT_MUTED,
        );
        x += xs;
    }
    let ys = nice_step(y1 - y0, 6.0);
    let mut y = (y0 / ys).ceil() * ys;
    while y <= y1 + ys * 1e-6 {
        let py = sy(y);
        p.line_segment([pos2(area.min.x, py), pos2(area.max.x, py)], grid);
        let v = if y.abs() < ys * 1e-6 { 0.0 } else { y };
        p.text(
            pos2(area.min.x - 6.0, py),
            Align2::RIGHT_CENTER,
            format_value(v, unit, 3),
            label.clone(),
            theme::TEXT_MUTED,
        );
        y += ys;
    }
    if y0 < 0.0 && y1 > 0.0 {
        p.line_segment(
            [pos2(area.min.x, sy(0.0)), pos2(area.max.x, sy(0.0))],
            Stroke::new(1.0, theme::hex(0x3a4450)),
        );
    }
    // traços (reduzidos a no máximo ~2 pontos por pixel)
    let painter = p.with_clip_rect(area.expand(1.0));
    let n = t.len();
    let stride = ((n - first) as f32 / (area.width() * 2.0)).ceil().max(1.0) as usize;
    for (_, y, color) in traces {
        let mut pts: Vec<Pos2> = Vec::with_capacity((n - first) / stride + 2);
        let mut i = first;
        while i < n.min(y.len()) {
            if y[i].is_finite() {
                pts.push(pos2(sx(t[i]), sy(y[i])));
            }
            i += stride;
        }
        if let (Some(&lt), Some(&ly)) = (t.last(), y.last()) {
            pts.push(pos2(sx(lt), sy(ly)));
        }
        if pts.len() >= 2 {
            painter.add(Shape::line(pts, Stroke::new(1.6, *color)));
        }
    }
    // legenda
    let mut lx = area.min.x + 8.0;
    for (name, _, color) in traces {
        p.rect_filled(
            Rect::from_min_size(pos2(lx, area.min.y + 6.0), vec2(14.0, 3.0)),
            1.0,
            *color,
        );
        let g = p.layout_no_wrap(name.clone(), FontId::proportional(11.5), theme::TEXT);
        let w = g.size().x;
        p.galley(pos2(lx + 18.0, area.min.y), g, theme::TEXT);
        lx += w + 34.0;
    }
    // leitura no cursor
    if let Some(m) = resp.hover_pos().filter(|m| area.contains(*m)) {
        let tx = x0 + (m.x - area.min.x) as f64 / area.width() as f64 * (x1 - x0);
        let i = t.partition_point(|v| *v < tx).min(n - 1);
        p.line_segment(
            [pos2(sx(t[i]), area.min.y), pos2(sx(t[i]), area.max.y)],
            Stroke::new(1.0, theme::TEXT_MUTED),
        );
        let mut lines = vec![format!("t = {}", format_value(t[i], "s", 4))];
        for (name, y, _) in traces {
            if let Some(v) = y.get(i) {
                lines.push(format!("{name}: {}", format_value(*v, unit, 4)));
            }
        }
        let text = lines.join("\n");
        let g = p.layout_no_wrap(text, FontId::monospace(11.0), theme::TEXT);
        let size = g.size() + vec2(12.0, 8.0);
        let mut at = m + vec2(14.0, 10.0);
        if at.x + size.x > rect.max.x {
            at.x = m.x - size.x - 14.0;
        }
        if at.y + size.y > rect.max.y {
            at.y = rect.max.y - size.y;
        }
        let r = Rect::from_min_size(at, size);
        p.rect_filled(r, 4.0, theme::RIBBON);
        p.rect_stroke(
            r,
            4.0,
            Stroke::new(1.0, theme::RIBBON_LINE),
            egui::StrokeKind::Inside,
        );
        p.galley(at + vec2(6.0, 4.0), g, theme::TEXT);
    }
}
