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
//! body's orbit, before `system.rs` `update_bodies`.

use std::collections::HashMap;

use bevy::math::DVec3;
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;

use super::{BodyOverride, BodyOverrides, StarLight};
use crate::camera::FlyCamera;
use crate::data::SeData;
use crate::system::SystemBody;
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

/// The overrides the dev command set, by body.
#[derive(Resource, Default)]
pub(super) struct DevOverrides {
    edits: HashMap<ObjectRef, DevEdit>,
}

impl DevOverrides {
    pub(super) fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.edits.clear();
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
        _ => warn!("throw: unknown command '{arg}' (override NAME scale S | ramp S0 S1 SECS | offset X Y Z | gone | star LUM TEMP, override off)"),
    }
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
    let nums: Vec<f64> = args.iter().filter_map(|s| s.parse().ok()).collect();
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
    let Some(obj) = world.resource::<SeData>().catalog.find(&name) else {
        warn!("throw override: '{name}' not found");
        return;
    };
    let mut dev = world.resource_mut::<DevOverrides>();
    let edit = dev.edits.entry(obj).or_default();
    match arm {
        Arm::Scale(s) => edit.scale = Some(s),
        Arm::Offset(o) => edit.offset_km = Some(o),
        Arm::Gone => edit.gone = true,
        Arm::Star(l) => edit.star = Some(l),
    }
    info!("throw: override {name}: {edit:?}");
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
    for (&obj, e) in &dev.edits {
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
