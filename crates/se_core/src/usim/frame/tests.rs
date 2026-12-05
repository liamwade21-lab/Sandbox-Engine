//! The frame driver's and the clock's tests, through the real integrator where a test runs `step_frame`.

use glam::DVec3;

use super::*;
use crate::usim::body::{Body, BodyKind};
use crate::usim::config::{Settings, TimeStepPerformance};
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::world::Command;

const DT_60: f32 = 1.0 / 60.0;

fn input(speed: f64, budget: SubstepBudget<'_>) -> FrameInput<'_> {
    FrameInput { delta_time: DT_60, smooth_delta_time: DT_60, speed, budget, fps: 60.0, tick_count: 0 }
}

fn planet() -> Body {
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = 5.97e24;
    b.radius.value = 6.371e6;
    b
}

/// A live body with its step fields set by hand, to show the clock's rules alone (the frame-level tests below run
/// the real integrator).
fn live_body_with_safe_step(w: &mut UsWorld, safe: f64) -> BodyId {
    let id = w.add_body(planet()).unwrap();
    w.try_init_bodies();
    let nb = w.body_mut(id).unwrap().n_body_member.as_mut().unwrap();
    nb.safe_timestep = safe;
    nb.target_timestep = safe;
    nb.accumulated_time = 0.0;
    id
}

/// The substep loop with a stand-in for the predictor and final corrector: every body accumulates `dt`, and a body
/// whose step ends starts a new one of its safe length (arch §8's 300 s and 500 s, which no real body has). Returns
/// the substep dts that advanced time.
fn run_substeps_with_stand_in_integrator(w: &mut UsWorld) -> Vec<f64> {
    let mut dts = Vec::new();
    for _ in 0..w.state.step_context.max_steps {
        timestep_system(w);
        let dt = w.state.step_context.timestep;
        if dt <= 0.0 {
            continue;
        }
        dts.push(dt);
        for id in w.live_ids() {
            let nb = w.body_mut(id).unwrap().n_body_member.as_mut().unwrap();
            nb.accumulated_time += dt;
            if nb.accumulated_time >= nb.target_timestep {
                nb.accumulated_time = 0.0;
                nb.target_timestep = nb.safe_timestep;
            }
        }
    }
    dts
}

/// A world past its first frames, with arch §8's two bodies (safe steps 300 s and 500 s) and `DesiredDelta` set.
fn arch8_world(average_estimated_max_steps: f64) -> (UsWorld, BodyId) {
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 86400.0);
    let a = live_body_with_safe_step(&mut w, 300.0);
    live_body_with_safe_step(&mut w, 500.0);
    w.frame.delta_time = DT_60;
    configuration_system(&mut w);
    w.state.elapsed_step_count = 10;
    w.state.elapsed_time = 1000.0;
    w.config.performance.average_estimated_max_steps = average_estimated_max_steps;
    (w, a)
}

#[test]
fn arch8_desired_delta() {
    // arch §8 step 1: the f32 1/60 widened, times 86400.
    let (w, _) = arch8_world(40.0);
    assert_eq!(w.config.desired_delta, 1440.0000751018524);
}

#[test]
fn arch8_max_steps_and_substep_dts() {
    // arch §8 steps 2-3: lowest = 300, maxStepCount = 40, maxSteps = 5; substeps 300 then 200.
    let (mut w, a) = arch8_world(40.0);
    estimate_required_substeps(&mut w);
    assert_eq!(w.state.lowest_safe_timestep, 300.0);
    assert_eq!(w.state.slowest_entity, Some(a));
    assert_eq!(w.state.step_context.max_steps, 5);
    assert_eq!(w.state.step_context.requested_time, 1440.0000751018524);
    let dts = run_substeps_with_stand_in_integrator(&mut w);
    assert_eq!(&dts[..2], &[300.0, 200.0]);
}

