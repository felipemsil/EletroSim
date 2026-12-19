//! Comparação do solver com resultados analíticos (os mesmos casos da versão em Python).
use super::*;
use serde_json::json;

fn prim(kind: &str, name: &str, nodes: &[&str], params: serde_json::Value) -> Prim {
    Prim {
        kind: kind.into(),
        name: name.into(),
        nodes: nodes.iter().map(|s| s.to_string()).collect(),
        params: params.as_object().cloned().unwrap_or_default(),
    }
}
fn dc(v: f64) -> serde_json::Value {
    json!({"wave": {"type": "dc", "value": v}})
}
fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-12)
}

#[test]
fn divisor_de_tensao() {
    let mut s = Simulator::new(vec![
        prim("V", "V1", &["in", "0"], dc(10.0)),
        prim("R", "R1", &["in", "out"], json!({"R": 1e3})),
        prim("R", "R2", &["out", "0"], json!({"R": 3e3})),
    ])
    .unwrap();
    let op = s.operating_point(0.0).unwrap();
    assert!(close(op.v("out"), 7.5, 1e-6));
    assert!(close(op.i("R1"), 2.5e-3, 1e-6));
    assert!(close(op.i("V1"), -2.5e-3, 1e-6));
}

#[test]
fn fonte_de_corrente() {
    let mut s = Simulator::new(vec![
        prim("I", "I1", &["0", "a"], dc(2e-3)),
        prim("R", "R1", &["a", "0"], json!({"R": 500})),
    ])
    .unwrap();
    assert!(close(s.operating_point(0.0).unwrap().v("a"), 1.0, 1e-6));
}

#[test]
fn carga_rc() {
    for (method, tol) in [(Method::Trap, 0.01), (Method::Euler, 0.03)] {
        let (r, c) = (1e3, 1e-6);
        let mut s = Simulator::new(vec![
            prim("V", "V1", &["in", "0"], dc(5.0)),
            prim("R", "R1", &["in", "out"], json!({"R": r})),
            prim("C", "C1", &["out", "0"], json!({"C": c})),
        ])
        .unwrap();
        let res = s.transient(5e-3, Some(10e-6), method, true).unwrap();
        let v = res.v("out").unwrap();
        let err = res
            .t
            .iter()
            .zip(&v)
            .map(|(t, v)| (v - 5.0 * (1.0 - (-t / (r * c)).exp())).abs())
            .fold(0.0, f64::max);
        assert!(err < 5.0 * tol, "{err}");
    }
}

#[test]
fn subida_rl() {
    let (r, l) = (10.0, 10e-3);
    let mut s = Simulator::new(vec![
        prim("V", "V1", &["in", "0"], dc(1.0)),
        prim("R", "R1", &["in", "m"], json!({"R": r})),
        prim("L", "L1", &["m", "0"], json!({"L": l})),
    ])
    .unwrap();
    let res = s.transient(5e-3, Some(5e-6), Method::Trap, true).unwrap();
    let i = res.i("L1").unwrap();
    let err = res
        .t
        .iter()
        .zip(&i)
        .map(|(t, i)| (i - 0.1 * (1.0 - (-t * r / l).exp())).abs())
        .fold(0.0, f64::max);
    assert!(err < 1e-3);
}

#[test]
fn oscilacao_lc() {
    let (l, c): (f64, f64) = (1e-3, 1e-6);
    let mut s = Simulator::new(vec![
        prim("L", "L1", &["a", "0"], json!({"L": l})),
        prim("C", "C1", &["a", "0"], json!({"C": c, "IC": 1.0})),
    ])
    .unwrap();
    let res = s.transient(1e-3, Some(0.5e-6), Method::Trap, true).unwrap();
    let v = res.v("a").unwrap();
    let cross: Vec<f64> = (0..v.len() - 1)
        .filter(|&k| v[k] > 0.0 && v[k + 1] <= 0.0)
        .map(|k| res.t[k])
        .collect();
    let period = (cross.last().unwrap() - cross[0]) / (cross.len() - 1) as f64;
    assert!(close(
        period,
        2.0 * std::f64::consts::PI * (l * c).sqrt(),
        0.01
    ));
    let peak = v.iter().fold(0.0f64, |a, b| a.max(b.abs()));
    assert!(close(peak, 1.0, 0.02));
}

