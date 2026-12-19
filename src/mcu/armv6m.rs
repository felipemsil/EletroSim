//! Núcleo ARM Cortex-M0+ (ARMv6-M, conjunto Thumb), com NVIC, SysTick e SCB.
//!
//! O barramento (memória e periféricos) fica do lado do chip, pelo trait [`ArmBus`].
//! A região PPB (0xE000_0000) é tratada aqui, porque cada núcleo tem a sua.

/// Barramento visto por um núcleo.
pub trait ArmBus {
    fn read32(&mut self, core: usize, a: u32) -> u32;
    fn read16(&mut self, core: usize, a: u32) -> u16;
    fn read8(&mut self, core: usize, a: u32) -> u8;
    fn write32(&mut self, core: usize, a: u32, v: u32);
    fn write16(&mut self, core: usize, a: u32, v: u16);
    fn write8(&mut self, core: usize, a: u32, v: u8);
    /// Busca de instrução (pode ter caminho rápido).
    fn fetch16(&mut self, core: usize, a: u32) -> u16 {
        self.read16(core, a)
    }
    /// Funções da ROM feitas em Rust: se `a` for uma delas, executa e devolve `true`.
    fn hook(&mut self, cpu: &mut Cpu, a: u32) -> bool;
    /// Linhas de interrupção (nível) deste núcleo.
    fn irq_lines(&self, core: usize) -> u32;
}

const EXC_HARDFAULT: usize = 3;
const EXC_SVC: usize = 11;
const EXC_PENDSV: usize = 14;
const EXC_SYSTICK: usize = 15;

#[derive(Clone)]
pub struct Cpu {
    pub id: usize,
    pub r: [u32; 16],
    pub n: bool,
    pub z: bool,
    pub c: bool,
    pub v: bool,
    msp: u32,
    psp: u32,
    pub primask: bool,
    /// CONTROL.SPSEL
    spsel: bool,
    /// CONTROL.nPRIV
    npriv: bool,
    pub ipsr: u32,
    active: Vec<usize>,
    pub vtor: u32,
    /// pendentes: bits 0..31 = IRQs; sistema à parte
    pend_irq: u32,
    pend_pendsv: bool,
    pend_systick: bool,
    iser: u32,
    ipr: [u8; 32],
    pri_svc: u8,
    pri_pendsv: u8,
    pri_systick: u8,
    scr: u32,
    /// SysTick
    st_csr: u32,
    st_rvr: u32,
    st_cvr: u32,
    pub event: bool,
    /// dormindo em WFI/WFE
    pub sleeping: bool,
    /// parado (núcleo 1 esperando ser lançado, ou falha travada)
    pub halted: bool,
    pub lockup: bool,
    /// executou SEV (o chip acorda o outro núcleo)
    pub sev_out: bool,
}

impl Cpu {
    pub fn new(id: usize) -> Cpu {
        Cpu {
            id,
            r: [0; 16],
            n: false,
            z: false,
            c: false,
            v: false,
            msp: 0,
            psp: 0,
            primask: false,
            spsel: false,
            npriv: false,
            ipsr: 0,
            active: Vec::new(),
            vtor: 0,
            pend_irq: 0,
            pend_pendsv: false,
            pend_systick: false,
            iser: 0,
            ipr: [0; 32],
            pri_svc: 0,
            pri_pendsv: 0,
            pri_systick: 0,
            scr: 0,
            st_csr: 0,
            st_rvr: 0,
            st_cvr: 0,
            event: false,
            sleeping: false,
            halted: false,
            lockup: false,
            sev_out: false,
        }
    }

    /// Reinicia como o hardware depois do boot: SP e PC da tabela em `vtor`.
    pub fn boot(&mut self, vtor: u32, sp: u32, pc: u32) {
        let id = self.id;
        *self = Cpu::new(id);
        self.vtor = vtor;
        self.msp = sp & !3;
        self.r[13] = self.msp;
        self.r[15] = pc & !1;
        self.r[14] = 0xFFFF_FFFF;
    }

    fn xpsr(&self) -> u32 {
        (self.n as u32) << 31
            | (self.z as u32) << 30
            | (self.c as u32) << 29
            | (self.v as u32) << 28
            | 1 << 24
            | self.ipsr
    }

    fn set_apsr(&mut self, v: u32) {
        self.n = v >> 31 & 1 != 0;
        self.z = v >> 30 & 1 != 0;
        self.c = v >> 29 & 1 != 0;
        self.v = v >> 28 & 1 != 0;
    }

    fn handler_mode(&self) -> bool {
        self.ipsr != 0
    }

    fn using_psp(&self) -> bool {
        !self.handler_mode() && self.spsel
    }

