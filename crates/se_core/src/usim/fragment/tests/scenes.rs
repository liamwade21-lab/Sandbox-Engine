//! Whole frames through `UsWorld::step_frame`: a rock into an Earth-like body (the golden scenes are `acceptance`'s).

use std::collections::HashMap;

use glam::DVec3;

use crate::usim::body::{Body, BodyKind};
use crate::usim::config::Settings;
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::materials::{MaterialBucket, IRON, SILICATE};
use crate::usim::quirks::Quirks;
use crate::usim::report::{ParticleDeath, ReportEvent};
use crate::usim::world::UsWorld;

/// Unity's 1/60 s frame (`0.0166666675`, the recordings' `unityDeltaTime`).
const DT_60: f32 = 1.0 / 60.0;

fn frame(w: &mut UsWorld, fps: f32) {
    w.step_frame(FrameInput {
        delta_time: DT_60,
        smooth_delta_time: DT_60,
        speed: 600.0,
        budget: SubstepBudget::Unbudgeted,
        fps,
        tick_count: 0,
    });
}

fn live(w: &UsWorld) -> impl Iterator<Item = (BodyId, &Body)> {
    w.bodies().filter(|(_, b)| !b.is_pending())
}

/// An Earth-like body (32.5 % iron, 67.5 % silicate by mass, frag §8's mass and radius) with its density consistent.
fn earth_like() -> Body {
    let (m, r) = (5.972e24, 6.371e6);
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = m;
    b.radius.value = r;
    b.density.value = m / (4.1887902047863905 * r.powf(3.0));
    b.temperature.as_mut().unwrap().surface = 288.0;
    b.temperature.as_mut().unwrap().core = 5000.0;
    b.material_buckets = vec![
        MaterialBucket { material_id: IRON, mass: 0.325 * m, ..Default::default() },
        MaterialBucket { material_id: SILICATE, mass: m - 0.325 * m, ..Default::default() },
    ];
    b
}

/// frag §8's impactor: 1e20 kg of silicate, 200 km, 600 km above an Earth-like body's surface at 20 km/s towards it.
fn rock() -> Body {
    let rock_mass = 1.0e20;
    let mut rock = Body::new(BodyKind::Celestial);
    rock.mass.value = rock_mass;
    rock.radius.value = 2.0e5;
    rock.density.value = rock_mass / (4.1887902047863905 * 8.0e15);
    rock.material_buckets = vec![MaterialBucket { material_id: SILICATE, mass: rock_mass, ..Default::default() }];
    rock.position.value = DVec3::new(6.371e6 + 2.0e5 + 6.0e5, 1.0e5, 0.0);
    rock.velocity.value = DVec3::new(-2.0e4, 0.0, 0.0);
    rock
}

#[test]
fn rock_into_earth_through_frames() {
    // frag §8's impactor (1e20 kg, 2e5 m) at 20 km/s into an Earth-like body, 600 s/s at 60 fps. Fragments are born
    // in creation order with rising ids, feel gravity from their second frame, fall back and merge into the planet
    // (`Absorbed`, then `KillReason::Collision`); the body count stays under the budget; and Σ mass changes only where
    // US changes it: a fragment's entity carries its requested mass from its birth while its source still holds it,
    // until the next frame's `CompositionSystem` takes it off the source (frag §5.6, §5.8). One fragment's energy is
    // then run down to show decay: `ParticleDied { Decayed }`, removed with `KillReason::Timeout` the same frame.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let earth = w.add_body(earth_like()).unwrap();
    w.add_body(rock()).unwrap();
    frame(&mut w, 60.0);
    let m0: f64 = live(&w).map(|(_, b)| b.mass.value).sum();
    let (mut births, mut absorbed, mut max_count) = (0usize, 0usize, 0usize);
    let mut last_id = BodyId { index: -1, version: 0 };
    let mut felt_gravity = false;
    let mut previous: HashMap<BodyId, DVec3> = HashMap::new();
    for f in 0..90 {
        frame(&mut w, 60.0);
        let events = w.report().events.clone();
        let mut born_mass = 0.0;
        for e in &events {
            match *e {
                ReportEvent::BodyAdded { id } if w.body(id).is_some_and(|b| b.fragment_info.is_some()) => {
                    births += 1;
                    let b = w.body(id).unwrap();
                    // A volatile fragment's mass already left its source in `MassLossSystem` (frag §5.9); an impact
                    // fragment's is still held by its source until the next `CompositionSystem`.
                    if b.fragment_info.unwrap().origin != crate::usim::fragment::BodyOrigin::Volatilization {
                        born_mass += b.mass.value;
                    }
                    if id.index > last_id.index {
                        last_id = id;
                    }
                    // Instantiated in its birth frame: a managed particle body that took its mass from the planet.
                    assert!(b.instantiate_fragment.is_none() && b.managed.is_some(), "frame {f}");
                    assert_eq!(b.fragment_info.unwrap().origin_entity, Some(earth));
                }
                ReportEvent::Absorbed { primary, secondary, reason }
                    if primary == earth && w.body(secondary).is_some_and(|b| b.fragment_info.is_some()) =>
                {
                    absorbed += 1;
                    assert_eq!(reason, KillReason::Collision);
                }
                _ => {}
            }
        }
        // Born in creation order: each frame's new ids rise in report order.
        let new: Vec<i32> = events
            .iter()
            .filter_map(|e| match *e {
                ReportEvent::BodyAdded { id } => Some(id.index),
                _ => None,
            })
            .collect();
        assert!(new.windows(2).all(|p| p[0] < p[1]), "frame {f}: {new:?}");
        let total: f64 = live(&w).map(|(_, b)| b.mass.value).sum();
        assert!(
            ((total - born_mass) - m0).abs() <= m0 * 1e-12,
            "frame {f}: Σ m {total:e}, born {born_mass:e}, start {m0:e}"
        );
        let count = live(&w).count();
        max_count = max_count.max(count);
        assert!(count as f64 <= 2048.0, "frame {f}: {count} bodies");
        for (id, b) in live(&w).filter(|(_, b)| b.fragment_info.is_some()) {
            assert!(b.position.value.is_finite() && b.velocity.value.is_finite(), "frame {f}");
            if let Some(&v) = previous.get(&id) {
                // Pulled towards the planet: the velocity changed by more than rounding.
                felt_gravity |= (b.velocity.value - v).length() > 1.0;
            }
        }
        previous = live(&w).filter(|(_, b)| b.fragment_info.is_some()).map(|(id, b)| (id, b.velocity.value)).collect();
    }
    assert!(births > 100, "{births} fragments");
    assert!(felt_gravity, "fragments feel gravity");
    assert!(absorbed > 0, "fragments merge back into the planet");
    eprintln!("rock into Earth: {births} fragments born, {absorbed} merged back, at most {max_count} bodies");
    // Decay: one fragment's energy almost gone, with the budget lowered so its context is more than half full.
    let alive = live(&w).filter(|(_, b)| b.fragment_info.is_some()).count();
    w.settings_mut().max_non_attracting = (alive / 4).max(1) as i32;
    let victim = live(&w).find(|(_, b)| b.fragment_info.is_some()).map(|(id, _)| id).unwrap();
    w.body_mut(victim).unwrap().managed.as_mut().unwrap().particle.as_mut().unwrap().energy = 1e-9;
    frame(&mut w, 60.0);
    assert!(w.budget.budget(crate::usim::body::BudgetContext::CollisionFragmentation) >= 0.5);
    let events = &w.report().events;
    assert!(events.contains(&ReportEvent::ParticleDied { id: victim, cause: ParticleDeath::Decayed }));
    assert!(events.contains(&ReportEvent::BodyRemoved { id: victim, reason: KillReason::Timeout }));
    assert!(w.body(victim).is_none());
}

