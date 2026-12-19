//! Registro de eventos do EletroSim.
//!
//! - arquivo `%LOCALAPPDATA%\EletroSim\logs\eletrosim.log` (fora do Windows, `~/.eletrosim/logs`), com
//!   rotação a cada ~1 MB e 4 cópias antigas (`.1` a `.4`).
//! - memória: os últimos 2000 eventos, que a janela Ajuda › Registro de eventos mostra e filtra;
//! - falhas: cada pânico gera `logs\falhas\falha-AAAAMMDD-HHMMSS.txt` com o erro, a versão, o sistema e os
//!   eventos anteriores (no máximo 30 relatórios guardados).
//!
//! Defina `ELETROSIM_LOG=DEBUG` para gravar também os detalhes de depuração.
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const FILE_NAME: &str = "eletrosim.log";
const MAX_BYTES: u64 = 1_000_000;
const BACKUPS: usize = 4;
const MEMORY_SIZE: usize = 2000;
const MAX_REPORTS: usize = 30;

#[derive(Clone, Debug)]
pub struct Entry {
    pub index: u64,
    pub time: chrono::DateTime<chrono::Local>,
    pub level: Level,
    pub source: String,
    pub message: String,
}

/// Nomes dos níveis em português, como no painel da versão em Python.
pub fn level_name(level: Level) -> &'static str {
    match level {
        Level::Trace | Level::Debug => "DEPURAÇÃO",
        Level::Info => "INFO",
        Level::Warn => "AVISO",
        Level::Error => "ERRO",
    }
}

impl Entry {
    pub fn line(&self) -> String {
        let source = self
            .source
            .strip_prefix("eletrosim")
            .unwrap_or(&self.source)
            .trim_start_matches("::");
        let source = if source.is_empty() { "app" } else { source };
        format!(
            "{}  {:<9} {:<12} {}",
            self.time.format("%H:%M:%S"),
            level_name(self.level),
            source,
            self.message
        )
    }
}

struct State {
    file: Option<File>,
    size: u64,
    entries: VecDeque<Entry>,
    total: u64,
    errors: u64,
    toasts: Vec<Entry>,
}

struct Logger {
    dir: Option<PathBuf>,
    file_level: Level,
    state: Mutex<State>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Pasta base: %LOCALAPPDATA%\EletroSim (ou ~/.eletrosim fora do Windows), como winchrome.log_folder.
pub fn base_folder() -> PathBuf {
    if let Some(base) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(base).join("EletroSim");
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .unwrap_or_default();
    PathBuf::from(home).join(".eletrosim")
}

pub fn folder() -> PathBuf {
    match LOGGER.get().and_then(|l| l.dir.clone()) {
        Some(d) => d,
        None => base_folder().join("logs"),
    }
}

pub fn crash_folder() -> PathBuf {
    folder().join("falhas")
}

pub fn log_file() -> PathBuf {
    folder().join(FILE_NAME)
}

fn sanitize_source(target: &str) -> String {
    let t = target.replace("::", ".");
    if t.starts_with("eletrosim") {
        t
    } else {
        format!("eletrosim.{t}")
    }
}

impl Logger {
    fn open(&self, st: &mut State) {
        let Some(dir) = &self.dir else { return };
        if st.file.is_none() {
            let path = dir.join(FILE_NAME);
            if let Ok(f) = OpenOptions::new().create(true).append(true).open(&path) {
                st.size = f.metadata().map(|m| m.len()).unwrap_or(0);
                st.file = Some(f);
            }
        }
    }

