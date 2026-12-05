//! The Lane-Emden polytrope of stars and gas giants (mat §5.9: `DOTS/PolytropeSystem.cs`). It does not set the
//! radius; `TemperatureSystem` reads its core temperature (`layers[0]`) and, for gas giants, `AtmosphereHeight` and
//! `AtmosphereDensity` for the surface heat capacity (therm §5.3).

use super::hydrostatic::{determine_celestial_type, shell_moment_of_inertia};
use super::phases::evaluate_phase_diagram;
use super::radius::radius_from_volume;
use super::{
    cs_compare, material, math_clamp, math_lerp, CelestialType, MaterialBucket, PhaseEnum, Polytrope, PolytropeLayer,
    FOUR_PI_F, INV_NUM_LAYERS,
};

/// `PolytropeSystem.OnUpdate`'s `layerCount`.
const LAYER_COUNT: usize = 20;
/// The polytropic indices (`Polytrope.cs`).
const GAS_GIANT_INDEX: f64 = 1.666;
const STAR_INDEX: f64 = 3.0;

/// mat §5.9: `SolveLaneEmden(n, 0.001, 100)`: θ(z) as f32 from z = 0.001 until θ < 0; returns `(θ, zStar)`. US builds
/// the two tables once at start-up; the port solves the one a recompute needs (the same numbers).
pub(crate) fn solve_lane_emden(n: f64) -> (Vec<f32>, f64) {
    let (dz, z_max) = (0.001, 100.0);
    let mut theta = 1.0;
    let mut dtheta = 0.0;
    let mut z: f64 = 0.001;
    let mut out = Vec::new();
    while theta >= 0.0 && z < z_max {
        out.push(theta as f32);
        let d2 = -2.0 / z * dtheta - f64::powf(theta, n);
        dtheta += d2 * dz;
        theta += dtheta * dz;
        z += dz;
    }
    (out, z)
}

/// mat §5.9: `Equations.Sphere.Volume(r) = π 4 (r³ 0.3333333333)` (the truncated third).
fn sphere_volume(r: f64) -> f64 {
    std::f64::consts::PI * 4.0 * (r * r * r * 0.3333333333)
}

/// mat §5.9: `Shell.Mass(ri, ro, ρ) = FOURPI_F ri² (ro - ri) ρ` (a thin shell at the inner radius).
fn shell_mass(inner: f64, outer: f64, density: f64) -> f64 {
    FOUR_PI_F * inner * inner * (outer - inner) * density
}

/// mat §5.9: `Planet.CoreTemperature(R, ρ) = 5700 (R 0.001 / 6378)^0.91 (ρ / 5513)^0.65`.
pub(crate) fn core_temperature(radius: f64, density: f64) -> f64 {
    let km = radius * 0.001;
    5700.0 * (km / 6378.0).powf(0.91) * (density / 5513.0).powf(0.65)
}

/// mat §5.9: `RelativeError(a, b)`.
fn relative_error(a: f64, b: f64) -> f64 {
    if a == 0.0 {
        return b.abs();
    }
    if b == 0.0 {
        return a.abs();
    }
    (b - a).abs() / a.abs()
}

/// mat §5.9: `ValidFor`: the layers still fit within 0.1 % in radius and mean density.
fn valid_for(radius: f64, density: f64, average_density: f64, layers: &[PolytropeLayer]) -> bool {
    let Some(top) = layers.last() else { return false };
    relative_error(radius, top.radius as f64) <= 0.001 && relative_error(density, average_density) <= 0.001
}

/// mat §5.9: `IndexAtPressure`: the last layer from the top (the final one excluded) above the pressure, interpolated
/// and clamped to `[k, k + 1 - 1e-6]`.
fn index_at_pressure(target: f64, layers: &[PolytropeLayer]) -> f64 {
    let mut k = 0;
    for i in (0..layers.len() - 1).rev() {
        if layers[i].pressure as f64 > target {
            k = i;
            break;
        }
    }
    let k1 = k + 1;
    let dp = (layers[k1].pressure - layers[k].pressure) as f64;
    math_clamp(k as f64 + (target - layers[k].pressure as f64) / dp, k as f64, k1 as f64 - 1E-06)
}

