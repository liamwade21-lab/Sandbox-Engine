//! General maths several areas share (`Unity.Mathematics` and `DOTS/Equations.cs`), written as US writes it. It
//! lives here so that no area module depends on another for it (collisions, fragmentation and materials all call it).

use crate::usim::config::{math_max, math_min};

/// `Math.PI` (`Sphere.Volume`).
const PI: f64 = std::f64::consts::PI;

/// `math.smoothstep(a, b, x)`: `t = saturate((x - a) / (b - a)); t² (3 - 2t)`.
pub(crate) fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = math_max(0.0, math_min(1.0, (x - a) / (b - a)));
    t * t * (3.0 - 2.0 * t)
}

/// coll §6.2: `Equations.Sphere.Volume(r)` = `π 4 (r³ 0.3333333333)` (the truncated third).
// quirk kept (port guide §6.1): `Sphere.Volume` and `Utilities.Volume` differ by 1e-10; each place uses its own.
pub(crate) fn sphere_volume(r: f64) -> f64 {
    PI * 4.0 * (r * r * r * 0.3333333333)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothstep_clamps_and_eases() {
        assert_eq!(smoothstep(0.0, 2.0, -1.0), 0.0);
        assert_eq!(smoothstep(0.0, 2.0, 3.0), 1.0);
        assert_eq!(smoothstep(0.0, 2.0, 1.0), 0.5);
        assert_eq!(smoothstep(1800.0, 2000.0, 1900.0), 0.5);
    }

    #[test]
    fn sphere_volume_uses_the_truncated_third() {
        assert_eq!(sphere_volume(1.0), PI * 4.0 * 0.3333333333);
        assert!((sphere_volume(1.0) - 4.0 / 3.0 * PI).abs() > 1e-10);
    }
}
