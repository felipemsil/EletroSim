//! Bancadas de teste de todas as peças e os 12 exemplos (conectividade, ERC, simulação, firmware).
use eletrosim::analysis::{run_op, run_transient};
use eletrosim::erc::{self, Level, is_mcu};
use eletrosim::export::{prim_to_spice, to_spice};
use eletrosim::library::Library;
use eletrosim::mcu::pic18::{PinOut, pins};
use eletrosim::netlist::{build_connectivity, build_netlist};
use eletrosim::schematic::Schematic;
use eletrosim::sim::elements::Method;
use eletrosim::sim::lcd::Lcd;
use eletrosim::sim::mcu::Mcu;
use eletrosim::sim::{Prim, Simulator};
use eletrosim::testbench::run_tests;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

fn lib() -> Library {
    Library::builtin_only()
}

fn exemplos() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("exemplos")
}

fn todos_exemplos() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(exemplos())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "esim"))
        .collect();
    v.sort();
    assert_eq!(v.len(), 15);
    v
}

#[test]
fn todas_as_bancadas_de_teste_passam() {
    let lib = lib();
    let mut falhas = Vec::new();
    let mut total = 0;
    for cd in lib.parts.values() {
        for o in run_tests(cd) {
            total += 1;
            if !o.ok {
                falhas.push(o.to_string());
            }
        }
    }
    assert!(total >= 30, "{total}");
    assert!(falhas.is_empty(), "{}", falhas.join("\n"));
}

#[test]
fn exemplos_passam_no_erc() {
    let lib = lib();
    for p in todos_exemplos() {
        let issues = erc::check(&Schematic::load(&p).unwrap(), &lib, true);
        let levels: Vec<Level> = issues.iter().map(|i| i.level).collect();
        assert_eq!(
            levels,
            vec![Level::Info],
            "{}: {:?}",
            p.display(),
            issues.iter().map(|i| &i.message).collect::<Vec<_>>()
        );
    }
}

#[test]
fn exemplos_simulam_sem_pinos_soltos() {
    let lib = lib();
    for p in todos_exemplos() {
        let s = Schematic::load(&p).unwrap();
        assert!(s.missing_parts(&lib).is_empty());
        let conn = build_connectivity(&s, &lib).unwrap();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for n in conn.pin_net.values() {
            *counts.entry(n).or_default() += 1;
        }
        let mcus: Vec<&str> = s
            .instances
            .iter()
            .filter(|i| is_mcu(lib.get(&i.part).unwrap()))
            .map(|i| i.ref_.as_str())
            .collect();
        let loose: Vec<_> = conn
            .pin_net
            .iter()
            .filter(|((r, pin), n)| {
                let cd = lib.get(&s.find(r).unwrap().part).unwrap();
                counts[n.as_str()] == 1
                    && !mcus.contains(&r.as_str())
                    && !cd.pin(pin).unwrap().optional
            })
            .collect();
        assert!(loose.is_empty(), "{}: pino solto {loose:?}", p.display());
        run_op(&s, &lib).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        run_transient(&s, &lib, 2e-3, Some(20e-6), false)
            .unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    }
}

#[test]
fn arquivo_esim_ida_e_volta() {
    for p in todos_exemplos() {
        let s = Schematic::load(&p).unwrap();
        let again = Schematic::from_json(&s.to_json()).unwrap();
        assert_eq!(s.instances, again.instances);
        assert_eq!(s.wires, again.wires);
    }
}

#[test]
fn ganho_do_amplificador_inversor() {
    let lib = lib();
    let s = Schematic::load(&exemplos().join("05_amplificador_inversor.esim")).unwrap();
    let rep = run_transient(&s, &lib, 3e-3, Some(5e-6), false).unwrap();
    let tr: HashMap<_, _> = rep.traces.iter().cloned().collect();
    let (vin, vout) = (&tr["OSC1.A"], &tr["OSC1.B"]);
    let half = rep.t().len() / 2;
    let max = |v: &[f64]| v.iter().cloned().fold(f64::MIN, f64::max);
    let min = |v: &[f64]| v.iter().cloned().fold(f64::MAX, f64::min);
    let (vi, vo) = (max(&vin[half..]), max(&vout[half..]));
    assert!((vo / (10.0 * vi) - 1.0).abs() < 0.03, "{vo} {vi}");
    assert!((vo / -min(&vout[half..]) - 1.0).abs() < 0.03);
}