    fn save_sp(&mut self) {
        if self.using_psp() {
            self.psp = self.r[13];
        } else {
            self.msp = self.r[13];
        }
    }

    fn load_sp(&mut self) {
        self.r[13] = if self.using_psp() { self.psp } else { self.msp };
    }

    fn msp_now(&self) -> u32 {
        if self.using_psp() {
            self.msp
        } else {
            self.r[13]
        }
    }

    fn psp_now(&self) -> u32 {
        if self.using_psp() {
            self.r[13]
        } else {
            self.psp
        }
    }

    fn exc_priority(&self, n: usize) -> i32 {
        match n {
            2 => -2,
            EXC_HARDFAULT => -1,
            EXC_SVC => self.pri_svc as i32,
            EXC_PENDSV => self.pri_pendsv as i32,
            EXC_SYSTICK => self.pri_systick as i32,
            n if n >= 16 => self.ipr[n - 16] as i32,
            _ => 0,
        }
    }

    fn exec_priority(&self) -> i32 {
        let mut p = 256;
        for &a in &self.active {
            p = p.min(self.exc_priority(a));
        }
        if self.primask {
            p = p.min(0);
        }
        p
    }

    /// Exceção pendente de maior prioridade (habilitada), com a prioridade.
    fn best_pending(&self) -> Option<(usize, i32)> {
        let mut best: Option<(usize, i32)> = None;
        let mut consider = |n: usize, p: i32| {
            if best.is_none_or(|(_, bp)| p < bp) {
                best = Some((n, p));
            }
        };
        if self.pend_pendsv {
            consider(EXC_PENDSV, self.pri_pendsv as i32);
        }
        if self.pend_systick {
            consider(EXC_SYSTICK, self.pri_systick as i32);
        }
        let mut m = self.pend_irq & self.iser;
        while m != 0 {
            let k = m.trailing_zeros() as usize;
            m &= m - 1;
            consider(16 + k, self.ipr[k] as i32);
        }
        best
    }

    /// IRQs em atendimento (uma linha que continua alta só volta a ficar pendente na saída).
    fn active_irqs(&self) -> u32 {
        self.active
            .iter()
            .filter(|&&n| n >= 16)
            .fold(0, |m, &n| m | 1 << (n - 16))
    }

    fn sample_lines<B: ArmBus>(&mut self, bus: &B) {
        self.pend_irq |= bus.irq_lines(self.id) & !self.active_irqs();
    }

    /// Alguma interrupção pendente (habilitada) acordaria o núcleo?
    pub fn wake_pending<B: ArmBus>(&mut self, bus: &B) -> bool {
        self.sample_lines(bus);
        if self.scr & 0x10 != 0 && self.pend_irq != 0 {
            return true; // SEVONPEND
        }
        match self.best_pending() {
            Some((_, p)) => p < self.exec_priority() || (self.primask && p >= 0),
            None => false,
        }
    }

    fn push32<B: ArmBus>(&mut self, bus: &mut B, sp: u32, v: u32) {
        bus.write32(self.id, sp, v);
    }

    fn enter_exception<B: ArmBus>(&mut self, bus: &mut B, n: usize, ret: u32) {
        let mut sp = self.r[13];
        let mut xpsr = self.xpsr();
        if sp & 4 != 0 {
            sp -= 4;
            xpsr |= 1 << 9;
        }
        sp = sp.wrapping_sub(32);
        let frame = [
            self.r[0], self.r[1], self.r[2], self.r[3], self.r[12], self.r[14], ret, xpsr,
        ];
        for (k, v) in frame.iter().enumerate() {
            self.push32(bus, sp + 4 * k as u32, *v);
        }
        self.r[13] = sp;
        self.r[14] = if self.handler_mode() {
            0xFFFF_FFF1
        } else if self.spsel {
            0xFFFF_FFFD
        } else {
            0xFFFF_FFF9
        };
        self.save_sp();
        self.ipsr = n as u32;
        self.load_sp();
        self.active.push(n);
        match n {
            EXC_PENDSV => self.pend_pendsv = false,
            EXC_SYSTICK => self.pend_systick = false,
            n if n >= 16 => self.pend_irq &= !(1 << (n - 16)),
            _ => {}
        }
        let vec = bus.read32(self.id, self.vtor.wrapping_add(4 * n as u32));
        self.r[15] = vec & !1;
        self.event = true;
        self.sleeping = false;
    }

