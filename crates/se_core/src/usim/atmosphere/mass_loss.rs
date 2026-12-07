//! therm §5.13: `MassLossSystem` (`DOTS/MassLossSystem.cs`): each bucket's escape rate (`ComputeMassLossRateJob`:
//! Jeans escape or hydrodynamic blow-off, plus the stellar wind's share, capped by the gas available), then
//! `ApplyMassLossJob`, which takes it from the buckets and the mass. The lost mass vanishes; `VolatilizationSystem`
//! shows it as gas fragments (frag §5.9).

use glam::DVec3;

use super::{AMU, BOLTZMANN};
use crate::usim::body::Tags;
use crate::usim::config::{math_max, math_min};
use crate::usim::ids::BodyId;
use crate::usim::materials::{material, math_clamp, vapor_pressure, MaterialBucket, PhaseType, INV_NUM_LAYERS};
use crate::usim::maths::maths_smooth_step;
use crate::usim::radiation::{emitters, Emitter};
use crate::usim::surface::untiled_surface_temperature_untrusted;
use crate::usim::world::UsWorld;

/// `Math.PI`.
const PI: f64 = std::f64::consts::PI;

/// `(double)(float)π`.
const PI_F: f64 = 3.1415927410125732;

/// therm §5.13: `ComputeSurfacePressure`: `m g / (4π r²)`, 0 unless every input is above 0.
fn compute_surface_pressure(atmosphere_mass: f64, surface_gravity: f64, radius: f64) -> f64 {
    if !(atmosphere_mass > 0.0) || !(surface_gravity > 0.0) || !(radius > 0.0) {
        return 0.0;
    }
    atmosphere_mass * surface_gravity / (PI * 4.0 * radius * radius)
}

/// therm §5.13: `ComputeScaleHeight`.
fn compute_scale_height(surface_gravity: f64, temperature: f64, molecular_weight: f64) -> f64 {
    let m_g = molecular_weight * AMU * surface_gravity;
    if !(temperature > 0.0) || !(m_g > 0.0) {
        return 0.0;
    }
    BOLTZMANN * temperature / m_g
}

/// `Gravity.EscapeVelocity(M, r, G)`.
fn escape_velocity(mass: f64, radius: f64, g: f64) -> f64 {
    (2.0 * g * mass / radius).sqrt()
}

/// therm §5.13: `ComputeMagnetosphere`: the stand-off radius of a field `B` (gauss) against the wind's pressure.
pub(super) fn compute_magnetosphere(radius: f64, solar_wind_pressure: f64, field: f64) -> f64 {
    if solar_wind_pressure > 0.0 && field != 0.0 {
        let x = field * field * 1E-08 / (1.2566370614359173E-06 * solar_wind_pressure);
        return radius * x.powf(0.166667);
    }
    0.0
}

/// therm §5.13: `ComputeAtmosphereHeight`: where the air falls to 1000 Pa (or a tenth of the surface pressure).
pub(super) fn compute_atmosphere_height(surface_pressure: f64, scale_height: f64) -> f64 {
    if surface_pressure <= 10.0 || scale_height <= 0.0 {
        return 0.0;
    }
    if 1000.0 >= surface_pressure {
        return (0.0 - scale_height) * 0.1f64.ln();
    }
    (0.0 - scale_height) * (1000.0 / surface_pressure).ln()
}

/// What `ComputeStellarWindErosion` reads of the body (therm §5.13).
pub(super) struct WindTarget {
    pub id: BodyId,
    pub radius: f64,
    pub escape_velocity: f64,
    pub position: DVec3,
    pub scale_height: f64,
    pub surface_pressure: f64,
    pub field: f64,
}

/// therm §5.13: `ComputeStellarWindErosion` (`MassLossSystem.cs:312-358`): the wind's mass rate on the body's disc,
/// unless a magnetosphere taller than the air shields it. `stars`: the star list (every emitter with an
/// `NBodyMember`), in chunk order.
pub(super) fn compute_stellar_wind_erosion(t: &WindTarget, stars: &[Emitter], g: f64) -> f64 {
    if t.escape_velocity <= 0.0 || t.radius <= 100000.0 {
        return 0.0;
    }
    let mut rate = 0.0;
    let mut pressure = 0.0;
    let disc = PI_F * t.radius * t.radius;
    for s in stars.iter().filter(|s| s.id != t.id) {
        let d = (t.position - s.position).length();
        if d <= 0.0 {
            continue;
        }
        let wind_speed = if s.radius > 0.0 { escape_velocity(s.mass, s.radius, g) } else { 299792458.0 };
        let wind_density = s.luminosity / 89875517873681760.0 / (PI * 4.0 * d * d);
        let flux = wind_speed * wind_density;
        rate += disc * flux / t.escape_velocity;
        if s.radius > 0.0 && wind_speed > 0.0 {
            pressure += s.luminosity / (PI * 1199169832.0 * d * d);
        }
    }
    let magnetosphere = compute_magnetosphere(t.radius, pressure, t.field);
    let height = compute_atmosphere_height(t.surface_pressure, t.scale_height);
    if !(magnetosphere < t.radius + height + 1.0) {
        return 0.0;
    }
    rate
}

