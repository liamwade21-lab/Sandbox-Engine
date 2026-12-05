//! Whole frames through `UsWorld::step_frame`: a merge from first contact to Combine (the golden scenes are
//! `acceptance`'s).

use glam::DVec3;

use crate::usim::body::{Body, BodyKind};
use crate::usim::config::Settings;
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::ids::KillReason;
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::world::UsWorld;

/// Unity's 1/60 s frame (`0.0166666675`, the recordings' `unityDeltaTime`).
const DT_60: f32 = 1.0 / 60.0;

fn frame(w: &mut UsWorld) {
    w.step_frame(FrameInput {
        delta_time: DT_60,
        smooth_delta_time: DT_60,
        speed: 600.0,
        budget: SubstepBudget::Unbudgeted,
        fps: 60.0,
        tick_count: 0,
    });
}

fn celestial(mass: f64, radius: f64, density: f64, position: DVec3, velocity: DVec3) -> Body {
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = mass;
    b.radius.value = radius;
    b.density.value = density;
    b.position.value = position;
    b.velocity.value = velocity;
    b
}

fn momentum(w: &UsWorld) -> DVec3 {
    w.bodies().filter(|(_, b)| !b.is_pending()).map(|(_, b)| b.velocity.value * b.mass.value).sum()
}

fn total_mass(w: &UsWorld) -> f64 {
    w.bodies().filter(|(_, b)| !b.is_pending()).map(|(_, b)| b.mass.value).sum()
}

#[test]
fn merge_from_contact_to_combine_conserves_momentum() {
    // Gravity off, so the integrator moves the bodies on straight lines and only the collision group changes momentum;
    // fragments off, as US's do not conserve momentum (frag §5.3); a secondary below 2000 kg/m³ gets no friction
    // (coll §5.3; friction's mixed masses are a kept quirk). Through
    // contact, the gradual merge and Combine, Σ m v and Σ m stay put; the secondary is removed with
    // `KillReason.Collision` the frame after Combine, and the pair entity ends as coll §5.2 and §5.6 say.
    let settings = Settings { enable_gravity: false, enable_fragments: false, ..Settings::default() };
    let mut w = UsWorld::new(settings, Quirks::universe_sandbox(), 600.0);
    let p = w.add_body(celestial(5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO)).unwrap();
    let s_mass = 1500.0 * 4.1887902047863905 * 1.0e18;
    let s = w.add_body(celestial(s_mass, 1.0e6, 1500.0, DVec3::new(9.0e6, 2.0e5, 0.0), DVec3::new(-1.0e4, 0.0, 0.0))).unwrap();
    let (mut contact, mut combined, mut removed, mut pair_made, mut pair_cut) = (None, None, None, None, None);
    let mut start = None;
    for f in 0..400 {
        frame(&mut w);
        let events = w.report().events.clone();
        if pair_made.is_none() && w.pairs().count() > 0 {
            pair_made = Some(f);
        }
        if events.iter().any(|e| matches!(e, ReportEvent::ContactStarted { .. })) {
            contact = Some(f);
        }
        if contact.is_some() && start.is_none() {
            start = Some((momentum(&w), total_mass(&w)));
        }
        if let Some((m0, mass0)) = start
            && w.body(s).is_some()
        {
            let m = momentum(&w);
            assert!((m - m0).length() <= m0.length() * 1e-12, "frame {f}: momentum {m} vs {m0}");
            assert!((total_mass(&w) - mass0).abs() <= mass0 * 1e-15, "frame {f}: mass");
        }
        if events.contains(&ReportEvent::Absorbed { primary: p, secondary: s, reason: KillReason::Collision }) {
            combined = Some(f);
        }
        if events.contains(&ReportEvent::BodyRemoved { id: s, reason: KillReason::Collision }) {
            removed = Some(f);
            // Every pair entity, the stripped ones included: `pairs()` hands out live pairs only.
            assert!(w.pairs().next().is_none(), "no live pair");
            assert!(w.pairs.iter().all(|(_, pe)| pe.pair.removed && pe.impact_event.is_some()), "only the impact lives on");
        }
        if removed.is_some() && w.pairs.iter().count() == 0 {
            pair_cut = Some(f);
            break;
        }
    }
    let (contact, combined, removed) = (contact.unwrap(), combined.unwrap(), removed.unwrap());
    assert!(pair_made.unwrap() <= contact && contact < combined, "{pair_made:?} {contact} {combined}");
    assert_eq!(removed, combined + 1, "DestroyEntitySystem removes it at the start of the next frame");
    assert!(pair_cut.is_some(), "the impact entity decays and goes");
    let bp = w.body(p).unwrap();
    assert!((bp.mass.value - (5.972e24 + s_mass)).abs() <= 6.0e24 * 1e-15);
    assert!(bp.velocity.value.is_finite() && bp.angular_velocity.value.is_finite());
}

#[test]
fn merge_with_gravity_stays_finite() {
    // The same throw with gravity and a dense secondary (friction on): it merges and nothing goes NaN.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let p = w.add_body(celestial(5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO)).unwrap();
    let s = w.add_body(celestial(1.2566370613102534e22, 1.0e6, 3000.0, DVec3::new(9.0e6, 2.0e6, 0.0), DVec3::new(-1.0e4, 0.0, 0.0))).unwrap();
    for _ in 0..300 {
        frame(&mut w);
        if w.body(s).is_none() {
            break;
        }
    }
    assert!(w.body(s).is_none(), "swallowed");
    let bp = w.body(p).unwrap();
    assert!(bp.position.value.is_finite() && bp.velocity.value.is_finite() && bp.angular_velocity.value.is_finite());
    assert!(bp.mass.value > 5.972e24);
}
