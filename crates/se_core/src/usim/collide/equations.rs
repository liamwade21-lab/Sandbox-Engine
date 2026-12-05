//! The maths collisions use from `DOTS/Equations.cs`, `Utilities.cs` and `MathS.cs` (coll §2.2, §6.2), written as US
//! writes it: `Math.PI` in the sphere formulas, the float π of the lens, two sphere-volume formulas, the Holsapple
//! constant with its f32 square root. Fragmentation calls the impact and sphere helpers too.

use glam::{DVec3, Quat};

use crate::usim::config::{math_max, math_min};
use crate::usim::fragment::FragmentVolumeRange;
use crate::usim::materials::{math_clamp, math_lerp};
use crate::usim::spin::math_s_rotate;

/// `Math.PI` (`Sphere.Volume`, `Sphere.Area`).
const PI: f64 = std::f64::consts::PI;
/// The float π the lens formulas and the friction disc write (coll §6.2).
// quirk kept (port guide §6.1): two π variants.
pub(crate) const FLOAT_PI: f64 = 3.1415927410125732;

// ---- Unity.Mathematics and MathS ------------------------------------------------------------------------------------

/// `math.normalize(double3)`: `rsqrt(dot(x, x)) * x` (NaN for the zero vector, as Unity's).
pub(crate) fn normalize(v: DVec3) -> DVec3 {
    v * (1.0 / v.dot(v).sqrt())
}

/// `math.project(a, ontoB)`: `dot(a, b) / dot(b, b) * b`.
pub(crate) fn project(a: DVec3, onto: DVec3) -> DVec3 {
    onto * (a.dot(onto) / onto.dot(onto))
}

