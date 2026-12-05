//! `ThrowWorlds`: up to four collisions, each one `se_core::usim::UsWorld` run round its target (architecture-throw.md
//! B3). Starting one, adding a thrown body to it, ending it, and what a collision knows about its bodies after a frame:
//! which world body stands for the catalog body, which is its main body, what was thrown, what is a fragment. The bridge
//! (`bridge.rs`) steps the worlds and writes what the game reads; the conversions are `frames.rs`.
//!
//! A world's coordinates are metres from its anchor, the target's place on its catalog orbit this frame; the target
//! starts at the origin at rest. A throw's place and velocity are given relative to the collision's main body (the
//! target, or what swallowed it).

use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use se_core::catalog::{Catalog, ObjectRef};
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;
use se_core::usim::{self, Body, BodyId, BodyKind, CreationRandom, FrameOutput, KillReason, Quirks, ReportEvent, RockMix, Settings, UsWorld};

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
    let light = climate::star_light_from(eph, cat, obj, jd, &climate::system_stars_in(cat, &walk));
    let view = display::catalog_view_from(eph, cat, i, jd, &display::view_stars(cat, walk));
    let completion = cat.climate.as_ref().and_then(|t| climate::complete(t, &climate::catalog_body_in(cat, i, &light)?));
    let t = display::catalog_model(cat, i, &light, completion.as_ref()).panel(&view).average;
    (t.is_finite() && t > 0.0).then_some(t)
}

/// A body to throw: its place and velocity relative to the collision's main body (m, m/s, SE's axes).
#[derive(Clone, Copy, Debug)]
pub struct Throw {
    pub mix: RockMix,
    pub radius_m: f64,
    pub place_m: DVec3,
    pub velocity_ms: DVec3,
    pub surface_temperature_k: f32,
}

/// What a collision has done so far (`throw state`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub frames: u64,
    /// Sim seconds the game asked of the world (US's `DesiredDelta`, summed) and the world really covered.
    pub asked_s: f64,
    pub ran_s: f64,
    /// How far the world's clock is behind the game's (s): what was asked and not covered.
    pub lag_s: f64,
    /// The speed it really runs at (sim s per real s, smoothed).
    pub real_speed: f64,
    /// Fragments that joined the world, and bodies that left it (fragments, merged bodies, the removed misses).
    pub births: u64,
    pub deaths: u64,
    /// Thrown bodies removed as unbound and over [`tune::FAR_RADII`] away.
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
    /// Who swallowed the main body this frame (it leaves the world at the start of the next).
    heir: Option<BodyId>,
    thrown: Vec<(BodyId, RockMix)>,
    /// The bodies of the collision's first frame (the trace's `initial` column).
    initial: Vec<BodyId>,
    pub quirks: QuirkSet,
    pub stats: Stats,
    record: RecordId,
    catalog_radius_m: f64,
    shape: DVec3,
    /// The target's last turn, kept for its override once it is gone.
    last_turn: DQuat,
}

impl Collision {
    /// A new world holding `spec`'s target at the origin, at rest, turned and spinning as the catalog has it.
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
            thrown: Vec::new(),
            initial: vec![id],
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

    /// The target's override this frame, its world place put on `anchor`: where it is, turned, sized and as heavy as
    /// its world body; gone once that is.
    pub fn target_override(&mut self, anchor: UPos) -> BodyOverride {
        let (shape, catalog_radius_m, last_turn, target) = (self.shape, self.catalog_radius_m, self.last_turn, self.target_body);
        match target.and_then(|id| self.world().body(id)) {
            Some(b) => BodyOverride {
                pos: frames::to_se_place(anchor, b.position.value),
                orient: frames::to_se_turn(b.rotation.value),
                radius_m: b.radius.value,
                shape,
                mass_kg: b.mass.value,
                gone: false,
                star: None,
            },
            None => BodyOverride { pos: anchor, orient: last_turn, radius_m: catalog_radius_m, shape, mass_kg: 0.0, gone: true, star: None },
        }
    }

