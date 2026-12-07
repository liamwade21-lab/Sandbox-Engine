//! Atmospheres (port guide §2 tier 3, §4 step 18; therm §5.10-§5.13): the `Atmosphere` and `MagneticField`
//! components, the atmosphere US rebuilds from the composition every frame (`AtmosphereFromCompositionJob`) and the
//! ablation of a body flying through its strongest attractor's air (`AblationMassLossJob`), both jobs of
//! `materials::composition_system`; `AtmosphericDragSystem`; and `MassLossSystem` (`mass_loss`).
//!
//! What escapes in `MassLossSystem` is shown as gas fragments by `VolatilizationSystem` (frag §5.9), which is
//! `fragment::volatilization_system`.

mod mass_loss;
#[cfg(test)]
mod tests;

pub(crate) use mass_loss::mass_loss_system;

use crate::usim::body::Body;
use crate::usim::ids::BodyId;
use crate::usim::materials::{interior_mass_fraction, material, math_clamp, MaterialBucket};
use crate::usim::maths::normalize_safe;
use crate::usim::world::UsWorld;

/// `Atmosphere` (therm §3.2; `Atmosphere.cs`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Atmosphere {
    /// kg: the gas at the surface.
    pub mass: f64,
    /// kg/m³ at the surface.
    pub density: f64,
    /// Pa at the surface.
    pub pressure: f64,
    /// m.
    pub scale_height: f64,
    /// 0..1: the greenhouse emissivity of one layer.
    pub emissivity: f64,
    pub layers: i32,
    /// `!Celestial.UseSimulatedEmissivity` (simulated by default, `Celestial.SyncEmissivity`): only then are
    /// `emissivity` and `layers` left as set.
    pub user_owns_emissivity: bool,
    /// g/mol: `Celestial.MeanMolecularWeightDryAir`, which `WriteECSDataSystem.WriteAtmosphereJob` copies in every
    /// frame (43.5 by default; a catalog body's value, 43.5 where the catalog has 0; therm §3.2).
    pub mean_molecular_weight_dry_air: f64,
    /// `Celestial.DegreesOfFreedom`, copied in the same way (7 by default).
    pub degrees_of_freedom: f64,
}

impl Atmosphere {
    /// `Body.cs:3248`: a new celestial's `Atmosphere { Mass = Celestial.AtmosphereMass, Density, ScaleHeight }`. On
    /// the creation path the managed `Composition.AtmosphereMass` is never set (only `UpdateSurfaceMaterials` sets it,
    /// from `GridPreset` and `UpdateCompositionLayersSystem`), so all three are 0, and with them the getters' density
    /// and scale height; `SyncEmissivity` leaves the emissivity simulated. With the `Celestial` defaults for the gas.
    pub fn new_celestial() -> Atmosphere {
        Atmosphere { mean_molecular_weight_dry_air: 43.5, degrees_of_freedom: 7.0, ..Default::default() }
    }

    /// `Atmosphere.SpecificHeatConstPressure` (J/(kg K)).
    pub fn specific_heat_const_pressure(&self) -> f64 {
        8314.4621 / self.mean_molecular_weight_dry_air * (self.degrees_of_freedom + 2.0) / 2.0
    }
}

/// `MagneticField` (therm §3.2): `FluxDensity` in gauss (Earth 0.31869), `Celestial.MagneticField` (0 by default).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MagneticField {
    pub flux_density: f64,
}

/// Boltzmann's constant (therm §6).
pub(crate) const BOLTZMANN: f64 = 1.3806488E-23;

/// The atomic mass unit, kg (therm §6).
pub(crate) const AMU: f64 = 1.66053886E-27;

/// The molecular weight US takes for a material missing from `MaterialsExtended` (therm §5.10).
const DEFAULT_MOLECULAR_WEIGHT: f64 = 43.5;