#[test]
fn pico_da_senoide() {
    let mut s = Simulator::new(vec![
        prim(
            "V",
            "V1",
            &["a", "0"],
            json!({"wave": {"type": "sine", "amplitude": 2, "freq": 50}}),
        ),
        prim("R", "R1", &["a", "0"], json!({"R": 1})),
    ])
    .unwrap();
    let res = s
        .transient(20e-3, Some(50e-6), Method::Trap, false)
        .unwrap();
    let m = res.v("a").unwrap().into_iter().fold(f64::MIN, f64::max);
    assert!(close(m, 2.0, 1e-3));
}

#[test]
fn queda_do_diodo() {
    let mut s = Simulator::new(vec![
        prim("V", "V1", &["in", "0"], dc(5.0)),
        prim("R", "R1", &["in", "a"], json!({"R": 1e3})),
        prim("D", "D1", &["a", "0"], json!({"IS": 1e-14})),
    ])
    .unwrap();
    let op = s.operating_point(0.0).unwrap();
    let va = op.v("a");
    assert!(0.6 < va && va < 0.75);
    assert!(close(op.i("D1"), (5.0 - va) / 1e3, 1e-4));
    assert!(close(
        op.i("D1"),
        1e-14 * ((va / VT_300K).exp() - 1.0),
        1e-3
    ));
}

#[test]
fn zener_regula() {
    let mut s = Simulator::new(vec![
        prim("V", "V1", &["in", "0"], dc(12.0)),
        prim("R", "R1", &["in", "k"], json!({"R": 470})),
        prim(
            "D",
            "DZ",
            &["0", "k"],
            json!({"IS": 1e-9, "N": 1.5, "BV": 5.1, "IBV": 0.02, "NBV": 1.5}),
        ),
    ])
    .unwrap();
    assert!((s.operating_point(0.0).unwrap().v("k") - 5.1).abs() < 0.1);
}

#[test]
fn bjt_emissor_comum() {
    let mut s = Simulator::new(vec![
        prim("V", "VCC", &["vcc", "0"], dc(12.0)),
        prim("R", "RB", &["vcc", "b"], json!({"R": 1e6})),
        prim("R", "RC", &["vcc", "c"], json!({"R": 2e3})),
        prim("Q", "Q1", &["c", "b", "0"], json!({"BF": 100})),
    ])
    .unwrap();
    let op = s.operating_point(0.0).unwrap();
    let ib = (12.0 - op.v("b")) / 1e6;
    assert!(close(op.i("Q1"), 100.0 * ib, 0.05));
    assert!(8.5 < op.v("c") && op.v("c") < 10.5);
}

#[test]
fn pnp_espelha_npn() {
    let mut s = Simulator::new(vec![
        prim("V", "VEE", &["e", "0"], dc(12.0)),
        prim("R", "RB", &["b", "0"], json!({"R": 1e6})),
        prim("R", "RC", &["c", "0"], json!({"R": 2e3})),
        prim(
            "Q",
            "Q1",
            &["c", "b", "e"],
            json!({"type": "pnp", "BF": 100}),
        ),
    ])
    .unwrap();
    let vc = s.operating_point(0.0).unwrap().v("c");
    assert!(1.5 < vc && vc < 3.5);
}

#[test]
fn mosfet_regioes() {
    let run = |vg: f64, rd: f64| {
        let mut s = Simulator::new(vec![
            prim("V", "VDD", &["vdd", "0"], dc(10.0)),
            prim("V", "VG", &["g", "0"], dc(vg)),
            prim("R", "RD", &["vdd", "d"], json!({"R": rd})),
            prim("M", "M1", &["d", "g", "0"], json!({"VTO": 2, "KP": 1e-3})),
        ])
        .unwrap();
        s.operating_point(0.0).unwrap().v("d")
    };
    assert!((run(4.0, 1e3) - 8.0).abs() < 1e-3);
    assert!(run(10.0, 10e3) < 0.2);
    assert!((run(1.0, 1e3) - 10.0).abs() < 1e-3);
}

