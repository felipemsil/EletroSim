#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! EletroSim: simulador de circuitos eletrônicos (versão em Rust).
//!
//! ```text
//! eletrosim                                   abre a interface
//! eletrosim projeto.esim                      abre um projeto
//! eletrosim simular projeto.esim [--tran 10m] [--passo 10u] [--uic] [--csv saida.csv]
//! eletrosim exportar projeto.esim saida.cir   netlist SPICE
//! eletrosim verificar projeto.esim            verificação elétrica
//! eletrosim lib listar | mostrar <id> | validar [id|arquivo.json ...] | elementos
//! eletrosim carregar firmware.hex [--ref U1] [--esquema projeto.esim] [--parado]
//! eletrosim status
//! ```
use eframe::egui;
use eletrosim::analysis::{run_op, run_transient};
use eletrosim::library::{Library, load_definition};
use eletrosim::schematic::Schematic;
use eletrosim::units::format_value;
use std::path::{Path, PathBuf};

const COMMANDS: [&str; 7] = [
    "simular",
    "exportar",
    "verificar",
    "lib",
    "ajuda",
    "carregar",
    "status",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(cmd) = args
        .first()
        .filter(|a| COMMANDS.contains(&a.as_str()) || a.starts_with("--"))
    {
        attach_console();
        let code = match cmd.as_str() {
            "simular" => cmd_simular(&args[1..]),
            "exportar" => cmd_exportar(&args[1..]),
            "verificar" => cmd_verificar(&args[1..]),
            "lib" => cmd_lib(&args[1..]),
            "carregar" => cmd_carregar(&args[1..]),
            "status" => cmd_status(),
            "--version" | "-V" => {
                println!("EletroSim {}", env!("CARGO_PKG_VERSION"));
                Ok(0)
            }
            _ => {
                println!("{}", usage());
                Ok(0)
            }
        };
        std::process::exit(match code {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ERRO: {e}");
                1
            }
        });
    }
    eletrosim::logs::setup();
    let files: Vec<PathBuf> = args
        .iter()
        .filter(|a| *a != "abrir")
        .map(PathBuf::from)
        .collect();
    // A janela abre pequena, sem bordas e centralizada com a tela de carregamento; depois o app
    // devolve as bordas e maximiza (ver `App::splash_screen`).
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("EletroSim")
            .with_app_id("EletroSim.Rust")
            .with_icon(eletrosim::logo::window_icon())
            .with_decorations(false)
            .with_resizable(false)
            .with_inner_size(eletrosim::splash::SIZE),
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    let result = eframe::run_native(
        "EletroSim",
        options,
        Box::new(move |cc| Ok(Box::new(eletrosim::app::App::new(cc, files)))),
    );
    if let Err(e) = result {
        log::error!(target: "eletrosim", "Não foi possível abrir a janela: {e}");
    }
    log::logger().flush();
}

fn usage() -> &'static str {
    "EletroSim: simulador de circuitos eletrônicos

uso:
  eletrosim [projeto.esim]                    abre a interface
  eletrosim simular projeto.esim [--tran 10m] [--passo 10u] [--uic] [--csv saida.csv]
  eletrosim exportar projeto.esim saida.cir   exporta a netlist SPICE
  eletrosim verificar projeto.esim            verificação elétrica (terra, pinos soltos, curtos…)
  eletrosim lib listar                        lista os componentes
  eletrosim lib mostrar <id>                  mostra a definição JSON
  eletrosim lib validar [id|arquivo.json ...] roda as bancadas de teste
  eletrosim carregar firmware.hex [--ref U1] [--esquema projeto.esim] [--parado]
                                              manda o firmware para o EletroSim aberto e simula
                                              (abre o EletroSim se precisar)
  eletrosim status                            o que o EletroSim aberto está simulando
  eletrosim lib elementos                     elementos primitivos do simulador"
}

/// No Windows o app não abre console; na linha de comando, escreve no console de quem chamou.
fn attach_console() {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn AttachConsole(pid: u32) -> i32;
        }
        unsafe {
            AttachConsole(u32::MAX);
        }
    }
}

