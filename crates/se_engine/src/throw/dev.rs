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
//!   throw star|whitedwarf|neutron|blackhole MASS_SUNS SPEED_KMS [TARGET [LAT LON]]   the same for a star-like body of
//!                                        that mass (P7b-game; refused outside the panel's range for its kind)
//!   throw place KIND SIZE X Y Z VX VY VZ [TARGET]   at an exact place and velocity relative to the target's main
//!                                        body, the target or what swallowed it (m, m/s); SIZE a rock's diameter (km)
//!                                        or a star-like body's mass (solar masses)
//!   throw reset [TARGET]                 ends one collision or all
//!   throw state                          logs every collision, and each star-like body's kind, light and temperature
//!   throw maps                           logs each thrown body's own height maps (its tile's seed and its look)
//!   throw trace FILE | off               appends one row per world body per frame (the recordings' `frames.csv`)
//!   throw quirks us|game                 the fixes collisions started afterwards use
//!   throw suns on|off                    whether collisions started afterwards get the system's suns (on; off shows
//!                                        what they do: a planet then slowly cools)
//!   throw poison [TARGET]                the safety net's test: the collision's main body is given a velocity no world
//!                                        can hold, and the bridge must end the collision with one line
//! P3's arms test the panel without a mouse (`panel.rs`, `click.rs`):
//!   throw panel on|off                   opens or closes the panel (as its toolbar button does)
//!   throw ui KIND SIZE SPEED_KMS         sets the panel's choices (any KIND above, SIZE in the panel's range for it)
//!   throw aim X Y | off                  the cursor taken to be at that window point (logical px): the hover, the
//!                                        crosshair and the preview follow it
//!   throw click [MOVED_PX]               a press and release at the aimed point MOVED_PX apart (default 0: a short
//!                                        click; 4 or more is a drag), through the overlay's click rule
//! P9's arms (`sound.rs`, `shake.rs`):
//!   throw sound                          logs every collision sound this run started (clip, volume, pitch, distance)
//!   throw shake                          logs the last impact's shake (power, distance, strength, peak turn, decay)
//! `throw state` also logs the panel: open, the choices, the hover, its buttons' centres (for `uiclick X Y`).
//! A refused throw (a fifth target; a body that cannot be made; a start touching or inside the target or beyond the
//! aimed point, or touching, inside or behind another body of its collision, with how far to back away; a number not
//! finite or out of its range; not a body of the active system) changes nothing and says why in the log.

use std::collections::HashMap;

use bevy::math::DVec3;
use bevy::prelude::*;
use se_core::catalog::{Catalog, ObjectRef};
use se_core::ephemeris::Ephemeris;

