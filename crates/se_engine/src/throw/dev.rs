//! The `throw` dev command (`camera.rs` `run_commands` hands it the rest of the line), the test hook of the throw
//! feature, which stays in the game. P2a's arms set body overrides by hand:
//!   throw override NAME scale S          the body drawn S times its catalog size
//!   throw override NAME offset X Y Z     km added to its orbit's place every frame
//!   throw override NAME gone             destroyed: nothing of it drawn, no light, no pull
//!   throw override NAME star LUM TEMP    a star's light: LUM times the Sun's luminosity, TEMP kelvin
//!   throw override off                   every override set here ends
//! Arms for the same body add up (a scale, then an offset). An override set here is written again every frame by
//! [`apply_dev_overrides`] from the body's orbit, before `system.rs` `update_bodies`.

use std::collections::HashMap;

use bevy::math::DVec3;
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;

use super::{BodyOverride, BodyOverrides, StarLight};
use crate::data::SeData;
use crate::universe::SimTime;

/// What the dev command asked of one body.
#[derive(Debug, Clone, Copy, Default)]
struct DevEdit {
    scale: Option<f64>,
    offset_km: Option<DVec3>,
    gone: bool,
    star: Option<StarLight>,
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
        _ => warn!("throw: unknown command '{arg}' (override NAME scale S | offset X Y Z | gone | star LUM TEMP, override off)"),
    }
}

/// `NAME VERB ARGS`, the name possibly of several words: the verb is the last word that is one.
fn override_body(world: &mut World, words: &[&str]) {
    let Some(at) = words.iter().rposition(|w| matches!(*w, "scale" | "offset" | "gone" | "star")) else {
        warn!("throw override: no scale, offset, gone or star in '{}'", words.join(" "));
        return;
    };
    let name = words[..at].join(" ");
    let nums: Vec<f64> = words[at + 1..].iter().filter_map(|s| s.parse().ok()).collect();
    let Some(obj) = world.resource::<SeData>().catalog.find(&name) else {
        warn!("throw override: '{name}' not found");
        return;
    };
    let mut dev = world.resource_mut::<DevOverrides>();
    let edit = dev.edits.entry(obj).or_default();
    match (words[at], nums.as_slice()) {
        ("scale", &[s]) if s > 0.0 => edit.scale = Some(s),
        ("offset", &[x, y, z]) => edit.offset_km = Some(DVec3::new(x, y, z)),
        ("gone", []) => edit.gone = true,
        ("star", &[lum, temp]) if lum >= 0.0 && temp > 0.0 => {
            edit.star = Some(StarLight { luminosity_w: lum * se_core::units::SOLAR_LUMINOSITY_W, temperature_k: temp });
        }
        _ => {
            warn!("throw override: bad arguments '{}'", words[at..].join(" "));
            return;
        }
    }
    info!("throw: override {name}: {:?}", dev.edits[&obj]);
}

/// The dev command's overrides, from each body's orbit and catalog record this frame.
pub(super) fn apply_dev_overrides(dev: Res<DevOverrides>, data: Res<SeData>, sim: Res<SimTime>, mut overrides: ResMut<BodyOverrides>) {
    if dev.is_empty() {
        return;
    }
    let cat = &data.catalog;
    let eph = Ephemeris::new(cat);
    for (&obj, e) in &dev.edits {
        let radius = eph.radius_m(obj);
        let offset = e.offset_km.unwrap_or(DVec3::ZERO) * 1000.0;
        overrides.set(
            obj,
            BodyOverride {
                pos: eph.position(obj, sim.jd).offset_m(offset),
                orient: eph.orientation(obj, sim.jd),
                radius_m: radius * e.scale.unwrap_or(1.0),
                shape: crate::system::catalog_shape(cat, obj),
                mass_kg: crate::ship::body_mass(&data, obj, radius),
                gone: e.gone,
                star: e.star,
            },
        );
    }
}