    fn exception_return<B: ArmBus>(&mut self, bus: &mut B, exc: u32) {
        let n = self.ipsr as usize;
        if let Some(pos) = self.active.iter().rposition(|&a| a == n) {
            self.active.remove(pos);
        }
        // volta ao modo/pilha indicados
        self.save_sp();
        let to_handler = exc & 0xF == 0x1;
        let to_psp = exc & 0xF == 0xD;
        self.ipsr = if to_handler { 1 } else { 0 }; // provisório, corrigido pelo xPSR
        self.spsel = to_psp;
        let sp = if to_psp { self.psp } else { self.msp };
        let rd = |b: &mut B, k: u32| b.read32(self.id, sp + 4 * k);
        let frame: Vec<u32> = (0..8).map(|k| rd(bus, k)).collect();
        self.r[0] = frame[0];
        self.r[1] = frame[1];
        self.r[2] = frame[2];
        self.r[3] = frame[3];
        self.r[12] = frame[4];
        self.r[14] = frame[5];
        self.r[15] = frame[6] & !1;
        let xpsr = frame[7];
        self.set_apsr(xpsr);
        let mut nsp = sp + 32;
        if xpsr & (1 << 9) != 0 {
            nsp += 4;
        }
        self.ipsr = if to_handler { (xpsr & 0x3F).max(1) } else { 0 };
        if to_psp {
            self.psp = nsp;
        } else {
            self.msp = nsp;
        }
        self.load_sp();
        self.event = true;
        if self.scr & 0x2 != 0 && !to_handler && self.active.is_empty() {
            self.sleeping = true; // SLEEPONEXIT
        }
    }

    /// Escreve no PC vindo de BX/POP: pode ser retorno de exceção.
    fn branch_interworking<B: ArmBus>(&mut self, bus: &mut B, v: u32) {
        if self.handler_mode() && v >> 28 == 0xF {
            self.exception_return(bus, v);
        } else if v & 1 == 0 {
            self.fault(bus);
        } else {
            self.r[15] = v & !1;
        }
    }

    fn fault<B: ArmBus>(&mut self, bus: &mut B) {
        if self.active.contains(&EXC_HARDFAULT) {
            self.lockup = true;
            self.halted = true;
            return;
        }
        let ret = self.r[15];
        self.enter_exception(bus, EXC_HARDFAULT, ret);
    }

    /// Atende interrupções pendentes; devolve `true` se entrou em uma.
    pub fn check_irq<B: ArmBus>(&mut self, bus: &mut B) -> bool {
        self.sample_lines(bus);
        if let Some((n, p)) = self.best_pending()
            && p < self.exec_priority()
        {
            let ret = self.r[15];
            self.enter_exception(bus, n, ret);
            return true;
        }
        false
    }

    /// Avança o SysTick (relógio do processador).
    pub fn tick_systick(&mut self, cycles: u32) {
        if self.st_csr & 1 == 0 {
            return;
        }
        let mut left = cycles;
        while left > 0 {
            if self.st_cvr == 0 {
                self.st_cvr = self.st_rvr & 0xFF_FFFF;
                if self.st_rvr == 0 {
                    return;
                }
                left -= 1;
                continue;
            }
            if left < self.st_cvr {
                self.st_cvr -= left;
                return;
            }
            left -= self.st_cvr;
            self.st_cvr = 0;
            self.st_csr |= 1 << 16;
            if self.st_csr & 2 != 0 {
                self.pend_systick = true;
            }
        }
    }

    /// Ciclos até o próximo estouro do SysTick (para pular o sono).
    pub fn systick_cycles_left(&self) -> Option<u64> {
        if self.st_csr & 3 == 3 && self.st_rvr != 0 {
            Some(self.st_cvr.max(1) as u64)
        } else {
            None
        }
    }

    // ---------------------------------------------------------------- PPB
    fn ppb_read(&mut self, a: u32) -> u32 {
        match a {
            0xE000_E010 => {
                let v = self.st_csr | 4;
                self.st_csr &= !(1 << 16);
                v
            }
            0xE000_E014 => self.st_rvr,
            0xE000_E018 => self.st_cvr,
            0xE000_E01C => 0, // CALIB
            0xE000_E100 => self.iser,
            0xE000_E180 => self.iser,
            0xE000_E200 | 0xE000_E280 => self.pend_irq,
            0xE000_E400..=0xE000_E41F => {
                let k = (a - 0xE000_E400) as usize;
                u32::from_le_bytes([
                    self.ipr[k],
                    self.ipr[k + 1],
                    self.ipr[k + 2],
                    self.ipr[k + 3],
                ])
            }
            0xE000_ED00 => 0x410C_C601, // CPUID Cortex-M0+
            0xE000_ED04 => {
                let pend = self.best_pending().map(|(n, _)| n as u32).unwrap_or(0);
                (self.pend_pendsv as u32) << 28
                    | (self.pend_systick as u32) << 26
                    | (pend & 0x3F) << 12
                    | (self.ipsr & 0x3F)
            }
            0xE000_ED08 => self.vtor,
            0xE000_ED0C => 0xFA05_0000,
            0xE000_ED10 => self.scr,
            0xE000_ED14 => 0x204, // CCR: STKALIGN, UNALIGN_TRP
            0xE000_ED1C => (self.pri_svc as u32) << 24,
            0xE000_ED20 => (self.pri_pendsv as u32) << 16 | (self.pri_systick as u32) << 24,
            0xE000_ED24 => 0,
            _ => 0,
        }
    }

