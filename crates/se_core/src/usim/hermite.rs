//! The Hermite integrator: per-body step state, the frame-start initialisation and the predictor/corrector systems
//! (port guide §4 step 4; grav §5.6, §5.8, §5.9; arch §3.2, §4.3, §5.3).
//!
//! 4th order for fragments and particles, 8th for celestials (grav §4.2). The 6th-order path is unreachable in US and
//! is not ported (port guide §1.3): a body tagged `HERMITE_6TH_ORDER` is never initialised, predicted or corrected.

use glam::DVec3;

use crate::usim::body::{Body, Tags};
use crate::usim::config::G_FINAL_CORRECTOR;
use crate::usim::orbit::{calculate_orbital_parameters, calculate_timestep_2, calculate_timestep_4};
use crate::usim::world::UsWorld;

/// `NBodyMember`: per-body time-stepping state (arch §3.2; grav §3.1). Absent while a body is suspended.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NBodyMember {
    pub accumulated_time: f64,
    pub target_timestep: f64,
    pub correction_error: f64,
    pub correction_tolerance: f64,
    pub timestep_scalar: f64,
    pub timestep_tolerance: f64,
    pub safe_timestep: f64,
    pub timestep_multiplier: f32,
    pub steps_taken: i32,
    pub correction_iterations: i32,
}

impl NBodyMember {
    /// A member with `timestepScalar` set, every other field zero (`Body.InitializeDOTS`, `Body.cs:3184`).
    pub fn with_scalar(timestep_scalar: f64) -> Self {
        NBodyMember { timestep_scalar, ..Default::default() }
    }

    /// arch §3.2 `ShouldUpdate`.
    pub fn should_update(&self) -> bool {
        self.accumulated_time >= self.target_timestep && self.correction_error <= self.correction_tolerance
    }
}

/// One `SubstepState` buffer entry (arch §3.1; coll §3): `[0]` is the frame's start state, then one per accepted step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SubstepState {
    pub position: DVec3,
    pub velocity: DVec3,
    pub simulation_time: f64,
    pub step_index: i32,
}

// ---- The maths (grav §5.9; `HermiteSystem.cs:3830-4040`) ----------------------------------------------------------

/// `PredictorFactors` (`HermiteSystem.cs:3830`).
const PREDICTOR_FACTORS: [f64; 4] = [0.5, 1.0 / 6.0, 1.0 / 24.0, 1.0 / 120.0];
/// `Corrector4thOrderFactors`.
const CORRECTOR_4TH_FACTORS: [f64; 2] = [0.5, 1.0 / 12.0];
/// `Corrector8thOrderFactors`.
const CORRECTOR_8TH_FACTORS: [f64; 4] = [0.5, 3.0 / 28.0, 1.0 / 84.0, 0.0005952380952380953];

/// A body's committed (`previousValue`) or current (`value`) state, up to the derivatives its order has.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct State {
    pub p: DVec3,
    pub v: DVec3,
    pub a: DVec3,
    pub j: DVec3,
    pub s: DVec3,
    pub c: DVec3,
}

/// grav §5.9: `CalculateError` (`HermiteSystem.cs:3838`): `1 - |cos|` between two acceleration estimates, `-1` if
/// both are zero.
pub(crate) fn calculate_error(previous: DVec3, new: DVec3) -> f64 {
    let (lx, ly) = (previous.length_squared(), new.length_squared());
    let rx = if lx == 0.0 { 0.0 } else { 1.0 / lx.sqrt() };
    let ry = if ly == 0.0 { 0.0 } else { 1.0 / ly.sqrt() };
    if lx == 0.0 && ly == 0.0 { -1.0 } else { 1.0 - (previous.dot(new) * rx * ry).abs() }
}

/// grav §5.9: the 4th-order `Predict(double3 dt, ...)` (`HermiteSystem.cs:4008`): position, velocity, acceleration.
pub(crate) fn predict_4th(h: f64, from: &State) -> (DVec3, DVec3, DVec3) {
    let f1 = h;
    let f2 = h * h * PREDICTOR_FACTORS[0];
    let f3 = h * h * h * PREDICTOR_FACTORS[1];
    let p = from.p + from.v * f1 + from.a * f2 + from.j * f3;
    let v = from.v + from.a * f1 + from.j * f2;
    let a = from.a + from.j * f1;
    (p, v, a)
}

