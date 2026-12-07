//! What a step costs (P10): the mean and the worst milliseconds of `step_frame` over 300 frames, unbudgeted and with
//! one substep a frame, in three scenes, and where the time goes (`frame::laps`, the parts of `step_frame` in test
//! builds). Ignored: a measurement, meaningful only in a release build, on a quiet machine:
//! `cargo test -p se_core --release step_cost -- --ignored --nocapture --test-threads=1`.

use std::time::Instant;

use glam::DVec3;

use super::scene::{Replay, SurfaceSource, ID_SETS};
use super::trace::Trace;
use crate::usim::config::Settings;
use crate::usim::create::{from_mass_and_radius, known_body, light_only_sun, CreationRandom};
use crate::usim::frame::{laps, FrameInput, FrameOutput, SubstepBudget};
use crate::usim::quirks::Quirks;
use crate::usim::world::UsWorld;

const FRAMES: usize = 300;

/// The two budgets measured.
fn budget(fixed: bool) -> SubstepBudget<'static> {
    if fixed { SubstepBudget::Fixed(1) } else { SubstepBudget::Unbudgeted }
}

/// Times `FRAMES` calls of `step` (frame index from 0) and prints the mean, the worst and the parts of the frame.
fn measure(scene: &str, fixed: bool, mut step: impl FnMut(usize, SubstepBudget<'static>) -> FrameOutput) {
    let mut ms = Vec::with_capacity(FRAMES);
    let mut substeps = 0;
    laps::start();
    for f in 0..FRAMES {
        let t = Instant::now();
        let out = step(f, budget(fixed));
        ms.push(t.elapsed().as_secs_f64() * 1e3);
        substeps += out.step_count as usize;
    }
    let mut parts = laps::stop();
    parts.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mean = ms.iter().sum::<f64>() / FRAMES as f64;
    let worst = ms.iter().copied().fold(0.0, f64::max);
    let total: f64 = parts.iter().map(|p| p.1).sum();
    eprintln!(
        "{scene}, {}: mean {mean:.3} ms, worst {worst:.3} ms, {:.1} substeps a frame",
        if fixed { "Fixed(1)" } else { "Unbudgeted" },
        substeps as f64 / FRAMES as f64
    );
    for (name, s) in parts.iter().take(12) {
        eprintln!("    {:5.1} %  {:.3} ms a frame  {name}", 100.0 * s / total, s * 1e3 / FRAMES as f64);
    }
}

/// US's catalog Earth with one light-only Sun 1 AU away (the game's world before anything is thrown).
fn earth_and_a_sun() -> UsWorld {
    let k = known_body("Earth").unwrap();
    let earth = from_mass_and_radius("Earth", k.mass, k.radius, None, Some(288.0), &mut CreationRandom::new(12345)).unwrap();
    let sun = light_only_sun(1.9891E+30, 6.955e8, 3.828e26, 5778.0, DVec3::new(1.495978707e11, 0.0, 0.0)).unwrap();
    let mut w = UsWorld::new(Settings::default(), Quirks::game(), 60.0);
    w.add_body(earth).unwrap();
    w.add_body(sun).unwrap();
    w
}

/// A recorded scene, replayed (US's set, the recorded surface) to `from − 1`, then measured from `from`.
fn replayed(scene: &str, from: i64, fixed: bool) {
    let t = Trace::load(scene);
    let mut r = Replay::with_ids(&t, ID_SETS[0]);
    r.surface = SurfaceSource::Recorded;
    r.run_to(from - 1);
    measure(&format!("{scene} from frame {from}"), fixed, |f, b| r.step(from + f as i64, b));
}

#[test]
#[ignore = "a measurement: run in a release build with --ignored --nocapture --test-threads=1"]
fn step_cost() {
    for fixed in [false, true] {
        let mut w = earth_and_a_sun();
        measure("Earth and a light-only Sun", fixed, |_, budget| {
            w.step_frame(FrameInput { delta_time: 1.0 / 60.0, smooth_delta_time: 1.0 / 60.0, speed: 60.0, budget, fps: 60.0, tick_count: 0 })
        });
        replayed("R3b", 100, fixed);
        replayed("R8", 1, fixed);
    }
}