#[test]
fn saida_do_retificador() {
    let lib = lib();
    let s = Schematic::load(&exemplos().join("06_retificador_meia_onda.esim")).unwrap();
    let rep = run_transient(&s, &lib, 100e-3, Some(100e-6), false).unwrap();
    let tr: HashMap<_, _> = rep.traces.iter().cloned().collect();
    let out = &tr["Saida"];
    assert!(10.5 < *out.last().unwrap() && *out.last().unwrap() < 11.5);
    assert!(out.iter().cloned().fold(f64::MAX, f64::min) >= -0.01);
}

#[test]
fn erc_acha_erros_comuns() {
    let lib = lib();
    let mut s = Schematic::default();
    s.add(lib.get("resistor").unwrap(), 0, 0);
    s.add(lib.get("fonte_dc").unwrap(), 100, 0);
    s.connect(&[(30, 0), (30, -60)]);
    let msgs: Vec<String> = erc::check(&s, &lib, true)
        .into_iter()
        .map(|i| i.message)
        .collect();
    assert!(msgs.iter().any(|m| m.contains("terra")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("Pino 1 de R1")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("ponta solta")), "{msgs:?}");
    assert!(
        msgs.iter()
            .any(|m| m.contains("Pino 2 de R1 ligado a um fio")),
        "{msgs:?}"
    );

    let mut s = Schematic::default();
    for (x, v) in [(0, "5"), (100, "3")] {
        let mut p = BTreeMap::new();
        p.insert("V".to_string(), v.to_string());
        s.add_full(lib.get("fonte_dc").unwrap(), x, 0, 0, false, p, None);
        s.add(lib.get("terra").unwrap(), x, 60);
        s.connect(&[(x, 30), (x, 60)]);
    }
    s.connect(&[(0, -30), (0, -60), (100, -60), (100, -30)]);
    assert!(
        erc::check(&s, &lib, true)
            .iter()
            .any(|i| i.level == Level::Error && i.message.contains("solução"))
    );
}

#[test]
fn exportacao_spice() {
    let lib = lib();
    let s = Schematic::load(&exemplos().join("01_divisor_de_tensao.esim")).unwrap();
    let net = build_netlist(&s, &lib).unwrap();
    let cir = to_spice(&net, "divisor", None);
    assert!(cir.starts_with("* divisor\n") && cir.ends_with(".op\n.end\n"));
    let mut models = Vec::new();
    let params = json!({"RON": 0.1, "ROFF": 1e9, "VT": 2.5, "VH": 0.5, "INV": 0})
        .as_object()
        .unwrap()
        .clone();
    let na = prim_to_spice(
        &Prim {
            kind: "VSW".into(),
            name: "K1.SNA".into(),
            nodes: vec!["c".into(), "na".into(), "b1".into(), "b2".into()],
            params: params.clone(),
        },
        &mut models,
    );
    let mut p2 = params.clone();
    p2.insert("INV".into(), json!(1));
    let nf = prim_to_spice(
        &Prim {
            kind: "VSW".into(),
            name: "K1.SNF".into(),
            nodes: vec!["c".into(), "nf".into(), "b1".into(), "b2".into()],
            params: p2,
        },
        &mut models,
    );
    assert!(na.ends_with(" OFF") && nf.ends_with(" OFF"));
    assert!(
        models[0].contains("SW(RON=0.1 ROFF=1e+09 "),
        "{}",
        models[0]
    );
    assert!(
        models[1].contains("SW(RON=1e+09 ROFF=0.1 "),
        "{}",
        models[1]
    );
}

// ------------------------------------------------------------------ exemplos com o PIC18F4550
fn sim_exemplo(name: &str, params: &[(&str, &str, &str)]) -> Simulator {
    let lib = lib();
    let mut sch = Schematic::load(&exemplos().join(name)).unwrap();
    for (r, k, v) in params {
        sch.find_mut(r)
            .unwrap()
            .params
            .insert(k.to_string(), v.to_string());
    }
    let mut sim = Simulator::new(build_netlist(&sch, &lib).unwrap().prims).unwrap();
    sim.start_transient(false).unwrap();
    sim
}