/// grav §5.9: the 8th-order `Predict(double4 dt, ...)` (`HermiteSystem.cs:3897`): position to snap.
pub(crate) fn predict_8th(h: f64, from: &State) -> State {
    // g = (1, h, h, h) * h; g.zw *= g.xy; g *= h * PredictorFactors.
    let h2 = h * h;
    let g = [
        h * (h * PREDICTOR_FACTORS[0]),
        h2 * (h * PREDICTOR_FACTORS[1]),
        h2 * h * (h * PREDICTOR_FACTORS[2]),
        h2 * h2 * (h * PREDICTOR_FACTORS[3]),
    ];
    State {
        p: from.p + from.v * h + from.a * g[0] + from.j * g[1] + from.s * g[2] + from.c * g[3],
        v: from.v + from.a * h + from.j * g[0] + from.s * g[1] + from.c * g[2],
        a: from.a + from.j * h + from.s * g[0] + from.c * g[1],
        j: from.j + from.s * h + from.c * g[0],
        s: from.s + from.c * h,
        c: from.c,
    }
}

/// grav §5.9: the 4th-order `Correct(double2 dt, ...)` (`HermiteSystem.cs:3873`): position and velocity from the
/// committed state and the new acceleration and jerk. Position uses the corrected velocity.
pub(crate) fn correct_4th(h: f64, from: &State, to: &State) -> (DVec3, DVec3) {
    let cx = h * CORRECTOR_4TH_FACTORS[0];
    let cy = h * h * CORRECTOR_4TH_FACTORS[1];
    let v = from.v + (to.a + from.a) * cx - (to.j - from.j) * cy;
    let p = from.p + (v + from.v) * cx - (to.a - from.a) * cy;
    (p, v)
}

/// grav §5.9: the 8th-order `Correct(double4 dt, ...)` (`HermiteSystem.cs:3846`).
pub(crate) fn correct_8th(h: f64, from: &State, to: &State) -> (DVec3, DVec3) {
    // dt.yzw *= dt.yzw; dt.zw *= dt.xy; dt *= factors.
    let h2 = h * h;
    let cx = h * CORRECTOR_8TH_FACTORS[0];
    let cy = h2 * CORRECTOR_8TH_FACTORS[1];
    let cz = h2 * h * CORRECTOR_8TH_FACTORS[2];
    let cw = h2 * h2 * CORRECTOR_8TH_FACTORS[3];
    let v = from.v + (to.a + from.a) * cx - (to.j - from.j) * cy + (to.s + from.s) * cz - (to.c - from.c) * cw;
    let p = from.p + (v + from.v) * cx - (to.a - from.a) * cy + (to.j + from.j) * cz - (to.s - from.s) * cw;
    (p, v)
}

// ---- Which job a body matches -------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Fourth,
    Eighth,
}

/// The Hermite jobs filter on the order tags (and the 8th-order ones on `Snap` and `Crackle`), grav §4.2.
fn hermite_order(b: &Body) -> Option<Order> {
    b.n_body_member?;
    if b.tags.contains(Tags::HERMITE_4TH_ORDER) {
        return Some(Order::Fourth);
    }
    if b.tags.contains(Tags::HERMITE_8TH_ORDER) && b.snap.is_some() && b.crackle.is_some() {
        return Some(Order::Eighth);
    }
    None
}

fn committed(b: &Body) -> State {
    State {
        p: b.position.previous_value,
        v: b.velocity.previous_value,
        a: b.acceleration.previous_value,
        j: b.jerk.previous_value,
        s: b.snap.map_or(DVec3::ZERO, |s| s.previous_value),
        c: b.crackle.map_or(DVec3::ZERO, |c| c.previous_value),
    }
}

fn current(b: &Body) -> State {
    State {
        p: b.position.value,
        v: b.velocity.value,
        a: b.acceleration.value,
        j: b.jerk.value,
        s: b.snap.map_or(DVec3::ZERO, |s| s.value),
        c: b.crackle.map_or(DVec3::ZERO, |c| c.value),
    }
}

