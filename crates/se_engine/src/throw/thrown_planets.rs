//! Thrown planets (architecture-throw.md B10): a rock the player throws (`Make::Rock`, any mix, any size) is, while it
//! lives, a real body of the active star system, so SE's ground, the camera's floor, Land and Go To, the walker, the hero
//! and ships serve it through what already honours a collision's target. This module alone owns their life: the record
//! made in the frame of the throw ([`made`]: `Catalog::add_runtime_body`, its given place, then `system::spawn_member`),
//! the table from a collision's `BodyId` to its `ObjectRef`, the override and the given place the bridge writes each
//! frame where the rock is ([`Planets::place`]; `se_core` `RuntimePlaces`, which every reader of the ephemeris gets),
//! which of them hold ground ([`allot_grounds`]), and the end ([`Planets::settle`]): once its rock is gone for good
//! (merged, swallowed, broken up, removed far away, or its collision ended) its override says `gone` for
//! [`tune::PLANET_DROP_FRAMES`] frames, then its entity goes as a change of system despawns a member
//! (`system::despawn_member`) and its record is dropped (`Catalog::drop_runtime_body`). Leaving its system drops it at
//! once. Thrown stars, dead stars, black holes and fragments are not planets. A thrown planet is never a target of its
//! own: a throw at it joins its collision ([`throw_target`]).
//!
//! Its rock is drawn (`draw.rs`) and offered to the cursor except while its `SystemBody` draws it: holding ground and
//! that ground able to draw whole ([`Planets::planet_of`]). Only this module decides who holds ground ([`allot_grounds`]):
//! a thrown planet is a candidate only while it is drawn larger than its rock's smallest size
//! (`draw::ROCK_LEAST_PX_RADIUS`, 4 px across), every other one is `Terrain::suspended` (its rock), so the terrain's own
//! "resolved" test never decides for one. So far away it is the rock, as before B10; at the switch the two meet at one
//! size, and no frame shows neither or both (but for a camera jump).

use bevy::ecs::system::SystemParam;
use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use se_core::catalog::{BodyRecord, BodyTag, Catalog, ObjectRef};
use se_core::ephemeris::{Ephemeris, RuntimePlace};
use se_core::rotation::{RotationLock, RotationModel};
use se_core::usim::{BodyId, RockMix};

use super::bridge::TargetRest;
use super::draw::ROCK_LEAST_PX_RADIUS;
use super::frames::{self, Shown};
use super::panel::capitalised;
use super::worlds::{Collision, Make, Throw, ThrowWorlds, rock_noun};
use super::{BodyOverride, BodyOverrides, tune};
use crate::camera::FlyCamera;
use crate::data::SeData;
use crate::system::{ActiveSystem, SystemBody};
use crate::terrain::{self, Terrain};
use crate::universe::SimTime;

/// How many names are tried for one throw when a name is taken by another object of the catalog.
const NAME_TRIES: u32 = 100;

/// The step (s) either side of the date the anchor's velocity is taken over.
const ANCHOR_STEP_S: f64 = 10.0;

/// One thrown planet.
#[derive(Clone, Debug)]
struct Planet {
    /// Its collision (`Collision::serial`) and its rock's id in that collision's world.
    collision: u64,
    id: BodyId,
    obj: ObjectRef,
    name: String,
    /// The root of the system it is a body of.
    root: u32,
    /// Its `SystemBody`'s entity, once spawned.
    entity: Option<Entity>,
    /// Its last override (a gone one repeats it, gone).
    last: Option<BodyOverride>,
    /// Placed this frame: its rock is in its world.
    placed: bool,
    /// How many frames it has been gone.
    gone: Option<u32>,
    /// Whether it holds ground (one of the [`tune::PLANET_GROUNDS`]), and for how many frames it has not been given it
    /// while it still did.
    holding: bool,
    idle: u32,
}

/// Every thrown planet, and how many names were ever given (counted over the run, never given again).
#[derive(Resource, Default)]
pub struct ThrownPlanets {
    planets: Vec<Planet>,
    named: u32,
}

