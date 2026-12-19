//! Logo do EletroSim: o "E" laranja em dobradura de papel da imagem de referência do Felipe, no mesmo
//! padrão do logo do PneumaCAD: letra branca num quadrado de cantos arredondados (aqui laranja), com
//! "SIM" embaixo. A letra tem três barras, a de cima e a de baixo inclinadas, uma faixa diagonal que
//! separa a haste da barra do meio e duas dobras mais escuras.
//!
//! Redesenhada por geometria a partir da imagem (coordenadas em pixels da referência, 322 × 312) e
//! rasterizada sem dependências, para o ícone da janela, a tela de carregamento e os arquivos .ico.

/// Laranja da letra e laranja-escuro das dobras (cores da referência).
pub const ORANGE: [u8; 3] = [0xf7, 0xa1, 0x11];
pub const FOLD: [u8; 3] = [0xd6, 0x78, 0x09];
/// Branco da letra no logo e laranja-claro das dobras sobre o laranja.
pub const WHITE: [u8; 3] = [0xff, 0xff, 0xff];
pub const LIGHT_FOLD: [u8; 3] = [0xfd, 0xd9, 0x9b];
/// Aba dobrada do ícone de arquivo.
pub const CORNER: [u8; 3] = [0x8a, 0x4b, 0x05];

/// Dobra de cima (logo abaixo da barra de cima, sobre a haste) e de baixo (onde a haste vira a barra de baixo).
const FOLD_TOP: [(f32, f32); 3] = [(42.0, 85.0), (98.0, 85.0), (98.0, 97.0)];
const FOLD_BOTTOM: [(f32, f32); 3] = [(98.0, 224.0), (116.0, 224.0), (98.0, 280.0)];

fn in_triangle(p: (f32, f32), t: &[(f32, f32); 3]) -> bool {
    let s = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
        (a.0 - c.0) * (b.1 - c.1) - (b.0 - c.0) * (a.1 - c.1)
    };
    let (d1, d2, d3) = (s(p, t[0], t[1]), s(p, t[1], t[2]), s(p, t[2], t[0]));
    !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
}

/// Contorno do E em coordenadas da referência.
fn letter(x: f32, y: f32) -> bool {
    // barra de cima: paralelogramo com a esquerda a 45° e a direita mais íngreme
    let top =
        (28.0..=85.0).contains(&y) && x >= 128.0 - y && x <= 259.0 - 0.70 * (y - 28.0) && x >= 42.0;
    // haste, com a faixa diagonal que a separa da barra do meio
    let stem = (42.0..=98.0).contains(&x)
        && (85.0..=224.0).contains(&y)
        && !(192.0 < x + y && x + y < 225.0);
    // barra do meio: a ponta esquerda desce pela faixa diagonal até a haste
    let middle = (126.0..=182.0).contains(&y) && x >= 225.0 - y && x <= 216.0;
    // barra de baixo: canto de baixo à esquerda chanfrado e direita inclinada para fora
    let bottom =
        (224.0..=280.0).contains(&y) && x >= 42.0 + (y - 224.0) && x <= 221.0 + 0.73 * (y - 224.0);
    top || stem || middle || bottom
}

/// Cor do E no ponto (x, y) da caixa de 100 × 100, ou nada fora da letra.
pub fn sample(x: f32, y: f32) -> Option<[u8; 3]> {
    // a caixa de 100 cobre 270 px da referência, centrada na letra
    let (x, y) = (152.0 + (x - 50.0) * 2.7, 154.0 + (y - 50.0) * 2.7);
    if !letter(x, y) {
        return None;
    }
    if in_triangle((x, y), &FOLD_TOP) || in_triangle((x, y), &FOLD_BOTTOM) {
        Some(FOLD)
    } else {
        Some(ORANGE)
    }
}

/// Letra na caixa de 100, com `k` de escala em torno de (cx, cy): branca, com dobras laranja-claras.
fn white_letter(x: f32, y: f32, k: f32, cx: f32, cy: f32) -> Option<[u8; 3]> {
    sample((x - cx) / k + 50.0, (y - cy) / k + 50.0)
        .map(|c| if c == FOLD { LIGHT_FOLD } else { WHITE })
}