/// The corrector's `Correct` call on a body of either order (`timestepMultiplier * accumulatedTime`).
// quirk kept (grav §5.9): the multiplier is applied twice (it is 0 or 1, so nothing changes).
fn correct(b: &mut Body, order: Order) {
    let Some(m) = b.n_body_member else { return };
    let h = m.timestep_multiplier as f64 * m.accumulated_time;
    let (from, to) = (committed(b), current(b));
    let (p, v) = match order {
        Order::Fourth => correct_4th(h, &from, &to),
        Order::Eighth => correct_8th(h, &from, &to),
    };
    b.position.value = p;
    b.velocity.value = v;
}

// ---- Systems ------------------------------------------------------------------------------------------------------

/// arch §5.3, grav §5.6: `InitializeBodies` (`Initialization4thOrderJob` and `Initialization8thOrderJob`), every
/// running frame: no Hermite step state carries across frames. 6th-order bodies match neither job (arch §5.3).
pub(crate) fn initialize_bodies(w: &mut UsWorld) {
    let timestep_tolerance = w.config.timestep_tolerance;
    let hermite_tolerance = w.hermite.tolerance;
    let gravity_enabled = w.config.gravity_enabled;
    let g = w.config.g;
    let ctx = w.state.step_context;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        // A sun that only shines has no `Velocity`, `OrbitalInfo` or `SubstepState`: the init jobs' queries pass it by.
        if b.is_light_only_sun() {
            continue;
        }
        let eighth = b.crackle.is_some();
        let fourth = b.snap.is_none() && b.crackle.is_none();
        let lock_position = b.tags.contains(Tags::LOCK_POSITION);
        let attracted = b.tags.contains(Tags::ATTRACTED);
        let mass = b.mass.value;
        let derivatives = [
            b.acceleration.value,
            b.jerk.value,
            b.snap.map_or(DVec3::ZERO, |s| s.value),
            b.crackle.map_or(DVec3::ZERO, |c| c.value),
        ];
        let oi = &mut b.orbital_info;
        let Some(nb) = b.n_body_member.as_mut() else { continue };
        if !(eighth || fourth) {
            continue;
        }
        nb.steps_taken = 0;
        nb.accumulated_time = 0.0;
        nb.correction_error = f64::MAX;
        nb.correction_iterations = 0;
        nb.timestep_tolerance = nb.timestep_scalar * timestep_tolerance * 10.0;
        nb.correction_tolerance = hermite_tolerance * nb.timestep_scalar * nb.timestep_scalar;
        // grav §5.6: the safe step from whatever derivatives the body holds, before the zeroing below.
        let mode = ctx.orbital_safe_timestep_mode;
        calculate_orbital_parameters(g, mass, oi.orbit_parent_mass, &mut oi.orbit_state, mode);
        let (tol, enhanced) = (nb.timestep_tolerance, ctx.enhanced_orbit_stability);
        nb.safe_timestep = if eighth {
            calculate_timestep_4(oi, tol, enhanced, derivatives)
        } else {
            calculate_timestep_2(oi, tol, enhanced, derivatives[0], derivatives[1])
        };
        nb.target_timestep = nb.safe_timestep;
        nb.timestep_multiplier = if lock_position { 0.0 } else { 1.0 };
        if !gravity_enabled || !attracted {
            b.acceleration.value = DVec3::ZERO;
            b.jerk.value = DVec3::ZERO;
            if let Some(s) = b.snap.as_mut() {
                s.value = DVec3::ZERO;
            }
            if let Some(c) = b.crackle.as_mut() {
                c.value = DVec3::ZERO;
            }
        }
        // quirk kept (port guide §6.1): `intermediateValue` is not reset, so the first frame's 8th-order step is about
        // halved (grav §5.6, §8).
        b.position.previous_value = b.position.value;
        b.velocity.previous_value = b.velocity.value;
        b.acceleration.previous_value = b.acceleration.value;
        b.jerk.previous_value = b.jerk.value;
        if let Some(s) = b.snap.as_mut() {
            s.previous_value = s.value;
        }
        if let Some(c) = b.crackle.as_mut() {
            c.previous_value = c.value;
        }
        b.substep_state.clear();
        b.substep_state.push(SubstepState {
            position: b.position.value,
            velocity: b.velocity.value,
            simulation_time: ctx.simulation_time,
            step_index: 0,
        });
    }
}

