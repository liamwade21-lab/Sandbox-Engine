//! A throw from the camera at an aimed point: the one way the `throw rock|iron|ice` dev command (`dev.rs`) and the
//! panel's click (`click.rs`) make a throw, with the same refusals and messages. The body starts
//! [`tune::SPAWN_RADII`] of its radii ahead of the camera on the line to the aimed point and flies straight at it at the
//! set speed, relative to the body aimed at (the spec's "The click"). [`plan`] and [`clear_of`] are the pure part, which
//! the panel's hover also asks every frame (the red crosshair, the back-away distance, the path preview's start).
//!
//! One instant, one frame: a throw is worked out as the camera's place RELATIVE TO the body aimed at, both as the
//! player sees them drawn ([`Planned`]), and that relative start and velocity are what the world gets, from its main
//! body, whenever its next frame runs. The click throws exactly the plan the panel showed; the dev command works its plan
//! out the same way when it runs. The target's catalog place (the anchor) only converts between the two and cancels out.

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
    /// The start would touch, lie inside or lie behind another body of the target's collision (a thrown body, a big
    /// fragment): back away so many km along the line.
    Crowded { back_km: f64 },
    /// A star: the physics cannot make one yet (P7).
    Star,
}

impl Refusal {
    /// The refusal in words, `what` being the thrown body's kind and `target` the target's name.
    pub fn words(&self, what: &str, target: &str) -> String {
        match self {
            Refusal::Range(e) => e.clone(),
            Refusal::TooClose { beyond: true, back_km } => format!("the {what} would start beyond the aimed point: back away {back_km:.0} km"),
            Refusal::TooClose { beyond: false, back_km } => format!("the {what} would start touching or inside {target}: back away {back_km:.0} km"),
            Refusal::AtAim => format!("the {what} would start at the aimed point: the camera is there"),
            Refusal::Crowded { back_km } => {
                format!("the {what} would start touching, inside or behind another body of {target}'s collision: back away {back_km:.0} km")
            }
            Refusal::Star => "Stars can't be thrown at yet.".to_string(),
        }
    }
}

/// A throw worked out: the camera, where the body starts and its velocity, all from the centre of the body aimed at as
/// drawn, and relative to it (m, m/s, SE's axes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Planned {
    pub camera: DVec3,
    pub start: DVec3,
    pub velocity: DVec3,
}

impl Planned {
    /// The same throw from another centre, this one's centre being `by` from it.
    pub fn from_centre(self, by: DVec3) -> Planned {
        Planned { camera: self.camera + by, start: self.start + by, ..self }
    }
}

/// A throw from `camera` at `aimed` (both from the centre of the body aimed at, whose largest semi-axis is
/// `body_radius_m`) of a body of radius `radius_m` at `speed_ms`. Refused when a number is out of range (the camera's
/// distance standing for the start's), or the start would touch the body, lie inside it or beyond the aimed point, with
/// how far to back away along the line: to where the start is [`tune::SPAWN_CLEAR_RADII`] of its radii clear of the
/// body.
pub fn plan(camera: DVec3, aimed: DVec3, radius_m: f64, speed_ms: f64, body_radius_m: f64) -> Result<Planned, Refusal> {
    let velocity = (aimed - camera).normalize_or_zero() * speed_ms;
    check_throw(radius_m, camera, velocity).map_err(Refusal::Range)?;
    let Some(dir) = (aimed - camera).try_normalize() else { return Err(Refusal::AtAim) };
    let ahead = tune::SPAWN_RADII * radius_m;
    let start = camera + dir * ahead;
    let beyond = (aimed - camera).length() < ahead;
    if start.length() > body_radius_m + radius_m && !beyond {
        return Ok(Planned { camera, start, velocity });
    }
    let clear = body_radius_m + radius_m * (1.0 + tune::SPAWN_CLEAR_RADII);
    Err(Refusal::TooClose { beyond, back_km: back_away_km(start, dir, clear) })
}

/// Whether the throw `p` (of a body of `radius_m`) starts clear of the collision's other bodies (`others`: their
/// centres from the same centre as `p`, and their radii): touching none, inside none, and none between the camera and
/// the start (the body would start behind it). Else refused with how far to back away along the line: to where the
/// start is [`tune::SPAWN_CLEAR_RADII`] of its radii clear of each of them.
pub fn clear_of(p: &Planned, radius_m: f64, others: &[(DVec3, f64)]) -> Result<(), Refusal> {
    let to_start = p.start - p.camera;
    let (dir, length) = (to_start.normalize_or_zero(), to_start.length());
    let mut back: Option<f64> = None;
    for &(c, r) in others {
        let touches = (p.start - c).length() <= r + radius_m;
        let along = (c - p.camera).dot(dir);
        let behind = along > 0.0 && along < length && (c - p.camera - dir * along).length() < r + radius_m;
        if touches || behind {
            let b = back_away_km(p.start - c, dir, r + radius_m * (1.0 + tune::SPAWN_CLEAR_RADII));
            back = Some(back.map_or(b, |x: f64| x.max(b)));
        }
    }
    back.map_or(Ok(()), |back_km| Err(Refusal::Crowded { back_km }))
}

