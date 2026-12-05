//! Pairwise softened gravity with J2 (port guide §4 step 2; grav §5.1-§5.5): the adaptive jobs inside the correction
//! loop, the effects jobs at frame start and after the loop, and the maths they share.
//!
//! All gravity maths is f64 except the J2 pole (f32). Attractors are summed in rising index order (US: ECS chunk
//! order, grav §9.4). Every job reads the other bodies as they were when it started and writes only its own body's
//! derivatives (and `OrbitalInfo`), so a body's result does not depend on the order the bodies are visited in.

use glam::{DVec3, Quat, Vec3};

use crate::usim::body::{Body, Tags};
use crate::usim::config::{math_max, math_min};
use crate::usim::ids::BodyId;
use crate::usim::orbit::determine_orbit_parent_state;
use crate::usim::spin::{normalize_f32, rotate_f32};
use crate::usim::world::UsWorld;

/// `SimulatedMode` (the J2 mode, `SimulatedMode.cs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SimulatedMode {
    #[default]
    Simulated,
    Custom,
}

/// `Attractor`: presence = "produces gravity" (arch §3.1; grav §3.1). Gravity reads only `j2value`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Attractor {
    /// Never filled: `AttractorIndexingJob` is never scheduled (arch §5.8).
    pub attractor_index: i32,
    pub use_j2: bool,
    pub j2_mode: SimulatedMode,
    /// The user's `Body.J2`, or P4's `DeformationSystem` when `use_j2 && j2_mode == Simulated` (tidal §5.6).
    pub j2value: f64,
}

/// `float.MinValue` positive normal (`1.1754943508222875E-38`, the f32 `FLT_MIN` widened): the effects range's
/// "not coincident" test (grav §5.1).
const FLT_MIN_NORMAL: f64 = 1.1754943508222875E-38;

/// grav §5.1: `CalculateEffectiveRange` (`GravitySystem.cs:2923`, the adaptive jobs'): the softened inverse distance,
/// `d / R²` inside `R = max(Ri, Rj)` and `1 / d` outside. Both branches are evaluated (`math.select`).
pub(crate) fn effective_inv_range(radius_i: f64, radius_j: f64, r: DVec3, t1_1_fix: bool) -> f64 {
    let big = math_max(radius_i, radius_j);
    let big2 = big * big;
    let d2 = r.length_squared();
    let d = d2.sqrt();
    select_inv_range(d2, d, big2, t1_1_fix)
}

/// The select both range overloads share, with FR T1.1's branch beside US's.
fn select_inv_range(d2: f64, d: f64, big2: f64, t1_1_fix: bool) -> f64 {
    if t1_1_fix && d2 == 0.0 {
        // FR T1.1 fix (grav §5.4, §7): a zero-length pair gives 0, not `1 / 0 = inf` (and then NaN) when both radii
        // are 0. Bit-identical for every other input.
        return 0.0;
    }
    // grav §5.1 (US): with `d = 0` and `R = 0` this is `1 / 0 = +inf`, and the force `inf * 0 = NaN`.
    if d2 < big2 { d / big2 } else { 1.0 / d }
}

/// The 3-out `CalculateEffectiveRange` (`GravitySystem.cs:2933`, the effects jobs').
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EffectiveRange {
    /// `r` moved out to `R` inside the softening radius (`r * R / d`).
    pub position: DVec3,
    pub inv: f64,
    /// `1 / inv²`: `d²` outside, `R⁴ / d²` inside; 0 when coincident.
    pub sq: f64,
}

/// grav §5.1: the effects jobs' `CalculateEffectiveRange` (`GravitySystem.cs:2933`).
pub(crate) fn effective_range_full(radius_i: f64, radius_j: f64, r: DVec3, t1_1_fix: bool) -> EffectiveRange {
    let big = math_max(radius_i, radius_j);
    let big2 = big * big;
    let d2 = r.length_squared();
    let d = d2.sqrt();
    let inv = select_inv_range(d2, d, big2, t1_1_fix);
    let sq = if d2 > FLT_MIN_NORMAL { 1.0 / (inv * inv) } else { 0.0 };
    let position = r * if d2 > FLT_MIN_NORMAL && d2 < big2 { big / d } else { 1.0 };
    EffectiveRange { position, inv, sq }
}

