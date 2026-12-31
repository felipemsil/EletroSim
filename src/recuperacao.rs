//! Salvamento automático: enquanto o esquema tem mudanças não salvas, uma cópia vai para a
//! pasta `recuperacao` a cada minuto. Ao salvar ou fechar normalmente, a cópia some; se o
//! EletroSim fechar com erro (ou o computador desligar), ela fica e é oferecida na próxima vez.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::logs;
use crate::schematic::Schematic;

/// De quanto em quanto tempo a cópia é gravada.
pub const INTERVALO: Duration = Duration::from_secs(60);

pub fn pasta() -> PathBuf {
    std::env::var_os("ELETROSIM_RECUPERACAO")
        .map(PathBuf::from)
        .unwrap_or_else(|| logs::base_folder().join("recuperacao"))
}

/// Uma cópia deixada por uma sessão que não fechou direito.
#[derive(Clone, Debug)]
pub struct Copia {
    pub esquema: PathBuf,
    /// Arquivo de onde o esquema veio (None = esquema novo, nunca salvo).
    pub original: Option<PathBuf>,
    pub titulo: String,
    pub quando: chrono::DateTime<chrono::Local>,
    pub pecas: usize,
}

/// A cópia desta sessão. A trava fica aberta enquanto o app roda; no Windows, isso impede
/// que outra janela do EletroSim aberta ao mesmo tempo ache que esta caiu.
pub struct Sessao {
    id: String,
    _trava: Option<File>,
}

impl Sessao {
    pub fn nova() -> Sessao {
        let id = format!(
            "{}-{}",
            chrono::Local::now().format("%Y%m%d-%H%M%S"),
            std::process::id()
        );
        let _ = std::fs::create_dir_all(pasta());
        let trava = abrir_trava(&pasta().join(format!("auto-{id}.trava")));
        Sessao { id, _trava: trava }
    }

    fn esquema(&self) -> PathBuf {
        pasta().join(format!("auto-{}.esim", self.id))
    }

    fn meta(&self) -> PathBuf {
        pasta().join(format!("auto-{}.json", self.id))
    }

    /// Grava a cópia do esquema (substitui a anterior desta sessão).
    pub fn gravar(&self, sch: &Schematic, original: Option<&Path>, titulo: &str) -> Result<(), String> {
        std::fs::create_dir_all(pasta()).map_err(|e| e.to_string())?;
        let tmp = self.esquema().with_extension("esim.tmp");
        std::fs::write(&tmp, sch.to_string_pretty()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, self.esquema()).map_err(|e| e.to_string())?;
        let meta = json!({
            "original": original.map(|p| p.to_string_lossy().to_string()),
            "titulo": titulo,
            "salvo_em": chrono::Local::now().to_rfc3339(),
            "pecas": sch.instances.len(),
        });
        std::fs::write(self.meta(), serde_json::to_string_pretty(&meta).unwrap_or_default())
            .map_err(|e| e.to_string())
    }

    /// Apaga a cópia desta sessão (o esquema foi salvo, fechado ou o app fechou normalmente).
    pub fn limpar(&self) {
        let _ = std::fs::remove_file(self.esquema());
        let _ = std::fs::remove_file(self.meta());
    }

    /// Fecha a sessão: apaga a cópia e a trava.
    pub fn encerrar(&mut self) {
        self.limpar();
        self._trava = None;
        let _ = std::fs::remove_file(pasta().join(format!("auto-{}.trava", self.id)));
    }
}

#[cfg(windows)]
fn abrir_trava(p: &Path) -> Option<File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(0)
        .open(p)
        .ok()
}

#[cfg(not(windows))]
fn abrir_trava(p: &Path) -> Option<File> {
    File::create(p).ok()
}

/// A sessão dona da trava ainda está aberta?
fn viva(trava: &Path, esquema: &Path) -> bool {
    if !trava.exists() {
        return false;
    }
    if cfg!(windows) {
        // no Windows a trava aberta não pode ser apagada
        return std::fs::remove_file(trava).is_err();
    }
    // fora do Windows: uma cópia regravada há menos de dois intervalos é de uma janela aberta
    let recente = std::fs::metadata(esquema)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|d| d < INTERVALO * 2);
    if !recente {
        let _ = std::fs::remove_file(trava);
    }
    recente
}

/// Cópias deixadas por sessões que não fecharam direito, da mais nova para a mais velha.
pub fn pendentes() -> Vec<Copia> {
    let dir = pasta();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return vec![];
    };
    let mut out = vec![];
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(id) = name.strip_prefix("auto-").and_then(|n| n.strip_suffix(".esim")) else {
            continue;
        };
        let esquema = e.path();
        if viva(&dir.join(format!("auto-{id}.trava")), &esquema) {
            continue;
        }
        let meta: Value = std::fs::read_to_string(dir.join(format!("auto-{id}.json")))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let quando = meta["salvo_em"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&chrono::Local))
            .or_else(|| {
                std::fs::metadata(&esquema)
                    .and_then(|m| m.modified())
                    .ok()
                    .map(chrono::DateTime::<chrono::Local>::from)
            })
            .unwrap_or_else(chrono::Local::now);
        let original = meta["original"].as_str().map(PathBuf::from);
        let titulo = meta["titulo"]
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                original
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|s| s.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| "Esquema sem nome".into());
        out.push(Copia {
            esquema,
            original,
            titulo,
            quando,
            pecas: meta["pecas"].as_u64().unwrap_or(0) as usize,
        });
    }
    out.sort_by(|a, b| b.quando.cmp(&a.quando));
    out
}

/// Descarta uma cópia oferecida.
pub fn descartar(c: &Copia) {
    let _ = std::fs::remove_file(&c.esquema);
    let _ = std::fs::remove_file(c.esquema.with_extension("json"));
    let _ = std::fs::remove_file(c.esquema.with_extension("trava"));
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn copia_de_sessao_que_caiu_aparece_e_a_salva_some() {
        let dir = std::env::temp_dir().join(format!("eletrosim-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // SAFETY: teste único que mexe nesta variável
        unsafe { std::env::set_var("ELETROSIM_RECUPERACAO", &dir) };
        let mut sch = Schematic::default();
        sch.instances.clear();
        let s = Sessao::nova();
        s.gravar(&sch, Some(Path::new("C:/x/fonte.esim")), "fonte").unwrap();
        // outra janela aberta: a cópia é recente, não é oferecida
        assert!(pendentes().is_empty());
        // a sessão "cai": a trava some sem apagar a cópia
        drop(s);
        let antigo = SystemTime::now() - INTERVALO * 3;
        let f = File::options().write(true).open(dir.read_dir().unwrap().flatten().find(|e| e.file_name().to_string_lossy().ends_with(".esim")).unwrap().path()).unwrap();
        f.set_modified(antigo).unwrap();
        let p = pendentes();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].titulo, "fonte");
        assert_eq!(p[0].original.as_deref(), Some(Path::new("C:/x/fonte.esim")));
        assert!(Schematic::load(&p[0].esquema).is_ok());
        descartar(&p[0]);
        assert!(pendentes().is_empty());
        // sessão que salva e fecha normalmente não deixa nada
        let mut s = Sessao::nova();
        s.gravar(&sch, None, "novo").unwrap();
        s.encerrar();
        assert!(pendentes().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
