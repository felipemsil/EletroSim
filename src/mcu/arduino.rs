//! Placas do modo Arduino (Uno R4, ESP32): o sketch roda no interpretador de `sketch`.
use super::pic18::PinOut;
use super::sketch::{self, api::Board, vm::Vm};

pub struct Arduino {
    pub vm: Option<Vm>,
    pub board: Board,
    pub error: Option<String>,
}

impl Arduino {
    pub fn new(core: &str) -> Option<Arduino> {
        let def = sketch::api::board(core)?;
        Some(Arduino {
            vm: None,
            board: Board::new(def),
            error: None,
        })
    }

    pub fn pins(core: &str) -> Option<Vec<&'static str>> {
        sketch::api::board(core).map(|d| d.pins.iter().map(|p| p.0).collect())
    }

    pub fn load_source(&mut self, src: &str) -> Result<(), String> {
        let (vm, board) = sketch::build(src, self.board.def)?;
        let log = self.board.port_log.take();
        self.board = board;
        self.board.port_log = log;
        self.vm = Some(vm);
        Ok(())
    }

    pub fn fosc(&self) -> f64 {
        self.board.def.clock
    }

    pub fn set_inputs(&mut self, volts: &[(&'static str, f64)]) {
        if let Some(vm) = self.vm.as_mut() {
            self.board.set_inputs(vm, volts);
        }
    }

    pub fn pin_outputs(&self) -> Vec<PinOut> {
        let t = self.vm.as_ref().map(|v| v.t).unwrap_or(0.0);
        self.board.pin_outputs(t)
    }

    pub fn run_time(&mut self, seconds: f64) -> i64 {
        let Some(vm) = self.vm.as_mut() else { return 0 };
        if vm.error.is_some() {
            return 0;
        }
        let target = vm.t + seconds;
        vm.run(&mut self.board, target);
        if let Some(e) = &vm.error
            && self.error.is_none()
        {
            self.error = Some(e.clone());
            let msg = format!("\r\n[EletroSim] o sketch parou: {e}\r\n");
            self.board.uart_out.extend_from_slice(msg.as_bytes());
        }
        (seconds * self.board.def.clock) as i64
    }

    /// Matriz de LED do Uno R4 WiFi (96 bits), se a placa tem.
    pub fn led_matrix(&self) -> Option<[u32; 3]> {
        (self.board.def.id == "arduino_uno_r4").then_some(self.board.led_matrix)
    }

    pub fn step_limit(&self) -> Option<f64> {
        self.board.step_limit()
    }

    pub fn pin_index(&self, name: &str) -> Option<(usize, u8)> {
        let k = self.board.def.pins.iter().position(|p| p.0 == name)?;
        Some((k / 8, (k % 8) as u8))
    }
}