    fn ppb_write(&mut self, a: u32, v: u32) {
        match a {
            0xE000_E010 => self.st_csr = (self.st_csr & (1 << 16)) | (v & 7),
            0xE000_E014 => self.st_rvr = v & 0xFF_FFFF,
            0xE000_E018 => {
                self.st_cvr = 0;
                self.st_csr &= !(1 << 16);
            }
            0xE000_E100 => self.iser |= v,
            0xE000_E180 => self.iser &= !v,
            0xE000_E200 => self.pend_irq |= v,
            0xE000_E280 => self.pend_irq &= !v,
            0xE000_E400..=0xE000_E41F => {
                let k = (a - 0xE000_E400) as usize;
                for (i, b) in v.to_le_bytes().iter().enumerate() {
                    self.ipr[k + i] = b & 0xC0;
                }
            }
            0xE000_ED04 => {
                if v & (1 << 28) != 0 {
                    self.pend_pendsv = true;
                }
                if v & (1 << 27) != 0 {
                    self.pend_pendsv = false;
                }
                if v & (1 << 26) != 0 {
                    self.pend_systick = true;
                }
                if v & (1 << 25) != 0 {
                    self.pend_systick = false;
                }
            }
            0xE000_ED08 => self.vtor = v & !0xFF,
            0xE000_ED0C => {
                if v >> 16 == 0x05FA && v & 4 != 0 {
                    // SYSRESETREQ: reinicia pelo vetor atual
                    self.halted = true;
                }
            }
            0xE000_ED10 => self.scr = v & 0x16,
            0xE000_ED1C => self.pri_svc = (v >> 24) as u8 & 0xC0,
            0xE000_ED20 => {
                self.pri_pendsv = (v >> 16) as u8 & 0xC0;
                self.pri_systick = (v >> 24) as u8 & 0xC0;
            }
            _ => {}
        }
    }

    fn ld32<B: ArmBus>(&mut self, bus: &mut B, a: u32) -> u32 {
        if a >> 28 == 0xE {
            self.ppb_read(a & !3)
        } else {
            bus.read32(self.id, a & !3)
        }
    }
    fn ld16<B: ArmBus>(&mut self, bus: &mut B, a: u32) -> u32 {
        if a >> 28 == 0xE {
            self.ppb_read(a & !3) >> ((a & 2) * 8) & 0xFFFF
        } else {
            bus.read16(self.id, a & !1) as u32
        }
    }
    fn ld8<B: ArmBus>(&mut self, bus: &mut B, a: u32) -> u32 {
        if a >> 28 == 0xE {
            self.ppb_read(a & !3) >> ((a & 3) * 8) & 0xFF
        } else {
            bus.read8(self.id, a) as u32
        }
    }
    fn st32<B: ArmBus>(&mut self, bus: &mut B, a: u32, v: u32) {
        if a >> 28 == 0xE {
            self.ppb_write(a & !3, v)
        } else {
            bus.write32(self.id, a & !3, v)
        }
    }
    fn st16<B: ArmBus>(&mut self, bus: &mut B, a: u32, v: u32) {
        if a >> 28 == 0xE {
            self.ppb_write(a & !3, (v & 0xFFFF) * 0x1_0001)
        } else {
            bus.write16(self.id, a & !1, v as u16)
        }
    }
    fn st8<B: ArmBus>(&mut self, bus: &mut B, a: u32, v: u32) {
        if a >> 28 == 0xE {
            self.ppb_write(a & !3, (v & 0xFF) * 0x0101_0101)
        } else {
            bus.write8(self.id, a, v as u8)
        }
    }

    fn nz(&mut self, v: u32) {
        self.n = v >> 31 != 0;
        self.z = v == 0;
    }

    fn adc(&mut self, a: u32, b: u32, carry: bool) -> u32 {
        let (s1, c1) = a.overflowing_add(b);
        let (s, c2) = s1.overflowing_add(carry as u32);
        self.c = c1 || c2;
        self.v = ((a ^ s) & (b ^ s)) >> 31 != 0;
        self.nz(s);
        s
    }