/// mat §5.9: `PressureAtIndex` (an f32 lerp, `(float)` fraction).
fn pressure_at_index(layers: &[PolytropeLayer], findex: f64) -> f64 {
    let k = findex as usize;
    let s = (findex - k as f64) as f32;
    (layers[k].pressure + s * (layers[k + 1].pressure - layers[k].pressure)) as f64
}

/// mat §5.9: `DensityAtIndex` (an f32 lerp).
fn density_at_index(layers: &[PolytropeLayer], findex: f64) -> f64 {
    let k = findex as usize;
    let s = (findex - k as f64) as f32;
    (layers[k].density + s * (layers[k + 1].density - layers[k].density)) as f64
}

/// mat §5.9: `RadiusAtPressure` (an f64 lerp).
fn radius_at_pressure(target: f64, layers: &[PolytropeLayer]) -> f64 {
    let f = index_at_pressure(target, layers);
    let k = f as usize;
    math_lerp(layers[k].radius as f64, layers[k + 1].radius as f64, f - k as f64)
}

/// mat §5.9: one layer from the Lane-Emden table (`layer[i] = (R j / len, ρc θ^n, Pc θ^(n+1), Tc θ^(n/3))`, f32).
fn layer_from_solution(
    radius: f64,
    j: usize,
    len: usize,
    theta: f32,
    rho_c: f64,
    p_c: f64,
    t_c: f64,
    n: f64,
) -> PolytropeLayer {
    let theta = theta as f64;
    PolytropeLayer {
        radius: (radius * j as f64 / len as f64) as f32,
        density: (rho_c * theta.powf(n)) as f32,
        pressure: (p_c * theta.powf(n + 1.0)) as f32,
        temperature: (t_c * theta.powf(n / 3.0)) as f32,
        ..Default::default()
    }
}

