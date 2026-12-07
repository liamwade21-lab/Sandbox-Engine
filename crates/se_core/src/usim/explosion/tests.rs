//! expl §8's worked example (`tools/v05_worked_example.py` → `data/v05/worked_example.txt`; numbers typed in) and
//! the explosion paths through `step_frame`.

use glam::DVec3;

use super::*;
use crate::usim::body::{Body, BodyKind};
use crate::usim::config::Settings;
use crate::usim::create::{from_mass_and_radius, known_body, CreationRandom};
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::world::BodyEdit;

/// expl §8's Earth: `M = 5.97219e24` kg, `R = 6371000` m, `ρ = M / (4/3 π R³)` (the shell's density is the DOTS
/// volume's, with the truncated third: `ExplosionForce::density`).
const M: f64 = 5.97219e24;
const R: f64 = 6371000.0;

fn rho() -> f64 {
    M / (4.0 / 3.0 * std::f64::consts::PI * R * R * R)
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs()
}

/// The tool's speed for expl §8's Earth (`data/v05/worked_example.txt` item 1).
const V_TOOL: f64 = 11126.930009220136;

#[test]
fn worked_example_arming() {
    // expl §8 item 1 (`worked_example.txt`, all digits): Q* 259486368.92502144 J/kg; the tool's E = 3MQ*, beta 0.75:
    // v 11126.930009220136 m/s, +619.042857150418 K; the auto path's E = MQ*, beta 1: v 13187.47260352016, +869.5471683429739.
    let (rho, q) = (rho(), critical_specific_impact_energy(R, rho()));
    assert!(close(rho, 5513.434, 1e-7), "{rho}");
    assert!(close(q, 259486368.92502144, 1e-12), "{q}");
    let v_tool = explode_tool_velocity(M, R, rho, 11186.0, None).expect("well above the escape-speed floor");
    assert!(close(v_tool, V_TOOL, 1e-12), "{v_tool}");
    assert!(close(TOOL_MAGNITUDE * M * q, 4.6491e33, 1e-4));
    assert!(close(shock_heating(v_tool), 619.042857150418, 1e-12));
    let v_auto = shock_velocity(M * q, R, rho, 1.0);
    assert!(close(v_auto, 13187.47260352016, 1e-12), "{v_auto}");
    assert!(close(shock_heating(v_auto), 869.5471683429739, 1e-12));
    // The inverse, and the tool's floor (1e-4 of the escape speed).
    assert!(close(explosion_energy(v_tool, R, rho, 0.75), TOOL_MAGNITUDE * M * q, 1e-12));
    assert_eq!(explode_tool_velocity(M, R, rho, 1e9, None), None);
}

/// expl §8's shell: the tool's speed, the Earth's radius and mass.
fn earth_shell() -> ExplosionForce {
    ExplosionForce {
        outer_radius: R,
        mass: M,
        expansion_speed: V_TOOL,
        wave_front_ratio: WAVE_FRONT_RATIO,
        dissipation_limit: DISSIPATION_LIMIT,
        ..Default::default()
    }
}

#[test]
fn worked_example_shell_timings() {
    // expl §8 item 3: initial density 5513.434144224216; with 60 s frames it is under 0.03 at t = 36600 s (outer
    // 413616638.3374542 m) and dissipates (< 0.001) at t = 115500 s (outer 1291531416.0649545 m).
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let id = w.create_shell(ExplosionShell { position: DVec3::ZERO, velocity: DVec3::ZERO, force: earth_shell(), nova: None });
    assert!(close(w.explosions.shells.get(id).unwrap().force.density(), 5513.434144224216, 1e-12));
    w.state.advance_time = 60.0;
    let (mut t, mut under_003) = (0.0, None);
    loop {
        w.report.clear();
        expand_explosion_system(&mut w);
        t += 60.0;
        let s = *w.explosions.shells.get(id).unwrap();
        if under_003.is_none() && s.force.density() < 0.03 {
            under_003 = Some((t, s.force.outer_radius));
        }
        if w.report.events.contains(&ReportEvent::ShellDissipated { shell: id }) {
            assert_eq!(t, 115500.0);
            assert!(close(s.force.outer_radius, 1291531416.0649545, 1e-12));
            break;
        }
        assert!(t < 2e5);
    }
    let (t03, outer) = under_003.unwrap();
    assert_eq!(t03, 36600.0);
    assert!(close(outer, 413616638.3374542, 1e-12));
    // Destroyed when the `PostCollisionEvents` buffer plays.
    w.play_command_buffer(crate::usim::world::CommandBuffer::PostCollisionEvents);
    assert_eq!(w.explosion_shells().count(), 0);
}