/// therm §5.10: a bucket's gas at the surface: `Mass · Phases.z · (1 − InteriorMassFraction)`, only a surface-simulated
/// material's share below the surface cap counting.
fn surface_gas(bucket: &MaterialBucket, body_mass: f64) -> f64 {
    let grids = material(bucket.material_id).is_some_and(|m| m.surface_simulated);
    bucket.mass * bucket.phases.z as f64 * (1.0f32 - interior_mass_fraction(bucket.mass, body_mass, grids)) as f64
}

/// therm §5.10: `CompositionSystem.AtmosphereFromCompositionJob.Execute` (`CompositionSystem.cs:2596-2683`): the gas
/// mass, mean molecular weight, pressure, scale height, density and greenhouse emissivity and layers from this
/// frame's buckets and surface temperature.
pub(crate) fn atmosphere_from_composition_job(
    atmosphere: &mut Atmosphere,
    buckets: &[MaterialBucket],
    mass: f64,
    radius: f64,
    surface_temperature: f32,
    g: f64,
) {
    let t = surface_temperature as f64;
    if mass <= 0.0 || radius <= 0.0 {
        // `atmosphere = default`, keeping a user-owned emissivity. The molecular weight and degrees of freedom are kept
        // too: US zeroes them here and `WriteAtmosphereJob` copies them back from the `Celestial` at the next frame's
        // `PreIntegratorGroup`, before any reader but this frame's `MassLossSystem` (which returns for the same mass and
        // radius) and `SurfaceSharedDataSystem` (a body with no mass or radius has no tile worth the name).
        let keep = *atmosphere;
        *atmosphere = Atmosphere {
            mean_molecular_weight_dry_air: keep.mean_molecular_weight_dry_air,
            degrees_of_freedom: keep.degrees_of_freedom,
            ..Default::default()
        };
        if keep.user_owns_emissivity {
            atmosphere.user_owns_emissivity = true;
            atmosphere.emissivity = keep.emissivity;
            atmosphere.layers = keep.layers;
        }
        return;
    }
    let g_surface = g * mass / (radius * radius);
    let mut gas_mass = 0.0;
    let mut weight_sum = 0.0;
    for bucket in buckets {
        let gas = surface_gas(bucket, mass);
        if !(gas <= 0.0) {
            gas_mass += gas;
            weight_sum += gas * material(bucket.material_id).map_or(DEFAULT_MOLECULAR_WEIGHT, |m| m.extended.molecular_weight);
        }
    }
    atmosphere.mass = gas_mass;
    if gas_mass <= 0.0 || g_surface <= 0.0 {
        atmosphere.pressure = 0.0;
        atmosphere.density = 0.0;
        atmosphere.scale_height = 0.0;
        if !atmosphere.user_owns_emissivity {
            atmosphere.emissivity = 0.0;
            atmosphere.layers = 1;
        }
        return;
    }
    let mmw = weight_sum / gas_mass;
    let area = std::f64::consts::PI * 4.0 * radius * radius;
    let pressure = gas_mass * g_surface / area;
    let scale_height = if mmw > 0.0 && t > 0.0 { BOLTZMANN * t / (mmw * AMU * g_surface) } else { 0.0 };
    let density = if t > 0.0 && mmw > 0.0 { pressure * mmw * AMU / (BOLTZMANN * t) } else { 0.0 };
    let mut emissivity = 0.0;
    for bucket in buckets {
        let gas = surface_gas(bucket, mass);
        let Some(m) = material(bucket.material_id) else { continue };
        if !(gas <= 0.0) && m.extended.greenhouse_emissivity > 0.0 {
            let partial_pressure = gas * g_surface / area;
            emissivity += partial_pressure.powf(m.extended.greenhouse_exponent) * m.extended.greenhouse_emissivity;
        }
    }
    let mut extra_layers = 0;
    if emissivity < 0.0 {
        emissivity = 0.0;
    } else if emissivity > 1.0 {
        let whole = emissivity.floor();
        extra_layers = crate::usim::config::math_min(whole, 999.0) as i32;
        emissivity -= whole;
    }
    atmosphere.pressure = pressure;
    atmosphere.scale_height = scale_height;
    atmosphere.density = density;
    if !atmosphere.user_owns_emissivity {
        atmosphere.emissivity = emissivity;
        atmosphere.layers = extra_layers + 1;
    }
}