/// Quadrado laranja de cantos arredondados que ocupa a caixa de 100 × 100.
fn rounded_square(x: f32, y: f32) -> bool {
    let r = 22.0;
    let (cx, cy) = (x.clamp(r, 100.0 - r), y.clamp(r, 100.0 - r));
    (0.0..=100.0).contains(&x)
        && (0.0..=100.0).contains(&y)
        && (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

/// Letras "SIM" em traço reto, com o canto de cima à esquerda chanfrado como o "CAD" do PneumaCAD.
fn sim(x: f32, y: f32) -> bool {
    let (y0, h, w, t, gap, c) = (68.5, 14.0, 12.0, 3.4, 4.0, 3.6);
    let y1 = y0 + h;
    if !(y0..=y1).contains(&y) {
        return false;
    }
    let x0 = 50.0 - (3.0 * w + 2.0 * gap) / 2.0;
    let i = ((x - x0) / (w + gap)).floor();
    if !(0.0..3.0).contains(&i) {
        return false;
    }
    let l = x0 + i * (w + gap);
    let r = l + w;
    if x > r {
        return false;
    }
    let mid = y0 + h / 2.0;
    let chamfer = (x - l) + (y - y0) >= c;
    match i as u8 {
        // S: barras de cima, do meio e de baixo; meia haste à esquerda em cima e à direita embaixo
        0 => {
            let bar = y <= y0 + t || (y >= mid - t / 2.0 && y <= mid + t / 2.0) || y >= y1 - t;
            let upper_left = y <= mid && x <= l + t;
            let lower_right = y >= mid && x >= r - t;
            (bar || upper_left || lower_right) && chamfer && (r - x) + (y1 - y) >= c
        }
        // I: haste no meio com barras em cima e embaixo
        1 => {
            let cx = (l + r) / 2.0;
            (y <= y0 + t || y >= y1 - t || (x - cx).abs() <= t / 2.0) && chamfer
        }
        // M: duas pernas, barra de cima e a perna do meio até pouco depois da metade
        _ => {
            let cx = (l + r) / 2.0;
            let legs = x <= l + t || x >= r - t;
            let top = y <= y0 + t;
            let center = (x - cx).abs() <= t / 2.0 && y <= y0 + h * 0.62;
            (legs || top || center) && chamfer
        }
    }
}

/// Logo do app: quadrado laranja de cantos arredondados com o E branco e "SIM" embaixo (caixa de 100 × 100).
pub fn badge(x: f32, y: f32) -> Option<[u8; 3]> {
    if !rounded_square(x, y) {
        return None;
    }
    if sim(x, y) {
        return Some(WHITE);
    }
    Some(white_letter(x, y, 0.5, 50.0, 38.0).unwrap_or(ORANGE))
}

/// Logo nos ícones pequenos (até 24 px), onde "SIM" não daria para ler: só o E, maior.
pub fn badge_small(x: f32, y: f32) -> Option<[u8; 3]> {
    if !rounded_square(x, y) {
        return None;
    }
    Some(white_letter(x, y, 0.62, 50.0, 50.0).unwrap_or(ORANGE))
}

/// Ícone dos arquivos .esim: folha deitada no laranja do logo, canto de cima dobrado em marrom,
/// o E branco à esquerda e, à direita, o símbolo de uma fonte senoidal ligada a um fio.
pub fn document(x: f32, y: f32) -> Option<[u8; 3]> {
    let (x0, y0, x1, y1, fold) = (1.5, 17.0, 98.5, 83.0, 22.0);
    if !(x0..=x1).contains(&x) || !(y0..=y1).contains(&y) {
        return None;
    }
    // canto dobrado: corta o canto superior direito e desenha a aba
    if x > x1 - fold && y < y0 + fold {
        let d = (x - (x1 - fold)) + (y0 - y); // > 0 acima da diagonal do canto
        if d > 0.0 {
            return None;
        }
        return Some(CORNER);
    }
    if let Some(c) = white_letter(x, y, 0.52, 27.0, 52.0) {
        return Some(c);
    }
    // fonte senoidal: anel com uma onda dentro e terminal descendo até o fio
    let (mx, my, r, w) = (69.0, 47.0, 11.0, 3.0);
    let dist = ((x - mx).powi(2) + (y - my).powi(2)).sqrt();
    if (r - w..=r).contains(&dist) {
        return Some(WHITE);
    }
    let u = x - mx;
    if u.abs() <= 6.2 {
        let wave = my - 3.6 * (u / 6.2 * std::f32::consts::PI).sin();
        if (y - wave).abs() <= 1.7 {
            return Some(WHITE);
        }
    }
    if (mx - 1.5..=mx + 1.5).contains(&x) && (my + r - 0.5..=64.0).contains(&y) {
        return Some(WHITE);
    }
    // fio (traço grosso) e linha fina embaixo, pontas retas
    if (55.0..=92.0).contains(&x) && (62.5..=66.5).contains(&y) {
        return Some(WHITE);
    }
    if (55.0..=82.0).contains(&x) && (71.0..=73.0).contains(&y) {
        return Some(WHITE);
    }
    Some(ORANGE)
}

/// Rasteriza `f` (caixa de 100 × 100) em RGBA de `size` × `size`, com antisserrilhado 4 × 4.
pub fn render(size: u32, f: impl Fn(f32, f32) -> Option<[u8; 3]>) -> Vec<u8> {
    let n = 4;
    let s = size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for j in 0..size {
        for i in 0..size {
            let (mut r, mut g, mut b, mut a) = (0f32, 0f32, 0f32, 0f32);
            for sj in 0..n {
                for si in 0..n {
                    let x = (i as f32 + (si as f32 + 0.5) / n as f32) / s * 100.0;
                    let y = (j as f32 + (sj as f32 + 0.5) / n as f32) / s * 100.0;
                    if let Some(c) = f(x, y) {
                        r += c[0] as f32;
                        g += c[1] as f32;
                        b += c[2] as f32;
                        a += 1.0;
                    }
                }
            }
            if a > 0.0 {
                out.extend([
                    (r / a) as u8,
                    (g / a) as u8,
                    (b / a) as u8,
                    (a / (n * n) as f32 * 255.0).round() as u8,
                ]);
            } else {
                out.extend([0, 0, 0, 0]);
            }
        }
    }
    out
}

/// Logo do app em RGBA (sem "SIM" abaixo de 32 px).
pub fn rgba(size: u32) -> Vec<u8> {
    if size < 32 {
        render(size, badge_small)
    } else {
        render(size, badge)
    }
}

/// Só o E laranja (sem o quadrado), em RGBA: para a tela de carregamento e a página inicial.
pub fn letter_rgba(size: u32) -> Vec<u8> {
    render(size, sample)
}

/// Ícone dos arquivos .esim em RGBA.
pub fn document_rgba(size: u32) -> Vec<u8> {
    render(size, document)
}

/// Ícone da janela (barra de tarefas e Alt+Tab).
pub fn window_icon() -> eframe::egui::IconData {
    eframe::egui::IconData {
        rgba: rgba(128),
        width: 128,
        height: 128,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letra_tem_barras_faixa_e_dobras() {
        let at = |x: f32, y: f32| sample(50.0 + (x - 152.0) / 2.7, 50.0 + (y - 154.0) / 2.7);
        assert_eq!(at(70.0, 200.0), Some(ORANGE)); // haste
        assert_eq!(at(150.0, 50.0), Some(ORANGE)); // barra de cima
        assert_eq!(at(160.0, 150.0), Some(ORANGE)); // barra do meio
        assert_eq!(at(200.0, 250.0), Some(ORANGE)); // barra de baixo
        assert_eq!(at(80.0, 128.0), None); // faixa diagonal
        assert_eq!(at(150.0, 105.0), None); // vão entre as barras de cima e do meio
        assert_eq!(at(150.0, 205.0), None); // vão entre as barras do meio e de baixo
        assert_eq!(at(90.0, 89.0), Some(FOLD)); // dobra de cima
        assert_eq!(at(103.0, 240.0), Some(FOLD)); // dobra de baixo
        assert_eq!(at(50.0, 40.0), None); // canto chanfrado da barra de cima
        assert_eq!(at(45.0, 275.0), None); // canto chanfrado da barra de baixo
        let img = rgba(32);
        assert_eq!(img.len(), 32 * 32 * 4);
        assert_eq!(img[3], 0); // canto arredondado fica transparente
        assert_eq!(badge(50.0, 1.0), Some(ORANGE)); // borda do quadrado
        assert_eq!(badge(2.0, 2.0), None);
        assert_eq!(document(97.0, 18.0), None); // canto dobrado
        assert_eq!(document(85.0, 30.0), Some(CORNER)); // aba
        assert_eq!(document(5.0, 80.0), Some(ORANGE)); // folha
        assert_eq!(document(69.0 + 9.5, 47.0), Some(WHITE)); // anel da fonte
    }
}
