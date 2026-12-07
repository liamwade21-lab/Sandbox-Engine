//! core-L item 2 (the black hole and the fragments): a 5 Msun hole put at rest 30,000 km from Earth, run at a time rate
//! of 20 with frames of 1/12 s (1.67 simulated s each), as the game's run `w5-moon_hole` did. Which system makes a
//! fragment faster than light, whether US's own set does it too, what share of the fragments it flings, and what a
//! flung one does afterwards.
//!
//! What it shows (120 frames, 1,536 fragments of the Earth the hole tears apart): about one fragment in eight passes
//! light (193 under the game's set, 175 under US's; fastest 1.2e10 and 1.0e10 m/s), every one of them in the
//! integrator's substeps. A fragment is made with `timestepScalar = double.MaxValue` (every US creator:
//! `ImpactEventFragmentationSystem.cs:313`, `TotalFragmentationSystem.cs:359`, `SurfaceFragmentationSystem.cs:696`,
//! `ExplosionFragmentationSystem.cs:583`, `VolatilizationSystem.cs:264`; `body.rs` `BodyKind::Fragment`), so its
//! tolerances are infinite, its safe step never ends a substep and it takes ONE step a frame (`hermite.rs`
//! `initialize_bodies`, the last substep makes it due): `HermitePredictorSystem` moves it along its series from the
//! frame's start, `AdaptiveGravitySystem` takes the hole's pull at the predicted end, and the 4th-order corrector
//! (`correct_4th`, `HermiteSystem.cs:3873`) gives it `(a0 + a1) h / 2` of it for the whole frame. The flung ones
//! start their frame 15,000 km out (median) and their prediction ends 1,660 km from the hole (median), where the pull
//! is 2.4e8 m/s²: 2e8 m/s from that end's pull alone in a 1.67 s frame (nearer ends give more). Swallowed: 2;
//! bound to the hole at the end: 12; flying off unbound below light: 492; the rest ended by their lifetime
//! (`ParticleLifetimeSystem`, `Timeout`). A flung one flies straight off (nothing pulls it back) until its lifetime
//! ends it (125 of the 193 within the run; the game removes it sooner as far and unbound). Bounding a fragment's step as a body's (`timestepScalar` 100 or 1) costs the 500-substep cap
//! every frame and 40 times the time (48 ms a frame against 1.2), and the frames then cover 3 % of their time.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use glam::DVec3;

use crate::usim::body::{Body, BodyKind};
use crate::usim::config::Settings;
use crate::usim::create::database_to_black_hole;
use crate::usim::frame::{probe, FrameInput, SubstepBudget};
use crate::usim::hermite::{predict_4th, State};
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::stars::lookup::SOLAR_MASS;
use crate::usim::stars::scenes::{all_finite, earth};
use crate::usim::world::UsWorld;

/// m/s.
const C: f64 = 299_792_458.0;
/// The game's frame at 20x in the run: 1/12 s of real time.
const FRAME_S: f32 = 1.0 / 12.0;
const SPEED: f64 = 20.0;

