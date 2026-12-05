//! tidal §5.9: `DeformationHeatingSystem`: tidal heating, the viscous dissipation of the resolved deformation blended
//! by `SC` into the classic `e²` formula for frames too long to resolve it.

use glam::DMat3;

use super::equations::{orbital_period, tidal_heating};
use super::DeformationState;
use crate::usim::body::Tags;
use crate::usim::config::{math_max, math_min};
use crate::usim::maths::{div, double_dot, trace};
use crate::usim::world::UsWorld;

/// `ComputeHeatingJob.T0` (K).
const T0: f64 = 273.15;
/// `ComputeHeatingJob.MaxEccentricity`.
const MAX_ECCENTRICITY: f64 = 0.75;

/// The orbit `ComputeHeatingJob` reads: the parent's mass (when it has one) and `OrbitState`'s a and e.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct HeatingOrbit {
    pub parent_mass: Option<f64>,
    pub semi_major_axis: f64,
    pub eccentricity: f64,
}

/// tidal §5.9: `ComputeHeatingJob.Execute` (`DeformationHeatingSystem.cs:178-200`) for a body of density at least
/// 1e-12: `lerp(viscous power, analytic power, SC)` in W. The temperatures are `Temperature.Core` and `.Surface`.
#[allow(clippy::too_many_arguments)]
pub(super) fn heating_power(
    def: &DeformationState,
    mass: f64,
    radius: f64,
    density: f64,
    viscosity: f64,
    core: f32,
    surface: f32,
    orbit: &HeatingOrbit,
    g: f64,
) -> f64 {
    // `math.lerp(Core, Surface, 0.75)`: the f32 temperatures widened (the double overload).
    let (core, surface) = (core as f64, surface as f64);
    let temperature = core + 0.75 * (surface - core);
    let eta = viscosity * math_min(T0 / temperature, 1.0);
    let l = def.velocity_gradient();
    let sigma = (l - div(&(DMat3::IDENTITY * trace(&l)), 3.0)) * (2.0 * eta);
    let viscous = mass / density * math_max(double_dot(&sigma, &l), 0.0);
    let mut analytic = 0.0;
    if let Some(parent_mass) = orbit.parent_mass
        && orbit.eccentricity < MAX_ECCENTRICITY
    {
        let a = math_max(orbit.semi_major_axis, radius);
        let period = orbital_period(a, parent_mass, mass, g);
        analytic = tidal_heating(a, parent_mass, radius, orbit.eccentricity, period, g);
    }
    viscous + def.stability_criterion * (analytic - viscous)
}

/// tidal §5.9: `DeformationHeatingSystem.OnUpdate` (`:442-457`): while time is asked for and `EnableHeating` is on,
/// every simulated body with tides, a `DeformationState`, a `Constitution` and a `Temperature` (no black hole) sets
/// `TidalEffects.Heating`; below a density of 1e-12 it keeps its last value. Runs before this frame's
/// `DeformationSystem` (last frame's rate and `SC`) and before the temperature system, which reads it (tidal §4).
pub(crate) fn deformation_heating_system(w: &mut UsWorld) {
    if w.config.desired_delta == 0.0 || !w.config.enable_heating {
        return;
    }
    let g = w.config.g;
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let (Some(def), Some(c), Some(t)) = (b.deformation_state.as_deref(), b.constitution, b.temperature) else { continue };
        if b.n_body_member.is_none() || b.tidal_effects.is_none() || b.tags.contains(Tags::BLACK_HOLE) {
            continue;
        }
        if b.density.value < 1E-12 {
            continue;
        }
        let os = b.orbital_info.orbit_state;
        let orbit = HeatingOrbit {
            parent_mass: b.orbital_info.orbital_parent.and_then(|p| w.live_body(p)).map(|p| p.mass.value),
            semi_major_axis: os.semi_major_axis,
            eccentricity: os.eccentricity,
        };
        let power = heating_power(def, b.mass.value, b.radius.value, b.density.value, c.viscosity, t.core, t.surface, &orbit, g);
        if let Some(te) = w.body_mut(id).and_then(|b| b.tidal_effects.as_mut()) {
            te.heating = power;
        }
    }
}