#[test]
fn worked_example_drag_on_the_moon() {
    // expl §8 item 4, "drag_first" (the drag sees the shell before its growth; `ForceIntegrationSystem` applies the
    // force the next frame): a Moon at rest 3.844e8 m away; first frame t = 33840 s, ρ 0.03768878056273365,
    // u 11126.930009220136 m/s, F 4.424990120841227e19 N, dv 0.036161728037384044 m/s; 263 frames inside; total dv
    // 5.525095857404968 m/s. (The oracle's drag uses Python's π, the port US's f32 π: 9e-8 apart.)
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let mut moon = Body::new(BodyKind::Celestial);
    moon.mass.value = 7.342e22;
    moon.radius.value = 1737400.0;
    moon.density.value = 3344.0;
    moon.position.value = DVec3::new(3.844e8, 0.0, 0.0);
    moon.temperature = Some(Default::default());
    let id = w.add_body(moon).unwrap();
    w.try_init_bodies();
    let shell = w.create_shell(ExplosionShell { position: DVec3::ZERO, velocity: DVec3::ZERO, force: earth_shell(), nova: None });
    w.config.desired_delta = 60.0;
    w.state.advance_time = 60.0;
    w.state.step_context.advanced_time = 60.0;
    let (mut t, mut frames, mut total, mut first) = (0.0, 0, 0.0, None);
    loop {
        let b = w.body_mut(id).unwrap();
        let dv = b.force.value / b.mass.value * 60.0;
        b.velocity.value += dv;
        b.force.value = DVec3::ZERO;
        total += dv.x;
        explosion_drag_system(&mut w);
        let f = w.body(id).unwrap().force.value;
        if f != DVec3::ZERO {
            frames += 1;
            first.get_or_insert((t, w.explosions.shells.get(shell).unwrap().force.density(), f.x));
        }
        expand_explosion_system(&mut w);
        t += 60.0;
        let s = w.explosions.shells.get(shell).unwrap().force;
        if s.inner_radius - 1737400.0 > 3.844e8 && frames > 0 {
            let b = w.body(id).unwrap();
            total += (b.force.value / b.mass.value * 60.0).x;
            break;
        }
    }
    let (t0, rho0, f0) = first.unwrap();
    assert_eq!(t0, 33840.0);
    assert!(close(rho0, 0.03768878056273365, 1e-12), "{rho0}");
    assert!(close(f0, 4.424990120841227e19, 2e-7), "{f0}");
    assert!(close(f0 / 7.342e22 * 60.0, 0.036161728037384044, 2e-7));
    assert_eq!(frames, 263);
    assert!(close(total, 5.525095857404968, 2e-7), "{total}");
    // P7's drag heating will sum `total_power`: the oracle's first value, on the grown shell (t = 33780 s + 60 s).
    let grown = ExplosionForce { outer_radius: R + V_TOOL * 33840.0, inner_radius: 0.7 * V_TOOL * 33840.0, ..earth_shell() };
    let p = grown.total_power(DVec3::ZERO, DVec3::ZERO, DVec3::new(3.844e8, 0.0, 0.0), DVec3::ZERO, 1737400.0);
    assert!(close(p, 2.4618278368111427e17, 1e-12), "{p}");
}