    /// The bookkeeping after a frame of `real_dt` real seconds: the clock's lag and speed, births and deaths, the
    /// target gone, the main body handed on to what swallowed it, misses removed.
    pub(super) fn after_frame(&mut self, out: FrameOutput, real_dt: f32) {
        let asked = self.world().config().desired_delta;
        let s = &mut self.stats;
        s.frames += 1;
        s.asked_s += asked;
        s.ran_s += out.advance_time;
        s.lag_s += asked - out.advance_time;
        if real_dt > 0.0 {
            s.real_speed += (out.advance_time / real_dt as f64 - s.real_speed) * tune::SPEED_SMOOTHING;
        }
        let (main, frame) = (self.main, self.stats.frames);
        let (mut births, mut deaths, mut heir) = (0, 0, None);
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
                ReportEvent::ContactStarted { primary, secondary } if thrown.iter().any(|t| t.0 == primary || t.0 == secondary) => {
                    info!("throw: {name}'s collision, frame {frame}: contact of {primary:?} and {secondary:?}");
                }
                ReportEvent::Absorbed { primary, secondary, .. } if secondary == main => heir = Some(primary),
                _ => {}
            }
        }
        self.stats.births += births;
        self.stats.deaths += deaths;
        self.heir = heir.or(self.heir);
        if self.world().body(main).is_none() {
            let heir = self.heir.take();
            let world = self.world();
            let next = heir.filter(|h| world.body(*h).is_some()).or_else(|| {
                world.bodies().filter(|(_, b)| !b.is_pending()).max_by(|a, b| a.1.mass.value.total_cmp(&b.1.mass.value)).map(|x| x.0)
            });
            if let Some(n) = next {
                info!("throw: {}'s collision: its main body is now {n:?}", self.name);
                self.main = n;
            }
        }
        if let Some(t) = self.target_body {
            match self.world().body(t).map(|b| b.rotation.value) {
                Some(r) => self.last_turn = frames::to_se_turn(r),
                None => {
                    info!("throw: {} is gone (its collision goes on round {:?})", self.name, self.main);
                    self.target_body = None;
                }
            }
        }
        let Collision { world, thrown, .. } = self;
        let world = world.get_mut().unwrap_or_else(PoisonError::into_inner);
        thrown.retain(|t| world.body(t.0).is_some());
        self.remove_far();
    }

    /// Thrown bodies that are unbound from the main body and over [`tune::FAR_RADII`] of its radii away leave the world.
    fn remove_far(&mut self) {
        let main = self.main;
        let Collision { world, thrown, stats, name, .. } = self;
        let world = world.get_mut().unwrap_or_else(PoisonError::into_inner);
        let Some(m) = world.body(main) else { return };
        let (pm, vm, mm, rm, g) = (m.position.value, m.velocity.value, m.mass.value, m.radius.value, world.config().g);
        let far: Vec<BodyId> = thrown
            .iter()
            .map(|t| t.0)
            .filter(|&id| id != main)
            .filter(|&id| {
                world.body(id).is_some_and(|b| {
                    let r = (b.position.value - pm).length();
                    let v = b.velocity.value - vm;
                    !b.is_pending() && b.destroy_entity.is_none() && r > tune::FAR_RADII * rm && 0.5 * v.length_squared() > g * (mm + b.mass.value) / r
                })
            })
            .collect();
        for id in far {
            if world.remove_body(id, KillReason::Deletion).is_ok() {
                stats.removed_far += 1;
                thrown.retain(|t| t.0 != id);
                info!("throw: {name}'s collision: a thrown body ({id:?}) missed and is unbound over {} radii away: removed", tune::FAR_RADII);
            }
        }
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

    /// Throws `t` at `target`: into its collision if it has one, else into a new one made from `spec` (refused for a
    /// fifth target). Refused, with the reason, when the body would start touching or inside the main body. Nothing
    /// changes when refused. `speed` is the time speed a new world starts with.
    pub fn throw(&mut self, target: ObjectRef, spec: Option<&TargetSpec>, t: &Throw, speed: f64) -> Result<String, String> {
        let what = mix_name(t.mix);
        let rock = usim::rock(t.radius_m, t.mix, true, Some(t.surface_temperature_k)).map_err(|e| format!("the {what} cannot be made: {e}"))?;
        if let Some(c) = self.collisions.iter_mut().find(|c| c.target == target) {
            let name = c.name.clone();
            let (pos, vel, radius) = match c.main_body() {
                Some(m) => (m.position.value, m.velocity.value, m.radius.value),
                None => return Err(format!("{name}'s collision has no body left: reset it first")),
            };
            clear_of(t, radius, &name)?;
            let id = c.add(rock, t.mix, pos + t.place_m, vel + t.velocity_ms)?;
            return Ok(format!("a {what} ({id:?}) joins the collision at {name}"));
        }
        if self.collisions.len() >= tune::MAX_COLLISIONS {
            return Err(tune::FIFTH_REFUSED.to_string());
        }
        let spec = spec.ok_or_else(|| "the target is in no collision and was not given".to_string())?;
        clear_of(t, spec.radius_m, &spec.name)?;
        let mut c = Collision::start(spec, self.quirks, speed)?;
        let id = c.add(rock, t.mix, t.place_m, t.velocity_ms)?;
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

/// A throw that would start touching or inside the main body (of `radius` m) is refused with how far to back away.
fn clear_of(t: &Throw, radius: f64, name: &str) -> Result<(), String> {
    let gap = t.place_m.length() - t.radius_m - radius;
    if !(gap > 0.0) {
        return Err(format!("the {} would start touching or inside {name}: back away {:.0} km", mix_name(t.mix), -gap / 1000.0 + 1.0));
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

#[cfg(test)]
mod tests {
    use super::*;
    use se_core::usim::{FrameInput, SubstepBudget};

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
        }
    }

    fn rock_at(place: DVec3, velocity: DVec3) -> Throw {
        Throw { mix: RockMix::Rock, radius_m: 50_000.0, place_m: place, velocity_ms: velocity, surface_temperature_k: 280.0 }
    }

    fn step(w: &mut ThrowWorlds) {
        for c in w.iter_mut() {
            let out = c.world().step_frame(FrameInput {
                delta_time: 1.0 / 60.0,
                smooth_delta_time: 1.0 / 60.0,
                speed: 600.0,
                budget: SubstepBudget::Unbudgeted,
                fps: 60.0,
                tick_count: 0,
            });
            c.after_frame(out, 1.0 / 60.0);
        }
    }

    #[test]
    fn start_join_and_the_anchor() {
        let mut w = ThrowWorlds::default();
        let earth = spec(3, "Earth", 5.972e24, 6.371e6);
        let far = DVec3::new(-2.0e7, 0.0, 0.0);
        w.throw(earth.obj, Some(&earth), &rock_at(far, DVec3::new(8000.0, 0.0, 0.0)), 600.0).unwrap();
        assert_eq!(w.len(), 1);
        step(&mut w);
        let c = &mut w.collisions[0];
        // The target starts at the world's origin, at rest, turned and spinning as the catalog has it.
        let t = c.main_body().unwrap();
        assert!(t.position.value.length() < 1.0 && t.velocity.value.length() < 1e-3, "{:?}", t.position.value);
        assert!(frames::turn_angle(frames::to_se_turn(t.rotation.value), earth.orient) < 1e-5);
        // Its override is the anchor plus its world metres.
        let anchor = UPos::from_meters(DVec3::new(1.496e11, 2.0e9, -3.0e8));
        let o = c.target_override(anchor);
        let p = c.main_body().unwrap().position.value;
        assert_eq!(o.pos, frames::to_se_place(anchor, p));
        assert!(o.pos.delta_m(anchor).length() < 1.0 && !o.gone);
        assert!((o.radius_m / earth.radius_m - 1.0).abs() < 1e-9, "{}", o.radius_m);
        // The thrown body is where it was put, relative to the target, and is drawn as thrown.
        let others: Vec<_> = c.others().map(|(_, b, k)| (b.position.value, k)).collect();
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].1, Kind::Thrown);
        assert!((others[0].0 - far).length() < 1.0e5, "{}", others[0].0);
        // A second throw at the same target joins its collision.
        let msg = w.throw(earth.obj, None, &rock_at(DVec3::new(0.0, 3.0e7, 0.0), DVec3::ZERO), 600.0).unwrap();
        assert!(msg.contains("joins"), "{msg}");
        assert_eq!(w.len(), 1);
        step(&mut w);
        assert_eq!(w.collisions[0].counts(), [2, 0, 0]);
    }

    #[test]
    fn refusals_change_nothing() {
        let mut w = ThrowWorlds::default();
        let away = DVec3::new(0.0, 0.0, 5.0e7);
        for i in 0..4 {
            let s = spec(i, &format!("Planet {i}"), 6.0e23 * (i + 1) as f64, 3.0e6 + 1.0e5 * i as f64);
            w.throw(s.obj, Some(&s), &rock_at(away, DVec3::ZERO), 600.0).unwrap();
        }
        let fifth = spec(9, "Fifth", 1.0e24, 4.0e6);
        assert_eq!(w.throw(fifth.obj, Some(&fifth), &rock_at(away, DVec3::ZERO), 600.0), Err(tune::FIFTH_REFUSED.to_string()));
        assert_eq!(w.len(), 4);
        // Touching or inside the target: refused, and no collision is started for it.
        let mut w = ThrowWorlds::default();
        let s = spec(1, "Planet", 6.0e23, 3.0e6);
        let e = w.throw(s.obj, Some(&s), &rock_at(DVec3::new(3.02e6, 0.0, 0.0), DVec3::ZERO), 600.0).unwrap_err();
        assert!(e.contains("touching") && e.contains("back away 31 km"), "{e}");
        assert!(w.is_empty());
    }

    #[test]
    fn reset_restores() {
        let mut w = ThrowWorlds::default();
        let mut overrides = BodyOverrides::default();
        let (a, b) = (spec(1, "Mars", 6.42e23, 3.39e6), spec(2, "Venus", 4.87e24, 6.05e6));
        for s in [&a, &b] {
            w.throw(s.obj, Some(s), &rock_at(DVec3::new(0.0, 4.0e7, 0.0), DVec3::ZERO), 600.0).unwrap();
        }
        step(&mut w);
        for c in w.iter_mut() {
            let o = c.target_override(UPos::ZERO);
            overrides.set(c.target, o);
        }
        assert_eq!(w.reset(Some(a.obj), &mut overrides), vec!["Mars".to_string()]);
        assert!(overrides.get(a.obj).is_none() && overrides.get(b.obj).is_some());
        assert!(!w.contains(a.obj) && w.contains(b.obj));
        assert_eq!(w.reset(None, &mut overrides), vec!["Venus".to_string()]);
        assert!(overrides.is_empty() && w.is_empty());
    }
}