/// One fragment's story.
#[derive(Clone, Debug, Default)]
struct Story {
    /// The first frame it moved faster than light relative to the hole, the checkpoint it did so at, its distance to
    /// the hole's centre and speed as that frame began (m, m/s), and how near the hole's centre (at the frame's start)
    /// its frame-long prediction (`predict_4th` from the frame's start over the whole frame) ends (m).
    flung: Option<(usize, &'static str, f64, f64, f64)>,
    fastest: f64,
    /// How it left: swallowed by the hole, another reason, or `None` while it lives.
    gone: Option<(usize, KillReason, bool)>,
    last_distance: f64,
    last_speed: f64,
}

#[derive(Default)]
struct Watch {
    frame: usize,
    hole: Option<BodyId>,
    stories: BTreeMap<BodyId, Story>,
    /// Each fragment's distance, speed and predicted miss (as `Story::flung`) at the frame's start.
    at_start: BTreeMap<BodyId, (f64, f64, f64)>,
}

fn is_fragment(b: &Body) -> bool {
    b.kind == BodyKind::Fragment
}

/// Every fragment relative to the hole: (id, distance m, speed m/s, the miss of its frame-long prediction m).
fn relative(w: &UsWorld, hole: BodyId) -> Vec<(BodyId, f64, f64, f64)> {
    let Some(h) = w.body(hole) else { return Vec::new() };
    let (hp, hv) = (h.position.value, h.velocity.value);
    let h_s = SPEED * FRAME_S as f64;
    w.bodies()
        .filter(|(_, b)| is_fragment(b))
        .map(|(id, b)| {
            let from = State { p: b.position.value, v: b.velocity.value, a: b.acceleration.value, j: b.jerk.value, ..State::default() };
            let miss = (predict_4th(h_s, &from).0 - (hp + hv * h_s)).length();
            (id, (b.position.value - hp).length(), (b.velocity.value - hv).length(), miss)
        })
        .collect()
}

/// What the scene found: every fragment's story, the most substeps a frame took, the simulated time the frames really
/// covered against what they asked for (s), and the wall-clock time they took (s).
struct Found {
    stories: BTreeMap<BodyId, Story>,
    max_steps: i32,
    covered: f64,
    asked: f64,
    wall: f64,
}

/// The scene under `quirks`; `fragment_scalar`, when given, is put on every fragment's `timestepScalar` before each
/// frame (the experiment of a fragment step bounded as a body's is: no switch, the field set from outside).
fn run(quirks: Quirks, frames: usize, fragment_scalar: Option<f64>) -> Found {
    let watch = Rc::new(RefCell::new(Watch::default()));
    let mut w = UsWorld::new(Settings::default(), quirks, SPEED);
    w.add_body(earth()).unwrap();
    let mut hole = database_to_black_hole(5.0 * SOLAR_MASS).unwrap();
    hole.position.value = DVec3::new(3.0e7, 0.0, 0.0);
    let hole = w.add_body(hole).unwrap();
    watch.borrow_mut().hole = Some(hole);
    let seen = watch.clone();
    probe::set(move |w, after| {
        let mut s = seen.borrow_mut();
        let Some(hole) = s.hole else { return };
        let frame = s.frame;
        for (id, d, v, miss) in relative(w, hole) {
            if after == "between frames" {
                s.at_start.insert(id, (d, v, miss));
            }
            let start = s.at_start.get(&id).copied().unwrap_or((d, v, miss));
            let story = s.stories.entry(id).or_default();
            story.fastest = story.fastest.max(v);
            (story.last_distance, story.last_speed) = (d, v);
            if v > C && story.flung.is_none() {
                story.flung = Some((frame, after, start.0, start.1, start.2));
            }
        }
    });
    let (mut max_steps, mut covered) = (0, 0.0);
    let started = std::time::Instant::now();
    for f in 0..frames {
        watch.borrow_mut().frame = f;
        if let Some(scalar) = fragment_scalar {
            let ids: Vec<BodyId> = w.bodies().filter(|(_, b)| is_fragment(b)).map(|(id, _)| id).collect();
            for id in ids {
                if let Some(nb) = w.body_mut(id).and_then(|b| b.n_body_member.as_mut()) {
                    nb.timestep_scalar = scalar;
                }
            }
        }
        let out = w.step_frame(FrameInput {
            delta_time: FRAME_S,
            smooth_delta_time: FRAME_S,
            speed: SPEED,
            budget: SubstepBudget::Unbudgeted,
            fps: 12.0,
            tick_count: 0,
        });
        max_steps = max_steps.max(out.step_count);
        covered += out.advance_time;
        assert!(all_finite(&w), "frame {f}");
        let mut s = watch.borrow_mut();
        for e in &w.report().events {
            let (id, reason, swallowed) = match *e {
                ReportEvent::Absorbed { primary, secondary, reason } => (secondary, reason, primary == hole),
                ReportEvent::BodyRemoved { id, reason } => (id, reason, false),
                _ => continue,
            };
            if let Some(story) = s.stories.get_mut(&id) {
                story.gone.get_or_insert((f, reason, swallowed));
            }
        }
    }
    let wall = started.elapsed().as_secs_f64();
    probe::clear();
    let stories = std::mem::take(&mut watch.borrow_mut().stories);
    Found { stories, max_steps, covered, asked: frames as f64 * SPEED * FRAME_S as f64, wall }
}

/// The fragments by fate: flung past light (then: timed out, swallowed or gone otherwise, still flying), and of the
/// rest: swallowed by the hole, alive and bound to it, alive and unbound, gone for another reason (by reason).
#[derive(Debug, Default)]
struct Tally {
    flung: usize,
    flung_timed_out: usize,
    flung_gone_otherwise: usize,
    flung_flying: usize,
    swallowed: usize,
    bound: usize,
    unbound: usize,
    gone: BTreeMap<String, usize>,
}

fn tally(found: &Found) -> Tally {
    let gm = 6.674e-11 * 5.0 * SOLAR_MASS;
    let mut t = Tally::default();
    for s in found.stories.values() {
        match (s.flung, s.gone) {
            (Some(_), None) => t.flung_flying += 1,
            (Some(_), Some((_, KillReason::Timeout, _))) => t.flung_timed_out += 1,
            (Some(_), Some(_)) => t.flung_gone_otherwise += 1,
            (None, Some((_, _, true))) => t.swallowed += 1,
            (None, Some((_, reason, false))) => *t.gone.entry(format!("{reason:?}")).or_default() += 1,
            (None, None) if 0.5 * s.last_speed * s.last_speed < gm / s.last_distance => t.bound += 1,
            (None, None) => t.unbound += 1,
        }
        t.flung += s.flung.is_some() as usize;
    }
    t
}

/// The median and largest of `v` (0 for none).
fn median_max(mut v: Vec<f64>) -> (f64, f64) {
    v.sort_by(f64::total_cmp);
    (v.get(v.len() / 2).copied().unwrap_or(0.0), v.last().copied().unwrap_or(0.0))
}

fn report(name: &str, found: &Found) -> Tally {
    let t = tally(found);
    let fastest = found.stories.values().map(|s| s.fastest).fold(0.0, f64::max);
    eprintln!(
        "{name}: {} fragments, {t:?}; fastest {fastest:.3e} m/s; substeps at most {}; covered {:.1} of {:.1} s; {:.2} ms a frame",
        found.stories.len(),
        found.max_steps,
        found.covered,
        found.asked,
        found.wall * 1e3 / (found.asked / (SPEED * FRAME_S as f64))
    );
    let flung: Vec<_> = found.stories.values().filter_map(|s| s.flung).collect();
    let (d, d_max) = median_max(flung.iter().map(|f| f.2).collect());
    let (miss, miss_max) = median_max(flung.iter().map(|f| f.4).collect());
    eprintln!("{name}: flung: at the frame's start {d:.3e} m from the hole (median; largest {d_max:.3e}); its frame-long prediction ends {miss:.3e} m from it (median; largest {miss_max:.3e})");
    t
}

#[test]
#[ignore = "core-L item 2's evidence, about 40 s in a debug build: run with --release --include-ignored --nocapture"]
fn fragments_beside_a_black_hole_at_20x() {
    const FRAMES: usize = 120;
    let game = run(Quirks::game(), FRAMES, None);
    let us = run(Quirks::universe_sandbox(), FRAMES, None);
    for (name, found) in [("game", &game), ("us", &us)] {
        let t = report(name, found);
        // US's own: under its set as under the game's, about one fragment in eight passes the speed of light, every one
        // in the integrator's substeps, ending its frame-long step beside the hole.
        assert!(t.flung * 10 > found.stories.len(), "{name}: {t:?}");
        assert!(found.stories.values().filter_map(|s| s.flung).all(|f| f.1 == "substeps (integrator)"), "{name}");
    }
    // A fragment's step bounded as a body's is (`timestepScalar` 100, a managed particle's; 1, a celestial's): what it
    // costs. The frames hit the 500-substep cap and drop most of their time (US's own rule for a frame its steps
    // cannot cover), and fragments still pass light (their steps are bounded, the cap is not).
    for scalar in [100.0, 1.0] {
        let found = run(Quirks::game(), FRAMES, Some(scalar));
        report(&format!("scalar {scalar}"), &found);
        assert!(found.max_steps == 500 && found.covered < 0.1 * found.asked, "scalar {scalar}");
    }
}
