//! Modo Arduino: o sketch (.ino) roda num interpretador, com as funções do Arduino
//! ligadas aos pinos da placa simulada.
pub mod api;
pub mod compile;
pub mod lex;
pub mod parse;
pub mod vm;

use api::{Board, BoardDef};
use vm::Vm;

/// Compila o sketch para a placa; devolve a VM pronta e o estado da placa.
pub fn build(src: &str, def: &'static BoardDef) -> Result<(Vm, Board), String> {
    let pre = lex::preprocess(src, &api::defines(def))?;
    for inc in &pre.includes {
        let base = inc.trim_end_matches(".h");
        if !matches!(
            base,
            "Arduino"
                | "Servo"
                | "ESP32Servo"
                | "LiquidCrystal"
                | "Arduino_LED_Matrix"
                | "math"
                | "stdio"
                | "stdlib"
                | "string"
                | "stdint"
                | "avr/pgmspace"
                | "pgmspace"
        ) {
            return Err(format!(
                "a biblioteca {inc} ainda não é simulada no modo Arduino"
            ));
        }
    }
    let ast = parse::Parser::new(pre.tokens).program()?;
    let mut board = Board::new(def);
    let prog = compile::Compiler::new(&mut board).compile(ast)?;
    Ok((Vm::new(prog, def.op_time), board))
}

#[cfg(test)]
mod tests;
