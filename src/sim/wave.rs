//! Formas de onda das fontes independentes (`dc`, `sine`, `pulse`, `pwl`).
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Wave {
    Dc(f64),
    Sine {
        amplitude: f64,
        freq: f64,
        offset: f64,
        phase: f64,
        delay: f64,
        damping: f64,
    },
    Pulse {
        v1: f64,
        v2: f64,
        delay: f64,
        rise: f64,
        fall: f64,
        width: f64,
        period: f64,
    },
    Pwl(Vec<(f64, f64)>),
}

/// Número de um campo JSON (aceita texto numérico, como "5" ou "1k").
pub fn num(v: Option<&Value>, default: f64) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(default),
        Some(Value::String(s)) => crate::units::parse_value(s).unwrap_or(default),
        Some(Value::Bool(b)) => f64::from(*b as u8),
        _ => default,
    }
}

impl Wave {
    pub fn from_json(w: &Value) -> Result<Wave, String> {
        let g = |k: &str, d: f64| num(w.get(k), d);
        let kind = w.get("type").and_then(Value::as_str).unwrap_or("dc");
        Ok(match kind {
            "dc" => Wave::Dc(g("value", 0.0)),
            "sine" => Wave::Sine {
                amplitude: g("amplitude", 1.0),
                freq: g("freq", 1e3),
                offset: g("offset", 0.0),
                phase: g("phase", 0.0),
                delay: g("delay", 0.0),
                damping: g("damping", 0.0),
            },
            "pulse" => Wave::Pulse {
                v1: g("v1", 0.0),
                v2: g("v2", 1.0),
                delay: g("delay", 0.0),
                rise: g("rise", 1e-9),
                fall: g("fall", 1e-9),
                width: g("width", 1e-3),
                period: g("period", 0.0),
            },
            "pwl" => {
                let pts = w
                    .get("points")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut out = Vec::new();
                for p in pts {
                    let a = p.as_array().ok_or("pwl: ponto inválido")?;
                    out.push((num(a.first(), 0.0), num(a.get(1), 0.0)));
                }
                if out.is_empty() {
                    out.push((0.0, 0.0));
                }
                Wave::Pwl(out)
            }
            other => return Err(format!("forma de onda desconhecida: {other:?}")),
        })
    }

    pub fn value(&self, t: f64) -> f64 {
        match self {
            Wave::Dc(v) => *v,
            Wave::Sine {
                amplitude,
                freq,
                offset,
                phase,
                delay,
                damping,
            } => {
                let ph = phase.to_radians();
                if t < *delay {
                    return offset + amplitude * ph.sin();
                }
                let tt = t - delay;
                offset
                    + amplitude
                        * (-damping * tt).exp()
                        * (2.0 * std::f64::consts::PI * freq * tt + ph).sin()
            }
            Wave::Pulse {
                v1,
                v2,
                delay,
                rise,
                fall,
                width,
                period,
            } => {
                let tr = rise.max(1e-15);
                let tf = fall.max(1e-15);
                if t < *delay {
                    return *v1;
                }
                let mut tt = t - delay;
                if *period > 0.0 {
                    tt %= period;
                }
                if tt < tr {
                    v1 + (v2 - v1) * tt / tr
                } else if tt < tr + width {
                    *v2
                } else if tt < tr + width + tf {
                    v2 + (v1 - v2) * (tt - tr - width) / tf
                } else {
                    *v1
                }
            }
            Wave::Pwl(pts) => {
                if t <= pts[0].0 {
                    return pts[0].1;
                }
                for w in pts.windows(2) {
                    let ((t0, v0), (t1, v1)) = (w[0], w[1]);
                    if t <= t1 {
                        return if t1 == t0 {
                            v1
                        } else {
                            v0 + (v1 - v0) * (t - t0) / (t1 - t0)
                        };
                    }
                }
                pts[pts.len() - 1].1
            }
        }
    }

    /// Maior passo que ainda desenha bem a forma de onda.
    pub fn max_timestep(&self) -> Option<f64> {
        match self {
            Wave::Sine { freq, .. } => Some(1.0 / (20.0 * freq.max(1e-12))),
            Wave::Pulse { period, .. } if *period > 0.0 => Some(period / 40.0),
            _ => None,
        }
    }

    /// Texto no formato SPICE.
    pub fn spice(&self) -> String {
        use crate::units::fmt_sig as g;
        match self {
            Wave::Dc(v) => format!("DC {}", g(*v, 6)),
            Wave::Sine {
                amplitude,
                freq,
                offset,
                phase,
                delay,
                damping,
            } => format!(
                "SIN({} {} {} {} {} {})",
                g(*offset, 6),
                g(*amplitude, 6),
                g(*freq, 6),
                g(*delay, 6),
                g(*damping, 6),
                g(*phase, 6)
            ),
            Wave::Pulse {
                v1,
                v2,
                delay,
                rise,
                fall,
                width,
                period,
            } => format!(
                "PULSE({} {} {} {} {} {} {})",
                g(*v1, 6),
                g(*v2, 6),
                g(*delay, 6),
                g(*rise, 6),
                g(*fall, 6),
                g(*width, 6),
                g(*period, 6)
            ),
            Wave::Pwl(p) => format!(
                "PWL({})",
                p.iter()
                    .map(|(a, b)| format!("{} {}", g(*a, 6), g(*b, 6)))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        }
    }
}
