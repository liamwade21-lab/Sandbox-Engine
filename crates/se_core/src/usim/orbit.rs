//! Orbital parameters and the safe step (port guide §4 step 3; grav §5.5-§5.7), and the mathematical points
//! (grav §5.12), which this feature never creates.

use glam::DVec3;

use crate::usim::config::OrbitalSafeTimestepMode;
use crate::usim::ids::BodyId;
use crate::usim::world::UsWorld;

/// `OrbitState` (grav §3.1). Some fields hold squared values at some stages (see grav §3.1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OrbitState {
    /// Holds the squared pericentre step after `CalculateOrbitalParameters`, the clamped one after `CalculateTimestep`.
    pub safe_time_step: f64,
    pub pericenter_safe_timestep: f64,
    pub apocenter_safe_timestep: f64,
    /// Holds e² after the effects job, e after `CalculateOrbitalParameters`.
    pub eccentricity: f64,
    pub semi_major_axis: f64,
    /// Holds T² after the effects job, T after `CalculateOrbitalParameters`.
    pub orbit_period: f64,
    pub specific_orbital_energy: f64,
    pub orbit_radius: f64,
    pub orbit_parent_id: i32,
    pub strongest_attractor_id: i32,
}

/// `OrbitalInfo` (arch §3.1; grav §3.1). `None` is `Entity.Null`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OrbitalInfo {
    pub orbit_state: OrbitState,
    pub strongest_attractor: Option<BodyId>,
    pub orbital_parent: Option<BodyId>,
    pub roche_attractor: Option<BodyId>,
    pub roche_lobe_radius: f64,
    /// kg; `double.MaxValue` if there is no parent.
    pub orbit_parent_mass: f64,
}

/// The eccentricity threshold every `CalculateTimestep` call passes (grav §6).
pub(crate) const ECCENTRICITY_THRESHOLD: f64 = 0.45;

// ---- grav §5.5: the orbital parent ---------------------------------------------------------------------------------

/// grav §5.5: `CalculateEccentricitySMAPeriod` (GM overload, `GravitySystem.cs:2911`): `(e², a, T²)` of the
/// test-particle orbit about an attractor of parameter `gm`, with the softened inverse distance `inv`.
pub(crate) fn calculate_eccentricity_sma_period(gm: f64, inv: f64, r: DVec3, v: DVec3) -> [f64; 3] {
    let n = 1.0 / gm;
    let h = r.cross(v);
    let evec = v.cross(h) * n - r * inv;
    let p = h.length_squared() * n;
    let e2 = evec.length_squared();
    let sma = p / (1.0 - e2);
    let t2 = 39.47841760435743 * n * sma * sma * sma;
    [e2, sma, t2]
}

/// grav §5.5: `DetermineOrbitParentState` (attractorGM overload, `GravitySystem.cs:2839`): a bound orbit with a shorter
/// period than the best so far makes `entity` the parent. `orbit` is `(e², a, T², parent mass)`.
// quirk kept (port guide §6.1): a repulsive attractor can become the parent inside its softening radius (grav §7).
pub(crate) fn determine_orbit_parent_state(
    entity: BodyId,
    attractor_mass: f64,
    gm: f64,
    inv: f64,
    r: DVec3,
    v: DVec3,
    orbit: &mut [f64; 4],
    parent: &mut Option<BodyId>,
) {
    let [e2, sma, t2] = calculate_eccentricity_sma_period(gm, inv, r, v);
    if e2 >= 0.0 && e2 < 1.0 && t2 < orbit[2] && t2 > 0.0 {
        *orbit = [e2, sma, t2, attractor_mass];
        *parent = Some(entity);
    }
}

// ---- grav §5.7: the safe step -------------------------------------------------------------------------------------

/// grav §5.7: `TimeStepUtilities.CalculateSafeTimestepSq` (2-derivative overload on squares, `:40`).
pub(crate) fn calculate_safe_timestep_sq_2(tolerance: f64, first_sq: f64, second_sq: f64, highest: i32) -> f64 {
    3.0 * highest as f64 * tolerance * (first_sq / second_sq)
}

