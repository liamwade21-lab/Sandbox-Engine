//! The `throw` dev command (`camera.rs` `run_commands` hands it the rest of the line), the test hook of the throw
//! feature, which stays in the game. P2a's arms set body overrides by hand:
//!   throw override NAME scale S          the body drawn S times its catalog size
//!   throw override NAME ramp S0 S1 SECS  its scale going from S0 to S1 over SECS real seconds, then holding (a size that
//!                                        changes every frame, as a simulation's does)
//!   throw override NAME offset X Y Z     km added to its orbit's place every frame
//!   throw override NAME gone             destroyed: nothing of it drawn, no light, no pull
//!   throw override NAME star LUM TEMP    a star's light: LUM times the Sun's luminosity, TEMP kelvin
//!   throw override off                   every override set here ends
//!   throw camera                         logs where the camera is on the nearest body, to the centimetre
//! Arms for the same body add up (a scale, then an offset; a scale replaces a ramp and a ramp a scale). A command with bad
//! arguments changes nothing. An override set here is written again every frame by [`apply_dev_overrides`] from the
//! body's orbit, before the bridge (a collision's override wins on its target) and `system.rs` `update_bodies`.
//!
//! P2b's arms run collisions (`worlds.rs`; the spec's "Dev commands"):
//!   throw rock|iron|ice DIAM_KM SPEED_KMS [TARGET [LAT LON]]   thrown from the camera at the target (default: the
//!                                        selection), at its centre or at a spot of its surface
//!   throw place KIND DIAM_KM X Y Z VX VY VZ [TARGET]   at an exact place and velocity relative to the target's main
//!                                        body, the target or what swallowed it (m, m/s)
//!   throw reset [TARGET]                 ends one collision or all
//!   throw state                          logs every collision
//!   throw trace FILE | off               appends one row per world body per frame (the recordings' `frames.csv`)
//!   throw quirks us|game                 the fixes collisions started afterwards use
//!   throw poison [TARGET]                the safety net's test: the collision's main body is given a velocity no world
//!                                        can hold, and the bridge must end the collision with one line
//! A refused throw (a fifth target; a start touching or inside the target or beyond the aimed point, with how far to back
//! away; a number not finite or out of its range; not a body of the active system) changes nothing and says why in the
//! log.

use std::collections::HashMap;

use bevy::math::DVec3;
use bevy::prelude::*;
use se_core::catalog::{Catalog, ObjectRef};
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;
use se_core::usim::RockMix;

use super::bridge::{ThrowTrace, state_line};
use super::worlds::{Aim, QuirkSet, TargetSpec, Throw, ThrowWorlds, check_throw};
use super::{BodyOverride, BodyOverrides, RecordId, StarLight, frames, tune};
use crate::camera::FlyCamera;
use crate::data::SeData;
use crate::system::{BodyLighting, SystemBody};
use crate::terrain::Terrain;
use crate::universe::SimTime;

/// What the dev command asked of one body.
#[derive(Debug, Clone, Copy, Default)]
struct DevEdit {
    scale: Option<Scale>,
    offset_km: Option<DVec3>,
    gone: bool,
    star: Option<StarLight>,
}

/// A body's scale: fixed, or going linearly from `from` to `to` over `secs` real seconds from `start` (the real clock's
/// seconds when it was asked for), then holding.
#[derive(Debug, Clone, Copy)]
enum Scale {
    Fixed(f64),
    Ramp { from: f64, to: f64, secs: f64, start: f64 },
}

impl Scale {
    fn at(&self, now: f64) -> f64 {
        match *self {
            Scale::Fixed(s) => s,
            Scale::Ramp { from, to, secs, start } => from + (to - from) * ((now - start) / secs).clamp(0.0, 1.0),
        }
    }
}

/// The overrides the dev command set, by body, with the record each was set on.
#[derive(Resource, Default)]
pub(super) struct DevOverrides {
    edits: HashMap<ObjectRef, (RecordId, DevEdit)>,
}

