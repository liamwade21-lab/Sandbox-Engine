//! A throw from the camera at an aimed point: the one way the `throw rock|iron|ice` dev command (`dev.rs`) and the
//! panel's click (`click.rs`) make a throw, with the same refusals and messages. The body starts
//! [`tune::SPAWN_RADII`] of its radii ahead of the camera on the line to the aimed point and flies straight at it at the
//! set speed, relative to the body aimed at (the spec's "The click"). [`plan`] is the pure part, which the panel's hover
//! also asks every frame (the red crosshair, the back-away distance, the path preview's start).

use bevy::math::DVec3;
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;
use se_core::usim::RockMix;

use super::worlds::{Aim, TargetSpec, Throw, ThrowWorlds, check_throw, mix_name};
use super::{frames, tune};
use crate::camera::FlyCamera;
use crate::data::SeData;
use crate::system::{BodyLighting, SystemBody};
use crate::universe::SimTime;

/// What is thrown: a rock of a mix, its diameter and its speed relative to the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Launch {
    pub mix: RockMix,
    pub diam_km: f64,
    pub speed_kms: f64,
}

/// Where on the target a throw is aimed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    /// The centre of what a throw at the target aims at (the target, or what swallowed it).
    Centre,
    /// A spot of its surface (degrees, SE's convention: `frames::surface_dir`).
    LatLon(f64, f64),
    /// A place of the game (a thrown body flying in the target's collision).
    Place(UPos),
}

/// Why a throw from the camera is refused before anything is made.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// A number out of its range (`worlds::check_throw`'s words).
    Range(String),
    /// The start would touch the target, lie inside it (or the camera is in it) or beyond the aimed point: back away so
    /// many km along the line.
    TooClose { beyond: bool, back_km: f64 },
    /// The camera is at the aimed point.
    AtAim,
}

impl Refusal {
    /// The refusal in words, `what` being the thrown body's kind and `target` the target's name.
    pub fn words(&self, what: &str, target: &str) -> String {
        match self {
            Refusal::Range(e) => e.clone(),
            Refusal::TooClose { beyond: true, back_km } => format!("the {what} would start beyond the aimed point: back away {back_km:.0} km"),
            Refusal::TooClose { beyond: false, back_km } => format!("the {what} would start touching or inside {target}: back away {back_km:.0} km"),
            Refusal::AtAim => format!("the {what} would start at the aimed point: the camera is there"),
        }
    }
}

/// A throw from `camera` at `aimed` (both from the centre of the body aimed at, whose largest semi-axis is
/// `body_radius_m`) of a body of radius `radius_m` at `speed_ms`: where it starts and its velocity, from the centre of
/// that body and relative to it. Refused when a number is out of range (the camera's distance standing for the start's),
/// or the start would touch the body, lie inside it or beyond the aimed point, with how far to back away along the line:
/// to where the start is [`tune::SPAWN_CLEAR_RADII`] of its radii clear of the body.
pub fn plan(camera: DVec3, aimed: DVec3, radius_m: f64, speed_ms: f64, body_radius_m: f64) -> Result<(DVec3, DVec3), Refusal> {
    let velocity = (aimed - camera).normalize_or_zero() * speed_ms;
    check_throw(radius_m, camera, velocity).map_err(Refusal::Range)?;
    let Some(dir) = (aimed - camera).try_normalize() else { return Err(Refusal::AtAim) };
    let ahead = tune::SPAWN_RADII * radius_m;
    let start = camera + dir * ahead;
    let beyond = (aimed - camera).length() < ahead;
    if start.length() > body_radius_m + radius_m && !beyond {
        return Ok((start, velocity));
    }
    // Backing away by `s` moves the start to `start - s dir`; it is clear where that is `clear` from the centre, on the
    // near side (the larger root of |start - s dir| = clear).
    let clear = body_radius_m + radius_m * (1.0 + tune::SPAWN_CLEAR_RADII);
    let along = start.dot(dir);
    let back = along + (along * along - start.length_squared() + clear * clear).max(0.0).sqrt();
    Err(Refusal::TooClose { beyond, back_km: (back / 1000.0).ceil() })
}

/// The body `obj` of the active system as SE draws it now, with its lighting.
pub fn target_body(world: &mut World, obj: ObjectRef) -> Result<(SystemBody, Option<BodyLighting>), String> {
    let mut q = world.query::<(&SystemBody, Option<&BodyLighting>)>();
    let found = q.iter(world).find(|(b, _)| b.obj == obj).map(|(b, l)| (b.clone(), l.copied()));
    found.ok_or_else(|| format!("'{}' is not a body or star of the active star system", world.resource::<SeData>().catalog.display_name(obj)))
}

/// Throws `l` from the camera at `spot` on `body`: into its collision, or a new one made from the catalog. Logs what
/// happened (`throw: ...`, or `throw: refused: ...`) and returns it in words: the panel shows a refusal.
pub fn throw_from_camera(world: &mut World, l: &Launch, body: &SystemBody, lighting: Option<&BodyLighting>, spot: Spot) -> Result<String, String> {
    let result = launch(world, l, body, lighting, spot);
    match &result {
        Ok(msg) => info!("throw: {msg}"),
        Err(e) => warn!("throw: refused: {e}"),
    }
    result
}

