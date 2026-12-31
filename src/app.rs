//! Janela principal: cabeçalho com menu e abas, faixa de ferramentas, biblioteca de peças à
//! esquerda, esquema no centro, propriedades à direita, barra de estado e Página Inicial.
//! Mesmo padrão do PneumaCAD (tela de carregamento, registro de eventos, atualização pelo GitHub).
use crate::analysis::{self, OpReport, TranReport};
use crate::erc::{self, Issue, Level};
use crate::library::{ComponentDef, Library};
use crate::live::{self, Live};
use crate::netlist::{self, Connectivity, on_segment};
use crate::schematic::{GRID_DEFAULT, Instance, Point, Schematic, Wire};
use crate::symbol::{self, Placement, View};
use crate::units::format_value;
use crate::{export, logs, plot, recuperacao, splash, theme, update};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, KeyboardShortcut, Layout, Margin,
    Modifiers, PointerButton, Pos2, Rect, RichText, Sense, Shape, Stroke, TextEdit, Vec2, pos2,
    vec2,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const RECENTS_KEY: &str = "eletrosim_recentes";
const LAST_EXIT_KEY: &str = "eletrosim_ultima_saida";
const AUTO_UPDATE_KEY: &str = "eletrosim_atualizar_ao_abrir";
const LAST_CHECK_KEY: &str = "eletrosim_ultima_busca_de_versao";
/// Versão que a atualização estava instalando quando o app fechou (confere na próxima abertura).
const PENDING_UPDATE_KEY: &str = "eletrosim_atualizacao_pendente";
const MAX_RECENTS: usize = 12;
const GRID: i32 = GRID_DEFAULT;
const PIN_PX: f32 = 6.0;
const WIRE_PX: f32 = 5.0;
const MAX_UNDO: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Start,
    Editor,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Tool {
    Select,
    Wire,
    Place(String),
}

struct Doc {
    sch: Schematic,
    path: Option<PathBuf>,
    dirty: bool,
    undo: Vec<(String, Schematic)>,
    redo: Vec<(String, Schematic)>,
    pan: Vec2,
    zoom: f32,
    needs_fit: bool,
    sel_insts: BTreeSet<String>,
    sel_wires: BTreeSet<usize>,
    /// Trecho de fio escolhido com dois cliques: (fio, segmento).
    sel_seg: Option<(usize, usize)>,
    version: u64,
    conn: Option<(u64, Option<Connectivity>)>,
}

impl Doc {
    fn new(sch: Schematic, path: Option<PathBuf>) -> Doc {
        Doc {
            sch,
            path,
            dirty: false,
            undo: vec![],
            redo: vec![],
            pan: vec2(400.0, 300.0),
            zoom: 1.6,
            needs_fit: true,
            sel_insts: BTreeSet::new(),
            sel_wires: BTreeSet::new(),
            sel_seg: None,
            version: 0,
            conn: None,
        }
    }

    fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Sem título".into())
    }

    fn touched(&mut self) {
        self.version += 1;
        self.dirty = true;
    }

    fn commit(&mut self, label: &str, before: Schematic) {
        self.undo.push((label.to_string(), before));
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.touched();
    }

    fn clear_selection(&mut self) {
        self.sel_insts.clear();
        self.sel_wires.clear();
        self.sel_seg = None;
    }

    fn has_selection(&self) -> bool {
        !self.sel_insts.is_empty() || !self.sel_wires.is_empty()
    }

    fn connectivity(&mut self, lib: &Library) -> Option<&Connectivity> {
        if self.conn.as_ref().is_none_or(|(v, _)| *v != self.version) {
            self.conn = Some((
                self.version,
                netlist::build_connectivity(&self.sch, lib).ok(),
            ));
        }
        self.conn.as_ref().and_then(|(_, c)| c.as_ref())
    }
}

enum Drag {
    Move {
        start: Point,
        before: Schematic,
        moved: bool,
    },
    Box {
        start: Pos2,
    },
    Pan,
    /// Arraste de um trecho de fio (escolhido com dois cliques), na direção perpendicular a ele.
    Segment {
        wire: usize,
        seg: usize,
        start: Point,
        before: Schematic,
        horizontal: bool,
        moved: bool,
    },
}

struct WireDraft {
    points: Vec<Point>,
    horizontal_first: Option<bool>,
}

#[derive(Clone)]
enum Pending {
    New,
    Open,
    OpenPath(PathBuf),
    /// Executar o instalador baixado e fechar o app.
    Update(PathBuf),
    Quit,
}

struct TranDialog {
    tstop: String,
    step: String,
    uic: bool,
}

struct TranWindow {
    report: TranReport,
    hidden: BTreeSet<String>,
}

pub struct App {
    lib: Library,
    page: Page,
    doc: Option<Doc>,
    tool: Tool,
    place_rotation: i32,
    place_mirror: bool,
    /// Espaço segurado foi usado para arrastar a vista: ao soltar, não gira.
    space_panned: bool,
    draft: Option<WireDraft>,
    drag: Option<Drag>,
    clipboard: Option<(Vec<Instance>, Vec<Wire>)>,
    context: Option<(String, Pos2)>,
    palette_filter: String,
    focus_search: bool,
    live: Option<Live>,
    last_tick: Instant,
    held: Option<String>,
    /// (peça, botão, apertou?, ponto do clique no esquema)
    pending_interact: Vec<(String, u8, bool, Option<(f32, f32)>)>,
    /// tecla do teclado matricial que está apertada: (peça, parâmetro)
    held_key: Option<(String, String)>,
    /// pedidos de outros programas (Alpha IDE): ver `bridge`
    bridge: Option<std::sync::mpsc::Receiver<crate::bridge::Request>>,
    /// arquivos de firmware vigiados: recompilou → a simulação reinicia com o novo
    fw_watch: HashMap<PathBuf, Option<std::time::SystemTime>>,
    fw_checked: Instant,
    message: String,
    cursor: Point,
    recents: Vec<PathBuf>,
    recent_filter: String,
    /// miniaturas da galeria: arquivo → (data de modificação, esquema lido)
    thumbs: HashMap<PathBuf, (Option<std::time::SystemTime>, Option<Schematic>)>,
    examples: Vec<PathBuf>,
    log_open: bool,
    log_level: log::Level,
    log_search: String,
    log_entries: Vec<logs::Entry>,
    log_seen: u64,
    toasts: Vec<(logs::Entry, Instant)>,
    confirm: Option<Pending>,
    allow_close: bool,
    help_open: bool,
    crash_notice: Option<PathBuf>,
    /// Cópia automática desta sessão e quando ela foi gravada pela última vez.
    autosave: recuperacao::Sessao,
    autosave_at: Instant,
    autosave_hash: Option<u64>,
    /// Cópias deixadas por sessões que fecharam com erro.
    recoveries: Vec<recuperacao::Copia>,
    pending_update: Option<String>,
    updater: update::Updater,
    auto_update: bool,
    last_update_check: i64,
    edit_before: Option<Schematic>,
    ref_edit: String,
    startup_file: Option<PathBuf>,
    splash: Option<SplashState>,
    tran_dialog: Option<TranDialog>,
    tran_win: Option<TranWindow>,
    op_win: Option<OpReport>,
    erc_win: Option<Vec<Issue>>,
    bom_win: Option<Vec<(String, String, Vec<String>)>>,
    settings_open: bool,
    examples_open: bool,
    import_win: Option<ImportWin>,
    small_logo: egui::TextureHandle,
}

/// Peça escolhida em "Importar componente…": definição lida, erros e resultado das bancadas.
struct ImportWin {
    path: PathBuf,
    def: Option<ComponentDef>,
    errors: Vec<String>,
    tests: Vec<crate::testbench::TestOutcome>,
    replaces: Option<String>,
}

struct SplashState {
    start: Instant,
    logo: egui::TextureHandle,
}

/// Pasta dos exemplos: ao lado do programa (instalado) ou a do código-fonte.
fn examples_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.join("exemplos")));
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("exemplos");
    [exe, Some(dev)].into_iter().flatten().find(|d| d.is_dir())
}

fn list_examples() -> Vec<PathBuf> {
    let Some(dir) = examples_dir() else {
        return vec![];
    };
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "esim"))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn snap(w: (f32, f32)) -> Point {
    (
        ((w.0 / GRID as f32).round() as i32) * GRID,
        ((w.1 / GRID as f32).round() as i32) * GRID,
    )
}

/// Remove pontos repetidos e vértices colineares.
pub fn simplify(points: &[Point]) -> Vec<Point> {
    let mut pts: Vec<Point> = Vec::new();
    for &p in points {
        if pts.last() != Some(&p) {
            pts.push(p);
        }
    }
    let mut changed = true;
    while changed && pts.len() > 2 {
        changed = false;
        for i in 1..pts.len() - 1 {
            let ((x0, y0), (x1, y1), (x2, y2)) = (pts[i - 1], pts[i], pts[i + 1]);
            if (x1 - x0) as i64 * (y2 - y1) as i64 - (y1 - y0) as i64 * (x2 - x1) as i64 == 0
                && (x1 - x0) as i64 * (x2 - x1) as i64 + (y1 - y0) as i64 * (y2 - y1) as i64 >= 0
            {
                pts.remove(i);
                changed = true;
                break;
            }
        }
    }
    pts
}

/// Caminho ortogonal de `a` até `b` (um canto no máximo).
pub fn route(a: Point, b: Point, horizontal_first: bool) -> Vec<Point> {
    if a.0 == b.0 || a.1 == b.1 {
        return vec![a, b];
    }
    let corner = if horizontal_first {
        (b.0, a.1)
    } else {
        (a.0, b.1)
    };
    vec![a, corner, b]
}

/// Grupos de pinos ligados entre si (cada rede vira um conjunto de "ref.pino").
fn pin_groups(sch: &Schematic, lib: &Library) -> Option<Vec<BTreeSet<String>>> {
    let c = netlist::build_connectivity(sch, lib).ok()?;
    let mut by_net: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for ((r, p), n) in &c.pin_net {
        by_net.entry(n.as_str()).or_default().insert(format!("{r}.{p}"));
    }
    Some(by_net.into_values().collect())
}

/// Caminhos possíveis para levar a ponta de um fio de um pino até o vizinho dela: em L para um lado
/// ou para o outro, ou saindo um pouco do pino antes de dobrar.
fn end_candidates(points: &[Point], first: bool, new: Point) -> Vec<Vec<Point>> {
    let next = if first { points[1] } else { points[points.len() - 2] };
    let mut out = Vec::new();
    let mut push = |path: Vec<Point>| {
        let mut pts = points.to_vec();
        let mut path = path;
        path.pop();
        if first {
            pts.splice(0..1, path);
        } else {
            path.reverse();
            let n = pts.len();
            pts.splice(n - 1..n, path);
        }
        let pts = simplify(&pts);
        if !out.contains(&pts) {
            out.push(pts);
        }
    };
    let hfirst = (next.0 - new.0).abs() >= (next.1 - new.1).abs();
    push(route(new, next, hfirst));
    push(route(new, next, !hfirst));
    for k in [1, 2, 3] {
        let d = k * GRID;
        for stub in [(new.0 + d, new.1), (new.0 - d, new.1), (new.0, new.1 + d), (new.0, new.1 - d)] {
            for h in [true, false] {
                let mut path = vec![new];
                path.extend(route(stub, next, h));
                push(path);
            }
        }
    }
    out
}

/// Procura na grade um caminho ortogonal de `from` até `to` que não passe por dentro das peças, não
/// corra por cima de outro fio, não pare num canto de fio nem num pino; cruzar um fio em ângulo reto pode.
/// Prefere o caminho mais curto com menos cantos.
fn route_around(sch: &Schematic, lib: &Library, from: Point, to: Point, skip_wire: usize) -> Option<Vec<Point>> {
    use std::collections::BinaryHeap;
    let g = GRID;
    let margin = 12 * g;
    let (x0, x1) = (from.0.min(to.0) - margin, from.0.max(to.0) + margin);
    let (y0, y1) = (from.1.min(to.1) - margin, from.1.max(to.1) + margin);
    let inside = |p: Point| p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1;
    // 1: proibido; 2: fio horizontal passa; 4: fio vertical passa
    let mut cell: HashMap<Point, u8> = HashMap::new();
    for inst in &sch.instances {
        let Ok(cd) = lib.get(&inst.part) else { continue };
        let pins = inst.pin_positions(cd);
        for (_, p) in &pins {
            if *p != to && *p != from {
                *cell.entry(*p).or_default() |= 1;
            }
        }
        // corpo da peça: os pontos de dentro da caixa (placas com pinos por dentro ficam livres)
        let (bx, by, bw, bh) = cd.bbox();
        let local_in = |x: f32, y: f32| x > bx && x < bx + bw && y > by && y < by + bh;
        if cd.pins.iter().any(|p| local_in(p.x as f32, p.y as f32)) {
            continue;
        }
        let corners = [(bx, by), (bx + bw, by), (bx, by + bh), (bx + bw, by + bh)].map(|(x, y)| {
            let (dx, dy) = crate::schematic::transform_point(x, y, inst.rotation, inst.mirror);
            (inst.x as f32 + dx, inst.y as f32 + dy)
        });
        let (ax, bx2) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(c.0), b.max(c.0)));
        let (ay, by2) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(c.1), b.max(c.1)));
        let mut x = ((ax / g as f32).floor() as i32) * g;
        while (x as f32) <= bx2 {
            let mut y = ((ay / g as f32).floor() as i32) * g;
            while (y as f32) <= by2 {
                if (x as f32) > ax && (x as f32) < bx2 && (y as f32) > ay && (y as f32) < by2 && (x, y) != to {
                    *cell.entry((x, y)).or_default() |= 1;
                }
                y += g;
            }
            x += g;
        }
    }
    for (wi, w) in sch.wires.iter().enumerate() {
        if wi == skip_wire {
            continue;
        }
        for p in &w.points {
            if *p != to {
                *cell.entry(*p).or_default() |= 1;
            }
        }
        for (a, b) in w.segments() {
            let (dx, dy) = ((b.0 - a.0).signum() * g, (b.1 - a.1).signum() * g);
            if dx != 0 && dy != 0 {
                continue;
            }
            let bit = if dy == 0 { 2 } else { 4 };
            let mut p = a;
            while p != b {
                p = (p.0 + dx, p.1 + dy);
                if p != to {
                    *cell.entry(p).or_default() |= bit;
                }
            }
        }
    }
    let dirs = [(g, 0), (-g, 0), (0, g), (0, -g)];
    // estado: ponto e direção de chegada (0..4, 4 = início)
    let h = |p: Point| ((p.0 - to.0).abs() + (p.1 - to.1).abs()) as i64;
    let mut best: HashMap<(Point, usize), i64> = HashMap::new();
    let mut prev: HashMap<(Point, usize), (Point, usize)> = HashMap::new();
    let mut heap = BinaryHeap::new();
    heap.push(std::cmp::Reverse((h(from), 0i64, from, 4usize)));
    best.insert((from, 4), 0);
    let mut end = None;
    let mut steps = 0;
    while let Some(std::cmp::Reverse((_, cost, p, d))) = heap.pop() {
        if p == to {
            end = Some((p, d));
            break;
        }
        steps += 1;
        if steps > 40_000 {
            break;
        }
        if best.get(&(p, d)).is_some_and(|&c| c < cost) {
            continue;
        }
        let here = cell.get(&p).copied().unwrap_or(0);
        for (nd, (dx, dy)) in dirs.iter().enumerate() {
            // sobre um fio cruzado não dá para virar
            if here & 6 != 0 && p != from && d != 4 && nd != d {
                continue;
            }
            let q = (p.0 + dx, p.1 + dy);
            if !inside(q) {
                continue;
            }
            let c = cell.get(&q).copied().unwrap_or(0);
            if c & 1 != 0 {
                continue;
            }
            let horizontal = *dy == 0;
            if (horizontal && c & 2 != 0) || (!horizontal && c & 4 != 0) {
                continue;
            }
            let turn = if d != 4 && d != nd { 3 * g as i64 } else { 0 };
            let nc = cost + g as i64 + turn;
            if best.get(&(q, nd)).is_none_or(|&b| nc < b) {
                best.insert((q, nd), nc);
                prev.insert((q, nd), (p, d));
                heap.push(std::cmp::Reverse((nc + h(q), nc, q, nd)));
            }
        }
    }
    let mut cur = end?;
    let mut pts = vec![cur.0];
    while let Some(&pr) = prev.get(&cur) {
        pts.push(pr.0);
        cur = pr;
    }
    pts.reverse();
    Some(simplify(&pts))
}

/// Depois de girar ou espelhar: cada fio preso num pino que mudou de lugar vai junto com ele, por um
/// caminho que desvia das peças e dos outros fios. Devolve falso se as ligações não ficaram iguais às
/// de antes (aí quem chamou desfaz o giro).
fn follow_pins_checked(sch: &mut Schematic, lib: &Library, before: &Schematic, moved: &HashMap<Point, Point>) -> bool {
    if moved.is_empty() {
        return true;
    }
    let Some(want) = pin_groups(before, lib) else {
        follow_pins(&mut sch.wires, moved);
        return true;
    };
    let mut want_sorted = want.clone();
    want_sorted.sort();
    // 1) solta todas as pontas que estavam nos pinos antigos, cada uma até o próximo ponto do fio
    //    (ou até o T mais perto, se outro fio ou pino encostava no primeiro trecho)
    let pin_pts: Vec<Point> = sch
        .instances
        .iter()
        .filter_map(|i| lib.get(&i.part).ok().map(|cd| i.pin_positions(cd)))
        .flatten()
        .map(|(_, p)| p)
        .collect();
    let mut jobs: Vec<(usize, bool, Point, Point)> = Vec::new();
    for wi in 0..sch.wires.len() {
        for first in [true, false] {
            let w = &sch.wires[wi].points;
            if w.len() < 2 {
                continue;
            }
            let end = if first { w[0] } else { *w.last().unwrap() };
            let Some(&new) = moved.get(&end) else { continue };
            // anda pelo fio a partir dessa ponta até o primeiro ponto em que outra coisa encosta
            // (um T, um pino); dali para a frente o fio fica, e dali até o pino novo ele é refeito
            let mut path: Vec<Point> = w.clone();
            if !first {
                path.reverse();
            }
            let others: Vec<&Wire> = before.wires.iter().enumerate().filter(|(k, _)| *k != wi).map(|(_, o)| o).collect();
            let is_touch = |p: Point, vertex: bool| -> bool {
                if moved.contains_key(&p) {
                    return false;
                }
                pin_pts.contains(&p)
                    || others.iter().any(|o| {
                        o.points.contains(&p) || (vertex && o.segments().any(|(a, b)| on_segment(p, a, b)))
                    })
            };
            let mut cut: Option<(usize, Point)> = None;
            'busca: for k in 0..path.len() - 1 {
                let (a, b) = (path[k], path[k + 1]);
                let mut hits: Vec<Point> = others
                    .iter()
                    .flat_map(|o| o.points.iter().copied())
                    .chain(pin_pts.iter().copied())
                    .filter(|p| *p != a && *p != b && !moved.contains_key(p) && on_segment(*p, a, b))
                    .collect();
                if is_touch(b, true) {
                    hits.push(b);
                }
                if let Some(h) = hits.into_iter().min_by_key(|p| (p.0 - a.0).abs() + (p.1 - a.1).abs()) {
                    cut = Some((k, h));
                    break 'busca;
                }
            }
            let (k, anchor) = cut.unwrap_or((path.len() - 2, *path.last().unwrap()));
            let mut keep = vec![anchor];
            keep.extend(path[k + 1..].iter().copied().filter(|p| *p != anchor));
            if !first {
                keep.reverse();
            }
            let pts = &mut sch.wires[wi].points;
            *pts = simplify(&keep);
            jobs.push((wi, first, new, anchor));
        }
    }
    // pino que encostava direto em outro pino, ou num fio que passava por ele sem terminar ali:
    // ganha um fio novo do lugar antigo até o novo
    let moving_pins: BTreeSet<Point> = moved.keys().copied().collect();
    for (&old_p, &new_p) in moved {
        let other_pin = before
            .instances
            .iter()
            .filter_map(|i| lib.get(&i.part).ok().map(|cd| i.pin_positions(cd)))
            .flatten()
            .filter(|(_, p)| *p == old_p)
            .count()
            > 1;
        let through = before.wires.iter().any(|w| {
            w.points.len() >= 2
                && w.points[0] != old_p
                && *w.points.last().unwrap() != old_p
                && w.segments().any(|(a, b)| on_segment(old_p, a, b))
        });
        if (other_pin || through) && !moving_pins.contains(&new_p) {
            sch.wires.push(Wire { points: vec![old_p] });
            jobs.push((sch.wires.len() - 1, true, new_p, old_p));
        }
    }
    // 2) liga cada ponta ao pino novo: primeiro pelo caminho que desvia, depois em L
    let merges = |s: &Schematic| -> bool {
        let Some(now) = pin_groups(s, lib) else { return true };
        now.iter().any(|g| want.iter().filter(|w| !w.is_disjoint(g)).count() > 1)
    };
    for (wi, first, new, anchor) in jobs {
        let rest = sch.wires[wi].points.clone();
        let join = |path: Vec<Point>| -> Vec<Point> {
            let mut path = path;
            let mut r = rest.clone();
            if first {
                path.pop();
                path.extend(r);
                despike(&simplify(&path))
            } else {
                path.reverse();
                r.pop();
                r.extend(path);
                despike(&simplify(&r))
            }
        };
        let mut cands = Vec::new();
        if let Some(path) = route_around(sch, lib, new, anchor, wi) {
            cands.push(join(path));
        }
        let hfirst = (anchor.0 - new.0).abs() >= (anchor.1 - new.1).abs();
        cands.push(join(route(new, anchor, hfirst)));
        cands.push(join(route(new, anchor, !hfirst)));
        let mut chosen = None;
        for c in &cands {
            sch.wires[wi].points = c.clone();
            if !merges(sch) {
                chosen = Some(c.clone());
                break;
            }
        }
        sch.wires[wi].points = chosen.unwrap_or_else(|| cands[0].clone());
    }
    pin_groups(sch, lib).is_some_and(|mut g| {
        g.sort();
        g == want_sorted
    })
}

/// Tira as pontas em que o fio volta por cima de si mesmo (ida e volta na mesma reta).
fn despike(points: &[Point]) -> Vec<Point> {
    let mut pts = points.to_vec();
    let mut changed = true;
    while changed && pts.len() > 2 {
        changed = false;
        for i in 1..pts.len() - 1 {
            let (a, b, c) = (pts[i - 1], pts[i], pts[i + 1]);
            let cross = (b.0 - a.0) as i64 * (c.1 - b.1) as i64 - (b.1 - a.1) as i64 * (c.0 - b.0) as i64;
            let dot = (b.0 - a.0) as i64 * (c.0 - b.0) as i64 + (b.1 - a.1) as i64 * (c.1 - b.1) as i64;
            if cross == 0 && dot < 0 {
                pts.remove(i);
                changed = true;
                break;
            }
        }
    }
    simplify(&pts)
}

/// Versão simples, sem conferir as redes: a ponta segue o pino e o fio ganha um canto.
fn follow_pins(wires: &mut [Wire], moved: &HashMap<Point, Point>) {
    for w in wires.iter_mut() {
        if w.points.len() < 2 {
            continue;
        }
        for first in [true, false] {
            let end = if first { w.points[0] } else { *w.points.last().unwrap() };
            if let Some(&q) = moved.get(&end) {
                w.points = end_candidates(&w.points, first, q).remove(0);
            }
        }
    }
}

/// Leva a ponta de um fio para `new`, mantendo o fio ortogonal.
fn stretch_end(points: &mut Vec<Point>, first: bool, new: Point) {
    if points.len() < 2 {
        return;
    }
    let (end, next) = if first {
        (points[0], points[1])
    } else {
        (points[points.len() - 1], points[points.len() - 2])
    };
    let horizontal = end.1 == next.1;
    // O trecho preso à ponta fixa mantém a direção; o canto fica do lado que se moveu.
    let mut path = route(new, next, !horizontal);
    path.pop();
    if first {
        points.splice(0..1, path);
    } else {
        path.reverse();
        let n = points.len();
        points.splice(n - 1..n, path);
    }
    *points = simplify(points);
}

