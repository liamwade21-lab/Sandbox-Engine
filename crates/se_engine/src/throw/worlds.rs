//! `ThrowWorlds`: up to four collisions, each one `se_core::usim::UsWorld` run round its target (architecture-throw.md
//! B3). Starting one, adding a thrown body to it, one frame of it (its clock, the bookkeeping, what ends it), ending it,
//! and what a collision knows about its bodies after a frame: which world body stands for the catalog body, which is its
//! main body, what was thrown, what is a fragment. The bridge (`bridge.rs`) runs the frames and writes what the game
//! reads; the conversions are `frames.rs`, the clock `clock.rs`.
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
use se_core::catalog::{Catalog, ObjectRef};
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;
use se_core::usim::world::BodyEdit;
use se_core::usim::{
    self, Body, BodyId, BodyKind, CreationRandom, FrameInput, FrameOutput, KillReason, Quirks, ReportEvent, RockMix, Settings, SubstepBudget,
    UsWorld,
};

use super::clock::{self, Approach, WorldClock};
use super::frames::Shown;
use super::{BodyOverride, BodyOverrides, RecordId, frames, tune};
use crate::data::SeData;
use crate::system::{BodyLighting, SystemBody};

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
    Thrown,
    SolidFragment,
    /// A fragment at or below [`tune::GAS_DENSITY`].
    GasFragment,
}

/// A catalog body as a collision's target is made from.
#[derive(Clone, Debug)]
pub struct TargetSpec {
    pub obj: ObjectRef,
    /// The catalog record's first name (US's own database knows the Solar System's by it).
    pub name: String,
    pub mass_kg: f64,
    pub radius_m: f64,
    /// SE's ellipsoid (`SystemBody::shape`); the world's body is a sphere, its override keeps this shape.
    pub shape: DVec3,
    pub orient: DQuat,
    /// SE's spin in its body frame (rad/s).
    pub spin: DVec3,
    pub surface_temperature_k: f32,
    /// Its record when the collision started: the collision ends if an in-place edit makes it another body.
    pub record: RecordId,
    /// The game's date its turn and spin are for: the collision's clock starts there.
    pub jd: f64,
}

impl TargetSpec {
    /// The target `body` of the active system as the catalog has it at `jd`: its mass as the game's gravity takes it
    /// (`ship::body_mass`), its catalog radius, its turn and spin at that instant, and its starting surface temperature:
    /// SE's own (the info panel's average) when it has one, else the equilibrium under its star (`tune`).
    pub fn from_catalog(data: &SeData, jd: f64, body: &SystemBody, lighting: Option<&BodyLighting>) -> Result<TargetSpec, String> {
        let cat = &data.catalog;
        let obj = body.obj;
        let record = RecordId::of(cat, obj).ok_or_else(|| "the target is not a body or a star".to_string())?;
        let name = record.name.clone();
        let radius_m = body.catalog_radius_m;
        if !(radius_m > 0.0) {
            return Err(format!("{name} has no radius"));
        }
        let mass_kg = crate::ship::body_mass(data, obj, radius_m);
        if !(mass_kg > 0.0) {
            return Err(format!("{name} has no mass"));
        }
        let eph = Ephemeris::new(cat);
        let surface_temperature_k =
            catalog_temperature(&eph, cat, obj, jd).unwrap_or_else(|| tune::equilibrium_temperature(lighting.map_or(0.0, |l| l.heat as f64)));
        Ok(TargetSpec {
            obj,
            name,
            mass_kg,
            radius_m,
            shape: body.catalog_shape,
            orient: eph.orientation(obj, jd),
            spin: frames::body_spin(|t| eph.orientation(obj, t), jd),
            surface_temperature_k,
            record,
            jd,
        })
    }
}

