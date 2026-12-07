//! The Roche pair against the time rate (task V-core item 1; spec Verification 8, FR T2.1): R4a's Moon, 15,000 km
//! from the Earth's centre, run from the recording's frame 0 at 1/60 s frames and 1,000, 10,000 and 18,000 s/s, with
//! no surface grid.
//!
//! What decides when the shedding starts is not the shedding's budget (T2.1) but the Moon's shape: `ObserveDeformation`
//! gives it `SurfaceFragmentation` once `MaxEjectionFactor > 1.05` (frag §5.4), which at 15,000 km needs the tidal
//! bulge `‖D - I‖` near 0.07 (at `D = I` the factor is 0.457: `shedding.rs`). The bulge grows by `DeformationJob`
//! (tidal §5.4, `DeformationSystem.cs:918-935`, `tides/integrate.rs`), whose damping is the body's
//! `20 viscosity / (ρ R²)` capped at `0.5 / h` (`:927`), h the frame's sim length. The Moon's (viscosity 1e13 Pa s)
//! is 0.0198 /s: at 300 s and 167 s frames the cap binds (1/600 and 1/333 /s) and the bulge rises in about 1,000 s,
//! nearly critically damped; at 16.7 s frames it does not, the bulge creeps (rate `ω² / γ`, about 1 / 21,000 s) and
//! the gate opens after about 21,000 s. US's own rule, the same under both sets; T2.1 acts only after the gate
//! (FR T2.1: the budget is read only by `CreateFragments`, `SurfaceFragmentationSystem.cs:641-746`).

use super::scene::{Replay, RECORDED_ID_SETS};
use super::trace::Trace;
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;

/// When the shedding starts in one run, in simulated seconds from the recording's frame 0 to the end of a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Onset {
    /// The first frame the Moon has `SurfaceFragmentation` (`ObserveDeformation`'s gate).
    observed: Option<f64>,
    /// The first frame it sheds a fragment (`CreateFragments`, where T2.1 acts).
    first_shed: Option<f64>,
}

/// R4a at `speed` under `quirks`, stepped at 1/60 s frames until the Moon sheds or `limit` simulated seconds pass.
fn onset(t: &Trace, quirks: Quirks, speed: f64, limit: f64) -> Onset {
    let moon = t.starting().iter().position(|r| r.name == "Moon").expect("a Moon");
    let mut r = Replay::at_speed(t, RECORDED_ID_SETS[0], quirks, speed);
    let id = r.ids[moon];
    let (mut time, mut out) = (0.0, Onset::default());
    while time < limit && out.first_shed.is_none() {
        let step = r.w.step_frame(FrameInput {
            delta_time: 1.0 / 60.0,
            smooth_delta_time: 1.0 / 60.0,
            speed,
            budget: SubstepBudget::Unbudgeted,
            fps: 60.0,
            tick_count: 0,
        });
        time += step.advance_time;
        if out.observed.is_none() && r.w.body(id).is_some_and(|b| b.surface_fragmentation.is_some()) {
            out.observed = Some(time);
        }
        if r.w.report().events.iter().any(|e| matches!(e, ReportEvent::SurfaceShed { source, .. } if *source == id)) {
            out.first_shed = Some(time);
        }
    }
    out
}

#[test]
#[ignore = "about 2,000 frames of the Roche pair: over 10 s in a debug build"]
fn the_roche_onset_follows_the_frame_length_under_both_sets() {
    let t = Trace::load("R4a");
    let near = |x: Option<f64>, want: f64| x.is_some_and(|x| (x - want).abs() <= 0.02 * want);
    // Measured (1/60 s frames): the gate at 900 s (18,000x), 1,000 s (10,000x) and 21,083 s (1,000x) under both sets.
    let (us, game): (Vec<Onset>, Vec<Onset>) = [18_000.0, 10_000.0, 1_000.0]
        .into_iter()
        .map(|speed| (onset(&t, Quirks::universe_sandbox(), speed, 40_000.0), onset(&t, Quirks::game(), speed, 40_000.0)))
        .unzip();
    eprintln!("US {us:?}\ngame {game:?}");
    for (k, want) in [900.0, 1_000.0, 21_083.0].into_iter().enumerate() {
        assert!(near(us[k].observed, want) && us[k].observed == game[k].observed, "the gate: {:?} {:?}", us[k], game[k]);
    }
    // At 300 s and 167 s frames the first fragment follows the gate by a frame or two either way (one frame's
    // budget is already worth fragments: 1,200 s and 1,167 s).
    for k in 0..2 {
        assert!(us[k].first_shed == game[k].first_shed && us[k].first_shed.unwrap() - us[k].observed.unwrap() <= 600.0);
    }
    // At 16.7 s frames T2.1 is what FR says: the kept budget sheds 317 s after the gate (21,400 s); US's, reset every
    // frame, waits until one frame's `(f - 1) M Δ / 3600` alone beats a fragment's mass (26,583 s).
    let lag = |o: Onset| o.first_shed.unwrap() - o.observed.unwrap();
    assert!(lag(game[2]) < 600.0 && lag(us[2]) > 4_000.0, "US {:?}, game {:?}", us[2], game[2]);
}