fn dist_to_segment(p: (f32, f32), a: Point, b: Point) -> f32 {
    let (ax, ay, bx, by) = (a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32);
    let (dx, dy) = (bx - ax, by - ay);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p.0 - ax) * dx + (p.1 - ay) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (cx, cy) = (ax + t * dx, ay + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

fn placement(inst: &Instance) -> Placement {
    Placement {
        x: inst.x as f32,
        y: inst.y as f32,
        rotation: inst.rotation,
        mirror: inst.mirror,
    }
}

/// Caixa (em coordenadas do esquema) do símbolo de uma peça.
fn world_box(cd: &ComponentDef, inst: &Instance) -> (f32, f32, f32, f32) {
    let (x, y, w, h) = cd.bbox();
    let at = placement(inst);
    let a = at.map(x, y);
    let b = at.map(x + w, y + h);
    (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
}

/// Linhas de rótulo: referência e parâmetros visíveis que o símbolo não escreve sozinho.
fn label_lines(cd: &ComponentDef, inst: &Instance) -> Vec<(String, Color32)> {
    let mut lines = Vec::new();
    if !(cd.is_ground() || cd.net_label_param().is_some()) {
        lines.push((inst.ref_.clone(), theme::REF_TEXT));
    }
    for p in &cd.parameters {
        if !p.show {
            continue;
        }
        let Some(v) = inst.params.get(&p.name) else {
            continue;
        };
        let txt = symbol::format_param(cd, &p.name, v);
        let in_symbol = cd.symbol.iter().any(|s| {
            s.get("text")
                .is_some_and(|t| crate::library::value_text(t).contains(&format!("{{{}}}", p.name)))
        });
        if !txt.is_empty() && !in_symbol {
            lines.push((txt, theme::VALUE_TEXT));
        }
    }
    lines
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Vec<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        let mut style = (*cc.egui_ctx.global_style()).clone();
        style.spacing.item_spacing = vec2(6.0, 5.0);
        style.spacing.button_padding = vec2(8.0, 4.0);
        cc.egui_ctx.set_global_style(style);
        let recents: Vec<PathBuf> = cc
            .storage
            .and_then(|s| s.get_string(RECENTS_KEY))
            .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let last_exit: i64 = cc
            .storage
            .and_then(|s| s.get_string(LAST_EXIT_KEY))
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        let crash_notice = newest_crash_after(last_exit);
        let auto_update = cc
            .storage
            .and_then(|s| s.get_string(AUTO_UPDATE_KEY))
            .is_none_or(|t| t != "0");
        let mut last_update_check: i64 = cc
            .storage
            .and_then(|s| s.get_string(LAST_CHECK_KEY))
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        let mut updater = update::Updater::default();
        if cfg!(windows) && update::is_installed() {
            update::remove_leftovers();
        }
        // A última atualização entrou? Se o app abriu ainda na versão antiga, avisa.
        if let Some(v) = cc
            .storage
            .and_then(|s| s.get_string(PENDING_UPDATE_KEY))
            .filter(|v| !v.is_empty())
        {
            let now_v = update::parse_version(env!("CARGO_PKG_VERSION"));
            if update::parse_version(&v) > now_v {
                log::error!(target: "eletrosim::atualizacao", "A atualização para a {v} não foi instalada; ainda na {}", env!("CARGO_PKG_VERSION"));
                updater.notify_failure(format!(
                    "a versão {v} não foi instalada. Baixe o instalador e rode à mão."
                ));
            } else {
                log::info!(target: "eletrosim::atualizacao", "Atualização para a {v} instalada");
            }
        }
        let now = chrono::Local::now().timestamp();
        // Só a cópia instalada no Windows procura sozinha (a portátil fica como está).
        if cfg!(windows)
            && auto_update
            && update::is_installed()
            && now - last_update_check > update::CHECK_INTERVAL_S
        {
            let ctx = cc.egui_ctx.clone();
            updater.check(false, move || ctx.request_repaint());
            last_update_check = now;
        }
        let lib = Library::load_default();
        log::info!(target: "eletrosim", "EletroSim {} aberto; {} componentes na biblioteca", env!("CARGO_PKG_VERSION"), lib.parts.len());
        for e in &lib.errors {
            log::warn!(target: "eletrosim::biblioteca", "{e}");
        }
        let small_logo = {
            let side = 64;
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [side, side],
                &crate::logo::rgba(side as u32),
            );
            cc.egui_ctx
                .load_texture("logo-pequeno", image, egui::TextureOptions::LINEAR)
        };
        App {
            lib,
            page: Page::Start,
            doc: None,
            tool: Tool::Select,
            place_rotation: 0,
            place_mirror: false,
            space_panned: false,
            draft: None,
            drag: None,
            clipboard: None,
            context: None,
            palette_filter: String::new(),
            focus_search: false,
            live: None,
            last_tick: Instant::now(),
            held: None,
            pending_interact: vec![],
            held_key: None,
            bridge: {
                let c = cc.egui_ctx.clone();
                crate::bridge::start_server(move || c.request_repaint())
            },
            fw_watch: HashMap::new(),
            fw_checked: Instant::now(),
            message: "Pronto.".into(),
            cursor: (0, 0),
            recents,
            recent_filter: String::new(),
            thumbs: HashMap::new(),
            examples: list_examples(),
            log_open: false,
            log_level: log::Level::Info,
            log_search: String::new(),
            log_entries: vec![],
            log_seen: 0,
            toasts: vec![],
            confirm: None,
            allow_close: false,
            help_open: false,
            crash_notice,
            autosave: recuperacao::Sessao::nova(),
            autosave_at: Instant::now(),
            autosave_hash: None,
            recoveries: recuperacao::pendentes(),
            pending_update: None,
            updater,
            auto_update,
            last_update_check,
            edit_before: None,
            ref_edit: String::new(),
            startup_file: args.into_iter().find(|p| p.is_file()),
            splash: Some(SplashState {
                start: Instant::now(),
                logo: splash::logo_texture(&cc.egui_ctx),
            }),
            tran_dialog: None,
            tran_win: None,
            op_win: None,
            erc_win: None,
            bom_win: None,
            settings_open: false,
            examples_open: false,
            import_win: None,
            small_logo,
        }
    }

    /// Mostra a tela de carregamento; no fim abre o arquivo pedido e passa a janela para o modo normal.
    fn splash_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(state) = &self.splash else { return };
        let progress = state.start.elapsed().as_secs_f32() / splash::MIN_SECONDS;
        let last = splash::STEPS[splash::STEPS.len() - 1];
        let step = match (&self.startup_file, splash::step_name(progress.min(1.0))) {
            (Some(p), s) if s == last => format!(
                "Abrindo {}",
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            (None, s) if s == last => "Pronto".to_owned(),
            (_, name) => name.to_owned(),
        };
        let skip = ctx.input(|i| i.pointer.any_click() || i.key_pressed(Key::Escape));
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                let rect = ui.max_rect();
                splash::paint(ui.painter(), rect, progress, &step, &state.logo, &self.lib);
            });
        if progress < 1.15 && !skip {
            ctx.request_repaint();
            return;
        }
        self.splash = None;
        // A barra do app faz o papel da barra de título do Windows (sem decorações nativas).
        ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(vec2(900.0, 560.0)));
        // No Linux (X11) o limite máximo da janelinha fica preso depois de liberar o redimensionamento.
        ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(vec2(16384.0, 16384.0)));
        let monitor = ctx
            .input(|i| i.viewport().monitor_size)
            .filter(|m| m.x > 0.0 && m.y > 0.0);
        let size = monitor.map_or(vec2(1280.0, 800.0), |m| {
            vec2(1280.0f32.min(m.x * 0.9), 800.0f32.min(m.y * 0.85)).max(vec2(900.0, 560.0))
        });
        if let Some(m) = monitor {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(
                (((m - size) / 2.0).max(vec2(0.0, 0.0))).to_pos2(),
            ));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        // ELETROSIM_JANELA_TESTE: abre sem maximizar, para o teste da barra no Windows (CI)
        if std::env::var_os("ELETROSIM_JANELA_TESTE").is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        if let Some(p) = self.startup_file.take() {
            self.open_path(&p);
        }
        ctx.request_repaint();
    }

    // ------------------------------------------------------------------ arquivos

    fn set_message(&mut self, text: impl Into<String>) {
        self.message = text.into();
    }

    fn remember(&mut self, path: &Path) {
        self.recents.retain(|p| p != path);
        self.recents.insert(0, path.to_path_buf());
        self.recents.truncate(MAX_RECENTS);
    }

    fn is_dirty(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.dirty)
    }

    /// Pede confirmação se houver alterações não salvas; senão executa já.
    fn request(&mut self, ctx: &egui::Context, action: Pending) {
        if self.is_dirty() {
            self.confirm = Some(action);
        } else {
            self.run_pending(ctx, action);
        }
    }

    fn run_pending(&mut self, ctx: &egui::Context, action: Pending) {
        match action {
            Pending::New => {
                self.stop_sim();
                self.doc = Some(Doc::new(Schematic::default(), None));
                self.page = Page::Editor;
                self.tool = Tool::Select;
                log::info!(target: "eletrosim::arquivo", "Novo esquema");
                self.set_message("Esquema novo. Escolha uma peça na biblioteca à esquerda; clique num pino para puxar um fio.");
            }
            Pending::Open => {
                let mut dlg = rfd::FileDialog::new()
                    .set_title("Abrir esquema")
                    .add_filter("Esquema EletroSim", &["esim"])
                    .add_filter("Todos os arquivos", &["*"]);
                if let Some(dir) = self.recents.first().and_then(|p| p.parent()) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(p) = dlg.pick_file() {
                    self.open_path(&p);
                }
            }
            Pending::OpenPath(p) => self.open_path(&p),
            Pending::Update(path) => match update::run_installer(&path) {
                Ok(()) => {
                    self.pending_update = update::installer_version(&path);
                    log::info!(target: "eletrosim::atualizacao", "Instalador iniciado; fechando para atualizar");
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e) => {
                    log::error!(target: "eletrosim::atualizacao", "{e}");
                    self.updater.reset();
                    self.set_message(e);
                }
            },
            Pending::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn open_path(&mut self, path: &Path) {
        match Schematic::load(path) {
            Ok(sch) => {
                self.stop_sim();
                let missing = sch.missing_parts(&self.lib);
                let n = sch.instances.len();
                self.doc = Some(Doc::new(sch, Some(path.to_path_buf())));
                self.page = Page::Editor;
                self.tool = Tool::Select;
                self.draft = None;
                self.remember(path);
                log::info!(target: "eletrosim::arquivo", "Aberto {} ({n} peças)", path.display());
                if missing.is_empty() {
                    self.set_message(format!(
                        "{} aberto. F5 inicia a simulação.",
                        path.file_name()
                            .map(|n| n.to_string_lossy())
                            .unwrap_or_default()
                    ));
                } else {
                    let m = format!(
                        "Componentes que não estão na biblioteca: {}",
                        missing.join(", ")
                    );
                    log::warn!(target: "eletrosim::arquivo", "{m}");
                    self.set_message(m);
                }
            }
            Err(e) => {
                log::error!(target: "eletrosim::arquivo", "{e}");
                self.set_message(e);
            }
        }
    }

    fn save(&mut self, save_as: bool) -> bool {
        let Some(d) = self.doc.as_mut() else {
            return false;
        };
        let path = match (&d.path, save_as) {
            (Some(p), false) => p.clone(),
            _ => {
                let mut dlg = rfd::FileDialog::new()
                    .set_title("Salvar esquema")
                    .add_filter("Esquema EletroSim", &["esim"])
                    .set_file_name(format!("{}.esim", sanitize_name(&d.title())));
                if let Some(dir) = d
                    .path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .or_else(|| self.recents.first().and_then(|p| p.parent()))
                {
                    dlg = dlg.set_directory(dir);
                }
                match dlg.save_file() {
                    Some(p) if p.extension().is_none() => p.with_extension("esim"),
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        match d.sch.save(&path) {
            Ok(()) => {
                d.path = Some(path.clone());
                d.dirty = false;
                log::info!(target: "eletrosim::arquivo", "Salvo {}", path.display());
                self.remember(&path);
                self.set_message(format!("Salvo em {}", path.display()));
                true
            }
            Err(e) => {
                log::error!(target: "eletrosim::arquivo", "{e}");
                self.set_message(e);
                false
            }
        }
    }

    // ------------------------------------------------------------------ edição

    fn editing_locked(&mut self) -> bool {
        if self.live.is_some() {
            self.set_message("Pare a simulação (Shift+F5) para editar o esquema.");
            true
        } else {
            false
        }
    }

    fn set_tool(&mut self, tool: Tool) {
        if tool != Tool::Select && self.editing_locked() {
            return;
        }
        self.draft = None;
        self.drag = None;
        if let Tool::Place(id) = &tool {
            if let Ok(cd) = self.lib.get(id) {
                self.message = format!(
                    "{}: clique para colocar · Espaço ou R gira · M espelha · Esc termina",
                    cd.name
                );
            }
        } else if tool == Tool::Wire {
            self.message = "Fio: clique nos pontos; termina num pino ou noutro fio (ou com duplo clique / Enter). Esc cancela.".into();
        }
        self.tool = tool;
    }

    fn undo(&mut self) {
        if self.editing_locked() {
            return;
        }
        let Some(d) = self.doc.as_mut() else { return };
        if let Some((label, before)) = d.undo.pop() {
            let now = std::mem::replace(&mut d.sch, before);
            d.redo.push((label.clone(), now));
            d.clear_selection();
            d.touched();
            self.message = format!("Desfeito: {label}");
        }
    }

    fn redo(&mut self) {
        if self.editing_locked() {
            return;
        }
        let Some(d) = self.doc.as_mut() else { return };
        if let Some((label, after)) = d.redo.pop() {
            let now = std::mem::replace(&mut d.sch, after);
            d.undo.push((label.clone(), now));
            d.clear_selection();
            d.touched();
            self.message = format!("Refeito: {label}");
        }
    }

    fn delete_selection(&mut self) {
        if self.editing_locked() {
            return;
        }
        let Some(d) = self.doc.as_mut() else { return };
        if !d.has_selection() {
            return;
        }
        let before = d.sch.clone();
        let (ni, nw) = (d.sel_insts.len(), d.sel_wires.len());
        d.sch.instances.retain(|i| !d.sel_insts.contains(&i.ref_));
        let mut k = 0;
        d.sch.wires.retain(|_| {
            let keep = !d.sel_wires.contains(&k);
            k += 1;
            keep
        });
        d.clear_selection();
        d.commit("Apagar", before);
        self.message = format!("Apagado: {ni} peça(s), {nw} fio(s).");
    }

    fn rotate_selection(&mut self, mirror: bool) {
        if let Tool::Place(_) = self.tool {
            if mirror {
                self.place_mirror = !self.place_mirror;
            } else {
                self.place_rotation = (self.place_rotation + 90) % 360;
            }
            return;
        }
        if self.editing_locked() {
            return;
        }
        let Some(d) = self.doc.as_mut() else { return };
        if d.sel_insts.is_empty() {
            return;
        }
        let before = d.sch.clone();
        // pino antigo → pino novo, para os fios acompanharem
        let mut moved: HashMap<Point, Point> = HashMap::new();
        let lib = &self.lib;
        for inst in d
            .sch
            .instances
            .iter_mut()
            .filter(|i| d.sel_insts.contains(&i.ref_))
        {
            let cd = lib.get(&inst.part).ok();
            let old = cd.map(|cd| inst.pin_positions(cd)).unwrap_or_default();
            if mirror {
                inst.mirror = !inst.mirror;
            } else {
                inst.rotation = (inst.rotation + 90) % 360;
            }
            if let Some(cd) = cd {
                let new: HashMap<String, Point> = inst.pin_positions(cd).into_iter().collect();
                for (name, p) in old {
                    if let Some(&q) = new.get(&name) {
                        if q != p {
                            moved.insert(p, q);
                        }
                    }
                }
            }
        }
        if !follow_pins_checked(&mut d.sch, lib, &before, &moved) {
            // sem caminho que mantenha as ligações: não gira
            d.sch = before;
            d.version += 1;
            self.message = "Não deu para girar sem mudar as ligações: afaste a peça dos outros fios e tente de novo.".into();
            return;
        }
        d.commit(if mirror { "Espelhar" } else { "Girar" }, before);
    }

    fn select_all(&mut self) {
        if let Some(d) = self.doc.as_mut() {
            d.sel_insts = d.sch.instances.iter().map(|i| i.ref_.clone()).collect();
            d.sel_wires = (0..d.sch.wires.len()).collect();
        }
    }

    fn copy_selection(&mut self) -> bool {
        let Some(d) = self.doc.as_ref() else {
            return false;
        };
        if !d.has_selection() {
            return false;
        }
        let insts: Vec<Instance> = d
            .sch
            .instances
            .iter()
            .filter(|i| d.sel_insts.contains(&i.ref_))
            .cloned()
            .collect();
        let wires: Vec<Wire> = d
            .sch
            .wires
            .iter()
            .enumerate()
            .filter(|(k, _)| d.sel_wires.contains(k))
            .map(|(_, w)| w.clone())
            .collect();
        self.clipboard = Some((insts, wires));
        true
    }

    /// Cola o que foi copiado deslocado de (dx, dy), com novas referências.
    fn paste(&mut self, dx: i32, dy: i32) {
        if self.editing_locked() {
            return;
        }
        let Some((insts, wires)) = self.clipboard.clone() else {
            return;
        };
        let Some(d) = self.doc.as_mut() else { return };
        let before = d.sch.clone();
        d.clear_selection();
        for inst in insts {
            let Ok(cd) = self.lib.get(&inst.part) else {
                continue;
            };
            let new = d.sch.add_full(
                cd,
                inst.x + dx,
                inst.y + dy,
                inst.rotation,
                inst.mirror,
                inst.params.clone(),
                None,
            );
            let r = new.ref_.clone();
            d.sel_insts.insert(r);
        }
        for w in wires {
            d.sch.wires.push(Wire {
                points: w.points.iter().map(|p| (p.0 + dx, p.1 + dy)).collect(),
            });
            d.sel_wires.insert(d.sch.wires.len() - 1);
        }
        d.commit("Colar", before);
    }

    fn fit(&mut self) {
        if let Some(d) = self.doc.as_mut() {
            d.needs_fit = true;
        }
    }

    // ------------------------------------------------------------------ ponte com a Alpha IDE

    /// Microcontroladores do esquema aberto: (referência, peça, firmware como está no esquema).
    fn mcus(&self) -> Vec<(String, String, String)> {
        let Some(d) = self.doc.as_ref() else {
            return vec![];
        };
        d.sch
            .instances
            .iter()
            .filter_map(|i| {
                let cd = self.lib.get(&i.part).ok()?;
                let fw = cd.param("firmware")?;
                Some((
                    i.ref_.clone(),
                    i.part.clone(),
                    i.params
                        .get("firmware")
                        .cloned()
                        .unwrap_or_else(|| fw.default.clone()),
                ))
            })
            .collect()
    }

    /// Núcleo (parâmetro `core` do elemento MCU) de uma peça.
    fn part_core(&self, part: &str) -> String {
        self.lib
            .get(part)
            .ok()
            .and_then(|cd| {
                cd.model_elements()
                    .iter()
                    .find(|e| e.get("kind").and_then(Value::as_str) == Some("MCU"))
                    .and_then(|e| {
                        e.get("params")?
                            .get("core")?
                            .as_str()
                            .map(str::to_lowercase)
                    })
            })
            .unwrap_or_default()
    }

    fn firmware_path(&self, fw: &str) -> Option<PathBuf> {
        let fw = fw.trim();
        if fw.is_empty() {
            return None;
        }
        let p = Path::new(fw);
        if p.is_absolute() {
            return Some(p.to_path_buf());
        }
        let base = self
            .doc
            .as_ref()
            .and_then(|d| d.sch.base_dir.clone())
            .or_else(|| std::env::current_dir().ok())?;
        Some(crate::schematic::absolute(
            &base.join(fw.replace('\\', "/")),
        ))
    }

    fn restart_sim(&mut self) {
        self.stop_sim();
        self.start_sim();
    }

    fn poll_bridge(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.bridge.as_ref() else {
            return;
        };
        let reqs: Vec<crate::bridge::Request> = rx.try_iter().collect();
        for req in reqs {
            let answer = self.handle_bridge(ctx, &req.body);
            if answer["ok"] == true {
                log::info!(target: "eletrosim::ponte", "{}", answer["mensagem"].as_str().unwrap_or("pedido atendido"));
            } else {
                log::warn!(target: "eletrosim::ponte", "Pedido recusado: {}", answer["erro"].as_str().unwrap_or("?"));
            }
            let _ = req.reply.send(answer);
        }
    }

    fn handle_bridge(&mut self, ctx: &egui::Context, body: &Value) -> Value {
        let err = |m: String| json!({"ok": false, "erro": m});
        match body.get("cmd").and_then(Value::as_str).unwrap_or("") {
            "status" => {
                let mcus: Vec<Value> = self
                    .mcus()
                    .into_iter()
                    .map(|(r, p, f)| json!({"ref": r, "peca": p, "firmware": f}))
                    .collect();
                json!({"ok": true, "versao": env!("CARGO_PKG_VERSION"),
                       "esquema": self.doc.as_ref().and_then(|d| d.path.as_ref()).map(|p| p.display().to_string()),
                       "simulando": self.live.is_some(), "microcontroladores": mcus})
            }
            "parar" => {
                self.stop_sim();
                json!({"ok": true, "mensagem": "Simulação parada."})
            }
            "carregar" => {
                let Some(fw) = body
                    .get("firmware")
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
                else {
                    return err("falta o campo firmware".into());
                };
                let fw = crate::schematic::absolute(&fw);
                if !fw.is_file() {
                    return err(format!("o arquivo {} não existe", fw.display()));
                }
                let ext = fw
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if !["hex", "c", "uf2", "elf", "bin", "ino"].contains(&ext.as_str()) {
                    return err(format!(
                        "o EletroSim ainda não simula arquivos .{ext}; mande um .hex ou .c (PIC), um .uf2 (Raspberry Pi Pico) ou um .ino (Uno R4 e ESP32)"
                    ));
                }
                if let Some(esq) = body
                    .get("esquema")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let esq = crate::schematic::absolute(Path::new(esq));
                    let same = self
                        .doc
                        .as_ref()
                        .and_then(|d| d.path.as_ref())
                        .is_some_and(|p| crate::schematic::absolute(p) == esq);
                    if !same {
                        if self.is_dirty() {
                            return err("o esquema aberto tem alterações não salvas; salve antes de abrir outro".into());
                        }
                        self.open_path(&esq);
                        if self
                            .doc
                            .as_ref()
                            .and_then(|d| d.path.as_ref())
                            .is_none_or(|p| crate::schematic::absolute(p) != esq)
                        {
                            return err(format!("não foi possível abrir {}", esq.display()));
                        }
                    }
                }
                if self.doc.is_none() {
                    return err("nenhum esquema aberto; abra o esquema com o microcontrolador ou mande o campo esquema".into());
                }
                let mcus = self.mcus();
                let want = body
                    .get("ref")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                let target = match want {
                    Some(r) => match mcus.iter().find(|(m, _, _)| m.eq_ignore_ascii_case(r)) {
                        Some(m) => m.0.clone(),
                        None => return err(format!("não há microcontrolador {r} no esquema")),
                    },
                    None => match mcus.as_slice() {
                        [one] => one.0.clone(),
                        [] => return err("o esquema não tem microcontrolador".into()),
                        _ => {
                            return err(format!(
                                "o esquema tem {} microcontroladores; diga qual com ref",
                                mcus.len()
                            ));
                        }
                    },
                };
                let part = mcus
                    .iter()
                    .find(|m| m.0 == target)
                    .map(|m| m.1.clone())
                    .unwrap_or_default();
                let core = self.part_core(&part);
                let accepted: &[&str] = match core.as_str() {
                    "rp2040" => &["uf2", "elf", "bin"],
                    "arduino_uno_r4" | "esp32_devkit" => &["ino"],
                    _ => &["hex", "c"],
                };
                if !accepted.contains(&ext.as_str()) {
                    return err(format!(
                        "{target} ({core}) não roda .{ext}; mande um {}",
                        accepted
                            .iter()
                            .map(|e| format!(".{e}"))
                            .collect::<Vec<_>>()
                            .join(" ou ")
                    ));
                }
                let d = self.doc.as_mut().unwrap();
                let before = d.sch.clone();
                if let Some(inst) = d.sch.find_mut(&target) {
                    inst.params
                        .insert("firmware".into(), fw.display().to_string());
                }
                if d.sch != before {
                    d.commit("Firmware", before);
                }
                self.fw_watch.insert(
                    fw.clone(),
                    std::fs::metadata(&fw).and_then(|m| m.modified()).ok(),
                );
                self.page = Page::Editor;
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                let name = fw
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let simulate = body.get("simular").and_then(Value::as_bool).unwrap_or(true);
                if simulate {
                    self.restart_sim();
                    if self.live.is_none() {
                        return err(format!(
                            "firmware carregado em {target}, mas a simulação não começou: {}",
                            self.message
                        ));
                    }
                }
                self.message = format!(
                    "Firmware {name} recebido em {target}{}.",
                    if simulate {
                        "; simulação iniciada"
                    } else {
                        ""
                    }
                );
                json!({"ok": true, "ref": target, "mensagem": self.message})
            }
            other => err(format!(
                "comando desconhecido: {other:?} (use carregar, status ou parar)"
            )),
        }
    }

    /// Recompilou o firmware de um microcontrolador do esquema? Reinicia a simulação com ele.
    fn watch_firmware(&mut self, ctx: &egui::Context) {
        if self.fw_checked.elapsed() < Duration::from_millis(700) {
            return;
        }
        self.fw_checked = Instant::now();
        let paths: Vec<PathBuf> = self
            .mcus()
            .iter()
            .filter_map(|(_, _, f)| self.firmware_path(f))
            .collect();
        if paths.is_empty() {
            return;
        }
        let mut changed = None;
        for p in paths {
            let now = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            match self.fw_watch.insert(p.clone(), now) {
                Some(old) if old != now && now.is_some() => changed = Some(p),
                _ => {}
            }
        }
        if let Some(p) = changed {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if self.live.is_some() {
                log::info!(target: "eletrosim::ponte", "Firmware {name} mudou; reiniciando a simulação");
                self.restart_sim();
                self.message = format!("Firmware {name} mudou: simulação reiniciada com o novo.");
            } else {
                self.message = format!("Firmware {name} mudou. F5 simula com o novo.");
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    // ------------------------------------------------------------------ simulação

    fn start_sim(&mut self) {
        if let Some(l) = self.live.as_mut() {
            l.paused = !l.paused;
            self.last_tick = Instant::now();
            self.message = if l.paused {
                "Simulação pausada (F5 continua).".into()
            } else {
                "Simulação em andamento.".into()
            };
            return;
        }
        let Some(d) = self.doc.as_mut() else { return };
        self.draft = None;
        self.drag = None;
        self.tool = Tool::Select;
        match Live::start(&d.sch, &self.lib) {
            Ok((l, msgs)) => {
                for (err, m) in msgs {
                    if err {
                        log::error!(target: "eletrosim::simulacao", "{m}");
                    } else {
                        log::warn!(target: "eletrosim::simulacao", "{m}");
                    }
                }
                log::info!(target: "eletrosim::simulacao", "Simulação iniciada (passo {})", format_value(l.dt, "s", 3));
                self.message = format!(
                    "Simulação iniciada (passo {}). Clique nas chaves, botões e potenciômetros.",
                    format_value(l.dt, "s", 3)
                );
                self.live = Some(l);
                self.last_tick = Instant::now();
            }
            Err(e) => {
                log::error!(target: "eletrosim::simulacao", "Não foi possível iniciar a simulação: {e}");
                self.message = format!("Não foi possível iniciar a simulação: {e}");
            }
        }
    }

    fn stop_sim(&mut self) {
        if self.live.take().is_some() {
            log::info!(target: "eletrosim::simulacao", "Simulação parada");
            self.message = "Simulação parada.".into();
        }
        self.held = None;
    }

    fn tick_sim(&mut self, ctx: &egui::Context) {
        let Some(l) = self.live.as_mut() else { return };
        let Some(d) = self.doc.as_ref() else { return };
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        if let Err(e) = l.tick(&d.sch, elapsed) {
            log::error!(target: "eletrosim::simulacao", "A simulação parou: {e}");
            self.live = None;
            self.message = format!("A simulação parou: {e}");
            return;
        }
        if !l.paused {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    /// Clique numa peça interativa durante a simulação.
    fn interact(&mut self, ref_: &str, button: u8, pressed: bool, at: Option<(f32, f32)>) {
        let (Some(d), Some(l)) = (self.doc.as_mut(), self.live.as_mut()) else {
            return;
        };
        let Some(inst) = d.sch.find(ref_) else { return };
        let Ok(cd) = self.lib.get(&inst.part) else {
            return;
        };
        // teclado matricial: cada tecla é um parâmetro, achado pelo ponto do clique
        if cd
            .interactive
            .as_ref()
            .and_then(|i| i.get("type"))
            .and_then(Value::as_str)
            == Some("keypad")
        {
            let (param, value) = if pressed && button == 0 {
                let Some((wx, wy)) = at else { return };
                let (lx, ly) = crate::schematic::untransform_point(
                    wx - inst.x as f32,
                    wy - inst.y as f32,
                    inst.rotation,
                    inst.mirror,
                );
                let Some(p) = live::keypad_key(cd, lx, ly) else {
                    return;
                };
                self.held_key = Some((ref_.to_string(), p.clone()));
                (p, "1")
            } else if !pressed {
                let Some((r, p)) = self.held_key.take() else {
                    return;
                };
                if r != ref_ {
                    return;
                }
                (p, "0")
            } else {
                return;
            };
            if let Some(inst) = d.sch.find_mut(ref_) {
                inst.params.insert(param, value.into());
            }
            d.version += 1;
            if let Err(e) = l.apply_params(&d.sch, &self.lib, ref_) {
                self.message = format!("{ref_}: {e}");
            }
            return;
        }
        let Some(param) = cd
            .interactive
            .as_ref()
            .and_then(|i| i.get("param"))
            .and_then(Value::as_str)
            .map(String::from)
        else {
            return;
        };
        let cur = inst
            .params
            .get(&param)
            .cloned()
            .or_else(|| cd.param(&param).map(|p| p.default.clone()))
            .unwrap_or_default();
        let Some(new) = live::interact_value(cd, &cur, button, pressed) else {
            return;
        };
        if new == cur {
            return;
        }
        if let Some(inst) = d.sch.find_mut(ref_) {
            inst.params.insert(param, new);
        }
        // Mexer numa chave durante a simulação não conta como alteração do esquema.
        d.version += 1;
        if let Err(e) = l.apply_params(&d.sch, &self.lib, ref_) {
            self.message = format!("{ref_}: {e}");
        }
    }

    fn run_op(&mut self) {
        let Some(d) = self.doc.as_ref() else { return };
        match analysis::run_op(&d.sch, &self.lib) {
            Ok(r) => {
                for w in &r.net.warnings {
                    log::warn!(target: "eletrosim::analise", "{w}");
                }
                log::info!(target: "eletrosim::analise", "Ponto de operação calculado");
                self.op_win = Some(r);
            }
            Err(e) => {
                log::error!(target: "eletrosim::analise", "Ponto de operação: {e}");
                self.message = format!("Ponto de operação: {e}");
            }
        }
    }

    fn run_erc(&mut self) {
        let Some(d) = self.doc.as_ref() else { return };
        let issues = erc::check(&d.sch, &self.lib, true);
        let errors = issues.iter().filter(|i| i.level == Level::Error).count();
        let warnings = issues.iter().filter(|i| i.level == Level::Warning).count();
        self.message = format!("Verificação: {errors} erro(s), {warnings} aviso(s).");
        log::info!(target: "eletrosim::verificacao", "{}", self.message);
        self.erc_win = Some(issues);
    }

    fn export_spice(&mut self) {
        let Some(d) = self.doc.as_ref() else { return };
        let net = match netlist::build_netlist(&d.sch, &self.lib) {
            Ok(n) => n,
            Err(e) => {
                self.message = format!("Exportar SPICE: {e}");
                return;
            }
        };
        let title = d.title();
        let Some(path) = rfd::FileDialog::new()
            .set_title("Exportar netlist SPICE")
            .add_filter("Netlist SPICE", &["cir", "sp", "net"])
            .set_file_name(format!("{}.cir", sanitize_name(&title)))
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, export::to_spice(&net, &title, None)) {
            Ok(()) => {
                log::info!(target: "eletrosim::arquivo", "Netlist SPICE salva em {}", path.display());
                self.message = format!("Netlist SPICE salva em {}", path.display());
            }
            Err(e) => {
                log::error!(target: "eletrosim::arquivo", "{}: {e}", path.display());
                self.message = format!("{}: {e}", path.display());
            }
        }
    }

    // ------------------------------------------------------------------ atalhos

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let sc = |m: Modifiers, k: Key| {
            ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)))
        };
        if sc(Modifiers::COMMAND, Key::K) {
            self.focus_search = true;
        }
        if sc(Modifiers::ALT, Key::W) && self.doc.is_some() {
            self.page = Page::Editor;
            self.set_tool(Tool::Wire);
        }
        if sc(Modifiers::COMMAND, Key::N) {
            self.request(ctx, Pending::New);
        }
        if sc(Modifiers::COMMAND, Key::O) {
            self.request(ctx, Pending::Open);
        }
        if sc(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            self.save(true);
        }
        if sc(Modifiers::COMMAND, Key::S) {
            self.save(false);
        }
        if self.page != Page::Editor || self.doc.is_none() {
            return;
        }
        if sc(Modifiers::SHIFT, Key::F5) {
            self.stop_sim();
        }
        if sc(Modifiers::NONE, Key::F5) {
            self.start_sim();
        }
        if sc(Modifiers::NONE, Key::F7) {
            self.run_erc();
        }
        if sc(Modifiers::NONE, Key::F8) {
            self.run_op();
        }
        if sc(Modifiers::NONE, Key::F9) {
            self.tran_dialog = Some(self.tran_defaults());
        }
        if typing {
            return;
        }
        if sc(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || sc(Modifiers::COMMAND, Key::Y) {
            self.redo();
        }
        if sc(Modifiers::COMMAND, Key::Z) {
            self.undo();
        }
        if sc(Modifiers::COMMAND, Key::A) {
            self.select_all();
        }
        if sc(Modifiers::COMMAND, Key::C) {
            self.copy_selection();
        }
        if sc(Modifiers::COMMAND, Key::X) && self.copy_selection() {
            self.delete_selection();
        }
        if sc(Modifiers::COMMAND, Key::V) {
            self.paste(2 * GRID, 2 * GRID);
        }
        if sc(Modifiers::COMMAND, Key::D) && self.copy_selection() {
            self.paste(2 * GRID, 2 * GRID);
        }
        let key = |k: Key| ctx.input(|i| i.key_pressed(k) && i.modifiers.is_none());
        // Espaço: um toque gira 90°; segurado com arraste move a vista.
        if ctx.input(|i| i.key_released(Key::Space) && i.modifiers.is_none()) {
            if !self.space_panned {
                self.rotate_selection(false);
            }
            self.space_panned = false;
        }
        if key(Key::R) {
            self.rotate_selection(false);
        }
        if key(Key::M) {
            self.rotate_selection(true);
        }
        if key(Key::Delete) || key(Key::Backspace) {
            self.delete_selection();
        }
        if key(Key::W) {
            self.set_tool(Tool::Wire);
        }
        if key(Key::V) {
            self.set_tool(Tool::Select);
        }
        if key(Key::F) || key(Key::Home) {
            self.fit();
        }
        if key(Key::Enter) {
            self.finish_draft();
        }
        if key(Key::Escape) {
            self.context = None;
            if self.draft.is_some() {
                self.draft = None;
            } else if self.tool != Tool::Select {
                self.set_tool(Tool::Select);
                self.message = "Pronto.".into();
            } else if let Some(d) = self.doc.as_mut() {
                d.clear_selection();
            }
        }
    }

    fn tran_defaults(&self) -> TranDialog {
        let s = self.doc.as_ref().map(|d| &d.sch.settings);
        let get = |k: &str, def: &str| {
            s.and_then(|s| s.get(k))
                .map(crate::library::value_text)
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| def.into())
        };
        TranDialog {
            tstop: get("tran_tstop", "10m"),
            step: get("tran_step", "auto"),
            uic: false,
        }
    }

    // ------------------------------------------------------------------ fios

    fn finish_draft(&mut self) {
        let Some(dr) = self.draft.take() else { return };
        let pts = simplify(&dr.points);
        if pts.len() < 2 {
            return;
        }
        let Some(d) = self.doc.as_mut() else { return };
        let before = d.sch.clone();
        d.sch.connect(&pts);
        d.commit("Fio", before);
        self.message = "Fio criado.".into();
    }

    // ------------------------------------------------------------------ cabeçalho

    /// Barra única do topo, no lugar da barra de título do Windows (como no PneumaCAD): logo e nome
    /// (abrem o menu), esquema aberto, pesquisa no meio, desfazer/refazer, ajuda e os botões da janela.
    /// Arrastar o fundo move a janela e dois cliques maximizam ou restauram.
    fn header(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let bar = ui.max_rect();
        let bg = ui.interact(bar, egui::Id::unique("barra_janela"), Sense::click_and_drag());
        let maximized = ctx.input(|i| i.viewport().maximized).unwrap_or(false);
        if bg.double_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        } else if bg.drag_started_by(PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_space(6.0);
            self.header_left(ui);
            self.header_right(ui, maximized, bar.center().x);
        });
    }

    /// Menu principal: abre no logo e no nome do app.
    fn main_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.set_min_width(240.0);
        if ui.add_enabled(self.page != Page::Start, egui::Button::new("Início")).clicked() {
            self.page = Page::Start;
            ui.close();
        }
        ui.separator();
        ui.set_min_width(240.0);
        if ui.add(egui::Button::new("Novo esquema").shortcut_text("Ctrl+N")).clicked() {
            self.request(ctx, Pending::New);
            ui.close();
        }
        if ui.add(egui::Button::new("Abrir…").shortcut_text("Ctrl+O")).clicked() {
            self.request(ctx, Pending::Open);
            ui.close();
        }
        if ui.button("Ver exemplos…").clicked() {
            self.examples_open = true;
            ui.close();
        }
        ui.separator();
        let has = self.doc.is_some();
        if ui.add_enabled(has, egui::Button::new("Salvar").shortcut_text("Ctrl+S")).clicked() {
            self.save(false);
            ui.close();
        }
        if ui.add_enabled(has, egui::Button::new("Salvar como…").shortcut_text("Ctrl+Shift+S")).clicked() {
            self.save(true);
            ui.close();
        }
        if ui.add_enabled(has, egui::Button::new("Exportar netlist SPICE…")).clicked() {
            self.export_spice();
            ui.close();
        }
        ui.separator();
        if ui.button("Importar componente…").on_hover_text("Peça em JSON (feita à mão ou por um agente de IA a partir do datasheet)").clicked() {
            self.pick_import();
            ui.close();
        }
        if ui.button("Recarregar biblioteca").on_hover_text("Lê de novo as peças da pasta de componentes do usuário").clicked() {
            self.lib.reload();
            self.message = format!("Biblioteca recarregada: {} componentes.", self.lib.parts.len());
            for e in &self.lib.errors {
                log::warn!(target: "eletrosim::biblioteca", "{e}");
            }
            ui.close();
        }
        if ui.button("Abrir pasta de componentes").on_hover_text("Coloque aqui arquivos .json de peças novas").clicked() {
            if let Some(dir) = crate::library::user_dir() {
                let _ = std::fs::create_dir_all(&dir);
                logs::open_folder(&dir);
            }
            ui.close();
        }
        ui.separator();
        if ui.button("Registro de eventos").clicked() {
            self.log_open = true;
            ui.close();
        }
        if ui.button("Sair").clicked() {
            self.request(ctx, Pending::Quit);
            ui.close();
        }
    }

    fn header_right(&mut self, ui: &mut egui::Ui, maximized: bool, bar_center: f32) {
        let ctx = ui.ctx().clone();
        // Da borda para dentro: botões da janela, ajuda, desfazer/refazer e a pesquisa no meio.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if ui.add(WindowButton(WindowAction::Close)).on_hover_text("Fechar").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            let (kind, tip) = if maximized { (WindowAction::Restore, "Restaurar") } else { (WindowAction::Maximize, "Maximizar") };
            if ui.add(WindowButton(kind)).on_hover_text(tip).clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            if ui.add(WindowButton(WindowAction::Minimize)).on_hover_text("Minimizar").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            ui.add_space(14.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            let help = ui.add(HelpButton).on_hover_text("Ajuda");
            egui::Popup::menu(&help).show(|ui| {
                    ui.set_min_width(220.0);
                    if ui.button("Atalhos").clicked() {
                        self.help_open = true;
                        ui.close();
                    }
                    if ui.button("Registro de eventos").clicked() {
                        self.log_open = true;
                        ui.close();
                    }
                    if ui.button("Abrir pasta de registros").clicked() {
                        logs::open_folder(&logs::folder());
                        ui.close();
                    }
                    ui.separator();
                    if ui.add_enabled(!self.updater.busy(), egui::Button::new("Procurar atualizações")).clicked() {
                        let c = ui.ctx().clone();
                        self.updater.check(true, move || c.request_repaint());
                        self.last_update_check = chrono::Local::now().timestamp();
                        ui.close();
                    }
                    ui.checkbox(&mut self.auto_update, "Procurar ao abrir")
                        .on_hover_text("Na cópia instalada, consulta as versões publicadas no GitHub ao abrir (no máximo a cada 6 horas).");
                    if ui.button("Página do projeto").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(format!("https://github.com/{}", update::REPO)));
                        ui.close();
                    }
                    ui.separator();
                    ui.label(RichText::new(format!("EletroSim {} · código aberto (MIT)", env!("CARGO_PKG_VERSION"))).color(theme::TEXT_MUTED));
            });
            // Desfazer | refazer numa pílula só.
            let (can_redo, can_undo) = self.doc.as_ref().map(|d| (!d.redo.is_empty(), !d.undo.is_empty())).unwrap_or((false, false));
            let redo_tip = self.doc.as_ref().and_then(|d| d.redo.last()).map(|(l, _)| format!("Refazer: {l} (Ctrl+Y)"));
            let undo_tip = self.doc.as_ref().and_then(|d| d.undo.last()).map(|(l, _)| format!("Desfazer: {l} (Ctrl+Z)"));
            let (undo, redo) = ui
                .allocate_ui_with_layout(vec2(72.0, 30.0), Layout::right_to_left(Align::Center), |ui| {
                    egui::Frame::new()
                        .fill(theme::FIELD)
                        .stroke(Stroke::new(1.0, theme::EDGE))
                        .corner_radius(CornerRadius::same(15))
                        .inner_margin(Margin::symmetric(4, 1))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let redo = ui.add(IconButton(Icon::Redo, can_redo)).on_hover_text(redo_tip.unwrap_or_else(|| "Refazer (Ctrl+Y)".into()));
                            let (r, _) = ui.allocate_exact_size(vec2(9.0, 26.0), Sense::hover());
                            ui.painter().vline(r.center().x, r.shrink2(vec2(0.0, 6.0)).y_range(), Stroke::new(1.0, theme::EDGE));
                            let undo = ui.add(IconButton(Icon::Undo, can_undo)).on_hover_text(undo_tip.unwrap_or_else(|| "Desfazer (Ctrl+Z)".into()));
                            (undo, redo)
                        })
                        .inner
                })
                .inner;
            if undo.clicked() {
                self.undo();
            }
            if redo.clicked() {
                self.redo();
            }
            // Pesquisa centrada na barra inteira, encolhendo se faltar espaço.
            let free = ui.available_rect_before_wrap();
            let half = (bar_center - free.left() - 16.0).min(free.right() - bar_center - 16.0);
            let width = (2.0 * half).min(480.0);
            if width >= 200.0 {
                let rect = Rect::from_center_size(pos2(bar_center, free.center().y), vec2(width, 32.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)), |ui| {
                    self.search_box(ui, width)
                });
            } else {
                let width = (free.width() - 24.0).max(140.0);
                self.search_box(ui, width);
            }
        });
    }

    /// Esquerda da barra, como no PneumaCAD: logo, a casinha do Início e o nome do esquema aberto
    /// com o menu dele.
    fn header_left(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let logo = self.small_logo.clone();
        let brand = ui.add(BrandButton { logo: &logo }).on_hover_text("Menu");
        egui::Popup::menu(&brand).show(|ui| self.main_menu(ui, &ctx));
        if let Some(d) = &self.doc {
            ui.add_space(4.0);
            ui.label(RichText::new("/").color(theme::DISABLED).size(16.0));
            ui.add_space(2.0);
            let title = d.title();
            let dirty = d.dirty;
            let active = self.page == Page::Editor;
            let r = ui.add(TitleChip { title: &title, dirty, active });
            if r.clicked() && !active {
                self.page = Page::Editor;
            }
            let popup = if active { egui::Popup::menu(&r) } else { egui::Popup::context_menu(&r) };
            popup.show(|ui| {
                ui.set_min_width(200.0);
                if ui.add(egui::Button::new("Salvar").shortcut_text("Ctrl+S")).clicked() {
                    self.save(false);
                    ui.close();
                }
                if ui.add(egui::Button::new("Salvar como…").shortcut_text("Ctrl+Shift+S")).clicked() {
                    self.save(true);
                    ui.close();
                }
                if ui.button("Exportar netlist SPICE…").clicked() {
                    self.export_spice();
                    ui.close();
                }
                ui.separator();
                if ui.button("Voltar ao Início").clicked() {
                    self.page = Page::Start;
                    ui.close();
                }
                if ui.button("Novo esquema").clicked() {
                    self.request(&ctx, Pending::New);
                    ui.close();
                }
            });
        }
    }

    /// Pesquisa no meio da barra: no esquema procura componentes e fontes (Enter coloca o primeiro);
    /// no Início procura esquemas.
    fn search_box(&mut self, ui: &mut egui::Ui, width: f32) {
        let ctx = ui.ctx().clone();
        let id = egui::Id::unique("pesquisa_topo");
        let editor = self.page == Page::Editor && self.doc.is_some();
        if ctx.memory(|m| m.has_focus(id)) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if editor { self.palette_filter.clear() } else { self.recent_filter.clear() }
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        let focused = ctx.memory(|m| m.has_focus(id));
        let r = egui::Frame::new()
            .fill(theme::FIELD)
            .stroke(Stroke::new(1.0, if focused { theme::ACCENT } else { theme::EDGE }))
            .corner_radius(CornerRadius::same(15))
            .inner_margin(Margin { left: 12, right: 6, top: 4, bottom: 4 })
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(vec2(width - 18.0, 22.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new(">").color(theme::ACCENT).strong().size(13.0));
                    ui.add_space(4.0);
                    let (text, hint) = if editor {
                        (&mut self.palette_filter, "Procurar componentes e fontes")
                    } else {
                        (&mut self.recent_filter, "Procurar esquema")
                    };
                    let edit = ui.add(
                        TextEdit::singleline(text)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .hint_text(hint)
                            .desired_width(width - 92.0),
                    );
                    // atalho no canto direito, como uma tecla
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::Frame::new()
                            .fill(theme::RIBBON)
                            .stroke(Stroke::new(1.0, theme::EDGE))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(6, 1))
                            .show(ui, |ui| ui.label(RichText::new("Ctrl+K").monospace().size(11.0).color(theme::TEXT_MUTED)));
                    });
                    edit
                })
                .inner
            })
            .inner;
        if self.focus_search {
            r.request_focus();
            self.focus_search = false;
        }
        if editor && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let filter = self.palette_filter.trim().to_lowercase();
            let first = self.lib.search(&filter).first().map(|d| d.id.clone());
            if let Some(idp) = first {
                if self.live.is_none() {
                    self.set_tool(Tool::Place(idp));
                }
            }
        }
    }

    // ------------------------------------------------------------------ faixa de ferramentas

    fn strip(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(6.0);
            let running = self.live.is_some();
            if strip_button(
                ui,
                Glyph::Select,
                "Selecionar",
                "Selecionar e mover (V)",
                self.tool == Tool::Select,
                true,
            )
            .clicked()
            {
                self.set_tool(Tool::Select);
            }
            if strip_button(
                ui,
                Glyph::Wire,
                "Fio",
                "Desenhar fio (W)",
                self.tool == Tool::Wire,
                !running,
            )
            .clicked()
            {
                self.set_tool(Tool::Wire);
            }
            if strip_button(ui, Glyph::Rotate, "Girar", "Girar 90° (Espaço ou R)", false, !running).clicked()
            {
                self.rotate_selection(false);
            }
            if strip_button(
                ui,
                Glyph::Mirror,
                "Espelhar",
                "Espelhar (M)",
                false,
                !running,
            )
            .clicked()
            {
                self.rotate_selection(true);
            }
            if strip_button(
                ui,
                Glyph::Delete,
                "Apagar",
                "Apagar a seleção (Delete)",
                false,
                !running,
            )
            .clicked()
            {
                self.delete_selection();
            }
            strip_separator(ui);
            if strip_button(
                ui,
                Glyph::Dc,
                "Ponto de operação",
                "Tensões e correntes em regime (F8)",
                false,
                true,
            )
            .clicked()
            {
                self.run_op();
            }
            if strip_button(
                ui,
                Glyph::Wave,
                "Transiente",
                "Formas de onda no tempo (F9)",
                false,
                true,
            )
            .clicked()
            {
                self.tran_dialog = Some(self.tran_defaults());
            }
            if strip_button(
                ui,
                Glyph::Check,
                "Verificar",
                "Verificação elétrica: terra, pinos soltos, curtos (F7)",
                false,
                true,
            )
            .clicked()
            {
                self.run_erc();
            }
            if strip_button(
                ui,
                Glyph::List,
                "Materiais",
                "Lista de materiais",
                false,
                true,
            )
            .clicked()
            {
                if let Some(d) = &self.doc {
                    self.bom_win = Some(analysis::bom(&d.sch, &self.lib));
                }
            }
            strip_separator(ui);
            if strip_button(
                ui,
                Glyph::Fit,
                "",
                "Enquadrar: mostrar o esquema inteiro (F)",
                false,
                true,
            )
            .clicked()
            {
                self.fit();
            }
            // Controles da simulação à direita. A ordem é invertida (direita para a esquerda)
            // e o relógio tem largura fixa, para nada se mexer enquanto o tempo corre.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(6.0);
                let settings = strip_button(
                    ui,
                    Glyph::Gear,
                    "Ajustes",
                    "Passo e velocidade da simulação",
                    self.settings_open,
                    !running,
                );
                if settings.clicked() {
                    self.settings_open = !self.settings_open;
                }
                ui.add_space(4.0);
                self.sim_clock(ui);
                ui.add_space(4.0);
                if strip_button(
                    ui,
                    Glyph::Stop,
                    "Parar",
                    "Parar a simulação (Shift+F5)",
                    false,
                    running,
                )
                .clicked()
                {
                    self.stop_sim();
                }
                let paused = self.live.as_ref().is_some_and(|l| l.paused);
                let (g, label, tip) = if running && !paused {
                    (Glyph::Pause, "Pausar", "Pausar a simulação (F5)")
                } else if paused {
                    (Glyph::Play, "Continuar", "Continuar a simulação (F5)")
                } else {
                    (
                        Glyph::Play,
                        "Simular",
                        "Simulação interativa em tempo real (F5)",
                    )
                };
                if strip_button(ui, g, label, tip, running && !paused, true).clicked() {
                    self.start_sim();
                }
                strip_separator(ui);
            });
        });
    }

    /// Relógio da simulação: caixa de largura fixa, texto em fonte monoespaçada alinhado à direita.
    fn sim_clock(&self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(vec2(112.0, 26.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, 5.0, theme::FIELD);
        p.rect_stroke(
            rect,
            5.0,
            egui::Stroke::new(1.0, theme::RIBBON_LINE),
            egui::StrokeKind::Inside,
        );
        let font = FontId::monospace(12.5);
        p.text(
            rect.left_center() + vec2(8.0, 0.0),
            egui::Align2::LEFT_CENTER,
            "t",
            font.clone(),
            theme::TEXT_MUTED,
        );
        match &self.live {
            Some(l) => {
                let color = if l.paused {
                    theme::WARNING
                } else {
                    theme::LIVE_TEXT
                };
                p.text(
                    rect.right_center() - vec2(8.0, 0.0),
                    egui::Align2::RIGHT_CENTER,
                    clock_text(l.sim.t),
                    font,
                    color,
                );
                let pct = (l.ratio * 100.0).round();
                resp.on_hover_text(format!(
                    "Tempo simulado. Passo {} · velocidade {}× · {pct:.0}% do tempo real no último quadro",
                    format_value(l.dt, "s", 3),
                    crate::units::fmt_sig(l.speed, 3)
                ));
            }
            None => {
                p.text(
                    rect.right_center() - vec2(8.0, 0.0),
                    egui::Align2::RIGHT_CENTER,
                    "parado",
                    font,
                    theme::DISABLED,
                );
                resp.on_hover_text("Tempo simulado (aparece ao simular, F5)");
            }
        }
    }

    fn examples_window(&mut self, ctx: &egui::Context) {
        if !self.examples_open {
            return;
        }
        let mut open = true;
        let mut pick = None;
        egui::Window::new("Exemplos")
            .open(&mut open)
            .collapsible(false)
            .default_size([460.0, 420.0])
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                if self.examples.is_empty() {
                    ui.label(
                        RichText::new("A pasta de exemplos não foi encontrada.")
                            .color(theme::TEXT_MUTED),
                    );
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for p in &self.examples {
                            if file_row(ui, &example_title(p), &example_subtitle(p)).clicked() {
                                pick = Some(p.clone());
                            }
                        }
                    });
            });
        if let Some(p) = pick {
            self.examples_open = false;
            self.request(ctx, Pending::OpenPath(p));
        } else {
            self.examples_open = open;
        }
    }

    /// Escolhe um .json de peça, lê, valida e roda as bancadas antes de oferecer a importação.
    fn pick_import(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Importar componente")
            .add_filter("Componente EletroSim", &["json"])
            .pick_file()
        else {
            return;
        };
        let mut win = ImportWin {
            path: path.clone(),
            def: None,
            errors: Vec::new(),
            tests: Vec::new(),
            replaces: None,
        };
        match crate::library::load_definition(&path) {
            Ok(d) => {
                win.tests = crate::testbench::run_tests(&d);
                if let Ok(old) = self.lib.get(&d.id) {
                    win.replaces = Some(old.name.clone());
                }
                win.def = Some(d);
            }
            Err(e) => {
                win.errors = e
                    .lines()
                    .map(|l| l.trim_start_matches(['-', ' ']).to_string())
                    .filter(|l| !l.is_empty())
                    .collect()
            }
        }
        self.import_win = Some(win);
    }

    fn import_window(&mut self, ctx: &egui::Context) {
        let Some(win) = self.import_win.as_ref() else {
            return;
        };
        let mut open = true;
        let mut accept = false;
        let file = win
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        egui::Window::new("Importar componente").open(&mut open).collapsible(false).resizable(true).default_width(520.0).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(RichText::new(&file).monospace().color(theme::TEXT_MUTED));
            ui.add_space(4.0);
            match &win.def {
                None => {
                    ui.label(RichText::new("O arquivo não é uma peça válida:").color(theme::ERROR).strong());
                    for e in &win.errors {
                        ui.label(RichText::new(format!("• {e}")).size(12.5));
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new("O formato está em docs/FORMATO_COMPONENTE.md, no repositório do EletroSim.").size(12.0).color(theme::TEXT_MUTED));
                }
                Some(d) => {
                    ui.label(RichText::new(format!("{}  ({})", d.name, d.id)).size(16.0).strong());
                    ui.label(RichText::new(format!("{} · {} pinos · {} parâmetros", d.category, d.pins.len(), d.parameters.len())).color(theme::TEXT_MUTED));
                    if !d.description.is_empty() {
                        ui.label(RichText::new(&d.description).size(12.5));
                    }
                    ui.add_space(6.0);
                    let failed = win.tests.iter().filter(|t| !t.ok).count();
                    if win.tests.is_empty() {
                        ui.label(RichText::new("Sem bancadas de teste: o modelo não foi conferido com o datasheet.").color(theme::WARNING));
                    } else if failed == 0 {
                        ui.label(RichText::new(format!("As {} bancadas de teste passaram.", win.tests.len())).color(theme::OK).strong());
                    } else {
                        ui.label(RichText::new(format!("{failed} de {} bancadas falharam.", win.tests.len())).color(theme::ERROR).strong());
                    }
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for t in &win.tests {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(if t.ok { "✔" } else { "✘" }).color(if t.ok { theme::OK } else { theme::ERROR }));
                                ui.label(RichText::new(&t.name).size(12.5));
                            });
                            for det in &t.details {
                                ui.label(RichText::new(format!("    {det}")).monospace().size(11.0).color(theme::TEXT_MUTED));
                            }
                        }
                    });
                    if let Some(old) = &win.replaces {
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("Já existe uma peça com o id \"{}\" ({old}); a importada passa a valer no lugar dela.", d.id)).color(theme::WARNING).size(12.5));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let label = if failed > 0 { "Importar mesmo assim" } else { "Adicionar à biblioteca" };
                        if ui.add(egui::Button::new(RichText::new(label).color(theme::ACCENT_INK)).fill(theme::ACCENT)).clicked() {
                            accept = true;
                        }
                        ui.label(RichText::new("Copia para a pasta de componentes do usuário.").size(11.5).color(theme::TEXT_MUTED));
                    });
                }
            }
        });
        if accept {
            let win = self.import_win.take().unwrap();
            let d = win.def.unwrap();
            match crate::library::user_dir() {
                Some(dir) => {
                    let dest = dir
                        .join("importados")
                        .join(format!("{}.json", sanitize_name(&d.id)));
                    let res = std::fs::create_dir_all(dest.parent().unwrap())
                        .and_then(|_| std::fs::copy(&win.path, &dest));
                    match res {
                        Ok(_) => {
                            self.lib.reload();
                            self.palette_filter = d.id.clone();
                            self.message =
                                format!("{} adicionado à biblioteca ({}).", d.name, dest.display());
                            log::info!(target: "eletrosim::biblioteca", "componente importado: {} -> {}", d.id, dest.display());
                        }
                        Err(e) => {
                            log::error!(target: "eletrosim::biblioteca", "não foi possível copiar {}: {e}", win.path.display())
                        }
                    }
                }
                None => {
                    log::error!(target: "eletrosim::biblioteca", "pasta de componentes do usuário não encontrada")
                }
            }
        } else if !open {
            self.import_win = None;
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let Some(d) = self.doc.as_mut() else { return };
        let mut open = true;
        egui::Window::new("Ajustes da simulação")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_pos([300.0, 120.0])
            .show(ctx, |ui| {
                let mut dt = d
                    .sch
                    .settings
                    .get("dt")
                    .map(crate::library::value_text)
                    .unwrap_or_else(|| "auto".into());
                let mut speed = d
                    .sch
                    .settings
                    .get("speed")
                    .map(crate::library::value_text)
                    .unwrap_or_else(|| "1".into());
                egui::Grid::new("ajustes")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Passo de tempo");
                        let a = ui
                            .add(TextEdit::singleline(&mut dt).desired_width(90.0))
                            .on_hover_text("auto, ou um valor como 10u (10 µs)");
                        ui.end_row();
                        ui.label("Velocidade");
                        let b = ui
                            .add(TextEdit::singleline(&mut speed).desired_width(90.0))
                            .on_hover_text("1 = tempo real; 0.1 = dez vezes mais devagar");
                        ui.end_row();
                        if a.changed() || b.changed() {
                            d.sch
                                .settings
                                .insert("dt".into(), Value::String(dt.clone()));
                            d.sch
                                .settings
                                .insert("speed".into(), Value::String(speed.clone()));
                            d.touched();
                        }
                    });
                ui.label(
                    RichText::new("Valem a partir da próxima simulação (F5).")
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
            });
        self.settings_open = open;
    }

    // ------------------------------------------------------------------ biblioteca

    fn palette(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Componentes").strong());
            ui.label(
                RichText::new(format!("{}", self.lib.parts.len()))
                    .color(theme::TEXT_MUTED)
                    .size(11.0),
            );
        });
        ui.add_space(4.0);
        let filter = self.palette_filter.trim().to_lowercase();
        let running = self.live.is_some();
        let mut pick: Option<String> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let groups: Vec<(String, Vec<&ComponentDef>)> = if filter.is_empty() {
                    self.lib.categories().into_iter().collect()
                } else {
                    vec![("Resultados".to_string(), self.lib.search(&filter))]
                };
                for (cat, parts) in groups {
                    let header =
                        egui::CollapsingHeader::new(RichText::new(&cat).strong().size(12.5))
                            .id_salt(&cat)
                            .default_open(true)
                            .open(if filter.is_empty() { None } else { Some(true) });
                    header.show(ui, |ui| {
                        for cd in parts {
                            let active = matches!(&self.tool, Tool::Place(id) if id == &cd.id);
                            let resp = palette_row(ui, cd, active, !running);
                            let resp = resp.on_hover_text(if cd.description.is_empty() {
                                cd.name.clone()
                            } else {
                                format!("{}\n\n{}", cd.name, cd.description)
                            });
                            if resp.clicked() && !running {
                                pick = Some(cd.id.clone());
                            }
                        }
                    });
                }
            });
        if let Some(id) = pick {
            self.place_rotation = 0;
            self.place_mirror = false;
            self.set_tool(Tool::Place(id));
            self.page = Page::Editor;
        }
    }

    // ------------------------------------------------------------------ propriedades

    fn properties(&mut self, ui: &mut egui::Ui) {
        let Some(d) = self.doc.as_mut() else { return };
        let running = self.live.is_some();
        if !d.has_selection() {
            ui.add_space(6.0);
            ui.label(RichText::new("Propriedades").strong().size(15.0));
            ui.label(
                RichText::new("Clique numa peça ou num fio para ver e mudar os valores.")
                    .color(theme::TEXT_MUTED)
                    .size(12.0),
            );
            ui.add_space(10.0);
            ui.label(RichText::new("Esquema").strong());
            egui::Grid::new("resumo")
                .num_columns(2)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Peças").color(theme::TEXT_MUTED));
                    ui.label(d.sch.instances.len().to_string());
                    ui.end_row();
                    ui.label(RichText::new("Fios").color(theme::TEXT_MUTED));
                    ui.label(d.sch.wires.len().to_string());
                    ui.end_row();
                    if let Some(p) = &d.path {
                        ui.label(RichText::new("Arquivo").color(theme::TEXT_MUTED));
                        ui.label(
                            RichText::new(
                                p.file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default(),
                            )
                            .size(12.0),
                        );
                        ui.end_row();
                    }
                });
            if let Some(desc) = d.sch.settings.get("description").and_then(Value::as_str) {
                ui.add_space(8.0);
                ui.label(RichText::new(desc).color(theme::TEXT_MUTED).size(12.0));
            }
            if let Some(l) = &self.live {
                ui.add_space(10.0);
                ui.label(RichText::new("Simulação").strong());
                egui::Grid::new("sim_resumo")
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Tempo").color(theme::TEXT_MUTED));
                        ui.label(
                            RichText::new(format_value(l.sim.t, "s", 4))
                                .monospace()
                                .color(theme::LIVE_TEXT),
                        );
                        ui.end_row();
                        ui.label(RichText::new("Passo").color(theme::TEXT_MUTED));
                        ui.label(RichText::new(format_value(l.dt, "s", 3)).monospace());
                        ui.end_row();
                        ui.label(RichText::new("Ritmo").color(theme::TEXT_MUTED));
                        ui.label(
                            RichText::new(format!("{:.0}% do tempo real", l.ratio * 100.0))
                                .monospace(),
                        );
                        ui.end_row();
                    });
                ui.label(
                    RichText::new("Passe o mouse num fio para ver a tensão.")
                        .color(theme::TEXT_MUTED)
                        .size(11.5),
                );
            }
            return;
        }
        if d.sel_insts.len() == 1 && d.sel_wires.is_empty() {
            let r = d.sel_insts.iter().next().unwrap().clone();
            let Some(idx) = d.sch.instances.iter().position(|i| i.ref_ == r) else {
                return;
            };
            let Ok(cd) = self.lib.get(&d.sch.instances[idx].part) else {
                ui.label(format!(
                    "{r}: componente {} fora da biblioteca",
                    d.sch.instances[idx].part
                ));
                return;
            };
            let cd = cd.clone();
            ui.add_space(6.0);
            ui.label(RichText::new(&cd.name).strong().size(15.0));
            ui.label(
                RichText::new(&cd.category)
                    .color(theme::TEXT_MUTED)
                    .size(11.5),
            );
            if !cd.description.is_empty() {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(&cd.description)
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
            }
            if !cd.datasheet.is_empty() {
                ui.hyperlink_to("Folha de dados", &cd.datasheet);
            }
            ui.separator();
            let mut changed = false;
            egui::Grid::new("props")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Referência");
                    if self.ref_edit.is_empty()
                        || !ui.memory(|m| m.has_focus(egui::Id::unique("ref_edit")))
                    {
                        self.ref_edit = r.clone();
                    }
                    let resp = ui.add_enabled(
                        !running,
                        TextEdit::singleline(&mut self.ref_edit)
                            .id(egui::Id::unique("ref_edit"))
                            .desired_width(120.0),
                    );
                    if resp.lost_focus() {
                        let new = self.ref_edit.trim().to_string();
                        if !new.is_empty() && new != r {
                            if d.sch.find(&new).is_some() {
                                self.message = format!("Já existe uma peça {new}.");
                            } else {
                                let before = d.sch.clone();
                                d.sch.instances[idx].ref_ = new.clone();
                                d.sel_insts = [new.clone()].into();
                                d.commit("Renomear", before);
                            }
                        }
                    }
                    ui.end_row();
                    for p in &cd.parameters {
                        let label = if p.label.is_empty() {
                            p.name.clone()
                        } else {
                            p.label.clone()
                        };
                        let lr = ui.label(&label);
                        if !p.description.is_empty() {
                            lr.on_hover_text(&p.description);
                        }
                        let inst = &mut d.sch.instances[idx];
                        let mut v = inst
                            .params
                            .get(&p.name)
                            .cloned()
                            .unwrap_or_else(|| p.default.clone());
                        let before_v = v.clone();
                        let editable = !running || p.kind != "file";
                        ui.add_enabled_ui(editable, |ui| match p.kind.as_str() {
                            "choice" => {
                                egui::ComboBox::from_id_salt(("param", &p.name))
                                    .selected_text(&v)
                                    .width(130.0)
                                    .show_ui(ui, |ui| {
                                        for o in &p.options {
                                            ui.selectable_value(&mut v, o.clone(), o);
                                        }
                                    });
                            }
                            "bool" => {
                                let mut b = ["1", "1.0", "true", "sim"]
                                    .contains(&v.trim().to_lowercase().as_str());
                                if ui.checkbox(&mut b, "").changed() {
                                    v = if b { "1".into() } else { "0".into() };
                                }
                            }
                            "file" => {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        TextEdit::singleline(&mut v)
                                            .desired_width(110.0)
                                            .hint_text("(nenhum)"),
                                    );
                                    if ui
                                        .small_button("…")
                                        .on_hover_text("Escolher o firmware (.hex ou .c para o PIC, .uf2 para o Pico, .ino para o Uno R4 e o ESP32)")
                                        .clicked()
                                    {
                                        let mut dlg = rfd::FileDialog::new()
                                            .set_title("Escolher firmware")
                                            .add_filter("Firmware", &["hex", "c", "uf2", "elf", "bin", "ino"])
                                            .add_filter("Todos os arquivos", &["*"]);
                                        if let Some(dir) = &d.sch.base_dir {
                                            dlg = dlg.set_directory(dir);
                                        }
                                        if let Some(f) = dlg.pick_file() {
                                            v = relative_to(&f, d.sch.base_dir.as_deref());
                                        }
                                    }
                                });
                            }
                            _ => {
                                ui.horizontal(|ui| {
                                    let te =
                                        ui.add(TextEdit::singleline(&mut v).desired_width(100.0));
                                    if !p.unit.is_empty() {
                                        ui.label(RichText::new(&p.unit).color(theme::TEXT_MUTED));
                                    }
                                    if p.kind == "number" && te.has_focus() {
                                        te.on_hover_text(
                                            "Aceita prefixos: 4k7, 10u, 2.2n, 1M (mega), 1m (mili)",
                                        );
                                    }
                                });
                            }
                        });
                        if v != before_v {
                            if self.edit_before.is_none() {
                                self.edit_before = Some(d.sch.clone());
                            }
                            d.sch.instances[idx].params.insert(p.name.clone(), v);
                            d.touched();
                            changed = true;
                        }
                        ui.end_row();
                    }
                });
            if changed {
                if let Some(l) = self.live.as_mut() {
                    if let Err(e) = l.apply_params(&d.sch, &self.lib, &r) {
                        self.message = format!("{r}: {e}");
                    }
                }
                if let Err(e) = cd.numeric_params(&d.sch.instances[idx].params) {
                    self.message = format!("{r}: {e}");
                }
            }
            ui.separator();
            ui.add_enabled_ui(!running, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Girar 90°").clicked() {
                        self.place_rotation = 0;
                        let before = d.sch.clone();
                        d.sch.instances[idx].rotation = (d.sch.instances[idx].rotation + 90) % 360;
                        d.commit("Girar", before);
                    }
                    if ui.button("Espelhar").clicked() {
                        let before = d.sch.clone();
                        d.sch.instances[idx].mirror = !d.sch.instances[idx].mirror;
                        d.commit("Espelhar", before);
                    }
                    if ui
                        .button(RichText::new("Apagar").color(theme::ERROR))
                        .clicked()
                    {
                        let before = d.sch.clone();
                        d.sch.instances.remove(idx);
                        d.clear_selection();
                        d.commit("Apagar", before);
                    }
                });
            });
            let inst = d.sch.instances.get(idx);
            if let (Some(inst), Some(l)) = (inst, &self.live) {
                ui.separator();
                ui.label(RichText::new("Ao vivo").strong());
                egui::Grid::new("ao_vivo").num_columns(2).show(ui, |ui| {
                    for pin in &cd.pins {
                        let Some(net) = l.net.net(&inst.ref_, &pin.name) else {
                            continue;
                        };
                        let v = l.sim.voltage(net).unwrap_or(0.0);
                        ui.label(RichText::new(format!("V({})", pin.name)).monospace());
                        ui.label(
                            RichText::new(format_value(v, "V", 4))
                                .monospace()
                                .color(theme::LIVE_TEXT),
                        );
                        ui.end_row();
                    }
                    if let Some(prims) = l.net.instance_prims.get(&inst.ref_) {
                        for name in prims.iter().take(6) {
                            if let Some(i) = l.sim.current(name) {
                                ui.label(
                                    RichText::new(format!(
                                        "I({})",
                                        name.split('.').nth(1).unwrap_or(name)
                                    ))
                                    .monospace(),
                                );
                                ui.label(
                                    RichText::new(format_value(i, "A", 4))
                                        .monospace()
                                        .color(theme::LIVE_TEXT),
                                );
                                ui.end_row();
                            }
                        }
                    }
                });
            }
        } else {
            ui.add_space(6.0);
            let (ni, nw) = (d.sel_insts.len(), d.sel_wires.len());
            ui.label(
                RichText::new(if ni + nw == 1 {
                    "Fio".to_string()
                } else {
                    format!("{ni} peça(s), {nw} fio(s)")
                })
                .strong()
                .size(15.0),
            );
            if nw == 1 && ni == 0 {
                let k = *d.sel_wires.iter().next().unwrap();
                if let Some(w) = d.sch.wires.get(k) {
                    let len: i32 = w
                        .segments()
                        .map(|(a, b)| (a.0 - b.0).abs() + (a.1 - b.1).abs())
                        .sum();
                    ui.label(
                        RichText::new(format!(
                            "{} trecho(s), {} unidades de grade",
                            w.points.len().saturating_sub(1),
                            len / GRID
                        ))
                        .color(theme::TEXT_MUTED),
                    );
                    if let Some(l) = &self.live {
                        if let Some(Some(net)) = l.net.wire_net.get(k) {
                            ui.label(
                                RichText::new(format!(
                                    "Rede {net}: {}",
                                    format_value(l.sim.voltage(net).unwrap_or(0.0), "V", 4)
                                ))
                                .color(theme::LIVE_TEXT),
                            );
                        }
                    }
                }
            }
            ui.add_space(6.0);
            ui.add_enabled_ui(!running, |ui| {
                if ui
                    .button(RichText::new("Apagar seleção").color(theme::ERROR))
                    .clicked()
                {
                    self.delete_selection();
                }
            });
        }
    }

    // ------------------------------------------------------------------ esquema

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let ctx = ui.ctx().clone();
        let lib = &self.lib;
        let Some(d) = self.doc.as_mut() else { return };
        if d.needs_fit && rect.width() > 50.0 {
            d.needs_fit = false;
            fit_view(d, lib, rect);
        }
        // zoom na roda (no cursor) e arraste da vista
        let (hover, scroll, zoom_delta, middle_down, space) = ctx.input(|i| {
            (
                i.pointer.hover_pos(),
                i.smooth_scroll_delta.y,
                i.zoom_delta(),
                i.pointer.middle_down(),
                i.key_down(Key::Space),
            )
        });
        if let Some(m) = hover.filter(|m| rect.contains(*m)) {
            let factor = zoom_delta * (scroll * 0.0018).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let new_zoom = (d.zoom * factor).clamp(0.25, 12.0);
                let origin = rect.min + d.pan;
                let w = (m - origin) / d.zoom;
                d.pan = (m - w * new_zoom) - rect.min;
                d.zoom = new_zoom;
            }
        }
        let view = View {
            origin: rect.min + d.pan,
            zoom: d.zoom,
        };
        // fundo azul liso, sem grade
        painter.rect_filled(rect, 0.0, theme::CANVAS);
        let pointer = hover.filter(|m| rect.contains(*m));
        let world = pointer.map(|m| view.to_world(m));
        if let Some(w) = world {
            self.cursor = snap(w);
        }
        let running = self.live.is_some();
        // conectividade (junções e pinos soltos)
        let (junctions, open_pins) = match d.connectivity(lib) {
            Some(c) => {
                let mut count: HashMap<&str, usize> = HashMap::new();
                for n in c.pin_net.values() {
                    *count.entry(n.as_str()).or_default() += 1;
                }
                let wired: BTreeSet<&str> =
                    c.wire_net.iter().flatten().map(String::as_str).collect();
                let open: BTreeSet<(String, String)> = c
                    .pin_net
                    .iter()
                    .filter(|(_, n)| {
                        count.get(n.as_str()).copied().unwrap_or(0) <= 1
                            && !wired.contains(n.as_str())
                    })
                    .map(|(k, _)| k.clone())
                    .collect();
                (c.junctions.clone(), open)
            }
            None => (vec![], BTreeSet::new()),
        };
        // fios
        let wire_w = (1.6 * view.zoom).clamp(1.0, 4.0);
        for (k, w) in d.sch.wires.iter().enumerate() {
            let color = if d.sel_wires.contains(&k) {
                theme::SELECTED
            } else {
                self.live
                    .as_ref()
                    .and_then(|l| l.wire_colors.get(k).copied().flatten())
                    .unwrap_or(theme::WIRE)
            };
            let pts: Vec<Pos2> = w
                .points
                .iter()
                .map(|p| view.to_screen(p.0 as f32, p.1 as f32))
                .collect();
            if pts.len() >= 2 {
                painter.add(Shape::line(
                    pts,
                    Stroke::new(
                        if d.sel_wires.contains(&k) {
                            wire_w + 1.0
                        } else {
                            wire_w
                        },
                        color,
                    ),
                ));
            }
        }
        if let Some((k, i)) = d.sel_seg {
            if let Some(w) = d.sch.wires.get(k) {
                if i + 1 < w.points.len() {
                    let (a, b) = (w.points[i], w.points[i + 1]);
                    painter.line_segment(
                        [view.to_screen(a.0 as f32, a.1 as f32), view.to_screen(b.0 as f32, b.1 as f32)],
                        Stroke::new(wire_w + 2.0, theme::SELECTED),
                    );
                }
            }
        }
        for j in &junctions {
            let c = self
                .live
                .as_ref()
                .and_then(|l| {
                    d.sch
                        .wires
                        .iter()
                        .position(|w| {
                            w.points.contains(j) || w.segments().any(|(a, b)| on_segment(*j, a, b))
                        })
                        .and_then(|k| l.wire_colors.get(k).copied().flatten())
                })
                .unwrap_or(theme::WIRE);
            painter.circle_filled(
                view.to_screen(j.0 as f32, j.1 as f32),
                (3.2 * view.zoom).clamp(2.5, 7.0),
                c,
            );
        }
        // peças
        let mut hover_inst: Option<String> = None;
        let mut hover_pin: Option<(String, String, Point)> = None;
        let mut hover_wire: Option<usize> = None;
        if let Some(w) = world {
            let tol = PIN_PX / view.zoom;
            'pins: for inst in d.sch.instances.iter().rev() {
                let Ok(cd) = lib.get(&inst.part) else {
                    continue;
                };
                for (name, p) in inst.pin_positions(cd) {
                    if ((p.0 as f32 - w.0).powi(2) + (p.1 as f32 - w.1).powi(2)).sqrt() <= tol {
                        hover_pin = Some((inst.ref_.clone(), name, p));
                        break 'pins;
                    }
                }
            }
            for inst in d.sch.instances.iter().rev() {
                let Ok(cd) = lib.get(&inst.part) else {
                    continue;
                };
                let (x0, y0, x1, y1) = world_box(cd, inst);
                if w.0 >= x0 - 3.0 && w.0 <= x1 + 3.0 && w.1 >= y0 - 3.0 && w.1 <= y1 + 3.0 {
                    hover_inst = Some(inst.ref_.clone());
                    break;
                }
            }
            let wt = WIRE_PX / view.zoom;
            hover_wire = d
                .sch
                .wires
                .iter()
                .position(|wire| wire.segments().any(|(a, b)| dist_to_segment(w, a, b) <= wt));
        }
        let label_font = FontId::proportional((symbol::LABEL_SIZE * view.zoom).max(1.0));
        for inst in &d.sch.instances {
            let Ok(cd) = lib.get(&inst.part) else {
                let p = view.to_screen(inst.x as f32, inst.y as f32);
                painter.text(
                    p,
                    Align2::CENTER_CENTER,
                    format!("? {}", inst.part),
                    FontId::proportional(11.0),
                    theme::ERROR,
                );
                continue;
            };
            let at = placement(inst);
            let sel = d.sel_insts.contains(&inst.ref_);
            let srect = symbol::symbol_rect(&view, cd, &at);
            let interactive_hover =
                running && cd.interactive.is_some() && hover_inst.as_deref() == Some(&inst.ref_);
            if sel
                || (hover_inst.as_deref() == Some(&inst.ref_)
                    && (self.tool == Tool::Select)
                    && hover_pin.is_none()
                    && (!running || interactive_hover))
            {
                let c = if sel { theme::SELECTED } else { theme::ACCENT };
                let b = srect.expand(5.0 * view.zoom);
                painter.rect_filled(
                    b,
                    4.0 * view.zoom,
                    c.gamma_multiply(if sel { 0.13 } else { 0.07 }),
                );
                painter.rect_stroke(
                    b,
                    4.0 * view.zoom,
                    Stroke::new(0.9, c.gamma_multiply(if sel { 1.0 } else { 0.6 })),
                    egui::StrokeKind::Middle,
                );
            }
            let live_state = self.live.as_ref().and_then(|l| l.lives.get(&inst.ref_));
            let params = cd.text_params(&inst.params);
            symbol::draw_symbol(
                &painter,
                &view,
                cd,
                &params,
                &at,
                sel.then_some(theme::SELECTED),
                live_state,
                live::closed_state(cd, &inst.params),
                1.0,
            );
            if live_state.is_none() {
                for disp in &cd.display {
                    if disp.get("type").and_then(Value::as_str) == Some("value") {
                        let x = disp.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                        let y = disp.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                        let (wx, wy) = at.map(x, y);
                        symbol::draw_lcd(
                            &painter,
                            "– – –",
                            view.to_screen(wx, wy),
                            view.zoom,
                            disp.get("align")
                                .and_then(Value::as_str)
                                .unwrap_or("center"),
                        );
                    }
                }
            }
            // rótulos (referência e valores)
            if view.zoom * symbol::LABEL_SIZE >= 4.0 {
                let lines = label_lines(cd, inst);
                let h = symbol::LABEL_SIZE * 1.3 * view.zoom;
                let pins_right = inst
                    .pin_positions(cd)
                    .iter()
                    .any(|(_, p)| view.to_screen(p.0 as f32, p.1 as f32).x >= srect.max.x - 1.0);
                let vertical = srect.height() > srect.width() * 1.2 && !pins_right;
                if vertical {
                    let mut y = srect.center().y - h * lines.len() as f32 / 2.0 + h / 2.0;
                    for (t, c) in &lines {
                        painter.text(
                            pos2(srect.max.x + 7.0 * view.zoom, y),
                            Align2::LEFT_CENTER,
                            t,
                            label_font.clone(),
                            *c,
                        );
                        y += h;
                    }
                } else {
                    if let Some((t, c)) = lines.first() {
                        painter.text(
                            pos2(srect.center().x, srect.min.y - 2.0 * view.zoom),
                            Align2::CENTER_BOTTOM,
                            t,
                            label_font.clone(),
                            *c,
                        );
                    }
                    let mut y = srect.max.y + 2.0 * view.zoom;
                    for (t, c) in lines.iter().skip(1) {
                        painter.text(
                            pos2(srect.center().x, y),
                            Align2::CENTER_TOP,
                            t,
                            label_font.clone(),
                            *c,
                        );
                        y += h;
                    }
                }
            }
            // pinos soltos
            let show_open = cd.pins.len() <= 8 || sel || hover_inst.as_deref() == Some(&inst.ref_);
            if !running && show_open {
                for (name, p) in inst.pin_positions(cd) {
                    if open_pins.contains(&(inst.ref_.clone(), name)) {
                        painter.circle_stroke(
                            view.to_screen(p.0 as f32, p.1 as f32),
                            (2.4 * view.zoom).clamp(1.5, 5.0),
                            Stroke::new(1.0, theme::OPEN_END),
                        );
                    }
                }
            }
        }
        // pino sob o cursor
        if let Some((_, _, p)) = &hover_pin {
            if !running {
                let c = view.to_screen(p.0 as f32, p.1 as f32);
                let r = (4.2 * view.zoom).clamp(3.0, 9.0);
                painter.circle_filled(c, r, theme::PIN_HOVER.gamma_multiply(0.25));
                painter.circle_stroke(c, r, Stroke::new(1.3, theme::PIN_HOVER));
            }
        }
        // ------------------------------------------------------------------ entrada
        let (pressed, released, double, secondary, primary_down, shift, cmd) = ctx.input(|i| {
            (
                i.pointer.button_pressed(PointerButton::Primary),
                i.pointer.button_released(PointerButton::Primary),
                i.pointer.button_double_clicked(PointerButton::Primary),
                i.pointer.button_clicked(PointerButton::Secondary),
                i.pointer.primary_down(),
                i.modifiers.shift,
                i.modifiers.command,
            )
        });
        let in_canvas = pointer.is_some() && resp.hovered();
        let mut cursor_icon = None;
        // vista: botão do meio, ou espaço + botão principal
        if (middle_down || (space && primary_down))
            && (in_canvas || matches!(self.drag, Some(Drag::Pan)))
        {
            if !matches!(self.drag, Some(Drag::Box { .. }) | Some(Drag::Move { .. })) {
                self.drag = Some(Drag::Pan);
                if space {
                    self.space_panned = true;
                }
                let delta = ctx.input(|i| i.pointer.delta());
                d.pan += delta;
                cursor_icon = Some(egui::CursorIcon::Grabbing);
            }
        } else if matches!(self.drag, Some(Drag::Pan)) {
            self.drag = None;
        }
        let snapped = world.map(snap);
        let pin_or_grid = hover_pin.as_ref().map(|h| h.2).or(snapped);
        // trecho de fio sob o cursor (fio, segmento)
        let seg_under = world.and_then(|w| {
            let wt = WIRE_PX / view.zoom;
            d.sch.wires.iter().enumerate().find_map(|(k, wire)| {
                wire.points
                    .windows(2)
                    .position(|s| s[0] != s[1] && dist_to_segment(w, s[0], s[1]) <= wt)
                    .map(|i| (k, i))
            })
        });
        // dois cliques num fio escolhem só aquele trecho, que pode ser arrastado
        if double && in_canvas && self.draft.is_none() && self.tool == Tool::Select && hover_pin.is_none() {
            if let Some(hit) = seg_under {
                d.sel_insts.clear();
                d.sel_wires.clear();
                d.sel_seg = Some(hit);
                self.drag = None;
                self.message = "Trecho do fio escolhido: arraste para mover, Esc solta.".into();
            }
        }
        let seg_hit = seg_under.filter(|h| d.sel_seg == Some(*h) && hover_pin.is_none());
        let mut action_msg: Option<String> = None;
        if running {
            // simulação: clicar nas peças interativas
            if in_canvas && pressed && !space {
                if let Some(r) = hover_inst.clone() {
                    let interactive = d
                        .sch
                        .find(&r)
                        .and_then(|i| lib.get(&i.part).ok())
                        .is_some_and(|cd| cd.interactive.is_some());
                    d.sel_insts = [r.clone()].into();
                    d.sel_wires.clear();
                    if interactive {
                        self.held = Some(r.clone());
                        self.pending_interact.push((r, 0, true, world));
                    }
                } else {
                    d.clear_selection();
                }
            }
            if in_canvas && secondary {
                if let Some(r) = hover_inst.clone() {
                    self.pending_interact.push((r, 1, true, world));
                }
            }
            if released {
                if let Some(r) = self.held.take() {
                    self.pending_interact.push((r, 0, false, None));
                }
            }
            if let Some(r) = &hover_inst {
                if d.sch
                    .find(r)
                    .and_then(|i| lib.get(&i.part).ok())
                    .is_some_and(|cd| cd.interactive.is_some())
                {
                    cursor_icon = Some(egui::CursorIcon::PointingHand);
                }
            }
            // tensão do fio sob o cursor
            if let (Some(k), Some(l), Some(m)) = (hover_wire, &self.live, pointer) {
                if let Some(Some(net)) = l.net.wire_net.get(k) {
                    let v = l.sim.voltage(net).unwrap_or(0.0);
                    tooltip(&painter, m, &format!("{net}: {}", format_value(v, "V", 4)));
                }
            }
        } else {
            match self.tool.clone() {
                Tool::Place(id) => {
                    if let (Ok(cd), Some(p)) = (lib.get(&id), snapped) {
                        let at = Placement {
                            x: p.0 as f32,
                            y: p.1 as f32,
                            rotation: self.place_rotation,
                            mirror: self.place_mirror,
                        };
                        let params = cd.text_params(&cd.default_params());
                        symbol::draw_symbol(
                            &painter,
                            &view,
                            cd,
                            &params,
                            &at,
                            Some(theme::ACCENT),
                            None,
                            live::closed_state(cd, &cd.default_params()),
                            0.75,
                        );
                        if in_canvas && pressed && !space {
                            let before = d.sch.clone();
                            let rot = self.place_rotation;
                            let mir = self.place_mirror;
                            let r = d
                                .sch
                                .add_full(cd, p.0, p.1, rot, mir, BTreeMap::new(), None)
                                .ref_
                                .clone();
                            d.sel_insts = [r.clone()].into();
                            d.sel_wires.clear();
                            d.commit("Colocar", before);
                            action_msg = Some(format!(
                                "{r} colocado. Clique de novo para outro, Esc termina."
                            ));
                        }
                    }
                    if in_canvas && secondary {
                        self.tool = Tool::Select;
                        action_msg = Some("Pronto.".into());
                    }
                    cursor_icon = Some(egui::CursorIcon::Crosshair);
                }
                tool => {
                    // fio em andamento
                    if let Some(dr) = self.draft.as_mut() {
                        cursor_icon = Some(egui::CursorIcon::Crosshair);
                        if let Some(mut p) = pin_or_grid {
                            let last = *dr.points.last().unwrap();
                            // Fio quase reto vira reto: um desvio de até uma divisão some.
                            if hover_pin.is_none() {
                                let (ddx, ddy) = (p.0 - last.0, p.1 - last.1);
                                if ddx.abs() <= GRID && ddy.abs() >= 3 * GRID {
                                    p.0 = last.0;
                                } else if ddy.abs() <= GRID && ddx.abs() >= 3 * GRID {
                                    p.1 = last.1;
                                }
                            }
                            if dr.horizontal_first.is_none() && p != last {
                                dr.horizontal_first =
                                    Some((p.0 - last.0).abs() >= (p.1 - last.1).abs());
                            }
                            let path = route(last, p, dr.horizontal_first.unwrap_or(true));
                            let mut pts: Vec<Pos2> = dr
                                .points
                                .iter()
                                .map(|q| view.to_screen(q.0 as f32, q.1 as f32))
                                .collect();
                            pts.extend(
                                path.iter()
                                    .skip(1)
                                    .map(|q| view.to_screen(q.0 as f32, q.1 as f32)),
                            );
                            if pts.len() >= 2 {
                                painter.extend(Shape::dashed_line(
                                    &pts,
                                    Stroke::new(wire_w, theme::WIRE),
                                    6.0,
                                    4.0,
                                ));
                            }
                            if in_canvas && (pressed || double) && !space {
                                let start = dr.points[0];
                                dr.points.extend(path.into_iter().skip(1));
                                dr.horizontal_first = None;
                                let on_pin = hover_pin.as_ref().is_some_and(|h| h.2 != start);
                                let on_wire = d.sch.wires.iter().any(|w| {
                                    w.points.contains(&p)
                                        || w.segments().any(|(a, b)| on_segment(p, a, b))
                                });
                                if on_pin || on_wire || double {
                                    let pts = simplify(&dr.points);
                                    self.draft = None;
                                    if pts.len() >= 2 {
                                        let before = d.sch.clone();
                                        d.sch.connect(&pts);
                                        d.commit("Fio", before);
                                        action_msg = Some("Fio criado.".into());
                                    }
                                }
                            }
                        }
                        if in_canvas && secondary {
                            self.draft = None;
                            action_msg = Some("Fio cancelado.".into());
                        }
                    } else if in_canvas && pressed && !space && seg_hit.is_some() && tool != Tool::Wire {
                        let (k, i) = seg_hit.unwrap();
                        let w = &d.sch.wires[k];
                        if let Some(p) = snapped {
                            self.drag = Some(Drag::Segment {
                                wire: k,
                                seg: i,
                                start: p,
                                before: d.sch.clone(),
                                horizontal: w.points[i].1 == w.points[i + 1].1,
                                moved: false,
                            });
                        }
                    } else if in_canvas && pressed && !space {
                        let start_wire = tool == Tool::Wire || hover_pin.is_some();
                        if start_wire {
                            if let Some(p) = pin_or_grid {
                                self.draft = Some(WireDraft {
                                    points: vec![p],
                                    horizontal_first: None,
                                });
                                d.clear_selection();
                            }
                        } else if let Some(r) = hover_inst.clone() {
                            if shift || cmd {
                                if !d.sel_insts.remove(&r) {
                                    d.sel_insts.insert(r);
                                }
                            } else if !d.sel_insts.contains(&r) {
                                d.sel_insts = [r].into();
                                d.sel_wires.clear();
                            }
                            if let Some(p) = snapped {
                                self.drag = Some(Drag::Move {
                                    start: p,
                                    before: d.sch.clone(),
                                    moved: false,
                                });
                            }
                        } else if let Some(k) = hover_wire {
                            if shift || cmd {
                                if !d.sel_wires.remove(&k) {
                                    d.sel_wires.insert(k);
                                }
                            } else if !d.sel_wires.contains(&k) {
                                d.sel_wires = [k].into();
                                d.sel_insts.clear();
                            }
                            d.sel_seg = None;
                            if let Some(p) = snapped {
                                self.drag = Some(Drag::Move {
                                    start: p,
                                    before: d.sch.clone(),
                                    moved: false,
                                });
                            }
                        } else if let Some(m) = pointer {
                            if !(shift || cmd) {
                                d.clear_selection();
                            }
                            self.drag = Some(Drag::Box { start: m });
                        }
                    }
                    if tool == Tool::Wire || hover_pin.is_some() {
                        cursor_icon.get_or_insert(egui::CursorIcon::Crosshair);
                    }
                    // menu de contexto
                    if in_canvas && secondary && self.draft.is_none() {
                        if let (Some(r), Some(m)) = (hover_inst.clone(), pointer) {
                            if !d.sel_insts.contains(&r) {
                                d.sel_insts = [r.clone()].into();
                                d.sel_wires.clear();
                            }
                            self.context = Some((r, m));
                        } else if tool == Tool::Wire {
                            self.tool = Tool::Select;
                        }
                    }
                    if let Some((r, p, pin_pos)) = &hover_pin {
                        if self.draft.is_none() {
                            if let Some(m) = pointer {
                                let _ = pin_pos;
                                tooltip(&painter, m, &format!("{r}.{p}"));
                            }
                        }
                    }
                }
            }
        }
        // arrastes
        match self.drag.take() {
            Some(Drag::Move {
                start,
                before,
                moved,
            }) => {
                if primary_down {
                    let p = snapped.unwrap_or(start);
                    let (dx, dy) = (p.0 - start.0, p.1 - start.1);
                    if dx != 0 || dy != 0 || moved {
                        move_selection(d, lib, &before, dx, dy);
                        d.version += 1;
                    }
                    self.drag = Some(Drag::Move {
                        start,
                        before,
                        moved: moved || dx != 0 || dy != 0,
                    });
                    cursor_icon = Some(egui::CursorIcon::Grabbing);
                } else if moved && d.sch != before {
                    d.commit("Mover", before);
                }
            }
            Some(Drag::Segment {
                wire,
                seg,
                start,
                before,
                horizontal,
                moved,
            }) => {
                if primary_down {
                    let p = snapped.unwrap_or(start);
                    let off = if horizontal { p.1 - start.1 } else { p.0 - start.0 };
                    let mut pts = before.wires[wire].points.clone();
                    let mut i = seg;
                    // As pontas presas a pinos não saem do lugar: o trecho ganha uma perninha.
                    if i == 0 {
                        pts.insert(0, pts[0]);
                        i += 1;
                    }
                    if i + 2 == pts.len() {
                        let l = *pts.last().unwrap();
                        pts.push(l);
                    }
                    for j in [i, i + 1] {
                        if horizontal {
                            pts[j].1 += off;
                        } else {
                            pts[j].0 += off;
                        }
                    }
                    d.sch.wires = before.wires.clone();
                    d.sch.wires[wire].points = pts;
                    d.sel_seg = Some((wire, i));
                    d.version += 1;
                    self.drag = Some(Drag::Segment {
                        wire,
                        seg,
                        start,
                        before,
                        horizontal,
                        moved: moved || off != 0,
                    });
                    cursor_icon = Some(if horizontal {
                        egui::CursorIcon::ResizeVertical
                    } else {
                        egui::CursorIcon::ResizeHorizontal
                    });
                } else if moved && d.sch != before {
                    let w = &mut d.sch.wires[wire];
                    let (a, b) = d.sel_seg.and_then(|(_, i)| Some((*w.points.get(i)?, *w.points.get(i + 1)?))).unwrap_or(((0, 0), (0, 0)));
                    w.points = simplify(&w.points);
                    d.sel_seg = w.points.windows(2).position(|s| s[0] == a && s[1] == b).map(|i| (wire, i));
                    d.commit("Mover trecho", before);
                }
            }
            Some(Drag::Box { start }) => {
                if let Some(m) = ctx.input(|i| i.pointer.latest_pos()) {
                    let r = Rect::from_two_pos(start, m);
                    if primary_down {
                        painter.rect_filled(r, 0.0, theme::ACCENT.gamma_multiply(0.08));
                        painter.rect_stroke(
                            r,
                            0.0,
                            Stroke::new(1.0, theme::ACCENT),
                            egui::StrokeKind::Middle,
                        );
                        self.drag = Some(Drag::Box { start });
                    } else if r.width() > 3.0 || r.height() > 3.0 {
                        let (a, b) = (view.to_world(r.min), view.to_world(r.max));
                        for inst in &d.sch.instances {
                            let Ok(cd) = lib.get(&inst.part) else {
                                continue;
                            };
                            let (x0, y0, x1, y1) = world_box(cd, inst);
                            if x0 >= a.0 && x1 <= b.0 && y0 >= a.1 && y1 <= b.1 {
                                d.sel_insts.insert(inst.ref_.clone());
                            }
                        }
                        for (k, w) in d.sch.wires.iter().enumerate() {
                            if w.points.iter().all(|p| {
                                p.0 as f32 >= a.0
                                    && p.0 as f32 <= b.0
                                    && p.1 as f32 >= a.1
                                    && p.1 as f32 <= b.1
                            }) {
                                d.sel_wires.insert(k);
                            }
                        }
                    }
                }
            }
            other => self.drag = other,
        }
        if let Some(c) = cursor_icon {
            ctx.set_cursor_icon(c);
        }
        if let Some(m) = action_msg {
            self.message = m;
        }
    }

    fn context_menu(&mut self, ctx: &egui::Context) {
        let Some((r, pos)) = self.context.clone() else {
            return;
        };
        let mut close = false;
        let area = egui::Area::new(egui::Id::unique("menu_peca"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(170.0);
                    ui.label(RichText::new(&r).strong());
                    ui.separator();
                    if ui.button("Girar 90°  (Espaço)").clicked() {
                        self.rotate_selection(false);
                        close = true;
                    }
                    if ui.button("Espelhar  (M)").clicked() {
                        self.rotate_selection(true);
                        close = true;
                    }
                    if ui.button("Duplicar  (Ctrl+D)").clicked() {
                        if self.copy_selection() {
                            self.paste(2 * GRID, 2 * GRID);
                        }
                        close = true;
                    }
                    if ui
                        .button(RichText::new("Apagar  (Delete)").color(theme::ERROR))
                        .clicked()
                    {
                        self.delete_selection();
                        close = true;
                    }
                });
            });
        let clicked_out = ctx.input(|i| i.pointer.any_pressed())
            && !area.response.contains_pointer()
            && !area.response.hovered();
        if close
            || (clicked_out
                && ctx
                    .input(|i| i.pointer.press_origin())
                    .is_some_and(|p| !area.response.rect.contains(p) && p != pos))
        {
            self.context = None;
        }
    }

    // ------------------------------------------------------------------ barra de estado

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.label(
                RichText::new(format!(
                    "X {}  Y {}",
                    self.cursor.0 / GRID,
                    self.cursor.1 / GRID
                ))
                .monospace()
                .size(11.5)
                .color(theme::TEXT_MUTED),
            );
            ui.separator();
            let room = (ui.available_width() - 300.0).max(120.0);
            ui.scope(|ui| {
                ui.set_max_width(room);
                ui.add(
                    egui::Label::new(RichText::new(&self.message).size(12.0).color(theme::TEXT))
                        .truncate(),
                )
                .on_hover_text(&self.message);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let Some(d) = &self.doc else { return };
                if let Some(l) = &self.live {
                    let (c, t) = if l.paused {
                        (theme::WARNING, "Pausada")
                    } else {
                        (theme::PLAY, "Simulando")
                    };
                    ui.label(RichText::new(t).size(11.5).color(c));
                    let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4.0, c);
                    ui.separator();
                }
                ui.label(
                    RichText::new(format!(
                        "{} peças · {} fios · zoom {:.0}%",
                        d.sch.instances.len(),
                        d.sch.wires.len(),
                        d.zoom / 1.6 * 100.0
                    ))
                    .size(11.5)
                    .color(theme::TEXT_MUTED),
                );
            });
        });
    }

    // ------------------------------------------------------------------ página inicial

    /// Tela de início em galeria (igual à do PneumaCAD): "Novo esquema" e um card com
    /// miniatura para cada esquema recente.
    fn start_page(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let full = ui.available_rect_before_wrap();
        let margin = (full.width() * 0.036).clamp(20.0, 70.0);
        let inner = full.shrink2(vec2(margin, 0.0));
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::top_down(Align::Min)),
        );
        let ui = &mut ui;
        ui.add_space(40.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            ui.add(egui::Image::new(&self.small_logo).fit_to_exact_size(vec2(50.0, 50.0)));
            ui.label(RichText::new("Seus esquemas").size(28.0).color(theme::TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                let open = egui::Button::new(RichText::new("Abrir arquivo…").size(15.0))
                    .fill(theme::BUTTON)
                    .stroke(Stroke::NONE)
                    .corner_radius(6.0)
                    .min_size(vec2(132.0, 46.0));
                if ui.add(open).on_hover_text("Ctrl+O").clicked() {
                    self.request(&ctx, Pending::Open);
                }
                search_box(ui, &mut self.recent_filter, vec2(375.0, 50.0));
            });
        });
        ui.add_space(32.0);
        let filter = self.recent_filter.trim().to_lowercase();
        let items: Vec<PathBuf> = self
            .recents
            .iter()
            .filter(|p| filter.is_empty() || p.to_string_lossy().to_lowercase().contains(&filter))
            .cloned()
            .collect();
        let gap = 24.0;
        // espaço para a barra de rolagem não cobrir a última coluna
        let w = ui.available_width() - 12.0;
        let cols = (((w + gap) / (300.0 + gap)).floor() as usize).clamp(2, 6);
        let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let ch = 245.0;
        let mut open: Option<PathBuf> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let total = items.len() + 1;
                let mut k = 0;
                while k < total {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for _ in 0..cols {
                            if k >= total {
                                break;
                            }
                            if k == 0 {
                                if new_card(ui, vec2(cw, ch)).on_hover_text("Ctrl+N").clicked() {
                                    self.request(&ctx, Pending::New);
                                }
                            } else {
                                let p = items[k - 1].clone();
                                self.load_thumb(&p);
                                let (mtime, sch) =
                                    self.thumbs.get(&p).cloned().unwrap_or((None, None));
                                if schematic_card(
                                    ui,
                                    vec2(cw, ch),
                                    &p,
                                    mtime,
                                    sch.as_ref(),
                                    &self.lib,
                                )
                                .clicked()
                                    && p.exists()
                                {
                                    open = Some(p);
                                }
                            }
                            k += 1;
                        }
                    });
                    ui.add_space(gap);
                }
                if items.is_empty() && !filter.is_empty() {
                    ui.label(
                        RichText::new("Nenhum esquema recente com esse nome.")
                            .size(14.0)
                            .color(theme::TEXT_MUTED),
                    );
                }
            });
        if let Some(p) = open {
            self.request(&ctx, Pending::OpenPath(p));
        }
    }

    /// Lê o esquema para a miniatura (de novo só se o arquivo mudou).
    fn load_thumb(&mut self, p: &Path) {
        let mtime = std::fs::metadata(p).and_then(|m| m.modified()).ok();
        if self.thumbs.get(p).is_some_and(|(t, _)| *t == mtime) {
            return;
        }
        let sch = if mtime.is_some() {
            Schematic::load(p).ok()
        } else {
            None
        };
        self.thumbs.insert(p.to_path_buf(), (mtime, sch));
    }

    // ------------------------------------------------------------------ janelas de análise

    fn analysis_windows(&mut self, ctx: &egui::Context) {
        // ponto de operação
        if let Some(rep) = &self.op_win {
            let mut open = true;
            egui::Window::new("Ponto de operação")
                .open(&mut open)
                .default_size([420.0, 460.0])
                .show(ctx, |ui| {
                    for w in &rep.net.warnings {
                        ui.label(
                            RichText::new(format!("Aviso: {w}"))
                                .color(theme::WARNING)
                                .size(12.0),
                        );
                    }
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Tensões dos nós").strong());
                            egui::Grid::new("op_v")
                                .striped(true)
                                .num_columns(2)
                                .spacing([24.0, 3.0])
                                .show(ui, |ui| {
                                    for (n, v) in rep.rows_voltages() {
                                        ui.label(RichText::new(n).monospace());
                                        ui.label(
                                            RichText::new(format_value(v, "V", 4))
                                                .monospace()
                                                .color(theme::LIVE_TEXT),
                                        );
                                        ui.end_row();
                                    }
                                });
                            ui.add_space(8.0);
                            ui.label(RichText::new("Correntes").strong());
                            egui::Grid::new("op_i")
                                .striped(true)
                                .num_columns(2)
                                .spacing([24.0, 3.0])
                                .show(ui, |ui| {
                                    for (n, i) in rep.rows_currents() {
                                        ui.label(RichText::new(n).monospace());
                                        ui.label(
                                            RichText::new(format_value(i, "A", 4))
                                                .monospace()
                                                .color(theme::LIVE_TEXT),
                                        );
                                        ui.end_row();
                                    }
                                });
                        });
                });
            if !open {
                self.op_win = None;
            }
        }
        // diálogo do transiente
        if let Some(dlg) = self.tran_dialog.as_mut() {
            let mut run = false;
            let mut cancel = false;
            egui::Window::new("Análise transiente")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    egui::Grid::new("tran")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Tempo final");
                            ui.add(TextEdit::singleline(&mut dlg.tstop).desired_width(100.0))
                                .on_hover_text("Ex.: 10m = 10 ms");
                            ui.end_row();
                            ui.label("Passo");
                            ui.add(TextEdit::singleline(&mut dlg.step).desired_width(100.0))
                                .on_hover_text("auto, ou um valor como 10u");
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(&mut dlg.uic, "Partir de capacitores descarregados");
                            ui.end_row();
                        });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Simular").color(theme::ACCENT_INK),
                                )
                                .fill(theme::ACCENT),
                            )
                            .clicked()
                        {
                            run = true;
                        }
                        if ui.button("Cancelar").clicked() {
                            cancel = true;
                        }
                    });
                });
            if run {
                let dlg = self.tran_dialog.take().unwrap();
                self.run_transient(dlg);
            } else if cancel {
                self.tran_dialog = None;
            }
        }
        // formas de onda
        if let Some(win) = self.tran_win.as_mut() {
            let mut open = true;
            let mut save_csv = false;
            egui::Window::new("Formas de onda")
                .open(&mut open)
                .default_size([820.0, 460.0])
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (k, (name, _)) in win.report.traces.iter().enumerate() {
                            let mut on = !win.hidden.contains(name);
                            let color = plot::COLORS[k % plot::COLORS.len()];
                            if ui
                                .checkbox(&mut on, RichText::new(name).color(color))
                                .changed()
                            {
                                if on {
                                    win.hidden.remove(name);
                                } else {
                                    win.hidden.insert(name.clone());
                                }
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Salvar CSV…").clicked() {
                                save_csv = true;
                            }
                        });
                    });
                    let traces: Vec<(String, &[f64], Color32)> = win
                        .report
                        .traces
                        .iter()
                        .enumerate()
                        .filter(|(_, (n, _))| !win.hidden.contains(n))
                        .map(|(k, (n, y))| {
                            (
                                n.clone(),
                                y.as_slice(),
                                plot::COLORS[k % plot::COLORS.len()],
                            )
                        })
                        .collect();
                    let h = ui.available_height().max(200.0);
                    plot::plot(ui, win.report.t(), &traces, None, "V", h);
                });
            if save_csv {
                if let Some(p) = rfd::FileDialog::new()
                    .set_title("Salvar formas de onda")
                    .add_filter("CSV", &["csv"])
                    .set_file_name("formas_de_onda.csv")
                    .save_file()
                {
                    match std::fs::write(&p, win.report.to_csv()) {
                        Ok(()) => {
                            self.message =
                                format!("{} pontos salvos em {}", win.report.t().len(), p.display())
                        }
                        Err(e) => self.message = format!("{}: {e}", p.display()),
                    }
                }
            }
            if !open {
                self.tran_win = None;
            }
        }
        // verificação
        if let Some(issues) = &self.erc_win {
            let mut open = true;
            let mut goto: Option<(Vec<String>, Option<Point>)> = None;
            egui::Window::new("Verificação elétrica")
                .open(&mut open)
                .default_size([520.0, 320.0])
                .show(ctx, |ui| {
                    if issues.is_empty() {
                        ui.label(RichText::new("Nenhum problema encontrado.").color(theme::OK));
                    }
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for i in issues {
                                let color = match i.level {
                                    Level::Error => theme::ERROR,
                                    Level::Warning => theme::WARNING,
                                    Level::Info => theme::TEXT_MUTED,
                                };
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(i.level.label()).color(color).strong());
                                    let txt = if i.refs.is_empty() {
                                        i.message.clone()
                                    } else {
                                        format!("{}  ({})", i.message, i.refs.join(", "))
                                    };
                                    let r = ui.add(egui::Label::new(txt).sense(Sense::click()));
                                    if (!i.refs.is_empty() || i.point.is_some())
                                        && r.on_hover_text("Clique para mostrar no esquema")
                                            .clicked()
                                    {
                                        goto = Some((i.refs.clone(), i.point));
                                    }
                                });
                            }
                        });
                });
            if let Some((refs, point)) = goto {
                self.focus(&refs, point, ctx);
            }
            if !open {
                self.erc_win = None;
            }
        }
        // lista de materiais
        if let Some(rows) = &self.bom_win {
            let mut open = true;
            egui::Window::new("Lista de materiais")
                .open(&mut open)
                .default_size([480.0, 320.0])
                .show(ctx, |ui| {
                    if ui.button("Copiar como CSV").clicked() {
                        let mut s = String::from("quantidade;componente;valor;referências\n");
                        for (name, value, refs) in rows {
                            s += &format!("{};{name};{value};{}\n", refs.len(), refs.join(" "));
                        }
                        ctx.copy_text(s);
                    }
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        egui::Grid::new("bom")
                            .striped(true)
                            .num_columns(4)
                            .spacing([16.0, 3.0])
                            .show(ui, |ui| {
                                for h in ["Qtd.", "Componente", "Valor", "Referências"] {
                                    ui.label(RichText::new(h).strong());
                                }
                                ui.end_row();
                                for (name, value, refs) in rows {
                                    ui.label(refs.len().to_string());
                                    ui.label(name);
                                    ui.label(value);
                                    ui.label(refs.join(", "));
                                    ui.end_row();
                                }
                            });
                    });
                });
            if !open {
                self.bom_win = None;
            }
        }
    }

    fn run_transient(&mut self, dlg: TranDialog) {
        let Some(d) = self.doc.as_mut() else { return };
        let eval = |t: &str| crate::expr::evaluate(t, &Default::default());
        let tstop = match eval(&dlg.tstop) {
            Ok(v) if v > 0.0 => v,
            _ => {
                self.message = format!("Tempo final inválido: {}", dlg.tstop);
                return;
            }
        };
        let step = if dlg.step.trim().is_empty() || dlg.step.trim().eq_ignore_ascii_case("auto") {
            None
        } else {
            match eval(&dlg.step) {
                Ok(v) if v > 0.0 => Some(v),
                _ => {
                    self.message = format!("Passo inválido: {}", dlg.step);
                    return;
                }
            }
        };
        d.sch
            .settings
            .insert("tran_tstop".into(), Value::String(dlg.tstop.clone()));
        d.sch
            .settings
            .insert("tran_step".into(), Value::String(dlg.step.clone()));
        let t0 = Instant::now();
        match analysis::run_transient(&d.sch, &self.lib, tstop, step, dlg.uic) {
            Ok(rep) => {
                log::info!(target: "eletrosim::analise", "Transiente até {} em {:.2} s ({} pontos)", format_value(tstop, "s", 3), t0.elapsed().as_secs_f32(), rep.t().len());
                if rep.traces.is_empty() {
                    self.message = "Transiente pronto, mas não há redes para mostrar. Use pontas de prova ou rótulos de rede.".into();
                }
                self.tran_win = Some(TranWindow {
                    report: rep,
                    hidden: BTreeSet::new(),
                });
            }
            Err(e) => {
                log::error!(target: "eletrosim::analise", "Transiente: {e}");
                self.message = format!("Transiente: {e}");
            }
        }
    }

    /// Seleciona as peças e centraliza a vista nelas (ou no ponto).
    fn focus(&mut self, refs: &[String], point: Option<Point>, ctx: &egui::Context) {
        let Some(d) = self.doc.as_mut() else { return };
        self.page = Page::Editor;
        d.sel_insts = refs
            .iter()
            .filter(|r| d.sch.find(r).is_some())
            .cloned()
            .collect();
        d.sel_wires.clear();
        let target = point.or_else(|| refs.iter().find_map(|r| d.sch.find(r)).map(|i| (i.x, i.y)));
        if let Some(t) = target {
            let screen = ctx.content_rect();
            let center = screen.center() - screen.min;
            d.pan = center - vec2(t.0 as f32, t.1 as f32) * d.zoom - vec2(250.0, 60.0);
        }
    }

    // ------------------------------------------------------------------ osciloscópios e terminais

    fn live_windows(&mut self, ctx: &egui::Context) {
        let Some(l) = self.live.as_mut() else { return };
        let mut clear: Vec<String> = vec![];
        for (r, sc) in l.scopes.iter_mut() {
            if !sc.open {
                continue;
            }
            let mut open = true;
            egui::Window::new(format!("Osciloscópio {r}"))
                .id(egui::Id::unique(("scope", r)))
                .open(&mut open)
                .default_size([560.0, 300.0])
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Janela");
                        egui::ComboBox::from_id_salt(("janela", r))
                            .selected_text(format_value(sc.window, "s", 3))
                            .show_ui(ui, |ui| {
                                for w in [
                                    1e-3, 2e-3, 5e-3, 10e-3, 20e-3, 50e-3, 100e-3, 200e-3, 500e-3,
                                    1.0, 2.0, 5.0,
                                ] {
                                    ui.selectable_value(&mut sc.window, w, format_value(w, "s", 3));
                                }
                            });
                        if ui.button("Limpar").clicked() {
                            clear.push(r.clone());
                        }
                    });
                    let t: Vec<f64> = sc.t.iter().copied().collect();
                    let data: Vec<Vec<f64>> = sc
                        .data
                        .iter()
                        .map(|d| d.iter().copied().collect())
                        .collect();
                    let traces: Vec<(String, &[f64], Color32)> = sc
                        .channels
                        .iter()
                        .enumerate()
                        .map(|(k, (c, _))| {
                            (
                                format!("Canal {c}"),
                                data[k].as_slice(),
                                plot::COLORS[k % plot::COLORS.len()],
                            )
                        })
                        .collect();
                    let range = t
                        .last()
                        .map(|&end| ((end - sc.window).max(0.0), end.max(sc.window)));
                    let h = ui.available_height().max(160.0);
                    plot::plot(ui, &t, &traces, range, "V", h);
                });
            sc.open = open;
        }
        for r in clear {
            l.reset_scope(&r);
        }
        let mut sends: Vec<(String, Vec<u8>)> = vec![];
        for (r, term) in l.terminals.iter_mut() {
            if !term.open {
                continue;
            }
            let mut open = true;
            egui::Window::new(format!("Terminal serial {r}"))
                .id(egui::Id::unique(("terminal", r)))
                .open(&mut open)
                .default_size([460.0, 280.0])
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let te = ui.add(
                            TextEdit::singleline(&mut term.input)
                                .hint_text("Texto para enviar ao microcontrolador")
                                .desired_width(ui.available_width() - 130.0),
                        );
                        let enter = te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if ui.button("Enviar").clicked() || enter {
                            let mut data = term.input.clone().into_bytes();
                            data.push(b'\r');
                            sends.push((r.clone(), data));
                            term.input.clear();
                        }
                        if ui.button("Limpar").clicked() {
                            term.text.clear();
                        }
                    });
                    egui::ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&term.text)
                                        .monospace()
                                        .size(12.5)
                                        .color(theme::hex(0x7dffa4)),
                                )
                                .wrap(),
                            );
                        });
                });
            term.open = open;
        }
        for (r, data) in sends {
            l.uart_send(&r, &data);
        }
    }

    // ------------------------------------------------------------------ registro, avisos e diálogos

    fn log_window(&mut self, ctx: &egui::Context) {
        if !self.log_open {
            return;
        }
        let fresh = logs::snapshot(self.log_seen);
        if let Some(last) = fresh.last() {
            self.log_seen = last.index;
        }
        self.log_entries.extend(fresh);
        if self.log_entries.len() > 2000 {
            let n = self.log_entries.len() - 2000;
            self.log_entries.drain(..n);
        }
        let mut open = self.log_open;
        egui::Window::new("Registro de eventos")
            .open(&mut open)
            .default_size([760.0, 420.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let levels = [
                        (log::Level::Debug, "Tudo"),
                        (log::Level::Info, "Informações"),
                        (log::Level::Warn, "Avisos e erros"),
                        (log::Level::Error, "Só erros"),
                    ];
                    let cur = levels
                        .iter()
                        .find(|(l, _)| *l == self.log_level)
                        .map(|(_, n)| *n)
                        .unwrap_or("Informações");
                    egui::ComboBox::from_id_salt("nivel")
                        .selected_text(cur)
                        .show_ui(ui, |ui| {
                            for (l, n) in levels {
                                ui.selectable_value(&mut self.log_level, l, n);
                            }
                        });
                    ui.add(
                        TextEdit::singleline(&mut self.log_search)
                            .hint_text("Procurar…")
                            .desired_width(180.0),
                    );
                    let shown = logs::select(&self.log_entries, self.log_level, &self.log_search);
                    if ui.button("Copiar").clicked() {
                        ctx.copy_text(logs::as_text(&shown));
                    }
                    if ui.button("Abrir pasta").clicked() {
                        logs::open_folder(&logs::folder());
                    }
                    let (total, errors) = logs::counts();
                    ui.label(
                        RichText::new(format!("{total} eventos · {errors} erros"))
                            .color(theme::TEXT_MUTED)
                            .size(12.0),
                    );
                });
                ui.label(
                    RichText::new(logs::log_file().display().to_string())
                        .color(theme::TEXT_MUTED)
                        .size(11.0),
                );
                ui.separator();
                let shown = logs::select(&self.log_entries, self.log_level, &self.log_search);
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show_rows(ui, 16.0, shown.len(), |ui, range| {
                        for e in &shown[range] {
                            let color = match e.level {
                                log::Level::Error => theme::ERROR,
                                log::Level::Warn => theme::WARNING,
                                log::Level::Info => theme::TEXT,
                                _ => theme::TEXT_MUTED,
                            };
                            ui.label(RichText::new(e.line()).monospace().size(11.5).color(color));
                        }
                    });
            });
        self.log_open = open;
    }

    fn toasts_ui(&mut self, ctx: &egui::Context) {
        for e in logs::take_toasts() {
            if !self.toasts.iter().any(|(t, _)| t.message == e.message) {
                self.toasts.push((e, Instant::now()));
            }
        }
        if self.toasts.len() > 4 {
            let n = self.toasts.len() - 4;
            self.toasts.drain(..n);
        }
        self.toasts
            .retain(|(_, t)| t.elapsed() < Duration::from_secs(12));
        let mut close = None;
        let mut open_log = false;
        for (i, (e, _)) in self.toasts.iter().enumerate().rev() {
            let n = self.toasts.len() - 1 - i;
            egui::Area::new(egui::Id::unique(("aviso", e.index)))
                .anchor(Align2::RIGHT_BOTTOM, [-16.0, -40.0 - n as f32 * 86.0])
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(theme::RIBBON)
                        .stroke(Stroke::new(1.0, theme::ERROR))
                        .corner_radius(6.0)
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_max_width(380.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Erro").strong().color(theme::ERROR));
                                ui.label(
                                    RichText::new(e.time.format("%H:%M:%S").to_string())
                                        .color(theme::TEXT_MUTED)
                                        .size(11.0),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("×").clicked() {
                                        close = Some(i);
                                    }
                                    if ui.small_button("Ver registro").clicked() {
                                        open_log = true;
                                        close = Some(i);
                                    }
                                });
                            });
                            let msg: String = e.message.chars().take(220).collect();
                            ui.label(msg);
                        });
                });
        }
        if let Some(i) = close {
            self.toasts.remove(i);
        }
        if open_log {
            self.log_open = true;
            self.log_level = log::Level::Warn;
        }
        if !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm.clone() else {
            return;
        };
        let mut choice = None;
        egui::Window::new("Salvar alterações?")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let title = self.doc.as_ref().map(|d| d.title()).unwrap_or_default();
                ui.label(format!(
                    "O esquema \"{title}\" tem alterações que ainda não foram salvas."
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Salvar").color(theme::ACCENT_INK))
                                .fill(theme::ACCENT),
                        )
                        .clicked()
                    {
                        choice = Some(0);
                    }
                    if ui.button("Descartar").clicked() {
                        choice = Some(1);
                    }
                    if ui.button("Cancelar").clicked() {
                        choice = Some(2);
                    }
                });
            });
        match choice {
            Some(0) => {
                self.confirm = None;
                if self.save(false) {
                    self.run_pending(ctx, action);
                }
            }
            Some(1) => {
                self.confirm = None;
                if let Some(d) = self.doc.as_mut() {
                    d.dirty = false;
                }
                self.run_pending(ctx, action);
            }
            Some(_) => self.confirm = None,
            None => {}
        }
    }

    fn update_banner_visible(&self) -> bool {
        if self.updater.dismissed {
            return false;
        }
        match self.updater.state() {
            update::State::Idle => false,
            update::State::Checking | update::State::UpToDate | update::State::Failed(_) => {
                self.updater.manual
            }
            _ => true,
        }
    }

    fn update_banner(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal_centered(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, theme::ACCENT);
            match self.updater.state() {
                update::State::Checking => {
                    ui.spinner();
                    ui.label("Procurando atualizações…");
                }
                update::State::UpToDate => {
                    ui.label(format!(
                        "Você já tem a versão mais recente ({}).",
                        env!("CARGO_PKG_VERSION")
                    ));
                    if ui.button("Fechar").clicked() {
                        self.updater.reset();
                    }
                }
                update::State::Failed(e) => {
                    ui.label(format!("Não foi possível atualizar: {e}"));
                    if ui
                        .button("Baixar o instalador")
                        .on_hover_text("Abre a página da versão mais nova no GitHub")
                        .clicked()
                    {
                        ctx.open_url(egui::OpenUrl::new_tab(update::latest_page()));
                    }
                    if ui.button("Fechar").clicked() {
                        self.updater.reset();
                    }
                }
                update::State::Available(r) => {
                    ui.label(RichText::new(format!("EletroSim {} disponível", r.version)).strong());
                    ui.label(
                        RichText::new(format!("(você tem a {})", env!("CARGO_PKG_VERSION")))
                            .color(theme::TEXT_MUTED),
                    );
                    if cfg!(windows) && ui.button("Atualizar e reiniciar").clicked() {
                        let c = ctx.clone();
                        self.updater
                            .download(r.clone(), move || c.request_repaint());
                    }
                    if !r.page.is_empty() && ui.button("Novidades").clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(r.page.clone()));
                    }
                    if ui.button("Depois").clicked() {
                        self.updater.dismissed = true;
                    }
                }
                update::State::Downloading { done, total } => {
                    ui.spinner();
                    let pct = if total > 0 {
                        done as f32 / total as f32
                    } else {
                        0.0
                    };
                    ui.label("Baixando a atualização…");
                    ui.add(
                        egui::ProgressBar::new(pct)
                            .desired_width(180.0)
                            .show_percentage(),
                    );
                }
                update::State::Ready(path) => {
                    ui.label(
                        "Atualização baixada. O EletroSim vai fechar, instalar e abrir de novo.",
                    );
                    if ui.button("Instalar agora").clicked() {
                        self.request(&ctx, Pending::Update(path));
                    }
                    if ui.button("Depois").clicked() {
                        self.updater.dismissed = true;
                    }
                }
                update::State::Idle => {}
            }
        });
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        let mut open = self.help_open;
        egui::Window::new("Atalhos").open(&mut open).default_size([520.0, 460.0]).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("atalhos").num_columns(2).striped(true).spacing([16.0, 4.0]).show(ui, |ui| {
                    for (k, v) in [
                        ("Clique na biblioteca", "Escolhe a peça; cada clique no esquema coloca uma"),
                        ("Espaço ou R · M", "Gira 90° · espelha (a peça a colocar ou a seleção)"),
                        ("Clique num pino", "Começa um fio; cada clique faz um canto"),
                        ("W · Alt+W", "Ferramenta de fio (começa em qualquer ponto)"),
                        ("Dois cliques num fio", "Escolhe só aquele trecho; arraste para movê-lo"),
                        ("Pino, outro fio, duplo clique ou Enter", "Termina o fio"),
                        ("Esc · botão direito", "Cancela o fio ou a colocação"),
                        ("Arrastar", "Move a seleção (os fios ligados acompanham)"),
                        ("Arrastar no vazio", "Seleciona por área (Shift soma)"),
                        ("Delete", "Apaga a seleção"),
                        ("Ctrl+C · Ctrl+V · Ctrl+D", "Copiar · colar · duplicar"),
                        ("Ctrl+Z · Ctrl+Y", "Desfazer · refazer"),
                        ("Roda · botão do meio · Espaço + arrastar", "Zoom no cursor · arrastar a vista"),
                        ("Ctrl+K", "Procurar componentes e fontes (Enter coloca o primeiro)"),
                        ("F", "Enquadrar o esquema"),
                        ("F5 · Shift+F5", "Simular / pausar · parar"),
                        ("Clique (simulando)", "Liga chaves, aperta botões, gira potenciômetros (direito diminui)"),
                        ("F7 · F8 · F9", "Verificação · ponto de operação · transiente"),
                        ("Ctrl+N · O · S", "Novo · abrir · salvar (Shift: salvar como)"),
                    ] {
                        ui.label(RichText::new(k).monospace().color(theme::ACCENT));
                        ui.label(v);
                        ui.end_row();
                    }
                });
                ui.add_space(8.0);
                ui.label(RichText::new("Valores aceitam prefixos de engenharia: 4k7, 10u, 2.2n, 1M (mega), 1m (mili).").size(12.0).color(theme::TEXT_MUTED));
            });
        });
        self.help_open = open;
    }

    fn crash_window(&mut self, ctx: &egui::Context) {
        let Some(path) = self.crash_notice.clone() else {
            return;
        };
        let mut open = true;
        let mut done = false;
        egui::Window::new("O EletroSim fechou com erro da última vez")
            .min_width(460.0)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Um relatório de falha foi gravado. Ele ajuda a corrigir o problema:");
                ui.label(
                    RichText::new(path.display().to_string())
                        .monospace()
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Abrir pasta").clicked() {
                        logs::open_folder(&logs::crash_folder());
                    }
                    if ui.button("Ver registro de eventos").clicked() {
                        self.log_open = true;
                        done = true;
                    }
                    if ui.button("Fechar").clicked() {
                        done = true;
                    }
                });
            });
        if !open || done {
            self.crash_notice = None;
        }
    }

    /// Grava a cópia automática a cada minuto enquanto houver mudanças não salvas.
    fn autosave_tick(&mut self) {
        let Some(d) = self.doc.as_ref().filter(|d| d.dirty) else {
            if self.autosave_hash.take().is_some() {
                self.autosave.limpar();
            }
            return;
        };
        if self.autosave_at.elapsed() < recuperacao::INTERVALO {
            return;
        }
        self.autosave_at = Instant::now();
        let text = d.sch.to_string_pretty();
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut h);
            d.path.hash(&mut h);
            h.finish()
        };
        if self.autosave_hash == Some(hash) {
            return;
        }
        match self.autosave.gravar(&d.sch, d.path.as_deref(), &d.title()) {
            Ok(()) => {
                self.autosave_hash = Some(hash);
                log::debug!(target: "eletrosim::arquivo", "Cópia automática gravada");
            }
            Err(e) => log::warn!(target: "eletrosim::arquivo", "Cópia automática falhou: {e}"),
        }
    }

    /// Oferece os esquemas que ficaram sem salvar quando o EletroSim fechou com erro.
    fn recovery_window(&mut self, ctx: &egui::Context) {
        if self.recoveries.is_empty() || self.splash.is_some() {
            return;
        }
        let mut recover: Option<usize> = None;
        let mut discard: Option<usize> = None;
        let mut later = false;
        let dirty = self.is_dirty();
        let y = if self.crash_notice.is_some() { 170.0 } else { 0.0 };
        egui::Window::new("Recuperar esquema")
            .min_width(480.0)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, y])
            .show(ctx, |ui| {
                ui.label(if self.recoveries.len() == 1 {
                    "O EletroSim fechou antes de salvar este esquema. A cópia automática ficou guardada:"
                } else {
                    "O EletroSim fechou antes de salvar estes esquemas. As cópias automáticas ficaram guardadas:"
                });
                ui.add_space(6.0);
                for (i, c) in self.recoveries.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&c.titulo).strong());
                            let onde = c
                                .original
                                .as_ref()
                                .map_or("esquema novo, nunca salvo".into(), |p| p.display().to_string());
                            ui.label(
                                RichText::new(format!(
                                    "{} · {} peças · {}",
                                    c.quando.format("%d/%m %H:%M"),
                                    c.pecas,
                                    onde
                                ))
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Descartar").clicked() {
                                discard = Some(i);
                            }
                            let b = ui.add_enabled(!dirty, egui::Button::new("Recuperar"));
                            if b.on_disabled_hover_text("Salve ou feche o esquema aberto primeiro").clicked() {
                                recover = Some(i);
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
                ui.separator();
                if ui.button("Decidir depois").clicked() {
                    later = true;
                }
            });
        if let Some(i) = discard {
            let c = self.recoveries.remove(i);
            recuperacao::descartar(&c);
            log::info!(target: "eletrosim::arquivo", "Cópia automática de {} descartada", c.titulo);
        }
        if let Some(i) = recover {
            let c = self.recoveries.remove(i);
            match Schematic::load(&c.esquema) {
                Ok(mut sch) => {
                    if let Some(dir) = c.original.as_ref().and_then(|p| p.parent()) {
                        sch.base_dir = Some(dir.to_path_buf());
                    }
                    self.stop_sim();
                    let mut d = Doc::new(sch, c.original.clone());
                    d.dirty = true;
                    // passa a ser a cópia desta sessão, já gravada
                    let _ = self.autosave.gravar(&d.sch, d.path.as_deref(), &d.title());
                    self.autosave_hash = Some(0);
                    self.autosave_at = Instant::now();
                    self.doc = Some(d);
                    self.page = Page::Editor;
                    self.tool = Tool::Select;
                    self.draft = None;
                    recuperacao::descartar(&c);
                    log::info!(target: "eletrosim::arquivo", "Esquema {} recuperado", c.titulo);
                    self.set_message(format!(
                        "{} recuperado. Salve (Ctrl+S) para guardar de vez.",
                        c.titulo
                    ));
                }
                Err(e) => {
                    log::error!(target: "eletrosim::arquivo", "{e}");
                    self.set_message(e);
                }
            }
        }
        if later {
            self.recoveries.clear();
        }
    }

    fn update_title(&self, ctx: &egui::Context) {
        let t = match (&self.doc, self.page) {
            (Some(d), Page::Editor) => format!(
                "{}{} — EletroSim",
                d.title(),
                if d.dirty { " •" } else { "" }
            ),
            _ => "EletroSim".into(),
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(t));
    }

    fn handle_close(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.is_dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(Pending::Quit);
        }
    }

    /// Fecha a edição de um campo de propriedade: vira um passo no desfazer.
    fn settle_edits(&mut self, ctx: &egui::Context) {
        if self.edit_before.is_some() && ctx.memory(|m| m.focused().is_none()) {
            let before = self.edit_before.take().unwrap();
            if let Some(d) = self.doc.as_mut() {
                if d.sch != before {
                    d.commit("Propriedades", before);
                }
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.splash.is_some() {
            self.splash_screen(ui);
            return;
        }
        resize_edges(&ctx);
        self.shortcuts(&ctx);
        self.handle_close(&ctx);
        self.update_title(&ctx);
        self.poll_bridge(&ctx);
        self.watch_firmware(&ctx);
        self.tick_sim(&ctx);
        for (r, b, p, at) in std::mem::take(&mut self.pending_interact) {
            self.interact(&r, b, p, at);
        }

        egui::Panel::top("cabecalho")
            .exact_size(48.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::CHROME)
                    .inner_margin(Margin { left: 8, right: 0, top: 0, bottom: 0 })
                    .stroke(Stroke::new(1.0, theme::RIBBON_LINE)),
            )
            .show(ui, |ui| self.header(ui));
        if self.update_banner_visible() {
            egui::Panel::top("atualizacao")
                .exact_size(34.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme::RIBBON)
                        .inner_margin(Margin::symmetric(12, 4))
                        .stroke(Stroke::new(1.0, theme::RIBBON_LINE)),
                )
                .show(ui, |ui| self.update_banner(ui));
        }
        if self.page == Page::Editor && self.doc.is_some() {
            egui::Panel::bottom("estado")
                .exact_size(26.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme::STATUS_BAR)
                        .inner_margin(Margin::symmetric(10, 2)),
                )
                .show(ui, |ui| self.status_bar(ui));
            egui::Panel::top("faixa")
                .exact_size(46.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme::DRAWER)
                        .stroke(Stroke::new(1.0, theme::RIBBON_LINE)),
                )
                .show(ui, |ui| self.strip(ui));
            egui::Panel::left("biblioteca")
                .default_size(250.0)
                .resizable(true)
                .frame(
                    egui::Frame::new()
                        .fill(theme::DRAWER)
                        .inner_margin(Margin::symmetric(8, 4)),
                )
                .show(ui, |ui| self.palette(ui));
            {
                egui::Panel::right("propriedades")
                    .default_size(280.0)
                    .resizable(true)
                    .frame(
                        egui::Frame::new()
                            .fill(theme::DRAWER)
                            .inner_margin(Margin::symmetric(10, 4)),
                    )
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| self.properties(ui));
                    });
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::CANVAS))
                .show(ui, |ui| self.canvas(ui));
        } else {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(theme::START_CENTER)
                        .inner_margin(Margin::same(16)),
                )
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.start_page(ui));
                });
        }
        self.settle_edits(&ctx);
        self.context_menu(&ctx);
        self.settings_window(&ctx);
        self.examples_window(&ctx);
        self.import_window(&ctx);
        self.analysis_windows(&ctx);
        self.live_windows(&ctx);
        self.log_window(&ctx);
        self.help_window(&ctx);
        self.confirm_window(&ctx);
        self.crash_window(&ctx);
        self.recovery_window(&ctx);
        self.autosave_tick();
        self.toasts_ui(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let list: Vec<String> = self
            .recents
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        storage.set_string(
            RECENTS_KEY,
            serde_json::to_string(&list).unwrap_or_default(),
        );
        storage.set_string(LAST_EXIT_KEY, chrono::Local::now().timestamp().to_string());
        storage.set_string(
            AUTO_UPDATE_KEY,
            if self.auto_update { "1" } else { "0" }.to_string(),
        );
        storage.set_string(LAST_CHECK_KEY, self.last_update_check.to_string());
        storage.set_string(
            PENDING_UPDATE_KEY,
            self.pending_update.clone().unwrap_or_default(),
        );
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // fechou normalmente (salvando ou descartando de propósito): a cópia automática sai
        self.autosave.encerrar();
        log::info!(target: "eletrosim", "EletroSim fechado");
    }
}

