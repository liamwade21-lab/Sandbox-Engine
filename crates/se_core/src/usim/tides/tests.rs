//! Tides against tidal §8's worked examples (`tools/t07_worked_example.py` and its independent check
//! `tools/v07_worked_example.py`, outputs `data/t07/worked_example.txt` and `data/v07/worked_example.txt`, the digits
//! typed in below), and the systems' rules through `step_frame`.

use glam::{DMat3, DVec3, Quat, Vec3};

use super::deformation::{compute_force, ForceInput, ForceJob};
use super::equations::{orbital_period, steady_state_deformation, tidal_heating, tidal_locking_rate, MAX_DEFORMATION};
use super::heating::{heating_power, HeatingOrbit};
use super::integrate::deformation_job;
use super::locking::{tidal_locking, Locked, Parent};
use super::shape::compute_j2;
use super::tensor::tidal_tensor;
use super::*;
use crate::usim::body::{Body, BodyKind, Tags};
use crate::usim::config::{Settings, G_LITERAL};
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::gravity::{Attractor, AttractorState};
use crate::usim::ids::BodyId;
use crate::usim::maths::{diagonal, diagonal_matrix, mul, rows, transpose};
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::spin::{orientation_integrator_system, AngularAcceleration};
use crate::usim::world::UsWorld;

const G: f64 = G_LITERAL;

/// `|a - b| / |b|` against a printed value.
fn close(a: f64, printed: f64, tol: f64) {
    assert!(((a - printed) / printed).abs() < tol, "{a:.12e} vs {printed:.12e}");
}

fn earth_source(position: DVec3) -> AttractorState {
    AttractorState {
        id: BodyId { index: 99, version: 1 },
        position,
        velocity: DVec3::ZERO,
        acceleration_intermediate: DVec3::ZERO,
        jerk_intermediate: DVec3::ZERO,
        mass: 5.972e24,
        radius: 6.371e6,
        rotation: Quat::IDENTITY,
        angular_velocity: DVec3::ZERO,
        j2value: 0.0,
        sign: 1.0,
    }
}

#[test]
fn moon_tidal_tensor_from_earth() {
    // tidal §8.1: Earth (5.972e24 kg) at +x, 3.844e8 m: diag(1.403432e-11, -7.017158e-12, -7.017158e-12) 1/s².
    let t = tidal_tensor(None, DVec3::ZERO, 1.7374e6, &[earth_source(DVec3::new(3.844e8, 0.0, 0.0))], G);
    close(t.x_axis.x, 1.403432e-11, 1e-6);
    close(t.y_axis.y, -7.017158e-12, 1e-6);
    close(t.z_axis.z, -7.017158e-12, 1e-6);
    assert_eq!((t.x_axis.y, t.x_axis.z, t.y_axis.z), (0.0, 0.0, 0.0));
    // The source itself and a coincident source are skipped; overlapping bodies are pulled apart to touching.
    let own = AttractorState { id: BodyId { index: 1, version: 1 }, ..earth_source(DVec3::ZERO) };
    assert_eq!(tidal_tensor(Some(own.id), DVec3::ZERO, 1.0, &[own], G), DMat3::ZERO);
    assert_eq!(tidal_tensor(None, DVec3::ZERO, 1.0, &[earth_source(DVec3::ZERO)], G), DMat3::ZERO);
    let inside = tidal_tensor(None, DVec3::ZERO, 1.7374e6, &[earth_source(DVec3::new(1e6, 0.0, 0.0))], G);
    let touching = tidal_tensor(None, DVec3::ZERO, 1.7374e6, &[earth_source(DVec3::new(6.371e6 + 1.7374e6, 0.0, 0.0))], G);
    assert!((inside - touching).abs_diff_eq(DMat3::ZERO, 1e-20));
}