#[test]
fn amplificador_vcvs() {
    let mut s = Simulator::new(vec![
        prim("V", "V1", &["in", "0"], dc(0.5)),
        prim("E", "E1", &["out", "0", "in", "0"], json!({"gain": 4})),
        prim("R", "RL", &["out", "0"], json!({"R": 1e3})),
    ])
    .unwrap();
    assert!(close(s.operating_point(0.0).unwrap().v("out"), 2.0, 1e-6));
}

#[test]
fn chave_ao_vivo() {
    let mut s = Simulator::new(vec![
        prim("V", "V1", &["a", "0"], dc(5.0)),
        prim("SW", "S1", &["a", "b"], json!({"closed": 0})),
        prim("R", "R1", &["b", "0"], json!({"R": 1e3})),
    ])
    .unwrap();
    s.start_transient(false).unwrap();
    s.step(1e-4, Method::Trap).unwrap();
    assert!(s.voltage("b").unwrap() < 1e-3);
    s.set_param("S1", "closed", json!(1)).unwrap();
    s.step(1e-4, Method::Trap).unwrap();
    assert!(close(s.voltage("b").unwrap(), 5.0, 1e-3));
}

#[test]
fn chave_por_tensao_com_histerese() {
    let mut s = Simulator::new(vec![
        prim(
            "V",
            "VC",
            &["c", "0"],
            json!({"wave": {"type": "pwl", "points": [[0, 0], [1, 5], [2, 0]]}}),
        ),
        prim("V", "V1", &["a", "0"], dc(1.0)),
        prim(
            "VSW",
            "S",
            &["a", "b", "c", "0"],
            json!({"VT": 2.5, "VH": 1.0, "RON": 1e-3, "ROFF": 1e9}),
        ),
        prim("R", "R", &["b", "0"], json!({"R": 1e3})),
    ])
    .unwrap();
    let res = s.transient(2.0, Some(0.01), Method::Trap, false).unwrap();
    let (vb, vc) = (res.v("b").unwrap(), res.v("c").unwrap());
    let first = vb.iter().position(|v| *v > 0.5).unwrap();
    let last = vb.iter().rposition(|v| *v > 0.5).unwrap();
    assert!((vc[first] - 3.5).abs() < 0.06, "{}", vc[first]);
    assert!((vc[last] - 1.5).abs() < 0.06, "{}", vc[last]);
}

#[test]
fn fontes_em_paralelo_sao_avisadas() {
    let mut s = Simulator::new(vec![
        prim("V", "V1", &["a", "0"], dc(5.0)),
        prim("V", "V2", &["a", "0"], dc(3.0)),
    ])
    .unwrap();
    assert!(s.operating_point(0.0).is_err());
}

#[test]
fn estado_passa_entre_reconstrucoes() {
    let prims = vec![
        prim("V", "V1", &["in", "0"], dc(5.0)),
        prim("R", "R1", &["in", "out"], json!({"R": 1e3})),
        prim("C", "C1", &["out", "0"], json!({"C": 1e-6})),
    ];
    let mut a = Simulator::new(prims.clone()).unwrap();
    a.start_transient(true).unwrap();
    a.advance_to(1e-3, 1e-5, Method::Trap).unwrap();
    let st = a.export_state();
    let mut b = Simulator::new(prims).unwrap();
    b.import_state(&st);
    b.step(1e-5, Method::Trap).unwrap();
    a.step(1e-5, Method::Trap).unwrap();
    assert!(close(
        b.voltage("out").unwrap(),
        a.voltage("out").unwrap(),
        1e-9
    ));
}

fn clock(period: f64) -> serde_json::Value {
    json!({"wave": {"type": "pulse", "v1": 0.0, "v2": 5.0, "delay": period / 2.0, "rise": 1e-8, "fall": 1e-8, "width": period / 2.0, "period": period}})
}
fn logic(name: &str, func: &str, nodes: &[&str]) -> Prim {
    prim("LOGIC", name, nodes, json!({"func": func, "VDD": 5.0}))
}