impl ThrownPlanets {
    /// The table after a frame, the active system's root being `root`: a planet not placed this frame is gone, for
    /// [`tune::PLANET_DROP_FRAMES`] frames, then taken out; one never placed, or of a system that is no longer the active
    /// one, is taken out at once. Returns those taken out.
    fn age(&mut self, root: Option<u32>) -> Vec<Planet> {
        let mut out = Vec::new();
        self.planets.retain_mut(|p| {
            let placed = std::mem::take(&mut p.placed);
            let keep = if Some(p.root) != root || (!placed && p.last.is_none()) {
                false
            } else if placed {
                true
            } else {
                let n = p.gone.map_or(1, |n| n + 1);
                if n == 1 {
                    info!("throw: {} is gone (its rock left its world): it leaves the system in {} frames", p.name, tune::PLANET_DROP_FRAMES);
                }
                p.gone = Some(n);
                n <= tune::PLANET_DROP_FRAMES
            };
            if !keep {
                out.push(p.clone());
            }
            keep
        });
        out
    }

    /// The planets that should hold ground, from each candidate's index and size on screen (px; only those larger than
    /// their rocks' smallest size, not gone, with an entity): the [`tune::PLANET_GROUNDS`] largest, one already holding counted
    /// [`tune::PLANET_GROUND_KEEP`] times its size.
    fn grounds(&self, sizes: &[(usize, f64)]) -> Vec<usize> {
        let mut ranked: Vec<(usize, f64)> =
            sizes.iter().map(|&(i, px)| (i, px * if self.planets[i].holding { tune::PLANET_GROUND_KEEP } else { 1.0 })).collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked.into_iter().take(tune::PLANET_GROUNDS).map(|r| r.0).collect()
    }

    /// `throw state`'s lines: each thrown planet, what it stands for, whether it holds ground and whether it is gone.
    pub(super) fn state_lines(&self, cat: &Catalog) -> Vec<String> {
        self.planets
            .iter()
            .map(|p| {
                let gone = p.gone.map_or(String::new(), |n| format!(", gone for {n} frames"));
                let found = cat.find(&p.name) == Some(p.obj);
                format!(
                    "{} ({:?}): the rock {:?} of collision {}, a body of the system{}{}{gone}; found by its name: {found}",
                    p.name,
                    p.obj,
                    p.id,
                    p.collision,
                    if p.entity.is_some() { "" } else { " (not spawned yet)" },
                    if p.holding { ", holds ground" } else { "" }
                )
            })
            .collect()
    }

    /// How many hold ground.
    pub(super) fn holding(&self) -> usize {
        self.planets.iter().filter(|p| p.holding).count()
    }
}

/// What a thrown rock of `mix` and `radius_m` is in its system, as SE's generator names such a world: under
/// [`tune::PLANET_MIN_RADIUS_M`] an asteroid; else a planet of its mix's class: a rock a Selena, an iron ball a Ferria,
/// an ice ball a Glacia (the class an ice world takes in SE's catalogs, which the port's ground draws as ice: SE's
/// "IceWorld" is only a word of its interface, which the port's class readers would take for Terra).
pub fn class_of(mix: RockMix, radius_m: f64) -> (BodyTag, &'static str) {
    if radius_m < tune::PLANET_MIN_RADIUS_M {
        return (BodyTag::Asteroid, "Asteroid");
    }
    let class = match mix {
        RockMix::Rock => "Selena",
        RockMix::Iron => "Ferria",
        RockMix::Ice => "Glacia",
    };
    (BodyTag::Planet, class)
}

/// The name of the `n`th thrown planet of the run, a rock of `mix`: "Rock 1", "Iron ball 2", "Ice ball 3".
pub fn name_of(mix: RockMix, n: u32) -> String {
    format!("{} {n}", capitalised(rock_noun(mix)))
}