#[test]
fn earth_spin_only_steady_state() {
    // tidal §8.4: ω = 7.2921159e-5 about +y, M 5.972e24, R 6.371e6, ρ 5514, cohesion 0, 50 iterations:
    // F = diag(1.000575418, 0.998849163, 1.000575418), flattening 1 - Fyy/Fxx = 1.725262e-3, shape inertia
    // diag(1.998850819, 2.002302335, 1.998850819).
    let f = spin_only_steady_state(DVec3::new(0.0, 7.2921159e-5, 0.0), 0.0, 5.972e24, 6.371e6, 5514.0, G);
    let d = diagonal(&f);
    close(d.x, 1.000575418, 1e-9);
    close(d.y, 0.998849163, 1e-9);
    close(d.z, 1.000575418, 1e-9);
    close(1.0 - d.y / d.x, 1.725262e-3, 1e-6);
    let it = diagonal(&DeformationState::new(f).inertia_tensor());
    close(it.x, 1.998850819, 1e-9);
    close(it.y, 2.002302335, 1e-9);
    close(it.z, 1.998850819, 1e-9);
    // Cohesion that beats the spin keeps the body round (§5.2).
    let round = spin_only_steady_state(DVec3::new(0.0, 7.2921159e-5, 0.0), 1e12, 5.972e24, 6.371e6, 5514.0, G);
    assert_eq!(round, DMat3::IDENTITY);
}

/// tidal §8.5's shape: `Ry(10°) diag(1.01, 0.995, 0.995) Ryᵀ`, its bulge 10° ahead of a raiser on +x.
fn torque_test_shape() -> DMat3 {
    let (c, s) = (10f64.to_radians().cos(), 10f64.to_radians().sin());
    let ry = rows(c, 0.0, s, 0.0, 1.0, 0.0, -s, 0.0, c);
    mul(&mul(&ry, &diagonal_matrix(DVec3::new(1.01, 0.995, 0.995))), &transpose(&ry))
}

fn torque_test_input() -> ForceInput {
    ForceInput {
        mass: 7.342e22,
        radius: 1.7374e6,
        density: 3344.0,
        rotation: Quat::IDENTITY,
        spin: DVec3::new(0.0, 1e-5, 0.0),
        cohesion: 0.0,
        stress: diagonal_matrix(DVec3::new(2.0, -1.0, -1.0) * 1e-11),
        locked: false,
    }
}

const TORQUE_JOB: ForceJob = ForceJob { g: G, locking_mult: 1.0, self_gravity_mult: 1.0, tidal_mult: 1.0 };

#[test]
fn torque_sign_test() {
    // tidal §8.5 (pins the `AxialVector` convention): DeformationAcceleration rows
    // (-9.526833355e-07, 0, 4.807881733e-09), (0, -9.255462697e-07, 0), (4.807804778e-09, 0, -9.262945290e-07);
    // Forces = (0, -3.847726611e-14, 0) (it opposes the spin: despinning); Precession = 0; the 10-iteration steady shape
    // (v07's extra line) diag(1.000028595, 0.999959064, 1.000012549).
    let mut def = DeformationState::new(torque_test_shape());
    let aa = compute_force(&TORQUE_JOB, &mut def, &torque_test_input());
    let da = def.deformation_acceleration;
    let row = |r: usize| DVec3::new(da.x_axis[r], da.y_axis[r], da.z_axis[r]);
    for (got, want) in [
        (row(0), [-9.526833355e-07, 0.0, 4.807881733e-09]),
        (row(1), [0.0, -9.255462697e-07, 0.0]),
        (row(2), [4.807804778e-09, 0.0, -9.262945290e-07]),
    ] {
        for k in 0..3 {
            if want[k] == 0.0 {
                assert!(got[k].abs() < 1e-22, "{got}");
            } else {
                close(got[k], want[k], 1e-9);
            }
        }
    }
    assert!(aa.forces.x.abs() < 1e-26 && aa.forces.z.abs() < 1e-26, "{}", aa.forces);
    close(aa.forces.y, -3.847726611e-14, 1e-9);
    assert_eq!(aa.precession, DVec3::ZERO, "a spin along a principal axis does not precess");
    let ss = diagonal(&def.steady_state_deformation);
    close(ss.x, 1.000028595, 1e-9);
    close(ss.y, 0.999959064, 1e-9);
    close(ss.z, 1.000012549, 1e-9);
    // `LockDeformation`: no torque.
    let mut locked = DeformationState::new(torque_test_shape());
    let aa = compute_force(&TORQUE_JOB, &mut locked, &ForceInput { locked: true, ..torque_test_input() });
    assert_eq!(aa.forces, DVec3::ZERO);
}