/// `math.smoothstep(a, b, x)`: `t = saturate((x - a) / (b - a)); t² (3 - 2t)`.
pub(crate) fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = math_clamp((x - a) / (b - a), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `MathS.Sqr(x)` = `x * x`.
pub(crate) fn sqr(x: f64) -> f64 {
    x * x
}

/// `MathS.Lerp(from, to, value)` (`MathS.cs:156`): clamped.
pub(crate) fn lerp_clamped(from: f64, to: f64, value: f64) -> f64 {
    if value < 0.0 {
        return from;
    }
    if value > 1.0 {
        return to;
    }
    to * value + from * (1.0 - value)
}

/// `Utilities.Scale(value, inLow, inHigh, outLow, outHigh)` with closed edges (`Utilities.cs:989`): the value is
/// clamped into the input window and mapped linearly.
pub(crate) fn utilities_scale(value: f64, in_low: f64, in_high: f64, out_low: f64, out_high: f64) -> f64 {
    let (lo, hi) = if in_low > in_high { (in_high, in_low) } else { (in_low, in_high) };
    let mut value = value;
    if value > hi {
        value = hi;
    }
    if value < lo {
        value = lo;
    }
    if lo == hi {
        return out_low;
    }
    if out_high > out_low {
        return (value - in_low) / (in_high - in_low) * (out_high - out_low) + out_low;
    }
    out_low - (out_low - out_high) * ((value - in_low) / (in_high - in_low))
}

/// `Equations.ClampMagnitude(value, magnitude)` (`DOTS/Equations.cs:1012`).
pub(crate) fn clamp_magnitude(value: DVec3, magnitude: f64) -> DVec3 {
    if value.length_squared() > magnitude * magnitude {
        return normalize(value) * magnitude;
    }
    value
}

// ---- Spheres and lenses (`Equations.Sphere`) --------------------------------------------------------------------------

/// `Equations.Sphere.Volume(r)` = `π 4 (r³ 0.3333333333)` (the truncated third).
// quirk kept (port guide §6.1): `Sphere.Volume` and `Utilities.Volume` differ by 1e-10; each place uses its own.
pub(crate) fn sphere_volume(r: f64) -> f64 {
    PI * 4.0 * (r * r * r * 0.3333333333)
}

/// `Equations.Sphere.Area(r)`.
pub(crate) fn sphere_area(r: f64) -> f64 {
    PI * 4.0 * r * r
}

/// `Equations.Sphere.MomentOfInertia(radius, mass)`.
pub(crate) fn moment_of_inertia(radius: f64, mass: f64) -> f64 {
    0.4 * mass * radius * radius
}

/// `Utilities.Mass(radius, density)` = `density · 4.1887902047863905 · r³` (`Utilities.cs:741`, `:674`).
pub(crate) fn utilities_mass(radius: f64, density: f64) -> f64 {
    density * (4.1887902047863905 * radius.powf(3.0))
}

/// `Equations.Sphere.SurfacePointWorldVelocity(r, ω, q, v)` = `cross(MathS.Rotate(q, ω), r) + v`.
pub(crate) fn surface_point_world_velocity(r: DVec3, angular_velocity: DVec3, orientation: Quat, center: DVec3) -> DVec3 {
    math_s_rotate(orientation, angular_velocity).cross(r) + center
}

/// The five-argument `SurfacePointWorldVelocity(r, ω, radius, q, v)`: `r` scaled to `radius` first.
pub(crate) fn surface_point_world_velocity_at(
    r: DVec3,
    angular_velocity: DVec3,
    radius: f64,
    orientation: Quat,
    center: DVec3,
) -> DVec3 {
    surface_point_world_velocity(normalize(r) * radius, angular_velocity, orientation, center)
}

/// `Equations.Sphere.Lens.HasIntersection`: `|r1 − r2|² < d² < (r1 + r2)²` (false when one is inside the other).
pub(crate) fn lens_has_intersection(p1: DVec3, r1: f64, p2: DVec3, r2: f64) -> bool {
    let d2 = (p1 - p2).length_squared();
    let inner = (r1 - r2).abs();
    let outer = r1 + r2;
    if d2 > inner * inner {
        return d2 < outer * outer;
    }
    false
}

/// `Equations.Sphere.Lens.Center(p1, r1, p2, r2)` (`:576`): through `cos(acos(·))`.
pub(crate) fn lens_center(p1: DVec3, r1: f64, p2: DVec3, r2: f64) -> DVec3 {
    let d = (p1 - p2).length();
    let along = ((r1 * r1 + d * d - r2 * r2) / (2.0 * r1 * d)).acos().cos() * r1;
    p1 + normalize(p2 - p1) * along
}

/// `Equations.Sphere.Lens.Center(p1, r1, p2, r2, distance)`.
pub(crate) fn lens_center_at(p1: DVec3, r1: f64, p2: DVec3, r2: f64, distance: f64) -> DVec3 {
    let along = (r1 * r1 + distance * distance - r2 * r2) / (2.0 * r1 * distance) * r1;
    p1 + normalize(p2 - p1) * along
}

/// `Equations.Sphere.Lens.Radius(r1, r2, distance)`: the radius of the intersection disc.
pub(crate) fn lens_radius(r1: f64, r2: f64, distance: f64) -> f64 {
    let n = (r1 * r1 + distance * distance - r2 * r2) / (2.0 * r1 * distance);
    math_max(1.0 - n * n, 0.0).sqrt() * r1
}

/// `Equations.Sphere.Lens.Volume(r1, r2, distance)`, with the float π.
pub(crate) fn lens_volume(r1: f64, r2: f64, d: f64) -> f64 {
    if d >= r1 + r2 {
        return 0.0;
    }
    FLOAT_PI
        * (r1 + r2 - d).powf(2.0)
        * (d * d + 2.0 * d * r2 - 3.0 * r2 * r2 + 2.0 * d * r1 + 6.0 * r2 * r1 - 3.0 * r1 * r1)
        / (12.0 * d)
}

/// `Equations.Sphere.ArcLengthFromChordLength(R, c)` = `2 asin(c / 2R) R`.
pub(crate) fn arc_length_from_chord_length(sphere_radius: f64, chord: f64) -> f64 {
    2.0 * (chord / (2.0 * sphere_radius)).asin() * sphere_radius
}

// ---- Gravity (`Equations.Physics.Gravity`) ----------------------------------------------------------------------------

/// `Gravity.SurfaceGravityAcceleration(m, r, G)`.
pub(crate) fn surface_gravity_acceleration(mass: f64, radius: f64, g: f64) -> f64 {
    g * mass / (radius * radius)
}

/// `Gravity.EscapeVelocity(M, r, G)`.
pub(crate) fn escape_velocity(mass: f64, radius: f64, g: f64) -> f64 {
    (2.0 * g * mass / radius).sqrt()
}

/// `Gravity.VelocityToReachAltitude(M, r0, r1, G)`; callers pass the default `G = 6.67E-11` where US does.
pub(crate) fn velocity_to_reach_altitude(attractor_mass: f64, initial: f64, final_altitude: f64, g: f64) -> f64 {
    let start = -g * attractor_mass / initial;
    let rise = -g * attractor_mass / final_altitude - start;
    (2.0 * rise).sqrt()
}

/// `Gravity.CriticalSpinRate(m, r, G)` = `sqrt(G m / r³)`.
pub(crate) fn critical_spin_rate(mass: f64, radius: f64, g: f64) -> f64 {
    (g * mass / (radius * radius * radius)).sqrt()
}

/// `Gravity.HolsappleParams.C` (`DOTS/Equations.cs:21-37`), in f64 but with the f32 `math.sqrt(3f)`:
/// 1.7014100887597108 (coll §5.3).
pub(crate) fn holsapple_c() -> f64 {
    const PHI: f64 = 0.7853981852531433;
    const BETA2: f64 = 0.48999999999999994;
    const BETA4: f64 = 0.24009999999999992;
    let sqrt3 = 3.0f32.sqrt() as f64;
    let s = 2.0 * PHI.sin() / (sqrt3 * (3.0 * PHI.sin()));
    BETA2.powf(1.0 / 3.0)
        * (5.0 * (3.0 * s * 1.49 - 2.2503f64.sqrt()) / (3.0 * s * s * 1.49f64.powf(2.0) - 1.0 + BETA2 - BETA4)).sqrt()
}

/// `Gravity.MaxSpinRate(distanceFromAxis, m, ρ, G)` = `max(CriticalSpinRate, C sqrt((κ / sqrt(r)) / ρ) / r)`.
pub(crate) fn max_spin_rate(distance_from_axis: f64, mass: f64, density: f64, g: f64) -> f64 {
    let kappa_term = 225000.0 / distance_from_axis.sqrt();
    let strength = holsapple_c() * (kappa_term / density).sqrt() / distance_from_axis;
    math_max(critical_spin_rate(mass, distance_from_axis, g), strength)
}

/// `Equations.ClampSpinRate(new, current, r, m, ρ, G)` (`:1030`): at most `min(1.2 |current|, 4 MaxSpinRate)`.
pub(crate) fn clamp_spin_rate(new: DVec3, current: DVec3, radius: f64, mass: f64, density: f64, g: f64) -> DVec3 {
    let cap = 4.0 * max_spin_rate(radius, mass, density, g);
    clamp_magnitude(new, math_min(1.2 * current.length(), cap))
}

// ---- Impacts (`Equations.Physics.Impact`, `:345-475`) -----------------------------------------------------------------

/// `Impact.ShockwaveSpeed(v, softness)` = `max(0.8 v, lerp(1480, 5120, softness))`.
pub(crate) fn shockwave_speed(impact_speed: f64, softness: f64) -> f64 {
    math_max(0.8 * impact_speed, math_lerp(1480.0, 5120.0, softness))
}

/// `Impact.EstimatedCraterDiameter(E)` = `765 (E / 4.184e15)^(75/255)`.
pub(crate) fn estimated_crater_diameter(impact_energy: f64) -> f64 {
    765.0 * (impact_energy / 4184000000000000.0).powf(75.0 / 255.0)
}

/// `Impact.EstimatedCraterRadius(mp, rp, ms, rs, v)`, with the literal G.
// quirk kept (port guide §6.1): three `G` variants; the crater uses the literal `6.6740831E-11`.
pub(crate) fn estimated_crater_radius(
    primary_mass: f64,
    primary_radius: f64,
    secondary_mass: f64,
    secondary_radius: f64,
    velocity: f64,
) -> f64 {
    let g = 6.6740831E-11 * primary_mass / (primary_radius * primary_radius);
    let rho_p = primary_mass / sphere_volume(primary_radius);
    let rho_s = secondary_mass / sphere_volume(secondary_radius);
    1.161 * (rho_s / rho_p).powf(0.3333) * (2.0 * secondary_radius).powf(0.78) * velocity.powf(0.44) * g.powf(-0.22)
}

/// `Impact.CriticalSpecificImpactEnergy(rp, ρp)` (frag §5.1).
pub(crate) fn critical_specific_impact_energy(primary_radius: f64, primary_density: f64) -> f64 {
    let x = 100.0 * primary_radius;
    let rho = 0.001 * primary_density;
    let q = 90000000.0 * x.powf(-0.36) + 0.5 * rho * x.powf(1.36);
    0.0001 * q
}

/// `Impact.LargestRemnantMass(M, Q, rp, ρp)` (frag §5.1).
pub(crate) fn largest_remnant_mass(total_mass: f64, specific_energy: f64, primary_radius: f64, primary_density: f64) -> f64 {
    let q_star = critical_specific_impact_energy(primary_radius, primary_density);
    if specific_energy < q_star {
        return total_mass * (-0.5 * (specific_energy / q_star - 1.0) + 0.5);
    }
    let n = specific_energy / q_star;
    let linear = total_mass * (-0.35 * (n - 1.0) + 0.5);
    let tail = 0.008 * n * (-math_min(n * n / 16.0, 40.0)).exp() * total_mass;
    math_max(linear, tail)
}

/// `Impact.TotalFragmentVolume(rp, mp, ms, v)` (frag §5.1).
pub(crate) fn total_fragment_volume(primary_radius: f64, primary_mass: f64, secondary_mass: f64, velocity: f64) -> f64 {
    let rho_p = primary_mass / sphere_volume(primary_radius);
    let total = primary_mass + secondary_mass;
    let specific_energy = 0.5 * secondary_mass * velocity * velocity / total;
    let remnant = largest_remnant_mass(total, specific_energy, primary_radius, rho_p);
    math_max(total - remnant, secondary_mass * (1.0 - secondary_mass / primary_mass)) / rho_p
}

/// `Impact.FragmentDistribution(V, n)`: a uniform range around `V / n` (`n = 0` gives an infinite range, FR T1.5).
pub(crate) fn fragment_distribution(total_fragment_volume: f64, expected_fragment_count: i32) -> FragmentVolumeRange {
    let mean = total_fragment_volume / expected_fragment_count as f64;
    FragmentVolumeRange {
        total_volume: total_fragment_volume,
        min_volume: 0.05 * mean,
        max_volume: 1.95 * mean,
        exponent: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holsapple_c_is_the_f32_sqrt_value() {
        // coll §5.3 and open question 8: 1.7014100887597108.
        assert_eq!(holsapple_c(), 1.7014100887597108);
    }

    #[test]
    fn worked_example_spin_cap() {
        // data/t03/worked_example.txt: 4 MaxSpinRate after frame 1's transfer = 0.004966455554873574.
        let mp = 5.973162492677855e24;
        let rho_p = 5.972e24 / sphere_volume(6.371e6);
        assert_eq!(4.0 * max_spin_rate(6.371e6, mp, rho_p, 6.6740831E-11), 0.004966455554873574);
    }

    #[test]
    fn lens_and_sphere_formulas() {
        // The two sphere volumes differ by 1.0000000827e-10 relative (coll §5.4).
        let r = 1.0e6;
        let ratio = sphere_volume(r) / utilities_mass(r, 1.0);
        assert!(((1.0 - ratio) - 1.0000000827e-10).abs() < 1e-15);
        assert_eq!(lens_volume(1.0, 1.0, 2.0), 0.0);
        assert!(!lens_has_intersection(DVec3::ZERO, 2.0, DVec3::X * 0.5, 1.0), "one inside the other");
        assert!(lens_has_intersection(DVec3::ZERO, 2.0, DVec3::X * 2.5, 1.0));
        assert!(normalize(DVec3::ZERO).is_nan());
        assert_eq!(lerp_clamped(1.0, 3.0, 2.0), 3.0);
        assert_eq!(utilities_scale(1750.0, 1500.0, 2000.0, 0.0, 1.0), 0.5);
        assert_eq!(utilities_scale(900.0, 1500.0, 2000.0, 0.0, 1.0), 0.0);
        assert_eq!(fragment_distribution(1.0, 0).max_volume, f64::INFINITY);
    }
}
