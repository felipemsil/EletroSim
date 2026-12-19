//! Tela de carregamento: à esquerda, numa placa quadriculada, um circuito (fonte, resistor, chave,
//! capacitor e LED) vai sendo desenhado e, no fim, liga: o LED acende e os fios ganham a cor da
//! tensão. À direita, o logo, o nome, a etapa atual e uma barra fina de progresso.
use crate::library::Library;
use crate::symbol::{self, LiveState, Placement, View};
use crate::{logo, theme};
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, TextureHandle, pos2, vec2,
};
use std::collections::HashMap;

/// Tamanho da janela enquanto a tela de carregamento aparece.
pub const SIZE: [f32; 2] = [640.0, 360.0];
/// Tempo mínimo na tela (um clique pula).
pub const MIN_SECONDS: f32 = 1.6;

const C_BACK: Color32 = theme::hex(0x1b2129);
const C_BOARD: Color32 = theme::hex(0x18202a);
const C_TEXT: Color32 = theme::hex(0xeceff3);
const C_MUTED: Color32 = theme::hex(0x96a0ad);
const C_TRACK: Color32 = theme::hex(0x303844);

/// Etapas mostradas conforme o progresso avança (a última pode virar "Abrindo <arquivo>").
pub const STEPS: [&str; 5] = [
    "Iniciando",
    "Carregando a biblioteca de componentes",
    "Preparando o simulador",
    "Lendo preferências",
    "Abrindo o projeto",
];

pub fn step_name(progress: f32) -> &'static str {
    STEPS[((progress * STEPS.len() as f32) as usize).min(STEPS.len() - 1)]
}

/// Textura do logo (quadrado laranja com o E), para desenhar sobre a tela escura.
pub fn logo_texture(ctx: &egui::Context) -> TextureHandle {
    let side = 192;
    let image = egui::ColorImage::from_rgba_unmultiplied([side, side], &logo::rgba(side as u32));
    ctx.load_texture("logo-eletrosim", image, egui::TextureOptions::LINEAR)
}

/// Fios do circuito na ordem em que são desenhados (coordenadas do esquema).
const TRACES: [&[(f32, f32)]; 6] = [
    &[(50.0, 140.0), (50.0, 70.0), (100.0, 70.0)],
    &[(160.0, 70.0), (200.0, 70.0)],
    &[(260.0, 70.0), (290.0, 70.0), (290.0, 110.0)],
    &[(290.0, 170.0), (290.0, 250.0), (50.0, 250.0), (50.0, 200.0)],
    &[(180.0, 70.0), (180.0, 140.0)],
    &[(180.0, 180.0), (180.0, 250.0)],
];

/// Peças: (id, x, y, rotação, fração do traçado em que aparecem)
const PARTS: [(&str, f32, f32, i32, f32); 6] = [
    ("fonte_dc", 50.0, 170.0, 0, 0.02),
    ("resistor", 130.0, 70.0, 0, 0.16),
    ("chave", 230.0, 70.0, 0, 0.28),
    ("led", 290.0, 140.0, 90, 0.42),
    ("terra", 50.0, 250.0, 0, 0.70),
    ("capacitor", 180.0, 160.0, 90, 0.86),
];