#[test]
fn a_bad_first_frame_rate_changes_nothing() {
    // frag §5.11: a frame rate of 0 or NaN keeps the last good one (60 before any, `FPSCounter.FPS`'s start). Frame 0
    // at fps 0 or NaN, then 79 at 60, gives the same budget, births and deaths every frame as 80 at 60. (Taken as 0,
    // with no non-attracting body yet, it made the smoothed fill 0/0 = NaN for good: with FR T1.10 on, every later
    // fragment then died on its first lifetime pass.)
    let run = |first_fps: f32| {
        let quirks = Quirks { t1_10_start_energy_zero: true, ..Quirks::universe_sandbox() };
        let mut w = UsWorld::new(Settings::default(), quirks, 600.0);
        w.add_body(earth_like()).unwrap();
        w.add_body(rock()).unwrap();
        let mut frames = Vec::new();
        for f in 0..80 {
            frame(&mut w, if f == 0 { first_fps } else { 60.0 });
            let events: Vec<ReportEvent> = w
                .report()
                .events
                .iter()
                .filter(|e| matches!(e, ReportEvent::BodyAdded { .. } | ReportEvent::ParticleDied { .. } | ReportEvent::BodyRemoved { .. }))
                .cloned()
                .collect();
            frames.push((w.budget.clone(), events));
        }
        frames
    };
    let good = run(60.0);
    let births = good.iter().flat_map(|(_, e)| e).filter(|e| matches!(e, ReportEvent::BodyAdded { .. })).count();
    assert!(births > 100, "{births} births");
    for bad in [0.0, f32::NAN] {
        assert!(run(bad) == good, "fps {bad} on frame 0");
    }
}

#[test]
fn edge_cases_through_frames() {
    // Budget 0 (no fragments: the NaN mean volume, FR T1.5 switch off), FPS 0 and NaN on every frame (taken as the
    // first 60), and a rock born inside two planets: no panic, nothing non-finite.
    for (max_na, fps) in [(0, 60.0f32), (2048, 0.0), (2048, f32::NAN)] {
        let settings = Settings { max_non_attracting: max_na, ..Settings::default() };
        let mut w = UsWorld::new(settings, Quirks::universe_sandbox(), 600.0);
        w.add_body(earth_like()).unwrap();
        let mut second = earth_like();
        second.position.value = DVec3::new(1.2e7, 0.0, 0.0);
        w.add_body(second).unwrap();
        let mut rock = Body::new(BodyKind::Celestial);
        rock.mass.value = 1.0e20;
        rock.radius.value = 2.0e5;
        rock.density.value = 2984.0;
        rock.material_buckets = vec![MaterialBucket { material_id: SILICATE, mass: 1.0e20, ..Default::default() }];
        rock.position.value = DVec3::new(6.0e6, 0.0, 0.0);
        w.add_body(rock).unwrap();
        for _ in 0..40 {
            frame(&mut w, fps);
        }
        assert!(live(&w).all(|(_, b)| b.position.value.is_finite() && b.mass.value.is_finite()), "{max_na} {fps}");
        let fragments = live(&w).filter(|(_, b)| b.fragment_info.is_some()).count();
        assert_eq!(fragments == 0, max_na == 0, "{max_na} {fps}: {fragments} fragments");
    }
}