// ---------------------------------------------------------------------- auxiliares

/// Move as peças e fios selecionados de (dx, dy) a partir do estado `before`; as pontas de
/// fios ligadas aos pinos movidos acompanham.
fn move_selection(d: &mut Doc, lib: &Library, before: &Schematic, dx: i32, dy: i32) {
    let mut moved_pins: BTreeSet<Point> = BTreeSet::new();
    d.sch.instances = before.instances.clone();
    for inst in d.sch.instances.iter_mut() {
        if d.sel_insts.contains(&inst.ref_) {
            if let Ok(cd) = lib.get(&inst.part) {
                moved_pins.extend(inst.pin_positions(cd).into_iter().map(|(_, p)| p));
            }
            inst.x += dx;
            inst.y += dy;
        }
    }
    d.sch.wires = before.wires.clone();
    for (k, w) in d.sch.wires.iter_mut().enumerate() {
        if w.points.len() < 2 {
            continue;
        }
        let first = w.points[0];
        let last = *w.points.last().unwrap();
        let a = moved_pins.contains(&first);
        let b = moved_pins.contains(&last);
        if d.sel_wires.contains(&k) || (a && b) {
            for p in w.points.iter_mut() {
                p.0 += dx;
                p.1 += dy;
            }
        } else {
            if a {
                stretch_end(&mut w.points, true, (first.0 + dx, first.1 + dy));
            }
            if b {
                stretch_end(&mut w.points, false, (last.0 + dx, last.1 + dy));
            }
        }
    }
}