/// therm §5.13: `ComputeJeansEscape` (`MassLossSystem.cs:383-416`): Jeans escape from the exobase (or, hot or with
/// no exobase above the ground, from the surface with the body's own density), or blow-off when the thermal speed
/// beats the escape speed, whichever is larger.
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_jeans_escape(
    body_mass: f64,
    body_radius: f64,
    surface_temp: f64,
    surface_pressure: f64,
    scale_height: f64,
    escape_velocity: f64,
    molecule_mass: f64,
    kinetic_radius: f64,
    body_density: f64,
    atmo_surface_area: f64,
    surface_area: f64,
    g: f64,
) -> f64 {
    if surface_temp <= 0.0 || molecule_mass <= 0.0 || body_radius <= 0.0 {
        return 0.0;
    }
    let mut exobase_temp = 200.0;
    let cross_section = PI_F * (2.0 * kinetic_radius).powf(2.0);
    let mut n_exobase =
        if scale_height > 0.0 && cross_section > 0.0 { 1.0 / (cross_section * scale_height) } else { 0.0 };
    let n_surface = surface_pressure / (BOLTZMANN * surface_temp);
    let z = if n_exobase > 0.0 && n_surface > 0.0 && scale_height > 0.0 {
        (0.0 - scale_height) * (n_exobase / n_surface).ln()
    } else {
        0.0
    };
    let mut r_exobase = body_radius + z;
    let mut rho_exobase = n_exobase * molecule_mass;
    if z <= 0.0 || surface_temp > 600.0 {
        r_exobase = body_radius;
        n_exobase = n_surface;
        exobase_temp = surface_temp;
        rho_exobase = body_density;
    }
    let v_thermal = (2.7612976E-23 * exobase_temp / molecule_mass).sqrt();
    let lambda = g * body_mass * molecule_mass / (BOLTZMANN * exobase_temp * r_exobase);
    // `(double)math.sqrt(MathF.PI)`: the f32 square root of the f32 π, widened.
    let sqrt_pi = std::f32::consts::PI.sqrt() as f64;
    let jeans = 1.0 / (2.0 * sqrt_pi)
        * n_exobase
        * v_thermal
        * (1.0 + lambda)
        * (0.0 - lambda).exp()
        * molecule_mass
        * atmo_surface_area;
    let blow_off = maths_smooth_step(escape_velocity, 2.0 * escape_velocity, v_thermal);
    let hydrodynamic = v_thermal * surface_area * rho_exobase;
    math_max(jeans, hydrodynamic * blow_off)
}

