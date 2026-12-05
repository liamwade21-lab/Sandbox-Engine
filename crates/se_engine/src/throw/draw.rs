//! The stand-in drawing of thrown bodies (their real look is a later task; fragments are drawn as Universe Sandbox
//! draws them, `fragments.rs`): ONE sphere mesh and ONE unlit grey material on a fixed pool of entities made once on the
//! first throw and reused, hidden when unused. Nothing is made or destroyed per body or per frame, and no asset is
//! written after the pool is made (the GPU object rule, `docs/notes/rendering.md`). It reads only [`ThrownBodies`].
//!
//! Placed as `universe.rs` `apply_floating_origin` places a body: camera-relative, with the scaled space's far
//! compression, but by the factor of the body's collision's centre (`ThrownBody::centre`), as a planet's parts share their
//! centre's (`ScaleAnchor`): so a thrown body sits among its collision's fragments and its target with true depth. The
//! transform is written here, after the camera has moved, and only for the slots in use: hidden slots carry no
//! `UPosition`, so the floating origin never touches them. A body under [`tune::MIN_PX_RADIUS`] pixels of radius is drawn
//! that large, so it stays visible from afar.

use bevy::prelude::*;
use se_core::catalog::ObjectRef;

use super::bridge::ThrownBodies;
use super::tune;
use super::worlds::Kind;
use crate::camera::{FlyCamera, MainCamera};
use crate::universe::ScaledSpace;

/// A slot of the pool.
#[derive(Component)]
pub(super) struct StandIn;

/// The pool, made on the first frame with a thrown body: slots in use come first.
#[derive(Resource, Default)]
pub(super) struct StandIns {
    pool: Option<Pool>,
}

struct Pool {
    slots: Vec<Entity>,
    /// How many slots were shown last frame.
    shown: usize,
    /// The collisions (by target) already warned about a full pool.
    full_warned: Vec<ObjectRef>,
}

impl Pool {
    fn make(commands: &mut Commands, meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>) -> Pool {
        let mesh = meshes.add(Sphere::new(1.0).mesh().ico(3).expect("a level-3 icosphere is within its vertex limit"));
        let [r, g, b] = tune::THROWN_RGB;
        let material = materials.add(StandardMaterial { base_color: Color::linear_rgb(r, g, b), unlit: true, ..default() });
        let slots = (0..tune::THROWN_POOL)
            .map(|_| commands.spawn((StandIn, Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), Transform::IDENTITY, Visibility::Hidden)).id())
            .collect();
        info!("throw: the thrown bodies' stand-ins' pool is made ({} slots)", tune::THROWN_POOL);
        Pool { slots, shown: 0, full_warned: Vec::new() }
    }
}

/// Puts this frame's thrown bodies on the pool's slots and hides the slots left over.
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
    let any = bodies.0.iter().any(|b| b.kind == Kind::Thrown);
    if !any && stand_ins.pool.as_ref().is_none_or(|p| p.shown == 0) {
        return;
    }
    let Some(pool) = stand_ins.pool.as_mut() else {
        // (Made this frame, there from the next.)
        stand_ins.pool = Some(Pool::make(&mut commands, &mut meshes, &mut materials));
        return;
    };
    // Pixels per radian at the screen's centre (`system.rs` `update_projected_size`).
    let h = windows.iter().next().map_or(900.0, |w| w.height() as f64);
    let fov = projections.iter().next().map_or(1.0, |p| match p {
        Projection::Perspective(p) => p.fov as f64,
        _ => 1.0,
    });
    let px = h * 0.5 / (fov * 0.5).tan();
    let mut used = 0usize;
    for b in bodies.0.iter().filter(|b| b.kind == Kind::Thrown) {
        let Some(&e) = pool.slots.get(used) else {
            if !pool.full_warned.contains(&b.collision) {
                warn!("throw: the thrown bodies' stand-ins' pool is full ({} slots): the rest are not drawn", pool.slots.len());
                pool.full_warned.push(b.collision);
            }
            continue;
        };
        used += 1;
        let Ok((mut tf, mut vis)) = slots.get_mut(e) else { continue };
        let delta = b.pos.delta_m(cam.pos);
        let k = space.factor(b.centre.delta_m(cam.pos).length());
        // Metres per pixel at its distance: at least MIN_PX_RADIUS wide.
        let radius = b.radius_m.max(delta.length() / px * tune::MIN_PX_RADIUS);
        *tf = Transform { translation: (delta * k).as_vec3(), rotation: b.orient.as_quat(), scale: Vec3::splat((radius * k) as f32) };
        vis.set_if_neq(Visibility::Visible);
    }
    for &e in pool.slots.get(used..pool.shown).unwrap_or_default() {
        if let Ok((_, mut vis)) = slots.get_mut(e) {
            vis.set_if_neq(Visibility::Hidden);
        }
    }
    pool.shown = used;
    // A collision is warned about once: forgotten when it has nothing drawn any more (it ended).
    if !pool.full_warned.is_empty() {
        pool.full_warned.retain(|c| bodies.0.iter().any(|b| b.collision == *c));
    }
}
