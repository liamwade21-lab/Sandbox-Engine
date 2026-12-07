//! What a step costs (P10): the mean and the worst milliseconds of `step_frame` over 300 frames, unbudgeted and with
//! one substep a frame, in three scenes, and where the time goes (`frame::laps`, the parts of `step_frame` in test
//! builds). Ignored: a measurement, meaningful only in a release build, on a quiet machine:
//! `cargo test -p se_core --release step_cost -- --ignored --nocapture --test-threads=1`.

use std::time::Instant;

use glam::DVec3;

use super::scene::{Replay, SurfaceSource, ID_SETS};
use super::trace::Trace;
use crate::usim::body::{BodyKind, BudgetContext};
use crate::usim::config::Settings;
use crate::usim::create::{from_mass_and_radius, known_body, light_only_sun, rock, CreationRandom, RockMix, Spin};
use crate::usim::frame::{laps, FrameInput, FrameOutput, SubstepBudget};
use crate::usim::ids::BodyId;
use crate::usim::quirks::Quirks;
use crate::usim::world::UsWorld;

const FRAMES: usize = 300;

/// The two budgets measured.
fn budget(fixed: bool) -> SubstepBudget<'static> {
    if fixed { SubstepBudget::Fixed(1) } else { SubstepBudget::Unbudgeted }
}