    fn cond(&self, c: u32) -> bool {
        match c {
            0 => self.z,
            1 => !self.z,
            2 => self.c,
            3 => !self.c,
            4 => self.n,
            5 => !self.n,
            6 => self.v,
            7 => !self.v,
            8 => self.c && !self.z,
            9 => !self.c || self.z,
            10 => self.n == self.v,
            11 => self.n != self.v,
            12 => !self.z && self.n == self.v,
            13 => self.z || self.n != self.v,
            _ => true,
        }
    }

    fn reg(&self, k: usize) -> u32 {
        if k == 15 {
            self.r[15].wrapping_add(2)
        } else {
            self.r[k]
        }
    }

    /// Executa uma instrução; devolve os ciclos gastos.
    pub fn step<B: ArmBus>(&mut self, bus: &mut B) -> u32 {
        let pc = self.r[15];
        if pc < 0x4000 && bus.hook(self, pc) {
            return 8;
        }
        let h = bus.fetch16(self.id, pc) as u32;
        self.r[15] = pc.wrapping_add(2);
        match h >> 11 {
            0b00000..=0b00010 => {
                // LSL/LSR/ASR imediato
                let op = h >> 11;
                let imm = h >> 6 & 31;
                let m = self.r[(h >> 3 & 7) as usize];
                let d = (h & 7) as usize;
                let res = match op {
                    0 => {
                        if imm != 0 {
                            self.c = m >> (32 - imm) & 1 != 0;
                        }
                        m << imm
                    }
                    1 => {
                        let n = if imm == 0 { 32 } else { imm };
                        self.c = m >> (n - 1) & 1 != 0;
                        if n == 32 { 0 } else { m >> n }
                    }
                    _ => {
                        let n = if imm == 0 { 32 } else { imm };
                        self.c = m >> (n - 1) & 1 != 0;
                        ((m as i32) >> n.min(31)) as u32
                    }
                };
                self.r[d] = res;
                self.nz(res);
                1
            }
            0b00011 => {
                let d = (h & 7) as usize;
                let n = self.r[(h >> 3 & 7) as usize];
                let x = h >> 6 & 7;
                let b = if h & (1 << 10) != 0 {
                    x
                } else {
                    self.r[x as usize]
                };
                self.r[d] = if h & (1 << 9) != 0 {
                    self.adc(n, !b, true)
                } else {
                    self.adc(n, b, false)
                };
                1
            }
            0b00100..=0b00111 => {
                let d = (h >> 8 & 7) as usize;
                let imm = h & 0xFF;
                match h >> 11 & 3 {
                    0 => {
                        self.r[d] = imm;
                        self.nz(imm);
                    }
                    1 => {
                        let a = self.r[d];
                        self.adc(a, !imm, true);
                    }
                    2 => {
                        let a = self.r[d];
                        self.r[d] = self.adc(a, imm, false);
                    }
                    _ => {
                        let a = self.r[d];
                        self.r[d] = self.adc(a, !imm, true);
                    }
                }
                1
            }
            0b01000 => {
                if h & (1 << 10) == 0 {
                    self.data_proc(h);
                    1
                } else {
                    self.special(bus, h)
                }
            }
            0b01001 => {
                let t = (h >> 8 & 7) as usize;
                let a = (self.r[15].wrapping_add(2) & !3).wrapping_add((h & 0xFF) * 4);
                self.r[t] = self.ld32(bus, a);
                2
            }
            0b01010 | 0b01011 => {
                let t = (h & 7) as usize;
                let a = self.r[(h >> 3 & 7) as usize].wrapping_add(self.r[(h >> 6 & 7) as usize]);
                match h >> 9 & 7 {
                    0 => {
                        let v = self.r[t];
                        self.st32(bus, a, v)
                    }
                    1 => {
                        let v = self.r[t];
                        self.st16(bus, a, v)
                    }
                    2 => {
                        let v = self.r[t];
                        self.st8(bus, a, v)
                    }
                    3 => self.r[t] = self.ld8(bus, a) as u8 as i8 as i32 as u32,
                    4 => self.r[t] = self.ld32(bus, a),
                    5 => self.r[t] = self.ld16(bus, a),
                    6 => self.r[t] = self.ld8(bus, a),
                    _ => self.r[t] = self.ld16(bus, a) as u16 as i16 as i32 as u32,
                }
                2
            }
            0b01100..=0b01111 => {
                let t = (h & 7) as usize;
                let n = self.r[(h >> 3 & 7) as usize];
                let imm = h >> 6 & 31;
                match h >> 11 & 3 {
                    0 => {
                        let v = self.r[t];
                        self.st32(bus, n.wrapping_add(imm * 4), v)
                    }
                    1 => self.r[t] = self.ld32(bus, n.wrapping_add(imm * 4)),
                    2 => {
                        let v = self.r[t];
                        self.st8(bus, n.wrapping_add(imm), v)
                    }
                    _ => self.r[t] = self.ld8(bus, n.wrapping_add(imm)),
                }
                2
            }
            0b10000 | 0b10001 => {
                let t = (h & 7) as usize;
                let a = self.r[(h >> 3 & 7) as usize].wrapping_add((h >> 6 & 31) * 2);
                if h & (1 << 11) == 0 {
                    let v = self.r[t];
                    self.st16(bus, a, v);
                } else {
                    self.r[t] = self.ld16(bus, a);
                }
                2
            }
            0b10010 | 0b10011 => {
                let t = (h >> 8 & 7) as usize;
                let a = self.r[13].wrapping_add((h & 0xFF) * 4);
                if h & (1 << 11) == 0 {
                    let v = self.r[t];
                    self.st32(bus, a, v);
                } else {
                    self.r[t] = self.ld32(bus, a);
                }
                2
            }
            0b10100 => {
                let d = (h >> 8 & 7) as usize;
                self.r[d] = (self.r[15].wrapping_add(2) & !3).wrapping_add((h & 0xFF) * 4);
                1
            }
            0b10101 => {
                let d = (h >> 8 & 7) as usize;
                self.r[d] = self.r[13].wrapping_add((h & 0xFF) * 4);
                1
            }
            0b10110 | 0b10111 => self.misc(bus, h),
            0b11000 => {
                let n = (h >> 8 & 7) as usize;
                let mut a = self.r[n];
                let mut cnt = 0;
                for k in 0..8 {
                    if h >> k & 1 != 0 {
                        let v = self.r[k];
                        self.st32(bus, a, v);
                        a = a.wrapping_add(4);
                        cnt += 1;
                    }
                }
                self.r[n] = a;
                1 + cnt
            }
            0b11001 => {
                let n = (h >> 8 & 7) as usize;
                let mut a = self.r[n];
                let mut cnt = 0;
                for k in 0..8 {
                    if h >> k & 1 != 0 {
                        self.r[k] = self.ld32(bus, a);
                        a = a.wrapping_add(4);
                        cnt += 1;
                    }
                }
                if h >> n & 1 == 0 {
                    self.r[n] = a;
                }
                1 + cnt
            }
            0b11010 | 0b11011 => {
                let c = h >> 8 & 15;
                match c {
                    14 => {
                        self.r[15] = pc;
                        self.fault(bus);
                        1
                    }
                    15 => {
                        let ret = self.r[15];
                        self.enter_exception(bus, EXC_SVC, ret);
                        3
                    }
                    _ => {
                        if self.cond(c) {
                            let off = ((h & 0xFF) as u8 as i8 as i32) * 2;
                            self.r[15] = self.r[15].wrapping_add(2).wrapping_add(off as u32);
                            2
                        } else {
                            1
                        }
                    }
                }
            }
            0b11100 => {
                let off = (((h & 0x7FF) << 21) as i32 >> 20) as u32;
                self.r[15] = self.r[15].wrapping_add(2).wrapping_add(off);
                2
            }
            0b11110 => {
                let h2 = bus.fetch16(self.id, self.r[15]) as u32;
                self.r[15] = self.r[15].wrapping_add(2);
                self.wide(bus, h, h2, pc)
            }
            _ => {
                // 11101 / 11111: instruções de 32 bits que o M0+ não tem
                self.r[15] = pc;
                self.fault(bus);
                1
            }
        }
    }