use super::bridge::{ThrowTrace, ThrownBodies, ThrownStars, state_line};
use super::launch::{self, Launch, Pick, Spot};
use super::panel::{self, ThrowUi};
use super::worlds::{Kind, QuirkSet, Throw, ThrowWorlds, star_name};
use super::{BodyOverride, BodyOverrides, RecordId, StarLight, frames, thrown_planets, tune};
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
        [kind, size, speed, rest @ ..] if Pick::parse(kind).is_some() => throw_from_camera(world, kind, size, speed, rest),
        ["place", kind, size, x, y, z, vx, vy, vz, rest @ ..] => throw_place(world, kind, size, [x, y, z, vx, vy, vz], rest),
        ["reset", rest @ ..] => reset(world, &rest.join(" ")),
        ["state"] => log_state(world),
        ["maps"] => log_maps(world),
        ["panel", on @ ("on" | "off")] => {
            world.resource_mut::<crate::hud::HudState>().show_throw = *on == "on";
            info!("throw: panel {on}");
        }
        ["ui", kind, diam, speed] => set_choices(world, kind, diam, speed),
        ["aim", "off"] => {
            world.resource_mut::<ThrowUi>().aim_at = None;
            info!("throw: aim off (the cursor aims)");
        }
        ["aim", x, y] => match (x.parse::<f32>(), y.parse::<f32>()) {
            (Ok(x), Ok(y)) if x.is_finite() && y.is_finite() => {
                world.resource_mut::<ThrowUi>().aim_at = Some(Vec2::new(x, y));
                info!("throw: aim at ({x}, {y})");
            }
            _ => warn!("throw aim: bad arguments '{x} {y}' (X Y in window pixels, or off)"),
        },
        ["click", rest @ ..] => match rest.first().map_or(Ok(0.0), |m| m.parse::<f32>()) {
            Ok(moved) if moved >= 0.0 && rest.len() <= 1 => {
                let mut ui = world.resource_mut::<ThrowUi>();
                ui.test_click = Some(moved);
                info!("throw: click: a press and release {moved} px apart at {:?}", ui.aim_at);
            }
            _ => warn!("throw click: bad arguments '{}' ([MOVED_PX >= 0])", rest.join(" ")),
        },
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
        ["sound"] => super::sound::log_played(world),
        ["shake"] => super::shake::log_last(world),
        ["effects"] => log_effects(world),
        ["suns", on @ ("on" | "off")] => {
            world.resource_mut::<ThrowWorlds>().suns = *on == "on";
            info!("throw: collisions started from now on get {} (suns {on})", if *on == "on" { "the system's suns" } else { "no sun" });
        }
        ["quirks", q @ ("us" | "game")] => {
            let set = if *q == "us" { QuirkSet::Us } else { QuirkSet::Game };
            world.resource_mut::<ThrowWorlds>().quirks = set;
            info!("throw: collisions started from now on use the quirks '{}'", set.name());
        }
        _ => warn!(
            "throw: unknown command '{arg}' (rock|iron|ice DIAM_KM SPEED_KMS [TARGET [LAT LON]] | star|whitedwarf|neutron|blackhole MASS_SUNS SPEED_KMS [TARGET [LAT LON]] | \
             place KIND SIZE X Y Z VX VY VZ [TARGET] | reset [TARGET] | state | panel on|off | ui KIND SIZE SPEED_KMS | aim X Y|off | click [MOVED_PX] | trace FILE|off | quirks us|game | suns on|off | sound | shake | poison [TARGET] | override NAME scale S | ramp S0 S1 SECS | offset X Y Z | gone | \
             star LUM TEMP | override off | camera)"
        ),
    }
}

/// A throw's kind and size from the dev command's words: KIND (`Pick::parse`) and SIZE (a rock's diameter in km, a
/// star-like body's mass in solar masses), above 0 and finite (the range of a star kind is the making's to check).
fn launch_of(kind: &str, size: &str, speed_kms: f64) -> Option<Launch> {
    let (pick, size) = (Pick::parse(kind)?, size.parse::<f64>().ok()?);
    (size > 0.0 && size.is_finite()).then_some(Launch { pick, size, speed_kms })
}

/// The target a throw names (`name`, possibly empty for the selection) as SE draws it now, with its lighting; and, when
/// it names a thrown planet, that planet as drawn, the target being the collision it belongs to (a thrown planet is
/// never a target of its own: `thrown_planets.rs`).
fn target_of(world: &mut World, name: &str) -> Option<(SystemBody, Option<BodyLighting>, Option<SystemBody>)> {
    let obj = if name.is_empty() {
        world.resource::<FlyCamera>().selected
    } else {
        world.resource::<SeData>().catalog.find(name)
    };
    let Some(obj) = obj else {
        warn!("throw: refused: no target ('{name}' not found, or nothing selected)");
        return None;
    };
    let (target, planet) = if thrown_planets::is_planet(world, obj) {
        let words = world.resource::<SeData>().catalog.display_name(obj).to_string();
        let (Some(target), Ok((planet, _))) = (thrown_planets::collision_of(world, obj), launch::target_body(world, obj)) else {
            warn!("throw: refused: {words} is a thrown planet that is gone, or not in the system yet");
            return None;
        };
        info!("throw: {words} is a thrown planet: the throw joins its collision at {}", world.resource::<SeData>().catalog.display_name(target));
        (target, Some(planet))
    } else {
        (obj, None)
    };
    let (body, lighting) = launch::target_body(world, target).map_err(|e| warn!("throw: refused: {e}")).ok()?;
    Some((body, lighting, planet))
}

