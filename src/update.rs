//! Atualização automática pelo GitHub Releases.
//!
//! A cada abertura (no máximo uma vez a cada 6 horas) a cópia instalada consulta as versões
//! publicadas em github.com/felipemsil/EletroSim. Uma versão com tag `vX.Y.Z` maior que a atual, que traga o
//! instalador `EletroSim-setup-x64.exe`, aparece numa faixa no topo. Ao aceitar, o instalador é
//! baixado, conferido (tamanho e SHA-256 informados pelo GitHub) e executado em modo silencioso;
//! ele fecha o app, instala por cima e abre o EletroSim de novo.
//! Sem rede, sem versões ou com o repositório privado, nada aparece: só fica no registro.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Repositório só da versão em Rust; as versões publicadas lá são as que o app instala.
pub const REPO: &str = "felipemsil/EletroSim";
pub const TAG_PREFIX: &str = "v";
pub const ASSET: &str = "EletroSim-setup-x64.exe";
/// Nome do desinstalador que o instalador põe ao lado do executável.
pub const UNINSTALLER: &str = "Desinstalar.exe";
pub const CHECK_INTERVAL_S: i64 = 6 * 3600;
const MAX_ASSET_BYTES: u64 = 300_000_000;
const USER_AGENT: &str = concat!("EletroSim/", env!("CARGO_PKG_VERSION"), " (atualizador)");

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub asset_url: String,
    pub size: u64,
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        done: u64,
        total: u64,
    },
    /// Instalador baixado e conferido, pronto para executar.
    Ready(PathBuf),
    Failed(String),
}

/// Estado compartilhado entre a interface e a linha de execução da rede.
#[derive(Clone)]
pub struct Updater {
    state: Arc<Mutex<State>>,
    /// Verdadeiro quando a pessoa pediu a busca (mostra "já está atualizado" e erros).
    pub manual: bool,
    pub dismissed: bool,
}

impl Default for Updater {
    fn default() -> Self {
        Updater {
            state: Arc::new(Mutex::new(State::Idle)),
            manual: false,
            dismissed: false,
        }
    }
}

impl Updater {
    pub fn state(&self) -> State {
        self.state.lock().map(|s| s.clone()).unwrap_or(State::Idle)
    }

    fn set(&self, s: State) {
        if let Ok(mut g) = self.state.lock() {
            *g = s;
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.state(), State::Checking | State::Downloading { .. })
    }

    /// Consulta as versões em segundo plano; `repaint` acorda a interface ao terminar.
    pub fn check(&mut self, manual: bool, repaint: impl Fn() + Send + 'static) {
        if self.busy() {
            return;
        }
        self.manual = manual;
        self.dismissed = false;
        self.set(State::Checking);
        let me = self.clone();
        std::thread::spawn(move || {
            let result = fetch_latest();
            let state = match result {
                Ok(Some(r)) => {
                    log::info!(target: "eletrosim::atualizacao", "Versão {} disponível", r.version);
                    State::Available(r)
                }
                Ok(None) => {
                    log::info!(target: "eletrosim::atualizacao", "Nenhuma versão mais nova que {}", env!("CARGO_PKG_VERSION"));
                    State::UpToDate
                }
                Err(e) => {
                    log::warn!(target: "eletrosim::atualizacao", "Não foi possível procurar atualizações: {e}");
                    State::Failed(e)
                }
            };
            me.set(state);
            repaint();
        });
    }

    /// Baixa e confere o instalador da versão escolhida.
    pub fn download(&mut self, release: Release, repaint: impl Fn() + Send + 'static) {
        if self.busy() {
            return;
        }
        self.set(State::Downloading {
            done: 0,
            total: release.size,
        });
        let me = self.clone();
        std::thread::spawn(move || {
            let progress = {
                let me = me.clone();
                move |done: u64, total: u64| me.set(State::Downloading { done, total })
            };
            let state = match download_to(
                &release,
                &std::env::temp_dir().join("EletroSim-atualizacao"),
                &progress,
                &repaint,
            ) {
                Ok(path) => {
                    log::info!(target: "eletrosim::atualizacao", "Instalador {} baixado e conferido", release.version);
                    State::Ready(path)
                }
                Err(e) => {
                    log::error!(target: "eletrosim::atualizacao", "Falha ao baixar a atualização: {e}");
                    State::Failed(e)
                }
            };
            me.set(state);
            repaint();
        });
    }

    /// Mostra um aviso de falha na faixa de atualização (sem consultar a rede).
    pub fn notify_failure(&mut self, msg: String) {
        self.manual = true;
        self.dismissed = false;
        self.set(State::Failed(msg));
    }