/// SE's average surface temperature of a planet or moon at `jd`, as its info panel shows it (`hud.rs`): the climate
/// model under the system's stars, with SE's completion of its atmosphere. `None` for anything else.
fn catalog_temperature(eph: &Ephemeris, cat: &Catalog, obj: ObjectRef, jd: f64) -> Option<f32> {
    use se_core::climate::{self, display};
    let ObjectRef::Body(i) = obj else { return None };
    let i = i as usize;
    let walk = climate::system_walk(cat, cat.system_root(obj)?);
    let model = crate::hud::climate_model(eph, cat, i, jd, &climate::system_stars_in(cat, &walk));
    let t = model.panel(&display::catalog_view_from(eph, cat, i, jd, &display::view_stars(cat, walk))).average;
    (t.is_finite() && t > 0.0).then_some(t)
}

/// A body to throw: where it starts (an SE place) and its velocity relative to the collision's main body (m/s, SE's
/// axes).
#[derive(Clone, Copy, Debug)]
pub struct Throw {
    pub mix: RockMix,
    pub radius_m: f64,
    pub place: UPos,
    pub velocity_ms: DVec3,
    pub surface_temperature_k: f32,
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
    /// Thrown bodies and fragments removed as gone for good ([`escapes`]).
    pub removed_far: u64,
}

/// One collision: a target and everything thrown at it, in one world.
pub struct Collision {
    pub target: ObjectRef,
    pub name: String,
    world: UsWorld,
    /// The world body that stands for the catalog body; `None` once it is gone.
    target_body: Option<BodyId>,
    /// The collision's main body: the target, or what swallowed it.
    main: BodyId,
    /// Who swallowed the main body (it leaves the world at the start of the next frame), and where it was from the main
    /// body then (world m): the hand-over.
    heir: Option<(BodyId, Option<DVec3>)>,
    /// The main body's world place after the last frame.
    last_main_m: DVec3,
    /// Where the main body is drawn from the anchor (m): 0 while the target lives; after a takeover, where the new main
    /// body was drawn, so nothing jumps.
    offset_m: DVec3,
    thrown: Vec<(BodyId, RockMix)>,
    /// How many bodies were ever thrown at it.
    thrown_total: u32,
    /// The bodies of the collision's first frame (the trace's `initial` column).
    initial: Vec<BodyId>,
    /// Whether anything ever touched the target.
    touched: bool,
    /// The last throw, in words (for the safety net's line).
    last_throw: String,
    pub clock: WorldClock,
    pub quirks: QuirkSet,
    pub stats: Stats,
    record: RecordId,
    catalog_radius_m: f64,
    shape: DVec3,
    /// The target's last turn, kept for its override once it is gone.
    last_turn: DQuat,
    /// The frame the arrival guard began holding the clock back, while it does (`clock.rs`).
    guard_since: Option<u64>,
    /// Which world bodies stand for which stars of the system, the suns that only shine (`suns.rs`); `None` until they
    /// are added, before the world's first frame.
    suns: Option<Vec<suns::Lit>>,
    /// The creation stream the target was made with, continued for every body made in the collision, as US's session
    /// streams are (`CreationRandom`): a thrown body's height maps are `PlanetAppearance.Random`'s next draws.
    random: CreationRandom,
}