fn load(path: &str) -> Result<Schematic, String> {
    Schematic::load(Path::new(path))
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn cmd_simular(args: &[String]) -> Result<i32, String> {
    let file = args
        .first()
        .ok_or("uso: simular projeto.esim [--tran 10m] [--passo 10u] [--uic] [--csv saida.csv]")?;
    let lib = Library::load_default();
    let sch = load(file)?;
    let eval = |t: &str| eletrosim::expr::evaluate(t, &Default::default());
    if let Some(tran) = flag(args, "--tran") {
        let step = flag(args, "--passo").map(eval).transpose()?;
        let rep = run_transient(
            &sch,
            &lib,
            eval(tran)?,
            step,
            args.iter().any(|a| a == "--uic"),
        )?;
        if let Some(csv) = flag(args, "--csv") {
            std::fs::write(csv, rep.to_csv()).map_err(|e| format!("{csv}: {e}"))?;
            println!("{} pontos salvos em {csv}", rep.t().len());
        }
        for (name, y) in &rep.traces {
            let min = y.iter().cloned().fold(f64::MAX, f64::min);
            let max = y.iter().cloned().fold(f64::MIN, f64::max);
            println!(
                "{name:20} final={}  mín={}  máx={}",
                format_value(*y.last().unwrap_or(&0.0), "V", 4),
                format_value(min, "V", 4),
                format_value(max, "V", 4)
            );
        }
        return Ok(0);
    }
    let rep = run_op(&sch, &lib)?;
    for w in &rep.net.warnings {
        println!("Aviso: {w}");
    }
    println!("Tensões:");
    for (n, v) in rep.rows_voltages() {
        println!("  {n:20} {}", format_value(v, "V", 4));
    }
    println!("Correntes:");
    for (n, i) in rep.rows_currents() {
        println!("  {n:20} {}", format_value(i, "A", 4));
    }
    Ok(0)
}

fn cmd_exportar(args: &[String]) -> Result<i32, String> {
    let (Some(file), Some(out)) = (args.first(), args.get(1)) else {
        return Err("uso: exportar projeto.esim saida.cir".into());
    };
    let lib = Library::load_default();
    let sch = load(file)?;
    let net = eletrosim::netlist::build_netlist(&sch, &lib)?;
    let title = Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    std::fs::write(out, eletrosim::export::to_spice(&net, &title, None))
        .map_err(|e| format!("{out}: {e}"))?;
    println!("netlist SPICE salva em {out}");
    Ok(0)
}

fn cmd_verificar(args: &[String]) -> Result<i32, String> {
    let file = args.first().ok_or("uso: verificar projeto.esim")?;
    let lib = Library::load_default();
    let issues = eletrosim::erc::check(&load(file)?, &lib, true);
    for i in &issues {
        let refs = if i.refs.is_empty() {
            String::new()
        } else {
            format!("  ({})", i.refs.join(", "))
        };
        println!("[{:5}] {}{refs}", i.level.label().to_uppercase(), i.message);
    }
    Ok(
        if issues
            .iter()
            .any(|i| i.level == eletrosim::erc::Level::Error)
        {
            1
        } else {
            0
        },
    )
}

fn cmd_lib(args: &[String]) -> Result<i32, String> {
    let lib = Library::load_default();
    let resolve = |key: &str| -> Result<eletrosim::library::ComponentDef, String> {
        if key.to_lowercase().ends_with(".json") || Path::new(key).exists() {
            load_definition(Path::new(key))
        } else {
            lib.get(key).cloned()
        }
    };
    match args.first().map(String::as_str) {
        Some("listar") => {
            for (cat, parts) in lib.categories() {
                println!("\n{cat}");
                for cd in parts {
                    println!("  {:28} {}", cd.id, cd.name);
                }
            }
            for e in &lib.errors {
                println!("\nERRO: {e}");
            }
            Ok(if lib.errors.is_empty() { 0 } else { 1 })
        }
        Some("elementos") => {
            for (k, _, doc) in eletrosim::sim::elements::element_types() {
                println!("{k:4} {doc}");
            }
            Ok(0)
        }
        Some("mostrar") => {
            let cd = resolve(args.get(1).ok_or("uso: lib mostrar <id>")?)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&cd.raw).unwrap_or_default()
            );
            Ok(0)
        }
        Some("validar") => {
            let mut failures = 0;
            let defs: Vec<eletrosim::library::ComponentDef> = if args.len() > 1 {
                args[1..]
                    .iter()
                    .map(|a| resolve(a))
                    .collect::<Result<_, _>>()?
            } else {
                for e in &lib.errors {
                    println!("ERRO DE DEFINIÇÃO: {e}");
                    failures += 1;
                }
                lib.parts.values().cloned().collect()
            };
            for cd in &defs {
                let outs = eletrosim::testbench::run_tests(cd);
                if outs.is_empty() {
                    println!(
                        "[--] {}: sem bancadas de teste (recomendado adicionar)",
                        cd.id
                    );
                }
                for o in outs {
                    println!("{o}");
                    if !o.ok {
                        failures += 1;
                    }
                }
            }
            println!("\n{} componente(s), {failures} falha(s)", defs.len());
            Ok(if failures > 0 { 1 } else { 0 })
        }
        _ => {
            println!("uso: lib listar | mostrar <id> | validar [id|arquivo.json ...] | elementos");
            Ok(2)
        }
    }
}