    fn data_proc(&mut self, h: u32) {
        let d = (h & 7) as usize;
        let m = self.r[(h >> 3 & 7) as usize];
        let a = self.r[d];
        let shift = |cpu: &mut Cpu, kind: u32| -> u32 {
            let n = m & 0xFF;
            if n == 0 {
                return a;
            }
            match kind {
                0 => {
                    if n < 32 {
                        cpu.c = a >> (32 - n) & 1 != 0;
                        a << n
                    } else {
                        cpu.c = n == 32 && a & 1 != 0;
                        0
                    }
                }
                1 => {
                    if n < 32 {
                        cpu.c = a >> (n - 1) & 1 != 0;
                        a >> n
                    } else {
                        cpu.c = n == 32 && a >> 31 != 0;
                        0
                    }
                }
                2 => {
                    if n < 32 {
                        cpu.c = a >> (n - 1) & 1 != 0;
                        ((a as i32) >> n) as u32
                    } else {
                        cpu.c = a >> 31 != 0;
                        ((a as i32) >> 31) as u32
                    }
                }
                _ => {
                    let k = n & 31;
                    let r = a.rotate_right(k);
                    cpu.c = r >> 31 != 0;
                    r
                }
            }
        };
        match h >> 6 & 15 {
            0 => {
                let r = a & m;
                self.r[d] = r;
                self.nz(r);
            }
            1 => {
                let r = a ^ m;
                self.r[d] = r;
                self.nz(r);
            }
            2 => {
                let r = shift(self, 0);
                self.r[d] = r;
                self.nz(r);
            }
            3 => {
                let r = shift(self, 1);
                self.r[d] = r;
                self.nz(r);
            }
            4 => {
                let r = shift(self, 2);
                self.r[d] = r;
                self.nz(r);
            }
            5 => {
                let c = self.c;
                self.r[d] = self.adc(a, m, c);
            }
            6 => {
                let c = self.c;
                self.r[d] = self.adc(a, !m, c);
            }
            7 => {
                let r = shift(self, 3);
                self.r[d] = r;
                self.nz(r);
            }
            8 => self.nz(a & m),
            9 => self.r[d] = self.adc(!m, 0, true),
            10 => {
                self.adc(a, !m, true);
            }
            11 => {
                self.adc(a, m, false);
            }
            12 => {
                let r = a | m;
                self.r[d] = r;
                self.nz(r);
            }
            13 => {
                let r = a.wrapping_mul(m);
                self.r[d] = r;
                self.nz(r);
            }
            14 => {
                let r = a & !m;
                self.r[d] = r;
                self.nz(r);
            }
            _ => {
                let r = !m;
                self.r[d] = r;
                self.nz(r);
            }
        }
    }