/// The catalog record of a thrown rock named `name`, of `mix`, `radius_m` and `mass_kg` at birth, a body of the system
/// whose root is named `parent`: classed by [`class_of`]; no air, sea, clouds or rings (`NoAtmosphere`, `NoOcean`,
/// `NoClouds`, `NoRings`: SE's completion would fill air and sea in on a solid planet the catalog leaves without), no
/// life and no moons; its surface SE's generator's, seeded by its name. No orbit: its place is given
/// (`Catalog::runtime_places`).
pub fn record(name: &str, mix: RockMix, radius_m: f64, mass_kg: f64, parent: &str) -> BodyRecord {
    let block = se_core::sc::parse("NoAtmosphere true\nNoOcean true\nNoClouds true\nNoRings true");
    let (tag, class) = class_of(mix, radius_m);
    BodyRecord {
        tag,
        names: vec![name.to_string()],
        parent: parent.to_string(),
        class: Some(class.to_string()),
        radius_km: radius_m / 1000.0,
        mass_kg,
        oblateness: 0.0,
        color: None,
        albedo: 0.3,
        orbit: None,
        rotation: RotationModel::from_body_block(&block),
        lock: RotationLock::from_body_block(&block),
        source: String::new(),
        block,
    }
}

/// The velocity (m/s, universe axes) of `target`'s place on its catalog orbit at `jd`: the anchor a collision is shown
/// from moves so (its offset after a takeover is fixed).
fn anchor_velocity(eph: &Ephemeris, target: ObjectRef, jd: f64) -> DVec3 {
    let h = ANCHOR_STEP_S / 86_400.0;
    let (a, b) = (jd - h, jd + h);
    eph.position(target, b).delta_m(eph.position(target, a)) / ((b - a) * 86_400.0)
}

/// A body's `terrain::PatchLight::heat`: x its surface temperature now (K, rounded to whole kelvin, so a cooling planet's
/// light records are rewritten once a kelvin, not every frame; 0 without one: SE's own glow), yzw the knee of
/// `blackbody.wesl` `knee_glow` that caps the glow, as the solid fragments' (`tune::GLOW_KNEE_K`, `GLOW_STEP`,
/// `GLOW_MAX`; no cap for the distance to the star, the knee's `w`, which the hit ground's own glow adds).
pub fn heat_record(temperature_k: Option<f32>) -> Vec4 {
    match temperature_k {
        Some(t) => Vec4::new(t.round(), tune::GLOW_KNEE_K, tune::GLOW_STEP, tune::GLOW_MAX),
        None => Vec4::ZERO,
    }
}

/// After a throw at `target` (`launch::throw_at`): when it threw a rock, that rock becomes a body of the active system in
/// this frame: its record (named "Rock N" and so on), its given place (where `t` starts, at `t`'s velocity on the
/// anchor's), its turn to spawn (`system::spawn_member`), its row in the table.
pub(super) fn made(world: &mut World, target: ObjectRef, t: &Throw) {
    let Some(j) = world.resource::<ThrowWorlds>().last_thrown(target) else { return };
    let Make::Rock(mix, _) = j.make else { return };
    let Some(root) = world.resource::<ActiveSystem>().root else { return };
    let jd = world.resource::<SimTime>().jd;
    let (parent, velocity_ms) = {
        let cat = &world.resource::<SeData>().catalog;
        (cat.stars[root as usize].names[0].clone(), anchor_velocity(&Ephemeris::new(cat), target, jd) + t.velocity_ms)
    };
    let mut n = world.resource::<ThrownPlanets>().named;
    let mut added = None;
    for _ in 0..NAME_TRIES {
        n += 1;
        let name = name_of(mix, n);
        if let Some(i) = world.resource_mut::<SeData>().catalog_mut().add_runtime_body(record(&name, mix, j.radius_m, j.mass_kg, &parent)) {
            added = Some((i, name));
            break;
        }
    }
    world.resource_mut::<ThrownPlanets>().named = n;
    let Some((i, name)) = added else {
        warn!("throw: the {} found no free name: it is drawn as a rock only", rock_noun(mix));
        return;
    };
    // Its place before it spawns: the light its ground is made for is the light where it is.
    world.resource::<SeData>().catalog.runtime_places().set(i, RuntimePlace { jd, pos: t.place, velocity_ms, orient: j.orient });
    let obj = ObjectRef::Body(i);
    crate::system::spawn_member(world, obj);
    let (tag, class) = class_of(mix, j.radius_m);
    info!("throw: {name} ({obj:?}) is a body of the system: {tag:?}, class {class}, radius {:.3} km, {:.4e} kg", j.radius_m / 1000.0, j.mass_kg);
    world.resource_mut::<ThrownPlanets>().planets.push(Planet {
        collision: j.collision,
        id: j.id,
        obj,
        name,
        root,
        entity: None,
        last: None,
        placed: false,
        gone: None,
        holding: false,
        idle: 0,
    });
}