/// `throw KIND SIZE SPEED_KMS [TARGET [LAT LON]]`: from 3 of its radii ahead of the camera, straight at the centre of the
/// target's main body (the target, or what swallowed it) or at the spot at LAT LON on its surface, at SPEED_KMS relative
/// to it (`launch::throw_from_camera`, which the panel's click uses too).
fn throw_from_camera(world: &mut World, kind: &str, size: &str, speed: &str, rest: &[&str]) {
    let bad = || warn!("throw {kind}: bad arguments '{size} {speed} {}' (SIZE > 0, SPEED_KMS >= 0 [TARGET [LAT LON]])", rest.join(" "));
    let Some(l) = speed.parse::<f64>().ok().filter(|s| *s >= 0.0 && s.is_finite()).and_then(|s| launch_of(kind, size, s)) else { return bad() };
    // A trailing pair of numbers after a name is a spot; both must be finite.
    let spot = match rest {
        [.., lat, lon] if rest.len() >= 3 => lat.parse::<f64>().ok().zip(lon.parse::<f64>().ok()),
        _ => None,
    };
    if spot.is_some_and(|(lat, lon)| !(lat.is_finite() && lon.is_finite())) {
        return bad();
    }
    let name = rest[..rest.len() - if spot.is_some() { 2 } else { 0 }].join(" ");
    let Some((body, lighting, planet)) = target_of(world, &name) else { return };
    let spot = match (planet, spot) {
        // At a thrown planet: its centre or the spot of its surface, as places in its collision.
        (Some(p), Some((lat, lon))) => Spot::Place(p.pos.offset_m(p.orient * (frames::surface_dir(lat, lon) * p.shape * p.radius_m))),
        (Some(p), None) => Spot::Place(p.pos),
        (None, s) => s.map_or(Spot::Centre, |(lat, lon)| Spot::LatLon(lat, lon)),
    };
    let _ = launch::throw_from_camera(world, &l, &body, lighting.as_ref(), spot);
}

/// `throw place KIND SIZE X Y Z VX VY VZ [TARGET]`: at an exact place and velocity relative to the target's main body
/// (m, m/s); a thrown planet named joins its collision, the place and velocity relative to that collision's main body.
fn throw_place(world: &mut World, kind: &str, size: &str, nums: [&&str; 6], rest: &[&str]) {
    let parsed: Vec<f64> = nums.iter().filter_map(|s| s.parse().ok()).filter(|v: &f64| v.is_finite()).collect();
    let bad = || warn!("throw place: bad arguments '{kind} {size} {}' (KIND SIZE > 0, X Y Z VX VY VZ finite [TARGET])", nums.map(|s| *s).join(" "));
    let (Some(l), [x, y, z, vx, vy, vz]) = (launch_of(kind, size, 0.0), parsed.as_slice()) else { return bad() };
    // (The ranges, `worlds::check_throw`, are checked by the world, once the body is made and its radius known.)
    let (place, velocity) = (DVec3::new(*x, *y, *z), DVec3::new(*vx, *vy, *vz));
    let Some((body, lighting, _)) = target_of(world, &rest.join(" ")) else { return };
    // From the main body: the world gets `place` relative to it exactly (`launch::world_frame`).
    let (anchor, centre) = launch::world_frame(world, &body);
    let t = Throw {
        make: l.make(),
        place: centre.offset_m(place),
        velocity_ms: velocity,
        surface_temperature_k: tune::equilibrium_temperature(lighting.map_or(0.0, |l| l.heat as f64)),
    };
    match launch::throw_at(world, &body, lighting.as_ref(), &t, anchor) {
        Ok(msg) => info!("throw: {msg}"),
        Err(e) => warn!("throw: refused: {e}"),
    }
}