/// mat §5.9: `PolytropeJob.Execute` for one body.
pub(crate) fn polytrope_job(p: &mut Polytrope, mass: f64, radius: f64, gas_thickness: f64, g: f64) {
    let ty = determine_celestial_type(mass, radius, gas_thickness, g);
    if ty != CelestialType::Star && ty != CelestialType::GasGiant {
        p.layers.clear();
        return;
    }
    let rho_mean = mass / sphere_volume(radius);
    if valid_for(radius, rho_mean, p.average_density, &p.layers) {
        return;
    }
    let n = if ty == CelestialType::GasGiant { GAS_GIANT_INDEX } else { STAR_INDEX };
    let (solution, z_star) = solve_lane_emden(n);
    let len = solution.len();
    let h = z_star / len as f64;
    let dtheta = (solution[len - 1] - solution[len - 2]) as f64 / h;
    let rho_c = rho_mean * z_star / (-3.0 * dtheta);
    let p_c = g * mass * mass / radius.powf(4.0) * 1.0 / (FOUR_PI_F * (n + 1.0) * dtheta * dtheta);
    let t_c = if n == STAR_INDEX {
        let beta = 0.999;
        let mu = 0.0005988023952095809;
        ((1.0 - beta) / beta * 3.0 * 8.3144621 / (mu * 7.565767381646406E-16) * rho_c).powf(1.0 / 3.0)
    } else {
        core_temperature(radius, rho_mean)
    };
    let extra = if n == GAS_GIANT_INDEX { LAYER_COUNT } else { 0 };
    let count = LAYER_COUNT + 1 + extra;
    // `ResizeUninitialized`: every entry below is written (material and phase are `AssignLayerMaterialsJob`'s).
    p.layers.resize(count, PolytropeLayer::default());
    for i in 0..LAYER_COUNT {
        let j = i * (len - extra - 1) / LAYER_COUNT;
        let l = layer_from_solution(radius, j, len, solution[j], rho_c, p_c, t_c, n);
        let slot = &mut p.layers[i];
        (slot.radius, slot.density, slot.pressure, slot.temperature) = (l.radius, l.density, l.pressure, l.temperature);
    }
    for k in 0..extra {
        let j = len - extra + k;
        let l = layer_from_solution(radius, j, len, solution[j], rho_c, p_c, t_c, n);
        let slot = &mut p.layers[LAYER_COUNT + k];
        (slot.radius, slot.density, slot.pressure, slot.temperature) = (l.radius, l.density, l.pressure, l.temperature);
    }
    let last = count - 1;
    let top = 2.0 * p.layers[last - 1].radius - p.layers[last - 2].radius;
    let slot = &mut p.layers[last];
    (slot.density, slot.pressure, slot.temperature, slot.radius) = (0.0, 0.0, 0.0, top);
    let mut total_mass = 0.0;
    let mut inertia = 0.0;
    for k in 0..count - 1 {
        let inner = p.layers[k].radius as f64;
        let outer = p.layers[k + 1].radius as f64;
        let shell = shell_mass(inner, outer, p.layers[k].density as f64);
        total_mass += shell;
        inertia += shell_moment_of_inertia(inner, outer, shell);
    }
    // quirk kept (mat §5.9): the first shell from radius 0 has zero mass in `TotalMass` (thin-shell formula).
    p.total_mass = total_mass;
    p.moment_of_inertia = inertia;
    p.average_density = rho_mean;
    p.layers_dirty = true;
    if extra > 0 {
        let layers = &p.layers;
        let p0 = 101325.0;
        let r_atm = radius_at_pressure(p0, layers);
        let r_scale = radius_at_pressure(p0 / 2.7182817459106445, layers);
        let atmosphere_height = layers[count - 2].radius as f64 - r_atm;
        let f = index_at_pressure(p0, layers);
        let k0 = f as usize;
        let mut atmosphere_mass = 0.0;
        for l in k0..count - 1 {
            let inner = if l == k0 {
                math_lerp(layers[l].radius as f64, layers[l + 1].radius as f64, f - k0 as f64)
            } else {
                layers[l].radius as f64
            };
            atmosphere_mass += shell_mass(inner, layers[l + 1].radius as f64, layers[l].density as f64);
        }
        let x = (1.0 + 1.0 / n) * pressure_at_index(layers, f) / density_at_index(layers, f);
        let atmosphere_density = density_at_index(layers, f);
        p.atmosphere_height = atmosphere_height;
        p.atmosphere_scale_height = r_scale - r_atm;
        p.atmosphere_mass = atmosphere_mass;
        p.atmosphere_density = atmosphere_density;
        p.atmosphere_speed_of_sound = x.sqrt();
    }
}

