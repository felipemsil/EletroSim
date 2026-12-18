//! Microcontroladores emulados.
pub mod firmware;
pub mod hexfile;
pub mod pic18;

/// Núcleos disponíveis (identificador usado no parâmetro `core` dos componentes).
pub const CORES: [&str; 1] = ["pic18f4550"];