impl DevOverrides {
    pub(super) fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.edits.clear();
    }

    /// Ends the overrides whose body's record was edited into another one; returns their bodies.
    pub(super) fn retain_matching(&mut self, cat: &Catalog) -> Vec<ObjectRef> {
        let mut ended = Vec::new();
        self.edits.retain(|&obj, (record, _)| {
            let keep = record.matches(cat, obj);
            if !keep {
                ended.push(obj);
            }
            keep
        });
        ended
    }

    #[cfg(test)]
    pub(super) fn set_scale(&mut self, cat: &Catalog, obj: ObjectRef, s: f64) {
        let record = RecordId::of(cat, obj).expect("a body of the catalog");
        self.edits.entry(obj).or_insert_with(|| (record, DevEdit::default())).1.scale = Some(Scale::Fixed(s));
    }
}

pub fn dev_command(world: &mut World, arg: &str) {
    let words: Vec<&str> = arg.split_whitespace().collect();
    match words.as_slice() {
        ["override", "off"] => {
            let objs: Vec<ObjectRef> = world.resource_mut::<DevOverrides>().edits.drain().map(|(o, _)| o).collect();
            let mut overrides = world.resource_mut::<BodyOverrides>();
            for o in &objs {
                overrides.remove(*o);
            }
            info!("throw: override off ({} bodies back to their catalog selves)", objs.len());
        }
        ["override", rest @ ..] => override_body(world, rest),
        ["camera"] => log_camera(world),
        [kind @ ("rock" | "iron" | "ice"), diam, speed, rest @ ..] => throw_from_camera(world, kind, diam, speed, rest),
        ["place", kind, diam, x, y, z, vx, vy, vz, rest @ ..] => throw_place(world, kind, diam, [x, y, z, vx, vy, vz], rest),
        ["reset", rest @ ..] => reset(world, &rest.join(" ")),
        ["state"] => log_state(world),
        ["poison", rest @ ..] => poison(world, &rest.join(" ")),
        ["trace", "off"] => {
            let stopped = world.resource_mut::<ThrowTrace>().stop();
            info!("throw: trace off{}", if stopped { "" } else { " (none was on)" });
        }
        ["trace", path @ ..] if !path.is_empty() => {
            let path = path.join(" ");
            match world.resource_mut::<ThrowTrace>().start(std::path::Path::new(&path)) {
                Ok(()) => info!("throw: trace to {path}"),
                Err(e) => warn!("throw: trace: cannot write {path}: {e}"),
            }
        }
        ["quirks", q @ ("us" | "game")] => {
            let set = if *q == "us" { QuirkSet::Us } else { QuirkSet::Game };
            world.resource_mut::<ThrowWorlds>().quirks = set;
            info!("throw: collisions started from now on use the quirks '{}'", set.name());
        }
        _ => warn!(
            "throw: unknown command '{arg}' (rock|iron|ice DIAM_KM SPEED_KMS [TARGET [LAT LON]] | place KIND DIAM_KM X Y Z VX VY VZ [TARGET] | \
             reset [TARGET] | state | trace FILE|off | quirks us|game | poison [TARGET] | override NAME scale S | ramp S0 S1 SECS | offset X Y Z | gone | \
             star LUM TEMP | override off | camera)"
        ),
    }
}

fn mix_of(kind: &str) -> Option<RockMix> {
    match kind {
        "rock" => Some(RockMix::Rock),
        "iron" => Some(RockMix::Iron),
        "ice" => Some(RockMix::Ice),
        _ => None,
    }
}

/// The target a throw names (`name`, possibly empty for the selection) as SE draws it now, with its lighting.
fn target_of(world: &mut World, name: &str) -> Option<(SystemBody, Option<BodyLighting>)> {
    let obj = if name.is_empty() {
        world.resource::<FlyCamera>().selected
    } else {
        world.resource::<SeData>().catalog.find(name)
    };
    let Some(obj) = obj else {
        warn!("throw: refused: no target ('{name}' not found, or nothing selected)");
        return None;
    };
    let mut q = world.query::<(&SystemBody, Option<&BodyLighting>)>();
    let found = q.iter(world).find(|(b, _)| b.obj == obj).map(|(b, l)| (b.clone(), l.copied()));
    if found.is_none() {
        warn!("throw: refused: '{}' is not a body or star of the active star system", world.resource::<SeData>().catalog.display_name(obj));
    }
    found
}