/// grav §5.7: `TimeStepUtilities.CalculateSafeTimestepSq` (4-derivative overload on squares, `:23`).
// quirk kept (port guide §6.1): a product formula, not Aarseth's ratio.
pub(crate) fn calculate_safe_timestep_sq_4(tolerance: f64, sq: [f64; 4]) -> f64 {
    let rs = sq.map(|x| 1.0 / x.sqrt());
    let m = [rs[0] * sq[0], rs[1] * sq[1], rs[2] * sq[2], rs[3] * sq[3]];
    tolerance * (m[0] * m[2] + sq[1]) * (rs[1] * rs[3] + rs[2] * rs[2])
}

/// grav §5.7: `CalculateSquaredSafeTimestepAtPericenter4thOrder` (`TimeStepUtilities.cs:64`) = `12 q² / v_p²`.
pub(crate) fn pericenter_sq_4th(g: f64, child_mass: f64, parent_mass: f64, e: f64, a: f64) -> f64 {
    let q = a * (1.0 - e);
    let iq = 1.0 / q;
    let mut iq4 = iq * iq;
    iq4 *= iq4;
    let mut gm2 = g * parent_mass;
    gm2 *= gm2;
    let v2 = g * (child_mass + parent_mass) * (1.0 + e) * iq;
    let a2 = gm2 * iq4;
    let j2 = v2 * a2 * iq * iq;
    calculate_safe_timestep_sq_2(2.0, a2, j2, 2)
}

/// The terms the 6th- and 8th-order pericentre steps share: `(q², 1/q⁴, v_p², |a_p|²)`.
fn pericenter_terms(g: f64, child_mass: f64, parent_mass: f64, e: f64, a: f64) -> (f64, f64, f64, f64) {
    let q = a * (1.0 - e);
    let q2 = q * q;
    let iq = 1.0 / q;
    let mut iq4 = iq * iq;
    iq4 *= iq4;
    let gm = g * parent_mass;
    let gm2 = gm * gm;
    let v2 = g * (child_mass + parent_mass) * (1.0 + e) * iq;
    let a2 = gm2 * iq4;
    (q2, iq4, v2, a2)
}

/// grav §5.7: `CalculateSquaredSafeTimestepAtPericenter6thOrder` (`TimeStepUtilities.cs:78`), as written.
// quirk kept (grav §5.7): the dimensions are not consistent.
pub(crate) fn pericenter_sq_6th(g: f64, child_mass: f64, parent_mass: f64, e: f64, a: f64) -> f64 {
    let (q2, iq4, v2, a2) = pericenter_terms(g, child_mass, parent_mass, e, a);
    let third = v2 * a2;
    let fourth = a2 * a2 - 9.0 * ((v2 * v2 + q2 * a2) * iq4) * a2;
    calculate_safe_timestep_sq_4(9.0, [v2, a2, third, fourth])
}

/// grav §5.7: `CalculateSquaredSafeTimestepAtPericenter8thOrder` (`TimeStepUtilities.cs:94`).
pub(crate) fn pericenter_sq_8th(g: f64, child_mass: f64, parent_mass: f64, e: f64, a: f64) -> f64 {
    let (q2, iq4, v2, a2) = pericenter_terms(g, child_mass, parent_mass, e, a);
    let n9 = v2 * a2;
    let third = a2 * a2 - 9.0 * ((v2 * v2 + q2 * a2) * iq4) * a2;
    let fourth =
        n9 * a2 - 81.0 * ((v2 * v2 + q2 * a2) * iq4) * n9 - 9.0 * (9.0 * v2 * v2 * a2 * a2 + q2 * a2 * a2) * iq4 * a2;
    calculate_safe_timestep_sq_4(9.0, [a2, n9, third, fourth])
}

/// grav §5.7: `CalculateOrbitalParameters` (`GravitySystem.cs:3029`): the squared pericentre step into
/// `safeTimeStep`, then e² and T² become e and T.
// quirk kept (port guide §6.1): a body the effects jobs skip (not `Attracted`) has e and T square-rooted again.
pub(crate) fn calculate_orbital_parameters(
    g: f64,
    child_mass: f64,
    parent_mass: f64,
    os: &mut OrbitState,
    mode: OrbitalSafeTimestepMode,
) {
    let e = os.eccentricity.sqrt();
    let t = os.orbit_period.sqrt();
    os.safe_time_step = match mode {
        OrbitalSafeTimestepMode::FourthOrder => pericenter_sq_4th(g, child_mass, parent_mass, e, os.semi_major_axis),
        OrbitalSafeTimestepMode::SixthOrder => pericenter_sq_6th(g, child_mass, parent_mass, e, os.semi_major_axis),
        OrbitalSafeTimestepMode::EighthOrder => pericenter_sq_8th(g, child_mass, parent_mass, e, os.semi_major_axis),
    };
    os.eccentricity = e;
    os.orbit_period = t;
}

