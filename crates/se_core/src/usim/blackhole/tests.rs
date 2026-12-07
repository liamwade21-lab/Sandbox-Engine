//! Black holes: stars §5.7 and BC §5.7's lifetimes.

use glam::DVec3;

use crate::usim::body::{BodyKind, Tags};
use crate::usim::config::Settings;
use crate::usim::create::database_to_black_hole;
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::world::UsWorld;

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
fn a_made_hole_is_pinned_to_its_schwarzschild_radius() {
    // BC §5.7: made at 0.99999 × `2 G M / 89875517873681760`; stars §5.7: from its first frame `2 G M · 1.11265e-17`.
    let m = 5.0 * 1.9891E+30;
    let b = database_to_black_hole(m).unwrap();
    assert_eq!(b.radius.value, 2.0 * 6.6740831E-11 * m / 89875517873681760.0 * 0.99999);
    assert!(b.tags.contains(Tags::BLACK_HOLE) && b.atmosphere.is_none() && b.deformation_state.is_none());
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let id = w.add_body(b).unwrap();
    step(&mut w, 60.0);
    let h = w.body(id).unwrap();
    assert_eq!(h.radius.value, 2.0 * w.config().g * h.mass.value * 1.1126500560536185E-17);
    // FR T3.6's worked example: Rs 14770.8954 m for 5 Msun.
    assert!((h.radius.value - 14770.8954).abs() < 1e-4, "{}", h.radius.value);
    assert_eq!(h.luminosity.unwrap().value, 0.0);
}

#[test]
fn a_body_inside_its_schwarzschild_radius_becomes_one() {
    // stars §5.7: `Rs · 1.0001 >= R` tags it (through the command buffer, the same frame) and reports it. (Its
    // temperatures are zeroed then; `TemperatureSystem`, later in the frame, takes them on from there.)
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let mut b = crate::usim::body::Body::new(BodyKind::Celestial);
    b.mass.value = 1e30;
    b.radius.value = 2.0 * 6.6740831E-11 * 1e30 / 89875517873681760.0;
    b.position.value = DVec3::ZERO;
    let id = w.add_body(b).unwrap();
    let mut became = 0;
    for _ in 0..3 {
        step(&mut w, 60.0);
        became += w.report().events.iter().filter(|e| matches!(e, ReportEvent::BecameBlackHole { id: i } if *i == id)).count();
    }
    assert_eq!(became, 1, "once, for good");
    assert!(w.body(id).unwrap().tags.contains(Tags::BLACK_HOLE));
}

#[test]
fn evaporation_rate_spread_over_the_buckets() {
    // stars §5.7: `(1586570102306.31 / (G M)²) / c²` kg/s, each bucket's share by its mass (a 3 Msun hole: 2.2e-33
    // kg/s, far under its mass's last digit, as BC §5.7 says: negligible above asteroid masses).
    let m = 3.0 * 1.9891E+30;
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let id = w.add_body(database_to_black_hole(m).unwrap()).unwrap();
    step(&mut w, 60.0);
    let h = w.body(id).unwrap();
    let rate = (1586570102306.31 / (w.config().g * h.mass.value).powf(2.0)) / 299792458.0f64.powf(2.0);
    assert_eq!(h.material_buckets.len(), 1);
    assert_eq!(h.material_buckets[0].mass_loss_rate, rate * (h.material_buckets[0].mass / h.mass.value));
    assert!(h.composition.total_mass_lost > 0.0);
}