impl Collision {
    /// A new world holding `spec`'s target at the origin, at rest, turned and spinning as the catalog has it; its
    /// first frame runs at `speed`.
    fn start(spec: &TargetSpec, quirks: QuirkSet, speed: f64) -> Result<Collision, String> {
        let mut random = CreationRandom::new(usim::create::seed_from_name(&spec.name));
        let mut body = usim::from_mass_and_radius(
            &spec.name,
            spec.mass_kg,
            spec.radius_m,
            Some(frames::us_spin(spec.orient, spec.spin)),
            Some(spec.surface_temperature_k),
            &mut random,
        )
        .map_err(|e| format!("{} cannot be simulated: {e}", spec.name))?;
        body.rotation.value = frames::to_world_turn(spec.orient);
        body.angular_velocity.value = frames::to_world_spin(spec.spin);
        let mut world = UsWorld::new(Settings::default(), quirks.quirks(), speed);
        let id = world.add_body(body).map_err(|e| format!("{} cannot be simulated: {e}", spec.name))?;
        Ok(Collision {
            target: spec.obj,
            name: spec.name.clone(),
            world,
            target_body: Some(id),
            main: id,
            heir: None,
            last_main_m: DVec3::ZERO,
            offset_m: DVec3::ZERO,
            thrown: Vec::new(),
            thrown_total: 0,
            initial: vec![id],
            touched: false,
            last_throw: String::new(),
            clock: WorldClock::new(spec.jd, speed),
            quirks,
            stats: Stats::default(),
            record: spec.record.clone(),
            catalog_radius_m: spec.radius_m,
            shape: spec.shape,
            last_turn: spec.orient,
            guard_since: None,
            suns: None,
            random,
        })
    }

    pub fn world(&mut self) -> &mut UsWorld {
        &mut self.world
    }

    /// The safety net's ending for a fault found outside the world's own step (a surface job that could not run, B5):
    /// the same line and the same restoring as a body turned non-finite.
    pub fn broken(&self, why: &str) -> End {
        End::Broken(format!(
            "throw: {}'s collision ends: {why} in its frame {} (its last throw: {}); {} is back on its catalog orbit",
            self.name, self.stats.frames, self.last_throw, self.name
        ))
    }

    /// The collision's main body (the target, or what swallowed it), if it is still there.
    pub fn main_body(&mut self) -> Option<&Body> {
        let main = self.main;
        self.world().body(main)
    }

    pub fn target_alive(&self) -> bool {
        self.target_body.is_some()
    }

    /// Where the main body is drawn from the anchor (m): 0 while the target lives.
    pub fn offset_m(&self) -> DVec3 {
        self.offset_m
    }

    /// Where the collision is shown this frame, its target's catalog place being `anchor`.
    pub fn shown(&mut self, anchor: UPos) -> Shown {
        let last = self.last_main_m;
        let main_m = self.main_body().map_or(last, |b| b.position.value);
        Shown { centre: anchor.offset_m(self.offset_m), main_m }
    }

    /// What a throw at this collision aims at.
    fn aim(&mut self, anchor: UPos) -> Option<Aim> {
        let shown = self.shown(anchor);
        let shape = if self.target_alive() { self.shape } else { DVec3::ONE };
        let b = self.main_body()?;
        Some(Aim { centre: shown.centre, orient: frames::to_se_turn(b.rotation.value), radius_m: b.radius.value, shape })
    }

    /// How many bodies were ever thrown at it.
    pub fn thrown_total(&self) -> u32 {
        self.thrown_total
    }

    /// What it is doing, for the panel: nothing has touched the target yet; something has and bodies besides the main
    /// one are left (thrown bodies merging, fragments); or only the main body is left.
    pub fn phase(&mut self) -> Phase {
        if !self.touched {
            return Phase::OnItsWay;
        }
        let main = self.main;
        if self.world().bodies().any(|(id, b)| id != main && !b.is_light_only_sun()) { Phase::Merging } else { Phase::Settled }
    }

    /// Whether `id` was in the collision's first frame (the trace's `initial` column).
    pub fn is_initial(&self, id: BodyId) -> bool {
        self.initial.contains(&id)
    }

    /// What `id` is, in words: the target's name, a sun's star's name, the thrown body's mix, or `fragment` (the trace's
    /// `name` column).
    pub fn label(&self, id: BodyId) -> String {
        if self.target_body == Some(id) {
            return self.name.clone();
        }
        if let Some(star) = self.sun_name(id) {
            return star.to_string();
        }
        self.thrown.iter().find(|t| t.0 == id).map_or_else(|| "fragment".to_string(), |t| mix_name(t.1).to_string())
    }