    pub fn reset(&mut self) {
        self.set(State::Idle);
        self.manual = false;
    }
}

/// Esta cópia foi instalada pelo instalador (há o desinstalador ao lado)?
pub fn is_installed() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(UNINSTALLER).is_file()))
        .unwrap_or(false)
}

/// Página da versão mais nova, para baixar o instalador à mão.
pub fn latest_page() -> String {
    format!("https://github.com/{REPO}/releases/latest")
}

/// Versão do instalador baixado, pelo nome do arquivo ("EletroSim-setup-0.2.1.exe" → "0.2.1").
pub fn installer_version(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let v = stem.strip_prefix("EletroSim-setup-")?;
    parse_version(v).map(|_| v.to_string())
}

/// Apaga os "EletroSim.exe.old*" que o instalador deixa quando troca o programa ainda aberto.
pub fn remove_leftovers() {
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("eletrosim.exe.old") {
            match std::fs::remove_file(e.path()) {
                Ok(()) => {
                    log::info!(target: "eletrosim::atualizacao", "Apagado o resto da atualização anterior: {name}")
                }
                Err(err) => {
                    log::debug!(target: "eletrosim::atualizacao", "Não deu para apagar {name}: {err}")
                }
            }
        }
    }
}

/// Executa o instalador em modo silencioso; ele espera o app fechar e o reabre no fim.
pub fn run_installer(path: &Path) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("A instalação automática só existe no Windows.".into());
    }
    std::process::Command::new(path)
        .args(["/S", "/RELAUNCH"])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Não foi possível iniciar o instalador: {e}"))
}

/// (maior, menor, correção) de "1.2.3" ou "v1.2.3".
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let t = text.trim_start_matches('v');
    let core = t.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let v = (
        parts.next()??,
        parts.next().unwrap_or(Some(0))?,
        parts.next().unwrap_or(Some(0))?,
    );
    parts.next().is_none().then_some(v)
}

/// Escolhe, na lista da API do GitHub, a versão mais nova que `current` com o instalador.
pub fn pick_release(list: &Value, current: &str) -> Option<Release> {
    let now = parse_version(current)?;
    // O GitHub pode devolver o nome do repositório com outra caixa; compara sem diferenciar.
    let prefix = format!("https://github.com/{REPO}/releases/download/").to_ascii_lowercase();
    let page_prefix = format!("https://github.com/{REPO}/").to_ascii_lowercase();
    let mut best: Option<((u64, u64, u64), Release)> = None;
    for r in list.as_array()? {
        if r["draft"].as_bool().unwrap_or(true) || r["prerelease"].as_bool().unwrap_or(true) {
            continue;
        }
        let Some(tag) = r["tag_name"].as_str().filter(|t| t.starts_with(TAG_PREFIX)) else {
            continue;
        };
        let Some(v) = parse_version(tag) else {
            continue;
        };
        if v <= now || best.as_ref().is_some_and(|(b, _)| v <= *b) {
            continue;
        }
        let Some(asset) = r["assets"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["name"] == ASSET))
        else {
            continue;
        };
        let Some(url) = asset["browser_download_url"]
            .as_str()
            .filter(|u| u.to_ascii_lowercase().starts_with(&prefix))
        else {
            continue;
        };
        let size = asset["size"].as_u64().unwrap_or(0);
        if size == 0 || size > MAX_ASSET_BYTES {
            continue;
        }
        let sha256 = asset["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
            .map(|h| h.to_ascii_lowercase());
        let page = r["html_url"]
            .as_str()
            .filter(|u| u.to_ascii_lowercase().starts_with(&page_prefix))
            .unwrap_or("")
            .to_string();
        best = Some((
            v,
            Release {
                version: format!("{}.{}.{}", v.0, v.1, v.2),
                page,
                asset_url: url.to_string(),
                size,
                sha256,
            },
        ));
    }
    best.map(|(_, r)| r)
}

fn agent() -> ureq::Agent {
    // TLS do sistema (SChannel no Windows): usa os certificados confiáveis da máquina.
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

fn fetch_latest() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
    let mut resp = agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => {
                "o repositório é privado ou não foi encontrado; as versões não são públicas."
                    .to_string()
            }
            ureq::Error::StatusCode(403) | ureq::Error::StatusCode(429) => {
                "o GitHub limitou as consultas; tente mais tarde.".to_string()
            }
            other => format!("sem conexão com o GitHub ({other})."),
        })?;
    let text = resp
        .body_mut()
        .with_config()
        .limit(5_000_000)
        .read_to_string()
        .map_err(|e| format!("resposta inválida do GitHub ({e})."))?;
    let list: Value =
        serde_json::from_str(&text).map_err(|_| "resposta inválida do GitHub.".to_string())?;
    Ok(pick_release(&list, env!("CARGO_PKG_VERSION")))
}