/// How far (whole km, rounded up) to back the camera away along `dir` so that a start at `start` (from a body's centre)
/// comes to `clear` from that centre on the near side (the larger root of |start - s dir| = clear).
fn back_away_km(start: DVec3, dir: DVec3, clear: f64) -> f64 {
    let along = start.dot(dir);
    let back = along + (along * along - start.length_squared() + clear * clear).max(0.0).sqrt();
    (back / 1000.0).ceil()
}

/// The body `obj` of the active system as SE draws it now, with its lighting.
pub fn target_body(world: &mut World, obj: ObjectRef) -> Result<(SystemBody, Option<BodyLighting>), String> {
    let mut q = world.query::<(&SystemBody, Option<&BodyLighting>)>();
    let found = q.iter(world).find(|(b, _)| b.obj == obj).map(|(b, l)| (b.clone(), l.copied()));
    found.ok_or_else(|| format!("'{}' is not a body or star of the active star system", world.resource::<SeData>().catalog.display_name(obj)))
}

/// The dev command's throw of `l` from the camera at `spot` on `body`: its plan worked out now from the camera and the
/// body as drawn, then thrown as [`throw_planned`] throws. Logs what happened (`throw: ...`, or `throw: refused: ...`).
pub fn throw_from_camera(world: &mut World, l: &Launch, body: &SystemBody, lighting: Option<&BodyLighting>, spot: Spot) -> Result<String, String> {
    logged(plan_from_camera(world, l, body, spot).and_then(|p| launch(world, l, body, lighting, &p)))
}

/// Throws `l` at `body` as planned (`p`: from the centre of its collision's main body as drawn, or of the body itself
/// when it is in none): into its collision, or a new one made from the catalog. Logs what happened and returns it in
/// words: the panel shows a refusal.
pub fn throw_planned(world: &mut World, l: &Launch, body: &SystemBody, lighting: Option<&BodyLighting>, p: &Planned) -> Result<String, String> {
    logged(launch(world, l, body, lighting, p))
}

fn logged(result: Result<String, String>) -> Result<String, String> {
    match &result {
        Ok(msg) => info!("throw: {msg}"),
        Err(e) => warn!("throw: refused: {e}"),
    }
    result
}

/// The plan of a throw of `l` from the camera at `spot` on `body`, from the camera and what it aims at (its collision's
/// main body, or the body) as they are drawn now.
fn plan_from_camera(world: &mut World, l: &Launch, body: &SystemBody, spot: Spot) -> Result<Planned, String> {
    let name = world.resource::<SeData>().catalog.display_name(body.obj).to_string();
    let what = mix_name(l.mix);
    if body.star {
        return Err(Refusal::Star.words(what, &name));
    }
    let aim = drawn_aim(world, body);
    let aimed = match spot {
        Spot::Centre => DVec3::ZERO,
        Spot::LatLon(lat, lon) => aim.orient * (frames::surface_dir(lat, lon) * aim.shape * aim.radius_m),
        Spot::Place(p) => p.delta_m(aim.centre),
    };
    let camera = world.resource::<FlyCamera>().pos.delta_m(aim.centre);
    plan(camera, aimed, l.diam_km * 500.0, l.speed_kms * 1000.0, aim.radius_m * aim.shape.max_element()).map_err(|r| r.words(what, &name))
}

/// Throws as planned: refused as a star, or when the start would touch, lie inside or behind another body of the
/// collision ([`clear_of`]; the main body was checked by the plan, and the world checks every body again).
fn launch(world: &mut World, l: &Launch, body: &SystemBody, lighting: Option<&BodyLighting>, p: &Planned) -> Result<String, String> {
    let name = world.resource::<SeData>().catalog.display_name(body.obj).to_string();
    let what = mix_name(l.mix);
    if body.star {
        return Err(Refusal::Star.words(what, &name));
    }
    let radius = l.diam_km * 500.0;
    clear_of(p, radius, &world.resource::<ThrowWorlds>().others_round(body.obj)).map_err(|r| r.words(what, &name))?;
    let (anchor, centre) = world_frame(world, body);
    let t = Throw {
        mix: l.mix,
        radius_m: radius,
        place: centre.offset_m(p.start),
        velocity_ms: p.velocity,
        surface_temperature_k: tune::equilibrium_temperature(lighting.map_or(0.0, |l| l.heat as f64)),
    };
    let msg = throw_at(world, body, lighting, &t, anchor)?;
    let aim_radius = drawn_aim(world, body).radius_m;
    Ok(format!(
        "{msg}; it starts {:.3} km ahead of the camera, {:.3} km from the centre of what it is aimed at (radius {:.0} km)",
        (p.start - p.camera).length() / 1000.0,
        p.start.length() / 1000.0,
        aim_radius / 1000.0
    ))
}