/// `throw KIND DIAM_KM SPEED_KMS [TARGET [LAT LON]]`: from 3 of its radii ahead of the camera, straight at the centre
/// of the target's main body (the target, or what swallowed it) or at the spot at LAT LON on its surface, at SPEED_KMS
/// relative to it.
fn throw_from_camera(world: &mut World, kind: &str, diam: &str, speed: &str, rest: &[&str]) {
    let bad = || warn!("throw {kind}: bad arguments '{diam} {speed} {}' (DIAM_KM > 0, SPEED_KMS >= 0 [TARGET [LAT LON]])", rest.join(" "));
    let (Some(mix), Ok(diam_km), Ok(speed_kms)) = (mix_of(kind), diam.parse::<f64>(), speed.parse::<f64>()) else { return bad() };
    if !(diam_km > 0.0 && diam_km.is_finite() && speed_kms >= 0.0 && speed_kms.is_finite()) {
        return bad();
    }
    // A trailing pair of numbers after a name is a spot; both must be finite.
    let spot = match rest {
        [.., lat, lon] if rest.len() >= 3 => lat.parse::<f64>().ok().zip(lon.parse::<f64>().ok()),
        _ => None,
    };
    if spot.is_some_and(|(lat, lon)| !(lat.is_finite() && lon.is_finite())) {
        return bad();
    }
    let name = rest[..rest.len() - if spot.is_some() { 2 } else { 0 }].join(" ");
    let Some((body, lighting)) = target_of(world, &name) else { return };
    let (anchor, aim) = aim_at(world, &body);
    let radius = diam_km * 500.0;
    let aimed = spot.map_or(DVec3::ZERO, |(lat, lon)| aim.orient * (frames::surface_dir(lat, lon) * aim.shape * aim.radius_m));
    let camera = world.resource::<FlyCamera>().pos.delta_m(aim.centre);
    let velocity = (aimed - camera).normalize_or_zero() * speed_kms * 1000.0;
    // The ranges first (the camera's distance standing for the start's), then where it would start.
    if let Err(e) = check_throw(radius, camera, velocity) {
        warn!("throw: refused: {e}");
        return;
    }
    let start = match spawn_point(camera, aimed, radius, aim.radius_m * aim.shape.max_element()) {
        Ok(s) => s,
        Err(why) => {
            let what = world.resource::<SeData>().catalog.display_name(body.obj);
            warn!("throw: refused: the {kind} would start {why}", why = why.replace("{target}", &what));
            return;
        }
    };
    let t = Throw {
        mix,
        radius_m: radius,
        place: aim.centre.offset_m(start),
        velocity_ms: velocity,
        surface_temperature_k: tune::equilibrium_temperature(lighting.map_or(0.0, |l| l.heat as f64)),
    };
    if throw_at(world, &body, lighting.as_ref(), &t, anchor) {
        info!(
            "throw: it starts {:.0} km ahead of the camera, {:.0} km from the centre of what it is aimed at (radius {:.0} km)",
            (start - camera).length() / 1000.0,
            start.length() / 1000.0,
            aim.radius_m / 1000.0
        );
    }
}

/// Where a throw from `camera` at `aimed` (both from the centre of the body aimed at, of radius `body_radius_m`) starts:
/// [`tune::SPAWN_RADII`] of its radius `radius_m` ahead of the camera, on the line to the aimed point. Refused when the
/// start would touch the body, lie inside it or beyond the aimed point, with how far to back away along the line: to
/// where the start is [`tune::SPAWN_CLEAR_RADII`] of its radii clear of the body (the message's `{target}` is the body).
fn spawn_point(camera: DVec3, aimed: DVec3, radius_m: f64, body_radius_m: f64) -> Result<DVec3, String> {
    let Some(dir) = (aimed - camera).try_normalize() else { return Err("at the aimed point: the camera is there".to_string()) };
    let ahead = tune::SPAWN_RADII * radius_m;
    let start = camera + dir * ahead;
    let beyond = (aimed - camera).length() < ahead;
    if start.length() > body_radius_m + radius_m && !beyond {
        return Ok(start);
    }
    // Backing away by `s` moves the start to `start - s dir`; it is clear where that is `clear` from the centre, on the
    // near side (the larger root of |start - s dir| = clear).
    let clear = body_radius_m + radius_m * (1.0 + tune::SPAWN_CLEAR_RADII);
    let along = start.dot(dir);
    let back = along + (along * along - start.length_squared() + clear * clear).max(0.0).sqrt();
    let where_ = if beyond { "beyond the aimed point" } else { "touching or inside {target}" };
    Err(format!("{where_}: back away {:.0} km", (back / 1000.0).ceil()))
}