/// mat §5.9: `AssignLayerMaterialsJob.Execute` (when `LayersDirty`): each layer's material from the cumulative
/// uncompressed radii of the buckets of at least `InvNumLayers × M` (densest first), its phase from mat §5.1.
pub(crate) fn assign_layer_materials(p: &mut Polytrope, buckets: &[MaterialBucket], mass: f64) {
    if p.layers.is_empty() || buckets.is_empty() || !p.layers_dirty {
        return;
    }
    p.layers_dirty = false;
    let threshold = INV_NUM_LAYERS * mass;
    let mut entries: Vec<(i32, f64, f64)> = buckets
        .iter()
        .filter(|b| !(b.mass < threshold))
        .filter_map(|b| material(b.material_id).map(|m| (b.material_id, b.mass, m.extended.reference_density_solid)))
        .collect();
    // `MaterialEntry.CompareTo`: ReferenceDensity descending.
    entries.sort_by(|a, b| cs_compare(b.2, a.2));
    let mut volume = 0.0;
    let radii: Vec<f64> = entries
        .iter()
        .map(|e| {
            volume += e.1 / e.2;
            radius_from_volume(volume)
        })
        .collect();
    let top = p.layers[p.layers.len() - 1].radius as f64;
    let uncompressed = radii.last().copied().unwrap_or(0.0);
    for layer in &mut p.layers {
        if entries.is_empty() {
            layer.material_id = 0;
            layer.phase = PhaseEnum::Solid;
            continue;
        }
        let r = if uncompressed > 0.0 && top > 0.0 { layer.radius as f64 * uncompressed / top } else { 0.0 };
        let index = radii.iter().position(|&rk| r <= rk).unwrap_or(entries.len() - 1);
        layer.material_id = entries[index].0;
        layer.phase = match material(layer.material_id) {
            Some(m) => evaluate_phase_diagram(layer.pressure as f64, layer.temperature as f64, &m.params),
            None => PhaseEnum::Solid,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::config::G_LITERAL;
    use crate::usim::materials::{HELIUM, HYDROGEN, SILICATE};

    #[test]
    fn lane_emden_first_zero() {
        // mat §5.9: n = 3 has its first zero at z1 = 6.89685 (the Eddington standard model); the Euler table stops
        // within a step or two of it.
        let (sol, z) = solve_lane_emden(3.0);
        assert!((z - 6.89685).abs() < 0.01, "{z}");
        assert_eq!(sol[0], 1.0);
        assert_eq!(sol.len(), ((z - 0.001) / 0.001).round() as usize);
    }

    #[test]
    fn gas_giant_layers_and_atmosphere() {
        // mat §5.9 for a Jupiter: 41 layers (20 + 20 near the top + the extrapolated last), the core temperature from
        // `Planet.CoreTemperature(R, ρ̄)`, a 1-atm level below the top, and no recompute while R and ρ̄ hold.
        let (m, r) = (1.898e27, 6.9911e7);
        let mut p = Polytrope::default();
        polytrope_job(&mut p, m, r, 2e7, G_LITERAL);
        assert_eq!(p.layers.len(), 41);
        let rho = m / sphere_volume(r);
        assert_eq!(p.layers[0].temperature, core_temperature(r, rho) as f32);
        assert_eq!(p.layers[0].radius, 0.0);
        assert_eq!(p.layers[40].density, 0.0);
        assert_eq!(p.layers[40].radius, 2.0 * p.layers[39].radius - p.layers[38].radius);
        assert!(p.layers.windows(2).all(|w| w[1].radius > w[0].radius));
        assert!(p.total_mass > 0.5 * m && p.total_mass < 1.5 * m, "{}", p.total_mass);
        assert!(p.atmosphere_height > 0.0 && p.atmosphere_scale_height > 0.0 && p.atmosphere_density > 0.0);
        assert!(p.atmosphere_speed_of_sound.is_finite() && p.layers_dirty);
        assert_eq!(p.average_density, rho);
        let before = p.clone();
        polytrope_job(&mut p, m, r * 1.0002, 2e7, G_LITERAL);
        assert_eq!(p, before, "within 0.1 %: the layers stay");
        // Materials: hydrogen fills the envelope, silicate the centre (uncompressed radii, densest first).
        let buckets = vec![
            MaterialBucket { material_id: HYDROGEN, mass: 0.8 * m, ..Default::default() },
            MaterialBucket { material_id: HELIUM, mass: 0.15 * m, ..Default::default() },
            MaterialBucket { material_id: SILICATE, mass: 0.05 * m, ..Default::default() },
        ];
        assign_layer_materials(&mut p, &buckets, m);
        assert!(!p.layers_dirty);
        assert_eq!(p.layers[0].material_id, SILICATE);
        assert_eq!(p.layers[40].material_id, HYDROGEN);
        assert_ne!(p.layers[0].phase, PhaseEnum::None);
    }

    #[test]
    fn star_and_planet() {
        // mat §5.9: a star gets 21 layers and the radiation-pressure core temperature; a planet's layers are cleared.
        let mut p = Polytrope::default();
        polytrope_job(&mut p, 1.989e30, 6.957e8, 0.0, G_LITERAL);
        assert_eq!(p.layers.len(), 21);
        assert!(p.layers[0].temperature > 1e6, "{}", p.layers[0].temperature);
        assert_eq!(p.atmosphere_height, 0.0);
        polytrope_job(&mut p, 5.97e24, 6.371e6, 0.0, G_LITERAL);
        assert!(p.layers.is_empty());
    }
}