fn fit_view(d: &mut Doc, lib: &Library, rect: Rect) {
    let mut b: Option<(f32, f32, f32, f32)> = None;
    let mut grow = |x0: f32, y0: f32, x1: f32, y1: f32| {
        b = Some(match b {
            None => (x0, y0, x1, y1),
            Some((a, c, e, f)) => (a.min(x0), c.min(y0), e.max(x1), f.max(y1)),
        });
    };
    for inst in &d.sch.instances {
        if let Ok(cd) = lib.get(&inst.part) {
            let (x0, y0, x1, y1) = world_box(cd, inst);
            grow(x0 - 20.0, y0 - 20.0, x1 + 20.0, y1 + 20.0);
        }
    }
    for w in &d.sch.wires {
        for p in &w.points {
            grow(p.0 as f32, p.1 as f32, p.0 as f32, p.1 as f32);
        }
    }
    let Some((x0, y0, x1, y1)) = b else {
        d.zoom = 1.6;
        d.pan = rect.size() / 2.0;
        return;
    };
    let (w, h) = ((x1 - x0).max(40.0), (y1 - y0).max(40.0));
    d.zoom = ((rect.width() / w).min(rect.height() / h) * 0.9).clamp(0.3, 3.0);
    let c = vec2((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    d.pan = rect.size() / 2.0 - c * d.zoom;
}


fn tooltip(p: &egui::Painter, at: Pos2, text: &str) {
    let g = p.layout_no_wrap(text.to_string(), FontId::proportional(12.0), theme::TEXT);
    let r = Rect::from_min_size(at + vec2(14.0, 14.0), g.size() + vec2(10.0, 6.0));
    p.rect_filled(r, 4.0, theme::RIBBON);
    p.rect_stroke(
        r,
        4.0,
        Stroke::new(1.0, theme::RIBBON_LINE),
        egui::StrokeKind::Inside,
    );
    p.galley(r.min + vec2(5.0, 3.0), g, theme::TEXT);
}

fn relative_to(file: &Path, base: Option<&Path>) -> String {
    if let Some(b) = base {
        if let Ok(rel) = file.strip_prefix(b) {
            return rel.to_string_lossy().replace('\\', "/");
        }
    }
    file.to_string_lossy().into_owned()
}

fn example_setting(p: &Path, key: &str) -> Option<String> {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| {
            v.get("settings")
                .and_then(|s| s.get(key))
                .and_then(Value::as_str)
                .map(String::from)
        })
}

fn example_title(p: &Path) -> String {
    if let Some(t) = example_setting(p, "title") {
        return t;
    }
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let t = stem
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '_')
        .replace('_', " ");
    let mut c = t.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => stem,
    }
}