#[test]
fn torque_reaches_the_spin_on_the_next_substep() {
    // tidal §8.5: after one 60 s substep with SC = 0 and dF = 0, ω = (0, 9.999997691364e-06, 0); the accelerations are
    // used up (tidal §4: one substep only).
    let mut def = DeformationState::new(torque_test_shape());
    let aa = compute_force(&TORQUE_JOB, &mut def, &torque_test_input());
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 0.0);
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = 7.342e22;
    b.radius.value = 1.7374e6;
    b.angular_velocity.value = DVec3::new(0.0, 1e-5, 0.0);
    b.angular_acceleration = aa;
    b.deformation_state = Some(Box::new(DeformationState { deformation_rate: DMat3::ZERO, ..def }));
    let id = w.add_body(b).unwrap();
    w.try_init_bodies();
    w.state.step_context.timestep = 60.0;
    orientation_integrator_system(&mut w);
    let b = w.body(id).unwrap();
    assert_eq!((b.angular_velocity.value.x, b.angular_velocity.value.z), (0.0, 0.0));
    assert!((b.angular_velocity.value.y - 9.999997691364e-06).abs() < 1e-18, "{:.15e}", b.angular_velocity.value.y);
    assert_eq!(b.angular_acceleration, AngularAcceleration::default());
}

#[test]
fn moon_locking_rate_and_lerp_weight() {
    // tidal §8.2: the Moon (R 1.7374e6, ρ 3344, M 7.342e22) at a = 3.844e8 from Earth: P = 2.357468e6 s,
    // n = 2.665226e-6, TidalLockingRate = 7.125499e-12 1/s; a 1-day frame with SC = 1 moves the spin 6.156431e-07 of
    // the way to synchronous.
    let p = orbital_period(3.844e8, 5.972e24, 7.342e22, G);
    close(p, 2.357468e6, 1e-6);
    let n = 6.2831854820251465 / p;
    close(n, 2.665226e-6, 1e-6);
    close(tidal_locking_rate(3.844e8, 1.7374e6, 3344.0, n, 5.972e24, G), 7.125499e-12, 1e-6);
    let moon = Locked {
        mass: 7.342e22,
        radius: 1.7374e6,
        density: 3344.0,
        position: DVec3::new(3.844e8, 0.0, 0.0),
        velocity: DVec3::new(0.0, 0.0, 1022.0),
        rotation: Quat::IDENTITY,
        stability_criterion: 1.0,
        semi_major_axis: 3.844e8,
    };
    let earth = Parent { mass: 5.972e24, position: DVec3::ZERO, velocity: DVec3::ZERO };
    let (weight, target) = tidal_locking(&moon, &earth, 86400.0, G, 1.0);
    close(weight, 6.156431e-07, 1e-6);
    // The target is the orbit normal r × v (here -y) at the mean motion.
    let normal = DVec3::new(3.844e8, 0.0, 0.0).cross(DVec3::new(0.0, 0.0, 1022.0)).normalize();
    assert!((target - normal * n).length() < 1e-12 * n, "{target}");
    // A frame of half the rate's own time is capped at 0.5 (port guide §6.2).
    assert_eq!(tidal_locking(&moon, &earth, 1e20, G, 1.0).0, 0.5);
    // tidal §7: with G = 0 the rate is NaN, and Unity's `min(NaN, 0.5)` is 0.5: the spin is halved every frame.
    assert_eq!(tidal_locking(&moon, &earth, 86400.0, 0.0, 1.0).0, 0.5);
}