    fn rotate(&self, st: &mut State) {
        let Some(dir) = &self.dir else { return };
        st.file = None;
        let name = |i: usize| dir.join(format!("{FILE_NAME}.{i}"));
        let _ = std::fs::remove_file(name(BACKUPS));
        for i in (1..BACKUPS).rev() {
            let _ = std::fs::rename(name(i), name(i + 1));
        }
        let _ = std::fs::rename(dir.join(FILE_NAME), name(1));
        st.size = 0;
    }
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        if m.target().starts_with("eletrosim") {
            m.level() <= Level::Debug
        } else {
            m.level() <= Level::Warn
        }
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        st.total += 1;
        let entry = Entry {
            index: st.total,
            time: chrono::Local::now(),
            level: r.level(),
            source: sanitize_source(r.target()),
            message: r.args().to_string(),
        };
        if entry.level == Level::Error {
            st.errors += 1;
            // Só os erros do próprio programa viram aviso na tela; os de bibliotecas ficam no registro.
            if r.target().starts_with("eletrosim") {
                st.toasts.push(entry.clone());
            }
        }
        if entry.level <= self.file_level {
            let line = format!(
                "{}  {:<8}  {}  {}\n",
                entry.time.format("%Y-%m-%d %H:%M:%S"),
                match entry.level {
                    Level::Error => "ERROR",
                    Level::Warn => "WARNING",
                    Level::Info => "INFO",
                    _ => "DEBUG",
                },
                entry.source,
                entry.message
            );
            if st.size + line.len() as u64 > MAX_BYTES && st.size > 0 {
                self.rotate(&mut st);
            }
            self.open(&mut st);
            let written = st
                .file
                .as_mut()
                .map(|f| f.write_all(line.as_bytes()).is_ok())
                .unwrap_or(false);
            if written {
                st.size += line.len() as u64;
            }
        }
        if st.entries.len() >= MEMORY_SIZE {
            st.entries.pop_front();
        }
        st.entries.push_back(entry);
    }

    fn flush(&self) {
        if let Ok(mut st) = self.state.lock() {
            if let Some(f) = st.file.as_mut() {
                let _ = f.flush();
            }
        }
    }
}