    /// Makes `t`'s body and adds it at a world place and velocity (US's add path: it joins at the next frame). Made as US
    /// makes a rock (`usim::rock`), then `PlanetAppearance.Initialize`'s draws, which run inside its `Body.Initialize`
    /// right after (`create/appearance.rs`), from the collision's creation stream: its height maps. The stream moves on
    /// only once the body is in, so a refused throw changes nothing.
    fn add(&mut self, t: &Throw, place: DVec3, velocity: DVec3) -> Result<BodyId, String> {
        let mut body = usim::rock(t.radius_m, t.mix, true, Some(t.surface_temperature_k)).map_err(|e| format!("the {} cannot be made: {e}", mix_name(t.mix)))?;
        let mut random = self.random.clone();
        usim::create::initialize_appearance(&mut body, &mut random);
        body.position.value = place;
        body.velocity.value = velocity;
        let first_frame = self.stats.frames == 0;
        let id = self.world().add_body(body).map_err(|e| format!("the thrown body was refused: {e}"))?;
        self.random = random;
        self.thrown.push((id, t.mix));
        self.thrown_total += 1;
        if first_frame {
            self.initial.push(id);
        }
        Ok(id)
    }

    /// Every body of the world but the target's and the suns, with what it is (bodies still waiting to join are left out).
    pub fn others(&mut self) -> impl Iterator<Item = (BodyId, &Body, Kind)> {
        let Collision { world, thrown, target_body, .. } = self;
        let (thrown, target_body) = (&*thrown, *target_body);
        let world = &*world;
        world.bodies().filter(move |(id, b)| Some(*id) != target_body && !b.is_pending() && !b.is_light_only_sun()).map(move |(id, b)| {
            let kind = if thrown.iter().any(|t| t.0 == id) {
                Kind::Thrown
            } else if b.density.value <= tune::GAS_DENSITY {
                Kind::GasFragment
            } else {
                Kind::SolidFragment
            };
            (id, b, kind)
        })
    }

    /// How many of each kind [`Self::others`] has: thrown, solid fragments, gas fragments.
    pub fn counts(&mut self) -> [usize; 3] {
        let mut n = [0; 3];
        for (_, _, k) in self.others() {
            n[k as usize] += 1;
        }
        n
    }

    /// Whether a world body besides the main one counts as a body of the collision (no throw may start in or behind
    /// it, the arrival guard watches it): what was thrown, and any solid body at least [`tune::BIG_FRAGMENT_RADIUS_M`]
    /// big. Gas puffs never count (they swell to tens of thousands of km and held the guard for good: measured). Bodies
    /// still waiting to join count; bodies already being taken out do not, nor do the suns.
    fn counts_as_body(&self, id: BodyId, b: &Body) -> bool {
        let big_solid = b.radius.value >= tune::BIG_FRAGMENT_RADIUS_M && b.density.value > tune::GAS_DENSITY;
        id != self.main && b.destroy_entity.is_none() && !b.is_light_only_sun() && (big_solid || self.thrown.iter().any(|t| t.0 == id))
    }

    /// The collision's bodies besides the main one ([`Self::counts_as_body`]): their places relative to the main body (m;
    /// as drawn, the collision being shown in its frame) and their radii.
    pub fn others_round(&self) -> Vec<(DVec3, f64)> {
        let Some(pm) = self.world.body(self.main).map(|m| m.position.value) else { return Vec::new() };
        self.world.bodies().filter(|(id, b)| self.counts_as_body(*id, b)).map(|(_, b)| (b.position.value - pm, b.radius.value)).collect()
    }

    /// The arrival guard's limit for the coming frame (`clock::arrival_limit_s`), from every body of the collision
    /// closing on its main body; `None` when none is.
    fn arrival_limit(&self) -> Option<f64> {
        let m = self.world.body(self.main)?;
        let (pm, vm, mm, g) = (m.position.value, m.velocity.value, m.mass.value, self.world.config().g);
        let approaches = self.world.bodies().filter(|(id, b)| self.counts_as_body(*id, b)).map(|(_, b)| Approach {
            rel_m: b.position.value - pm,
            vel_ms: b.velocity.value - vm,
            radius_m: b.radius.value,
            gm: g * (mm + b.mass.value),
        });
        clock::arrival_limit_s(m.radius.value, approaches)
    }