#[test]
fn io_heating() {
    // tidal §8.3: Io (R 1.8216e6, M 8.93e22) about Jupiter (1.898e27 kg) at a = 4.217e8, e = 0.0041:
    // P = 1.528731e5 s, TidalHeating = 7.494359e14 W.
    let p = orbital_period(4.217e8, 1.898e27, 8.93e22, G);
    close(p, 1.528731e5, 1e-6);
    close(tidal_heating(4.217e8, 1.898e27, 1.8216e6, 0.0041, p, G), 7.494359e14, 1e-6);
    // Through the job: with SC = 1 the heating is the analytic term; with SC = 0 and no deformation rate it is 0.
    let mut def = DeformationState::new(DMat3::IDENTITY);
    def.stability_criterion = 1.0;
    let orbit = HeatingOrbit { parent_mass: Some(1.898e27), semi_major_axis: 4.217e8, eccentricity: 0.0041 };
    let rho = 8.93e22 / (4.0 / 3.0 * std::f64::consts::PI * 1.8216e6f64.powi(3));
    close(heating_power(&def, 8.93e22, 1.8216e6, rho, 1e13, 1500.0, 130.0, &orbit, G), 7.494359e14, 1e-6);
    def.stability_criterion = 0.0;
    assert_eq!(heating_power(&def, 8.93e22, 1.8216e6, rho, 1e13, 1500.0, 130.0, &orbit, G), 0.0);
    // Past e = 0.75 the analytic term is off (tidal §7).
    def.stability_criterion = 1.0;
    let eccentric = HeatingOrbit { eccentricity: 0.75, ..orbit };
    assert_eq!(heating_power(&def, 8.93e22, 1.8216e6, rho, 1e13, 1500.0, 130.0, &eccentric, G), 0.0);
}

#[test]
fn viscous_heating_of_a_shape_in_motion() {
    // tidal §5.9 by hand: F = I, dF = diag(1, -1, 0) 1e-6 /s (trace-free): L = dF, σ = 2η L, P = M/ρ · 2η |L|²; the
    // viscosity is cut by T0 / T above 273.15 K (T = 75 % of the way from core to surface).
    let mut def = DeformationState::new(DMat3::IDENTITY);
    def.deformation_rate = diagonal_matrix(DVec3::new(1e-6, -1e-6, 0.0));
    let orbit = HeatingOrbit { parent_mass: None, semi_major_axis: 0.0, eccentricity: 0.0 };
    let (m, r, rho) = (1e22, 1e6, 2387.3241463784303);
    let temperature = 1000.0 + 0.75 * (400.0 - 1000.0);
    let eta = 1e13 * (273.15 / temperature);
    let expected = m / rho * (2.0 * eta * 2e-12);
    close(heating_power(&def, m, r, rho, 1e13, 1000.0, 400.0, &orbit, G), expected, 1e-12);
}

#[test]
fn the_deformation_resolves_or_snaps() {
    // tidal §5.4: a frame shorter than half the stable step is a damped-oscillator step (SC 0); one longer than the
    // stable step snaps to the steady shape with the rate zeroed (SC 1); the trace is pushed back up towards 3.
    let mut def = DeformationState::new(torque_test_shape());
    compute_force(&TORQUE_JOB, &mut def, &torque_test_input());
    let mut short = def;
    deformation_job(&mut short, 1.7374e6, 3344.0, 1e13, G, 1.0);
    assert_eq!(short.stability_criterion, 0.0);
    assert!(short.deformation_rate != DMat3::ZERO);
    let mut long = def;
    deformation_job(&mut long, 1.7374e6, 3344.0, 1e13, G, 1e6);
    assert_eq!(long.stability_criterion, 1.0);
    assert_eq!(long.deformation_rate, DMat3::ZERO);
    assert_eq!(long.deformation, def.steady_state_deformation);
    // tidal §7: zero density and zero acceleration give SC = 1 (Unity's NaN-ignoring `saturate`), not NaN.
    let mut empty = DeformationState::new(DMat3::IDENTITY);
    deformation_job(&mut empty, 1.0, 0.0, 1e13, G, 1.0);
    assert_eq!(empty.stability_criterion, 1.0);
}

