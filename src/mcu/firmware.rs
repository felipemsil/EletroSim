//! Firmware dos microcontroladores: .hex pronto ou código C compilado com o MPLAB XC8.
//!
//! Ao escolher um `.c`, o EletroSim chama o `xc8-cc` (instalado com o MPLAB XC8) e guarda o
//! resultado em `.eletrosim_build/` ao lado do código; só recompila quando o código muda.
//! A frequência é lida de `#define _XTAL_FREQ` quando o clock está em "auto".
use super::hexfile::{HexData, parse_hex};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct Firmware {
    pub data: HexData,
    pub path: PathBuf,
    pub hex_path: PathBuf,
    pub xtal: Option<f64>,
    pub compiled: bool,
}

/// Caminho do xc8-cc (MPLAB XC8), procurando no PATH e na pasta padrão da Microchip.
pub fn find_xc8() -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        "xc8-cc.exe"
    } else {
        "xc8-cc"
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join(exe);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let mut cands: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = std::env::var_os(var) {
            let root = PathBuf::from(root).join("Microchip").join("xc8");
            if let Ok(rd) = std::fs::read_dir(&root) {
                for e in rd.flatten() {
                    let p = e.path().join("bin").join("xc8-cc.exe");
                    if p.is_file() {
                        cands.push(p);
                    }
                }
            }
        }
    }
    let version = |p: &PathBuf| -> Vec<u32> {
        let name = p
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        name.split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect()
    };
    cands.sort_by_key(version);
    cands.pop()
}

pub fn xtal_from_source(src: &Path) -> Option<f64> {
    let text = std::fs::read(src).ok()?;
    let text = String::from_utf8_lossy(&text);
    for line in text.lines() {
        let l = line.trim_start();
        let Some(rest) = l.strip_prefix('#') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix("define") else {
            continue;
        };
        let mut it = rest.split_whitespace();
        if it.next() == Some("_XTAL_FREQ") {
            let v = it.next()?;
            let num: String = v
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            return num.parse().ok();
        }
    }
    None
}

fn mtime(p: &Path) -> SystemTime {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn newest_source(src: &Path) -> SystemTime {
    let mut t = mtime(src);
    if let Some(dir) = src.parent() {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if matches!(p.extension().and_then(|s| s.to_str()), Some("c" | "h")) {
                    t = t.max(mtime(&p));
                }
            }
        }
    }
    t
}

/// Compila `src` com o XC8 para o `mcu` (ex.: "18F4550"); devolve o .hex.
pub fn compile_c(src: &Path, mcu: &str) -> Result<PathBuf, String> {
    let dir = src.parent().unwrap_or(Path::new("."));
    let build = dir.join(".eletrosim_build");
    std::fs::create_dir_all(&build)
        .map_err(|e| format!("não foi possível criar {}: {e}", build.display()))?;
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "firmware".into());
    let hex_path = build.join(format!("{stem}.hex"));
    if hex_path.exists() && mtime(&hex_path) >= newest_source(src) {
        return Ok(hex_path);
    }
    let xc8 = find_xc8().ok_or_else(|| {
        "O compilador MPLAB XC8 não foi encontrado. Instale-o (gratuito, microchip.com) ou escolha um arquivo .hex já compilado.".to_string()
    })?;
    let mut cmd = std::process::Command::new(xc8);
    cmd.arg(format!("-mcpu={mcu}"))
        .arg("-O2")
        .arg("-o")
        .arg(&hex_path)
        .arg(src)
        .current_dir(&build);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Falha ao executar o XC8: {e}"))?;
    if !out.status.success() || !hex_path.exists() {
        let all = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let lines: Vec<&str> = all.trim().lines().collect();
        let mut errors: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| l.to_lowercase().contains("error"))
            .collect();
        if errors.is_empty() {
            errors = lines[lines.len().saturating_sub(12)..].to_vec();
        }
        errors.truncate(12);
        let name = src
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        return Err(format!("Erro ao compilar {name}:\n{}", errors.join("\n")));
    }
    Ok(hex_path)
}