fn example_subtitle(p: &Path) -> String {
    example_setting(p, "description").unwrap_or_else(|| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    })
}

fn sanitize_name(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) { '-' } else { c })
        .collect();
    let s = s.trim().to_string();
    if s.is_empty() { "esquema".into() } else { s }
}

/// Relatório de falha mais novo que a última saída normal do programa.
fn newest_crash_after(last_exit: i64) -> Option<PathBuf> {
    let dir = logs::crash_folder();
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !(name.starts_with("falha-") && name.ends_with(".txt")) {
            continue;
        }
        let Ok(modified) = e.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if best.as_ref().is_none_or(|(t, _)| modified > *t) {
            best = Some((modified, e.path()));
        }
    }
    let (t, p) = best?;
    let secs = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    (last_exit > 0 && secs > last_exit).then_some(p)
}


fn file_row(ui: &mut egui::Ui, name: &str, sub: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, theme::CARD_HOVER);
    }
    ui.painter().text(
        rect.min + vec2(12.0, 13.0),
        Align2::LEFT_CENTER,
        name,
        FontId::proportional(13.5),
        theme::TEXT,
    );
    let sub = splash::elide(ui.painter(), sub, rect.width() - 24.0, 11.0);
    ui.painter().text(
        rect.min + vec2(12.0, 30.0),
        Align2::LEFT_CENTER,
        sub,
        FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Linha da biblioteca: miniatura do símbolo e o nome.
fn palette_row(
    ui: &mut egui::Ui,
    cd: &ComponentDef,
    active: bool,
    enabled: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), 30.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let p = ui.painter();
    if active {
        p.rect_filled(rect, 5.0, theme::SELECTED_ROW);
    } else if resp.hovered() && enabled {
        p.rect_filled(rect, 5.0, theme::HOVER);
    }
    let thumb = Rect::from_min_size(rect.min + vec2(4.0, 3.0), vec2(36.0, 24.0));
    let (x, y, w, h) = cd.bbox();
    let zoom = (thumb.width() / (w + 8.0))
        .min(thumb.height() / (h + 8.0))
        .min(0.7);
    let view = View {
        origin: thumb.center() - vec2((x + w / 2.0) * zoom, (y + h / 2.0) * zoom),
        zoom,
    };
    let params = cd.text_params(&cd.default_params());
    symbol::draw_symbol(
        &p.with_clip_rect(thumb),
        &view,
        cd,
        &params,
        &Placement {
            x: 0.0,
            y: 0.0,
            rotation: 0,
            mirror: false,
        },
        Some(if enabled {
            theme::STROKE
        } else {
            theme::DISABLED
        }),
        None,
        None,
        1.0,
    );
    let name = splash::elide(p, &cd.name, rect.max.x - thumb.max.x - 12.0, 12.5);
    p.text(
        pos2(thumb.max.x + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        FontId::proportional(12.5),
        if enabled {
            theme::TEXT
        } else {
            theme::DISABLED
        },
    );
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

// ---------------------------------------------------------------------- ícones desenhados
// Desenhados com linhas (sem depender de fontes de ícones), para ficarem iguais no Windows e no Linux.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    Undo,
    Redo,
}

struct IconButton(Icon, bool);

impl egui::Widget for IconButton {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(
            vec2(26.0, 26.0),
            if self.1 {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        if self.1 && resp.hovered() {
            ui.painter().rect_filled(rect, 5.0, theme::HOVER);
        }
        let color = if !self.1 {
            theme::DISABLED
        } else if resp.hovered() {
            theme::TEXT
        } else {
            theme::TEXT_MUTED
        };
        paint_icon(ui.painter(), rect.center(), self.0, color);
        resp
    }
}

fn arc_pts(center: Vec2, r: f32, a0: f32, a1: f32) -> Vec<Vec2> {
    (0..=16)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / 16.0;
            center + vec2(a.cos(), a.sin()) * r
        })
        .collect()
}