/// What a throw at `obj` is a throw at: for a thrown planet, its collision's target, so no second world is ever started
/// on one (in its `gone` frames too, while the collision runs: a throw there aims at the collision's main body, the
/// survivor, as at a gone target, `ThrowWorlds::aim`); refused for a thrown planet whose collision has ended; any other
/// object is itself.
pub(super) fn throw_target(table: &ThrownPlanets, worlds: &ThrowWorlds, obj: ObjectRef) -> Result<ObjectRef, String> {
    match table.planets.iter().find(|p| p.obj == obj) {
        None => Ok(obj),
        Some(p) => worlds.target_of(p.collision).ok_or_else(|| format!("{} is gone: its collision has ended", p.name)),
    }
}

/// The collision a thrown planet belongs to (its target), while it runs; `None` for any other object, and for a planet
/// whose collision has ended.
pub(super) fn collision_of(world: &World, obj: ObjectRef) -> Option<ObjectRef> {
    let target = throw_target(world.resource::<ThrownPlanets>(), world.resource::<ThrowWorlds>(), obj).ok()?;
    (target != obj).then_some(target)
}

/// Whether `obj` is a thrown planet (never a target of its own, nor of a dev override).
pub(super) fn is_planet(world: &World, obj: ObjectRef) -> bool {
    world.resource::<ThrownPlanets>().planets.iter().any(|p| p.obj == obj)
}

/// Takes a gone thrown planet out, in the world's commands after the bridge: its entity and what it owns, as a change of
/// system despawns them, its record and given place (`Catalog::drop_runtime_body`), and the camera's hold on it (its
/// follow, flight, selection and history: the placeholder left in the catalog has no place).
fn drop_planet(world: &mut World, obj: ObjectRef, name: &str) {
    crate::system::despawn_member(world, obj);
    let dropped = world.resource_mut::<SeData>().catalog_mut().drop_runtime_body(obj);
    let mut cam = world.resource_mut::<FlyCamera>();
    if cam.follow.is_some_and(|f| f.target == obj) {
        cam.follow = None;
    }
    if cam.travel.as_ref().is_some_and(|t| t.target == obj) {
        cam.travel = None;
    }
    if cam.selected == Some(obj) {
        cam.selected = None;
    }
    cam.history.retain(|h| *h != obj);
    info!("throw: {name} is taken out of the system and the catalog{}", if dropped { "" } else { " (its record was not there)" });
}

/// Which thrown planets hold ground this frame (in the bridge's chain just before it, so the rock and the ground agree
/// within the frame): the [`tune::PLANET_GROUNDS`] largest of those drawn larger than their rocks' smallest size
/// ([`ThrownPlanets::grounds`], `ROCK_LEAST_PX_RADIUS`); the others hold
/// none at once (`Terrain::suspended`: they are their rocks) and free their ground's nodes after
/// [`tune::PLANET_GROUND_IDLE_FRAMES`] (`terrain::free_ground`), owning no GPU object then. One test while there is none.
pub(super) fn allot_grounds(mut table: ResMut<ThrownPlanets>, mut bodies: Query<(&SystemBody, &mut Terrain)>, mut commands: Commands) {
    if table.planets.is_empty() {
        return;
    }
    let sizes: Vec<(usize, f64)> = table
        .planets
        .iter()
        .enumerate()
        .filter(|(_, p)| p.gone.is_none())
        .filter_map(|(i, p)| {
            // Larger than its rock's smallest size (one drawn as a planet now: down to that over `PLANET_GROUND_KEEP`).
            let (b, t) = bodies.get(p.entity?).ok()?;
            let least = ROCK_LEAST_PX_RADIUS / if t.suspended { 1.0 } else { tune::PLANET_GROUND_KEEP };
            (!b.gone && b.px_radius > least).then_some((i, b.px_radius))
        })
        .collect();
    let grounds = table.grounds(&sizes);
    for (i, p) in table.planets.iter_mut().enumerate() {
        let Some(Ok((_, mut t))) = p.entity.map(|e| bodies.get_mut(e)) else { continue };
        if grounds.contains(&i) {
            if t.suspended {
                t.suspended = false;
            }
            (p.holding, p.idle) = (true, 0);
            continue;
        }
        if !t.suspended {
            t.suspended = true;
        }
        if p.holding {
            p.idle += 1;
            if p.idle >= tune::PLANET_GROUND_IDLE_FRAMES {
                terrain::free_ground(&mut commands, &mut t);
                (p.holding, p.idle) = (false, 0);
                info!("throw: {} frees its ground (not among the {} largest thrown planets on screen)", p.name, tune::PLANET_GROUNDS);
            }
        }
    }
}