/// `throw place KIND DIAM_KM X Y Z VX VY VZ [TARGET]`: at an exact place and velocity relative to the target's main body
/// (m, m/s).
fn throw_place(world: &mut World, kind: &str, diam: &str, nums: [&&str; 6], rest: &[&str]) {
    let parsed: Vec<f64> = nums.iter().filter_map(|s| s.parse().ok()).filter(|v: &f64| v.is_finite()).collect();
    let bad = || warn!("throw place: bad arguments '{kind} {diam} {}' (rock|iron|ice DIAM_KM > 0, X Y Z VX VY VZ finite [TARGET])", nums.map(|s| *s).join(" "));
    let (Some(mix), Ok(diam_km), [x, y, z, vx, vy, vz]) = (mix_of(kind), diam.parse::<f64>(), parsed.as_slice()) else { return bad() };
    if !(diam_km > 0.0 && diam_km.is_finite()) {
        return bad();
    }
    let (place, velocity, radius) = (DVec3::new(*x, *y, *z), DVec3::new(*vx, *vy, *vz), diam_km * 500.0);
    if let Err(e) = check_throw(radius, place, velocity) {
        warn!("throw: refused: {e}");
        return;
    }
    let Some((body, lighting)) = target_of(world, &rest.join(" ")) else { return };
    let (anchor, aim) = aim_at(world, &body);
    let t = Throw {
        mix,
        radius_m: radius,
        place: aim.centre.offset_m(place),
        velocity_ms: velocity,
        surface_temperature_k: tune::equilibrium_temperature(lighting.map_or(0.0, |l| l.heat as f64)),
    };
    throw_at(world, &body, lighting.as_ref(), &t, anchor);
}

/// The target's catalog place this frame (its collision's anchor) and what a throw at it aims at: its collision's main
/// body as drawn, or the body itself when it is in none.
fn aim_at(world: &mut World, body: &SystemBody) -> (UPos, Aim) {
    let anchor = Ephemeris::new(&world.resource::<SeData>().catalog).position(body.obj, world.resource::<SimTime>().jd);
    let aim = world.resource_mut::<ThrowWorlds>().aim(body.obj, anchor).unwrap_or_else(|| Aim::of(body));
    (anchor, aim)
}

/// Throws `t` at `body` (its catalog place `anchor`): into its collision, or a new one made from the catalog. Says
/// whether it was thrown.
fn throw_at(world: &mut World, body: &SystemBody, lighting: Option<&BodyLighting>, t: &Throw, anchor: UPos) -> bool {
    let sim = world.resource::<SimTime>().clone();
    let spec = if world.resource::<ThrowWorlds>().contains(body.obj) {
        None
    } else {
        match TargetSpec::from_catalog(world.resource::<SeData>(), sim.jd, body, lighting) {
            Ok(s) => Some(s),
            Err(e) => {
                warn!("throw: refused: {e}");
                return false;
            }
        }
    };
    let speed = if sim.paused || !(sim.rate > 0.0) { 0.0 } else { sim.rate };
    match world.resource_mut::<ThrowWorlds>().throw(body.obj, spec.as_ref(), t, speed, anchor) {
        Ok(msg) => {
            info!("throw: {msg}");
            true
        }
        Err(e) => {
            warn!("throw: refused: {e}");
            false
        }
    }
}

/// `throw poison [TARGET]`: the safety net's test hook ([`ThrowWorlds::poison`]).
fn poison(world: &mut World, name: &str) {
    let Some(obj) = (if name.is_empty() { world.resource::<FlyCamera>().selected } else { world.resource::<SeData>().catalog.find(name) }) else {
        warn!("throw: poison: no target ('{name}' not found, or nothing selected)");
        return;
    };
    match world.resource_mut::<ThrowWorlds>().poison(obj) {
        Ok(msg) => info!("throw: poison: {msg}"),
        Err(e) => warn!("throw: poison: refused: {e}"),
    }
}

