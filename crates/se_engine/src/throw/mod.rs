//! Throw (Universe Sandbox's physics in free flight, `docs/spec-throw.md`, `docs/architecture-throw.md`). A core plugin,
//! not a mod. So far: [`BodyOverrides`], through which a simulation moves, resizes, reshapes and destroys catalog bodies
//! for a while, and the `throw` dev command that drives it by hand (`dev.rs`). Notes: `throw/CLAUDE.md`.

pub mod body_override;
mod dev;

use bevy::prelude::*;

pub use body_override::{BodyOverride, BodyOverrides, StarLight};
pub use dev::dev_command;

use crate::camera::FlyCamera;
use crate::data::SeData;
use crate::system::{ActiveSystem, SystemBody, SystemSteps};
use crate::universe::UniverseSet;

pub struct ThrowPlugin;

impl Plugin for ThrowPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BodyOverrides>()
            .init_resource::<dev::DevOverrides>()
            .add_systems(
                PostUpdate,
                (end_overrides, dev::apply_dev_overrides, carry_camera_with_scale)
                    .chain()
                    .after(crate::universe::advance_time)
                    .after(SystemSteps::Select)
                    .before(SystemSteps::Bodies)
                    .in_set(UniverseSet::Simulate),
            );
    }
}

/// Every override ends when the active star system changes or the catalog does (its bodies may be other ones then).
fn end_overrides(
    active: Res<ActiveSystem>,
    data: Res<SeData>,
    mut overrides: ResMut<BodyOverrides>,
    mut dev: ResMut<dev::DevOverrides>,
    mut seen: Local<Option<(Option<u32>, u64)>>,
) {
    let now = (active.root, data.catalog.revision());
    if seen.is_some_and(|s| s != now) {
        if !overrides.is_empty() {
            info!("throw: the system or the catalog changed: every body override ends");
            overrides.clear();
        }
        if !dev.is_empty() {
            dev.clear();
        }
    }
    *seen = Some(now);
}

/// A free camera near a body whose size changes stays where it was on it (on the ground, or as high over it in
/// proportion), carried about the body's centre by the change of scale. Runs before `update_bodies` puts this frame's
/// overrides on the bodies, so it sees both sizes. The walking player and a held height (`agl`) are set on the ground by
/// their own code.
fn carry_camera_with_scale(overrides: Res<BodyOverrides>, bodies: Query<&SystemBody>, mut cam: ResMut<FlyCamera>, mut was: Local<bool>) {
    if overrides.is_empty() && !*was {
        return;
    }
    *was = !overrides.is_empty();
    let near = bodies
        .iter()
        .filter(|b| !b.star && !b.gone && b.radius_m > 0.0)
        .map(|b| (b, cam.pos.delta_m(b.pos).length() / b.radius_m))
        .filter(|x| x.1 < CARRY_RADII)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|x| x.0);
    let Some(b) = near else { return };
    let (before, now) = (b.radius_m, overrides.get(b.obj).map_or(b.catalog_radius_m, |o| o.radius_m));
    if now != before && now > 0.0 {
        let rel = cam.pos.delta_m(b.pos);
        cam.pos = b.pos.offset_m(rel * (now / before));
    }
}

/// How near a body (in its radii from the centre) the free camera is carried with its size.
const CARRY_RADII: f64 = 1.5;