fn mcu<'a>(sim: &'a mut Simulator, name: &str) -> &'a mut Mcu {
    sim.element_mut(name)
        .unwrap()
        .as_any_mut()
        .downcast_mut::<Mcu>()
        .unwrap()
}

#[test]
fn exemplo_pisca_led_e_botao() {
    let mut sim = sim_exemplo("07_pic_pisca_led.esim", &[]);
    let mut led_on = Vec::new();
    for ms in 1..=1200 {
        sim.step(1e-3, Method::Trap).unwrap();
        if ms % 100 == 0 {
            led_on.push(sim.current("LED1.D").unwrap() > 5e-3);
        }
    }
    assert_eq!(&led_on[..4], &[false; 4], "{led_on:?}");
    assert_eq!(&led_on[5..9], &[true; 4], "{led_on:?}");
    assert!(!led_on[10], "{led_on:?}");
    assert!(sim.current("LED2.D").unwrap() < 1e-4);
    sim.set_param("BTN1.S", "closed", json!(1)).unwrap();
    for _ in 0..30 {
        sim.step(1e-3, Method::Trap).unwrap();
    }
    assert!(sim.current("LED2.D").unwrap() > 5e-3);
}

#[test]
fn exemplo_adc_pwm_serial() {
    let mut sim = sim_exemplo("08_pic_adc_pwm_serial.esim", &[("RV1", "pos", "0.25")]);
    let mut out = Vec::new();
    for _ in 0..500 {
        sim.step(1e-3, Method::Trap).unwrap();
        out.extend(mcu(&mut sim, "U1.CPU").core.uart_drain());
    }
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(text.contains("pronto"), "{text}");
    let last = text
        .lines()
        .filter(|l| l.starts_with("ADC"))
        .last()
        .unwrap();
    let code: i32 = last.split_whitespace().nth(2).unwrap().parse().unwrap();
    assert!((760..=773).contains(&code), "{code}");
    let rc2 = pins().iter().position(|p| *p == "RC2").unwrap();
    let outs = mcu(&mut sim, "U1.CPU").core.pin_outputs();
    let PinOut::Analog(duty) = outs[rc2] else {
        panic!("RC2 não está em PWM: {:?}", outs[rc2])
    };
    assert!((duty - code as f64 / 1024.0).abs() < 0.01, "{duty}");
}

#[test]
fn exemplo_lcd_16x2() {
    let mut sim = sim_exemplo("09_pic_lcd_16x2.esim", &[]);
    for _ in 0..400 {
        sim.step(1e-3, Method::Trap).unwrap();
    }
    let lcd = sim
        .element("LCD1.LCD")
        .unwrap()
        .as_any()
        .downcast_ref::<Lcd>()
        .unwrap();
    let text = lcd.text();
    assert_eq!(text[0].trim(), "EletroSim LCD");
    assert_eq!(lcd.screen().rows[0][0], 0);
    assert_eq!(
        &lcd.cgram[..8],
        &[0x02, 0x04, 0x08, 0x1F, 0x02, 0x04, 0x08, 0x00]
    );
    assert!(
        text[1].starts_with("2.4") || text[1].starts_with("2.5"),
        "{:?}",
        text[1]
    );
    let bottom: Vec<char> = text[1].chars().collect();
    assert_eq!(bottom[6..10].iter().collect::<String>(), "████");
}

#[test]
fn exemplo_display_7_segmentos() {
    let mut sim = sim_exemplo("10_pic_display_7seg.esim", &[]);
    let lit = |sim: &Simulator| {
        "abcdefg"
            .chars()
            .filter(|s| sim.current(&format!("DISP1.D{s}")).unwrap() > 3e-3)
            .collect::<String>()
    };
    let mut seen = Vec::new();
    for ms in 1..=1300 {
        sim.step(1e-3, Method::Trap).unwrap();
        if [250, 750, 1250].contains(&ms) {
            seen.push(lit(&sim));
        }
    }
    assert_eq!(seen, vec!["abcdef", "bc", "abdeg"]);
    sim.set_param("BTN1.S", "closed", json!(1)).unwrap();
    for _ in 0..1100 {
        sim.step(1e-3, Method::Trap).unwrap();
    }
    assert_eq!(lit(&sim), "abdeg");
}