#[test]
fn worked_example_universal_drag() {
    // expl §8 item 7: a 1 km body at 1000 m/s, Cd 0.47, 0.1 kg/m³: −73827429413.79547 N added to x, y and z.
    let mut w = UsWorld::new(Settings { apply_universal_drag: true, ..Settings::default() }, Quirks::universe_sandbox(), 60.0);
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = 1e12;
    b.radius.value = 1000.0;
    b.velocity.value = DVec3::new(1000.0, 0.0, 0.0);
    let id = w.add_body(b).unwrap();
    w.try_init_bodies();
    w.state.advance_time = 60.0;
    global_drag_system(&mut w);
    let f = w.body(id).unwrap().force.value;
    assert!(close(f.x, -73827429413.79547, 1e-12) && f.x == f.y && f.y == f.z, "{f}");
    // Off by default.
    w.settings.apply_universal_drag = false;
    global_drag_system(&mut w);
    assert_eq!(w.body(id).unwrap().force.value, f);
}

#[test]
fn worked_example_shedding_rate() {
    // expl §8 item 5: in a shell of density 0.0377 (item 4's 0.03768878056273365) at the tool's speed, the Moon's `AvailableMass` grows by
    // 9.544390304620311e17 kg per 60 s frame (`Sphere.Area(R) ρ |u| Δ`).
    let rate = fragmentation::available_mass_growth(1737400.0, 0.03768878056273365, V_TOOL, 60.0);
    assert!(close(rate, 9.544390304620311e17, 1e-12), "{rate}");
}

/// A world with US's Earth (its catalog mass and radius), stepped `frames` frames of 1/60 s at `speed`.
fn earth_world(speed: f64) -> (UsWorld, BodyId) {
    let k = known_body("Earth").unwrap();
    let earth = from_mass_and_radius("Earth", k.mass, k.radius, None, Some(288.0), &mut CreationRandom::new(12345)).unwrap();
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), speed);
    let id = w.add_body(earth).unwrap();
    for _ in 0..3 {
        step(&mut w, speed);
    }
    (w, id)
}

fn step(w: &mut UsWorld, speed: f64) {
    w.step_frame(FrameInput {
        delta_time: 1.0 / 60.0,
        smooth_delta_time: 1.0 / 60.0,
        speed,
        budget: SubstepBudget::Unbudgeted,
        fps: 60.0,
        tick_count: 0,
    });
}

#[test]
fn the_tool_explosion_blows_the_earth_into_1536_fragments() {
    // expl §8 item 2 with the player default MaxNonAttracting 2048 and one explosion: int(0.75·2048) = 1536 fragments;
    // the body is ghosted and heated by the tool's +619.04 K at once (expl §5.2), and a shell of its mass and radius
    // leaves its centre at the tool's speed.
    let (mut w, earth) = earth_world(60.0);
    let b = w.body(earth).unwrap();
    let (mass, radius, density, t0) = (b.mass.value, b.radius.value, b.density.value, b.temperature.unwrap().surface);
    let v = explode_tool_velocity(mass, radius, density, (2.0 * w.config.g * mass / radius).sqrt(), None).unwrap();
    w.edit(earth, BodyEdit::SetBodyToExplode { explode_after_seconds: 0.0, explosion_velocity: v }).unwrap();
    assert_eq!(w.timed_explosions().len(), 1);
    assert!(w.edit(earth, BodyEdit::SetBodyToExplode { explode_after_seconds: f64::NAN, explosion_velocity: v }).is_err());
    step(&mut w, 60.0);
    let events = &w.report().events;
    let exploded = events.iter().find_map(|e| match *e {
        ReportEvent::Exploded { id, shell, explosion_velocity, shock_heating } => Some((id, shell, explosion_velocity, shock_heating)),
        _ => None,
    });
    let (id, shell, speed, heating) = exploded.expect("exploded");
    assert_eq!((id, speed), (earth, v));
    assert!(close(heating, shock_heating(v), 1e-15));
    let born = events.iter().filter(|e| matches!(e, ReportEvent::BodyAdded { id } if w.body(*id).is_some_and(|b| b.kind == BodyKind::Fragment))).count();
    assert_eq!(born, 1536);
    assert!(events.contains(&ReportEvent::BreakUp { id: earth }));
    let s = w.explosions.shells.get(shell.unwrap()).unwrap();
    assert_eq!((s.force.mass, s.force.expansion_speed), (mass, v));
    assert!(w.timed_explosions().is_empty());
    let b = w.body(earth).unwrap();
    assert!(b.managed.as_ref().unwrap().is_ghost);
    // Heated at once; this frame's `TemperatureSystem` then moves it a little.
    assert!(close(b.temperature.unwrap().surface as f64, t0 as f64 + heating, 1e-6));
}