/// grav §5.2: the 2-derivative `CalculateGravity` (`GravitySystem.cs:2996`, 4th order): adds the acceleration and jerk
/// of one attractor.
// quirk kept (port guide §6.1): jerk (and snap, crackle) are not derivatives of the softened force.
pub(crate) fn calculate_gravity_2(gm: f64, inv_r2: f64, inv_r3: f64, r: DVec3, v: DVec3, a: &mut DVec3, j: &mut DVec3) {
    let x = v.dot(r) * inv_r2;
    let gm = gm * inv_r3;
    let acc = r * gm;
    let jerk = v * gm - acc * (3.0 * x);
    *a += acc;
    *j += jerk;
}

/// The four derivatives one 8th-order gravity sum accumulates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Derivatives {
    pub a: DVec3,
    pub j: DVec3,
    pub s: DVec3,
    pub c: DVec3,
}

/// grav §5.2: the 4-derivative `CalculateGravity` (`GravitySystem.cs:2951`, 8th order). `a_rel`, `j_rel` are the
/// attractor's minus the body's `intermediateValue`s.
pub(crate) fn calculate_gravity_4(
    gm: f64,
    inv_r2: f64,
    inv_r3: f64,
    r: DVec3,
    v: DVec3,
    a_rel: DVec3,
    j_rel: DVec3,
    sum: &mut Derivatives,
) {
    let x = v.dot(r) * inv_r2;
    let mut y = (v.length_squared() + r.dot(a_rel)) * inv_r2;
    let mut z = (3.0 * v.dot(a_rel) + r.dot(j_rel)) * inv_r2;
    let x2 = x * x;
    y += x2;
    // Uses the updated y.
    z += x * (3.0 * y - 4.0 * x2);
    let gm = gm * inv_r3;
    let acc = r * gm;
    let jerk = v * gm - acc * (3.0 * x);
    let snap = a_rel * gm - jerk * (6.0 * x) - acc * (3.0 * y);
    let crackle = j_rel * gm - snap * (9.0 * x) - jerk * (9.0 * y) - acc * (3.0 * z);
    sum.a += acc;
    sum.j += jerk;
    sum.s += snap;
    sum.c += crackle;
}

/// grav §5.3: the J2 pole (`GravitySystem.cs:221-230`), in f32: the attractor's spin axis in the world frame, or its
/// local +Y when it does not spin; widened to f64.
// quirk kept (port guide §6.1): the pole is f32.
pub(crate) fn j2_pole(rotation: Quat, angular_velocity: DVec3) -> DVec3 {
    let w = angular_velocity.as_vec3();
    let spin_axis = rotate_f32(rotation, w);
    let local_y = rotate_f32(rotation, Vec3::Y);
    let lsq = w.x * w.x + w.y * w.y + w.z * w.z;
    normalize_f32(if lsq == 0.0 { local_y } else { spin_axis }).as_dvec3()
}

/// grav §5.3: `CalculateJ2Acceleration` (`GravitySystem.cs:3016`): acceleration only, no jerk, snap or crackle.
// quirk kept (port guide §6.1): J2 adds acceleration only.
pub(crate) fn calculate_j2_acceleration(
    gm: f64,
    j2: f64,
    radius: f64,
    pole: DVec3,
    acceleration: &mut DVec3,
    r: DVec3,
    inv_r: f64,
    inv_r3: f64,
) {
    // `math.clamp(x, a, b) = max(a, min(b, x))`.
    let cos_angle = math_max(-1.0, math_min(1.0, (r * inv_r).dot(pole)));
    let x = 0.0 - (cos_angle.acos() - std::f64::consts::PI / 2.0);
    let s = x.sin();
    let c = x.cos();
    let k = 3.0 * gm * j2 * radius * radius * inv_r3 * inv_r;
    let radial = k * (-0.5 + 1.5 * (s * s));
    let polar = k * s * c;
    // `math.project(a, b) = dot(a, b) / dot(b, b) * b`; `math.normalize(x) = rsqrt(dot(x, x)) * x`.
    let projected = pole * (r.dot(pole) / pole.dot(pole));
    let dir = projected - r;
    let dir = dir * (1.0 / dir.length_squared().sqrt());
    *acceleration += dir * radial + pole * polar;
}