#[test]
fn exemplo_contador_binario_conta_nos_leds() {
    let mut sim = sim_exemplo("11_contador_binario.esim", &[]);
    let value = |sim: &Simulator| {
        (0..4)
            .filter(|n| sim.current(&format!("LED{}.D", n + 1)).unwrap() > 3e-3)
            .map(|n| 1 << n)
            .sum::<u32>()
    };
    let mut seen = Vec::new();
    for ms in 1..=3000 {
        sim.step(1e-3, Method::Trap).unwrap();
        if ms % 500 == 250 {
            seen.push(value(&sim));
        }
    }
    for w in seen.windows(2) {
        assert_eq!(w[1], (w[0] + 1) % 16, "{seen:?}");
    }
}

#[test]
fn exemplo_pic16_adc_na_porta_d_e_serial() {
    let mut sim = sim_exemplo("12_pic16_adc_leds.esim", &[("RV1", "pos", "0.3")]);
    assert_eq!(mcu(&mut sim, "U1.CPU").core.fosc(), 4e6, "Fosc 4M é 4 MHz");
    let mut uart = Vec::new();
    for _ in 0..200 {
        sim.step(1e-3, Method::Trap).unwrap();
        uart.extend(mcu(&mut sim, "U1.CPU").core.uart_drain());
    }
    assert!(
        String::from_utf8_lossy(&uart).contains("PIC16F877A OK"),
        "{:?}",
        String::from_utf8_lossy(&uart)
    );
    // cursor em 0,3 deixa 3,5 V em RA0 (o pino fica do lado de cima): ADC ≈ 717 → ADRESH ≈ 0xB3, nibble alto 1011
    let lit = |sim: &Simulator| {
        (1..=8)
            .map(|k| sim.current(&format!("BAR1.D{k}")).unwrap() > 3e-3)
            .collect::<Vec<bool>>()
    };
    assert_eq!(lit(&sim)[4..], [true, true, false, true], "{:?}", lit(&sim));
    let mut sim = sim_exemplo("12_pic16_adc_leds.esim", &[("RV1", "pos", "0")]);
    for _ in 0..100 {
        sim.step(1e-3, Method::Trap).unwrap();
    }
    assert!(lit(&sim).iter().all(|b| *b), "{:?}", lit(&sim));
    // RB0 muda de estado a cada 65536 leituras do ADC, cerca de 2 s a 4 MHz
    let led = |sim: &Simulator| sim.current("LED1.D").unwrap() > 3e-3;
    let first = led(&sim);
    let mut changed_at = None;
    for ms in 0..4000 {
        sim.step(1e-3, Method::Trap).unwrap();
        if changed_at.is_none() && led(&sim) != first {
            changed_at = Some(ms);
        }
    }
    assert!(changed_at.is_some(), "o LED em RB0 não piscou");
}

#[test]
fn exemplo_pico_adc_pwm_servo_e_dois_nucleos() {
    let mut sim = sim_exemplo("13_pico_adc_pwm.esim", &[("RV1", "pos", "0.3")]);
    let mut uart = Vec::new();
    let mut led_board = Vec::new();
    for _ in 0..600 {
        sim.step(1e-3, Method::Trap).unwrap();
        uart.extend(mcu(&mut sim, "U1.CPU").core.uart_drain());
        led_board.push(sim.current("U1.DLED").unwrap() > 1e-3);
    }
    let text = String::from_utf8_lossy(&uart).to_string();
    for s in ["RP2040 OK", "DIV 142 6", "FMUL 337", "CORE1"] {
        assert!(text.contains(s), "{text}");
    }
    assert!((mcu(&mut sim, "U1.CPU").core.fosc() - 125e6).abs() < 1.0);
    // LED da placa (GP25) pisca a cada 250 ms
    assert!(
        led_board.windows(2).filter(|w| w[0] != w[1]).count() >= 2,
        "LED da placa não piscou"
    );
    // cursor em 0,3: 2,31 V no GP26 → 2867 → 8 bits 0xB3; nibble alto 1011 em D4..D7
    let lit = |sim: &Simulator| {
        (1..=8)
            .map(|k| sim.current(&format!("BAR1.D{k}")).unwrap() > 3e-3)
            .collect::<Vec<bool>>()
    };
    assert_eq!(lit(&sim)[4..], [true, true, false, true], "{:?}", lit(&sim));
    // LED azul com PWM de 25 % a 1 kHz: aceso cerca de um quarto do tempo
    let mut on = 0;
    for _ in 0..400 {
        sim.step(10e-6, Method::Trap).unwrap();
        if sim.current("LED1.D").unwrap() > 5e-4 {
            on += 1;
        }
    }
    assert!((80..=120).contains(&on), "{on}");
    // servo com pulso de 1,5 ms → 90°
    let t_end = sim.t + 0.045;
    sim.advance_to(t_end, 20e-6, Method::Trap).unwrap();
    let a = sim
        .element("M1.S")
        .and_then(|e| e.as_any().downcast_ref::<eletrosim::sim::extra::Servo>())
        .map(|s| s.angle);
    assert!(a.is_some_and(|a| (a - 90.0).abs() < 3.0), "{a:?}");
}