/// `throw poison [TARGET]`: the safety net's test hook ([`ThrowWorlds::poison`]); a thrown planet names its collision.
fn poison(world: &mut World, name: &str) {
    let Some(obj) = (if name.is_empty() { world.resource::<FlyCamera>().selected } else { world.resource::<SeData>().catalog.find(name) }) else {
        warn!("throw: poison: no target ('{name}' not found, or nothing selected)");
        return;
    };
    let obj = thrown_planets::collision_of(world, obj).unwrap_or(obj);
    match world.resource_mut::<ThrowWorlds>().poison(obj) {
        Ok(msg) => info!("throw: poison: {msg}"),
        Err(e) => warn!("throw: poison: refused: {e}"),
    }
}

/// `throw reset [TARGET]` (a thrown planet names its collision).
fn reset(world: &mut World, name: &str) {
    let target = if name.is_empty() {
        None
    } else {
        match world.resource::<SeData>().catalog.find(name) {
            Some(o) => Some(thrown_planets::collision_of(world, o).unwrap_or(o)),
            None => {
                warn!("throw: reset: '{name}' not found");
                return;
            }
        }
    };
    let names = world.resource_scope(|world, mut worlds: Mut<ThrowWorlds>| worlds.reset(target, &mut world.resource_mut::<BodyOverrides>()));
    info!("throw: reset: {} collisions ended{}{}", names.len(), if names.is_empty() { "" } else { ": " }, names.join(", "));
}

/// `throw ui KIND SIZE SPEED_KMS`: the panel's choices, in the panel's ranges (SIZE a rock's diameter in km, a star-like
/// body's mass in solar masses).
fn set_choices(world: &mut World, kind: &str, size: &str, speed: &str) {
    let speed_kms = speed.parse::<f64>().ok().filter(|s| (0.0..=tune::SPEED_TYPED_MAX_KMS).contains(s));
    match speed_kms.and_then(|s| launch_of(kind, size, s)) {
        Some(l) if { let (lo, hi) = l.pick.size_range(); (lo..=hi).contains(&l.size) } => {
            world.resource_mut::<ThrowUi>().launch = l;
            info!("throw: ui: {} of {} at {} km/s", l.pick.name(), l.size_words(), l.speed_kms);
        }
        _ => {
            let range = Pick::parse(kind).map_or("KIND unknown".to_string(), |p| format!("SIZE {} to {}", p.size_range().0, p.size_range().1));
            warn!(
                "throw ui: bad arguments '{kind} {size} {speed}' (rock|iron|ice|star|whitedwarf|neutron|blackhole; {range}; SPEED_KMS 0 to {})",
                tune::SPEED_TYPED_MAX_KMS
            );
        }
    }
}

/// `throw maps`: each thrown body's own height maps as the core made them (what its tile is seeded from and the drawing
/// uses), one line each.
fn log_maps(world: &mut World) {
    let bodies = &world.resource::<ThrownBodies>().0;
    let thrown: Vec<_> = bodies.iter().filter(|b| b.kind == Kind::Thrown).collect();
    if thrown.is_empty() {
        info!("throw: maps: no thrown body");
    }
    for b in thrown {
        let words = match b.height_maps {
            Some(m) => format!(
                "{} (mix {:.3}, offset {:.1} deg, flips {}{}) and {} (mix {:.3}{}, offset {:.1} deg, flips {}{})",
                m.maps[0].resource(),
                m.mix[0],
                m.offset_degrees[0],
                u8::from(m.flips[0]),
                u8::from(m.flips[1]),
                m.maps[1].resource(),
                m.mix[1],
                if m.use_maps[1] { "" } else { ", not used" },
                m.offset_degrees[1],
                u8::from(m.flips[2]),
                u8::from(m.flips[3]),
            ),
            None => "none (drawn smooth)".to_string(),
        };
        info!("throw: maps: {:?} of {:.1} km: {words}", b.id, b.radius_m / 500.0);
    }
}

