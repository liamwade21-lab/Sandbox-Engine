//! Throw (Universe Sandbox's physics in free flight, `docs/spec-throw.md`, `docs/architecture-throw.md`). A core plugin,
//! not a mod. So far: [`BodyOverrides`], through which a simulation moves, resizes, reshapes and destroys catalog bodies
//! for a while, and the `throw` dev command that drives it by hand (`dev.rs`). Notes: `throw/CLAUDE.md`.

pub mod body_override;
mod dev;

use bevy::prelude::*;

pub use body_override::{BodyOverride, BodyOverrides, StarLight, TEMPERATURE_STEP, star_redraw};
pub use dev::dev_command;

use crate::camera::FlyCamera;
use crate::data::SeData;
use crate::ship::ground_on;
use crate::system::{ActiveSystem, SystemBody, SystemSteps};
use crate::terrain::Terrain;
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

/// Every override ends when the active star system changes to another (or to none), or when a record of the catalog is
/// changed in place (`Catalog::edits`: a body may be another one then). Records only added (the procedural stars round
/// the camera, added every few seconds while it moves, and at start-up) change `revision()` but no body: a record's
/// index never moves (`Catalog::unload_generated`, `retire`), so they end nothing. The first system of a run is no change
/// either: overrides a script sets in its first commands stay.
fn end_overrides(
    active: Res<ActiveSystem>,
    data: Res<SeData>,
    mut overrides: ResMut<BodyOverrides>,
    mut dev: ResMut<dev::DevOverrides>,
    mut seen: Local<Option<(Option<u32>, u64)>>,
) {
    let now = (active.root, data.catalog.edits());
    // (Before the first system there is nothing to end, whatever the catalog does while it loads.)
    if seen.is_none() && active.root.is_none() {
        return;
    }
    if let Some(was) = seen.filter(|s| *s != now) {
        if !overrides.is_empty() {
            info!("throw: the system changed or a record was edited ({was:?} to {now:?}, as root and edits): every body override ends");
            overrides.clear();
        }
        if !dev.is_empty() {
            dev.clear();
        }
    }
    *seen = Some(now);
}

/// A free camera near a body whose size or shape changes stays where it was on it: over the same place of its ground
/// (the same direction in the terrain's frame) and as many metres over the ground as before, so a round trip of sizes
/// brings it back where it began (in proportion it was floored at SE's 1.5 m on the small planet and came back higher).
/// Runs before `update_bodies` puts this frame's overrides on the bodies, so it sees both sizes. The walking player and a
/// held height (`agl`) are set on the ground by their own code.
fn carry_camera_with_scale(
    overrides: Res<BodyOverrides>,
    bodies: Query<(&SystemBody, Option<&Terrain>)>,
    mut cam: ResMut<FlyCamera>,
    mut was: Local<bool>,
) {
    if overrides.is_empty() && !*was {
        return;
    }
    *was = !overrides.is_empty();
    let near = bodies
        .iter()
        .filter(|(b, _)| !b.star && !b.gone && b.radius_m > 0.0)
        .map(|(b, t)| (b, t, cam.pos.delta_m(b.pos).length() / b.radius_m))
        .filter(|x| x.2 < CARRY_RADII)
        .min_by(|a, b| a.2.total_cmp(&b.2));
    let Some((b, terrain, _)) = near else { return };
    let (radius, shape) = overrides.get(b.obj).map_or((b.catalog_radius_m, b.catalog_shape), |o| (o.radius_m, o.shape));
    if (radius, shape) == (b.radius_m, b.shape) || radius <= 0.0 {
        return;
    }
    let rel = b.orient.inverse() * cam.pos.delta_m(b.pos);
    let Some(dir) = (rel / b.shape).try_normalize() else { return };
    let over = rel.length() - ground_on(b.radius_m, b.shape, terrain, rel).0;
    let way = (dir * shape).normalize();
    cam.pos = b.pos.offset_m(b.orient * (way * (ground_on(radius, shape, terrain, way).0 + over)));
}

/// How near a body (in its radii from the centre) the free camera is carried with its size.
const CARRY_RADII: f64 = 1.5;
