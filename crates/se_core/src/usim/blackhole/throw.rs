//! A black hole thrown at the Earth (task V-core item 2; spec Verification 9): the review's throw, a 5 Msun hole from
//! 100,000 km at 100 km/s, "swallowed Earth whole, 1 fragment born", where an earlier check had the Earth broken into
//! 1,536 pieces by a hole inside it.
//!
//! Neither is a swallowing: the hole's tides tear the Earth apart long before it arrives (its tidal radius is about
//! 950,000 km), and US has two rules that can do it, whichever fires first:
//! - the shape's clamp (tidal §5.5, `tides/shape.rs`; `DeformationSystem.cs` `EigenvectorsJob`): the deformation's
//!   eigenvalues pass their limit and the body gets `TotalFragmentation` (budget factor 1), so it breaks up next frame
//!   into `0.75 MaxNonAttracting` = 1,536 pieces (`TotalFragmentationSystem.cs:208-402`, `fragment/total.rs`);
//! - the surface shedding (frag §5.4, `shedding.rs`; `SurfaceFragmentationSystem.cs:641-746`): `ObserveDeformation`
//!   marks the body once `MaxEjectionFactor > 1.05`, and from the next frame `CreateFragments` sheds pieces of
//!   `M U(m, 10 m)`, `m = 5e-5 (1 + 50 tidalStrength)`, nothing bounding it by the body: beside a 5 Msun hole the tidal
//!   strength is in the thousands, the first "fragment" asks for some 30 Earths, `InstantiateFragmentSystem` gives it
//!   every bucket the Earth has (`TransferMaterialToFragment`), and the emptied Earth is removed by `CompositionSystem`
//!   (`KillReason.MassLoss`): one piece, the whole Earth, at the Earth's density. A body already ordered to break up is
//!   not shed from (`SurfaceFragmentationSystem.cs` query: no `TotalFragmentation`), and a body shedding still breaks
//!   up if its clamp comes.
//! Which comes first depends on the frames' lengths and on FR T2.1. In the game the arrival guard handed the world 6.8,
//! 6.0, 6.3 and 5.0 s frames, the shedding's gate opened a frame before the clamp, and under the game's set the kept
//! budget (T2.1) let the first giant piece go in the next frame: 1 piece of 5.97e24 kg, 20,282 km across, born at
//! 11,087 K (`.optimize/scratch/run/throw_vcore/bh_trace.csv`; the core reproduces it with those frames). US's set drops
//! that frame's budget and the clamp comes first: 1,536 pieces; with even 5 s frames the clamp comes first under both.
//! So T2.1 does here what FR says it does (shedding no longer waits for one frame's budget to suffice), and what it
//! lets out is US's unbounded first piece. A hole that starts INSIDE the Earth is the third rule (coll §5.2, N4): 10
//! pieces under US's set, 1,536 under the game's (`stars::scenes::a_black_hole_of_5_msun_through_earth`).

use glam::DVec3;

use crate::usim::body::Body;
use crate::usim::config::Settings;
use crate::usim::create::database_to_black_hole;
use crate::usim::fragment::BodyOrigin;
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::ids::KillReason;
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::stars::lookup::SOLAR_MASS;
use crate::usim::stars::scenes::earth;
use crate::usim::world::UsWorld;

/// How the Earth ended: its pieces by origin (total break-up, shed) and why it was removed.
#[derive(Debug, Default, PartialEq)]
struct Ending {
    broken: usize,
    shed: usize,
    reason: Option<KillReason>,
}

/// `earth` at rest, a `suns` Msun hole `from` m away closing at `speed_ms`, at `rate` with 1/60 s frames (frame k
/// `advances[k]` simulated seconds where given, as the game's clock handed them), until the Earth is gone.
fn throw(quirks: Quirks, earth: Body, suns: f64, from: f64, speed_ms: f64, rate: f64, advances: &[f64]) -> Ending {
    let mut w = UsWorld::new(Settings::default(), quirks, rate);
    let e = w.add_body(earth).unwrap();
    let mut hole = database_to_black_hole(suns * SOLAR_MASS).unwrap();
    hole.position.value = DVec3::new(-from, 0.0, 0.0);
    hole.velocity.value = DVec3::new(speed_ms, 0.0, 0.0);
    w.add_body(hole).unwrap();
    let mut out = Ending::default();
    for f in 0..600 {
        let dt = advances.get(f).map_or(1.0 / 60.0, |a| (a / rate) as f32);
        w.step_frame(FrameInput { delta_time: dt, smooth_delta_time: dt, speed: rate, budget: SubstepBudget::Unbudgeted, fps: 60.0, tick_count: 0 });
        for ev in &w.report().events {
            match *ev {
                ReportEvent::BodyAdded { id } => match w.body(id).and_then(|b| b.fragment_info).map(|i| i.origin) {
                    Some(BodyOrigin::SelfFragmentation) => out.broken += 1,
                    Some(BodyOrigin::SurfaceFragmentation) => out.shed += 1,
                    _ => {}
                },
                ReportEvent::BodyRemoved { id, reason } if id == e => out.reason = Some(reason),
                _ => {}
            }
        }
        if out.reason.is_some() {
            break;
        }
    }
    out
}

#[test]
fn a_black_hole_tears_the_earth_apart_by_whichever_rule_fires_first() {
    // The game's run's frames (`bh_trace.csv`): 1e-5, 1e-5, 6.828, 6.0, 6.334, 5.0, 5.090, 5.765 s, then 5.
    let game_frames = [1e-5, 1e-5, 6.828427501022816, 6.0, 6.333642815064875, 5.0, 5.089907049521443, 5.764697858139549];
    let us = Quirks::universe_sandbox();
    let game = Quirks::game();
    let without_t2_1 = Quirks { t2_1_surface_fragmentation_by_ref: false, ..game };
    let broken = Ending { broken: 1536, shed: 0, reason: Some(KillReason::Explosion) };
    let shed_whole = Ending { broken: 0, shed: 1, reason: Some(KillReason::MassLoss) };
    for (name, quirks, frames, want) in [
        ("US, even 5 s frames", us, &[][..], &broken),
        ("game, even 5 s frames", game, &[][..], &broken),
        ("US, the game's frames", us, &game_frames[..], &broken),
        ("game, the game's frames", game, &game_frames[..], &shed_whole),
        ("game without T2.1, the game's frames", without_t2_1, &game_frames[..], &broken),
    ] {
        let o = throw(quirks, earth(), 5.0, 1e8, 1e5, 300.0, frames);
        eprintln!("{name}: {o:?}");
        assert_eq!(&o, want, "{name}");
    }
}