#[test]
fn arch8_budget_at_three_advances_600_s() {
    // arch §8 step 5: averageEstimatedMaxSteps = 3 gives maxSteps = 3: 300 + 200 + 100 = 600 s, the rest dropped.
    let (mut w, _) = arch8_world(3.0);
    estimate_required_substeps(&mut w);
    assert_eq!(w.state.step_context.max_steps, 3);
    let dts = run_substeps_with_stand_in_integrator(&mut w);
    assert_eq!(dts, vec![300.0, 200.0, 100.0]);
    simulation_properties_system(&mut w);
    assert_eq!(w.state.advance_time, 600.0);
    assert_eq!(w.state.step_count, 3);
}

#[test]
fn budget_rounds_half_to_even_and_starts_at_one() {
    let (mut w, _) = arch8_world(2.5);
    estimate_required_substeps(&mut w);
    assert_eq!(w.state.step_context.max_steps, 2, "round(2.5) = 2 (half to even)");
    // After a load the averages are 0: maxStepCount = max(1, 0) = 1 (arch §5.5).
    let (mut w, _) = arch8_world(0.0);
    estimate_required_substeps(&mut w);
    assert_eq!(w.state.step_context.max_steps, 1);
}

#[test]
fn frame_cap() {
    // arch §5.4: Time.deltaTime is capped at 0.10000000149011612 s, so below 10 fps the sim runs slower.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let slow = FrameInput {
        delta_time: 0.5,
        smooth_delta_time: 0.5,
        speed: 600.0,
        budget: SubstepBudget::Unbudgeted,
        fps: 2.0,
        tick_count: 0,
    };
    w.step_frame(slow);
    assert_eq!(w.frame.delta_time as f64, 0.10000000149011612);
    assert_eq!(w.frame.smooth_delta_time, 0.5, "Unity does not cap smoothDeltaTime");
    assert_eq!(w.config.desired_delta, 600.0 * 0.10000000149011612);
}

#[test]
fn first_frames_advance_1e_minus_5() {
    // arch §5.4: targetAdvanceDt = 1E-05 while ElapsedStepCount <= 1 or ElapsedTime == 0.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let out = w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    assert_eq!(out, FrameOutput { advance_time: 1E-05, step_count: 1 });
    let out = w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    assert_eq!(out, FrameOutput { advance_time: 1E-05, step_count: 1 });
    assert_eq!((w.state.elapsed_step_count, w.state.elapsed_time), (2, 2E-05));
    let out = w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    assert_eq!(out.advance_time, 10.000000521540642);
    // ElapsedTime == 0 alone also keeps the 1E-05 target.
    w.state.elapsed_time = 0.0;
    estimate_required_substeps(&mut w);
    assert_eq!(w.state.step_context.requested_time, 1E-05);
}

/// Earth and Ceres as in the golden traces' R3a (`docs/golden-traces.md` §2: Ceres 11,825,707 m from Earth,
/// closing at 7,131.9 m/s), as live-to-be bodies of a world at `speed`.
fn earth_ceres_world(speed: f64) -> (UsWorld, BodyId, BodyId) {
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), speed);
    let mut earth = Body::new(BodyKind::Celestial);
    earth.mass.value = 5.9722e24;
    earth.radius.value = 6.371e6;
    let mut ceres = Body::new(BodyKind::Celestial);
    ceres.mass.value = 9.3838e20;
    ceres.radius.value = 392482.6;
    ceres.position.value = DVec3::new(-11825707.0, 0.0, 0.0);
    ceres.velocity.value = DVec3::new(7131.9, 0.0, 0.0);
    let e = w.add_body(earth).unwrap();
    let c = w.add_body(ceres).unwrap();
    (w, e, c)
}

