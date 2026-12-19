//! Ponte com outros programas (Alpha IDE e afins): recebe um firmware e põe para simular.
//!
//! O EletroSim aberto escuta em `127.0.0.1:47321` (só na própria máquina). Cada conexão manda
//! **uma linha** de JSON e recebe uma linha de resposta:
//!
//! ```text
//! → {"cmd": "carregar", "firmware": "C:\\proj\\main.hex", "ref": "U1", "esquema": "C:\\proj\\placa.esim", "simular": true}
//! ← {"ok": true, "ref": "U1", "mensagem": "Firmware main.hex carregado em U1; simulação iniciada."}
//! → {"cmd": "status"}
//! ← {"ok": true, "versao": "0.4.0", "esquema": "C:\\proj\\placa.esim", "simulando": true, "microcontroladores": [{"ref": "U1", "peca": "pic18f4550", "firmware": "..."}]}
//! → {"cmd": "parar"}
//! ```
//!
//! `ref`, `esquema` e `simular` são opcionais: sem `ref`, vale o único microcontrolador do
//! esquema aberto; `simular` (padrão `true`) inicia ou reinicia a simulação.
//! A linha de comando `eletrosim carregar arquivo.hex [--ref U1] [--esquema projeto.esim]` usa
//! esta ponte e abre o EletroSim se ele não estiver aberto.
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

pub const PORT: u16 = 47321;
const MAX_LINE: usize = 64 * 1024;

/// Um pedido recebido, com o canal da resposta.
pub struct Request {
    pub body: Value,
    pub reply: Sender<Value>,
}

fn addr() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], PORT))
}

/// Começa a escutar. Devolve `None` se a porta já está em uso (outro EletroSim aberto).
pub fn start_server(wake: impl Fn() + Send + Sync + 'static) -> Option<Receiver<Request>> {
    let listener = match TcpListener::bind(addr()) {
        Ok(l) => l,
        Err(e) => {
            log::info!(target: "eletrosim::ponte", "Ponte com outros programas desligada: a porta {PORT} já está em uso ({e})");
            return None;
        }
    };
    log::info!(target: "eletrosim::ponte", "Esperando firmware de outros programas em 127.0.0.1:{PORT}");
    let (tx, rx) = channel::<Request>();
    let wake = std::sync::Arc::new(wake);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            let wake = wake.clone();
            std::thread::spawn(move || {
                if let Err(e) = serve(stream, &tx, &*wake) {
                    log::warn!(target: "eletrosim::ponte", "Pedido recusado: {e}");
                }
            });
        }
    });
    Some(rx)
}

fn serve(
    stream: TcpStream,
    tx: &Sender<Request>,
    wake: &(dyn Fn() + Send + Sync),
) -> Result<(), String> {
    // só aceita conexões da própria máquina
    if !stream
        .peer_addr()
        .map(|a| a.ip().is_loopback())
        .unwrap_or(false)
    {
        return Err("conexão de fora da máquina".into());
    }
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut reader =
        BufReader::new(stream.try_clone().map_err(|e| e.to_string())?).take(MAX_LINE as u64);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    let answer = match serde_json::from_str::<Value>(line.trim()) {
        Ok(body) if body.is_object() => {
            let (rtx, rrx) = channel();
            tx.send(Request { body, reply: rtx })
                .map_err(|_| "o EletroSim está fechando".to_string())?;
            wake();
            rrx.recv_timeout(Duration::from_secs(20)).unwrap_or_else(
                |_| json!({"ok": false, "erro": "o EletroSim não respondeu a tempo"}),
            )
        }
        _ => json!({"ok": false, "erro": "esperava uma linha com um objeto JSON"}),
    };
    let mut out = stream;
    writeln!(out, "{answer}").map_err(|e| e.to_string())?;
    Ok(())
}

/// Manda um pedido para o EletroSim aberto e devolve a resposta.
pub fn send(body: &Value, timeout: Duration) -> Result<Value, std::io::Error> {
    let mut s = TcpStream::connect_timeout(&addr(), Duration::from_millis(800))?;
    s.set_read_timeout(Some(timeout))?;
    writeln!(s, "{body}")?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line)?;
    serde_json::from_str(line.trim())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linha_invalida_tem_resposta_de_erro() {
        let (tx, rx) = channel::<Request>();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().flatten().take(2) {
                let _ = serve(s, &tx, &|| {});
            }
        });
        std::thread::spawn(move || {
            if let Ok(r) = rx.recv() {
                let _ = r.reply.send(json!({"ok": true, "eco": r.body["cmd"]}));
            }
        });
        let ask = |text: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            writeln!(s, "{text}").unwrap();
            let mut line = String::new();
            BufReader::new(s).read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(line.trim()).unwrap()
        };
        assert_eq!(ask("isto não é json")["ok"], false);
        let r = ask(r#"{"cmd": "status"}"#);
        assert_eq!(r["eco"], "status");
    }
}