/// One entity of the attractor query (grav §5: `NBodyMember, Position, Velocity, Acceleration, Jerk, Rotation, Mass,
/// Radius, AngularVelocity, Attractor`), as the job reads it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AttractorState {
    pub id: BodyId,
    pub position: DVec3,
    pub velocity: DVec3,
    pub acceleration_intermediate: DVec3,
    pub jerk_intermediate: DVec3,
    pub mass: f64,
    pub radius: f64,
    pub rotation: Quat,
    pub angular_velocity: DVec3,
    pub j2value: f64,
    /// `math.select(1, -1, chunk.Has<InvertedGravity>())`, widened.
    pub sign: f64,
}

impl AttractorState {
    /// The pole for J2, computed only when the attractor has J2 (as US does).
    fn pole(&self) -> DVec3 {
        j2_pole(self.rotation, self.angular_velocity)
    }
}

/// grav §4.1, §5: the attractor chunk list `BuildGravityJob` collects (once a frame in US; the set of bodies does
/// not change inside the integrator), in rising index order.
pub(crate) fn attractors(w: &UsWorld) -> Vec<AttractorState> {
    w.bodies
        .iter()
        .filter(|(_, b)| !b.pending && b.n_body_member.is_some())
        .filter_map(|(id, b)| {
            let attractor = b.attractor?;
            Some(AttractorState {
                id,
                position: b.position.value,
                velocity: b.velocity.value,
                acceleration_intermediate: b.acceleration.intermediate_value,
                jerk_intermediate: b.jerk.intermediate_value,
                mass: b.mass.value,
                radius: b.radius.value,
                rotation: b.rotation.value,
                angular_velocity: b.angular_velocity.value,
                j2value: attractor.j2value,
                sign: if b.tags.contains(Tags::INVERTED_GRAVITY) { -1.0 } else { 1.0 },
            })
        })
        .collect()
}

/// Which gravity job (and Hermite order) a body matches, from its components and tags (grav §4.2's table: the gravity
/// jobs filter on `Attracted` and the derivative components). 6th-order bodies match none (port guide §1.3).
fn gravity_order(b: &Body) -> Option<Order> {
    if !b.tags.contains(Tags::ATTRACTED) || b.n_body_member.is_none() {
        return None;
    }
    match (b.snap.is_some(), b.crackle.is_some()) {
        (false, false) => Some(Order::Fourth),
        (true, true) => Some(Order::Eighth),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Fourth,
    Eighth,
}

/// grav §5.4: `AdaptiveGravity4thOrderJob` (`GravitySystem.cs:195`): no self or `r = 0` skip.
fn adaptive_gravity_4th(b: &Body, attractors: &[AttractorState], g: f64, t1_1_fix: bool) -> (DVec3, DVec3) {
    let (mut a, mut j) = (DVec3::ZERO, DVec3::ZERO);
    let (p, v) = (b.position.value, b.velocity.value);
    for k in attractors {
        let r = k.position - p;
        let rv = k.velocity - v;
        let gm = g * k.mass * k.sign;
        let inv = effective_inv_range(b.radius.value, k.radius, r, t1_1_fix);
        let inv2 = inv * inv;
        let inv3 = inv2 * inv;
        calculate_gravity_2(gm, inv2, inv3, r, rv, &mut a, &mut j);
        if k.j2value != 0.0 && inv != 0.0 {
            calculate_j2_acceleration(gm, k.j2value, k.radius, k.pole(), &mut a, r, inv, inv3);
        }
    }
    (a, j)
}

/// grav §5.4: `AdaptiveGravity8thOrderJob` (`GravitySystem.cs:1024`): skips itself and an exactly coincident attractor.
fn adaptive_gravity_8th(id: BodyId, b: &Body, attractors: &[AttractorState], g: f64, t1_1_fix: bool) -> Derivatives {
    let mut sum = Derivatives::default();
    let (p, v) = (b.position.value, b.velocity.value);
    let (ai, ji) = (b.acceleration.intermediate_value, b.jerk.intermediate_value);
    for k in attractors {
        let r = k.position - p;
        if k.id == id || r == DVec3::ZERO {
            continue;
        }
        let rv = k.velocity - v;
        let a_rel = k.acceleration_intermediate - ai;
        let j_rel = k.jerk_intermediate - ji;
        let gm = g * k.mass * k.sign;
        let inv = effective_inv_range(b.radius.value, k.radius, r, t1_1_fix);
        let inv2 = inv * inv;
        let inv3 = inv2 * inv;
        calculate_gravity_4(gm, inv2, inv3, r, rv, a_rel, j_rel, &mut sum);
        if k.j2value != 0.0 && inv != 0.0 {
            calculate_j2_acceleration(gm, k.j2value, k.radius, k.pole(), &mut sum.a, r, inv, inv3);
        }
    }
    sum
}

/// grav §5.4: `AdaptiveGravitySystem`: gravity on every attracted body due for another correction (4th- and 8th-order
/// jobs). Needs `GravityEnabled` and at least one attractor (`AdaptiveGravitySystem.cs:14, 111-114`).
pub(crate) fn adaptive_gravity_system(w: &mut UsWorld) {
    if !w.config.gravity_enabled {
        return;
    }
    let attractors = attractors(w);
    if attractors.is_empty() {
        return;
    }
    let g = w.config.g;
    let timestep = w.state.step_context.timestep;
    let fix = w.quirks.t1_1_zero_radius_nan;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let Some(order) = gravity_order(b) else { continue };
        let Some(m) = b.n_body_member else { continue };
        // The negated tests are US's: a NaN fails them all.
        let due = m.accumulated_time >= m.target_timestep;
        if !due || !(m.correction_error >= m.correction_tolerance) || !(timestep > 0.0) {
            continue;
        }
        match order {
            Order::Fourth => {
                let (a, j) = adaptive_gravity_4th(b, &attractors, g, fix);
                b.acceleration.value = a;
                b.jerk.value = j;
            }
            Order::Eighth => {
                let d = adaptive_gravity_8th(id, b, &attractors, g, fix);
                write_derivatives(b, d);
            }
        }
    }
}