fn paint_icon(p: &egui::Painter, c: Pos2, icon: Icon, color: Color32) {
    let s = Stroke::new(1.6, color);
    let line = |a: Vec2, b: Vec2| p.line_segment([c + a, c + b], s);
    let poly = |pts: &[Vec2], closed: bool| {
        let pts: Vec<Pos2> = pts.iter().map(|v| c + *v).collect();
        if closed {
            p.add(Shape::closed_line(pts, s));
        } else {
            p.add(Shape::line(pts, s));
        }
    };
    match icon {
        Icon::Undo | Icon::Redo => {
            let flip = if icon == Icon::Undo { 1.0 } else { -1.0 };
            let pts: Vec<Vec2> = arc_pts(vec2(0.0, 1.0), 6.0, -2.6, 1.6)
                .into_iter()
                .map(|v| vec2(v.x * flip, v.y))
                .collect();
            let head = pts[0];
            poly(&pts, false);
            line(head, head + vec2(0.5 * flip, -5.0));
            line(head, head + vec2(5.0 * flip, 0.5));
        }
    }
}

// ---------------------------------------------------------------------- botões da faixa

#[derive(Clone, Copy, PartialEq, Eq)]
enum Glyph {
    Select,
    Wire,
    Rotate,
    Mirror,
    Delete,
    Play,
    Pause,
    Stop,
    Gear,
    Dc,
    Wave,
    Check,
    List,
    Fit,
}