/// Desenha a tela inteira em `rect` (pensada para 640 × 360).
pub fn paint(
    p: &egui::Painter,
    rect: Rect,
    progress: f32,
    step: &str,
    logo: &TextureHandle,
    lib: &Library,
) {
    let progress = progress.clamp(0.0, 1.0);
    p.rect_filled(rect, 0.0, C_BACK);
    let left = Rect::from_min_size(rect.min, vec2(rect.width() * 0.52, rect.height()));
    p.rect_filled(left, 0.0, C_BOARD);
    // placa quadriculada
    let grid = 10.0;
    let mut i = 0;
    let mut x = left.min.x;
    while x <= left.max.x {
        let c = if i % 5 == 0 {
            theme::hex(0x26313e)
        } else {
            theme::hex(0x1e2731)
        };
        p.line_segment(
            [pos2(x, left.min.y), pos2(x, left.max.y)],
            Stroke::new(1.0, c),
        );
        x += grid;
        i += 1;
    }
    i = 0;
    let mut y = left.min.y;
    while y <= left.max.y {
        let c = if i % 5 == 0 {
            theme::hex(0x26313e)
        } else {
            theme::hex(0x1e2731)
        };
        p.line_segment(
            [pos2(left.min.x, y), pos2(left.max.x, y)],
            Stroke::new(1.0, c),
        );
        y += grid;
        i += 1;
    }
    let view = View {
        origin: left.min + vec2(-3.0, 22.0),
        zoom: 1.0,
    };
    let on = progress >= 0.93;
    // fios: traçados em sequência; no fim, com a cor da tensão (+ vermelho, terra cinza)
    let draw = (progress / 0.9).min(1.0);
    let lengths: Vec<f32> = TRACES
        .iter()
        .map(|t| t.windows(2).map(|w| (pt(w[1]) - pt(w[0])).length()).sum())
        .collect();
    let total: f32 = lengths.iter().sum();
    let mut remaining = total * draw;
    for (k, trace) in TRACES.iter().enumerate() {
        if remaining <= 0.0 {
            break;
        }
        let color = if on {
            match k {
                0 | 1 => theme::voltage_color(9.0, 9.0),
                2 | 4 => theme::voltage_color(5.5, 9.0),
                _ => theme::voltage_color(0.0, 9.0),
            }
        } else {
            theme::WIRE
        };
        let mut drawn: Vec<Pos2> = vec![view.to_screen(trace[0].0, trace[0].1)];
        for w in trace.windows(2) {
            let l = (pt(w[1]) - pt(w[0])).length();
            let (a, b) = (
                view.to_screen(w[0].0, w[0].1),
                view.to_screen(w[1].0, w[1].1),
            );
            if remaining >= l {
                drawn.push(b);
                remaining -= l;
            } else {
                drawn.push(a + (b - a) * (remaining / l));
                remaining = 0.0;
                break;
            }
        }
        p.add(Shape::line(drawn, Stroke::new(2.0, color)));
    }
    if draw >= 1.0 {
        for (x, y) in [(180.0, 70.0), (180.0, 250.0)] {
            p.circle_filled(
                view.to_screen(x, y),
                3.2,
                if on && y < 100.0 {
                    theme::voltage_color(5.5, 9.0)
                } else if on {
                    theme::V_ZERO
                } else {
                    theme::WIRE
                },
            );
        }
    }
    for (id, x, y, rot, at) in PARTS {
        if draw < at {
            continue;
        }
        let Ok(cd) = lib.get(id) else { continue };
        let mut params: HashMap<String, String> = cd.default_params().into_iter().collect();
        if id == "fonte_dc" {
            params.insert("V".into(), "9".into());
        }
        let mut live = None;
        if id == "led" && on {
            let mut l = LiveState::default();
            l.glows.insert(
                String::new(),
                (
                    ((progress - 0.93) / 0.07).clamp(0.2, 1.0),
                    symbol::color_from(Some("vermelho"), theme::STROKE),
                ),
            );
            live = Some(l);
        }
        let closed = (id == "chave").then_some(on);
        let alpha = ((draw - at) / 0.06).clamp(0.0, 1.0);
        symbol::draw_symbol(
            p,
            &view,
            cd,
            &params,
            &Placement {
                x,
                y,
                rotation: rot,
                mirror: false,
            },
            None,
            live.as_ref(),
            closed,
            alpha,
        );
    }
    // lado direito: logo, nome, etapa e barra
    let tx = left.max.x + 34.0;
    let side = 64.0;
    p.image(
        logo.id(),
        Rect::from_min_size(pos2(tx, rect.min.y + 34.0), vec2(side, side)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    p.text(
        pos2(tx, rect.min.y + 112.0),
        Align2::LEFT_TOP,
        "EletroSim",
        FontId::proportional(30.0),
        C_TEXT,
    );
    p.text(
        pos2(tx + 1.0, rect.min.y + 152.0),
        Align2::LEFT_TOP,
        "Simulação de circuitos eletrônicos",
        FontId::proportional(13.5),
        C_MUTED,
    );
    let bar_w = rect.max.x - tx - 34.0;
    let step = elide(p, step, bar_w, 12.0);
    p.text(
        pos2(tx + 1.0, rect.max.y - 66.0),
        Align2::LEFT_TOP,
        step,
        FontId::proportional(12.0),
        C_TEXT,
    );
    let bar = Rect::from_min_size(pos2(tx, rect.max.y - 42.0), vec2(bar_w, 3.0));
    p.rect_filled(bar, 1.5, C_TRACK);
    if progress > 0.0 {
        p.rect_filled(
            Rect::from_min_size(bar.min, vec2(bar.width() * progress, bar.height())),
            1.5,
            theme::ACCENT,
        );
    }
    let version = format!("versão {}", env!("CARGO_PKG_VERSION"));
    p.text(
        pos2(rect.max.x - 34.0, rect.max.y - 22.0),
        Align2::RIGHT_CENTER,
        version,
        FontId::proportional(10.5),
        C_MUTED,
    );
    p.rect_stroke(
        rect.shrink(0.5),
        0.0,
        Stroke::new(1.0, theme::hex(0x3c4654)),
        StrokeKind::Inside,
    );
}

fn pt(a: (f32, f32)) -> Pos2 {
    pos2(a.0, a.1)
}

/// Corta o texto com reticências para caber em `width` (nomes de arquivo longos).
pub fn elide(p: &egui::Painter, text: &str, width: f32, size: f32) -> String {
    let fits = |t: &str| {
        p.layout_no_wrap(t.to_owned(), FontId::proportional(size), C_TEXT)
            .size()
            .x
            <= width
    };
    if fits(text) {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while chars.len() > 1 {
        chars.pop();
        let t: String = chars.iter().collect::<String>() + "…";
        if fits(&t) {
            return t;
        }
    }
    "…".to_owned()
}
