//! `ThrowWorlds`: up to four collisions, each one `se_core::usim::UsWorld` run round its target (architecture-throw.md
//! B3): starting one, adding a thrown body to it, ending it. One job a file: the target as the catalog has it
//! (`target.rs`), one collision and its frame (`collision.rs`), making a thrown body (`make.rs`), the suns that only
//! shine (`suns.rs`). The bridge (`bridge.rs`) runs the frames and writes what the game reads; the conversions are
//! `frames.rs`, the clock `clock.rs`.
//!
//! A world is inertial: the target starts at its origin at rest. It is shown in the frame of its main body (the target,
//! or what swallowed it), which is drawn at the anchor (the target's place on its catalog orbit this frame) plus the
//! hand-over offset after a takeover (`frames::Shown`). A throw's place is an SE place, its velocity relative to the main
//! body.
//!
//! Every star of the system is in every collision as a sun that only shines (`suns.rs`); a sun is no body of the
//! collision for anything here (`Body::is_light_only_sun`).

use std::time::Instant;

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use bevy::tasks::{ComputeTaskPool, TaskPool};
use se_core::catalog::{Catalog, ObjectRef};
use se_core::upos::UPos;
use se_core::usim::rng::NRandom;
use se_core::usim::world::BodyEdit;
use se_core::usim::{BodyId, FrameOutput, Quirks, SubstepBudget};

use super::frames::{self, Shown};
use super::panel::distance;
use super::{BodyOverrides, tune};
use crate::system::SystemBody;

mod collision;
mod make;
mod suns;
mod target;

pub use collision::Collision;
pub use make::{Make, make_star, mix_name, rock_noun, star_name, thread_stream, with_article};
pub use target::TargetSpec;

/// Which fixes collisions started from now on use (`throw quirks us|game`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuirkSet {
    /// Universe Sandbox as it is, slips included.
    Us,
    /// The spec's "Bugs" table: the fixes it turns on.
    #[default]
    Game,
}

impl QuirkSet {
    pub fn quirks(self) -> Quirks {
        match self {
            QuirkSet::Us => Quirks::universe_sandbox(),
            QuirkSet::Game => Quirks::game(),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            QuirkSet::Us => "us",
            QuirkSet::Game => "game",
        }
    }
}

/// What a world body that stands for no catalog body is, for the drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Thrown (also when it is the main body after a takeover), or what a dead star thrown at left: a rock, or a
    /// star-like body (`ThrownStars`).
    Thrown,
    SolidFragment,
    /// A fragment at or below [`tune::GAS_DENSITY`].
    GasFragment,
}

/// A body to throw: what it is, where it starts (an SE place) and its velocity relative to the collision's main body
/// (m/s, SE's axes).
#[derive(Clone, Copy, Debug)]
pub struct Throw {
    pub make: Make,
    pub place: UPos,
    pub velocity_ms: DVec3,
    /// A rock's starting surface temperature (a star-like body has its own).
    pub surface_temperature_k: f32,
}

/// A body just thrown ([`ThrowWorlds::last_thrown`]): its collision ([`Collision::serial`]), its id in that collision's
/// world, what it was made as, its radius (m) and mass (kg) at birth, and its turn (SE's).
#[derive(Clone, Copy, Debug)]
pub struct JustThrown {
    pub collision: u64,
    pub id: BodyId,
    pub make: Make,
    pub radius_m: f64,
    pub mass_kg: f64,
    pub orient: DQuat,
}