fn paint_glyph(p: &egui::Painter, c: Pos2, g: Glyph, color: Color32) {
    let s = Stroke::new(1.5, color);
    let line =
        |a: (f32, f32), b: (f32, f32)| p.line_segment([c + vec2(a.0, a.1), c + vec2(b.0, b.1)], s);
    let path = |pts: &[(f32, f32)], closed: bool| {
        let v: Vec<Pos2> = pts.iter().map(|q| c + vec2(q.0, q.1)).collect();
        if closed {
            p.add(Shape::closed_line(v, s));
        } else {
            p.add(Shape::line(v, s));
        }
    };
    match g {
        Glyph::Select => {
            let v: Vec<Pos2> = [
                (-5.0, -8.0),
                (-5.0, 6.0),
                (-1.5, 3.0),
                (1.5, 9.0),
                (3.5, 8.0),
                (0.5, 2.0),
                (5.0, 1.5),
            ]
            .iter()
            .map(|q| c + vec2(q.0, q.1))
            .collect();
            p.add(Shape::closed_line(v, s));
        }
        Glyph::Wire => {
            path(
                &[(-9.0, 6.0), (-2.0, 6.0), (-2.0, -6.0), (9.0, -6.0)],
                false,
            );
            p.circle_filled(c + vec2(-9.0, 6.0), 2.2, color);
            p.circle_filled(c + vec2(9.0, -6.0), 2.2, color);
        }
        Glyph::Rotate => {
            let pts: Vec<Pos2> = arc_pts(vec2(0.0, 0.0), 7.0, -2.8, 1.9)
                .into_iter()
                .map(|v| c + v)
                .collect();
            let head = pts[pts.len() - 1];
            p.add(Shape::line(pts, s));
            p.line_segment([head, head + vec2(4.5, -1.0)], s);
            p.line_segment([head, head + vec2(0.5, -4.5)], s);
        }
        Glyph::Mirror => {
            path(&[(-2.0, -7.0), (-9.0, 6.0), (-2.0, 6.0)], true);
            path(&[(2.0, -7.0), (9.0, 6.0), (2.0, 6.0)], true);
        }
        Glyph::Delete => {
            line((-6.0, -6.0), (6.0, 6.0));
            line((-6.0, 6.0), (6.0, -6.0));
        }
        Glyph::Play => {
            p.add(Shape::convex_polygon(
                vec![
                    c + vec2(-5.0, -7.0),
                    c + vec2(-5.0, 7.0),
                    c + vec2(7.0, 0.0),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Glyph::Pause => {
            p.rect_filled(
                Rect::from_min_size(c + vec2(-6.0, -7.0), vec2(4.0, 14.0)),
                1.0,
                color,
            );
            p.rect_filled(
                Rect::from_min_size(c + vec2(2.0, -7.0), vec2(4.0, 14.0)),
                1.0,
                color,
            );
        }
        Glyph::Stop => {
            p.rect_filled(Rect::from_center_size(c, vec2(12.0, 12.0)), 1.5, color);
        }
        Glyph::Gear => {
            p.circle_stroke(c, 4.0, s);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * 6.0, c + d * 8.5], Stroke::new(2.2, color));
            }
        }
        Glyph::Dc => {
            p.circle_stroke(c, 8.0, s);
            p.text(
                c,
                Align2::CENTER_CENTER,
                "V",
                FontId::proportional(11.0),
                color,
            );
        }
        Glyph::Wave => {
            let pts: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let x = -9.0 + 18.0 * i as f32 / 24.0;
                    c + vec2(x, -6.0 * (x / 9.0 * std::f32::consts::PI).sin())
                })
                .collect();
            p.add(Shape::line(pts, s));
            line((-10.0, 0.0), (10.0, 0.0));
        }
        Glyph::Check => {
            path(&[(-7.0, 0.0), (-2.0, 6.0), (8.0, -7.0)], false);
        }
        Glyph::List => {
            for y in [-6.0, 0.0, 6.0] {
                p.circle_filled(c + vec2(-7.0, y), 1.6, color);
                line((-3.0, y), (8.0, y));
            }
        }
        Glyph::Fit => {
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                path(
                    &[
                        (sx * 8.0, sy * 3.0),
                        (sx * 8.0, sy * 8.0),
                        (sx * 3.0, sy * 8.0),
                    ],
                    false,
                );
            }
        }
    }
}