/// The strongest attractor as the drag and ablation jobs read it: its place, velocity, radius and atmosphere.
#[derive(Clone, Copy, Debug)]
struct AttractorAir {
    id: BodyId,
    position: glam::DVec3,
    velocity: glam::DVec3,
    radius: f64,
    atmosphere: Atmosphere,
}

/// `orbit.strongestAttractor` when it is a live body with an `Atmosphere` (both jobs also read its `Radius`, which
/// every body has).
fn attractor_air(w: &UsWorld, b: &Body) -> Option<AttractorAir> {
    let id = b.orbital_info.strongest_attractor?;
    let a = w.live_body(id)?;
    Some(AttractorAir {
        id,
        position: a.position.value,
        velocity: a.velocity.value,
        radius: a.radius.value,
        atmosphere: a.atmosphere?,
    })
}

/// therm §5.12: `CompositionSystem.AblationMassLossJob.Execute` (`CompositionSystem.cs:2270-2285`), run over every
/// body after the composition's other jobs, and only while running (`DesiredDelta != 0`, not paused): the mass a body
/// loses to ram pressure in its strongest attractor's air, between the ground and `0.02 R` up.
pub(crate) fn ablation_mass_loss_job(w: &mut UsWorld) {
    if w.config.desired_delta == 0.0 {
        // therm §7: skipped while paused, keeping the last value.
        return;
    }
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if b.n_body_member.is_none() || b.is_light_only_sun() {
            continue;
        }
        let air = attractor_air(w, b);
        let (position, velocity, mass, density) = (b.position.value, b.velocity.value, b.mass.value, b.density.value);
        let mut loss = 0.0;
        if let Some(a) = air {
            let h = (position - a.position).length() - a.radius;
            let band = 0.020000000000000018 * a.radius;
            if !(h <= 0.0) && !(h >= band) {
                let v = (velocity - a.velocity).length();
                let rho = a.atmosphere.density * ((0.0 - h) / a.atmosphere.scale_height).exp();
                loss = 0.005 * rho * v.powf(3.0) * mass.powf(2.0 / 3.0) / (1000000.0 * density.powf(2.0 / 3.0));
            }
        }
        if let Some(b) = w.body_mut(id) {
            b.composition.ablation_mass_loss = loss;
        }
    }
}

/// therm §5.11: `AtmosphericDragSystem` (`AtmosphericDragSystem.cs:194-224, 464-484`): a body inside its strongest
/// attractor's air (up to 100 scale heights) gets the drag `0.05 ρ v² π r²` against its relative velocity, at most a
/// quarter of that speed a frame, added to its `Force`; a gas fragment's `Expansivity` follows the air's density.
/// Only while time runs (`AdvanceTime > 0`); no setting gates it.
pub(crate) fn atmospheric_drag_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 {
        return;
    }
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if b.n_body_member.is_none() || b.is_light_only_sun() {
            continue;
        }
        let Some(a) = attractor_air(w, b) else { continue };
        if b.fragment_info.is_some_and(|f| f.origin_entity == Some(a.id)) {
            continue;
        }
        let (radius, mass, body_density) = (b.radius.value, b.mass.value, b.density.value);
        let x = b.position.value - a.position;
        let v = b.velocity.value - a.velocity;
        let h = x.length() - a.radius;
        let scale_height = a.atmosphere.scale_height;
        if h <= 0.0 || h > 100.0 * scale_height {
            continue;
        }
        let rho = a.atmosphere.density * ((0.0 - h) / scale_height).exp();
        let area = 3.1415927410125732 * radius * radius;
        let mut f = 0.05 * rho * v.length_squared() * area;
        f = crate::usim::config::math_min(f, 0.25 * v.length() * mass / delta);
        let Some(b) = w.body_mut(id) else { continue };
        b.force.value += (0.0 - f) * normalize_safe(v);
        if let Some(e) = b.expansivity.as_mut() {
            e.value = math_clamp(100.0 * body_density / rho, 0.0, 1.0) as f32;
        }
    }
}