/// `throw reset [TARGET]`.
fn reset(world: &mut World, name: &str) {
    let target = if name.is_empty() {
        None
    } else {
        match world.resource::<SeData>().catalog.find(name) {
            Some(o) => Some(o),
            None => {
                warn!("throw: reset: '{name}' not found");
                return;
            }
        }
    };
    let names = world.resource_scope(|world, mut worlds: Mut<ThrowWorlds>| worlds.reset(target, &mut world.resource_mut::<BodyOverrides>()));
    info!("throw: reset: {} collisions ended{}{}", names.len(), if names.is_empty() { "" } else { ": " }, names.join(", "));
}

/// `throw state`: every collision, one line each, with how far its target's turn is from the catalog's for the date.
fn log_state(world: &mut World) {
    let jd = world.resource::<SimTime>().jd;
    world.resource_scope(|world, mut worlds: Mut<ThrowWorlds>| {
        if worlds.is_empty() {
            info!("throw: state: no collision");
            return;
        }
        let eph = Ephemeris::new(&world.resource::<SeData>().catalog);
        for c in worlds.iter_mut() {
            let turn = eph.orientation(c.target, jd);
            info!("throw: state: {}", state_line(c, turn));
        }
    });
}

/// `NAME VERB ARGS`, the name possibly of several words: the verb is the last word that is one. The arguments are checked
/// before anything is set, so a refused command leaves no override behind.
fn override_body(world: &mut World, words: &[&str]) {
    let Some(at) = words.iter().rposition(|w| matches!(*w, "scale" | "ramp" | "offset" | "gone" | "star")) else {
        warn!("throw override: no scale, ramp, offset, gone or star in '{}'", words.join(" "));
        return;
    };
    let name = words[..at].join(" ");
    let args = &words[at + 1..];
    // Every number must be finite (`inf` and `NaN` parse): a word that is not one refuses the command below.
    let nums: Vec<f64> = args.iter().filter_map(|s| s.parse().ok()).filter(|v: &f64| v.is_finite()).collect();
    let now = world.resource::<Time<Real>>().elapsed_secs_f64();
    let arm = match (words[at], nums.as_slice()) {
        _ if nums.len() != args.len() => None,
        ("scale", &[s]) if s > 0.0 => Some(Arm::Scale(Scale::Fixed(s))),
        ("ramp", &[from, to, secs]) if from > 0.0 && to > 0.0 && secs > 0.0 => Some(Arm::Scale(Scale::Ramp { from, to, secs, start: now })),
        ("offset", &[x, y, z]) => Some(Arm::Offset(DVec3::new(x, y, z))),
        ("gone", []) => Some(Arm::Gone),
        ("star", &[lum, temp]) if lum >= 0.0 && temp > 0.0 => {
            Some(Arm::Star(StarLight { luminosity_w: lum * se_core::units::SOLAR_LUMINOSITY_W, temperature_k: temp }))
        }
        _ => None,
    };
    let Some(arm) = arm else {
        warn!("throw override: bad arguments '{}'", words[at..].join(" "));
        return;
    };
    let cat = &world.resource::<SeData>().catalog;
    let Some((obj, record)) = cat.find(&name).and_then(|o| Some((o, RecordId::of(cat, o)?))) else {
        warn!("throw override: '{name}' not found, or not a body or a star");
        return;
    };
    let mut dev = world.resource_mut::<DevOverrides>();
    let edit = &mut dev.edits.entry(obj).or_insert_with(|| (record, DevEdit::default())).1;
    match arm {
        Arm::Scale(s) => edit.scale = Some(s),
        Arm::Offset(o) => edit.offset_km = Some(o),
        Arm::Gone => edit.gone = true,
        Arm::Star(l) => edit.star = Some(l),
    }
    info!("throw: override {name}: {edit:?}");
    if world.resource::<ThrowWorlds>().contains(obj) {
        info!("throw: override {name}: it is in a collision, whose override wins until the collision ends");
    }
}