/// What a throw at `body` aims at as drawn now: its collision's main body, or the body itself when it is in none.
fn drawn_aim(world: &mut World, body: &SystemBody) -> Aim {
    let anchor = anchor_of(world, body.obj);
    world.resource_mut::<ThrowWorlds>().aim(body.obj, anchor).unwrap_or_else(|| Aim::of(body))
}

/// The target's catalog place this frame (its collision's anchor).
fn anchor_of(world: &World, obj: ObjectRef) -> UPos {
    Ephemeris::new(&world.resource::<SeData>().catalog).position(obj, world.resource::<SimTime>().jd)
}

/// The anchor of `body` and the centre a throw's place is given from so that its world gets the start relative to its
/// main body exactly (`ThrowWorlds::frame_centre`).
pub fn world_frame(world: &mut World, body: &SystemBody) -> (UPos, UPos) {
    let anchor = anchor_of(world, body.obj);
    (anchor, world.resource_mut::<ThrowWorlds>().frame_centre(body.obj, anchor))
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
        let p = plan(back, DVec3::ZERO, 2.0e7, 1.0e4, EARTH_M).unwrap();
        assert!((p.start.length() - (EARTH_M + 4.0e7)).abs() < 1.0e3, "{}", p.start);
        assert!((p.velocity - DVec3::new(0.0, 0.0, -1.0e4)).length() < 1e-9 && p.camera == back);
        // Touching from a camera outside: a 2,000 km rock from 10,000 km starts 4,000 km from the centre, inside.
        let e = plan(DVec3::new(1.0e7, 0.0, 0.0), DVec3::ZERO, 1.0e6, 1.0e4, EARTH_M).unwrap_err();
        assert_eq!(e, Refusal::TooClose { beyond: false, back_km: 1371.0 });
        assert_eq!(e.words("rock", "Earth"), "the rock would start touching or inside Earth: back away 1371 km");
        // Clear: 3 radii ahead of the camera, on the line to the aimed point, here a spot on the surface, at the speed.
        let aimed = DVec3::new(0.0, EARTH_M, 0.0);
        let camera = DVec3::new(0.0, 6.0e7, 1.0e7);
        let p = plan(camera, aimed, 1.0e5, 2.0e4, EARTH_M).unwrap();
        let dir = (aimed - camera).normalize();
        assert!(((p.start - camera).length() - 3.0e5).abs() < 1e-6 && (p.start - camera).normalize().dot(dir) > 1.0 - 1e-12);
        assert!((p.velocity - dir * 2.0e4).length() < 1e-9);
        assert_eq!(plan(aimed, aimed, 1.0e5, 1.0e4, EARTH_M), Err(Refusal::AtAim));
        // Out of range: faster than light.
        assert!(matches!(plan(camera, aimed, 1.0e5, 3.0e8, EARTH_M), Err(Refusal::Range(e)) if e.contains("light")));
        assert_eq!(Refusal::Star.words("rock", "Sun"), "Stars can't be thrown at yet.");
    }

    /// The reviewer's ten quick clicks: the first rock sits where the next would start, so each of those is refused with
    /// how far to back away; a body between the camera and the start (the start behind it) is refused too, one off the
    /// line or past the start is not.
    #[test]
    fn a_start_touching_or_behind_another_body_is_refused() {
        let camera = DVec3::new(0.0, 0.0, 6.0e7);
        let p = plan(camera, DVec3::ZERO, 5.0e3, 1.0e4, EARTH_M).unwrap();
        assert_eq!(clear_of(&p, 5.0e3, &[]), Ok(()));
        // The first rock where this one starts: back away until this start is a radius clear of it, 15 km.
        let e = clear_of(&p, 5.0e3, &[(p.start, 5.0e3)]).unwrap_err();
        assert_eq!(e, Refusal::Crowded { back_km: 15.0 });
        assert!(e.words("rock", "Earth").contains("another body of Earth's collision: back away 15 km"));
        // A 1 km fragment half way between the camera and the start: the rock would start behind it.
        let between = (camera + p.start) * 0.5;
        assert!(clear_of(&p, 5.0e3, &[(between, 1.0e3)]).is_err());
        // Off the line by more than both radii, or ahead of the start (in the rock's way, a target): clear.
        assert_eq!(clear_of(&p, 5.0e3, &[(between + DVec3::new(6.1e3, 0.0, 0.0), 1.0e3)]), Ok(()));
        assert_eq!(clear_of(&p, 5.0e3, &[(p.start - DVec3::new(0.0, 0.0, 2.0e4), 1.0e3)]), Ok(()));
        // The same plan seen from another centre (a thrown body's, its main body's) keeps its geometry.
        let q = p.from_centre(DVec3::new(1.0e6, 0.0, 0.0));
        assert_eq!((q.start - q.camera, q.velocity), (p.start - p.camera, p.velocity));
    }
}