/// `throw state`: the panel, then every collision, with how far its target's turn is from the catalog's for the date,
/// and a line of the suns lighting it; then each star-like body (thrown, or what a star left) with its kind, light,
/// temperature and radius, and each star thrown at with the light its override gives SE.
fn log_state(world: &mut World) {
    let jd = world.resource::<SimTime>().jd;
    let open = world.resource::<crate::hud::HudState>().show_throw;
    info!("throw: state: {}", panel::state_line(world.resource::<ThrowUi>(), open, world.resource::<SimTime>()));
    world.resource_scope(|world, mut worlds: Mut<ThrowWorlds>| {
        if worlds.is_empty() {
            info!("throw: state: no collision");
            return;
        }
        let eph = Ephemeris::new(&world.resource::<SeData>().catalog);
        let overrides = world.resource::<BodyOverrides>();
        for c in worlds.iter_mut() {
            let turn = eph.orientation(c.target, jd);
            info!("throw: state: {}", state_line(c, turn));
            info!("throw: state: {}", c.sun_line());
            if let Some(o) = overrides.get(c.target).filter(|o| o.star.is_some() || o.gone) {
                let light = o.star.map_or("no light".to_string(), |l| format!("{:.6e} W ({:.4} suns), {:.1} K", l.luminosity_w, l.luminosity_suns(), l.temperature_k));
                info!("throw: state: {} as SE draws it: {}radius {:.3} km, {:.6e} kg, {light}", c.name, if o.gone { "gone; " } else { "" }, o.radius_m / 1000.0, o.mass_kg);
            }
        }
    });
    // The thrown planets, the bodies made while the game runs that the system holds (as drawn), and what the search box
    // finds of them.
    let drawn: Vec<String> = world
        .query::<(&SystemBody, Option<&Terrain>)>()
        .iter(world)
        .filter(|(b, _)| b.runtime)
        .map(|(b, t)| {
            let ground = t.map_or("no ground".to_string(), |t| {
                format!("ground held {}, ready {}, {} nodes ({} loading)", !t.suspended, t.ground_ready(), t.resident().0, t.loading_nodes())
            });
            format!("{:?} as drawn: radius {:.3} km, {:.2} px, {}, {ground}", b.obj, b.radius_m / 1000.0, b.px_radius, if b.gone { "hidden" } else { "shown" })
        })
        .collect();
    let spawned = drawn.len();
    for line in drawn {
        info!("throw: state: {line}");
    }
    let cat = &world.resource::<SeData>().catalog;
    let found: usize = ["Rock ", "Iron ball ", "Ice ball "].iter().map(|p| cat.search(p, 1000).len()).sum();
    let table = world.resource::<thrown_planets::ThrownPlanets>();
    let lines = table.state_lines(cat);
    info!(
        "throw: state: {} thrown planet(s), {} holding ground; the system holds {spawned} body(ies) made while the game runs; the search box finds {found}; {} given place(s)",
        lines.len(),
        table.holding(),
        cat.runtime_places().len()
    );
    for line in lines {
        info!("throw: state: {line}");
    }
    log_selected_star(world);
    let (bodies, stars) = (world.resource::<ThrownBodies>(), world.resource::<ThrownStars>());
    let cat = &world.resource::<SeData>().catalog;
    for s in &stars.0 {
        let b = &bodies.0[s.index];
        info!(
            "throw: state: a {} ({:?}) at {}: {:.6e} W ({:.4} suns), {:.1} K, radius {:.3} km, {:.6e} kg",
            star_name(s.kind),
            b.id,
            cat.display_name(b.collision),
            s.luminosity_w,
            s.luminosity_w / se_core::units::SOLAR_LUMINOSITY_W,
            b.temperature_k,
            b.radius_m / 1000.0,
            b.mass_kg
        );
    }
}