/// A rock in a circular low orbit (7,000 km) around Earth, past the first frames at 86400 s/s (`DesiredDelta`
/// 1440.0000751018524 s). The rock (4th order, no `Attractor`) gets the pericentre step 256 s (grav §5.7); Earth
/// feels nothing, so its own step is double.MaxValue.
fn low_orbit_world() -> (UsWorld, BodyId, BodyId) {
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 86400.0);
    let earth = w.add_body(planet()).unwrap();
    let mut rock = Body::new(BodyKind::Other);
    rock.mass.value = 1e15;
    rock.radius.value = 1000.0;
    rock.position.value = DVec3::new(7.0e6, 0.0, 0.0);
    rock.velocity.value = DVec3::new(0.0, 0.0, (6.6740831E-11 * 5.97e24 / 7.0e6f64).sqrt());
    let rock = w.add_body(rock).unwrap();
    w.state.elapsed_step_count = 10;
    w.state.elapsed_time = 1000.0;
    w.state.step_context.simulation_time = 1000.0;
    (w, earth, rock)
}

/// The lengths of the steps a body took in the last frame, from its `SubstepState` buffer.
fn steps_taken(w: &UsWorld, id: BodyId) -> Vec<f64> {
    let s = &w.body(id).unwrap().substep_state;
    s.windows(2).map(|p| p[1].simulation_time - p[0].simulation_time).collect()
}

#[test]
fn golden_600_cadence() {
    // port guide §4 step 1, any R3 scene's summary.csv (here R3_1/R3a_earth_ceres_dev): two load frames of
    // 1E-05 s, then frame 0 at step 3, sim time 10.000020521540641, then +10.000000521540642 a frame; Earth and
    // Ceres through the real integrator (their safe steps are far above 10 s).
    let (mut w, a, _) = earth_ceres_world(600.0);
    w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    // summary.csv: frame, step, stepCount, advance, simtime.
    let rows: [(i64, i32, f64, f64); 4] = [
        (3, 1, 10.000000521540642, 10.000020521540641),
        (4, 1, 10.000000521540642, 20.000021043081283),
        (5, 1, 10.000000521540642, 30.000021564621925),
        (6, 1, 10.000000521540642, 40.000022086162566),
    ];
    for (step, step_count, advance, simtime) in rows {
        let out = w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
        assert_eq!(w.state.elapsed_step_count, step);
        assert_eq!(out.step_count, step_count);
        assert_eq!(out.advance_time, advance);
        assert_eq!(w.state.elapsed_time, simtime);
        assert_eq!(w.config.desired_delta, 10.000000521540642);
    }
    assert!(w.state.lowest_safe_timestep > 10.000000521540642);
    // Age follows AdvanceTime; the calendar runs one frame behind.
    assert_eq!(w.body(a).unwrap().age.value, 2E-05 + 4.0 * 10.000000521540642);
    assert!(w.simulation.time_passed < w.state.elapsed_time);
}

#[test]
fn substeps_from_the_real_safe_steps() {
    // arch §8 through `step_frame`. Its 300 s and 500 s steps cannot come out of the integrator (every safe step
    // is a power of two or double.MaxValue, grav §5.7), so the same rules are shown with the rock's 256 s:
    // maxSteps = ceil(1440.0000751 / 256) = 6; five substeps of the smallest pending step, then the rest.
    let (mut w, earth, rock) = low_orbit_world();
    let out = w.step_frame(input(86400.0, SubstepBudget::Unbudgeted));
    assert_eq!(w.state.lowest_safe_timestep, 256.0);
    assert_eq!(w.state.slowest_entity, Some(rock));
    assert_eq!(w.state.step_context.max_steps, 6);
    assert_eq!(out, FrameOutput { advance_time: 1440.0000751018524, step_count: 6 });
    let mut expected = vec![256.0; 5];
    expected.push(1440.0000751018524 - 1280.0);
    assert_eq!(steps_taken(&w, rock), expected);
    // Earth's own step is double.MaxValue, but it is the rock's orbital parent, so the orbit tree makes it step
    // whenever the rock does (arch §5.2).
    assert_eq!(w.body(earth).unwrap().n_body_member.unwrap().safe_timestep, f64::MAX);
    assert_eq!(steps_taken(&w, earth), expected);
}