/// The ranges every throw is checked against before anything is made (`tune`): a body of `radius_m` starting `place_m`
/// from the main body's centre at `velocity_ms` relative to it. Every number finite, the diameter above 0 and at most
/// [`tune::MAX_DIAMETER_KM`], the speed at most light's, the start within [`tune::MAX_PLACE_M`] of the target.
pub fn check_throw(radius_m: f64, place_m: DVec3, velocity_ms: DVec3) -> Result<(), String> {
    if !(radius_m.is_finite() && place_m.is_finite() && velocity_ms.is_finite()) {
        return Err("every number must be finite".to_string());
    }
    if !(radius_m > 0.0 && radius_m <= tune::MAX_DIAMETER_KM * 500.0) {
        return Err(format!("the diameter must be above 0 and at most {:e} km", tune::MAX_DIAMETER_KM));
    }
    if !(velocity_ms.length() <= tune::MAX_SPEED_MS) {
        return Err(format!("the speed must be at most {} km/s (light's)", tune::MAX_SPEED_MS / 1000.0));
    }
    if !(place_m.length() <= tune::MAX_PLACE_M) {
        return Err(format!("the start must be within {:e} m of the target", tune::MAX_PLACE_M));
    }
    Ok(())
}

/// What a throw aims at: the main body as drawn now (the target, or what swallowed it).
#[derive(Clone, Copy, Debug)]
pub struct Aim {
    pub centre: UPos,
    pub orient: DQuat,
    pub radius_m: f64,
    pub shape: DVec3,
}

impl Aim {
    /// A body in no collision, as SE draws it.
    pub fn of(body: &SystemBody) -> Aim {
        Aim { centre: body.pos, orient: body.orient, radius_m: body.radius_m, shape: body.shape }
    }
}

/// The game's side of one frame, the same for every collision.
#[derive(Clone, Copy, Debug)]
pub struct GameFrame {
    /// The game clock's date and speed (sim s per real s).
    pub jd: f64,
    pub rate: f64,
    /// Paused, or time running backwards: the worlds freeze (US's physics cannot run backwards).
    pub frozen: bool,
    /// Bevy's frame time (s) and the real time the frame took (s).
    pub dt: f32,
    pub real_dt: f32,
    /// The frame rate the fragment budget reads.
    pub fps: f32,
    /// The wall clock's milliseconds for the worlds' tick count; `None` in a test run's fixed-frame timing, where it is
    /// the collision's frame count times [`tune::FIXED_TICKS_PER_FRAME`] so runs repeat.
    pub wall_ms: Option<i32>,
}

/// Why a collision ends by itself after a frame.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// A body turned non-finite (the safety net); the line to log.
    Broken(String),
    /// Nothing thrown is left, no fragment, and nothing ever touched the target.
    Done,
}

/// What a collision is doing (the panel's Collisions list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    OnItsWay,
    Merging,
    Settled,
}

impl Phase {
    pub fn words(self) -> &'static str {
        match self {
            Phase::OnItsWay => "on its way",
            Phase::Merging => "merging",
            Phase::Settled => "settled",
        }
    }
}

/// What a collision has done so far (`throw state`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub frames: u64,
    /// Sim seconds the world was asked for (US's `DesiredDelta`, summed).
    pub asked_s: f64,
    /// The speed it really runs at (sim s per real s, smoothed).
    pub real_speed: f64,
    /// Fragments that joined the world, and bodies that left it (fragments, merged bodies, the removed ones).
    pub births: u64,
    pub deaths: u64,
    /// Thrown bodies and fragments removed as gone for good (`collision::escapes`).
    pub removed_far: u64,
    /// The sim seconds the world's last frame advanced, and the most any frame did.
    pub last_frame_s: f64,
    pub longest_frame_s: f64,
    /// The fastest any body has moved relative to the main body (m/s).
    pub fastest_ms: f64,
}

impl Collision {
    /// What a throw at this collision aims at.
    fn aim(&mut self, anchor: UPos) -> Option<Aim> {
        let shown = self.shown(anchor);
        let shape = if self.target_alive() { self.shape } else { DVec3::ONE };
        let b = self.main_body()?;
        Some(Aim { centre: shown.centre, orient: frames::to_se_turn(b.rotation.value), radius_m: b.radius.value, shape })
    }
}