/// `throw state`'s line of the selection when it is a star of the system: as SE draws it now (its drawn radius, the
/// light its lighting takes: an override's or the catalog's, the light its sprite shows, its sphere's temperature)
/// against the catalog's, to see a reset restore it exactly.
fn log_selected_star(world: &mut World) {
    let Some(obj @ ObjectRef::Star(i)) = world.resource::<FlyCamera>().selected else { return };
    let mut q = world.query::<(Entity, &SystemBody, Option<&MeshMaterial3d<crate::system::StarSurfaceMaterial>>)>();
    let Some((e, b, mat)) = q.iter(world).find(|(_, b, _)| b.obj == obj).map(|(e, b, m)| (e, b.clone(), m.map(|m| m.0.clone()))) else { return };
    let s = &world.resource::<SeData>().catalog.stars[i as usize];
    let (name, catalog_lum, catalog_teff) = (s.names.first().cloned().unwrap_or_default(), s.lum_bol() * se_core::units::SOLAR_LUMINOSITY_W, s.teff);
    let light = world.resource::<BodyOverrides>().get(obj).and_then(|o| o.star).map_or((catalog_lum, catalog_teff), |l| (l.luminosity_w, l.temperature_k));
    let mut sprites = world.query::<&crate::system::BodySprite>();
    let sprite = sprites.iter(world).find(|p| p.owner == e).map(|p| p.shown);
    let sprite = match sprite {
        Some(None) => "its catalog light".to_string(),
        Some(Some(l)) => format!("{:.6e} W, {:.1} K", l.luminosity_w, l.temperature_k),
        None => "none".to_string(),
    };
    let sphere = mat.and_then(|m| world.resource::<Assets<crate::system::StarSurfaceMaterial>>().get(&m).map(|m| m.u.temp.x));
    info!(
        "throw: state: the selection {} as drawn: radius {:.6} km (catalog {:.6}), light {:.6e} W {:.3} K (catalog {:.6e} W {:.3} K), \
         sprite shows {sprite}, sphere at {} K (catalog {:.3} K), {}",
        name,
        b.radius_m / 1000.0,
        b.catalog_radius_m / 1000.0,
        light.0,
        light.1,
        catalog_lum,
        catalog_teff,
        sphere.map_or("none".to_string(), |t| format!("{t:.3}")),
        catalog_teff.max(500.0),
        if world.resource::<BodyOverrides>().get(obj).is_some() { "overridden" } else { "no override" }
    );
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
    if thrown_planets::is_planet(world, obj) {
        warn!("throw override: refused: {name} is a thrown planet, which its collision places");
        return;
    }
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
                shape_frame: bevy::math::DQuat::IDENTITY,
                mass_kg: crate::ship::body_mass(&data, obj, radius),
                gone: e.gone,
                temperature_k: None,
                star: e.star,
            },
        );
    }
}

/// `throw effects`: the rings, glow marks and supernovae alive, the thrown black holes lensed, and every loose light
/// (`LooseLights`, which SE's lighting reads).
fn log_effects(world: &mut World) {
    info!("throw: effects: {}", world.resource::<super::marks::ImpactMarks>().summary());
    for line in world.resource::<super::nova::Novas>().summary() {
        info!("throw: effects: {line}");
    }
    info!("throw: effects: {} black hole(s) lensed", world.resource::<super::lens::LensFrame>().holes.len());
    let lights = world.resource::<super::LooseLights>();
    info!("throw: effects: {} loose light(s)", lights.iter().count());
    for l in lights.iter() {
        info!(
            "throw: effects:   a {} light of {:.3e} W at {:.0} K, radius {:.0} km{}, at {:?}",
            if l.full { "full" } else { "hot body's" },
            l.light.luminosity_w,
            l.light.temperature_k,
            l.radius_m / 1000.0,
            l.on.map_or(String::new(), |o| format!(", on {o:?}")),
            l.pos
        );
    }
}