fn download_to(
    release: &Release,
    dir: &Path,
    progress: &dyn Fn(u64, u64),
    repaint: &dyn Fn(),
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("não foi possível criar a pasta temporária ({e})."))?;
    let target = dir.join(format!("EletroSim-setup-{}.exe", release.version));
    let partial = dir.join(format!("EletroSim-setup-{}.part", release.version));
    let mut resp = agent()
        .get(&release.asset_url)
        .header("Accept", "application/octet-stream")
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .build()
        .call()
        .map_err(|e| format!("falha ao baixar o instalador ({e})."))?;
    let mut reader = resp
        .body_mut()
        .with_config()
        .limit(MAX_ASSET_BYTES)
        .reader();
    let mut file = std::fs::File::create(&partial)
        .map_err(|e| format!("não foi possível gravar o instalador ({e})."))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    let mut last_report = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("a conexão caiu durante o download ({e})."))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])
            .map_err(|e| format!("não foi possível gravar o instalador ({e})."))?;
        done += n as u64;
        if done - last_report > 256 * 1024 {
            last_report = done;
            progress(done, release.size);
            repaint();
        }
    }
    drop(file);
    let fail = |msg: String| {
        let _ = std::fs::remove_file(&partial);
        Err(msg)
    };
    if done != release.size {
        return fail(format!(
            "o instalador veio incompleto ({done} de {} bytes).",
            release.size
        ));
    }
    let hash: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if let Some(expected) = &release.sha256 {
        if &hash != expected {
            return fail(
                "o instalador baixado não confere com o publicado (SHA-256 diferente).".into(),
            );
        }
    }
    std::fs::rename(&partial, &target)
        .map_err(|e| format!("não foi possível preparar o instalador ({e})."))?;
    log::info!(target: "eletrosim::atualizacao", "SHA-256 do instalador: {hash}");
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.2"), Some((0, 2, 0)));
        assert_eq!(parse_version("v2.0.0-beta"), Some((2, 0, 0)));
        assert_eq!(parse_version("abc"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(
            installer_version(Path::new("/tmp/x/EletroSim-setup-0.2.1.exe")).as_deref(),
            Some("0.2.1")
        );
        assert_eq!(installer_version(Path::new("/tmp/x/outro.exe")), None);
    }

    #[test]
    fn picks_newest_stable_release_with_installer() {
        let asset = |tag: &str| {
            json!({"name": ASSET, "size": 1000, "digest": format!("sha256:{}", "a".repeat(64)),
                   "browser_download_url": format!("https://github.com/felipemsil/eletrosim/releases/download/{tag}/{ASSET}")})
        };
        let rel = |tag: &str, pre: bool, assets: Value| json!({"tag_name": tag, "draft": false, "prerelease": pre, "html_url": format!("https://github.com/{REPO}/releases/tag/{tag}"), "assets": assets});
        let list = json!([
            rel("v9.0.0", true, json!([asset("v9.0.0")])),
            rel("rust-v5.0.0", false, json!([asset("rust-v5.0.0")])),
            rel("v0.3.0", false, json!([asset("v0.3.0")])),
            rel("v0.4.0", false, json!([])),
            rel("v0.2.5", false, json!([asset("v0.2.5")])),
        ]);
        let r = pick_release(&list, "0.2.0").unwrap();
        assert_eq!(r.version, "0.3.0");
        assert_eq!(r.sha256.as_deref(), Some("a".repeat(64).as_str()));
        assert!(r.page.ends_with("/releases/tag/v0.3.0"));
        assert!(pick_release(&list, "0.3.0").is_none());
        // Link de outro lugar é recusado.
        let evil = json!([{"tag_name": "v1.0.0", "draft": false, "prerelease": false, "html_url": "",
            "assets": [{"name": ASSET, "size": 10, "browser_download_url": "https://exemplo.com/x.exe"}]}]);
        assert!(pick_release(&evil, "0.1.0").is_none());
        // Instalador do repositório antigo também é recusado.
        let old = json!([{"tag_name": "v1.0.0", "draft": false, "prerelease": false, "html_url": "",
            "assets": [{"name": ASSET, "size": 10, "browser_download_url": "https://github.com/felipemsil/eletrosim-python/releases/download/v1.0.0/x.exe"}]}]);
        assert!(pick_release(&old, "0.1.0").is_none());
    }
}