fn write_derivatives(b: &mut Body, d: Derivatives) {
    b.acceleration.value = d.a;
    b.jerk.value = d.j;
    if let Some(s) = b.snap.as_mut() {
        s.value = d.s;
    }
    if let Some(c) = b.crackle.as_mut() {
        c.value = d.c;
    }
}

/// What one effects job finds for a body (grav §5.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Effects {
    pub derivatives: Derivatives,
    /// `(e², a, T², parent mass)`, `double.MaxValue` in every lane when no attractor is a bound parent.
    pub orbit: [f64; 4],
    pub orbital_parent: Option<BodyId>,
    pub strongest_attractor: Option<BodyId>,
    pub roche_attractor: Option<BodyId>,
    pub roche_lobe_radius: f64,
}

/// grav §5.5: `GravityEffects4thOrderJob` (`GravitySystem.cs:1472`) and `GravityEffects8thOrderJob` (`:2435`) for one
/// body: the softened sum with the effective position, the strongest attractor, the orbital parent and the Roche
/// attractor. Skips only itself.
pub(crate) fn gravity_effects(
    id: BodyId,
    b: &Body,
    eighth: bool,
    attractors: &[AttractorState],
    g: f64,
    t1_1_fix: bool,
) -> Effects {
    let mut sum = Derivatives::default();
    let mut orbit = [f64::MAX; 4];
    let mut best_acc = 0.0;
    let mut roche = f64::MAX;
    let (mut strongest, mut parent, mut roche_attractor) = (None, None, None);
    let (p, v) = (b.position.value, b.velocity.value);
    let (ai, ji) = (b.acceleration.intermediate_value, b.jerk.intermediate_value);
    for k in attractors {
        if k.id == id {
            continue;
        }
        let r = k.position - p;
        let rv = k.velocity - v;
        let mj = k.mass;
        let gm = g * mj * k.sign;
        let range = effective_range_full(b.radius.value, k.radius, r, t1_1_fix);
        let inv = range.inv;
        let inv2 = inv * inv;
        let inv3 = inv2 * inv;
        let dist = inv * range.sq;
        if eighth {
            let a_rel = k.acceleration_intermediate - ai;
            let j_rel = k.jerk_intermediate - ji;
            calculate_gravity_4(gm, inv2, inv3, range.position, rv, a_rel, j_rel, &mut sum);
        } else {
            calculate_gravity_2(gm, inv2, inv3, range.position, rv, &mut sum.a, &mut sum.j);
        }
        // quirk kept (port guide §6.1): a repulsive attractor never wins (the start value is 0).
        let acc_mag = gm * inv2;
        if acc_mag > best_acc {
            best_acc = acc_mag;
            strongest = Some(k.id);
        }
        // quirk kept (port guide §6.1): the parent uses the attractor's GM only, with the raw `r`.
        determine_orbit_parent_state(k.id, mj, gm, inv, r, rv, &mut orbit, &mut parent);
        let q = b.mass.value / mj;
        if q <= 1000000.0 {
            // quirk kept (grav §5.5): Eggleton's exponents swapped, times 0.866; no live reader.
            let q13 = q.powf(1.0 / 3.0);
            let q23 = q.powf(2.0 / 3.0);
            let rl = 0.866 * dist * (0.49 * q13) / (0.6 * q13 + (1.0 + q23).ln());
            if rl < roche {
                roche = rl;
                roche_attractor = Some(k.id);
            }
        }
        if k.j2value != 0.0 && inv != 0.0 {
            calculate_j2_acceleration(gm, k.j2value, k.radius, k.pole(), &mut sum.a, range.position, inv, inv3);
        }
    }
    Effects {
        derivatives: sum,
        orbit,
        orbital_parent: parent,
        strongest_attractor: strongest,
        roche_attractor,
        roche_lobe_radius: roche,
    }
}

