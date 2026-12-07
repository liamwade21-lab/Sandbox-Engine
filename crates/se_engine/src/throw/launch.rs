//! A throw from the camera at an aimed point: the one way the `throw KIND` dev command (`dev.rs`) and the panel's click
//! (`click.rs`) make a throw, with the same refusals and messages. The body starts [`tune::SPAWN_RADII`] of its radii
//! ahead of the camera on the line to the aimed point and flies straight at it at the set speed, relative to the body
//! aimed at (the spec's "The click"). [`plan`] and [`clear_of`] are the pure part, which the panel's hover also asks
//! every frame (the red crosshair, the back-away distance, the path preview's start). A star-like body's radius is the
//! one it will have: [`made_size`] makes it from the stream its throw will draw from.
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
use se_core::usim::rng::NRandom;
use se_core::usim::{self, RockMix, StarKind};

use super::panel::distance;
use super::worlds::{Aim, Make, TargetSpec, Throw, ThrowWorlds, check_throw, make_star, rock_noun, star_name};
use super::{RecordId, frames, thrown_planets, tune};
use crate::camera::FlyCamera;
use crate::data::SeData;
use crate::system::{BodyLighting, SystemBody};
use crate::universe::SimTime;

/// `throw rocktemp K|off` (a test aid, `mod.rs`): every rock thrown from the camera starts at this surface temperature
/// (K) instead of the equilibrium under its sun, to see a hot body light its neighbours (`lights.rs`).
#[derive(Resource, Default)]
pub struct RockTemperature(pub Option<f32>);

/// What kind of body is thrown: a rock of a mix, or a star-like body (the panel's Rock and Stars rows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Rock(RockMix),
    Star(StarKind),
}

impl Pick {
    /// Its kind in words ("rock", "iron ball", "white dwarf").
    pub fn name(self) -> &'static str {
        match self {
            Pick::Rock(mix) => rock_noun(mix),
            Pick::Star(kind) => star_name(kind),
        }
    }

    /// The range of its size: a rock's diameter (km), a star-like body's mass (solar masses).
    pub fn size_range(self) -> (f64, f64) {
        match self {
            Pick::Rock(_) => tune::SIZE_KM,
            Pick::Star(kind) => tune::star_mass_range_suns(kind),
        }
    }

    /// The dev command's word for it (`throw KIND`, `throw ui KIND`).
    pub fn parse(word: &str) -> Option<Pick> {
        Some(match word {
            "rock" => Pick::Rock(RockMix::Rock),
            "iron" => Pick::Rock(RockMix::Iron),
            "ice" => Pick::Rock(RockMix::Ice),
            "star" => Pick::Star(StarKind::Star),
            "whitedwarf" => Pick::Star(StarKind::WhiteDwarf),
            "neutron" => Pick::Star(StarKind::NeutronStar),
            "blackhole" => Pick::Star(StarKind::BlackHole),
            _ => return None,
        })
    }
}

/// What is thrown: its kind, its size (a rock's diameter in km, a star-like body's mass in solar masses) and its speed
/// relative to the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Launch {
    pub pick: Pick,
    pub size: f64,
    pub speed_kms: f64,
}

impl Launch {
    /// What the throw makes.
    pub fn make(&self) -> Make {
        match self.pick {
            Pick::Rock(mix) => Make::Rock(mix, self.size * 500.0),
            Pick::Star(kind) => Make::Star(kind, self.size * tune::US_SOLAR_MASS_KG),
        }
    }

    /// Its size in words: "3,475 km", "1.4 solar masses".
    pub fn size_words(&self) -> String {
        match self.pick {
            Pick::Rock(_) => format!("{} km", super::panel::thousands(self.size)),
            Pick::Star(_) => format!("{} solar masses", super::panel::significant(self.size)),
        }
    }
}

/// The radius (m) and mass (kg) of what `make` makes when thrown at a target whose thread stream is `thread`
/// (`ThrowWorlds::thread_stream`): a rock's radius and the mass the core gives it; a star-like body as `make_star`
/// makes it from a copy of the stream, which is what its throw will make. `Err`: it cannot be made (the words say why).
pub fn made_size(make: Make, mut thread: NRandom) -> Result<(f64, f64), String> {
    match make {
        Make::Rock(mix, r) => usim::rock(r, mix, true, None).map(|b| (r, b.mass.value)).map_err(|e| format!("the {} cannot be made: {e}", rock_noun(mix))),
        Make::Star(kind, m) => make_star(kind, m, &mut thread).map(|b| (b.radius.value, b.mass.value)),
    }
}