/// grav §5.7: `TimeStepUtilities.ClampTimestep`, `PowerOf` mode with factor 2 (`:163`):
/// `2^floor(log2(t · 0.01 · tol))`.
// quirk kept (port guide §6.1): the time-step formula. (Unity's `math.log2` is `Math.Log(x, 2)`; Burst takes its own
// log2. Rust's is the correctly rounded kind, which can differ from both only at exact powers of two.)
pub(crate) fn clamp_timestep(timestep: f64, tolerance: f64) -> f64 {
    2.0f64.powf((timestep * 0.01 * tolerance).log2().floor())
}

/// `math.select(double.MaxValue, t, isnan(t) == isinf(t) == (t != 0))`, left to right: a finite non-zero step stays.
fn finite_nonzero_or_max(t: f64) -> f64 {
    if (t.is_nan() == t.is_infinite()) == (t != 0.0) { t } else { f64::MAX }
}

/// grav §5.7: the body of both `CalculateTimestep` overloads (`GravitySystem.cs:3048, :3057`), from the squared
/// derivative step. `timestep_tolerance` fills lanes x and y (`globalTolerances = (tol * 1.0, tol * 1.0, 1, 1)`).
fn calculate_timestep(
    oi: &mut OrbitalInfo,
    timestep_tolerance: f64,
    enhanced_orbit_stability: bool,
    derivative_sq: f64,
) -> f64 {
    let tol = timestep_tolerance * 1.0;
    let derivative = finite_nonzero_or_max(clamp_timestep(derivative_sq.sqrt(), tol));
    let orbital = finite_nonzero_or_max(clamp_timestep(oi.orbit_state.safe_time_step.sqrt(), tol));
    oi.orbit_state.safe_time_step = orbital;
    let near_circular = oi.orbit_state.eccentricity <= ECCENTRICITY_THRESHOLD;
    if enhanced_orbit_stability && oi.orbital_parent.is_some() && near_circular {
        orbital
    } else {
        derivative
    }
}

/// grav §5.7: `CalculateTimestep`, 2-derivative overload (`GravitySystem.cs:3048`, 4th order).
pub(crate) fn calculate_timestep_2(
    oi: &mut OrbitalInfo,
    timestep_tolerance: f64,
    enhanced: bool,
    a: DVec3,
    j: DVec3,
) -> f64 {
    let dsq = calculate_safe_timestep_sq_2(1.0, a.length_squared(), j.length_squared(), 1);
    calculate_timestep(oi, timestep_tolerance, enhanced, dsq)
}

/// grav §5.7: `CalculateTimestep`, 4-derivative overload (`GravitySystem.cs:3057`, 8th order).
pub(crate) fn calculate_timestep_4(
    oi: &mut OrbitalInfo,
    timestep_tolerance: f64,
    enhanced: bool,
    derivatives: [DVec3; 4],
) -> f64 {
    let dsq = calculate_safe_timestep_sq_4(1.0, derivatives.map(|d| d.length_squared()));
    calculate_timestep(oi, timestep_tolerance, enhanced, dsq)
}

// ---- grav §5.12: mathematical points (not built) ------------------------------------------------------------------

/// grav §5.12, arch §5.3: `InitializeMathematicalPoints` (barycenters and Lagrange points). Not built: this feature
/// never creates a mathematical point (architecture-throw.md, T2).
pub(crate) fn initialize_mathematical_points(_w: &mut UsWorld) {}

/// grav §5.12: `MathematicalPointSubstepSystem`. Not built: it needs a `BarycenterEntity` or `Lagrange` entity, and
/// this feature never creates one.
pub(crate) fn mathematical_point_substep_system(_w: &mut UsWorld) {}