/// Lê um .uf2 (blocos de 512 bytes) como mapa endereço → byte.
pub fn parse_uf2(bytes: &[u8]) -> Result<HexData, String> {
    let mut data = HexData::new();
    let word = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    for block in bytes.chunks(512) {
        if block.len() < 512 || word(block, 0) != 0x0A32_4655 || word(block, 4) != 0x9E5D_5157 {
            continue;
        }
        if word(block, 8) & 1 != 0 {
            continue; // bloco "não é da flash principal"
        }
        let addr = word(block, 12);
        let size = (word(block, 16) as usize).min(476);
        for (k, b) in block[32..32 + size].iter().enumerate() {
            data.insert(addr + k as u32, *b);
        }
    }
    if data.is_empty() {
        return Err("o arquivo não tem blocos UF2 válidos".into());
    }
    Ok(data)
}

/// Lê os segmentos carregáveis de um ELF de 32 bits (pelo endereço físico, como o picotool).
pub fn parse_elf(bytes: &[u8]) -> Result<HexData, String> {
    if bytes.len() < 52 || &bytes[0..4] != b"\x7fELF" || bytes[4] != 1 || bytes[5] != 1 {
        return Err("não é um ELF de 32 bits little-endian".into());
    }
    let h = |o: usize| u16::from_le_bytes([bytes[o], bytes[o + 1]]) as usize;
    let w = |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
    let (phoff, phentsize, phnum) = (w(28) as usize, h(42), h(44));
    let mut data = HexData::new();
    for k in 0..phnum {
        let ph = phoff + k * phentsize;
        if ph + 32 > bytes.len() || w(ph) != 1 {
            continue;
        }
        let (off, paddr, filesz) = (w(ph + 4) as usize, w(ph + 12), w(ph + 16) as usize);
        let end = (off + filesz).min(bytes.len());
        for (i, b) in bytes[off.min(end)..end].iter().enumerate() {
            data.insert(paddr + i as u32, *b);
        }
    }
    if data.is_empty() {
        return Err("o ELF não tem segmentos para carregar".into());
    }
    Ok(data)
}

fn load_binary(p: &Path) -> Result<Firmware, String> {
    let name = p
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let bytes = std::fs::read(p).map_err(|e| format!("{name}: {e}"))?;
    let data = match ext.as_str() {
        "uf2" => parse_uf2(&bytes),
        "elf" => parse_elf(&bytes),
        "bin" => Ok(bytes
            .iter()
            .enumerate()
            .map(|(k, b)| (0x1000_0000 + k as u32, *b))
            .collect()),
        "hex" => parse_hex(&String::from_utf8_lossy(&bytes)),
        _ => Err("use o .uf2 (ou .elf/.bin) gerado pelo Pico SDK ou pela IDE do Arduino".into()),
    }
    .map_err(|e| format!("{name}: {e}"))?;
    Ok(Firmware {
        data,
        path: p.to_path_buf(),
        hex_path: p.to_path_buf(),
        xtal: None,
        compiled: false,
    })
}

pub fn load_firmware(path: &str, mcu: &str) -> Result<Firmware, String> {
    if path.trim().is_empty() {
        return Err("nenhum firmware escolhido".into());
    }
    let p = PathBuf::from(path);
    if !p.exists() {
        return Err(format!(
            "arquivo de firmware não encontrado: {}",
            p.display()
        ));
    }
    if mcu == "RP2040" {
        return load_binary(&p);
    }
    let is_c = p
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("c"));
    let (hex_path, xtal, compiled) = if is_c {
        (compile_c(&p, mcu)?, xtal_from_source(&p), true)
    } else {
        let src = p.with_extension("c");
        (
            p.clone(),
            if src.exists() {
                xtal_from_source(&src)
            } else {
                None
            },
            false,
        )
    };
    let name = hex_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let text = std::fs::read(&hex_path).map_err(|e| format!("{name}: {e}"))?;
    let data = parse_hex(&String::from_utf8_lossy(&text)).map_err(|e| format!("{name}: {e}"))?;
    Ok(Firmware {
        data,
        path: p,
        hex_path,
        xtal,
        compiled,
    })
}