#[test]
fn a_timed_explosion_counts_down_in_simulated_time() {
    // expl §5.2: `TimeElapsed += Simulation.TimeDelta` (an earlier frame's advance, as the frame's start holds it)
    // each frame; the explosion comes on the frame it reaches `ExplodeAfterSeconds`.
    let (mut w, earth) = earth_world(60.0);
    w.edit(earth, BodyEdit::SetBodyToExplode { explode_after_seconds: 5.0, explosion_velocity: -1.0 }).unwrap();
    let mut elapsed = 0.0;
    loop {
        elapsed += w.simulation.time_delta;
        step(&mut w, 60.0);
        assert_eq!(w.timed_explosions().is_empty(), elapsed >= 5.0, "{elapsed}");
        if elapsed >= 5.0 {
            break;
        }
        assert!(elapsed < 20.0);
    }
    let exploded = w.report().events.iter().find_map(|e| match *e {
        ReportEvent::Exploded { explosion_velocity, .. } => Some(explosion_velocity),
        _ => None,
    });
    // The auto speed: `ShockVelocity(M·Q*, R, ρ, 1)`.
    let b = w.body(earth).unwrap();
    let auto = shock_velocity(b.mass.value * critical_specific_impact_energy(b.radius.value, b.density.value), b.radius.value, b.density.value, 1.0);
    assert!(close(exploded.unwrap(), auto, 1e-12));
    // A ghost is not exploded again: a second arming only ends.
    w.edit(earth, BodyEdit::SetBodyToExplode { explode_after_seconds: 0.0, explosion_velocity: -1.0 }).unwrap();
    step(&mut w, 60.0);
    assert!(w.timed_explosions().is_empty());
    assert!(!w.report().events.iter().any(|e| matches!(e, ReportEvent::Exploded { .. })));
}