#[test]
fn leftover_time_is_dropped() {
    // arch §5.4, §8 step 5: with a fixed cap of 3 substeps of 256 s, 768 s of the 1440 s advance; the rest is not
    // carried.
    let (mut w, _, _) = low_orbit_world();
    for frame in 1..=2 {
        let out = w.step_frame(input(86400.0, SubstepBudget::Fixed(3)));
        assert_eq!(out, FrameOutput { advance_time: 768.0, step_count: 3 });
        assert_eq!(w.state.step_context.requested_time, 1440.0000751018524, "no carry-over");
        assert_eq!(w.state.elapsed_time, 1000.0 + 768.0 * frame as f64);
    }
}

#[test]
fn suspended_bodies_do_not_age() {
    // `DOTS/AgeSystem.cs:21`: `[WithAll(NBodyMember)]`.
    let (mut w, earth, ceres) = earth_ceres_world(600.0);
    w.try_init_bodies();
    w.body_mut(ceres).unwrap().n_body_member = None;
    w.state.elapsed_step_count = 10;
    w.state.elapsed_time = 1.0;
    w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    assert_eq!(w.body(earth).unwrap().age.value, 10.000000521540642);
    assert_eq!(w.body(ceres).unwrap().age.value, 0.0);
}

#[test]
fn a_bad_clock_reading_is_skipped() {
    // A NaN reading before the substep loop skips that frame's budget update; later frames learn as before.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let times = [10.000, f64::NAN, 10.003, 10.004, 10.020, 10.021, 10.023, 10.024];
    let mut i = 0;
    let mut clock = || {
        let t = times[i];
        i += 1;
        t
    };
    w.step_frame(input(600.0, SubstepBudget::RealTime(&mut clock)));
    let p = w.config.performance;
    assert_eq!(p, TimeStepPerformance { frame_start_time: 10.0, frame_end_time: 10.004, ..Default::default() });
    w.step_frame(input(600.0, SubstepBudget::RealTime(&mut clock)));
    let p = w.config.performance;
    assert!(p.average_step_realtime_taken.is_finite() && p.average_steps_taken == 0.1, "{p:?}");
    assert_eq!(p.advance_realtime_taken, (10.023 - 10.021) * 1000.0);
}

#[test]
fn no_bodies_still_advance() {
    // arch §7: lowest = double.MaxValue, so maxSteps = 1 and dt = remainingTime.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    w.state.elapsed_step_count = 2;
    w.state.elapsed_time = 1.0;
    let out = w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    assert_eq!(out, FrameOutput { advance_time: 10.000000521540642, step_count: 1 });
}

#[test]
fn speed_change_lands_next_frame_and_zero_pauses() {
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    w.state.elapsed_step_count = 2;
    w.state.elapsed_time = 1.0;
    let out = w.step_frame(input(0.0, SubstepBudget::Unbudgeted));
    assert_eq!(out.advance_time, 10.000000521540642, "this frame still uses last frame's speed");
    let out = w.step_frame(input(0.0, SubstepBudget::Unbudgeted));
    assert_eq!(out, FrameOutput { advance_time: 0.0, step_count: 0 });
    assert_eq!(w.state.step_context.max_steps, 0);
    let elapsed = w.state.elapsed_time;
    w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    assert_eq!(w.state.elapsed_time, elapsed, "paused again: the 600 reaches ConfigurationSystem next frame");
}

#[test]
fn orbit_tree_sync_closes_parents_steps() {
    // arch §5.2: the child's step ends at this substep; its parent's and grandparent's are made to end too.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let child = live_body_with_safe_step(&mut w, 100.0);
    let parent = live_body_with_safe_step(&mut w, 1000.0);
    let grand = live_body_with_safe_step(&mut w, 1000.0);
    let lone = live_body_with_safe_step(&mut w, 1000.0);
    w.body_mut(child).unwrap().orbital_info.orbital_parent = Some(parent);
    w.body_mut(parent).unwrap().orbital_info.orbital_parent = Some(grand);
    w.state.step_context.initialize(0.0, 5000.0, 0.0, 10, true);
    timestep_system(&mut w);
    assert_eq!(w.state.step_context.timestep, 100.0);
    let target = |w: &UsWorld, id| w.body(id).unwrap().n_body_member.unwrap().target_timestep;
    assert_eq!(target(&w, parent), 0.0);
    assert_eq!(target(&w, grand), 0.0);
    assert_eq!(target(&w, lone), 1000.0);
    assert_eq!(target(&w, child), 100.0);
}

