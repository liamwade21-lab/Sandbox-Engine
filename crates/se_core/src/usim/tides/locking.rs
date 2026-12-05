//! tidal §5.8: `TidalLockingSystem`: when a frame is too long to resolve the deformation (`SC` > 0), the spin is lerped
//! towards synchronous rotation about the orbit normal at a Love-number rate.

use glam::{DVec3, Quat, Vec3};

use super::equations::{orbital_period, tidal_locking_rate};
use crate::usim::body::Tags;
use crate::usim::config::{math_max, math_min};
use crate::usim::maths::normalize_safe;
use crate::usim::spin::{quat_inverse, rotate_f32};
use crate::usim::world::UsWorld;

/// `TidalLockingJob.MaxEccentricity`.
const MAX_ECCENTRICITY: f64 = 0.75;

/// What `TidalLockingJob` reads of the orbital parent through its lookups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Parent {
    pub mass: f64,
    pub position: DVec3,
    pub velocity: DVec3,
}

/// What it reads of the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Locked {
    pub mass: f64,
    pub radius: f64,
    pub density: f64,
    pub position: DVec3,
    pub velocity: DVec3,
    pub rotation: Quat,
    pub stability_criterion: f64,
    /// `OrbitState.semiMajorAxis`.
    pub semi_major_axis: f64,
}

/// tidal §5.8: the lerp weight `min(rate dt SC, 0.5)` and the synchronous target spin (body frame) for a body with
/// an orbital parent, after `TidalLockingJob`'s gates (`TidalLockingSystem.cs:196-214`). `dt` is
/// `stepContext.advancedTime`.
// quirk kept (port guide §6.2): the lerp is capped at 0.5 a frame; with G = 0 the rate is NaN and the spin halves.
pub(super) fn tidal_locking(b: &Locked, parent: &Parent, dt: f64, g: f64, locking_mult: f64) -> (f64, DVec3) {
    let a = math_max(b.semi_major_axis, b.radius);
    let period = orbital_period(a, parent.mass, b.mass, g);
    let n = 6.2831854820251465 / period;
    let rate = locking_mult * tidal_locking_rate(a, b.radius, b.density, n, parent.mass, g);
    // `(float3)(-normalizesafe(cross(v - v_parent, x - x_parent)))`: the orbit normal r × v, in f32.
    let normal: Vec3 = (-normalize_safe((b.velocity - parent.velocity).cross(b.position - parent.position))).as_vec3();
    let target = rotate_f32(quat_inverse(b.rotation), normal).as_dvec3() * n;
    (math_min(rate * dt * b.stability_criterion, 0.5), target)
}

/// tidal §5.8: `TidalLockingSystem.OnUpdate` (`:470-487`): while time is asked for, every simulated body with tides, a
/// `DeformationState` and an orbital parent with a mass, its deformation unresolved (`SC` != 0) and its orbit not past
/// e = 0.75, has its spin lerped towards synchronous. Runs before this frame's `DeformationSystem`, so it reads last
/// frame's `SC` (tidal §4).
pub(crate) fn tidal_locking_system(w: &mut UsWorld) {
    if w.config.desired_delta == 0.0 {
        return;
    }
    let g = w.config.g;
    let locking_mult = w.config.tidal_locking_multiplier as f64;
    let dt = w.state.step_context.advanced_time;
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let Some(def) = b.deformation_state.as_deref() else { continue };
        if b.n_body_member.is_none() || b.tidal_effects.is_none() || b.tags.contains(Tags::BLACK_HOLE) {
            continue;
        }
        let os = b.orbital_info.orbit_state;
        let Some(parent_id) = b.orbital_info.orbital_parent else { continue };
        if def.stability_criterion == 0.0 || os.eccentricity > MAX_ECCENTRICITY {
            continue;
        }
        // `MassLookup.TryGetComponent(parent)`; the position and velocity lookups then index it.
        let Some(p) = w.live_body(parent_id) else { continue };
        let parent = Parent { mass: p.mass.value, position: p.position.value, velocity: p.velocity.value };
        let locked = Locked {
            mass: b.mass.value,
            radius: b.radius.value,
            density: b.density.value,
            position: b.position.value,
            velocity: b.velocity.value,
            rotation: b.rotation.value,
            stability_criterion: def.stability_criterion,
            semi_major_axis: os.semi_major_axis,
        };
        let (weight, target) = tidal_locking(&locked, &parent, dt, g, locking_mult);
        if let Some(b) = w.body_mut(id) {
            // `math.lerp(ω, target, weight)` = `ω + weight (target - ω)`.
            let spin = b.angular_velocity.value;
            b.angular_velocity.value = spin + (target - spin) * weight;
        }
    }
}