/// Every collision running, at most [`tune::MAX_COLLISIONS`].
#[derive(Resource)]
pub struct ThrowWorlds {
    collisions: Vec<Collision>,
    /// The fixes collisions started from now on use.
    pub quirks: QuirkSet,
    /// The start of the clock the worlds' real-time budget and tick count read.
    origin: Instant,
    /// Whether collisions started from now on get the system's suns (`throw suns on|off`; on unless switched off, to
    /// see what the suns do).
    pub suns: bool,
}

impl Default for ThrowWorlds {
    fn default() -> Self {
        Self { collisions: Vec::new(), quirks: QuirkSet::default(), origin: Instant::now(), suns: true }
    }
}

impl ThrowWorlds {
    pub fn is_empty(&self) -> bool {
        self.collisions.is_empty()
    }

    pub fn len(&self) -> usize {
        self.collisions.len()
    }

    pub fn origin(&self) -> Instant {
        self.origin
    }

    pub fn contains(&self, target: ObjectRef) -> bool {
        self.get(target).is_some()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Collision> {
        self.collisions.iter_mut()
    }

    /// One frame of every collision whose `step` is set (one flag a collision, in order), each world on a thread of
    /// Bevy's compute pool when more than one runs: the worlds share nothing, so this is stepping them one after another,
    /// bit for bit (`worlds/tests.rs`). `real_time`: US's real-time budget on the wall clock since this instant, running
    /// that many times fast (each world takes its share of the frame's real time); `None` unbudgeted (a test run's fixed
    /// frames). The frames' results in the collisions' order, `None` for one not stepped.
    pub fn run_frames(&mut self, step: &[bool], g: &GameFrame, real_time: Option<(Instant, f64)>) -> Vec<Option<(FrameOutput, Option<End>)>> {
        let run = |c: &mut Collision| match real_time {
            Some((origin, n)) => {
                let mut clock = || origin.elapsed().as_secs_f64() * n;
                c.run_frame(g, SubstepBudget::RealTime(&mut clock))
            }
            None => c.run_frame(g, SubstepBudget::Unbudgeted),
        };
        let mut out: Vec<Option<(FrameOutput, Option<End>)>> = self.collisions.iter().map(|_| None).collect();
        let mut jobs: Vec<_> = self.collisions.iter_mut().zip(out.iter_mut()).zip(step).filter(|x| *x.1).map(|x| x.0).collect();
        if jobs.len() < 2 {
            for (c, o) in jobs {
                *o = Some(run(c));
            }
        } else {
            let run = &run;
            ComputeTaskPool::get_or_init(TaskPool::default).scope(|s| {
                for (c, o) in jobs.drain(..) {
                    s.spawn(async move { *o = Some(run(c)) });
                }
            });
        }
        out
    }

    /// What a throw at `target` aims at when it is in a collision (its main body as drawn now, `anchor` being the
    /// target's catalog place); `None` when it is in none.
    pub fn aim(&mut self, target: ObjectRef, anchor: UPos) -> Option<Aim> {
        self.collisions.iter_mut().find(|c| c.target == target)?.aim(anchor)
    }

    /// The centre a throw's place is given from so that [`Self::throw`] hands its world `place - centre` as the start
    /// relative to the main body, exactly: the collision's main body as it is shown (`anchor` being the target's catalog
    /// place), or the anchor itself for a collision about to start (its target at the world's origin). Where the target
    /// is drawn and where the catalog has it cancel out, so a throw worked out from what the player sees starts there.
    pub fn frame_centre(&mut self, target: ObjectRef, anchor: UPos) -> UPos {
        self.collisions.iter_mut().find(|c| c.target == target).map_or(anchor, |c| c.shown(anchor).centre)
    }

    fn get(&self, target: ObjectRef) -> Option<&Collision> {
        self.collisions.iter().find(|c| c.target == target)
    }

    /// The target of the collision numbered `serial` ([`Collision::serial`]), while it runs.
    pub fn target_of(&self, serial: u64) -> Option<ObjectRef> {
        self.collisions.iter().find(|c| c.serial == serial).map(|c| c.target)
    }

    /// The body last thrown at `target`'s collision, as it was made (it joins its world at the world's next frame).
    pub fn last_thrown(&self, target: ObjectRef) -> Option<JustThrown> {
        let c = self.get(target)?;
        let &(id, make) = c.thrown.last()?;
        let b = c.world.body(id)?;
        Some(JustThrown { collision: c.serial, id, make, radius_m: b.radius.value, mass_kg: b.mass.value, orient: frames::to_se_turn(b.rotation.value) })
    }

    /// The bodies of `target`'s collision besides its main body, relative to the main body, with their radii
    /// ([`Collision::others_round`]); none when it is in no collision.
    pub fn others_round(&self, target: ObjectRef) -> Vec<(DVec3, f64)> {
        self.get(target).map_or_else(Vec::new, Collision::others_round)
    }

    /// The surface temperature (K) of `target` as its collision simulates it (the info panel's), while it is in one and
    /// still there.
    pub fn target_temperature_k(&self, target: ObjectRef) -> Option<f32> {
        let c = self.get(target)?;
        c.world.body(c.target_body?)?.temperature.map(|t| t.surface)
    }

    /// The velocity of the body `id` of `target`'s collision relative to its main body (m/s).
    pub fn relative_velocity(&self, target: ObjectRef, id: BodyId) -> Option<DVec3> {
        self.get(target)?.relative_velocity(id)
    }

    /// The thread stream the next star thrown at `target` (whose record's first name is `name`) draws from: its
    /// collision's, or a new collision's (making the target draws nothing from it). With it a throw's star is known
    /// before it is thrown (`make_star` on a copy): the panel's hover and the dev command's plan.
    pub fn thread_stream(&self, target: ObjectRef, name: &str) -> NRandom {
        self.get(target).map_or_else(|| thread_stream(name), |c| c.streams.thread)
    }

    /// Throws `t` at `target`, whose catalog place this frame is `anchor`: into its collision if it has one, else into a
    /// new one made from `spec` (refused for a fifth target). Refused, with the reason, when the body cannot be made, a
    /// number is out of range ([`check_throw`]) or the body would start touching or inside the main body. Nothing changes
    /// when refused. `speed` is the time speed a new world starts with.
    pub fn throw(&mut self, target: ObjectRef, spec: Option<&TargetSpec>, t: &Throw, speed: f64, anchor: UPos) -> Result<String, String> {
        let what = t.make.name();
        let words = format!("{} at {} km/s", t.make.words(), t.velocity_ms.length() / 1000.0);
        if let Some(c) = self.collisions.iter_mut().find(|c| c.target == target) {
            let name = c.name.clone();
            let shown = c.shown(anchor);
            let (vel, radius) = match c.main_body() {
                Some(m) => (m.velocity.value, m.radius.value),
                None => return Err(format!("{name}'s collision has no body left: reset it first")),
            };
            let at = shown.to_world(t.place);
            let mut streams = c.streams.clone();
            let body = make::make(&t.make, &mut streams, t.surface_temperature_k)?;
            ready(what, body.radius.value, at - shown.main_m, t.velocity_ms, radius, &c.others_round(), &name)?;
            let id = c.add(body, streams, t.make, at, vel + t.velocity_ms)?;
            c.last_throw = words;
            return Ok(format!("{} ({id:?}) joins the collision at {name}", with_article(what)));
        }
        if self.collisions.len() >= tune::MAX_COLLISIONS {
            return Err(tune::FIFTH_REFUSED.to_string());
        }
        let spec = spec.ok_or_else(|| "the target is in no collision and was not given".to_string())?;
        let at = Shown { centre: anchor, main_m: DVec3::ZERO }.to_world(t.place);
        // (Started first, as the thrown body continues its streams; dropped, with nothing changed, when refused.)
        let mut c = Collision::start(spec, self.quirks, speed)?;
        let mut streams = c.streams.clone();
        let body = make::make(&t.make, &mut streams, t.surface_temperature_k)?;
        ready(what, body.radius.value, at, t.velocity_ms, spec.radius_m, &[], &spec.name)?;
        let id = c.add(body, streams, t.make, at, t.velocity_ms)?;
        c.last_throw = words;
        info!(
            "throw: a collision at {} starts: {:.4e} kg, radius {:.1} km, {:.1} K, spin {:.6e} rad/s, quirks {}",
            spec.name,
            spec.mass_kg,
            spec.radius_m / 1000.0,
            spec.surface_temperature_k,
            spec.spin.length(),
            self.quirks.name()
        );
        self.collisions.push(c);
        Ok(format!("{} ({id:?}) starts a collision at {}", with_article(what), spec.name))
    }

    /// `throw poison`, the safety net's test hook: the main body of `target`'s collision is given a velocity no world
    /// can hold, so a body turns non-finite in the next frames and the bridge must end the collision.
    pub fn poison(&mut self, target: ObjectRef) -> Result<String, String> {
        let c = self.collisions.iter_mut().find(|c| c.target == target).ok_or_else(|| "it is in no collision".to_string())?;
        let main = c.main;
        c.world().edit(main, BodyEdit::Velocity(DVec3::splat(f64::MAX))).map_err(|e| e.to_string())?;
        c.last_throw = format!("{} (poisoned by `throw poison`)", c.last_throw);
        Ok(format!("{}'s main body is given a velocity of f64::MAX", c.name))
    }

    /// Ends the collision at `target`, or every one: its world, thrown bodies and fragments go, and its target is back on
    /// its catalog orbit (its override removed). Returns the names of the targets set free.
    pub fn reset(&mut self, target: Option<ObjectRef>, overrides: &mut BodyOverrides) -> Vec<String> {
        let mut names = Vec::new();
        self.collisions.retain(|c| {
            let keep = target.is_some_and(|t| t != c.target);
            if !keep {
                overrides.remove(c.target);
                names.push(c.name.clone());
            }
            keep
        });
        names
    }

    /// Every collision ends (the active system changed; the overrides are cleared there).
    pub fn clear(&mut self) {
        self.collisions.clear();
    }

    /// Ends the collisions whose target's record was edited into another body; returns their targets.
    pub fn retain_matching(&mut self, cat: &Catalog) -> Vec<ObjectRef> {
        let mut ended = Vec::new();
        self.collisions.retain(|c| {
            let keep = c.record.matches(cat, c.target);
            if !keep {
                ended.push(c.target);
            }
            keep
        });
        ended
    }
}

/// A throw's start (`rel`, from the main body's centre) of a body of `radius` m (a `what`) at `velocity` in range
/// ([`check_throw`]) and clear of the main body (of `main_radius` m) and of the collision's other bodies (`others`, from
/// the main body's centre, with their radii): else refused, with how far to back away. So nothing is ever started
/// touching or inside anything.
fn ready(what: &str, radius: f64, rel: DVec3, velocity: DVec3, main_radius: f64, others: &[(DVec3, f64)], name: &str) -> Result<(), String> {
    check_throw(radius, rel, velocity)?;
    let gap = rel.length() - radius - main_radius;
    if !(gap > 0.0) {
        return Err(format!("the {what} would start touching or inside {name}: back away {}", distance(1000.0 - gap)));
    }
    let worst = others.iter().map(|(c, r)| (rel - *c).length() - radius - r).fold(f64::INFINITY, f64::min);
    if !(worst > 0.0) {
        return Err(format!("the {what} would start touching or inside another body of {name}'s collision: back away {}", distance(1000.0 - worst)));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_stars;