/// grav §5.9: `HermitePredictorSystem` (`Predictor4thOrder` `:141`, `Predictor8thOrder` `:783`): every body, due or
/// not, moves along its Taylor series from the committed state; on the frame's last substep every body is made due.
pub(crate) fn hermite_predictor_system(w: &mut UsWorld) {
    let ctx = w.state.step_context;
    if ctx.timestep <= 0.0 {
        return;
    }
    let last = ctx.remaining_time <= 0.0 || ctx.remaining_steps <= 0;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let Some(order) = hermite_order(b) else { continue };
        let Some(nb) = b.n_body_member.as_mut() else { continue };
        nb.accumulated_time += nb.timestep_multiplier as f64 * ctx.timestep;
        if last {
            nb.target_timestep = nb.accumulated_time;
        }
        let h = nb.accumulated_time;
        let from = committed(b);
        match order {
            Order::Fourth => {
                let (p, v, a) = predict_4th(h, &from);
                b.position.value = p;
                b.velocity.value = v;
                b.acceleration.value = a;
            }
            Order::Eighth => {
                let to = predict_8th(h, &from);
                b.position.value = to.p;
                b.velocity.value = to.v;
                b.acceleration.value = to.a;
                b.jerk.value = to.j;
                if let Some(s) = b.snap.as_mut() {
                    s.value = to.s;
                }
            }
        }
        let error = calculate_error(b.acceleration.previous_value, b.acceleration.value);
        if let Some(nb) = b.n_body_member.as_mut() {
            nb.correction_error = error;
        }
        b.acceleration.intermediate_value = b.acceleration.value;
        b.jerk.intermediate_value = b.jerk.value;
    }
}

/// grav §5.9: `HermiteAdaptiveCorrectorSystem` (`AdaptiveCorrector4thOrder` `:1097`, `AdaptiveCorrector8thOrder`
/// `:1738`): one corrector iteration on every due body not yet converged.
pub(crate) fn hermite_adaptive_corrector_system(w: &mut UsWorld) {
    let timestep = w.state.step_context.timestep;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let Some(order) = hermite_order(b) else { continue };
        let Some(m) = b.n_body_member else { continue };
        let due = m.accumulated_time >= m.target_timestep;
        if !(due && m.correction_error >= m.correction_tolerance && timestep > 0.0) {
            continue;
        }
        correct(b, order);
        let error = calculate_error(b.acceleration.intermediate_value, b.acceleration.value);
        if let Some(nb) = b.n_body_member.as_mut() {
            nb.correction_error = error;
            nb.correction_iterations += 1;
        }
        b.acceleration.intermediate_value = b.acceleration.value;
        b.jerk.intermediate_value = b.jerk.value;
    }
}