fn strip_button(
    ui: &mut egui::Ui,
    g: Glyph,
    label: &str,
    tip: &str,
    active: bool,
    enabled: bool,
) -> egui::Response {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), FontId::proportional(12.0), theme::TEXT);
    let w = if label.is_empty() {
        32.0
    } else {
        galley.size().x + 38.0
    };
    let (rect, resp) = ui.allocate_exact_size(
        vec2(w, 34.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let p = ui.painter();
    if active {
        p.rect_filled(rect, 5.0, theme::SELECTED_ROW);
    } else if resp.hovered() && enabled {
        p.rect_filled(rect, 5.0, theme::HOVER);
    }
    let color = if !enabled {
        theme::DISABLED
    } else if matches!(g, Glyph::Play) {
        theme::PLAY
    } else if matches!(g, Glyph::Stop) {
        theme::STOP
    } else if active {
        theme::ACCENT
    } else {
        theme::TEXT
    };
    paint_glyph(p, pos2(rect.min.x + 16.0, rect.center().y), g, color);
    if !label.is_empty() {
        p.galley(
            pos2(rect.min.x + 30.0, rect.center().y - galley.size().y / 2.0),
            galley,
            if enabled {
                theme::TEXT
            } else {
                theme::DISABLED
            },
        );
    }
    resp.on_hover_text(tip)
}

fn strip_separator(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(1.0, 26.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, theme::RIBBON_LINE);
    ui.add_space(4.0);
}

/// Tempo com casas fixas: o número de caracteres só muda ao passar de 1000 s.
fn clock_text(t: f64) -> String {
    if t < 1.0 {
        format!("{:7.3} ms", t * 1e3)
    } else {
        format!("{:7.3} s ", t)
    }
}

/// Campo de busca com lupa, como o do PneumaCAD.
fn search_box(ui: &mut egui::Ui, text: &mut String, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 8.0, theme::FIELD);
    p.rect_stroke(
        rect,
        8.0,
        Stroke::new(1.0, theme::EDGE),
        egui::StrokeKind::Inside,
    );
    let c = pos2(rect.min.x + 22.0, rect.center().y - 1.0);
    p.circle_stroke(c, 6.5, Stroke::new(1.6, theme::TEXT));
    p.line_segment(
        [c + vec2(4.8, 4.8), c + vec2(9.5, 9.5)],
        Stroke::new(1.6, theme::TEXT),
    );
    let field = Rect::from_min_max(
        pos2(rect.min.x + 44.0, rect.min.y + 4.0),
        pos2(rect.max.x - 10.0, rect.max.y - 4.0),
    );
    ui.put(
        field,
        TextEdit::singleline(text)
            .hint_text(RichText::new("Procurar esquema").size(15.0))
            .font(FontId::proportional(15.0))
            .frame(egui::Frame::NONE)
            .align(Align2::LEFT_CENTER),
    );
}

/// Contorno de retângulo arredondado como lista de pontos (para a borda tracejada).
fn rounded_outline(r: Rect, rad: f32) -> Vec<Pos2> {
    let mut pts = Vec::new();
    let corners = [
        (r.right_top() + vec2(-rad, rad), -90.0f32),
        (r.right_bottom() + vec2(-rad, -rad), 0.0),
        (r.left_bottom() + vec2(rad, -rad), 90.0),
        (r.left_top() + vec2(rad, rad), 180.0),
    ];
    for (c, a0) in corners {
        for i in 0..=6 {
            let a = (a0 + 15.0 * i as f32).to_radians();
            pts.push(c + vec2(a.cos(), a.sin()) * rad);
        }
    }
    pts.push(pts[0]);
    pts
}

fn new_card(ui: &mut egui::Ui, size: Vec2) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    let hover = resp.hovered();
    if hover {
        p.rect_filled(rect, 10.0, theme::ACCENT.gamma_multiply(0.07));
    }
    let dash = Stroke::new(
        2.0,
        theme::ACCENT.gamma_multiply(if hover { 1.0 } else { 0.8 }),
    );
    p.extend(Shape::dashed_line(
        &rounded_outline(rect.shrink(1.0), 10.0),
        dash,
        8.0,
        5.0,
    ));
    let c = rect.center();
    p.line_segment(
        [c + vec2(-17.0, -12.0), c + vec2(17.0, -12.0)],
        Stroke::new(2.0, theme::ACCENT),
    );
    p.line_segment(
        [c + vec2(0.0, -29.0), c + vec2(0.0, 5.0)],
        Stroke::new(2.0, theme::ACCENT),
    );
    p.text(
        c + vec2(0.0, 33.0),
        Align2::CENTER_CENTER,
        "Novo esquema",
        FontId::proportional(17.0),
        theme::ACCENT,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Card da galeria: miniatura do circuito em cima, nome e "quando · pasta" embaixo.
fn schematic_card(
    ui: &mut egui::Ui,
    size: Vec2,
    path: &Path,
    mtime: Option<std::time::SystemTime>,
    sch: Option<&Schematic>,
    lib: &Library,
) -> egui::Response {
    let exists = mtime.is_some();
    let (rect, resp) = ui.allocate_exact_size(
        size,
        if exists {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hover = resp.hovered() && exists;
    let p = ui.painter();
    let info_h = 80.0;
    p.rect_filled(
        rect,
        10.0,
        if hover {
            theme::CARD_HOVER
        } else {
            theme::CARD
        },
    );
    let thumb = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - info_h));
    p.rect_filled(
        thumb,
        CornerRadius {
            nw: 10,
            ne: 10,
            sw: 0,
            se: 0,
        },
        theme::THUMB,
    );
    match sch {
        Some(s) if !s.instances.is_empty() || !s.wires.is_empty() => draw_thumbnail(
            &p.with_clip_rect(thumb.shrink(4.0)),
            thumb.shrink(18.0),
            s,
            lib,
        ),
        _ => {
            let msg = if exists {
                "esquema vazio"
            } else {
                "arquivo não encontrado"
            };
            p.text(
                thumb.center(),
                Align2::CENTER_CENTER,
                msg,
                FontId::proportional(13.0),
                theme::TEXT_MUTED,
            );
        }
    }
    p.line_segment(
        [pos2(rect.min.x, thumb.max.y), pos2(rect.max.x, thumb.max.y)],
        Stroke::new(1.0, theme::EDGE),
    );
    let name = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let title = sch
        .and_then(|s| s.settings.get("title"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or(name);
    let title = splash::elide(p, &title, size.x - 34.0, 16.0);
    p.text(
        pos2(rect.min.x + 17.0, thumb.max.y + 27.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(16.0),
        if exists { theme::TEXT } else { theme::DISABLED },
    );
    let sub = format!(
        "{} · {}",
        mtime.map(when_text).unwrap_or_else(|| "sumiu".into()),
        short_folder(path)
    );
    let sub = splash::elide(p, &sub, size.x - 34.0, 13.5);
    p.text(
        pos2(rect.min.x + 17.0, thumb.max.y + 53.0),
        Align2::LEFT_CENTER,
        sub,
        FontId::proportional(13.5),
        theme::TEXT_MUTED,
    );
    p.rect_stroke(
        rect,
        10.0,
        Stroke::new(1.0, if hover { theme::ACCENT } else { theme::EDGE }),
        egui::StrokeKind::Inside,
    );
    resp.on_hover_text(path.display().to_string())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// As duas últimas pastas do caminho, como "Felipe\Desktop".
fn short_folder(path: &Path) -> String {
    let parts: Vec<String> = path
        .parent()
        .into_iter()
        .flat_map(|d| d.components())
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    let sep = if cfg!(windows) { "\\" } else { "/" };
    parts[parts.len().saturating_sub(2)..].join(sep)
}

/// Desenha o esquema inteiro enquadrado em `rect` (fios e símbolos, sem textos).
fn draw_thumbnail(p: &egui::Painter, rect: Rect, sch: &Schematic, lib: &Library) {
    let mut b: Option<(f32, f32, f32, f32)> = None;
    let mut grow = |x0: f32, y0: f32, x1: f32, y1: f32| {
        b = Some(match b {
            None => (x0, y0, x1, y1),
            Some((a, c, e, f)) => (a.min(x0), c.min(y0), e.max(x1), f.max(y1)),
        });
    };
    for inst in &sch.instances {
        if let Ok(cd) = lib.get(&inst.part) {
            let (x0, y0, x1, y1) = world_box(cd, inst);
            grow(x0, y0, x1, y1);
        }
    }
    for w in &sch.wires {
        for q in &w.points {
            grow(q.0 as f32, q.1 as f32, q.0 as f32, q.1 as f32);
        }
    }
    let Some((x0, y0, x1, y1)) = b else { return };
    let (w, h) = ((x1 - x0).max(40.0), (y1 - y0).max(40.0));
    let zoom = (rect.width() / w).min(rect.height() / h).min(1.2);
    let c = vec2((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let view = View {
        origin: rect.center() - c * zoom,
        zoom,
    };
    let wire = Stroke::new(
        (1.6 * zoom).clamp(0.8, 1.6),
        theme::WIRE.gamma_multiply(0.85),
    );
    for wr in &sch.wires {
        let pts: Vec<Pos2> = wr
            .points
            .iter()
            .map(|q| view.to_screen(q.0 as f32, q.1 as f32))
            .collect();
        p.add(Shape::line(pts, wire));
    }
    for inst in &sch.instances {
        if let Ok(cd) = lib.get(&inst.part) {
            let params = cd.text_params(&inst.params);
            symbol::draw_symbol(
                p,
                &view,
                cd,
                &params,
                &placement(inst),
                Some(theme::STROKE),
                None,
                None,
                1.0,
            );
        }
    }
}

/// "hoje, 14:20", "ontem", "12 dez".
fn when_text(t: std::time::SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Local> = t.into();
    let today = chrono::Local::now().date_naive();
    let d = dt.date_naive();
    if d == today {
        format!("hoje, {}", dt.format("%H:%M"))
    } else if Some(d) == today.pred_opt() {
        "ontem".into()
    } else {
        const M: [&str; 12] = [
            "jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez",
        ];
        use chrono::Datelike;
        format!(
            "{} {}{}",
            d.day(),
            M[d.month0() as usize],
            if d.year() != today.year() {
                format!(" {}", d.year())
            } else {
                String::new()
            }
        )
    }
}
/// Sem a moldura do Windows, a janela se redimensiona pelas bordas: perto delas o cursor
/// muda e o clique passa o arraste ao sistema. Maximizada, não há o que redimensionar.
fn resize_edges(ctx: &egui::Context) {
    use egui::{CursorIcon, ResizeDirection as D};
    const GRIP: f32 = 5.0;
    let (maximized, pos, pressed) =
        ctx.input(|i| (i.viewport().maximized.unwrap_or(false), i.pointer.hover_pos(), i.pointer.primary_pressed()));
    let Some(p) = pos else { return };
    if maximized {
        return;
    }
    let r = ctx.content_rect();
    let (l, rt, t, b) = (p.x - r.left() < GRIP, r.right() - p.x < GRIP, p.y - r.top() < GRIP, r.bottom() - p.y < GRIP);
    let dir = match (l, rt, t, b) {
        (true, _, true, _) => D::NorthWest,
        (_, true, true, _) => D::NorthEast,
        (true, _, _, true) => D::SouthWest,
        (_, true, _, true) => D::SouthEast,
        (true, ..) => D::West,
        (_, true, ..) => D::East,
        (_, _, true, _) => D::North,
        (.., true) => D::South,
        _ => return,
    };
    let cursor = match dir {
        D::North | D::South => CursorIcon::ResizeVertical,
        D::East | D::West => CursorIcon::ResizeHorizontal,
        D::NorthWest | D::SouthEast => CursorIcon::ResizeNwSe,
        D::NorthEast | D::SouthWest => CursorIcon::ResizeNeSw,
    };
    ctx.set_cursor_icon(cursor);
    if pressed {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
    }
}

/// Logo e nome do app no começo da barra; o clique abre o menu principal.
struct BrandButton<'a> {
    logo: &'a egui::TextureHandle,
}

impl egui::Widget for BrandButton<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let galley = ui.painter().layout_no_wrap("EletroSim".into(), FontId::proportional(14.0), theme::TEXT);
        let size = vec2(galley.size().x + 44.0, 32.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(rect, 6.0, theme::HOVER);
        }
        let icon = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(22.0, 22.0));
        p.image(self.logo.id(), icon, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let color = if resp.hovered() { theme::TEXT } else { theme::mix(theme::TEXT, theme::TEXT_MUTED, 0.5) };
        p.galley(pos2(rect.left() + 34.0, rect.center().y - galley.size().y / 2.0), galley, color);
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
}

/// "?" num círculo, que abre a ajuda.
struct HelpButton;

impl egui::Widget for HelpButton {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
        let p = ui.painter();
        let c = rect.center();
        p.circle(c, 13.0, if resp.hovered() { theme::HOVER } else { theme::FIELD }, Stroke::new(1.0, theme::EDGE));
        p.text(c, Align2::CENTER_CENTER, "?", FontId::proportional(13.0), if resp.hovered() { theme::TEXT } else { theme::TEXT_MUTED });
        resp
    }
}

#[derive(Clone, Copy, PartialEq)]
enum WindowAction {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// Botões da janela no canto direito, como os do Windows: largos, sem moldura; fechar fica vermelho.
struct WindowButton(WindowAction);

impl egui::Widget for WindowButton {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let h = ui.available_height().max(32.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(46.0, h), Sense::click());
        let p = ui.painter();
        let close = self.0 == WindowAction::Close;
        if resp.hovered() {
            p.rect_filled(rect, 0.0, if close { Color32::from_rgb(0xc4, 0x2b, 0x1c) } else { theme::HOVER });
        }
        let ink = if resp.hovered() { Color32::WHITE } else { theme::TEXT };
        let s = Stroke::new(1.0, ink);
        let c = rect.center();
        match self.0 {
            WindowAction::Minimize => {
                p.hline(c.x - 5.0..=c.x + 5.0, c.y, s);
            }
            WindowAction::Maximize => {
                p.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 1.0, s, egui::StrokeKind::Middle);
            }
            WindowAction::Restore => {
                p.rect_stroke(Rect::from_center_size(c + vec2(-1.5, 1.5), vec2(8.0, 8.0)), 1.0, s, egui::StrokeKind::Middle);
                p.line(vec![c + vec2(-2.5, -2.5), c + vec2(-2.5, -4.5), c + vec2(5.5, -4.5), c + vec2(5.5, 3.5), c + vec2(3.5, 3.5)], s);
            }
            WindowAction::Close => {
                p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], s);
                p.line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], s);
            }
        }
        resp
    }
}

/// Nome do projeto aberto, com o ponto de "não salvo" e a setinha do menu.
struct TitleChip<'a> {
    title: &'a str,
    dirty: bool,
    active: bool,
}

impl egui::Widget for TitleChip<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let color = if self.active { theme::TEXT } else { theme::TEXT_MUTED };
        let galley = ui.painter().layout_no_wrap(self.title.to_string(), FontId::proportional(13.5), color);
        let extra = if self.dirty { 14.0 } else { 0.0 };
        let size = vec2(galley.size().x + 34.0 + extra, 28.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(rect, 6.0, theme::HOVER);
        }
        let x = rect.left() + 9.0;
        p.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley.clone(), color);
        let mut cx = x + galley.size().x + 8.0;
        if self.dirty {
            p.circle_filled(pos2(cx + 2.0, rect.center().y), 3.0, theme::ACCENT);
            cx += 12.0;
        }
        let c = pos2(cx + 4.0, rect.center().y);
        let s = Stroke::new(1.4, theme::TEXT_MUTED);
        p.line_segment([c + vec2(-3.5, -1.5), c + vec2(0.0, 2.0)], s);
        p.line_segment([c + vec2(0.0, 2.0), c + vec2(3.5, -1.5)], s);
        resp.on_hover_text(if self.active { "Salvar ou voltar ao Início" } else { "Voltar ao esquema" })
    }
}


#[cfg(test)]
mod testes_fios {
    use super::*;

    #[test]
    fn girar_leva_os_fios_junto() {
        // resistor deitado com pinos em (-30,0) e (30,0); girado, vão para (0,-30) e (0,30)
        let mut wires = vec![
            Wire { points: vec![(30, 0), (80, 0)] },
            Wire { points: vec![(-90, 40), (-90, 0), (-30, 0)] },
            Wire { points: vec![(200, 0), (300, 0)] },
        ];
        let moved: HashMap<Point, Point> = [((-30, 0), (0, -30)), ((30, 0), (0, 30))].into();
        follow_pins(&mut wires, &moved);
        assert_eq!(wires[0].points.first(), Some(&(0, 30)));
        assert_eq!(wires[0].points.last(), Some(&(80, 0)));
        assert_eq!(wires[1].points.first(), Some(&(-90, 40)));
        assert_eq!(wires[1].points.last(), Some(&(0, -30)));
        assert_eq!(wires[2].points, vec![(200, 0), (300, 0)]);
        // continua ortogonal
        for w in &wires {
            for s in w.points.windows(2) {
                assert!(s[0].0 == s[1].0 || s[0].1 == s[1].1, "{:?}", w.points);
            }
        }
    }

    #[test]
    fn girar_resistor_do_amplificador_mantem_as_ligacoes() {
        let lib = Library::builtin_only();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("exemplos/05_amplificador_inversor.esim");
        let mut sch = Schematic::load(&path).unwrap();
        for k in 0..4 {
            let before = sch.clone();
            let mut moved = HashMap::new();
            let inst = sch.instances.iter_mut().find(|i| i.ref_ == "R1").unwrap();
            let cd = lib.get(&inst.part).unwrap();
            let old = inst.pin_positions(cd);
            inst.rotation = (inst.rotation + 90) % 360;
            let new: HashMap<String, Point> = inst.pin_positions(cd).into_iter().collect();
            for (n, p) in old {
                moved.insert(p, new[&n]);
            }
            let ok = follow_pins_checked(&mut sch, &lib, &before, &moved);
            let a = pin_groups(&before, &lib).unwrap();
            let b = pin_groups(&sch, &lib).unwrap();
            let only_a: Vec<_> = a.iter().filter(|g| !b.contains(g)).collect();
            let only_b: Vec<_> = b.iter().filter(|g| !a.contains(g)).collect();
            assert!(ok, "giro {k}: antes {only_a:?} depois {only_b:?}\nfios {:?}", sch.wires);
        }
    }

    #[test]
    #[ignore]
    fn medir_giros_nos_exemplos() {
        let lib = Library::builtin_only();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("exemplos");
        let (mut ok, mut total) = (0, 0);
        let mut ents: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "esim")).collect();
        ents.sort();
        for path in ents {
            let sch0 = Schematic::load(&path).unwrap();
            for r in sch0.instances.iter().map(|i| i.ref_.clone()) {
                for mirror in [false, true] {
                    let mut sch = sch0.clone();
                    let before = sch.clone();
                    let inst = sch.instances.iter_mut().find(|i| i.ref_ == r).unwrap();
                    let cd = lib.get(&inst.part).unwrap();
                    let old = inst.pin_positions(cd);
                    if mirror { inst.mirror = !inst.mirror } else { inst.rotation = (inst.rotation + 90) % 360 }
                    let new: HashMap<String, Point> = inst.pin_positions(cd).into_iter().collect();
                    let moved: HashMap<Point, Point> = old.into_iter().filter(|(n, p)| new[n] != *p).map(|(n, p)| (p, new[&n])).collect();
                    total += 1;
                    if follow_pins_checked(&mut sch, &lib, &before, &moved) {
                        ok += 1;
                    } else {
                        println!("falhou: {} {} {}", path.file_name().unwrap().to_string_lossy(), r, if mirror { "espelhar" } else { "girar" });
                    }
                }
            }
        }
        println!("ok {ok} de {total}");
    }
}