    /// A body's velocity relative to the main body (m/s).
    pub fn relative_velocity(&self, id: BodyId) -> Option<DVec3> {
        Some(self.world.body(id)?.velocity.value - self.world.body(self.main)?.velocity.value)
    }

    /// The target's override this frame: where `shown` puts its world body (the centre: it is the main body while it
    /// lives), turned, sized and as heavy as that body; gone once it is, left at its orbit's place (the anchor), so a
    /// camera following it does not jump with the hand-over.
    pub fn target_override(&mut self, shown: &Shown) -> BodyOverride {
        let (shape, catalog_radius_m, last_turn, target) = (self.shape, self.catalog_radius_m, self.last_turn, self.target_body);
        match target.and_then(|id| self.world().body(id)) {
            Some(b) => BodyOverride {
                pos: shown.to_se(b.position.value),
                orient: frames::to_se_turn(b.rotation.value),
                radius_m: b.radius.value,
                shape,
                mass_kg: b.mass.value,
                gone: false,
                star: None,
            },
            None => {
                let pos = shown.centre.offset_m(-self.offset_m);
                BodyOverride { pos, orient: last_turn, radius_m: catalog_radius_m, shape, mass_kg: 0.0, gone: true, star: None }
            }
        }
    }

    /// One frame: the clock says what to give the world (`clock.rs`), the world steps, then the bookkeeping. Returns the
    /// frame's output and, when the collision must end now, why: a body turned non-finite (checked before anything is
    /// read from the world), or nothing is left to do.
    pub(super) fn run_frame(&mut self, g: &GameFrame, budget: SubstepBudget<'_>) -> (FrameOutput, Option<End>) {
        let limit = if g.frozen { None } else { self.arrival_limit() };
        let ask = self.clock.ask(g.jd, g.rate, g.frozen, g.dt, limit);
        self.note_guard(ask.guarded);
        let tick_count = g.wall_ms.unwrap_or_else(|| (self.stats.frames as i32).wrapping_mul(tune::FIXED_TICKS_PER_FRAME));
        let input =
            FrameInput { delta_time: ask.delta_time, smooth_delta_time: ask.smooth_delta_time, speed: ask.speed, budget, fps: g.fps, tick_count };
        let out = self.world().step_frame(input);
        self.clock.ran(out.advance_time);
        self.stats.frames += 1;
        self.stats.asked_s += self.world().config().desired_delta;
        let broken = self.world().bodies().find(|(_, b)| !finite(b)).map(|x| x.0);
        if let Some(id) = broken {
            let line = format!(
                "throw: {}'s collision ends: body {id:?} turned non-finite in its frame {} (its last throw: {}); {} is back on its catalog orbit",
                self.name, self.stats.frames, self.last_throw, self.name
            );
            return (out, Some(End::Broken(line)));
        }
        self.after_frame(g.real_dt);
        (out, self.finished().then_some(End::Done))
    }

    /// One log line when the arrival guard begins holding the clock back and one when it lets go (with the lag it
    /// leaves, which the next frames make up).
    fn note_guard(&mut self, guarded: bool) {
        let frame = self.stats.frames;
        match (self.guard_since, guarded) {
            (None, true) => {
                self.guard_since = Some(frame);
                info!("throw: {}'s collision, frame {frame}: the arrival guard holds its clock back (a body closes in)", self.name);
            }
            (Some(since), false) => {
                self.guard_since = None;
                info!(
                    "throw: {}'s collision, frame {frame}: the arrival guard lets go after {} frames, its world {:.1} s behind the game",
                    self.name,
                    frame - since,
                    self.clock.lag_s()
                );
            }
            _ => {}
        }
    }