/// The effects jobs over every attracted body (4th then 8th order in US; they read nothing the other writes).
// quirk kept (port guide §6.1): with no attractors the pass still runs and zeroes `a`, which the final corrector uses.
fn run_effects(w: &mut UsWorld, force_update: bool) {
    let attractors = attractors(w);
    let g = w.config.g;
    let timestep = w.state.step_context.timestep;
    let fix = w.quirks.t1_1_zero_radius_nan;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let Some(order) = gravity_order(b) else { continue };
        let Some(m) = b.n_body_member else { continue };
        if (!(m.accumulated_time >= m.target_timestep) || !(timestep > 0.0)) && timestep != -1.0 && !force_update {
            continue;
        }
        let e = gravity_effects(id, b, order == Order::Eighth, &attractors, g, fix);
        let oi = &mut b.orbital_info;
        // e² and T² here; `calculate_orbital_parameters` takes their roots (grav §3.1).
        oi.orbit_state.eccentricity = e.orbit[0];
        oi.orbit_state.semi_major_axis = e.orbit[1];
        oi.orbit_state.orbit_period = e.orbit[2];
        oi.orbit_parent_mass = e.orbit[3];
        oi.orbital_parent = e.orbital_parent;
        oi.strongest_attractor = e.strongest_attractor;
        oi.roche_attractor = e.roche_attractor;
        oi.roche_lobe_radius = e.roche_lobe_radius;
        if order == Order::Eighth {
            write_derivatives(b, e.derivatives);
        } else {
            b.acceleration.value = e.derivatives.a;
            b.jerk.value = e.derivatives.j;
        }
    }
}

/// grav §5.5, arch §5.3: `IntegratorBaseSystem.GravityValidation(forceUpdate)`: the effects jobs for every attracted
/// body at frame start. Returns at once without `GravityEnabled`. (Its 6th-order job matches no body: port guide §1.3.)
pub(crate) fn gravity_validation(w: &mut UsWorld, force_update: bool) {
    if !w.config.gravity_enabled {
        return;
    }
    run_effects(w, force_update);
}

