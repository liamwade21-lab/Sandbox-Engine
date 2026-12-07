//! Throw (Universe Sandbox's physics in free flight, `docs/spec-throw.md`, `docs/architecture-throw.md`). A core plugin,
//! not a mod. [`BodyOverrides`], through which a simulation moves, resizes, reshapes and destroys catalog bodies for a
//! while; up to four collisions, each a `se_core::usim` world run round its target (`worlds.rs`), stepped every frame by
//! the bridge (`bridge.rs`, its clock `clock.rs`, the conversions in `frames.rs`), its thrown rocks bodies of the system
//! while they live (`thrown_planets.rs`), its fragments drawn as Universe Sandbox
//! draws them (`fragments.rs`, `fragments/gpu.rs`), its thrown bodies as it draws a fresh rock (`draw.rs`,
//! `draw/gpu.rs`), its thrown stars with SE's own star sphere and sprite (`stars.rs`), their light and the hot bodies'
//! on everything else through SE's own lighting (`lights.rs`), its black holes as US's lens
//! (`lens.rs`), the shockwave rings and glow marks an impact leaves (`marks.rs`) and its supernovae (`nova.rs`, both
//! drawn by `draw/effects.rs`), its surface grid's
//! kernels run on the GPU (`surface/`); the
//! Throw panel (`panel.rs`), aiming and the click (`aim.rs`, `click.rs`), the path preview (`preview.rs`) and the one way a
//! throw from the camera is made (`launch.rs`); the collision sound (`sound.rs`) and the camera shake (`shake.rs`); the
//! `throw` dev command (`dev.rs`); Universe Sandbox's own files for the look and sound (`assets.rs`, made by the copy tool
//! `copy.rs`). Our own numbers: `tune.rs`. Notes: `throw/CLAUDE.md`.

mod aim;
mod assets;
pub mod body_override;
mod bridge;
mod click;
mod clock;
#[cfg(test)]
mod copy;
mod dev;
mod draw;
mod fragments;
mod frames;
mod launch;
mod lens;
mod lights;
mod marks;
mod nova;
mod panel;
mod preview;
mod shake;
mod sound;
mod stars;
mod surface;
mod thrown_planets;
mod tune;
mod worlds;

use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;
use se_core::catalog::{Catalog, ObjectRef};

pub use body_override::{BodyOverride, BodyOverrides, LooseLights, RecordId, StarLight, star_redraw};
pub use bridge::ThrownBodies;
pub use panel::ThrowUi;
pub use stars::RedrawPace;
pub use thrown_planets::heat_record;
pub use surface::{GroundMaps, SurfaceDraw, SurfaceGridSetting};
pub use worlds::ThrowWorlds;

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
            .init_resource::<LooseLights>()
            .init_resource::<dev::DevOverrides>()
            .init_resource::<ThrowWorlds>()
            .init_resource::<ThrownBodies>()
            .init_resource::<bridge::ThrownStars>()
            .init_resource::<thrown_planets::ThrownPlanets>()
            .init_resource::<stars::StarPool>()
            .init_resource::<bridge::ThrowTrace>()
            .init_resource::<draw::RockFrame>()
            .init_resource::<fragments::FragmentFrame>()
            .init_resource::<fragments::FragTemperature>()
            .init_resource::<sound::CollisionSounds>()
            .init_resource::<shake::CameraShake>()
            .init_resource::<marks::ImpactMarks>()
            .init_resource::<nova::Novas>()
            .init_resource::<launch::RockTemperature>()
            .add_systems(Startup, (fragments::load_assets, draw::start_loading))
            .add_systems(Update, draw::finish_loading.run_if(resource_exists::<draw::RockLoading>))
            .init_resource::<ThrowUi>()
            .add_systems(
                PostUpdate,
                (end_overrides, dev::apply_dev_overrides, thrown_planets::allot_grounds, bridge::step_worlds, carry_camera_with_scale)
                    .chain()
                    .after(crate::universe::advance_time)
                    .after(SystemSteps::Select)
                    // (A thrown planet spawned this frame exists when the bridge looks for it or drops it.)
                    .after(SystemSteps::Members)
                    .before(SystemSteps::Bodies)
                    .in_set(UniverseSet::Simulate),
            )
            .add_systems(
                PostUpdate,
                (draw::build_frame, fragments::build_frame, stars::draw_stars, marks::build_impact_look, nova::build_nova_look, lens::build_frame)
                    .in_set(UniverseSet::FloatingOrigin),
            )
            // The collision sound and the shake read each stepped world's impacts after the bridge.
            .add_systems(PostUpdate, (sound::play_sounds, shake::take_kicks).after(bridge::step_worlds).in_set(UniverseSet::Simulate))
            // The rings, glow marks and supernovae read each stepped world's report after the bridge too.
            .add_systems(PostUpdate, (marks::take_impacts, nova::take_novas).after(bridge::step_worlds).in_set(UniverseSet::Simulate))
            // The thrown stars' and hot bodies' lights, after the bridge and the supernovae's, before SE's lighting reads them.
            .add_systems(
                PostUpdate,
                lights::publish_lights.after(bridge::step_worlds).after(nova::take_novas).before(SystemSteps::Lighting).in_set(UniverseSet::Simulate),
            )
            // The shake turns the view after its transform is set from the camera, before the view's matrices (as the
            // Viltrumite mod's does).
            .add_systems(
                PostUpdate,
                shake::apply_shake
                    .after(crate::camera::sync_camera_transform)
                    .before(bevy::camera::CameraUpdateSystems)
                    .before(bevy::transform::TransformSystems::Propagate)
                    .before(crate::capture::follow_main),
            )
            // After the overlay's click hand-over (`overlay.rs` `pick_on_click`, in `Update`).
            .add_systems(PostUpdate, click::take_click)
            .add_systems(EguiPrimaryContextPass, (click::track_aim, panel::draw_panel).chain().in_set(crate::skin::UiSet::Draw));
        fragments::build_render(app);
        draw::build_render(app);
        lens::build(app);
        surface::build(app);
    }
}