fn init_with(dir: Option<PathBuf>) {
    let file_level = if std::env::var("ELETROSIM_LOG")
        .map(|v| v.eq_ignore_ascii_case("DEBUG"))
        .unwrap_or(false)
    {
        Level::Debug
    } else {
        Level::Info
    };
    let dir = dir.and_then(|d| std::fs::create_dir_all(&d).ok().map(|_| d));
    let logger = LOGGER.get_or_init(|| Logger {
        dir,
        file_level,
        state: Mutex::new(State {
            file: None,
            size: 0,
            entries: VecDeque::new(),
            total: 0,
            errors: 0,
            toasts: vec![],
        }),
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(LevelFilter::Debug);
    }
}

/// Liga o arquivo, a memória e o relatório de falha. Chame uma vez, no início do main.
pub fn setup() {
    init_with(Some(base_folder().join("logs")));
    install_panic_hook();
    log::info!(target: "eletrosim", "Início do EletroSim ({})", environment().join(" · "));
    if LOGGER.get().is_some_and(|l| l.dir.is_none()) {
        log::warn!(target: "eletrosim", "Registro em arquivo indisponível; os eventos ficam só no painel.");
    }
}

/// Só a memória, sem arquivo (testes).
pub fn setup_memory() {
    init_with(None);
}

pub fn environment() -> Vec<String> {
    vec![
        format!("EletroSim {} (Rust)", env!("CARGO_PKG_VERSION")),
        format!("egui {}", "0.38"),
        format!(
            "Sistema {} {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    ]
}

/// Cópia dos eventos com índice maior que `after`.
pub fn snapshot(after: u64) -> Vec<Entry> {
    let Some(l) = LOGGER.get() else { return vec![] };
    let Ok(st) = l.state.lock() else {
        return vec![];
    };
    st.entries
        .iter()
        .filter(|e| e.index > after)
        .cloned()
        .collect()
}

/// (total de eventos, erros) desde o início.
pub fn counts() -> (u64, u64) {
    LOGGER
        .get()
        .and_then(|l| l.state.lock().ok().map(|s| (s.total, s.errors)))
        .unwrap_or((0, 0))
}

/// Erros novos para o aviso no canto da tela.
pub fn take_toasts() -> Vec<Entry> {
    LOGGER
        .get()
        .and_then(|l| {
            l.state
                .lock()
                .ok()
                .map(|mut s| std::mem::take(&mut s.toasts))
        })
        .unwrap_or_default()
}

/// Eventos do nível mínimo para cima que contêm o texto.
pub fn select(entries: &[Entry], minimum: Level, text: &str) -> Vec<Entry> {
    let needle = text.trim().to_lowercase();
    entries
        .iter()
        .filter(|e| {
            e.level <= minimum
                && (needle.is_empty()
                    || e.message.to_lowercase().contains(&needle)
                    || e.source.to_lowercase().contains(&needle))
        })
        .cloned()
        .collect()
}

pub fn as_text(entries: &[Entry]) -> String {
    entries
        .iter()
        .map(Entry::line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Grava o relatório de falha e devolve o caminho.
pub fn report_crash(message: &str, where_: &str) -> Option<PathBuf> {
    log::error!(target: "eletrosim", "Erro inesperado{}: {message}", if where_.is_empty() { String::new() } else { format!(" em {where_}") });
    let now = chrono::Local::now();
    let mut lines = vec![format!(
        "Relatório de falha do EletroSim — {}",
        now.format("%d/%m/%Y %H:%M:%S")
    )];
    lines.extend(environment());
    if !where_.is_empty() {
        lines.push(format!("Onde: {where_}"));
    }
    lines.extend([
        "".into(),
        "Erro".into(),
        "----".into(),
        message.trim_end().to_string(),
        String::new(),
    ]);
    lines.extend([
        "Eventos anteriores".to_string(),
        "------------------".to_string(),
    ]);
    let entries = snapshot(0);
    let start = entries.len().saturating_sub(120);
    lines.extend(entries[start..].iter().map(Entry::line));
    write_report(
        &crash_folder(),
        &now.format("%Y%m%d-%H%M%S").to_string(),
        &(lines.join("\n") + "\n"),
    )
}

fn write_report(dir: &Path, stamp: &str, text: &str) -> Option<PathBuf> {
    std::fs::create_dir_all(dir).ok()?;
    let mut path = dir.join(format!("falha-{stamp}.txt"));
    let mut counter = 2;
    while path.exists() {
        path = dir.join(format!("falha-{stamp}-{counter}.txt"));
        counter += 1;
    }
    std::fs::write(&path, text).ok()?;
    let mut old: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("falha-") && n.ends_with(".txt"))
        })
        .collect();
    old.sort();
    while old.len() > MAX_REPORTS {
        let _ = std::fs::remove_file(old.remove(0));
    }
    Some(path)
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "pânico sem mensagem".into());
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let trace = std::backtrace::Backtrace::force_capture();
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let path = report_crash(
            &format!("{msg}\n{place}\n\n{trace}"),
            &format!("tarefa {thread}"),
        );
        if let Some(l) = LOGGER.get() {
            l.flush();
        }
        if let Some(p) = path {
            eprintln!("Relatório de falha: {}", p.display());
        }
        previous(info);
    }));
}

/// Abre a pasta no gerenciador de arquivos do sistema.
pub fn open_folder(path: &Path) -> bool {
    let _ = std::fs::create_dir_all(path);
    #[cfg(windows)]
    let cmd = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let cmd = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = std::process::Command::new("xdg-open").arg(path).spawn();
    match cmd {
        Ok(_) => true,
        Err(e) => {
            log::warn!(target: "eletrosim", "Não foi possível abrir a pasta {}: {e}", path.display());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_filter_and_reports() {
        setup_memory();
        log::info!(target: "eletrosim::arquivo", "Aberto exemplo.esim");
        log::error!(target: "eletrosim::arquivo", "Falhou de propósito");
        let all = snapshot(0);
        assert!(all.iter().any(|e| e.message == "Aberto exemplo.esim"));
        let errors = select(&all, Level::Error, "");
        assert!(errors.iter().all(|e| e.level == Level::Error));
        assert!(select(&all, Level::Info, "propósito").len() == 1);
        assert!(all.last().unwrap().line().contains("ERRO"));
        let dir = std::env::temp_dir().join(format!("eletrosim-teste-{}", std::process::id()));
        let a = write_report(&dir, "20261217-120000", "x").unwrap();
        let b = write_report(&dir, "20261217-120000", "y").unwrap();
        assert_ne!(a, b);
        assert!(b.to_string_lossy().ends_with("-2.txt"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