/// grav §5.7, §5.9: `HermiteFinalCorrectorSystem` (`FinalCorrector4thOrder` `:2070`, `FinalCorrector8thOrder` `:2847`):
/// the last correction of every due body, the commit, the new safe step and a `SubstepState`.
pub(crate) fn hermite_final_corrector_system(w: &mut UsWorld) {
    let ctx = w.state.step_context;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let Some(order) = hermite_order(b) else { continue };
        let Some(m) = b.n_body_member else { continue };
        // No error test.
        if !(m.accumulated_time >= m.target_timestep && ctx.timestep > 0.0) {
            continue;
        }
        correct(b, order);
        let error = calculate_error(b.acceleration.intermediate_value, b.acceleration.value);
        b.position.previous_value = b.position.value;
        b.velocity.previous_value = b.velocity.value;
        b.acceleration.previous_value = b.acceleration.value;
        b.jerk.previous_value = b.jerk.value;
        if order == Order::Eighth {
            if let Some(s) = b.snap.as_mut() {
                s.previous_value = s.value;
            }
            if let Some(c) = b.crackle.as_mut() {
                c.previous_value = c.value;
            }
        }
        b.acceleration.intermediate_value = b.acceleration.value;
        b.jerk.intermediate_value = b.jerk.value;
        let mass = b.mass.value;
        let now = current(b);
        let derivatives = [now.a, now.j, now.s, now.c];
        let oi = &mut b.orbital_info;
        let Some(nb) = b.n_body_member.as_mut() else { continue };
        nb.correction_error = error;
        nb.correction_iterations += 1;
        nb.steps_taken += 1;
        nb.accumulated_time = 0.0;
        // quirk kept (port guide §6.1): `HermiteFinalCorrectorSystem` keeps the `G` from start-up.
        calculate_orbital_parameters(
            G_FINAL_CORRECTOR,
            mass,
            oi.orbit_parent_mass,
            &mut oi.orbit_state,
            ctx.orbital_safe_timestep_mode,
        );
        let (tol, enhanced) = (nb.timestep_tolerance, ctx.enhanced_orbit_stability);
        nb.safe_timestep = match order {
            Order::Fourth => calculate_timestep_2(oi, tol, enhanced, derivatives[0], derivatives[1]),
            Order::Eighth => calculate_timestep_4(oi, tol, enhanced, derivatives),
        };
        nb.target_timestep = nb.safe_timestep;
        let step_index = nb.steps_taken;
        b.substep_state.push(SubstepState {
            position: b.position.value,
            velocity: b.velocity.value,
            simulation_time: ctx.simulation_time,
            step_index,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::body::BodyKind;
    use crate::usim::config::{Settings, G_LITERAL};
    use crate::usim::frame::{integrator_base_system, FrameInput, SubstepBudget};
    use crate::usim::gravity::tests::{earth_sun_world, EARTH_MASS, SUN_MASS};
    use crate::usim::ids::BodyId;
    use crate::usim::orbit::calculate_safe_timestep_sq_4;
    use crate::usim::quirks::Quirks;

    #[test]
    fn first_frame_halves_the_step() {
        // grav §8 (verify pass): on Earth's first frame the intermediates are 0, so |s| = 7.05e-16, |c| = 4.21e-22,
        // raw derivative step 4.736e6 s -> 262144 s (half the steady 524288 s). Shows the kept `intermediateValue`.
        let near = |x: f64, printed: f64| assert!(((x - printed) / printed).abs() < 1e-3, "{x:e} vs {printed:e}");
        for (enhanced, step) in [(false, 262144.0), (true, 1048576.0)] {
            let (mut w, e, _) = earth_sun_world(true);
            w.settings.enhanced_orbit_stability = enhanced;
            // Paused with StepCount 0: gravity validation and the initialisation run, as on a running frame.
            integrator_base_system(&mut w);
            let b = w.body(e).unwrap();
            let (s, c) = (b.snap.unwrap().value, b.crackle.unwrap().value);
            near(s.length(), 7.05e-16);
            near(c.length(), 4.21e-22);
            let d = [b.acceleration.value, b.jerk.value, s, c].map(|x| x.length_squared());
            near(calculate_safe_timestep_sq_4(1.0, d).sqrt(), 4.736e6);
            assert_eq!(b.n_body_member.unwrap().safe_timestep, step, "enhanced orbit stability {enhanced}");
        }
    }

    #[test]
    fn predictor_and_corrector_factors() {
        // A constant jerk: the 4th-order predictor is exact, and the corrector given the true end state returns it.
        let from = State { p: DVec3::ZERO, v: DVec3::X, a: DVec3::Y, j: DVec3::Z, ..Default::default() };
        let h = 2.0;
        let (p, v, a) = predict_4th(h, &from);
        assert_eq!(p, DVec3::new(2.0, 2.0, 8.0 / 6.0));
        assert_eq!(v, DVec3::new(1.0, 2.0, 2.0));
        assert_eq!(a, DVec3::new(0.0, 1.0, 2.0));
        let to = State { p, v, a, j: DVec3::Z, ..Default::default() };
        let (cp, cv) = correct_4th(h, &from, &to);
        assert!((cp - p).length() < 1e-15 && (cv - v).length() < 1e-15);
        let (cp, cv) = correct_8th(h, &from, &to);
        assert!((cp - p).length() < 1e-15 && (cv - v).length() < 1e-15);
        let to8 = predict_8th(h, &State { c: DVec3::X, ..from });
        assert_eq!(to8.s, DVec3::new(2.0, 0.0, 0.0));
        assert_eq!(calculate_error(DVec3::ZERO, DVec3::ZERO), -1.0);
        assert_eq!(calculate_error(DVec3::X, DVec3::X * 3.0), 0.0);
        assert_eq!(calculate_error(DVec3::X, DVec3::Y), 1.0);
    }

    /// One frame of `delta_time` 1/60 s at `speed`, unbudgeted.
    pub(crate) fn frame(speed: f64) -> FrameInput<'static> {
        let (dt, budget) = (1.0 / 60.0, SubstepBudget::Unbudgeted);
        FrameInput { delta_time: dt, smooth_delta_time: dt, speed, budget, fps: 60.0, tick_count: 0 }
    }

    #[test]
    fn earth_sun_year_has_the_orbit_period() {
        // port guide §4 step 4: a year of the Earth-Sun pair through `step_frame` (about a day a frame) goes round in
        // step 3's T = 3.154343e7 s (grav §8; the test-particle period, GM of the Sun only).
        let speed = 86400.0 * 60.0;
        let (mut w, e, s) = earth_sun_world(true);
        w.simulation.target_time_step_per_real_sec = speed;
        let angle = |w: &UsWorld| {
            let r = w.body(e).unwrap().position.value - w.body(s).unwrap().position.value;
            r.z.atan2(r.x)
        };
        let (mut t_prev, mut total, mut a_prev) = (0.0, 0.0, angle(&w));
        let mut period = None;
        while period.is_none() && t_prev < 4e7 {
            w.step_frame(frame(speed));
            let t = w.state.elapsed_time;
            let mut da = angle(&w) - a_prev;
            if da < -std::f64::consts::PI {
                da += std::f64::consts::TAU;
            }
            if total + da >= std::f64::consts::TAU {
                period = Some(t_prev + (t - t_prev) * (std::f64::consts::TAU - total) / da);
            }
            total += da;
            a_prev += da;
            t_prev = t;
        }
        let period = period.expect("one revolution");
        let t_step3 = 3.154343e7;
        assert!(((period - t_step3) / t_step3).abs() < 2e-5, "{period} s vs {t_step3} s");
        // The relative orbit's own Kepler period (μ = G(M + m), from the start state) agrees more tightly.
        let (r, v) = (1.495978707e11, 29780.0);
        let mu = G_LITERAL * (SUN_MASS + EARTH_MASS);
        let a = 1.0 / (2.0 / r - v * v / mu);
        let kepler = std::f64::consts::TAU * (a * a * a / mu).sqrt();
        assert!(((period - kepler) / kepler).abs() < 1e-6, "{period} s vs Kepler {kepler} s");
    }

    #[test]
    fn two_bodies_conserve_momentum() {
        // Two attracting bodies (Earth and Moon, 8th order, mutual strongest attractors so they always step together)
        // keep Σ m·v to 1e-12 of Σ m|v| over 1,000 frames of a day each.
        let speed = 86400.0 * 60.0;
        let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), speed);
        let (m_earth, m_moon) = (5.9722e24, 7.342e22);
        let v_moon = 1022.0;
        let mut earth = Body::new(BodyKind::Celestial);
        earth.mass.value = m_earth;
        earth.radius.value = 6.371e6;
        earth.velocity.value = DVec3::new(0.0, 0.0, -v_moon * m_moon / m_earth);
        let mut moon = Body::new(BodyKind::Celestial);
        moon.mass.value = m_moon;
        moon.radius.value = 1.7374e6;
        moon.position.value = DVec3::new(3.844e8, 0.0, 0.0);
        moon.velocity.value = DVec3::new(0.0, 0.0, v_moon);
        let ids: Vec<BodyId> = vec![w.add_body(earth).unwrap(), w.add_body(moon).unwrap()];
        let momentum = |w: &UsWorld| {
            ids.iter().map(|&id| w.body(id).unwrap()).fold(DVec3::ZERO, |p, b| p + b.velocity.value * b.mass.value)
        };
        let scale = 2.0 * m_moon * v_moon;
        let p0 = momentum(&w);
        for _ in 0..1000 {
            w.step_frame(frame(speed));
        }
        let drift = (momentum(&w) - p0).length();
        assert!(drift < 1e-12 * scale, "drift {drift:e} of {scale:e}");
        assert!(w.state.elapsed_time > 8e7, "the run covered about 1,000 days");
    }
}