    /// The bookkeeping after a frame of `real_dt` real seconds: the speed it ran at, births and deaths, contacts with
    /// the target, the target gone, the main body handed on to what swallowed it, bodies gone for good removed.
    fn after_frame(&mut self, real_dt: f32) {
        let advance = self.world().state().advance_time;
        if real_dt > 0.0 {
            self.stats.real_speed += (advance / real_dt as f64 - self.stats.real_speed) * tune::SPEED_SMOOTHING;
        }
        let (main, target, frame) = (self.main, self.target_body, self.stats.frames);
        let is_target = |id: BodyId| target == Some(id);
        let (mut births, mut deaths, mut touched, mut heir) = (0, 0, false, None);
        let Collision { world, thrown, name, shape, .. } = self;
        for e in &world.report().events {
            match *e {
                ReportEvent::BodyAdded { id } if world.body(id).is_some_and(|b| b.kind == BodyKind::Fragment) => births += 1,
                ReportEvent::BodyRemoved { id, reason } => {
                    deaths += 1;
                    if thrown.iter().any(|t| t.0 == id) {
                        info!("throw: {name}'s collision, frame {frame}: a thrown body ({id:?}) left the world ({reason:?})");
                    }
                }
                ReportEvent::ContactStarted { primary, secondary } => {
                    touched |= is_target(primary) || is_target(secondary);
                    if thrown.iter().any(|t| t.0 == primary || t.0 == secondary) {
                        let on = target.filter(|_| is_target(primary) || is_target(secondary)).and_then(|t| {
                            let other = if t == primary { secondary } else { primary };
                            contact_spot(world.body(t)?, world.body(other)?, *shape)
                        });
                        let on = on.map_or(String::new(), |(lat, lon, d)| {
                            format!(" on {name} at {lat:.4} {lon:.4}, its centre {:.1} km from {name}'s (world time {:.1} s)", d / 1000.0, world.state().elapsed_time)
                        });
                        info!("throw: {name}'s collision, frame {frame}: contact of {primary:?} and {secondary:?}{on}");
                    }
                }
                ReportEvent::Absorbed { primary, secondary, .. } => {
                    touched |= is_target(primary) || is_target(secondary);
                    if secondary == main {
                        let gap = world.body(primary).zip(world.body(main)).map(|(h, m)| h.position.value - m.position.value);
                        heir = Some((primary, gap));
                    }
                }
                _ => {}
            }
        }
        self.stats.births += births;
        self.stats.deaths += deaths;
        self.touched |= touched;
        self.heir = heir.or(self.heir);
        if self.world().body(main).is_none() {
            self.hand_over();
        }
        if let Some(p) = self.main_body().map(|b| b.position.value) {
            self.last_main_m = p;
        }
        if let Some(t) = self.target_body {
            match self.world().body(t).map(|b| b.rotation.value) {
                Some(r) => self.last_turn = frames::to_se_turn(r),
                None => {
                    info!("throw: {} is gone (its collision goes on round {:?})", self.name, self.main);
                    self.target_body = None;
                    self.touched = true;
                }
            }
        }
        let Collision { world, thrown, .. } = self;
        thrown.retain(|t| world.body(t.0).is_some());
        self.remove_far();
    }

    /// The main body left the world: what swallowed it (else the heaviest body left, never a sun) carries on as the main
    /// body, drawn where it was drawn, so nothing jumps: the offset grows by where it was from the old main body when it
    /// swallowed it (or, without that, from the old main body's last place).
    fn hand_over(&mut self) {
        let (heir, last) = (self.heir.take(), self.last_main_m);
        let world = self.world();
        let next = heir.filter(|h| world.body(h.0).is_some()).or_else(|| {
            let heaviest = world.bodies().filter(|(_, b)| !b.is_pending() && !b.is_light_only_sun()).max_by(|a, b| a.1.mass.value.total_cmp(&b.1.mass.value));
            heaviest.map(|x| (x.0, None))
        });
        let Some((n, gap)) = next else { return };
        let p = world.body(n).map_or(last, |b| b.position.value);
        self.offset_m += gap.unwrap_or(p - last);
        self.main = n;
        let (name, frame, off) = (&self.name, self.stats.frames, self.offset_m.length() / 1000.0);
        info!("throw: {name}'s collision, frame {frame}: its main body is now {n:?}, drawn {off:.1} km from the orbit's place");
    }

