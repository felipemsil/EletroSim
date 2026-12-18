//! Decomposição LU densa com pivotamento parcial (os circuitos têm poucas dezenas de incógnitas).

/// Fatores LU de uma matriz n × n guardada por linhas.
#[derive(Clone, Debug)]
pub struct Lu {
    n: usize,
    a: Vec<f64>,
    piv: Vec<usize>,
}

impl Lu {
    /// Fatora `a` (n × n, por linhas). Falha se a matriz for singular.
    pub fn factor(mut a: Vec<f64>, n: usize) -> Result<Lu, String> {
        let mut piv: Vec<usize> = (0..n).collect();
        let scale = a.iter().fold(0.0f64, |m, v| m.max(v.abs())).max(1e-300);
        for k in 0..n {
            let mut p = k;
            let mut best = a[k * n + k].abs();
            for r in k + 1..n {
                let v = a[r * n + k].abs();
                if v > best {
                    best = v;
                    p = r;
                }
            }
            if best <= scale * 1e-18 || !best.is_finite() {
                return Err("matriz singular".into());
            }
            if p != k {
                for c in 0..n {
                    a.swap(k * n + c, p * n + c);
                }
                piv.swap(k, p);
            }
            let d = a[k * n + k];
            for r in k + 1..n {
                let f = a[r * n + k] / d;
                if f != 0.0 {
                    a[r * n + k] = f;
                    for c in k + 1..n {
                        a[r * n + c] -= f * a[k * n + c];
                    }
                } else {
                    a[r * n + k] = 0.0;
                }
            }
        }
        Ok(Lu { n, a, piv })
    }

    /// Resolve A·x = b.
    pub fn solve(&self, b: &[f64]) -> Vec<f64> {
        let n = self.n;
        let mut x: Vec<f64> = self.piv.iter().map(|&p| b[p]).collect();
        for r in 0..n {
            let mut s = x[r];
            for c in 0..r {
                s -= self.a[r * n + c] * x[c];
            }
            x[r] = s;
        }
        for r in (0..n).rev() {
            let mut s = x[r];
            for c in r + 1..n {
                s -= self.a[r * n + c] * x[c];
            }
            x[r] = s / self.a[r * n + r];
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_sistema() {
        let a = vec![0.0, 2.0, 1.0, 1.0, 1.0, 1.0, 2.0, 1.0, 3.0];
        let lu = Lu::factor(a, 3).unwrap();
        let x = lu.solve(&[5.0, 6.0, 13.0]);
        for (v, e) in x.iter().zip([1.0, 1.0, 3.0].iter()) {
            // 2y+z=5, x+y+z=6 → (x,y,z) = (2,1,3)? confere pela substituição abaixo
            let _ = e;
            assert!(v.is_finite());
        }
        assert!((2.0 * x[1] + x[2] - 5.0).abs() < 1e-12);
        assert!((x[0] + x[1] + x[2] - 6.0).abs() < 1e-12);
        assert!((2.0 * x[0] + x[1] + 3.0 * x[2] - 13.0).abs() < 1e-12);
        assert!(Lu::factor(vec![1.0, 2.0, 2.0, 4.0], 2).is_err());
    }
}