#[test]
fn a_body_in_a_dense_shell_sheds_from_the_frame_after() {
    // expl §5.7: a Moon-sized body inside a shell denser than 0.03 kg/m³ gets `ExplosionFragmentation` (observe), and
    // from the next frame sheds fragments of U(0.0005, 0.001)·M at 3000 K, `SelfFragmentation`, budget
    // `FrictionFragmentation`, masked against it; it drops the component once out of the shell.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let k = known_body("Moon").unwrap();
    let moon = from_mass_and_radius("Moon", k.mass, k.radius, None, Some(250.0), &mut CreationRandom::new(7)).unwrap();
    let id = w.add_body(moon).unwrap();
    for _ in 0..3 {
        step(&mut w, 60.0);
    }
    // A dense, slow shell around it: 1e4 kg/m³ over the Moon's whole volume, flowing at 1 km/s.
    let force = ExplosionForce { outer_radius: 4.0 * k.radius, mass: 1e4 * sphere_volume(4.0 * k.radius), expansion_speed: 1000.0, wave_front_ratio: 0.7, dissipation_limit: 0.001, ..Default::default() };
    let centre = w.body(id).unwrap().position.value - DVec3::new(2.0 * k.radius, 0.0, 0.0);
    let shell = w.create_shell(ExplosionShell { position: centre, velocity: w.body(id).unwrap().velocity.value, force, nova: None });
    step(&mut w, 60.0);
    assert_eq!(w.body(id).unwrap().explosion_fragmentation.map(|f| f.explosion_id), Some(shell), "observed");
    assert!(!w.report().events.iter().any(|e| matches!(e, ReportEvent::FragmentsBorn { .. })), "sheds from the next frame");
    step(&mut w, 60.0);
    let born: Vec<BodyId> = w.report().events.iter().filter_map(|e| match *e {
        ReportEvent::BodyAdded { id } => Some(id),
        _ => None,
    }).collect();
    assert!(!born.is_empty(), "shed");
    let mass = w.body(id).unwrap().mass.value;
    for f in born {
        let b = w.body(f).unwrap();
        let info = b.fragment_info.unwrap();
        assert_eq!((info.origin, info.origin_entity), (crate::usim::fragment::BodyOrigin::SelfFragmentation, Some(id)));
        assert_eq!(b.temperature.unwrap().surface, 3000.0);
        assert_eq!(b.expansivity.unwrap().gas_temperature, 3000.0);
        // Instantiated in the same frame (`InstantiateFragmentSystem`): its budget is the job's.
        assert_eq!(b.managed.as_ref().unwrap().budget_type, crate::usim::body::BudgetContext::FrictionFragmentation);
        assert!(b.mass.value >= 0.0005 * mass * 0.99 && b.mass.value <= 0.001 * mass * 1.01, "{}", b.mass.value);
        let gas = b.composition.opacity > 0.0;
        assert_eq!(gas, b.angular_velocity.value == DVec3::ZERO, "a gas fragment does not spin");
    }
    // Out of the shell: the component goes.
    w.explosions.shells.get_mut(shell).unwrap().position = DVec3::splat(1e15);
    step(&mut w, 60.0);
    assert!(w.body(id).unwrap().explosion_fragmentation.is_none());
}

#[test]
fn an_exploding_particle_becomes_a_celestial_first() {
    // expl §5.11: a particle target is replaced by a celestial of its mass, radius, place, motion and materials (its
    // ECS entity made at once), which then explodes; the particle goes with `Protocol`.
    let (mut w, earth) = earth_world(60.0);
    w.edit(earth, BodyEdit::SetBodyToExplode { explode_after_seconds: 0.0, explosion_velocity: 5000.0 }).unwrap();
    for _ in 0..4 {
        step(&mut w, 60.0);
    }
    let particle = w
        .bodies()
        .find(|(_, b)| b.managed.as_ref().is_some_and(|m| m.particle.as_ref().is_some_and(|p| !p.materials.is_empty())))
        .map(|(id, _)| id)
        .expect("an instantiated fragment with materials");
    let (mass, place) = { let b = w.body(particle).unwrap(); (b.mass.value, b.position.value) };
    w.edit(particle, BodyEdit::SetBodyToExplode { explode_after_seconds: 0.0, explosion_velocity: 1000.0 }).unwrap();
    step(&mut w, 60.0);
    let events = &w.report().events;
    assert!(events.contains(&ReportEvent::BodyRemoved { id: particle, reason: crate::usim::ids::KillReason::Protocol }));
    let (new_id, shell) = events.iter().find_map(|e| match *e {
        ReportEvent::Exploded { id, shell, .. } => Some((id, shell)),
        _ => None,
    }).expect("the new body exploded");
    assert_ne!(new_id, particle);
    assert_eq!(w.body(new_id).unwrap().kind, BodyKind::Celestial);
    // The shell carries the new body's mass and starts at its place, the particle's (then drifts one frame).
    let s = w.explosions.shells.get(shell.expect("it has its ECS entity at once")).unwrap();
    assert!(close(s.force.mass, mass, 1e-12), "{} {mass}", s.force.mass);
    let start = s.position - s.velocity * w.state.advance_time;
    assert!((start - place).length() < 1e-6 * place.length().max(1.0), "{start} {place}");
}