/// therm §5.13: `ComputeMassLossRateJob.Execute` (`MassLossSystem.cs:208-291`) for one body: each bucket's
/// `MassLossRate` and the composition's `TotalMassLost`.
fn compute_mass_loss_rate(w: &mut UsWorld, id: BodyId, stars: &[Emitter], g: f64, delta: f64) {
    let Some(b) = w.body_mut(id) else { return };
    let Some(atmosphere) = b.atmosphere else { return };
    let Some(temperature) = b.temperature else { return };
    let (m, r) = (b.mass.value, b.radius.value);
    if m <= 0.0 || r <= 0.0 {
        return;
    }
    let t = temperature.surface as f64;
    let gravity = g * m / (r * r);
    let v_escape = escape_velocity(m, r, g);
    let surface_area = PI * 4.0 * r * r;
    // The "puffed" radius of a hot body.
    let puff = math_max(t / 2000.0, 1.0);
    let r_x = r * puff * puff;
    let area_x = PI * 4.0 * r_x * r_x;
    let gravity_x = g * m / (r_x * r_x);
    let v_escape_x = escape_velocity(m, r_x, g);
    let p0 = compute_surface_pressure(atmosphere.mass, gravity_x, r_x);
    let h0 = compute_scale_height(gravity_x, 0.5 * (t + 200.0), atmosphere.mean_molecular_weight_dry_air);
    let target = WindTarget {
        id,
        radius: r,
        escape_velocity: v_escape,
        position: b.position.value,
        scale_height: atmosphere.scale_height,
        surface_pressure: atmosphere.pressure,
        field: b.magnetic_field.map_or(0.0, |f| f.flux_density),
    };
    let wind = compute_stellar_wind_erosion(&target, stars, g);
    let elevation_range = b.surface.map_or(0.0f32, |s| s.elevation_range) as f64;
    let mut total_gas = 0.0;
    for bucket in b.material_buckets.iter().filter(|k| k.mass > 0.0) {
        total_gas += bucket.get_mass(PhaseType::Gas);
    }
    let (density, ablation) = (b.density.value, b.composition.ablation_mass_loss);
    let mut lost = 0.0;
    for bucket in b.material_buckets.iter_mut() {
        let Some(mat) = material(bucket.material_id).filter(|_| bucket.mass > 0.0) else {
            bucket.mass_loss_rate = 0.0;
            continue;
        };
        let mut available = bucket.get_mass(PhaseType::Gas);
        if bucket.mass >= INV_NUM_LAYERS * m {
            // A major material: the gas its vapour pressure holds up.
            let pv = vapor_pressure(&mat.params, t as f32) as f64;
            let cap = if gravity > 0.0 && r > 0.0 { pv * (PI * 4.0) * r * r / gravity } else { 0.0 };
            available = if available > 0.0 { math_min(available, cap) } else { cap };
        }
        available += ablation * bucket.mass / m * delta;
        available = math_clamp(available, 0.0, bucket.mass);
        let fraction = if bucket.mass > 0.0 { available / bucket.mass } else { 0.0 };
        if t <= 0.0 || fraction <= 0.0 {
            bucket.mass_loss_rate = 0.0;
            continue;
        }
        let molecule_mass = mat.extended.molecular_weight * AMU;
        let (mut surface_pressure, mut scale_height) = (p0, h0);
        if !mat.surface_simulated {
            let volume = 0.5 * elevation_range * area_x;
            surface_pressure =
                compute_surface_pressure(math_min(mat.extended.reference_density_gas * volume, bucket.mass), gravity_x, r_x);
            scale_height = compute_scale_height(gravity_x, t, atmosphere.mean_molecular_weight_dry_air);
        }
        let jeans = compute_jeans_escape(
            m,
            r_x,
            t,
            surface_pressure,
            scale_height,
            v_escape_x,
            molecule_mass,
            mat.extended.kinetic_radius,
            density,
            area_x,
            surface_area,
            g,
        );
        let wind_share = if total_gas > 0.0 { wind * (bucket.get_mass(PhaseType::Gas) / total_gas) } else { 0.0 };
        let cap = if delta > 0.0 { fraction * bucket.mass / delta } else { 0.0 };
        bucket.mass_loss_rate = math_min(jeans + wind_share, cap);
        lost += bucket.mass_loss_rate;
    }
    b.composition.total_mass_lost += lost * delta;
}

/// therm §5.13: `MassLossSystem.OnUpdate` (`MassLossSystem.cs:975-1010`): only while time runs (`AdvanceTime > 0`;
/// no setting gates it). `ComputeMassLossRateJob` over every body with an `Atmosphere` and no `RadiationSource`
/// (that also has `Temperature` and buckets), then `ApplyMassLossJob` over every body with buckets.
pub(crate) fn mass_loss_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 {
        return;
    }
    let g = w.config.g;
    let trust = w.settings.trust_untiled_surface_temperature;
    // The star query: `NBodyMember + Position + Luminosity + RadiationSource`.
    let stars = emitters(w);
    let ids = w.live_ids();
    for &id in &ids {
        let Some(b) = w.live_body(id) else { continue };
        let receiver = b.n_body_member.is_some()
            && !b.tags.contains(Tags::RADIATION_SOURCE)
            && b.atmosphere.is_some()
            && !b.material_buckets.is_empty();
        if !receiver {
            continue;
        }
        if untiled_surface_temperature_untrusted(b, trust, g) {
            // The port's rule (`Settings::trust_untiled_surface_temperature`, B8): a body US would give a surface tile
            // but that has none loses nothing to its atmosphere's escape (its rates, which this job would have
            // rewritten, are 0).
            if let Some(b) = w.body_mut(id) {
                b.material_buckets.iter_mut().for_each(|k| k.mass_loss_rate = 0.0);
            }
            continue;
        }
        compute_mass_loss_rate(w, id, &stars, g, delta);
    }
    for id in ids {
        let Some(b) = w.body_mut(id) else { continue };
        if b.n_body_member.is_none() {
            continue;
        }
        apply_mass_loss_job(b.material_buckets.as_mut_slice(), &mut b.mass.value, b.tags.contains(Tags::GALAXY_BLACK_HOLE), delta);
    }
}

/// therm §5.13: `ApplyMassLossJob.Execute` (`MassLossSystem.cs:713-731`): each bucket loses `min(rate · Δ, mass)`;
/// the body's mass loses the sum when it is above 0 and below the mass (never a galaxy's black hole's).
fn apply_mass_loss_job(buckets: &mut [MaterialBucket], mass: &mut f64, galaxy_black_hole: bool, delta: f64) {
    let mut lost = 0.0;
    for bucket in buckets.iter_mut() {
        if !(bucket.mass_loss_rate <= 0.0) {
            let take = math_min(bucket.mass_loss_rate * delta, bucket.mass);
            bucket.mass -= take;
            lost += take;
        }
    }
    if lost > 0.0 && lost < *mass && !galaxy_black_hole {
        *mass -= lost;
    }
}
