//! coll §5.3: `CollisionFrictionSystem`: drag at the contact disc changes both bodies' velocity and spin.

use super::equations::{
    clamp_magnitude, clamp_spin_rate, lens_center_at, lens_radius, lens_volume, lerp_clamped, moment_of_inertia, project,
    sqr, surface_point_world_velocity, FLOAT_PI,
};
use super::{live_pairs, pair_bodies, CollisionFlags};
use crate::usim::maths::sphere_volume;
use crate::usim::spin::{math_s_rotate, quat_inverse};
use crate::usim::world::UsWorld;

/// `LargeImpactorFrictionCoefficient` (`CollisionFrictionSystem.cs:471`).
const LARGE_IMPACTOR_FRICTION_COEFFICIENT: f64 = 16.0;
/// `SmallImpactorFrictionCoefficient` (`:472`).
const SMALL_IMPACTOR_FRICTION_COEFFICIENT: f64 = 0.05;
/// `RollingFrictionMagnitude` (`:473`).
const ROLLING_FRICTION_MAGNITUDE: f64 = 0.05;

/// coll §5.3: `CollisionFrictionSystem.OnUpdate` (`:458`) and `CollisionFrictionJob.Execute` (`:155`): every pair with an
/// `ImpactEvent`, one after another (`Schedule`), in rising index order. `SimulationConfig.FrictionCoefficient` is
/// copied into the job and never used.
// quirk kept (port guide §6.1): friction starts the frame after the first transfer (it needs the `ImpactEvent`), needs a
// secondary density ≥ 2000, cannot spin up a still body (the clamp caps at 1.2 |ω|), and mixes current and original
// masses.
// The negated comparison is C#'s, NaN rule included.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub(crate) fn collision_friction_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 {
        return;
    }
    let g = w.config.g;
    let ratio = w.config.normal_tangential_friction_ratio;
    for id in live_pairs(w) {
        let Some(pe) = w.pairs.get(id) else { continue };
        if pe.impact_event.is_none() {
            continue;
        }
        let pair = pe.pair;
        if !(pair.flags.is(CollisionFlags::INTERSECTING) && !pair.flags.is(CollisionFlags::COMBINE)) {
            continue;
        }
        let Some((pid, sid)) = pair_bodies(w, &pair) else { continue };
        let (Some(p), Some(s)) = (w.live_body(pid), w.live_body(sid)) else { continue };
        let (vp, mp, tp, pp, rp, wp, qp, rho_p) = (
            p.velocity.value,
            p.mass.value,
            p.mass.transferred_mass,
            p.position.value,
            p.radius.value,
            p.angular_velocity.value,
            p.rotation.value,
            p.density.value,
        );
        let mp_full = mp + tp;
        let (vs, ms, ts, ps, rs, ws, qs, rho_s) = (
            s.velocity.value,
            s.mass.value,
            s.mass.transferred_mass,
            s.position.value,
            s.radius.value,
            s.angular_velocity.value,
            s.rotation.value,
            s.density.value,
        );
        let ms_full = ms + ts;
        // quirk kept (port guide §6.1): a gas secondary (ρ < 2000, the stale `Density`) gets no friction.
        if !(mp_full != 0.0 && ms != 0.0 && !(rho_s < 2000.0)) {
            continue;
        }
        let distance = (pp - ps).length();
        let disc_radius = lens_radius(rp, rs, distance);
        let area = FLOAT_PI * disc_radius * disc_radius;
        let c = lens_center_at(pp, rp, ps, rs, distance);
        let up = surface_point_world_velocity(c - pp, wp, qp, vp);
        let us = surface_point_world_velocity(c - ps, ws, qs, vs);
        let axis = ps - pp;
        let du = us - up;
        let du_n = project(du, axis);
        let du_t = du - du_n;
        let approaching = axis.dot(vs - vp) < 0.0;
        let lens_v = lens_volume(rp, rs, distance);
        let k_large = LARGE_IMPACTOR_FRICTION_COEFFICIENT * sqr(lens_v / sphere_volume(rs));
        let f = lerp_clamped(SMALL_IMPACTOR_FRICTION_COEFFICIENT, k_large, 2.0 * rs / (rp + rs)) * area * rho_s * du.length();
        let tangential = du_t * (0.0 - f);
        let force = du_n * ((0.0 - if approaching { ratio } else { 0.0 }) * f) + tangential;
        let cap = 0.2 * du.length() / delta;
        // The secondary's acceleration uses its current mass, the primary's its mass with what it lost to merges.
        let acc_s = clamp_magnitude(force / ms, cap);
        let acc_p = clamp_magnitude(force / mp_full, cap);
        let area2 = FLOAT_PI * sqr(lens_radius(rp, rs, distance));
        let dw = math_s_rotate(qs, ws) - math_s_rotate(qp, wp);
        let roll = dw * (ROLLING_FRICTION_MAGNITUDE * rho_s * lens_v * area2 * dw.length());
        let torque_p = (c - pp).cross(-force) + roll;
        let torque_s = (c - ps).cross(force) - roll;
        let wp_new = wp + math_s_rotate(quat_inverse(qp), torque_p) / moment_of_inertia(rp, mp_full) * delta;
        let ws_new = ws + math_s_rotate(quat_inverse(qs), torque_s) / moment_of_inertia(rs, ms_full) * delta;
        // The clamp reads the current masses.
        let wp_new = clamp_spin_rate(wp_new, wp, rp, mp, rho_p, g);
        let ws_new = clamp_spin_rate(ws_new, ws, rs, ms, rho_s, g);
        if let Some(p) = w.body_mut(pid) {
            p.velocity.value = vp - acc_p * delta;
        }
        if let Some(s) = w.body_mut(sid) {
            s.velocity.value = vs + acc_s * delta;
        }
        if let Some(p) = w.body_mut(pid) {
            p.angular_velocity.value = wp_new;
        }
        if let Some(s) = w.body_mut(sid) {
            s.angular_velocity.value = ws_new;
        }
    }
}
