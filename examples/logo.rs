//! Gera o logo, o E e o ícone dos arquivos .esim em imagens PAM (RGBA), para converter em .png/.ico com o ImageMagick:
//!
//!     cargo run --release --example logo -- pasta/de/saida
//!
//! Cria `logo-<lado>.pam` (E branco e "SIM" no quadrado laranja), `letra-<lado>.pam` (o E laranja sozinho)
//! e `arquivo-<lado>.pam` (folha deitada dos .esim).
use std::io::Write;

fn main() -> std::io::Result<()> {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&dir)?;
    for side in [16u32, 20, 24, 32, 40, 48, 64, 128, 256, 512] {
        let images = [
            ("logo", eletrosim::logo::rgba(side)),
            ("letra", eletrosim::logo::letter_rgba(side)),
            ("arquivo", eletrosim::logo::document_rgba(side)),
        ];
        for (name, pixels) in images {
            let mut f = std::fs::File::create(dir.join(format!("{name}-{side}.pam")))?;
            write!(
                f,
                "P7\nWIDTH {side}\nHEIGHT {side}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
            )?;
            f.write_all(&pixels)?;
        }
    }
    Ok(())
}
