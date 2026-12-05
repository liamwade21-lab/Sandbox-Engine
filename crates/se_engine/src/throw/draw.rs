//! The stand-in drawing of thrown bodies and fragments (replaced by the real look in P8): ONE sphere mesh and TWO
//! unlit materials (grey for what was thrown, orange for fragments), on two fixed pools of entities made once on the
//! first throw and reused, hidden when unused. Nothing is made or destroyed per body or per frame, and no asset is
//! written after the pools are made (the GPU object rule, `docs/notes/rendering.md`). It reads only [`ThrownBodies`].
//!
//! Placed as `universe.rs` `apply_floating_origin` places a body: camera-relative, with the scaled space's far
//! compression (`ScaledSpace::map`, which scales a far sphere with its distance so it keeps its size on screen and
//! true depth order), but the transform is written here, after the camera has moved, and only for the slots in use:
//! hidden slots carry no `UPosition`, so the floating origin never touches them. A body under
//! [`tune::MIN_PX_RADIUS`] pixels of radius is drawn that large, so fragments stay visible from afar; a gas fragment is a
//! dot of at most [`tune::GAS_MAX_PX_RADIUS`] (opaque at their true size, gas clouds covered the screen).

use bevy::prelude::*;
use se_core::catalog::ObjectRef;

use super::bridge::ThrownBodies;
use super::tune;
use super::worlds::Kind;
use crate::camera::{FlyCamera, MainCamera};
use crate::universe::ScaledSpace;

/// A slot of the pools.
#[derive(Component)]
pub(super) struct StandIn;

/// The pools, made on the first frame with a thrown body: slots in use come first.
#[derive(Resource, Default)]
pub(super) struct StandIns {
    pools: Option<Pools>,
}

struct Pools {
    /// Slots of what was thrown, then of fragments.
    slots: [Vec<Entity>; 2],
    /// How many slots of each were shown last frame.
    shown: [usize; 2],
    /// The collisions (by target) already warned about a full pool.
    full_warned: Vec<ObjectRef>,
}

impl Pools {
    fn make(commands: &mut Commands, meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>) -> Pools {
        let mesh = meshes.add(Sphere::new(1.0).mesh().ico(3).expect("a level-3 icosphere is within its vertex limit"));
        let unlit = |rgb: [f32; 3]| StandardMaterial { base_color: Color::linear_rgb(rgb[0], rgb[1], rgb[2]), unlit: true, ..default() };
        let mut pool = |rgb, n| {
            let material = materials.add(unlit(rgb));
            (0..n)
                .map(|_| commands.spawn((StandIn, Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), Transform::IDENTITY, Visibility::Hidden)).id())
                .collect()
        };
        let slots = [pool(tune::THROWN_RGB, tune::THROWN_POOL), pool(tune::FRAGMENT_RGB, tune::FRAGMENT_POOL)];
        info!("throw: the stand-ins' pools are made ({} + {} slots)", tune::THROWN_POOL, tune::FRAGMENT_POOL);
        Pools { slots, shown: [0, 0], full_warned: Vec::new() }
    }
}

/// Puts this frame's thrown bodies and fragments on the pools' slots and hides the slots left over.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_stand_ins(
    mut commands: Commands,
    bodies: Res<ThrownBodies>,
    mut stand_ins: ResMut<StandIns>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    cam: Res<FlyCamera>,
    space: Res<ScaledSpace>,
    windows: Query<&Window>,
    projections: Query<&Projection, With<MainCamera>>,
    mut slots: Query<(&mut Transform, &mut Visibility), With<StandIn>>,
) {
    if bodies.0.is_empty() && stand_ins.pools.as_ref().is_none_or(|p| p.shown == [0, 0]) {
        return;
    }
    let Some(pools) = stand_ins.pools.as_mut() else {
        // (Made this frame, there from the next.)
        stand_ins.pools = Some(Pools::make(&mut commands, &mut meshes, &mut materials));
        return;
    };
    // Pixels per radian at the screen's centre (`system.rs` `update_projected_size`).
    let h = windows.iter().next().map_or(900.0, |w| w.height() as f64);
    let fov = projections.iter().next().map_or(1.0, |p| match p {
        Projection::Perspective(p) => p.fov as f64,
        _ => 1.0,
    });
    let px = h * 0.5 / (fov * 0.5).tan();
    let mut used = [0usize; 2];
    for b in &bodies.0 {
        let pool = usize::from(b.kind != Kind::Thrown);
        let Some(&e) = pools.slots[pool].get(used[pool]) else {
            if !pools.full_warned.contains(&b.collision) {
                warn!("throw: the stand-ins' pool {pool} is full ({} slots): the rest are not drawn", pools.slots[pool].len());
                pools.full_warned.push(b.collision);
            }
            continue;
        };
        used[pool] += 1;
        let Ok((mut tf, mut vis)) = slots.get_mut(e) else { continue };
        let delta = b.pos.delta_m(cam.pos);
        let (translation, k) = space.map(delta);
        // Metres per pixel at its distance: at least MIN_PX_RADIUS wide; a gas fragment a dot of at most GAS_MAX_PX_RADIUS.
        let per_px = delta.length() / px;
        let radius = b.radius_m.max(per_px * tune::MIN_PX_RADIUS);
        let radius = if b.kind == Kind::GasFragment { radius.min(per_px * tune::GAS_MAX_PX_RADIUS) } else { radius };
        *tf = Transform { translation, rotation: b.orient.as_quat(), scale: Vec3::splat((radius * k) as f32) };
        vis.set_if_neq(Visibility::Visible);
    }
    for pool in 0..2 {
        for &e in pools.slots[pool].get(used[pool]..pools.shown[pool]).unwrap_or_default() {
            if let Ok((_, mut vis)) = slots.get_mut(e) {
                vis.set_if_neq(Visibility::Hidden);
            }
        }
    }
    pools.shown = used;
    // A collision is warned about once: forgotten when it has nothing drawn any more (it ended).
    if !pools.full_warned.is_empty() {
        pools.full_warned.retain(|c| bodies.0.iter().any(|b| b.collision == *c));
    }
}
