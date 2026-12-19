//! Modelo de dados do esquemático (independente da interface) e arquivo .esim.
use crate::library::{ComponentDef, Library};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const FILE_VERSION: i64 = 1;
pub const GRID_DEFAULT: i32 = 10;

pub type Point = (i32, i32);

/// Espelha (eixo X) e depois gira no sentido horário (y para baixo).
/// Inverso de `transform_point`: do deslocamento no esquema para as coordenadas do símbolo.
pub fn untransform_point(x: f32, y: f32, rotation: i32, mirror: bool) -> (f32, f32) {
    let (x, y) = match rotation.rem_euclid(360) {
        90 => (y, -x),
        180 => (-x, -y),
        270 => (-y, x),
        _ => (x, y),
    };
    if mirror { (-x, y) } else { (x, y) }
}

pub fn transform_point(x: f32, y: f32, rotation: i32, mirror: bool) -> (f32, f32) {
    let x = if mirror { -x } else { x };
    match rotation.rem_euclid(360) {
        90 => (-y, x),
        180 => (-x, -y),
        270 => (y, -x),
        _ => (x, y),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub ref_: String,
    pub part: String,
    pub x: i32,
    pub y: i32,
    pub rotation: i32,
    pub mirror: bool,
    pub params: BTreeMap<String, String>,
}

impl Instance {
    pub fn pin_positions(&self, cd: &ComponentDef) -> Vec<(String, Point)> {
        cd.pins
            .iter()
            .map(|p| {
                let (dx, dy) = transform_point(p.x as f32, p.y as f32, self.rotation, self.mirror);
                (
                    p.name.clone(),
                    (self.x + dx.round() as i32, self.y + dy.round() as i32),
                )
            })
            .collect()
    }

    pub fn pin_position(&self, cd: &ComponentDef, pin: &str) -> Option<Point> {
        self.pin_positions(cd)
            .into_iter()
            .find(|(n, _)| n == pin)
            .map(|(_, p)| p)
    }

    pub fn to_json(&self) -> Value {
        json!({"ref": self.ref_, "part": self.part, "x": self.x, "y": self.y,
               "rotation": self.rotation, "mirror": self.mirror, "params": self.params})
    }

    pub fn from_json(d: &Value) -> Result<Self, String> {
        let s = |k: &str| {
            d.get(k)
                .and_then(Value::as_str)
                .map(String::from)
                .ok_or_else(|| format!("instância sem '{k}'"))
        };
        let i = |k: &str| d.get(k).and_then(Value::as_f64).map(|v| v as i32);
        Ok(Instance {
            ref_: s("ref")?,
            part: s("part")?,
            x: i("x").ok_or("instância sem 'x'")?,
            y: i("y").ok_or("instância sem 'y'")?,
            rotation: i("rotation").unwrap_or(0),
            mirror: d.get("mirror").and_then(Value::as_bool).unwrap_or(false),
            params: d
                .get("params")
                .and_then(Value::as_object)
                .map(|o| {
                    o.iter()
                        .map(|(k, v)| (k.clone(), crate::library::value_text(v)))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Wire {
    pub points: Vec<Point>,
}

impl Wire {
    pub fn segments(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        self.points.windows(2).map(|w| (w[0], w[1]))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Schematic {
    pub instances: Vec<Instance>,
    pub wires: Vec<Wire>,
    pub settings: Map<String, Value>,
    /// Pasta do arquivo .esim (não é salva): base para caminhos relativos, como o firmware.
    pub base_dir: Option<PathBuf>,
}

impl Schematic {
    pub fn next_ref(&self, prefix: &str) -> String {
        let used: BTreeSet<u64> = self
            .instances
            .iter()
            .filter_map(|i| i.ref_.strip_prefix(prefix))
            .filter(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
            .filter_map(|rest| rest.parse().ok())
            .collect();
        let mut n = 1;
        while used.contains(&n) {
            n += 1;
        }
        format!("{prefix}{n}")
    }

    pub fn add(&mut self, cd: &ComponentDef, x: i32, y: i32) -> &mut Instance {
        let r = self.next_ref(&cd.prefix);
        self.add_full(cd, x, y, 0, false, BTreeMap::new(), Some(r))
    }

    pub fn add_full(
        &mut self,
        cd: &ComponentDef,
        x: i32,
        y: i32,
        rotation: i32,
        mirror: bool,
        params: BTreeMap<String, String>,
        ref_: Option<String>,
    ) -> &mut Instance {
        let mut p = cd.default_params();
        p.extend(params);
        let ref_ = ref_.unwrap_or_else(|| self.next_ref(&cd.prefix));
        self.instances.push(Instance {
            ref_,
            part: cd.id.clone(),
            x,
            y,
            rotation,
            mirror,
            params: p,
        });
        self.instances.last_mut().unwrap()
    }

    pub fn connect(&mut self, points: &[Point]) {
        self.wires.push(Wire {
            points: points.to_vec(),
        });
    }

    pub fn find(&self, ref_: &str) -> Option<&Instance> {
        self.instances.iter().find(|i| i.ref_ == ref_)
    }

    pub fn find_mut(&mut self, ref_: &str) -> Option<&mut Instance> {
        self.instances.iter_mut().find(|i| i.ref_ == ref_)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "format": "eletrosim",
            "version": FILE_VERSION,
            "settings": self.settings,
            "instances": self.instances.iter().map(Instance::to_json).collect::<Vec<_>>(),
            "wires": self.wires.iter().map(|w| json!({"points": w.points.iter().map(|p| [p.0, p.1]).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        })
    }

    pub fn from_json(d: &Value) -> Result<Self, String> {
        if d.get("format").and_then(Value::as_str) != Some("eletrosim") {
            return Err("arquivo não é um projeto EletroSim".into());
        }
        let instances = d
            .get("instances")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(Instance::from_json)
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        let mut wires = Vec::new();
        for w in d
            .get("wires")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let pts = w
                .get("points")
                .and_then(Value::as_array)
                .ok_or("fio sem 'points'")?;
            let points = pts
                .iter()
                .map(|p| {
                    let a = p
                        .as_array()
                        .filter(|a| a.len() >= 2)
                        .ok_or("ponto de fio inválido")?;
                    Ok((
                        a[0].as_f64().unwrap_or(0.0) as i32,
                        a[1].as_f64().unwrap_or(0.0) as i32,
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            wires.push(Wire { points });
        }
        Ok(Schematic {
            instances,
            wires,
            settings: d
                .get("settings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            base_dir: None,
        })
    }

    pub fn to_string_pretty(&self) -> String {
        serde_json::to_string_pretty(&self.to_json()).unwrap_or_default()
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let tmp = path.with_extension("esim.tmp");
        std::fs::write(&tmp, self.to_string_pretty())
            .map_err(|e| format!("não foi possível salvar {}: {e}", path.display()))?;
        std::fs::rename(&tmp, path)
            .map_err(|e| format!("não foi possível salvar {}: {e}", path.display()))?;
        self.base_dir = absolute(path).parent().map(Path::to_path_buf);
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("não foi possível abrir {}: {e}", path.display()))?;
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| format!("{}: JSON inválido: {e}", path.display()))?;
        let mut s = Self::from_json(&v)?;
        s.base_dir = absolute(path).parent().map(Path::to_path_buf);
        Ok(s)
    }

    pub fn missing_parts(&self, lib: &Library) -> Vec<String> {
        let set: BTreeSet<String> = self
            .instances
            .iter()
            .filter(|i| !lib.contains(&i.part))
            .map(|i| i.part.clone())
            .collect();
        set.into_iter().collect()
    }
}

pub fn absolute(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| {
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|d| d.join(p))
                .unwrap_or_else(|_| p.to_path_buf())
        }
    })
}

#[cfg(test)]
mod transform_tests {
    use super::*;
    #[test]
    fn untransform_inverts_transform() {
        for rot in [0, 90, 180, 270] {
            for mirror in [false, true] {
                let (a, b) = transform_point(7.0, -3.0, rot, mirror);
                assert_eq!(
                    untransform_point(a, b, rot, mirror),
                    (7.0, -3.0),
                    "{rot} {mirror}"
                );
            }
        }
    }
}