/// `throw camera`: where the camera is on the nearest body, to the centimetre (its frame's metres from the centre, the
/// place on its ground as a direction of the terrain's frame, metres over the ground) and the size the body is drawn at.
fn log_camera(world: &mut World) {
    let cam = world.resource::<FlyCamera>().pos;
    let mut q = world.query::<(&SystemBody, Option<&Terrain>)>();
    let near = q.iter(world).filter(|(b, _)| !b.star && !b.gone && b.radius_m > 0.0).min_by(|a, b| {
        let h = |x: &SystemBody| cam.delta_m(x.pos).length() - x.radius_m;
        h(a.0).total_cmp(&h(b.0))
    });
    let Some((b, t)) = near else {
        info!("throw: camera: no body near");
        return;
    };
    let rel = b.orient.inverse() * cam.delta_m(b.pos);
    let d = b.from_drawn(rel).normalize();
    let over = rel.length() - crate::ship::ground_on(b.radius_m, b.shape, t, rel).0;
    info!(
        "throw: camera: {:.3} {:.3} {:.3} m from {}'s centre in its frame, at {:.9} {:.9}, {over:.3} m over its ground; drawn {:.6} times its catalog size",
        rel.x,
        rel.y,
        rel.z,
        world.resource::<SeData>().catalog.display_name(b.obj),
        d.y.asin().to_degrees(),
        (-d.z).atan2(d.x).to_degrees(),
        b.scale()
    );
}

/// One checked arm of the command.
enum Arm {
    Scale(Scale),
    Offset(DVec3),
    Gone,
    Star(StarLight),
}

/// The dev command's overrides, from each body's orbit and catalog record this frame.
pub(super) fn apply_dev_overrides(dev: Res<DevOverrides>, data: Res<SeData>, sim: Res<SimTime>, time: Res<Time<Real>>, mut overrides: ResMut<BodyOverrides>) {
    if dev.is_empty() {
        return;
    }
    let cat = &data.catalog;
    let eph = Ephemeris::new(cat);
    let now = time.elapsed_secs_f64();
    for (&obj, (_, e)) in &dev.edits {
        let radius = eph.radius_m(obj);
        let offset = e.offset_km.unwrap_or(DVec3::ZERO) * 1000.0;
        overrides.set(
            obj,
            BodyOverride {
                pos: eph.position(obj, sim.jd).offset_m(offset),
                orient: eph.orientation(obj, sim.jd),
                radius_m: radius * e.scale.map_or(1.0, |s| s.at(now)),
                shape: crate::system::catalog_shape(cat, obj),
                mass_kg: crate::ship::body_mass(&data, obj, radius),
                gone: e.gone,
                star: e.star,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EARTH_M: f64 = 6.371e6;

    /// The reviewer's throw: a 40,000 km rock from 15,000 km from Earth's centre would start 45,000 km beyond it. It is
    /// refused with the distance at which its start is one rock radius clear of Earth.
    #[test]
    fn a_start_beyond_or_inside_the_target_is_refused() {
        let camera = DVec3::new(0.0, 0.0, 1.5e7);
        let e = spawn_point(camera, DVec3::ZERO, 2.0e7, EARTH_M).unwrap_err();
        // The start, 3 radii ahead, one radius clear of Earth: the camera at R + 5r = 106,371 km, 91,371 km further.
        assert!(e.starts_with("beyond the aimed point") && e.ends_with("back away 91371 km"), "{e}");
        let back = DVec3::new(0.0, 0.0, 1.5e7 + 9.1371e7);
        let start = spawn_point(back, DVec3::ZERO, 2.0e7, EARTH_M).unwrap();
        assert!((start.length() - (EARTH_M + 4.0e7)).abs() < 1.0e3, "{start}");
        // Touching from a camera outside: a 2,000 km rock from 10,000 km starts 4,000 km from the centre, inside.
        let camera = DVec3::new(1.0e7, 0.0, 0.0);
        let e = spawn_point(camera, DVec3::ZERO, 1.0e6, EARTH_M).unwrap_err();
        assert!(e.starts_with("touching or inside {target}") && e.ends_with("back away 1371 km"), "{e}");
        // Clear: 3 radii ahead of the camera, on the line to the aimed point, here a spot on the surface.
        let aimed = DVec3::new(0.0, EARTH_M, 0.0);
        let camera = DVec3::new(0.0, 6.0e7, 1.0e7);
        let start = spawn_point(camera, aimed, 1.0e5, EARTH_M).unwrap();
        assert!((start - camera).length() - 3.0e5 < 1e-6 && (start - camera).normalize().dot((aimed - camera).normalize()) > 1.0 - 1e-12);
        assert!(spawn_point(aimed, aimed, 1.0e5, EARTH_M).unwrap_err().contains("camera is there"));
    }
}