fn cmd_carregar(args: &[String]) -> Result<i32, String> {
    use eletrosim::bridge;
    use serde_json::json;
    use std::time::{Duration, Instant};
    let mut firmware = None;
    let mut ref_ = None;
    let mut esquema = None;
    let mut simular = true;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--ref" => ref_ = it.next().cloned(),
            "--esquema" => {
                esquema = it.next().map(|p| {
                    eletrosim::schematic::absolute(Path::new(p))
                        .display()
                        .to_string()
                })
            }
            "--parado" => simular = false,
            other if !other.starts_with("--") && firmware.is_none() => {
                firmware = Some(other.to_string())
            }
            other => return Err(format!("opção desconhecida: {other}")),
        }
    }
    let firmware = firmware.ok_or(
        "uso: eletrosim carregar firmware.hex [--ref U1] [--esquema projeto.esim] [--parado]",
    )?;
    let firmware = eletrosim::schematic::absolute(Path::new(&firmware));
    if !firmware.is_file() {
        return Err(format!("o arquivo {} não existe", firmware.display()));
    }
    let body = json!({"cmd": "carregar", "firmware": firmware.display().to_string(), "ref": ref_, "esquema": esquema, "simular": simular});
    let mut answer = bridge::send(&body, Duration::from_secs(30));
    if answer.is_err() {
        // não há EletroSim aberto: abre (com o esquema, se veio) e tenta de novo
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut cmd = std::process::Command::new(exe);
        if let Some(e) = &esquema {
            cmd.arg(e);
        }
        cmd.spawn()
            .map_err(|e| format!("não foi possível abrir o EletroSim: {e}"))?;
        let start = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(500));
            answer = bridge::send(&body, Duration::from_secs(30));
            if answer.is_ok() || start.elapsed() > Duration::from_secs(25) {
                break;
            }
        }
    }
    let answer = answer.map_err(|e| format!("o EletroSim não respondeu ({e})"))?;
    if answer["ok"] == true {
        println!("{}", answer["mensagem"].as_str().unwrap_or("ok"));
        Ok(0)
    } else {
        Err(answer["erro"]
            .as_str()
            .unwrap_or("pedido recusado")
            .to_string())
    }
}

fn cmd_status() -> Result<i32, String> {
    let answer = eletrosim::bridge::send(
        &serde_json::json!({"cmd": "status"}),
        std::time::Duration::from_secs(5),
    )
    .map_err(|_| "o EletroSim não está aberto".to_string())?;
    println!(
        "{}",
        serde_json::to_string_pretty(&answer).unwrap_or_default()
    );
    Ok(0)
}