/// grav §2: `BarycenterMaintenanceSystem` (bookkeeping only). Not built: this feature never creates a barycenter.
pub(crate) fn barycenter_maintenance_system(_w: &mut UsWorld) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::config::G_LITERAL;
    use crate::usim::gravity::tests::{close, steady_earth_effects, earth_sun_world, EARTH_MASS, SUN_MASS};
    use crate::usim::gravity::{attractors, gravity_effects};

    /// Earth's `OrbitalInfo` as the effects job leaves it (grav §8's steady state).
    fn earth_orbital_info() -> (OrbitalInfo, [DVec3; 4]) {
        let fx = steady_earth_effects();
        let mut oi = OrbitalInfo::default();
        oi.orbit_state.eccentricity = fx.orbit[0];
        oi.orbit_state.semi_major_axis = fx.orbit[1];
        oi.orbit_state.orbit_period = fx.orbit[2];
        oi.orbit_parent_mass = fx.orbit[3];
        oi.orbital_parent = fx.orbital_parent;
        let d = fx.derivatives;
        (oi, [d.a, d.j, d.s, d.c])
    }

    #[test]
    fn earth_orbit_and_safe_step() {
        // grav §8, data/v02/worked_example.txt; timestepTolerance = 1 * 1 * 10.
        let (mut oi, d) = earth_orbital_info();
        close(oi.orbit_state.eccentricity, 9.782304e-08);
        close(oi.orbit_state.semi_major_axis, 1.495511e11);
        let mode = OrbitalSafeTimestepMode::FourthOrder;
        calculate_orbital_parameters(G_LITERAL, EARTH_MASS, SUN_MASS, &mut oi.orbit_state, mode);
        close(oi.orbit_state.orbit_period, 3.154343e7);
        assert!((oi.orbit_state.eccentricity - 0.000313).abs() < 5e-7, "e prints as 0.000313");
        let raw_derivative = calculate_safe_timestep_sq_4(1.0, d.map(|x| x.length_squared())).sqrt();
        close(raw_derivative, 1.005474e7);
        close(oi.orbit_state.safe_time_step.sqrt(), 1.737990e7);
        assert_eq!(clamp_timestep(raw_derivative, 10.0), 524288.0);

        let saved = oi;
        assert_eq!(calculate_timestep_4(&mut oi, 10.0, true, d), 1048576.0);
        assert_eq!(oi.orbit_state.safe_time_step, 1048576.0);
        let mut oi = saved;
        assert_eq!(calculate_timestep_4(&mut oi, 10.0, false, d), 524288.0, "enhanced orbit stability off");
        let mut oi = saved;
        oi.orbital_parent = None;
        assert_eq!(calculate_timestep_4(&mut oi, 10.0, true, d), 524288.0, "no parent: the derivative step");
    }

    #[test]
    fn fourth_order_body_on_the_same_orbit() {
        // grav §8: sqrt(3)|a|/|j| = 8.700843e6 s -> 524288 s.
        let (w, e, _) = earth_sun_world(false);
        let fx = gravity_effects(e, w.body(e).unwrap(), false, &attractors(&w), G_LITERAL, false);
        let (a, j) = (fx.derivatives.a, fx.derivatives.j);
        close(calculate_safe_timestep_sq_2(1.0, a.length_squared(), j.length_squared(), 1).sqrt(), 8.700843e6);
        let mut oi = OrbitalInfo::default();
        assert_eq!(calculate_timestep_2(&mut oi, 10.0, false, a, j), 524288.0);
    }

    #[test]
    fn guard_turns_zero_inf_and_nan_into_max() {
        // grav §7: an isolated body (a = j = 0) gets double.MaxValue; so does a missing parent.
        let mut oi = OrbitalInfo { orbit_parent_mass: f64::MAX, ..Default::default() };
        oi.orbit_state.eccentricity = f64::MAX;
        oi.orbit_state.semi_major_axis = f64::MAX;
        oi.orbit_state.orbit_period = f64::MAX;
        let mode = OrbitalSafeTimestepMode::FourthOrder;
        calculate_orbital_parameters(G_LITERAL, 1.0, f64::MAX, &mut oi.orbit_state, mode);
        let ts = calculate_timestep_4(&mut oi, 10.0, true, [DVec3::ZERO; 4]);
        assert_eq!((ts, oi.orbit_state.safe_time_step), (f64::MAX, f64::MAX));
        assert_eq!(calculate_timestep_2(&mut oi, 10.0, false, DVec3::ZERO, DVec3::ZERO), f64::MAX);
        assert_eq!(finite_nonzero_or_max(0.0), f64::MAX);
        assert_eq!(finite_nonzero_or_max(f64::INFINITY), f64::MAX);
        assert_eq!(finite_nonzero_or_max(2.0), 2.0);
    }
}