/// Times `frames` calls of `step` (frame index from 0) and prints the mean, the worst and the parts of the frame.
fn measure(scene: &str, frames: usize, fixed: bool, mut step: impl FnMut(usize, SubstepBudget<'static>) -> FrameOutput) {
    let mut ms = Vec::with_capacity(frames);
    let mut substeps = 0;
    laps::start();
    for f in 0..frames {
        let t = Instant::now();
        let out = step(f, budget(fixed));
        ms.push(t.elapsed().as_secs_f64() * 1e3);
        substeps += out.step_count as usize;
    }
    let mut parts = laps::stop();
    parts.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mean = ms.iter().sum::<f64>() / frames as f64;
    let worst = ms.iter().copied().fold(0.0, f64::max);
    let total: f64 = parts.iter().map(|p| p.1).sum();
    eprintln!(
        "{scene}, {}: mean {mean:.3} ms, worst {worst:.3} ms, {:.1} substeps a frame",
        if fixed { "Fixed(1)" } else { "Unbudgeted" },
        substeps as f64 / frames as f64
    );
    for (name, s) in parts.iter().take(24) {
        eprintln!("    {:5.1} %  {:.3} ms a frame  {name}", 100.0 * s / total, s * 1e3 / frames as f64);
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
    measure(&format!("{scene} from frame {from}"), FRAMES, fixed, |f, b| r.step(from + f as i64, b));
}


#[test]
#[ignore = "a measurement: run in a release build with --ignored --nocapture --test-threads=1"]
fn step_cost() {
    for fixed in [false, true] {
        let mut w = earth_and_a_sun();
        measure("Earth and a light-only Sun", FRAMES, fixed, |_, budget| {
            w.step_frame(FrameInput { delta_time: 1.0 / 60.0, smooth_delta_time: 1.0 / 60.0, speed: 60.0, budget, fps: 60.0, tick_count: 0 })
        });
        replayed("R3b", 100, fixed);
        replayed("R8", 1, fixed);
    }
}

/// The frames of the cost table's row (d) before its measured stretch: the game's `moon` scene
/// (`.optimize/bench/throw_scenes.sh`) runs its collision 943 frames at 300x (the throw, its fall, the contact, the
/// hour after), then measures at 30x.
const MOON_FRAMES_AT_300: usize = 943;
/// The frames at 300x after the contact's first fragment before the "just after contact" stretch is measured (300 s),
/// and that stretch's length (60 frames, 300 s more).
const AFTER_CONTACT_WAIT: usize = 60;
const AFTER_CONTACT_FRAMES: usize = 60;

/// Where Earth's surface temperature comes from in the row-(d) scene.
#[derive(Clone, Copy, Debug)]
enum Surface {
    /// The surface grid at the game's 2048 lines, its GPU jobs dropped, so its readbacks are never answered (B5): the
    /// surface group's own cost, Earth's temperature frozen.
    Grid,
    /// No grid: Earth's surface temperature fed each frame (`surface_readback`, as the replays feed a recording's): 288 K
    /// until the first contact, this (K) from then on.
    Fed(f32),
}

/// The game's world of the cost table's row (d), stepped as a test run's fixed frames step it: US's Earth made as the
/// game makes a target (the game's settings and quirks, the finite watch on), a light-only Sun 1 AU away, and a
/// Moon-sized rock (3,475 km, rock, at 255 K) thrown at Earth's centre at 10 km/s from 3 of its radii ahead of a camera
/// 20,000 km up (`throw rock 3475 10 Earth`).
struct Moon {
    w: UsWorld,
    earth: BodyId,
    surface: Surface,
    frame: usize,
    /// The frame of the first contact's first fragment.
    contact: Option<usize>,
}

impl Moon {
    fn new(surface: Surface) -> Moon {
        let k = known_body("Earth").unwrap();
        let spin = Spin { axis: DVec3::Y, rotation_period_s: 86_164.1 };
        let earth = from_mass_and_radius("Earth", k.mass, k.radius, Some(spin), Some(288.0), &mut CreationRandom::new(12345)).unwrap();
        let sun = light_only_sun(1.9891E+30, 6.955e8, 3.828e26, 5778.0, DVec3::new(1.495978707e11, 0.0, 0.0)).unwrap();
        let mut w = UsWorld::new(Settings::default(), Quirks::game(), 300.0);
        w.watch_finite(true);
        match surface {
            Surface::Grid => {
                w.set_surface_resolution(2048).unwrap();
                w.set_surface_grid(true).unwrap();
            }
            Surface::Fed(_) => w.settings_mut().trust_untiled_surface_temperature = true,
        }
        let earth = w.add_body(earth).unwrap();
        w.add_body(sun).unwrap();
        let mut moon = rock(3.475e6 / 2.0, RockMix::Rock, true, Some(255.0)).unwrap();
        let start = k.radius + 2.0e7 - 3.0 * moon.radius.value;
        moon.position.value = DVec3::new(0.0, 0.0, start);
        moon.velocity.value = DVec3::new(0.0, 0.0, -1.0e4);
        w.add_body(moon).unwrap();
        Moon { w, earth, surface, frame: 0, contact: None }
    }

    /// One frame of a test run's fixed-frame timing at `speed` (the game's `timing frame`: 1/60 s, 60 fps, the tick
    /// count its collision counts, `tune::FIXED_TICKS_PER_FRAME` = 16 a frame).
    fn step(&mut self, speed: f64, budget: SubstepBudget<'_>) -> FrameOutput {
        if let (Surface::Fed(hot), Some(b)) = (self.surface, self.w.body_mut(self.earth)) {
            b.surface_readback = Some(if self.contact.is_some() { hot } else { 288.0 });
        }
        let input = FrameInput {
            delta_time: 1.0 / 60.0,
            smooth_delta_time: 1.0 / 60.0,
            speed,
            budget,
            fps: 60.0,
            tick_count: (self.frame as i32).wrapping_mul(16),
        };
        let out = self.w.step_frame(input);
        // Nobody runs the GPU's jobs here: dropped, so their readbacks are never answered (B5).
        self.w.take_surface_frame();
        if self.contact.is_none() && self.w.bodies().any(|(_, b)| b.kind == BodyKind::Fragment) {
            self.contact = Some(self.frame);
        }
        self.frame += 1;
        out
    }

    /// Steps at 300x until `done` says so; `each` sees the world after every frame.
    fn run_until(&mut self, done: impl Fn(&Moon) -> bool, each: &mut impl FnMut(usize, &UsWorld)) {
        while !done(self) {
            self.step(300.0, SubstepBudget::Unbudgeted);
            each(self.frame - 1, &self.w);
        }
    }

    /// How many bodies of each kind the world holds.
    fn census(&self) -> String {
        census(&self.w)
    }
}

/// How many bodies of each kind a world holds.
fn census(w: &UsWorld) -> String {
    let fragments = w.bodies().filter(|(_, b)| b.kind == BodyKind::Fragment).count();
    let volatile = w.bodies().filter(|(_, b)| b.lifetime.is_some_and(|l| l.budget == BudgetContext::VolatileFragmentation)).count();
    format!(
        "{} bodies, {fragments} of them fragments ({volatile} of them the volatile budget's gas puffs), {} pairs",
        w.bodies().count(),
        w.pairs().count()
    )
}

/// The cost table's row (d) in the core, every part of the frame, at two states: just after contact (300 s after it,
/// 300 s at 300x) and an hour after (300 frames at the scene's 30x), unbudgeted as a test run's fixed frames are; with
/// the grid (its own cost), and fed Earth's surface temperature as the real game's recording has it (1,780 K) and as the
/// grid's fault of 2026-12-07 makes it (2,470 K: it sheds gas for ever), so the gas's share shows.
#[test]
#[ignore = "a measurement: run in a release build with --ignored --nocapture --test-threads=1"]
fn moon_cost() {
    for surface in [Surface::Grid, Surface::Fed(1780.0), Surface::Fed(2470.0)] {
        let mut m = Moon::new(surface);
        m.run_until(|m| m.contact.is_some_and(|c| m.frame >= c + AFTER_CONTACT_WAIT), &mut |_, _| {});
        eprintln!("{surface:?}: contact at frame {:?}; at frame {}: {}", m.contact, m.frame, m.census());
        let label = format!("{surface:?}, just after contact, at 300x");
        measure(&label, AFTER_CONTACT_FRAMES, false, |_, budget| m.step(300.0, budget));
        m.run_until(|m| m.frame >= MOON_FRAMES_AT_300, &mut |_, _| {});
        eprintln!("{surface:?}: at frame {}: {}", m.frame, m.census());
        measure(&format!("{surface:?}, an hour after, at 30x"), FRAMES, false, |_, budget| m.step(30.0, budget));
        eprintln!("{surface:?}: at its end: {}", m.census());
    }
}

/// Every body and the report after every frame of the whole row-(d) collision in each of its surface sources (1,243
/// frames: the throw, the fall, the contact, the hour after at 300x, 300 frames at 30x), folded into one number, printed
/// every 100 frames: a change that claims to change no result must leave every line the same.
#[test]
#[ignore = "slow in a debug build: run in a release build with --ignored --nocapture"]
fn moon_fingerprint() {
    use std::hash::{DefaultHasher, Hash, Hasher};
    for surface in [Surface::Grid, Surface::Fed(1780.0), Surface::Fed(2470.0)] {
        let mut h = DefaultHasher::new();
        let mut fold = |f: usize, w: &UsWorld| {
            for (id, b) in w.bodies() {
                format!("{id:?}{b:?}").hash(&mut h);
            }
            format!("{:?}", w.report()).hash(&mut h);
            if f % 100 == 99 {
                eprintln!("{surface:?} fingerprint after frame {f}: {:016x} ({})", h.finish(), census(w));
            }
        };
        let mut m = Moon::new(surface);
        m.run_until(|m| m.frame >= MOON_FRAMES_AT_300, &mut fold);
        for _ in 0..FRAMES {
            m.step(30.0, SubstepBudget::Unbudgeted);
            fold(m.frame - 1, &m.w);
        }
    }
}

/// The bits of every number the finite watch looks at (`Body::first_non_finite_watched`), body by body.
fn watched_bits(w: &UsWorld) -> Vec<(BodyId, Vec<u64>)> {
    let v = |v: DVec3| [v.x, v.y, v.z].map(f64::to_bits);
    w.bodies()
        .map(|(id, b)| {
            let mut bits = Vec::with_capacity(32);
            for x in [b.position.value, b.velocity.value, b.angular_velocity.value, b.acceleration.value, b.jerk.value, b.force.value, b.torque.value] {
                bits.extend(v(x));
            }
            bits.extend(b.rotation.value.to_array().map(|x| u64::from(x.to_bits())));
            bits.extend([b.mass.value, b.radius.value, b.density.value].map(f64::to_bits));
            bits.push(b.temperature.map_or(u64::MAX, |t| u64::from(t.surface.to_bits())));
            bits.push(b.luminosity.map_or(u64::MAX, |l| l.value.to_bits()));
            (id, bits)
        })
        .collect()
}

/// The groups of systems the finite watch does not look after (`UsWorld::watch_point_unchanged`: collision detection,
/// the polytropes) change none of the numbers it looks at, in any frame of the whole row-(d) collision with its gas.
#[test]
#[ignore = "slow in a debug build: run in a release build with --ignored --nocapture"]
fn the_unwatched_groups_write_no_watched_field() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use crate::usim::frame::probe;

    let before = Rc::new(RefCell::new(Vec::new()));
    let checked = Rc::new(Cell::new(0usize));
    let (b, c) = (before.clone(), checked.clone());
    probe::set(move |w, after| match after {
        "post: mass loss" | "collision overlap, transfer, events" => *b.borrow_mut() = watched_bits(w),
        "collision detection" | "polytropes" => {
            assert!(*b.borrow() == watched_bits(w), "`{after}` changed a watched number");
            c.set(c.get() + 1);
        }
        _ => {}
    });
    let mut m = Moon::new(Surface::Fed(2470.0));
    m.run_until(|m| m.frame >= MOON_FRAMES_AT_300, &mut |_, _| {});
    probe::clear();
    assert_eq!(checked.get(), 2 * MOON_FRAMES_AT_300);
    eprintln!("{} checkpoints checked; at the end: {}", checked.get(), m.census());
}