/// The thrown planets as the bridge reads and writes them.
#[derive(SystemParam)]
pub(super) struct Planets<'w, 's> {
    table: ResMut<'w, ThrownPlanets>,
    bodies: Query<'w, 's, (Entity, &'static SystemBody, Option<&'static Terrain>)>,
    active: Res<'w, ActiveSystem>,
    commands: Commands<'w, 's>,
}

impl Planets<'_, '_> {
    /// The rock `id` of collision `serial` as a thrown planet: its catalog body (`None` for any other rock), and whether
    /// its `SystemBody` draws it this frame (holding ground, `allot_grounds`, and the ground able to draw whole,
    /// `Terrain::ground_ready`).
    pub(super) fn planet_of(&self, serial: u64, id: BodyId) -> (Option<ObjectRef>, bool) {
        let Some(p) = self.table.planets.iter().find(|p| p.collision == serial && p.id == id) else { return (None, false) };
        let drawn = p.gone.is_none()
            && p.entity.and_then(|e| self.bodies.get(e).ok()).is_some_and(|(_, b, terrain)| {
                !b.gone && terrain.is_some_and(|t| !t.suspended && t.ground_ready())
            });
        (Some(p.obj), drawn)
    }

    /// Writes the override and the given place (`Catalog::runtime_places`) of each of `c`'s thrown planets whose rock is
    /// in its world, `shown` being where its collision is shown at `jd`: the rock's place, turn, radius and mass, its
    /// tidal shape as a collision's target's is drawn (the nearest without a turn, `TargetRest`, from a sphere), `dt` s
    /// after the last frame; its velocity the anchor's plus the rock's relative to the main body.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place(&mut self, c: &mut Collision, shown: &Shown, eph: &Ephemeris, jd: f64, overrides: &mut BodyOverrides, rest: &mut TargetRest, dt: f64) {
        let serial = c.serial;
        if !self.table.planets.iter().any(|p| p.collision == serial && p.gone.is_none()) {
            return;
        }
        let frames = c.stats.frames;
        let anchor_v = anchor_velocity(eph, c.target, jd);
        let main_v = c.main_body().map_or(DVec3::ZERO, |m| m.velocity.value);
        for p in self.table.planets.iter_mut().filter(|p| p.collision == serial && p.gone.is_none()) {
            let Some(b) = c.world().body(p.id) else { continue };
            let f = b.deformation_state.as_deref().map(|d| d.deformation);
            let o = BodyOverride {
                pos: shown.to_se(b.position.value),
                orient: frames::to_se_turn(b.rotation.value),
                radius_m: b.radius.value,
                shape: rest.shape(p.obj, frames, f, DVec3::ONE, dt),
                shape_frame: DQuat::IDENTITY,
                mass_kg: b.mass.value,
                gone: false,
                temperature_k: b.temperature.map(|t| t.surface).filter(|t| t.is_finite() && *t > 0.0),
                star: None,
            };
            let velocity_ms = anchor_v + (b.velocity.value - main_v);
            if let ObjectRef::Body(i) = p.obj {
                eph.catalog.runtime_places().set(i, RuntimePlace { jd, pos: o.pos, velocity_ms, orient: o.orient });
            }
            overrides.set(p.obj, o);
            (p.last, p.placed) = (Some(o), true);
        }
    }

    /// After every collision's frame (`cat` the catalog, `jd` the date): the entities of planets just spawned found, the
    /// planets not placed this frame gone (their last override, gone, and their place held still) and, after
    /// [`tune::PLANET_DROP_FRAMES`] frames, taken out (in the world's commands). One test while there is none.
    pub(super) fn settle(&mut self, overrides: &mut BodyOverrides, rest: &mut TargetRest, cat: &Catalog, jd: f64) {
        if self.table.planets.is_empty() {
            return;
        }
        if self.table.planets.iter().any(|p| p.entity.is_none()) {
            for (e, b, _) in self.bodies.iter().filter(|(_, b, _)| b.runtime) {
                if let Some(p) = self.table.planets.iter_mut().find(|p| p.obj == b.obj) {
                    p.entity = Some(e);
                }
            }
        }
        for p in self.table.age(self.active.root) {
            overrides.remove(p.obj);
            rest.forget(p.obj);
            let (obj, name) = (p.obj, p.name);
            self.commands.queue(move |world: &mut World| drop_planet(world, obj, &name));
        }
        for p in self.table.planets.iter().filter(|p| p.gone.is_some()) {
            let (Some(o), ObjectRef::Body(i)) = (p.last, p.obj) else { continue };
            overrides.set(p.obj, BodyOverride { gone: true, ..o });
            cat.runtime_places().set(i, RuntimePlace { jd, pos: o.pos, velocity_ms: DVec3::ZERO, orient: o.orient });
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::math::DQuat;
    use se_core::upos::UPos;

    use super::super::worlds::TargetSpec;
    use super::super::{BodyOverrides, RecordId};
    use super::*;

    fn planet(collision: u64, index: i32, root: u32) -> Planet {
        Planet {
            collision,
            id: BodyId { index, version: 1 },
            obj: ObjectRef::Body(1000 + index as u32),
            name: name_of(RockMix::Rock, index as u32),
            root,
            entity: None,
            last: None,
            placed: false,
            gone: None,
            holding: false,
            idle: 0,
        }
    }

    fn placed(t: &mut ThrownPlanets, which: &[i32]) {
        let o = BodyOverride {
            pos: UPos::ZERO,
            orient: DQuat::IDENTITY,
            radius_m: 1.0e6,
            shape: DVec3::ONE,
            shape_frame: DQuat::IDENTITY,
            mass_kg: 1.0e22,
            gone: false,
            temperature_k: None,
            star: None,
        };
        for p in t.planets.iter_mut().filter(|p| which.contains(&p.id.index)) {
            (p.last, p.placed) = (Some(o), true);
        }
    }

    /// The class follows the mix as SE's generator names such a world, and a rock under SE's limit for a round body is
    /// an asteroid whatever its mix.
    #[test]
    fn a_thrown_planets_class_by_mix_and_size() {
        assert_eq!(class_of(RockMix::Rock, 1_737_000.0), (BodyTag::Planet, "Selena"));
        assert_eq!(class_of(RockMix::Iron, 6_371_000.0), (BodyTag::Planet, "Ferria"));
        assert_eq!(class_of(RockMix::Ice, 500_000.0), (BodyTag::Planet, "Glacia"));
        assert_eq!(class_of(RockMix::Ice, 200_000.0), (BodyTag::Planet, "Glacia"));
        for mix in [RockMix::Rock, RockMix::Iron, RockMix::Ice] {
            assert_eq!(class_of(mix, 50_000.0), (BodyTag::Asteroid, "Asteroid"));
            assert_eq!(class_of(mix, 500.0), (BodyTag::Asteroid, "Asteroid"));
        }
        // The port's ground reads the classes as rock, iron and ice.
        assert_eq!(se_core::surface_gen::bulk_of("Selena"), se_core::surface_gen::bulk::TERRA);
        assert_eq!(se_core::surface_gen::bulk_of("Ferria"), se_core::surface_gen::bulk::FERRIA);
        assert_eq!(se_core::surface_gen::bulk_of("Glacia"), se_core::surface_gen::bulk::AQUARIA);
        assert_eq!(se_core::surface_gen::bulk_of("Asteroid"), se_core::surface_gen::bulk::ASTEROID);
    }

    /// The names: "Rock 1", "Iron ball 2", "Ice ball 3"; the record has no orbit, no air, sea, clouds, rings, life or
    /// moons, its size and mass the rock's, its parent the system's root, and the climate's completion leaves it alone.
    #[test]
    fn a_thrown_planets_name_and_record() {
        assert_eq!(name_of(RockMix::Rock, 1), "Rock 1");
        assert_eq!(name_of(RockMix::Iron, 2), "Iron ball 2");
        assert_eq!(name_of(RockMix::Ice, 3), "Ice ball 3");
        let r = record("Rock 1", RockMix::Rock, 1_737_000.0, 7.3e22, "Sol");
        assert_eq!((r.tag, r.class.as_deref(), r.radius_km, r.mass_kg, r.parent.as_str()), (BodyTag::Planet, Some("Selena"), 1737.0, 7.3e22, "Sol"));
        assert!(r.orbit.is_none());
        for no in ["NoAtmosphere", "NoOcean", "NoClouds", "NoRings"] {
            assert_eq!(r.block.bool(no), Some(true), "{no}");
        }
        for none in ["Atmosphere", "Ocean", "Clouds", "Rings", "Life"] {
            assert!(r.block.sub(none).is_none(), "{none}");
        }
        let mut cat = Catalog::new();
        cat.load_sc("Star \"Sol\" { RA 0 Dec 0 Dist 0 Class \"G2V\" }", "test");
        cat.finalize();
        let i = cat.add_runtime_body(r).unwrap();
        let light = se_core::climate::StarLight { flux: 1.0, flux_mean: 1.0, ..Default::default() };
        assert!(se_core::climate::catalog_body_in(&cat, i as usize, &light).is_none(), "no air or sea filled in");
        assert_eq!(cat.children_of("Sol"), &[ObjectRef::Body(i)]);
    }

    /// The table's life: placed, it stays; not placed (its rock gone, its collision reset or ended) it is gone for
    /// `PLANET_DROP_FRAMES` frames and then taken out; never placed, or its system left, it is taken out at once.
    #[test]
    fn a_thrown_planets_life() {
        let mut t = ThrownPlanets { planets: vec![planet(7, 1, 3), planet(7, 2, 3), planet(8, 3, 3), planet(8, 4, 3)], named: 4 };
        // Frame 1: all but the fourth placed (it never was: taken out at once).
        placed(&mut t, &[1, 2, 3]);
        let out = t.age(Some(3));
        assert_eq!(out.iter().map(|p| p.id.index).collect::<Vec<_>>(), vec![4]);
        // Then rock 2 merged and collision 8 was reset: not placed, gone for the drop frames.
        for frame in 1..=tune::PLANET_DROP_FRAMES {
            placed(&mut t, &[1]);
            assert!(t.age(Some(3)).is_empty(), "frame {frame}");
            assert_eq!(t.planets.iter().filter(|p| p.gone == Some(frame)).count(), 2);
        }
        placed(&mut t, &[1]);
        let out = t.age(Some(3));
        assert_eq!(out.iter().map(|p| p.id.index).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(t.planets.len(), 1);
        assert!(t.planets[0].gone.is_none() && !t.planets[0].placed, "the placed mark is for one frame");
        // The system left: the last one goes at once, placed or not; nothing is left.
        placed(&mut t, &[1]);
        assert_eq!(t.age(Some(4)).len(), 1);
        assert!(t.planets.is_empty());
        assert_eq!(t.named, 4, "names are never given again");
    }

    /// A body with a simulated temperature tells the ground it and the fragments' knee; every other body all zeros, so
    /// its ground glows as SE's own (`planet.wesl` tests `heat.x > 0`).
    #[test]
    fn the_heat_record_is_the_temperature_and_the_knee() {
        assert_eq!(heat_record(None), Vec4::ZERO);
        assert_eq!(heat_record(Some(3800.0)), Vec4::new(3800.0, tune::GLOW_KNEE_K, tune::GLOW_STEP, tune::GLOW_MAX));
        assert_eq!((heat_record(Some(3799.6)).x, heat_record(Some(3800.4)).x), (3800.0, 3800.0), "whole kelvin");
    }

    /// At most `PLANET_GROUNDS` hold ground, the largest on screen first; one holding keeps its place against another
    /// up to `PLANET_GROUND_KEEP` times larger, so two of a size never swap.
    #[test]
    fn the_largest_thrown_planets_hold_ground() {
        let n = tune::PLANET_GROUNDS + 4;
        let mut t = ThrownPlanets { planets: (0..n as i32).map(|i| planet(1, i, 3)).collect(), named: 0 };
        let sizes: Vec<(usize, f64)> = (0..n).map(|i| (i, 10.0 + i as f64)).collect();
        let mut g = t.grounds(&sizes);
        g.sort();
        assert_eq!(g, (4..n).collect::<Vec<_>>(), "the largest");
        for &i in &g {
            t.planets[i].holding = true;
        }
        // Planet 3 grows a little past the smallest holder (14 px): the holder keeps its ground ...
        let mut sizes2 = sizes.clone();
        sizes2[3].1 = 15.0;
        assert!(t.grounds(&sizes2).contains(&4) && !t.grounds(&sizes2).contains(&3));
        // ... until it is more than `PLANET_GROUND_KEEP` times larger.
        sizes2[3].1 = 14.0 * tune::PLANET_GROUND_KEEP + 0.1;
        assert!(t.grounds(&sizes2).contains(&3) && !t.grounds(&sizes2).contains(&4));
        assert!(t.grounds(&[]).is_empty());
    }

    /// A throw at a thrown planet is a throw at its collision's target, in its gone frames too while the collision
    /// runs (the collision aims at its main body, the survivor); refused once the collision has ended; any other body
    /// is itself.
    #[test]
    fn a_throw_at_a_thrown_planet_joins_its_collision() {
        let mut cat = Catalog::new();
        cat.load_sc("Planet \"Gamma\" { ParentBody \"Sol\" Radius 2000 Mass 0.05 }\n", "test");
        cat.finalize();
        let g = cat.find("Gamma").unwrap();
        let record = RecordId::of(&cat, g).unwrap();
        let spec = TargetSpec {
            obj: g,
            name: record.name.clone(),
            mass_kg: record.mass_kg,
            radius_m: record.radius_km * 1000.0,
            shape: DVec3::ONE,
            orient: DQuat::IDENTITY,
            spin: DVec3::ZERO,
            surface_temperature_k: 200.0,
            record,
            jd: 2_461_000.5,
            star: None,
        };
        let mut worlds = ThrowWorlds::default();
        let place = UPos::from_meters(DVec3::new(0.0, 1.0e8, 0.0));
        let t = Throw { make: Make::Rock(RockMix::Rock, 1.0e5), place, velocity_ms: DVec3::ZERO, surface_temperature_k: 200.0 };
        worlds.throw(g, Some(&spec), &t, 1.0, UPos::ZERO).unwrap();
        let j = worlds.last_thrown(g).unwrap();
        let mut table = ThrownPlanets { planets: vec![planet(j.collision, j.id.index, 3)], named: 1 };
        let rock = table.planets[0].obj;
        assert_eq!(throw_target(&table, &worlds, rock), Ok(g));
        assert_eq!(throw_target(&table, &worlds, g), Ok(g));
        table.planets[0].gone = Some(3);
        assert_eq!(throw_target(&table, &worlds, rock), Ok(g), "in its gone frames: the collision, whose aim is the survivor");
        assert!(worlds.aim(g, UPos::ZERO).is_some());
        worlds.reset(None, &mut BodyOverrides::default());
        assert!(throw_target(&table, &worlds, rock).is_err());
    }
}
