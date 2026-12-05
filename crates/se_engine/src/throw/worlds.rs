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

use std::sync::{Mutex, PoisonError};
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

use super::clock::WorldClock;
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
    /// In a `Mutex` only because a `UsWorld` is `Send` but not `Sync` (its command buffers hold `Send` closures) and a
    /// resource must be both; it is only ever reached through `&mut` ([`Self::world`]), so it is never locked.
    world: Mutex<UsWorld>,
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
            world: Mutex::new(world),
            target_body: Some(id),
            main: id,
            heir: None,
            last_main_m: DVec3::ZERO,
            offset_m: DVec3::ZERO,
            thrown: Vec::new(),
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
        })
    }

    pub fn world(&mut self) -> &mut UsWorld {
        self.world.get_mut().unwrap_or_else(PoisonError::into_inner)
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

    /// Whether `id` was in the collision's first frame (the trace's `initial` column).
    pub fn is_initial(&self, id: BodyId) -> bool {
        self.initial.contains(&id)
    }

    /// What `id` is, in words: the target's name, the thrown body's mix, or `fragment` (the trace's `name` column).
    pub fn label(&self, id: BodyId) -> String {
        if self.target_body == Some(id) {
            return self.name.clone();
        }
        self.thrown.iter().find(|t| t.0 == id).map_or_else(|| "fragment".to_string(), |t| mix_name(t.1).to_string())
    }

    /// Adds a made body at a world place and velocity (US's add path: it joins at the next frame).
    fn add(&mut self, mut body: Body, mix: RockMix, place: DVec3, velocity: DVec3) -> Result<BodyId, String> {
        body.position.value = place;
        body.velocity.value = velocity;
        let first_frame = self.stats.frames == 0;
        let id = self.world().add_body(body).map_err(|e| format!("the thrown body was refused: {e}"))?;
        self.thrown.push((id, mix));
        if first_frame {
            self.initial.push(id);
        }
        Ok(id)
    }

    /// Every body of the world but the target's, with what it is (bodies still waiting to join are left out).
    pub fn others(&mut self) -> impl Iterator<Item = (BodyId, &Body, Kind)> {
        let Collision { world, thrown, target_body, .. } = self;
        let (thrown, target_body) = (&*thrown, *target_body);
        let world = &*world.get_mut().unwrap_or_else(PoisonError::into_inner);
        world.bodies().filter(move |(id, b)| Some(*id) != target_body && !b.is_pending()).map(move |(id, b)| {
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
        let ask = self.clock.ask(g.jd, g.rate, g.frozen, g.dt);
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
        let Collision { world, thrown, name, .. } = self;
        let world = world.get_mut().unwrap_or_else(PoisonError::into_inner);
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
                        info!("throw: {name}'s collision, frame {frame}: contact of {primary:?} and {secondary:?}");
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
        let world = world.get_mut().unwrap_or_else(PoisonError::into_inner);
        thrown.retain(|t| world.body(t.0).is_some());
        self.remove_far();
    }

    /// The main body left the world: what swallowed it (else the heaviest body left) carries on as the main body, drawn
    /// where it was drawn, so nothing jumps: the offset grows by where it was from the old main body when it swallowed
    /// it (or, without that, from the old main body's last place).
    fn hand_over(&mut self) {
        let (heir, last) = (self.heir.take(), self.last_main_m);
        let world = self.world();
        let next = heir.filter(|h| world.body(h.0).is_some()).or_else(|| {
            let heaviest = world.bodies().filter(|(_, b)| !b.is_pending()).max_by(|a, b| a.1.mass.value.total_cmp(&b.1.mass.value));
            heaviest.map(|x| (x.0, None))
        });
        let Some((n, gap)) = next else { return };
        let p = world.body(n).map_or(last, |b| b.position.value);
        self.offset_m += gap.unwrap_or(p - last);
        self.main = n;
        let (name, frame, off) = (&self.name, self.stats.frames, self.offset_m.length() / 1000.0);
        info!("throw: {name}'s collision, frame {frame}: its main body is now {n:?}, drawn {off:.1} km from the orbit's place");
    }

    /// Thrown bodies and fragments gone for good ([`escapes`]) leave the world.
    fn remove_far(&mut self) {
        let (main, target) = (self.main, self.target_body);
        let Collision { world, thrown, stats, name, .. } = self;
        let world = world.get_mut().unwrap_or_else(PoisonError::into_inner);
        let Some(m) = world.body(main) else { return };
        let (pm, vm, mm, rm, g) = (m.position.value, m.velocity.value, m.mass.value, m.radius.value, world.config().g);
        let far: Vec<BodyId> = world
            .bodies()
            .filter(|(id, b)| {
                *id != main
                    && Some(*id) != target
                    && !b.is_pending()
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

    /// Nothing thrown is left, no fragment, and nothing ever touched the target: nothing more can happen.
    fn finished(&mut self) -> bool {
        if self.touched || !self.thrown.is_empty() {
            return false;
        }
        let Some(t) = self.target_body else { return false };
        self.world().bodies().all(|(id, _)| id == t)
    }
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
}

impl Default for ThrowWorlds {
    fn default() -> Self {
        Self { collisions: Vec::new(), quirks: QuirkSet::default(), origin: Instant::now() }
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
        self.collisions.iter().any(|c| c.target == target)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Collision> {
        self.collisions.iter_mut()
    }

    /// What a throw at `target` aims at when it is in a collision (its main body as drawn now, `anchor` being the
    /// target's catalog place); `None` when it is in none.
    pub fn aim(&mut self, target: ObjectRef, anchor: UPos) -> Option<Aim> {
        self.collisions.iter_mut().find(|c| c.target == target)?.aim(anchor)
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
            ready(t, at - shown.main_m, radius, &name)?;
            let id = c.add(make_rock(t)?, t.mix, at, vel + t.velocity_ms)?;
            c.last_throw = words;
            return Ok(format!("a {what} ({id:?}) joins the collision at {name}"));
        }
        if self.collisions.len() >= tune::MAX_COLLISIONS {
            return Err(tune::FIFTH_REFUSED.to_string());
        }
        let spec = spec.ok_or_else(|| "the target is in no collision and was not given".to_string())?;
        let at = Shown { centre: anchor, main_m: DVec3::ZERO }.to_world(t.place);
        ready(t, at, spec.radius_m, &spec.name)?;
        let rock = make_rock(t)?;
        let mut c = Collision::start(spec, self.quirks, speed)?;
        let id = c.add(rock, t.mix, at, t.velocity_ms)?;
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
/// body (of `radius` m): else refused, with how far to back away.
fn ready(t: &Throw, rel: DVec3, radius: f64, name: &str) -> Result<(), String> {
    check_throw(t.radius_m, rel, t.velocity_ms)?;
    let gap = rel.length() - t.radius_m - radius;
    if !(gap > 0.0) {
        return Err(format!("the {} would start touching or inside {name}: back away {:.0} km", mix_name(t.mix), -gap / 1000.0 + 1.0));
    }
    Ok(())
}

fn make_rock(t: &Throw) -> Result<Body, String> {
    usim::rock(t.radius_m, t.mix, true, Some(t.surface_temperature_k)).map_err(|e| format!("the {} cannot be made: {e}", mix_name(t.mix)))
}

pub fn mix_name(mix: RockMix) -> &'static str {
    match mix {
        RockMix::Rock => "rock",
        RockMix::Iron => "iron",
        RockMix::Ice => "ice",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JD0: f64 = 2_461_000.5;

    fn spec(i: u32, name: &str, mass: f64, radius: f64) -> TargetSpec {
        TargetSpec {
            obj: ObjectRef::Body(i),
            name: name.to_string(),
            mass_kg: mass,
            radius_m: radius,
            shape: DVec3::ONE,
            orient: DQuat::from_rotation_x(0.4),
            spin: DVec3::new(0.0, 7.29e-5, 0.0),
            surface_temperature_k: 288.0,
            record: RecordId { name: name.to_string(), radius_km: radius / 1000.0, mass_kg: mass },
            jd: JD0,
        }
    }

    /// A rock of 50 km radius at `place` from the main body's centre while that is drawn at the origin.
    fn rock_at(place: DVec3, velocity: DVec3) -> Throw {
        Throw { mix: RockMix::Rock, radius_m: 50_000.0, place: UPos::from_meters(place), velocity_ms: velocity, surface_temperature_k: 280.0 }
    }

    /// The game's clock in the tests: 600 s/s at 60 frames a second, in fixed-frame timing.
    struct Game {
        jd: f64,
    }

    impl Game {
        fn new() -> Game {
            Game { jd: JD0 }
        }

        /// Every collision runs one frame; returns the ends.
        fn frame(&mut self, w: &mut ThrowWorlds) -> Vec<(ObjectRef, End)> {
            self.jd += 10.0 / 86_400.0;
            let g = GameFrame { jd: self.jd, rate: 600.0, frozen: false, dt: 1.0 / 60.0, real_dt: 1.0 / 60.0, fps: 60.0, wall_ms: None };
            w.iter_mut().filter_map(|c| c.run_frame(&g, SubstepBudget::Unbudgeted).1.map(|e| (c.target, e))).collect()
        }
    }

    #[test]
    fn start_join_and_the_anchor() {
        let mut w = ThrowWorlds::default();
        let earth = spec(3, "Earth", 5.972e24, 6.371e6);
        let far = DVec3::new(-2.0e7, 0.0, 0.0);
        w.throw(earth.obj, Some(&earth), &rock_at(far, DVec3::new(8000.0, 0.0, 0.0)), 600.0, UPos::ZERO).unwrap();
        assert_eq!(w.len(), 1);
        let mut game = Game::new();
        assert!(game.frame(&mut w).is_empty());
        let c = &mut w.collisions[0];
        // The target starts at the world's origin, at rest, turned and spinning as the catalog has it.
        let t = c.main_body().unwrap();
        assert!(t.position.value.length() < 1.0 && t.velocity.value.length() < 1e-3, "{:?}", t.position.value);
        assert!(frames::turn_angle(frames::to_se_turn(t.rotation.value), earth.orient) < 1e-5);
        // Its override is exactly the anchor: the collision is shown in its frame.
        let anchor = UPos::from_meters(DVec3::new(1.496e11, 2.0e9, -3.0e8));
        let shown = c.shown(anchor);
        let o = c.target_override(&shown);
        assert_eq!(o.pos, anchor);
        assert!(!o.gone && (o.radius_m / earth.radius_m - 1.0).abs() < 1e-9, "{}", o.radius_m);
        // The thrown body is where it was put, relative to the target, and is drawn as thrown.
        let others: Vec<_> = c.others().map(|(_, b, k)| (b.position.value, k)).collect();
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].1, Kind::Thrown);
        assert!((others[0].0 - far).length() < 1.0e5, "{}", others[0].0);
        // A second throw at the same target joins its collision.
        let msg = w.throw(earth.obj, None, &rock_at(DVec3::new(0.0, 3.0e7, 0.0), DVec3::ZERO), 600.0, UPos::ZERO).unwrap();
        assert!(msg.contains("joins"), "{msg}");
        assert_eq!(w.len(), 1);
        game.frame(&mut w);
        assert_eq!(w.collisions[0].counts(), [2, 0, 0]);
    }

    #[test]
    fn refusals_change_nothing() {
        let mut w = ThrowWorlds::default();
        let away = DVec3::new(0.0, 0.0, 5.0e7);
        for i in 0..4 {
            let s = spec(i, &format!("Planet {i}"), 6.0e23 * (i + 1) as f64, 3.0e6 + 1.0e5 * i as f64);
            w.throw(s.obj, Some(&s), &rock_at(away, DVec3::ZERO), 600.0, UPos::ZERO).unwrap();
        }
        let fifth = spec(9, "Fifth", 1.0e24, 4.0e6);
        assert_eq!(w.throw(fifth.obj, Some(&fifth), &rock_at(away, DVec3::ZERO), 600.0, UPos::ZERO), Err(tune::FIFTH_REFUSED.to_string()));
        assert_eq!(w.len(), 4);
        // Touching or inside the target: refused, and no collision is started for it.
        let mut w = ThrowWorlds::default();
        let s = spec(1, "Planet", 6.0e23, 3.0e6);
        let e = w.throw(s.obj, Some(&s), &rock_at(DVec3::new(3.02e6, 0.0, 0.0), DVec3::ZERO), 600.0, UPos::ZERO).unwrap_err();
        assert!(e.contains("touching") && e.contains("back away 31 km"), "{e}");
        // Out of range: the reviewer's place of 1e308 m with a rock at the speed of light, and the rest.
        let c = tune::MAX_SPEED_MS;
        let mut bad = rock_at(DVec3::new(1.0e14, 0.0, 0.0), DVec3::ZERO);
        assert!(w.throw(s.obj, Some(&s), &bad, 600.0, UPos::ZERO).unwrap_err().contains("within"));
        bad = rock_at(away, DVec3::new(c * 1.0001, 0.0, 0.0));
        assert!(w.throw(s.obj, Some(&s), &bad, 600.0, UPos::ZERO).unwrap_err().contains("light"));
        assert!(w.is_empty());
        assert!(check_throw(5.0e4, DVec3::new(1.0e308, 0.0, 0.0), DVec3::new(c, 0.0, 0.0)).unwrap_err().contains("within"));
        assert!(check_throw(f64::NAN, away, DVec3::ZERO).unwrap_err().contains("finite"));
        assert!(check_throw(5.0e4, away, DVec3::new(0.0, f64::INFINITY, 0.0)).unwrap_err().contains("finite"));
        assert!(check_throw(0.0, away, DVec3::ZERO).unwrap_err().contains("diameter"));
        assert!(check_throw(5.0e11 * 1.001, away, DVec3::ZERO).unwrap_err().contains("diameter"));
        assert!(check_throw(5.0e4, away, DVec3::splat(1.0e300)).is_err(), "a speed whose square overflows");
        assert_eq!(check_throw(5.0e11, DVec3::new(0.0, 1.0e13, 0.0), DVec3::new(0.0, 0.0, c)), Ok(()));
    }

    #[test]
    fn reset_restores() {
        let mut w = ThrowWorlds::default();
        let mut overrides = BodyOverrides::default();
        let (a, b) = (spec(1, "Mars", 6.42e23, 3.39e6), spec(2, "Venus", 4.87e24, 6.05e6));
        for s in [&a, &b] {
            w.throw(s.obj, Some(s), &rock_at(DVec3::new(0.0, 4.0e7, 0.0), DVec3::ZERO), 600.0, UPos::ZERO).unwrap();
        }
        Game::new().frame(&mut w);
        for c in w.iter_mut() {
            let shown = c.shown(UPos::ZERO);
            let o = c.target_override(&shown);
            overrides.set(c.target, o);
        }
        assert_eq!(w.reset(Some(a.obj), &mut overrides), vec!["Mars".to_string()]);
        assert!(overrides.get(a.obj).is_none() && overrides.get(b.obj).is_some());
        assert!(!w.contains(a.obj) && w.contains(b.obj));
        assert_eq!(w.reset(None, &mut overrides), vec!["Venus".to_string()]);
        assert!(overrides.is_empty() && w.is_empty());
    }

    /// What is gone for good: unbound, moving away, and over 1,000 radii away; all three.
    #[test]
    fn the_removal_rule() {
        let (gm, radius) = (6.674e-11 * 5.972e24, 6.371e6);
        let out = DVec3::new(7.0e9, 0.0, 0.0);
        // Thrown at Earth from 7,000,000 km at 30 km/s: unbound and far, but on its way in.
        assert!(!escapes(out, DVec3::new(-30_000.0, 0.0, 0.0), gm, radius));
        assert!(escapes(out, DVec3::new(30_000.0, 0.0, 0.0), gm, radius));
        // Moving away but bound, or unbound and moving away but within 1,000 radii: kept.
        assert!(!escapes(out, DVec3::new(100.0, 0.0, 0.0), gm, radius));
        assert!(!escapes(out * 0.9, DVec3::new(30_000.0, 0.0, 0.0), gm, radius));
        // Passing by, square to the line: not moving away yet.
        assert!(!escapes(out, DVec3::new(0.0, 30_000.0, 0.0), gm, radius));
    }

    /// A rock aimed at its target from beyond 1,000 radii stays; a miss leaving it is removed, and the collision then
    /// ends by itself.
    #[test]
    fn a_miss_is_removed_and_its_collision_ends() {
        let earth = spec(3, "Earth", 5.972e24, 6.371e6);
        let mut w = ThrowWorlds::default();
        let mut game = Game::new();
        w.throw(earth.obj, Some(&earth), &rock_at(DVec3::new(7.0e9, 0.0, 0.0), DVec3::new(-30_000.0, 0.0, 0.0)), 600.0, UPos::ZERO).unwrap();
        for _ in 0..30 {
            assert!(game.frame(&mut w).is_empty());
        }
        assert_eq!((w.collisions[0].counts(), w.collisions[0].stats.removed_far), ([1, 0, 0], 0));
        let mut w = ThrowWorlds::default();
        w.throw(earth.obj, Some(&earth), &rock_at(DVec3::new(6.5e9, 0.0, 0.0), DVec3::new(30_000.0, 0.0, 0.0)), 600.0, UPos::ZERO).unwrap();
        let mut ends = Vec::new();
        for _ in 0..10 {
            ends.extend(game.frame(&mut w));
            if !ends.is_empty() {
                break;
            }
        }
        assert_eq!(ends, vec![(earth.obj, End::Done)]);
        assert_eq!(w.collisions[0].stats.removed_far, 1);
    }

    /// A body turned non-finite ends its collision with one line naming it and its last throw; the reset that follows
    /// puts the target back.
    #[test]
    fn the_safety_net() {
        let earth = spec(3, "Earth", 5.972e24, 6.371e6);
        let mut w = ThrowWorlds::default();
        let mut game = Game::new();
        w.throw(earth.obj, Some(&earth), &rock_at(DVec3::new(2.0e7, 0.0, 0.0), DVec3::ZERO), 600.0, UPos::ZERO).unwrap();
        game.frame(&mut w);
        let mut overrides = BodyOverrides::default();
        let shown = w.collisions[0].shown(UPos::ZERO);
        overrides.set(earth.obj, w.collisions[0].target_override(&shown));
        w.poison(earth.obj).unwrap();
        let ends: Vec<_> = (0..5).map(|_| game.frame(&mut w)).find(|e| !e.is_empty()).unwrap_or_default();
        let [(obj, End::Broken(line))] = ends.as_slice() else { panic!("{ends:?}") };
        assert!(line.contains("Earth's collision ends") && line.contains("a rock of 100 km at 0 km/s"), "{line}");
        w.reset(Some(*obj), &mut overrides);
        assert!(w.is_empty() && overrides.is_empty());
    }

    /// A rock bigger than the target swallows it: the target stays on its orbit while it lives, whatever its world place,
    /// and the survivor carries on from where it was drawn. A rock thrown at the survivor then starts where it is aimed.
    #[test]
    fn the_main_body_stays_on_its_orbit_through_a_takeover() {
        let moon = spec(4, "Moon", 7.35e22, 1.737e6);
        let mut w = ThrowWorlds::default();
        let mut game = Game::new();
        let big = Throw {
            mix: RockMix::Iron,
            radius_m: 4.0e6,
            place: UPos::from_meters(DVec3::new(6.0e6, 0.0, 0.0)),
            velocity_ms: DVec3::new(-2000.0, 0.0, 0.0),
            surface_temperature_k: 280.0,
        };
        w.throw(moon.obj, Some(&moon), &big, 600.0, UPos::ZERO).unwrap();
        let anchor = UPos::from_meters(DVec3::new(3.8e8, 1.0e7, 0.0));
        let mut drawn: Option<(UPos, BodyId)> = None;
        let mut moved = 0.0f64;
        for frame in 0..3000 {
            assert!(game.frame(&mut w).is_empty());
            let c = &mut w.collisions[0];
            let shown = c.shown(anchor);
            if c.target_alive() {
                // The target is drawn at its orbit's place exactly, however far the impact moved it in its world.
                assert_eq!(c.target_override(&shown).pos, anchor);
                moved = moved.max(shown.main_m.length());
                let heaviest = c.others().max_by(|a, b| a.1.mass.value.total_cmp(&b.1.mass.value)).map(|(id, b, _)| (shown.to_se(b.position.value), id));
                drawn = heaviest;
                continue;
            }
            // The frame after the takeover: the survivor is drawn where it was the frame before, give or take its own
            // motion over a frame.
            let (before, heir) = drawn.expect("a survivor");
            let main = c.main;
            assert_eq!(main, heir, "frame {frame}");
            let v = c.main_body().unwrap().velocity.value.length();
            let jump = shown.centre.delta_m(before).length();
            assert!(jump <= v * 10.0 + 1.0, "frame {frame}: the survivor jumped {jump} m (moving {v} m/s)");
            let gone = c.target_override(&shown);
            assert!(gone.gone && gone.pos == anchor, "a gone target stays at its orbit's place");
            assert!(moved > 0.0);
            // A rock thrown at the survivor starts where it was put.
            let aim = w.aim(moon.obj, anchor).unwrap();
            let at = aim.centre.offset_m(DVec3::new(0.0, 5.0e7, 0.0));
            let t = Throw { place: at, ..rock_at(DVec3::ZERO, DVec3::ZERO) };
            w.throw(moon.obj, None, &t, 600.0, anchor).unwrap();
            game.frame(&mut w);
            let c = &mut w.collisions[0];
            let shown = c.shown(anchor);
            let p = c.others().find(|(id, _, k)| *k == Kind::Thrown && *id != main).map(|(_, b, _)| shown.to_se(b.position.value)).unwrap();
            assert!(p.delta_m(at).length() < 1.0e5, "{} m from where it was put", p.delta_m(at).length());
            return;
        }
        panic!("the Moon was never swallowed");
    }
}