    /// Thrown bodies and fragments gone for good ([`escapes`]) leave the world (never a sun, however far).
    fn remove_far(&mut self) {
        let (main, target) = (self.main, self.target_body);
        let Collision { world, thrown, stats, name, .. } = self;
        let Some(m) = world.body(main) else { return };
        let (pm, vm, mm, rm, g) = (m.position.value, m.velocity.value, m.mass.value, m.radius.value, world.config().g);
        let far: Vec<BodyId> = world
            .bodies()
            .filter(|(id, b)| {
                *id != main
                    && Some(*id) != target
                    && !b.is_pending()
                    && !b.is_light_only_sun()
                    && b.destroy_entity.is_none()
                    && escapes(b.position.value - pm, b.velocity.value - vm, g * (mm + b.mass.value), rm)
            })
            .map(|x| x.0)
            .collect();
        for id in far {
            if world.remove_body(id, KillReason::Deletion).is_ok() {
                stats.removed_far += 1;
                if let Some(i) = thrown.iter().position(|t| t.0 == id) {
                    thrown.remove(i);
                    info!(
                        "throw: {name}'s collision: a thrown body ({id:?}) missed: unbound, moving away and over {} radii away: removed",
                        tune::FAR_RADII
                    );
                }
            }
        }
    }

    /// Nothing thrown is left, no fragment, and nothing ever touched the target: nothing more can happen (the suns
    /// shining on it are no reason to go on).
    fn finished(&mut self) -> bool {
        if self.touched || !self.thrown.is_empty() {
            return false;
        }
        let Some(t) = self.target_body else { return false };
        self.world().bodies().all(|(id, b)| id == t || b.is_light_only_sun())
    }
}

/// Where `other` meets `target` (whose ellipsoid's shape is `shape`): the latitude and longitude (degrees) under its
/// centre on the target as it is turned now, to compare with the panel's landing spot, and how far apart their centres
/// are (m): US also swallows a body whose predicted closest approach over the next frame lies inside the target (port
/// guide §6.1), so at a high time speed the contact can start well before the body reaches the surface.
fn contact_spot(target: &Body, other: &Body, shape: DVec3) -> Option<(f64, f64, f64)> {
    let local = frames::to_se_turn(target.rotation.value).inverse() * (other.position.value - target.position.value);
    (local.length() > 0.0).then(|| {
        let (lat, lon) = super::aim::lat_lon(local, shape * target.radius.value);
        (lat, lon, local.length())
    })
}

/// Whether every number of a world body the game reads is finite.
fn finite(b: &Body) -> bool {
    b.position.value.is_finite()
        && b.velocity.value.is_finite()
        && b.angular_velocity.value.is_finite()
        && b.rotation.value.is_finite()
        && b.mass.value.is_finite()
        && b.radius.value.is_finite()
        && b.temperature.is_none_or(|t| t.surface.is_finite())
}