/// The thread stream a throw at `obj` draws from now (its collision's, or a new one's).
pub fn thread_for(worlds: &ThrowWorlds, data: &SeData, obj: ObjectRef) -> NRandom {
    let name = RecordId::of(&data.catalog, obj).map(|r| r.name).unwrap_or_default();
    worlds.thread_stream(obj, &name)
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
    /// The start would touch the target, lie inside it (or the camera is in it) or past the aimed point: back away so
    /// many km along the line.
    TooClose { beyond: bool, back_km: f64 },
    /// The camera is at the aimed point.
    AtAim,
    /// The start would touch, lie inside or lie behind another body of the target's collision (a thrown body, a big
    /// fragment): back away so many km along the line.
    Crowded { back_km: f64 },
    /// The body cannot be made (a mass outside its kind's range, the physics refusing every age drawn): why.
    Unmade(String),
}

impl Refusal {
    /// The refusal in words, `what` being the thrown body's kind, `target` the name of what is aimed at and `collision`
    /// the name of the collision's target (the same for a catalog body; for a thrown body, the body it was thrown at).
    pub fn words(&self, what: &str, target: &str, collision: &str) -> String {
        let back = |km: f64| distance(km * 1000.0);
        match self {
            Refusal::Range(e) => e.clone(),
            Refusal::TooClose { beyond: true, back_km } => format!("the {what} would start past the point you aimed at: back away {}", back(*back_km)),
            Refusal::TooClose { beyond: false, back_km } => format!("the {what} would start touching or inside {target}: back away {}", back(*back_km)),
            Refusal::AtAim => format!("the {what} would start at the point you aimed at: the camera is there"),
            Refusal::Crowded { back_km } => {
                format!("the {what} would start touching, inside or behind another body of {collision}'s collision: back away {}", back(*back_km))
            }
            Refusal::Unmade(e) => e.clone(),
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
/// main body, or the body) as they are drawn now, with the radius the thrown body will have.
fn plan_from_camera(world: &mut World, l: &Launch, body: &SystemBody, spot: Spot) -> Result<Planned, String> {
    let name = world.resource::<SeData>().catalog.display_name(body.obj).to_string();
    let what = l.pick.name();
    let thread = thread_for(world.resource::<ThrowWorlds>(), world.resource::<SeData>(), body.obj);
    let (radius, _) = made_size(l.make(), thread)?;
    let aim = drawn_aim(world, body);
    let aimed = match spot {
        Spot::Centre => DVec3::ZERO,
        Spot::LatLon(lat, lon) => aim.orient * (frames::surface_dir(lat, lon) * aim.shape * aim.radius_m),
        Spot::Place(p) => p.delta_m(aim.centre),
    };
    let camera = world.resource::<FlyCamera>().pos.delta_m(aim.centre);
    plan(camera, aimed, radius, l.speed_kms * 1000.0, aim.radius_m * aim.shape.max_element()).map_err(|r| r.words(what, &name, &name))
}

/// Throws as planned: refused when the body cannot be made, or the start would touch, lie inside or behind another body
/// of the collision ([`clear_of`]; the main body was checked by the plan, and the world checks every body again).
fn launch(world: &mut World, l: &Launch, body: &SystemBody, lighting: Option<&BodyLighting>, p: &Planned) -> Result<String, String> {
    let started = std::time::Instant::now();
    let name = world.resource::<SeData>().catalog.display_name(body.obj).to_string();
    let what = l.pick.name();
    let thread = thread_for(world.resource::<ThrowWorlds>(), world.resource::<SeData>(), body.obj);
    let (radius, _) = made_size(l.make(), thread)?;
    clear_of(p, radius, &world.resource::<ThrowWorlds>().others_round(body.obj)).map_err(|r| r.words(what, &name, &name))?;
    let (anchor, centre) = world_frame(world, body);
    let t = Throw {
        make: l.make(),
        place: centre.offset_m(p.start),
        velocity_ms: p.velocity,
        surface_temperature_k: world.resource::<RockTemperature>().0.unwrap_or_else(|| tune::equilibrium_temperature(lighting.map_or(0.0, |l| l.heat as f64))),
    };
    let msg = throw_at(world, body, lighting, &t, anchor)?;
    let aim_radius = drawn_aim(world, body).radius_m;
    Ok(format!(
        "{msg}; it starts {:.3} km ahead of the camera, {:.3} km from the centre of what it is aimed at (radius {:.0} km); thrown in {:.2} ms",
        (p.start - p.camera).length() / 1000.0,
        p.start.length() / 1000.0,
        aim_radius / 1000.0,
        started.elapsed().as_secs_f64() * 1000.0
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

/// Throws `t` at `body` (its catalog place `anchor`): into its collision, or a new one made from the catalog. A thrown
/// planet is never a target of its own: a throw at one is a throw into its collision (`thrown_planets::throw_target`; `t`
/// is a place of the game, so it starts where it was asked to).
pub fn throw_at(world: &mut World, body: &SystemBody, lighting: Option<&BodyLighting>, t: &Throw, anchor: UPos) -> Result<String, String> {
    let target = thrown_planets::throw_target(world.resource(), world.resource(), body.obj)?;
    if target != body.obj {
        let (body, lighting) = target_body(world, target)?;
        let anchor = anchor_of(world, target);
        return throw_at(world, &body, lighting.as_ref(), t, anchor);
    }
    let sim = world.resource::<SimTime>().clone();
    let started = std::time::Instant::now();
    let spec = if world.resource::<ThrowWorlds>().contains(body.obj) {
        None
    } else {
        Some(TargetSpec::from_catalog(world.resource::<SeData>(), sim.jd, body, lighting)?)
    };
    let spec_ms = started.elapsed().as_secs_f64() * 1000.0;
    let speed = if sim.paused || !(sim.rate > 0.0) { 0.0 } else { sim.rate };
    let msg = world.resource_mut::<ThrowWorlds>().throw(body.obj, spec.as_ref(), t, speed, anchor)?;
    let world_ms = started.elapsed().as_secs_f64() * 1000.0 - spec_ms;
    // A rock is a body of the system from this frame on.
    thrown_planets::made(world, body.obj, t);
    Ok(format!("{msg} (the target's record {spec_ms:.2} ms, the world's part {world_ms:.2} ms)"))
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
        assert_eq!(e.words("rock", "Earth", "Earth"), "the rock would start touching or inside Earth: back away 1,371 km");
        // The panel's words: separators and a sensible unit, "an iron ball", "past the point you aimed at".
        let far = Refusal::TooClose { beyond: true, back_km: 3_048_286.0 };
        assert_eq!(far.words(Pick::Rock(RockMix::Iron).name(), "Earth", "Earth"), "the iron ball would start past the point you aimed at: back away 3,048,286 km");
        let au = Refusal::Crowded { back_km: 1.0e9 };
        assert!(au.words("rock", "Earth", "Earth").ends_with("back away 6.6846 AU"), "{}", au.words("rock", "Earth", "Earth"));
        assert_eq!(super::super::worlds::with_article(Pick::Rock(RockMix::Ice).name()), "an ice ball");
        assert_eq!(super::super::worlds::with_article(Pick::Star(StarKind::WhiteDwarf).name()), "a white dwarf");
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
    }

    /// The size a throw will have: a rock's own radius; a star-like body's as its throw makes it from the same stream (a
    /// copy, so asking changes nothing), refused outside its kind's range with why.
    #[test]
    fn a_throws_size_is_the_made_bodys() {
        let thread = super::super::worlds::thread_stream("Earth");
        let (r, m) = made_size(Launch { pick: Pick::Rock(RockMix::Iron), size: 100.0, speed_kms: 10.0 }.make(), thread).unwrap();
        assert!(r == 5.0e4 && m > 1.0e18, "{r} {m}");
        let sun = Launch { pick: Pick::Star(StarKind::Star), size: 1.0, speed_kms: 10.0 };
        let (r, m) = made_size(sun.make(), thread).unwrap();
        let mut copy = thread;
        let made = make_star(StarKind::Star, tune::US_SOLAR_MASS_KG, &mut copy).unwrap();
        assert_eq!((r, m), (made.radius.value, made.mass.value));
        assert!(r > 5.0e8 && r < 2.0e9, "{r}");
        let e = made_size(Launch { size: 0.05, ..sun }.make(), thread).unwrap_err();
        assert!(e.contains("0.08 to 10.99 solar masses"), "{e}");
        assert_eq!(Pick::parse("whitedwarf"), Some(Pick::Star(StarKind::WhiteDwarf)));
        assert_eq!(Pick::parse("wd"), None);
        assert_eq!(sun.size_words(), "1.0 solar masses");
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
        assert!(e.words("rock", "Earth", "Earth").contains("another body of Earth's collision: back away 15 km"));
        // Aimed at a thrown body: the collision is named by its target (the review's "another body of a thrown body at
        // Earth's collision").
        assert_eq!(
            e.words("rock", "a thrown body at Earth", "Earth"),
            "the rock would start touching, inside or behind another body of Earth's collision: back away 15 km"
        );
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