#[test]
fn strongest_attractor_sync_skips_the_parent_test() {
    // The attractor variant closes an attractor even when the attractor's own parent is the child.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let child = live_body_with_safe_step(&mut w, 100.0);
    let attractor = live_body_with_safe_step(&mut w, 1000.0);
    w.body_mut(child).unwrap().orbital_info.strongest_attractor = Some(attractor);
    w.body_mut(attractor).unwrap().orbital_info.orbital_parent = Some(child);
    w.state.step_context.initialize(0.0, 5000.0, 0.0, 10, true);
    timestep_system(&mut w);
    assert_eq!(w.body(attractor).unwrap().n_body_member.unwrap().target_timestep, 0.0);
}

#[test]
fn real_time_budget_timers() {
    // arch §5.5 with the caller's clock: frame start 10.000, before the loop 10.001, after 10.003, end 10.004.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let times = [10.000, 10.001, 10.003, 10.004];
    let mut i = 0;
    let mut clock = || {
        let t = times[i];
        i += 1;
        t
    };
    w.step_frame(input(600.0, SubstepBudget::RealTime(&mut clock)));
    let p = w.config.performance;
    let frame_len = (1f32 / 30.030029296875f32) as f64;
    assert!((frame_len - ((10.0 - 0.0) + (10.001 - 10.0))) * 1000.0 < 1.0);
    assert_eq!(p.budget_max_time_ms, 1.0, "after a load frameEndTime is 0, so 'outside' is the whole uptime");
    assert_eq!(p.advance_realtime_taken, (10.003 - 10.001) * 1000.0);
    assert_eq!(p.average_steps_taken, 0.1);
    assert_eq!(p.frame_end_time, 10.004);
    assert!(!w.config.unbudgeted_substepping);
}

#[test]
fn command_buffers_play_at_their_place() {
    // PostIntegrator plays before the collision buffers, which play before Fragmentation; each in queue order.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let id = live_body_with_safe_step(&mut w, f64::MAX);
    let mut frag = Body::new(BodyKind::Fragment);
    frag.mass.value = 1.0;
    // No `InstantiateFragment`: with one but no source, `InstantiateFragmentSystem` destroys it, as US does.
    frag.instantiate_fragment = None;
    w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(frag.clone())));
    let then_three = Box::new(|b: &mut Body| b.composition.softness = b.composition.softness * 10.0 + 3.0);
    w.queue(CommandBuffer::PostCollisionEvents, Command::EditBody(id, then_three));
    w.queue(CommandBuffer::CollisionDetection, Command::EditBody(id, Box::new(|b| b.composition.softness = 2.0)));
    frag.mass.value = 2.0;
    w.queue(CommandBuffer::PostIntegrator, Command::CreateBody(Box::new(frag)));
    w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    assert_eq!(w.body(id).unwrap().composition.softness, 23.0);
    let made: Vec<(i32, f64)> =
        w.bodies().filter(|(_, b)| b.kind == BodyKind::Fragment).map(|(i, b)| (i.index, b.mass.value)).collect();
    assert_eq!(made, vec![(1, 2.0), (2, 1.0)], "the PostIntegrator fragment is created first");
}

#[test]
fn add_and_remove_report_in_the_frame() {
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let a = w.add_body(planet()).unwrap();
    w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    assert_eq!(w.report().events, vec![ReportEvent::BodyAdded { id: a }]);
    w.remove_body(a, KillReason::Deletion).unwrap();
    assert!(w.body(a).is_some(), "removed by the next frame's DestroyEntitySystem");
    w.step_frame(input(600.0, SubstepBudget::Unbudgeted));
    assert_eq!(w.report().events, vec![ReportEvent::BodyRemoved { id: a, reason: KillReason::Deletion }]);
    assert!(w.body(a).is_none());
}