    fn special<B: ArmBus>(&mut self, bus: &mut B, h: u32) -> u32 {
        let m = (h >> 3 & 15) as usize;
        let d = ((h & 7) | (h >> 4 & 8)) as usize;
        match h >> 8 & 3 {
            0 => {
                let r = self.reg(d).wrapping_add(self.reg(m));
                if d == 15 {
                    self.r[15] = r & !1;
                    2
                } else {
                    if d == 13 {
                        self.r[13] = r & !3;
                    } else {
                        self.r[d] = r;
                    }
                    1
                }
            }
            1 => {
                let (a, b) = (self.reg(d), self.reg(m));
                self.adc(a, !b, true);
                1
            }
            2 => {
                let v = self.reg(m);
                if d == 15 {
                    self.r[15] = v & !1;
                    2
                } else {
                    if d == 13 {
                        self.r[13] = v & !3;
                    } else {
                        self.r[d] = v;
                    }
                    1
                }
            }
            _ => {
                let target = self.reg(m);
                if h & 0x80 != 0 {
                    self.r[14] = self.r[15] | 1;
                }
                self.branch_interworking(bus, target);
                2
            }
        }
    }

    fn misc<B: ArmBus>(&mut self, bus: &mut B, h: u32) -> u32 {
        match h >> 8 & 15 {
            0b0000 => {
                let imm = (h & 0x7F) * 4;
                self.r[13] = if h & 0x80 != 0 {
                    self.r[13].wrapping_sub(imm)
                } else {
                    self.r[13].wrapping_add(imm)
                };
                1
            }
            0b0010 => {
                let m = self.r[(h >> 3 & 7) as usize];
                let d = (h & 7) as usize;
                self.r[d] = match h >> 6 & 3 {
                    0 => m as u16 as i16 as i32 as u32,
                    1 => m as u8 as i8 as i32 as u32,
                    2 => m & 0xFFFF,
                    _ => m & 0xFF,
                };
                1
            }
            0b0100 | 0b0101 => {
                let list = (h & 0xFF) | if h & 0x100 != 0 { 1 << 14 } else { 0 };
                let cnt = list.count_ones();
                let mut a = self.r[13].wrapping_sub(4 * cnt);
                self.r[13] = a;
                for k in 0..15 {
                    if list >> k & 1 != 0 {
                        let v = self.r[k];
                        self.st32(bus, a, v);
                        a = a.wrapping_add(4);
                    }
                }
                1 + cnt
            }
            0b0110 => {
                if h & 0xEF == 0x62 {
                    self.primask = h & 0x10 != 0;
                }
                1
            }
            0b1010 => {
                let m = self.r[(h >> 3 & 7) as usize];
                let d = (h & 7) as usize;
                self.r[d] = match h >> 6 & 3 {
                    0 => m.swap_bytes(),
                    1 => (m & 0x00FF_00FF) << 8 | (m >> 8 & 0x00FF_00FF),
                    3 => (m as u16).swap_bytes() as i16 as i32 as u32,
                    _ => {
                        self.r[15] = self.r[15].wrapping_sub(2);
                        self.fault(bus);
                        return 1;
                    }
                };
                1
            }
            0b1100 | 0b1101 => {
                let list = h & 0xFF;
                let mut a = self.r[13];
                let mut cnt = 0;
                for k in 0..8 {
                    if list >> k & 1 != 0 {
                        self.r[k] = self.ld32(bus, a);
                        a = a.wrapping_add(4);
                        cnt += 1;
                    }
                }
                if h & 0x100 != 0 {
                    let v = self.ld32(bus, a);
                    a = a.wrapping_add(4);
                    self.r[13] = a;
                    self.branch_interworking(bus, v);
                    return 3 + cnt;
                }
                self.r[13] = a;
                1 + cnt
            }
            0b1110 => {
                // BKPT: sem depurador, trava
                self.r[15] = self.r[15].wrapping_sub(2);
                self.halted = true;
                1
            }
            0b1111 => {
                match h >> 4 & 15 {
                    2 => {
                        // WFE
                        if self.event {
                            self.event = false;
                        } else {
                            self.sleeping = true;
                        }
                    }
                    3 => self.sleeping = true, // WFI
                    4 => {
                        // SEV: o chip repassa ao outro núcleo
                        self.event = true;
                        self.sev_out = true;
                    }
                    _ => {}
                }
                1
            }
            _ => {
                self.r[15] = self.r[15].wrapping_sub(2);
                self.fault(bus);
                1
            }
        }
    }

