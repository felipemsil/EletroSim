//! Embute os ícones do EletroSim no .exe do Windows (Explorer, atalhos, barra de tarefas)
//! e a biblioteca de componentes (JSON em `biblioteca/`) no próprio programa.
//! Ícone 1: o programa; ícone 2: os arquivos de projeto .esim (usado pela associação do instalador).
use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|e| e == "json") {
            out.push(p);
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=assets/eletrosim.ico");
    println!("cargo:rerun-if-changed=assets/eletrosim-arquivo.ico");
    println!("cargo:rerun-if-changed=assets/eletrosim.rc");
    println!("cargo:rerun-if-changed=biblioteca");

    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let lib = root.join("biblioteca");
    let mut files = Vec::new();
    collect(&lib, &mut files);
    let mut code = String::from("pub static BUILTIN_PARTS: &[(&str, &str)] = &[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let rel = f
            .strip_prefix(&lib)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        code += &format!(
            "    ({:?}, include_str!({:?})),\n",
            rel,
            f.display().to_string()
        );
    }
    code += "];\n";
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("biblioteca.rs");
    std::fs::write(out, code).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/eletrosim.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