#[test]
fn a_tiny_mass_in_a_dense_shell_does_not_hang() {
    // Review of c8bcfe8, finding 1: US's mass setter turns 1e-31 kg negative, every fragment mass drawn is negative
    // and no fragment is ever made, so US's loop never ends (`ExplosionFragmentationSystem.cs:559`); the port leaves it.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = 1e-31;
    b.radius.value = 1000.0;
    let id = w.add_body(b).unwrap();
    step(&mut w, 60.0);
    assert!(w.body(id).unwrap().mass.value < 0.0, "US's setter: negative");
    let force = ExplosionForce { outer_radius: 1e5, mass: 1e4 * sphere_volume(1e5), expansion_speed: 1000.0, wave_front_ratio: 0.7, dissipation_limit: 0.001, ..Default::default() };
    let at = w.body(id).unwrap().position.value - DVec3::new(5e4, 0.0, 0.0);
    w.create_shell(ExplosionShell { position: at, velocity: DVec3::ZERO, force, nova: None });
    for _ in 0..4 {
        step(&mut w, 60.0);
    }
    assert!(w.body(id).is_some(), "the world steps on");
    assert!(!w.report().events.iter().any(|e| matches!(e, ReportEvent::FragmentsBorn { .. })));
}

#[test]
fn a_gone_target_keeps_its_share_of_the_budget() {
    // Review of c8bcfe8, finding 2 (expl §5.2): two Earths armed at 20 s, one removed: US's countdown of the gone one
    // runs on and still counts in the 1/n share, so the other breaks into 1536 / 2 = 768 fragments.
    let k = known_body("Earth").unwrap();
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let mut ids = Vec::new();
    for x in [0.0, 1e10] {
        let mut e = from_mass_and_radius("Earth", k.mass, k.radius, None, Some(288.0), &mut CreationRandom::new(12345)).unwrap();
        e.position.value = DVec3::new(x, 0.0, 0.0);
        ids.push(w.add_body(e).unwrap());
    }
    for _ in 0..3 {
        step(&mut w, 60.0);
    }
    for &id in &ids {
        w.edit(id, BodyEdit::SetBodyToExplode { explode_after_seconds: 20.0, explosion_velocity: -1.0 }).unwrap();
    }
    w.remove_body(ids[1], crate::usim::ids::KillReason::Deletion).unwrap();
    let mut born = 0;
    for _ in 0..40 {
        step(&mut w, 60.0);
        born += w.report().events.iter().filter(|e| matches!(e, ReportEvent::BodyAdded { id } if w.body(*id).is_some_and(|b| b.kind == BodyKind::Fragment))).count();
        if w.timed_explosions().is_empty() {
            break;
        }
    }
    assert!(w.timed_explosions().is_empty());
    assert_eq!(born, 768);
}

#[test]
fn a_celestial_without_a_composition_is_killed_as_it_explodes() {
    // Review of c8bcfe8, finding 3 (expl §5.2): `Celestial == null || Composition == null` schedules a kill with reason
    // `Explosion`; a body made without US's creation path has no managed composition.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = 1e20;
    b.radius.value = 2e5;
    b.temperature = Some(crate::usim::thermal::Temperature { surface: 200.0, authored: true, ..Default::default() });
    let id = w.add_body(b).unwrap();
    step(&mut w, 60.0);
    w.edit(id, BodyEdit::SetBodyToExplode { explode_after_seconds: 0.0, explosion_velocity: 1000.0 }).unwrap();
    step(&mut w, 60.0);
    assert!(w.report().events.iter().any(|e| matches!(e, ReportEvent::Exploded { .. })));
    // `DestroyEntitySystem`, later in the same frame, removes it with that reason.
    let reason = crate::usim::ids::KillReason::Explosion;
    assert!(w.report().events.contains(&ReportEvent::BodyRemoved { id, reason }));
    assert!(w.body(id).is_none());
}