    fn wide<B: ArmBus>(&mut self, bus: &mut B, h1: u32, h2: u32, pc: u32) -> u32 {
        if h2 & 0xD000 == 0xD000 {
            // BL
            let s = h1 >> 10 & 1;
            let j1 = h2 >> 13 & 1;
            let j2 = h2 >> 11 & 1;
            let i1 = !(j1 ^ s) & 1;
            let i2 = !(j2 ^ s) & 1;
            let imm = s << 24 | i1 << 23 | i2 << 22 | (h1 & 0x3FF) << 12 | (h2 & 0x7FF) << 1;
            let off = ((imm << 7) as i32 >> 7) as u32;
            self.r[14] = self.r[15] | 1;
            self.r[15] = self.r[15].wrapping_add(off);
            return 3;
        }
        if h1 & 0xFFF0 == 0xF380 && h2 & 0xFF00 == 0x8800 {
            // MSR
            let v = self.r[(h1 & 15) as usize];
            match h2 & 0xFF {
                0..=3 => self.set_apsr(v),
                8 => {
                    if self.using_psp() {
                        self.msp = v & !3;
                    } else {
                        self.r[13] = v & !3;
                    }
                }
                9 => {
                    if self.using_psp() {
                        self.r[13] = v & !3;
                    } else {
                        self.psp = v & !3;
                    }
                }
                16 => self.primask = v & 1 != 0,
                20 => {
                    if !self.handler_mode() {
                        self.save_sp();
                        self.spsel = v & 2 != 0;
                        self.load_sp();
                    }
                    self.npriv = v & 1 != 0;
                }
                _ => {}
            }
            return 4;
        }
        if h1 == 0xF3EF && h2 & 0xF000 == 0x8000 {
            // MRS
            let d = (h2 >> 8 & 15) as usize;
            let x = self.xpsr();
            self.r[d] = match h2 & 0xFF {
                0 => x & 0xF000_0000,
                1 => x & 0xF000_003F,
                2 | 3 => x & 0xF000_003F,
                5 => self.ipsr,
                6 => 0,
                7 => self.ipsr,
                8 => self.msp_now(),
                9 => self.psp_now(),
                16 => self.primask as u32,
                20 => (self.spsel as u32) << 1 | self.npriv as u32,
                _ => 0,
            };
            return 4;
        }
        if h1 == 0xF3BF && h2 & 0xFF00 == 0x8F00 {
            return 3; // DSB/DMB/ISB
        }
        self.r[15] = pc;
        self.fault(bus);
        1
    }

    /// Simula uma chamada de função nativa (ROM): volta ao LR.
    pub fn return_from_hook(&mut self) {
        self.r[15] = self.r[14] & !1;
    }

    pub fn set_flags_nzcv(&mut self, n: bool, z: bool, c: bool, v: bool) {
        self.n = n;
        self.z = z;
        self.c = c;
        self.v = v;
    }
}