#[test]
fn exemplo_arduino_uno_lcd_servo() {
    let mut sim = sim_exemplo("14_arduino_uno_lcd_servo.esim", &[]);
    let mut uart = Vec::new();
    for _ in 0..600 {
        sim.step(1e-3, Method::Trap).unwrap();
        uart.extend(mcu(&mut sim, "U1.CPU").core.uart_drain());
    }
    let text = String::from_utf8_lossy(&uart).to_string();
    assert!(
        mcu(&mut sim, "U1.CPU").error.is_empty(),
        "{}",
        mcu(&mut sim, "U1.CPU").error
    );
    assert!(text.contains("Uno R4 pronto"), "{text}");
    // potenciômetro no meio: quase 2,5 V (o 5 V da placa cai um pouco) → 511 → 89°
    assert!(text.contains("A0 = 511  servo = 89"), "{text}");
    let lcd = sim
        .element("LCD1.LCD")
        .unwrap()
        .as_any()
        .downcast_ref::<Lcd>()
        .unwrap();
    let t = lcd.text();
    assert_eq!(t[0].trim(), "EletroSim R4");
    assert_eq!(t[1].trim(), "Servo: 89 graus");
    let t_end = sim.t + 0.045;
    sim.advance_to(t_end, 20e-6, Method::Trap).unwrap();
    let a = sim
        .element("M1.S")
        .and_then(|e| e.as_any().downcast_ref::<eletrosim::sim::extra::Servo>())
        .map(|s| s.angle)
        .unwrap();
    // Servo.write(89) dá 1462 µs (544 a 2400 µs), que o servo do EletroSim lê como 83°
    assert!((a - 83.0).abs() < 3.0, "{a}");
}

#[test]
fn exemplo_esp32_pwm_dac_e_botao() {
    let mut sim = sim_exemplo("15_esp32_pwm_dac.esim", &[]);
    let mut uart = Vec::new();
    let mut led_on = 0;
    for k in 0..1500 {
        sim.step(1e-3, Method::Trap).unwrap();
        uart.extend(mcu(&mut sim, "U1.CPU").core.uart_drain());
        if sim.current("LED1.D").unwrap() > 1e-3 {
            led_on += 1;
        }
        if k == 300 {
            sim.set_param("SW1.S", "closed", json!(1)).unwrap();
        }
        if k == 320 {
            sim.set_param("SW1.S", "closed", json!(0)).unwrap();
        }
    }
    let text = String::from_utf8_lossy(&uart).to_string();
    assert!(
        mcu(&mut sim, "U1.CPU").error.is_empty(),
        "{}",
        mcu(&mut sim, "U1.CPU").error
    );
    assert!(text.starts_with("ESP32 pronto\r\n"), "{text}");
    assert!(text.contains("botao: LED azul aceso"), "{text}");
    assert!(text.contains("pot = 2047 (1.65 V)"), "{text}");
    // DAC: 2047/16 = 127 → 127/255 de 3,3 V
    let v = sim.voltage("DAC").expect("nó DAC");
    assert!((v - 127.0 / 255.0 * 3.3).abs() < 0.05, "{v}");
    assert!(led_on > 100 && led_on < 1400, "{led_on}");
    assert!(sim.current("U1.DLED").unwrap() > 1e-3, "LED azul apagado");
}