/// The `throw` dev command (`camera.rs` hands it the rest of the line): `throw fragtemp K|off` here (every fragment's drawn
/// temperature forced, for comparing the glow with US's pictures: `fragments::FragTemperature`), `throw rocktemp K|off`
/// (rocks thrown from the camera start that hot: `launch::RockTemperature`, to see a hot body light), the surface grid's
/// `throw selftest`, `throw surface dump ["BODY"] FILE` and `throw surface glow on|off` (`surface/`), and `throw state`'s surface lines after
/// `dev.rs`'s; every other arm in `dev.rs`.
pub fn dev_command(world: &mut World, arg: &str) {
    match arg.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["fragtemp", "off"] => {
            world.resource_mut::<fragments::FragTemperature>().0 = None;
            info!("throw: fragtemp off (fragments drawn at their own temperature)");
        }
        ["fragtemp", k] => match k.parse::<f32>() {
            Ok(k) if k.is_finite() && k >= 0.0 => {
                world.resource_mut::<fragments::FragTemperature>().0 = Some(k);
                info!("throw: fragtemp {k} (every fragment drawn at {k} K)");
            }
            _ => warn!("throw: fragtemp wants a temperature in K (0 or more) or off, not {k:?}"),
        },
        ["rocktemp", "off"] => {
            world.resource_mut::<launch::RockTemperature>().0 = None;
            info!("throw: rocktemp off (rocks start at the equilibrium under their sun)");
        }
        ["rocktemp", k] => match k.parse::<f32>() {
            Ok(k) if k.is_finite() && k > 0.0 => {
                world.resource_mut::<launch::RockTemperature>().0 = Some(k);
                info!("throw: rocktemp {k} (rocks thrown from the camera start at {k} K)");
            }
            _ => warn!("throw: rocktemp wants a temperature in K (above 0) or off, not {k:?}"),
        },
        ["selftest"] => surface::selftest_command(world),
        ["surface", "glow", v] => surface::glow_command(world, v),
        // (The rest of the line after `dump` is the path, spaces and all.)
        ["surface", "dump", ..] => {
            let rest = arg.trim_start().strip_prefix("surface").map(str::trim_start).and_then(|r| r.strip_prefix("dump"));
            surface::dump_command(world, rest.unwrap_or_default());
        }
        ["state"] => {
            dev::dev_command(world, arg);
            surface::log_state(world);
        }
        _ => dev::dev_command(world, arg),
    }
}