#[test]
fn j2_from_the_shape() {
    // tidal §5.6 with §8.4's Earth: the polar axis is the smallest eigenvalue's, so J2 = ½ k (I_pole - ½ (I_1 + I_2))
    // = ½ k (2.002302335 - 1.998850819), in f32, here with k = 0.33.
    let f = spin_only_steady_state(DVec3::new(0.0, 7.2921159e-5, 0.0), 0.0, 5.972e24, 6.371e6, 5514.0, G);
    let mut def = DeformationState::new(f);
    def.eigenvectors = crate::usim::maths::narrow(&crate::usim::maths::eigen_decomposition(&f).0);
    let (m, r) = (5.972e24, 6.371e6);
    let mut a = Attractor { use_j2: true, ..Default::default() };
    compute_j2(&mut a, &def, m, r, 0.33 * m * r * r);
    close(a.j2value, 0.5 * 0.33 * (2.002302335 - 1.998850819), 1e-4);
    // J2 off: 0; a custom J2 is kept.
    let mut off = Attractor { use_j2: false, j2value: 0.5, ..Default::default() };
    compute_j2(&mut off, &def, m, r, 0.33 * m * r * r);
    assert_eq!(off.j2value, 0.0);
    let mut custom = Attractor { use_j2: true, j2_mode: crate::usim::gravity::SimulatedMode::Custom, j2value: 0.5, ..Default::default() };
    compute_j2(&mut custom, &def, m, r, 0.33 * m * r * r);
    assert_eq!(custom.j2value, 0.5);
}

#[test]
fn constrain_clamps_the_eigenvalues() {
    // tidal §5.2: an eigenvalue past 1 ± 0.5 is clamped, the rest kept; a shape inside the bounds is returned as is.
    let wild = diagonal_matrix(DVec3::new(2.0, 0.2, 1.0));
    let c = super::equations::constrain_deformation(&wild, MAX_DEFORMATION);
    assert_eq!(diagonal(&c), DVec3::new(1.5, 0.5, 1.0));
    let tame = torque_test_shape();
    assert_eq!(super::equations::constrain_deformation(&tame, MAX_DEFORMATION), tame);
    // A huge force tensor is scaled down before the clamp (no NaN).
    let ss = steady_state_deformation(&(DMat3::IDENTITY * 1e3), 0.0, 1.0, 1.0, 1.0, G, 10, MAX_DEFORMATION);
    assert!(ss.is_finite());
}

// ---- The systems through `step_frame` ----------------------------------------------------------------------------------

fn frame(w: &mut UsWorld, speed: f64) {
    w.step_frame(FrameInput {
        delta_time: 1.0 / 60.0,
        smooth_delta_time: 1.0 / 60.0,
        speed,
        budget: SubstepBudget::Unbudgeted,
        fps: 60.0,
        tick_count: 0,
    });
}

fn celestial(mass: f64, radius: f64, spin: DVec3) -> Body {
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = mass;
    b.radius.value = radius;
    b.angular_velocity.value = spin;
    b
}