/// Whether a body at `r` from the main body (of radius `main_radius_m`), moving at `v` relative to it, is gone for good:
/// unbound from it (`gm`: G times both masses), moving away from it, and more than [`tune::FAR_RADII`] of its radii away.
pub fn escapes(r: DVec3, v: DVec3, gm: f64, main_radius_m: f64) -> bool {
    let d = r.length();
    d > tune::FAR_RADII * main_radius_m && r.dot(v) > 0.0 && 0.5 * v.length_squared() > gm / d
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

    /// The bodies of `target`'s collision besides its main body, relative to the main body, with their radii
    /// ([`Collision::others_round`]); none when it is in no collision.
    pub fn others_round(&self, target: ObjectRef) -> Vec<(DVec3, f64)> {
        self.get(target).map_or_else(Vec::new, Collision::others_round)
    }

    /// The velocity of the body `id` of `target`'s collision relative to its main body (m/s).
    pub fn relative_velocity(&self, target: ObjectRef, id: BodyId) -> Option<DVec3> {
        self.get(target)?.relative_velocity(id)
    }

    /// Throws `t` at `target`, whose catalog place this frame is `anchor`: into its collision if it has one, else into a
    /// new one made from `spec` (refused for a fifth target). Refused, with the reason, when a number is out of range
    /// ([`check_throw`]) or the body would start touching or inside the main body. Nothing changes when refused. `speed`
    /// is the time speed a new world starts with.
    pub fn throw(&mut self, target: ObjectRef, spec: Option<&TargetSpec>, t: &Throw, speed: f64, anchor: UPos) -> Result<String, String> {
        let what = mix_name(t.mix);
        let words = format!("a {what} of {} km at {} km/s", t.radius_m / 500.0, t.velocity_ms.length() / 1000.0);
        if let Some(c) = self.collisions.iter_mut().find(|c| c.target == target) {
            let name = c.name.clone();
            let shown = c.shown(anchor);
            let (vel, radius) = match c.main_body() {
                Some(m) => (m.velocity.value, m.radius.value),
                None => return Err(format!("{name}'s collision has no body left: reset it first")),
            };
            let at = shown.to_world(t.place);
            ready(t, at - shown.main_m, radius, &c.others_round(), &name)?;
            let id = c.add(t, at, vel + t.velocity_ms)?;
            c.last_throw = words;
            return Ok(format!("a {what} ({id:?}) joins the collision at {name}"));
        }
        if self.collisions.len() >= tune::MAX_COLLISIONS {
            return Err(tune::FIFTH_REFUSED.to_string());
        }
        let spec = spec.ok_or_else(|| "the target is in no collision and was not given".to_string())?;
        let at = Shown { centre: anchor, main_m: DVec3::ZERO }.to_world(t.place);
        ready(t, at, spec.radius_m, &[], &spec.name)?;
        let mut c = Collision::start(spec, self.quirks, speed)?;
        let id = c.add(t, at, t.velocity_ms)?;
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
        Ok(format!("a {what} ({id:?}) starts a collision at {}", spec.name))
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

/// A throw's numbers in range ([`check_throw`]) and its start (`rel`, from the main body's centre) clear of the main
/// body (of `radius` m) and of the collision's other bodies (`others`, from the main body's centre, with their radii):
/// else refused, with how far to back away. So nothing is ever started touching or inside anything.
fn ready(t: &Throw, rel: DVec3, radius: f64, others: &[(DVec3, f64)], name: &str) -> Result<(), String> {
    check_throw(t.radius_m, rel, t.velocity_ms)?;
    let what = mix_name(t.mix);
    let gap = rel.length() - t.radius_m - radius;
    if !(gap > 0.0) {
        return Err(format!("the {what} would start touching or inside {name}: back away {:.0} km", -gap / 1000.0 + 1.0));
    }
    let worst = others.iter().map(|(c, r)| (rel - *c).length() - t.radius_m - r).fold(f64::INFINITY, f64::min);
    if !(worst > 0.0) {
        return Err(format!("the {what} would start touching or inside another body of {name}'s collision: back away {:.0} km", -worst / 1000.0 + 1.0));
    }
    Ok(())
}

pub fn mix_name(mix: RockMix) -> &'static str {
    match mix {
        RockMix::Rock => "rock",
        RockMix::Iron => "iron",
        RockMix::Ice => "ice",
    }
}

mod suns;

#[cfg(test)]
mod tests;