/// Every override and every collision ends when the active star system changes to another (or to none). When a record
/// of the catalog is changed in place (`Catalog::edits`) only those whose body's record is no longer the one they started
/// on end ([`end_edited`]): the count also changes with no body in use touched (a procedural multiple star made real,
/// the Milky Way rebuilt). Records only added (the procedural stars round the camera, and at start-up) change
/// `revision()` but no body: a record's index never moves (`Catalog::unload_generated`, `retire`), so they end nothing.
/// The first system of a run is no change either: overrides a script sets in its first commands stay.
fn end_overrides(
    active: Res<ActiveSystem>,
    data: Res<SeData>,
    mut overrides: ResMut<BodyOverrides>,
    mut dev: ResMut<dev::DevOverrides>,
    mut worlds: ResMut<ThrowWorlds>,
    mut seen: Local<Option<(Option<u32>, u64)>>,
) {
    let now = (active.root, data.catalog.edits());
    // (Before the first system there is nothing to end, whatever the catalog does while it loads.)
    if seen.is_none() && active.root.is_none() {
        return;
    }
    match *seen {
        Some((root, _)) if root != now.0 => {
            if !overrides.is_empty() {
                info!("throw: the active system changed ({root:?} to {:?}): every body override ends", now.0);
                overrides.clear();
            }
            if !dev.is_empty() {
                dev.clear();
            }
            if !worlds.is_empty() {
                info!("throw: the active system changed: {} collisions end", worlds.len());
                worlds.clear();
            }
        }
        Some((_, edits)) if edits != now.1 && (!dev.is_empty() || !worlds.is_empty()) => {
            let ended = end_edited(&data.catalog, &mut dev, &mut worlds, &mut overrides);
            if !ended.is_empty() {
                info!("throw: records edited in place ({} to {}): what changed {ended:?} ends", edits, now.1);
            }
        }
        _ => {}
    }
    *seen = Some(now);
}

/// Ends the dev overrides and the collisions whose body's record is no longer the one they started on, with their
/// overrides; returns those bodies.
fn end_edited(cat: &Catalog, dev: &mut dev::DevOverrides, worlds: &mut ThrowWorlds, overrides: &mut BodyOverrides) -> Vec<ObjectRef> {
    let mut ended = dev.retain_matching(cat);
    ended.extend(worlds.retain_matching(cat));
    for o in &ended {
        overrides.remove(*o);
    }
    ended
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

#[cfg(test)]
mod tests {
    use bevy::math::{DQuat, DVec3};
    use se_core::usim::RockMix;

    use super::worlds::{Make, TargetSpec, Throw};
    use super::*;

    /// A record edited in place ends the override and the collision set on it; an edit of another record ends nothing.
    #[test]
    fn an_edited_record_ends_only_its_own_overrides() {
        let mut cat = Catalog::new();
        cat.load_sc("Planet \"Alpha\" { ParentBody \"Sol\" Radius 6000 Mass 1 }
Planet \"Beta\" { ParentBody \"Sol\" Radius 3000 Mass 0.1 }
Planet \"Gamma\" { ParentBody \"Sol\" Radius 2000 Mass 0.05 }
", "test");
        cat.finalize();
        let [a, b, g] = ["Alpha", "Beta", "Gamma"].map(|n| cat.find(n).unwrap());
        let (mut dev, mut worlds, mut overrides) = (dev::DevOverrides::default(), ThrowWorlds::default(), BodyOverrides::default());
        dev.set_scale(&cat, a, 1.1);
        dev.set_scale(&cat, b, 0.9);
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
        let place = se_core::upos::UPos::from_meters(DVec3::new(0.0, 1.0e8, 0.0));
        let t = Throw { make: Make::Rock(RockMix::Rock, 1.0e4), place, velocity_ms: DVec3::ZERO, surface_temperature_k: 200.0 };
        worlds.throw(g, Some(&spec), &t, 1.0, se_core::upos::UPos::ZERO).unwrap();
        let o = BodyOverride { pos: se_core::upos::UPos::ZERO, orient: DQuat::IDENTITY, radius_m: 1.0, shape: DVec3::ONE, shape_frame: DQuat::IDENTITY, mass_kg: 1.0, gone: false, temperature_k: None, star: None };
        for x in [a, b, g] {
            overrides.set(x, o);
        }
        // An edit that leaves these records as they were (as making a procedural star real does) ends nothing.
        cat.note_edit();
        assert!(end_edited(&cat, &mut dev, &mut worlds, &mut overrides).is_empty());
        // Beta's record edited in place: its override ends, Alpha's stays.
        let ObjectRef::Body(i) = b else { unreachable!() };
        cat.bodies[i as usize].radius_km = 3100.0;
        cat.note_edit();
        assert_eq!(end_edited(&cat, &mut dev, &mut worlds, &mut overrides), vec![b]);
        assert!(overrides.get(a).is_some() && overrides.get(b).is_none() && overrides.get(g).is_some());
        // Gamma's mass edited: its collision ends with its override.
        let ObjectRef::Body(i) = g else { unreachable!() };
        cat.bodies[i as usize].mass_kg *= 2.0;
        cat.note_edit();
        assert_eq!(end_edited(&cat, &mut dev, &mut worlds, &mut overrides), vec![g]);
        assert!(worlds.is_empty() && overrides.get(g).is_none() && !dev.is_empty());
    }
}