fn launch(world: &mut World, l: &Launch, body: &SystemBody, lighting: Option<&BodyLighting>, spot: Spot) -> Result<String, String> {
    let (anchor, aim) = aim_at(world, body);
    let radius = l.diam_km * 500.0;
    let aimed = match spot {
        Spot::Centre => DVec3::ZERO,
        Spot::LatLon(lat, lon) => aim.orient * (frames::surface_dir(lat, lon) * aim.shape * aim.radius_m),
        Spot::Place(p) => p.delta_m(aim.centre),
    };
    let camera = world.resource::<FlyCamera>().pos.delta_m(aim.centre);
    let what = mix_name(l.mix);
    let (start, velocity) = plan(camera, aimed, radius, l.speed_kms * 1000.0, aim.radius_m * aim.shape.max_element())
        .map_err(|r| r.words(what, &world.resource::<SeData>().catalog.display_name(body.obj)))?;
    let t = Throw {
        mix: l.mix,
        radius_m: radius,
        place: aim.centre.offset_m(start),
        velocity_ms: velocity,
        surface_temperature_k: tune::equilibrium_temperature(lighting.map_or(0.0, |l| l.heat as f64)),
    };
    let msg = throw_at(world, body, lighting, &t, anchor)?;
    Ok(format!(
        "{msg}; it starts {:.0} km ahead of the camera, {:.0} km from the centre of what it is aimed at (radius {:.0} km)",
        (start - camera).length() / 1000.0,
        start.length() / 1000.0,
        aim.radius_m / 1000.0
    ))
}

/// The target's catalog place this frame (its collision's anchor) and what a throw at it aims at: its collision's main
/// body as drawn, or the body itself when it is in none.
pub fn aim_at(world: &mut World, body: &SystemBody) -> (UPos, Aim) {
    let anchor = Ephemeris::new(&world.resource::<SeData>().catalog).position(body.obj, world.resource::<SimTime>().jd);
    let aim = world.resource_mut::<ThrowWorlds>().aim(body.obj, anchor).unwrap_or_else(|| Aim::of(body));
    (anchor, aim)
}

/// Throws `t` at `body` (its catalog place `anchor`): into its collision, or a new one made from the catalog.
pub fn throw_at(world: &mut World, body: &SystemBody, lighting: Option<&BodyLighting>, t: &Throw, anchor: UPos) -> Result<String, String> {
    let sim = world.resource::<SimTime>().clone();
    let spec = if world.resource::<ThrowWorlds>().contains(body.obj) {
        None
    } else {
        Some(TargetSpec::from_catalog(world.resource::<SeData>(), sim.jd, body, lighting)?)
    };
    let speed = if sim.paused || !(sim.rate > 0.0) { 0.0 } else { sim.rate };
    world.resource_mut::<ThrowWorlds>().throw(body.obj, spec.as_ref(), t, speed, anchor)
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
        // The start, 3 radii ahead, one radius clear of Earth: the camera at R + 5r = 106,371 km, 91,371 km further.
        assert_eq!(plan(camera, DVec3::ZERO, 2.0e7, 1.0e4, EARTH_M), Err(Refusal::TooClose { beyond: true, back_km: 91371.0 }));
        let back = DVec3::new(0.0, 0.0, 1.5e7 + 9.1371e7);
        let (start, v) = plan(back, DVec3::ZERO, 2.0e7, 1.0e4, EARTH_M).unwrap();
        assert!((start.length() - (EARTH_M + 4.0e7)).abs() < 1.0e3, "{start}");
        assert!((v - DVec3::new(0.0, 0.0, -1.0e4)).length() < 1e-9);
        // Touching from a camera outside: a 2,000 km rock from 10,000 km starts 4,000 km from the centre, inside.
        let e = plan(DVec3::new(1.0e7, 0.0, 0.0), DVec3::ZERO, 1.0e6, 1.0e4, EARTH_M).unwrap_err();
        assert_eq!(e, Refusal::TooClose { beyond: false, back_km: 1371.0 });
        assert_eq!(e.words("rock", "Earth"), "the rock would start touching or inside Earth: back away 1371 km");
        // Clear: 3 radii ahead of the camera, on the line to the aimed point, here a spot on the surface, at the speed.
        let aimed = DVec3::new(0.0, EARTH_M, 0.0);
        let camera = DVec3::new(0.0, 6.0e7, 1.0e7);
        let (start, v) = plan(camera, aimed, 1.0e5, 2.0e4, EARTH_M).unwrap();
        let dir = (aimed - camera).normalize();
        assert!(((start - camera).length() - 3.0e5).abs() < 1e-6 && (start - camera).normalize().dot(dir) > 1.0 - 1e-12);
        assert!((v - dir * 2.0e4).length() < 1e-9);
        assert_eq!(plan(aimed, aimed, 1.0e5, 1.0e4, EARTH_M), Err(Refusal::AtAim));
        // Out of range: faster than light.
        assert!(matches!(plan(camera, aimed, 1.0e5, 3.0e8, EARTH_M), Err(Refusal::Range(e)) if e.contains("light")));
    }
}