#[test]
fn a_new_celestial_is_stabilised_on_its_first_frame() {
    // tidal §4, §5.7: a code-made celestial has `StabilizeDeformation`; the first `DeformationSystem` (even paused)
    // sets the spin-only steady shape and removes it. Its eigenvalues are then the shape's.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 0.0);
    let spin = DVec3::new(0.0, 7.2921159e-5, 0.0);
    let mut b = celestial(5.972e24, 6.371e6, spin);
    b.density.value = 5514.0;
    b.constitution.as_mut().unwrap().cohesion = 0.0;
    assert!(b.tags.contains(Tags::STABILIZE_DEFORMATION));
    let id = w.add_body(b).unwrap();
    frame(&mut w, 0.0);
    let b = w.body(id).unwrap();
    assert!(!b.tags.contains(Tags::STABILIZE_DEFORMATION));
    let def = b.deformation_state.as_deref().unwrap();
    assert_eq!(def.deformation, spin_only_steady_state(spin, 0.0, 5.972e24, 6.371e6, 5514.0, G));
    let e = def.eigenvalues;
    assert!((e - Vec3::new(0.998849163, 1.000575418, 1.000575418)).abs().max_element() < 1e-6, "{e}");
    assert!((def.eigenvectors.row(0).abs() - Vec3::Y).length() < 1e-6, "the smallest axis is the pole");
}

#[test]
fn a_shape_past_the_clamp_breaks_up_the_next_frame() {
    // tidal §5.5: a shape stretched past 1.499 is clamped and orders total fragmentation through the end-of-frame
    // buffer; the break-up happens in the next frame (frag §4). (Spin alone does not get there: the self-gravity
    // function's `(3 ‖F - I‖)⁴` stiffens the steady shape first, a Moon spun at 3e-3 rad/s, ten times its break-up
    // rate, settles near eigenvalues 0.57 and 1.21; the clamp needs the dynamics to overshoot or a set shape.)
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let mut b = celestial(7.342e22, 1.7374e6, DVec3::ZERO);
    b.density.value = 3344.0;
    b.deformation_state = Some(Box::new(DeformationState::new(diagonal_matrix(DVec3::new(1.6, 0.8, 0.8)))));
    b.tags.remove(Tags::STABILIZE_DEFORMATION);
    let id = w.add_body(b).unwrap();
    let mut clamped_at = None;
    let mut broke_at = None;
    for f in 0..20 {
        frame(&mut w, 600.0);
        for e in &w.report().events {
            match *e {
                ReportEvent::DeformationClamped { id: c, stretched, .. } if c == id && clamped_at.is_none() => {
                    assert!(stretched);
                    clamped_at = Some(f);
                }
                ReportEvent::BreakUp { id: c } if c == id && broke_at.is_none() => broke_at = Some(f),
                _ => {}
            }
        }
        if broke_at.is_some() {
            break;
        }
    }
    let (c, b) = (clamped_at.expect("the clamp"), broke_at.expect("the break-up"));
    assert_eq!(b, c + 1, "one frame late");
    let e = w.body(id).unwrap().deformation_state.as_deref().unwrap().eigenvalues;
    assert!(e.max_element() <= 1.5 && e.min_element() >= 0.5, "{e}");
}

#[test]
fn tides_spin_a_moon_towards_its_planet() {
    // tidal §5.1, §5.3, §5.10 together: a non-spinning Moon placed near the Earth feels the tidal tensor (world frame)
    // and, once its bulge lags the line of centres, a torque; its spin grows from 0 within a few hundred seconds.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let mut earth = celestial(5.972e24, 6.371e6, DVec3::ZERO);
    earth.density.value = 5514.0;
    let mut moon = celestial(7.342e22, 1.7374e6, DVec3::ZERO);
    moon.density.value = 3344.0;
    moon.position.value = DVec3::new(3e7, 0.0, 0.0);
    moon.velocity.value = DVec3::new(0.0, 0.0, 3600.0);
    let _ = w.add_body(earth).unwrap();
    let id = w.add_body(moon).unwrap();
    for _ in 0..60 {
        frame(&mut w, 60.0);
    }
    let b = w.body(id).unwrap();
    let stress = b.tidal_effects.unwrap().stress;
    let gm_r3 = G * 5.972e24 / b.position.value.length().powi(3);
    assert!((stress.x_axis.x / (2.0 * gm_r3) - 1.0).abs() < 1e-2, "stretched along the line of centres");
    assert!(b.angular_velocity.value.length() > 0.0, "the tides spin it");
}