/// grav §5.5: `GravityEffectsSystem`: final gravity, orbital parent, strongest and Roche attractor of every due
/// attracted body, once a substep after the correction loop. Needs only `GravityEnabled`
/// (`GravityEffectsSystem.cs:112`).
pub(crate) fn gravity_effects_system(w: &mut UsWorld) {
    if !w.config.gravity_enabled {
        return;
    }
    run_effects(w, false);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::usim::body::BodyKind;
    use crate::usim::config::{Settings, G_LITERAL};
    use crate::usim::quirks::Quirks;

    /// Relative 1e-6 on the digits the oracle prints.
    pub(crate) fn close(actual: f64, printed: f64) {
        assert!(((actual - printed) / printed).abs() < 1e-6, "{actual:e} vs the oracle's {printed:e}");
    }

    pub(crate) const SUN_MASS: f64 = 1.98847e30;
    pub(crate) const SUN_RADIUS: f64 = 6.957e8;
    pub(crate) const EARTH_MASS: f64 = 5.9722e24;
    pub(crate) const EARTH_RADIUS: f64 = 6.371e6;

    /// grav §8's Earth (8th order) and Sun, as live bodies of a world with the Sun not attracted.
    pub(crate) fn earth_sun_world(sun_attracted: bool) -> (UsWorld, BodyId, BodyId) {
        let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
        let mut earth = Body::new(BodyKind::Celestial);
        earth.mass.value = EARTH_MASS;
        earth.radius.value = EARTH_RADIUS;
        earth.position.value = DVec3::new(1.495978707e11, 0.0, 0.0);
        earth.velocity.value = DVec3::new(0.0, 0.0, 29780.0);
        let mut sun = Body::new(BodyKind::Celestial);
        sun.mass.value = SUN_MASS;
        sun.radius.value = SUN_RADIUS;
        sun.tags.set(Tags::ATTRACTED, sun_attracted);
        let e = w.add_body(earth).unwrap();
        let s = w.add_body(sun).unwrap();
        w.try_init_bodies();
        (w, e, s)
    }

    /// The effects job on Earth with the intermediates at their steady state: Earth's are its own last a and j, the
    /// Sun's stay 0 (`tools/v02_worked_example.py`, 20 fixed-point rounds).
    pub(crate) fn steady_earth_effects() -> Effects {
        let (mut w, e, _) = earth_sun_world(false);
        let mut fx = None;
        for _ in 0..21 {
            let att = attractors(&w);
            let b = w.body(e).unwrap();
            let r = gravity_effects(e, b, true, &att, G_LITERAL, false);
            let b = w.body_mut(e).unwrap();
            b.acceleration.intermediate_value = r.derivatives.a;
            b.jerk.intermediate_value = r.derivatives.j;
            fx = Some(r);
        }
        fx.unwrap()
    }

    #[test]
    fn earth_around_the_sun_derivatives() {
        // grav §8, data/v02/worked_example.txt (Sun not attracted).
        let fx = steady_earth_effects();
        let d = fx.derivatives;
        close(d.a.length(), 5.930070e-03);
        close(d.j.length(), 1.180481e-09);
        close(d.s.length(), 2.348478e-16);
        close(d.c.length(), 4.666264e-23);
        close(fx.orbit[0], 9.782304e-08);
        close(fx.orbit[1], 1.495511e+11);
        close(fx.orbit[2], 9.949881e+14);
        assert_eq!(fx.orbit[3], SUN_MASS);
        assert!(fx.orbital_parent.is_some() && fx.orbital_parent == fx.strongest_attractor);
    }

    #[test]
    fn softening_table() {
        // grav §8 / data/t02/worked_example.txt: R = 1000 km both, M = 1e22 kg, |a| on one body from the other.
        let gm = G_LITERAL * 1e22;
        let rows: [(f64, f64, f64); 4] = [
            (2.0e6, 1.668521e-01, 1.668521e-01),
            (1.0e6, 6.674083e-01, 6.674083e-01),
            (5.0e5, 4.171302e-02, 8.342604e-02),
            (1.0e5, 6.674083e-05, 6.674083e-04),
        ];
        for (d, adaptive, effects) in rows {
            let r = DVec3::new(d, 0.0, 0.0);
            let (mut a, mut j) = (DVec3::ZERO, DVec3::ZERO);
            let inv = effective_inv_range(1e6, 1e6, r, false);
            calculate_gravity_2(gm, inv * inv, inv * inv * inv, r, DVec3::ZERO, &mut a, &mut j);
            close(a.length(), adaptive);
            let range = effective_range_full(1e6, 1e6, r, false);
            let (mut a, mut j) = (DVec3::ZERO, DVec3::ZERO);
            let inv = range.inv;
            calculate_gravity_2(gm, inv * inv, inv * inv * inv, range.position, DVec3::ZERO, &mut a, &mut j);
            close(a.length(), effects);
        }
    }

    #[test]
    fn t1_1_radius_zero_self_pair() {
        // FR T1.1 worked example (tools/t22_selfgrav.py, attractor mass 1e3 kg): off, a radius-0 self pair is NaN; on,
        // it is 0; a 1 m pair and a radius-1 self pair are the same either way.
        let gm = G_LITERAL * 1e3;
        let force = |r: DVec3, radius: f64, fix: bool| {
            let (mut a, mut j) = (DVec3::ZERO, DVec3::ZERO);
            let inv = effective_inv_range(radius, radius, r, fix);
            calculate_gravity_2(gm, inv * inv, inv * inv * inv, r, DVec3::ZERO, &mut a, &mut j);
            (inv, a, j)
        };
        let (inv, a, j) = force(DVec3::ZERO, 0.0, false);
        assert!(inv.is_infinite() && a.is_nan() && j.is_nan());
        assert_eq!(force(DVec3::ZERO, 0.0, true), (0.0, DVec3::ZERO, DVec3::ZERO));
        assert_eq!(force(DVec3::ZERO, 1.0, false), (0.0, DVec3::ZERO, DVec3::ZERO));
        let (_, a_off, _) = force(DVec3::X, 0.0, false);
        assert_eq!(a_off, DVec3::new(6.6740831e-08, 0.0, 0.0));
        assert_eq!(force(DVec3::X, 0.0, true).1, a_off);
        // The effects overload: coincident radius-0 bodies give a finite zero with the fix.
        let off = effective_range_full(0.0, 0.0, DVec3::ZERO, false);
        assert!(off.inv.is_infinite());
        let on = effective_range_full(0.0, 0.0, DVec3::ZERO, true);
        assert_eq!(on, EffectiveRange { position: DVec3::ZERO, inv: 0.0, sq: 0.0 });
    }

    #[test]
    fn t1_1_through_the_systems() {
        // A 4th-order radius-0 body that is also an attractor meets itself in the adaptive job: NaN in US, 0 fixed.
        for (fix, nan) in [(false, true), (true, false)] {
            let quirks = Quirks { t1_1_zero_radius_nan: fix, ..Quirks::universe_sandbox() };
            let mut w = UsWorld::new(Settings::default(), quirks, 600.0);
            let mut b = Body::new(BodyKind::Other);
            b.mass.value = 1e3;
            b.radius.value = 1.0;
            b.attractor = Some(Attractor::default());
            let id = w.add_body(b).unwrap();
            w.try_init_bodies();
            let b = w.body_mut(id).unwrap();
            b.radius.value = 0.0;
            let nb = b.n_body_member.as_mut().unwrap();
            nb.correction_error = 1.0;
            w.state.step_context.timestep = 1.0;
            adaptive_gravity_system(&mut w);
            assert_eq!(w.body(id).unwrap().acceleration.value.is_nan(), nan, "fix {fix}");
        }
    }

    #[test]
    fn j2_pole_and_term() {
        // Without spin the pole is the body's local +Y; with spin, the spin axis turned into the world frame.
        assert_eq!(j2_pole(Quat::IDENTITY, DVec3::ZERO), DVec3::Y);
        let quarter = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let pole = j2_pole(quarter, DVec3::ZERO);
        assert!((pole - DVec3::Z).length() < 1e-7, "{pole}");
        assert!((j2_pole(Quat::IDENTITY, DVec3::new(0.0, 0.0, 7.3e-5)) - DVec3::Z).length() < 1e-7);
        // In the equatorial plane J2 adds an inward pull of 1.5 GM J2 R² / d⁴ (latitude 0).
        let (gm, j2, radius, d) = (3.986e14, 1.08263e-3, 6.378e6, 7.0e6);
        let r = DVec3::new(d, 0.0, 0.0);
        let inv = 1.0 / d;
        let mut a = DVec3::ZERO;
        calculate_j2_acceleration(gm, j2, radius, DVec3::Y, &mut a, r, inv, inv * inv * inv);
        let expected = 1.5 * gm * j2 * radius * radius / d.powi(4);
        assert!(((a.x - expected) / expected).abs() < 1e-12 && a.y.abs() < 1e-12 * expected, "{a}");
    }

    #[test]
    fn roche_and_strongest_attractor() {
        let fx = steady_earth_effects();
        assert!(fx.roche_attractor.is_some());
        // q = m_earth / m_sun; the code's swapped exponents; dist = d outside the softening radius.
        let q = EARTH_MASS / SUN_MASS;
        let (q13, q23) = (q.powf(1.0 / 3.0), q.powf(2.0 / 3.0));
        let rl = 0.866 * 1.495978707e11 * (0.49 * q13) / (0.6 * q13 + (1.0 + q23).ln());
        assert!(((fx.roche_lobe_radius - rl) / rl).abs() < 1e-14);
    }
}