#[test]
fn portas_em_cadeia_no_ponto_de_operacao() {
    // NOT -> NOT -> NAND(a, b) com a = 1: precisa repetir até as saídas pararem
    let mut s = Simulator::new(vec![
        prim("V", "Va", &["a", "0"], dc(5.0)),
        logic("U1", "not", &["a", "n1"]),
        logic("U2", "not", &["n1", "n2"]),
        logic("U3", "nand", &["a", "n2", "y"]),
        prim("R", "RL", &["y", "0"], json!({"R": 10e3})),
    ])
    .unwrap();
    let op = s.operating_point(0.0).unwrap();
    assert!(op.v("n2") > 4.9);
    assert!(op.v("y") < 0.1, "{}", op.v("y"));
}

#[test]
fn contador_e_flip_flop_t_dividem_o_clock() {
    let per = 1e-3;
    let mut s = Simulator::new(vec![
        prim("V", "Vclk", &["clk", "0"], clock(per)),
        prim("V", "Vt", &["t", "0"], dc(5.0)),
        prim("V", "Vr", &["rst", "0"], dc(0.0)),
        logic("U1", "counter4", &["clk", "rst", "q0", "q1", "q2", "q3"]),
        logic("U2", "tff", &["t", "clk", "tq", "tqn"]),
        logic("U3", "dff", &["tqn", "clk", "dq", "dqn"]),
        logic("U4", "jkff", &["t", "t", "clk", "jq", "jqn"]),
    ])
    .unwrap();
    s.start_transient(true).unwrap();
    // 5 subidas do clock (em 0.5, 1.5, 2.5, 3.5, 4.5 ms)
    s.advance_to(5.2e-3, 2e-5, Method::Trap).unwrap();
    let bits: Vec<bool> = ["q0", "q1", "q2", "q3"]
        .iter()
        .map(|n| s.voltage(n).unwrap() > 2.5)
        .collect();
    assert_eq!(bits, vec![true, false, true, false], "contagem 5");
    assert!(s.voltage("tq").unwrap() > 2.5, "T: 5 inversões");
    assert!(s.voltage("jq").unwrap() > 2.5, "JK com J=K=1 inverte");
    assert!(s.voltage("tqn").unwrap() < 2.5);
}

#[test]
fn transformador_divide_a_tensao_pela_relacao_de_espiras() {
    // 10:1, primário em 10 V de pico a 60 Hz, secundário com 1 kΩ
    let lp = 10.0;
    let mut s = Simulator::new(vec![
        prim(
            "V",
            "Vp",
            &["p", "0"],
            json!({"wave": {"type": "sine", "amplitude": 10.0, "freq": 60.0}}),
        ),
        prim(
            "XFMR",
            "T1",
            &["p", "0", "s", "0"],
            json!({"L1": lp, "L2": lp / 100.0, "k": 0.999}),
        ),
        prim("R", "RL", &["s", "0"], json!({"R": 1e3})),
    ])
    .unwrap();
    let res = s
        .transient(50e-3, Some(20e-6), Method::Trap, false)
        .unwrap();
    let v = res.v("s").unwrap();
    let peak = res
        .t
        .iter()
        .zip(&v)
        .filter(|(t, _)| **t > 20e-3)
        .map(|(_, v)| v.abs())
        .fold(0.0, f64::max);
    assert!((peak - 1.0).abs() < 0.05, "pico no secundário {peak}");
    // DC não passa
    let mut s = Simulator::new(vec![
        prim("V", "Vp", &["p", "0"], dc(5.0)),
        prim("R", "Rp", &["p", "a"], json!({"R": 10.0})),
        prim(
            "XFMR",
            "T1",
            &["a", "0", "s", "0"],
            json!({"L1": lp, "L2": lp / 100.0, "k": 0.999}),
        ),
        prim("R", "RL", &["s", "0"], json!({"R": 1e3})),
    ])
    .unwrap();
    assert!(s.operating_point(0.0).unwrap().v("s").abs() < 1e-6);
}

#[test]
fn ne555_astavel_na_frequencia_da_formula() {
    // f = 1,44 / ((R1 + 2·R2)·C) = 1,44 / (30 kΩ · 1 µF) ≈ 48 Hz
    let (r1, r2, c) = (10e3, 10e3, 1e-6);
    let mut s = Simulator::new(vec![
        prim("V", "Vcc", &["vcc", "0"], dc(9.0)),
        prim("R", "R1", &["vcc", "dis"], json!({"R": r1})),
        prim("R", "R2", &["dis", "thr"], json!({"R": r2})),
        prim("C", "C1", &["thr", "0"], json!({"C": c})),
        prim("C", "Ccv", &["cv", "0"], json!({"C": 10e-9})),
        prim(
            "TIMER555",
            "U1",
            &["0", "thr", "out", "vcc", "cv", "thr", "dis", "vcc"],
            json!({}),
        ),
        prim("R", "RL", &["out", "0"], json!({"R": 10e3})),
    ])
    .unwrap();
    let res = s.transient(0.3, Some(20e-6), Method::Trap, false).unwrap();
    let v = res.v("out").unwrap();
    let rises: Vec<f64> = (1..v.len())
        .filter(|&k| v[k - 1] < 3.0 && v[k] >= 3.0)
        .map(|k| res.t[k])
        .collect();
    assert!(rises.len() >= 6, "{rises:?}");
    let n = rises.len() - 1;
    let f = (n - 1) as f64 / (rises[n] - rises[1]);
    let expected = 1.44 / ((r1 + 2.0 * r2) * c);
    assert!(
        (f - expected).abs() / expected < 0.08,
        "f = {f}, esperado {expected}"
    );
}

#[test]
fn servo_segue_a_largura_do_pulso() {
    let mut s = Simulator::new(vec![
        prim("V", "Vs", &["sig", "0"], json!({"wave": {"type": "pulse", "v1": 0.0, "v2": 5.0, "delay": 1e-3, "rise": 1e-6, "fall": 1e-6, "width": 1.5e-3, "period": 20e-3}})),
        prim("V", "Vcc", &["vcc", "0"], dc(5.0)),
        prim("SERVO", "M1", &["sig", "vcc", "0"], json!({})),
    ])
    .unwrap();
    s.start_transient(true).unwrap();
    s.advance_to(45e-3, 10e-6, Method::Trap).unwrap();
    let a = s
        .element("M1")
        .unwrap()
        .as_any()
        .downcast_ref::<extra::Servo>()
        .unwrap()
        .angle;
    assert!((a - 90.0).abs() < 3.0, "{a}");
}

#[test]
fn decodificador_bcd_e_flip_flop_com_preset() {
    let hi = |n: &str| prim("V", &format!("V{n}"), &[n, "0"], dc(5.0));
    let lo = |n: &str| prim("V", &format!("V{n}"), &[n, "0"], dc(0.0));
    let mut s = Simulator::new(vec![
        lo("a0"),
        hi("b0"),
        lo("c0"),
        lo("d0"),
        hi("lt"),
        hi("bi"),
        lo("le"),
        logic(
            "U1",
            "bcd7seg",
            &[
                "a0", "b0", "c0", "d0", "lt", "bi", "le", "sa", "sb", "sc", "sd", "se", "sf", "sg",
            ],
        ),
        lo("dd"),
        lo("ck"),
        lo("pre"),
        hi("clr"),
        logic("U2", "dffsr", &["dd", "ck", "pre", "clr", "q", "qn"]),
    ])
    .unwrap();
    let op = s.operating_point(0.0).unwrap();
    // 2 = segmentos a, b, d, e, g
    let segs: String = ["sa", "sb", "sc", "sd", "se", "sf", "sg"]
        .iter()
        .zip("abcdefg".chars())
        .filter(|(n, _)| op.v(n) > 2.5)
        .map(|(_, c)| c)
        .collect();
    assert_eq!(segs, "abdeg");
    assert!(op.v("q") > 4.9 && op.v("qn") < 0.1);
}
