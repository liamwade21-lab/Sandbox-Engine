//! Spin and orientation, force and torque kicks (port guide §4 step 5; grav §5.10, §5.11; tidal §5.10), and Unity's
//! f32 quaternion maths they use (`data/v07/unimath/math.cs`), written out so the operation order is Unity's.
//!
//! Bodies with a `DeformationState` take the deformable branches (`DeformableTorqueJob`, `BodyOrientationIntegratorJob`:
//! tidal §5.10, grav §5.11): their inertia is the shape's, and the tidal torque `tides` writes into
//! `AngularAcceleration.Forces` is scaled by `1 - SC`.

use glam::{DVec3, Quat, Vec3};

use crate::usim::maths::{inverse, mul_vec, normalize_safe};
use crate::usim::tides::DeformationState;
use crate::usim::world::UsWorld;

/// `AngularAcceleration` (grav §3.1; tidal §3): accumulated by the tidal and precession systems, consumed and zeroed
/// by the orientation integrator.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AngularAcceleration {
    pub precession: DVec3,
    pub forces: DVec3,
}

// ---- Unity.Mathematics f32 quaternions ----------------------------------------------------------------------------

/// `math.dot(float4, float4)` of a quaternion with itself, summed left to right.
fn quat_dot(q: Quat) -> f32 {
    q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w
}

/// `math.mul(quaternion a, quaternion b)` (`math.cs:11706`).
pub(crate) fn quat_mul(a: Quat, b: Quat) -> Quat {
    Quat::from_xyzw(
        a.w * b.x + (a.x * b.w + a.y * b.z) - a.z * b.y,
        a.w * b.y + (a.y * b.w + a.z * b.x) - a.x * b.z,
        a.w * b.z + (a.z * b.w + a.x * b.y) - a.y * b.x,
        a.w * b.w + -(a.x * b.x + a.y * b.y) - a.z * b.z,
    )
}

/// `math.normalize(quaternion)` (`math.cs:11650`): `rsqrt(dot) * value`.
pub(crate) fn quat_normalize(q: Quat) -> Quat {
    let k = 1.0 / quat_dot(q).sqrt();
    Quat::from_xyzw(k * q.x, k * q.y, k * q.z, k * q.w)
}

/// `math.inverse(quaternion)` (`math.cs:11625`): `rcp(dot) * value * (-1, -1, -1, 1)`.
pub(crate) fn quat_inverse(q: Quat) -> Quat {
    let k = 1.0 / quat_dot(q);
    Quat::from_xyzw(-(k * q.x), -(k * q.y), -(k * q.z), k * q.w)
}

/// `math.mul(quaternion, float3)` = `math.rotate` (`math.cs:11712`).
pub(crate) fn rotate_f32(q: Quat, v: Vec3) -> Vec3 {
    let u = Vec3::new(q.x, q.y, q.z);
    let t = u.cross(v) * 2.0;
    v + t * q.w + u.cross(t)
}

/// `math.normalize(float3)`: `rsqrt(dot(x, x)) * x`.
pub(crate) fn normalize_f32(v: Vec3) -> Vec3 {
    v * (1.0 / (v.x * v.x + v.y * v.y + v.z * v.z).sqrt())
}

/// `MathS.Rotate(quaternion, double3)` (`GiantArmy.Mathematics/MathS.cs:788`): the unit vector is turned in f32 and
/// scaled back by the f64 length.
pub(crate) fn math_s_rotate(q: Quat, v: DVec3) -> DVec3 {
    let len = v.length();
    if len > 0.0 {
        return rotate_f32(q, (v / len).as_vec3()).as_dvec3() * len;
    }
    DVec3::ZERO
}

/// grav §5.10, tidal §5.10: `IntegrateOrientation` (`OrientationIntegratorSystem.cs:745`): the body-frame increment
/// `exp(ω dt / 2)`, right-multiplied, in f32.
pub(crate) fn integrate_orientation(dt: f64, q: Quat, w: DVec3) -> Quat {
    let half = w * dt * 0.5;
    let n = half.length();
    // (double)1e-6f.
    if n > 9.999999974752427E-07 {
        let s = half / n * n.sin();
        let b = Quat::from_xyzw(s.x as f32, s.y as f32, s.z as f32, n.cos() as f32);
        return quat_normalize(quat_mul(q, b));
    }
    let v = (w * DVec3::splat(dt * 0.5)).as_vec3();
    quat_normalize(quat_mul(q, Quat::from_xyzw(v.x, v.y, v.z, 1.0)))
}

// ---- Systems ------------------------------------------------------------------------------------------------------

/// grav §5.11: `ForceIntegrationSystem` (`ForceIntegrationSystem.cs:991`), once a frame before the integrator: every
/// `NBodyMember`'s `Force` and `Torque` (from the tools) kick its velocity and spin with last frame's `AdvanceTime`.
pub(crate) fn force_integration_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 {
        return;
    }
    let any = w.quirks.t1_2_torque_kick_any;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        if b.n_body_member.is_none() || b.is_light_only_sun() {
            continue;
        }
        let mass = b.mass.value;
        // grav §5.11 `ForceJob` (`:130`).
        if mass > 0.0 {
            b.velocity.value += b.force.value / mass * delta;
        }
        b.force.value = DVec3::ZERO;
        // grav §5.11 `TorqueJob` (`:440`), rigid bodies; `DeformableTorqueJob` (`:762`) for bodies with a
        // `DeformationState` (tidal §5.10).
        let t = b.torque.value;
        let gate = if any {
            // FR T1.2 fix: `math.any(torque != 0)` (`:442`, `:764`).
            t.x != 0.0 || t.y != 0.0 || t.z != 0.0
        } else {
            // grav §5.11 (US): `math.all(torque != 0)`: all three components non-zero.
            t.x != 0.0 && t.y != 0.0 && t.z != 0.0
        };
        if mass > 0.0 && gate {
            let q = quat_inverse(b.rotation.value);
            match b.deformation_state.as_deref() {
                Some(def) => {
                    // tidal §5.10: the shape's inertia over `M R²` (a sphere's is 5 times the rigid one).
                    // quirk kept (port guide §6.2): force-tool torque uses 5x the inertia on deformable bodies.
                    let r2 = mass * b.radius.value * b.radius.value;
                    let a = crate::usim::maths::div(&inverse(&def.inertia_tensor()), r2);
                    b.angular_velocity.value += mul_vec(&a, math_s_rotate(q, t)) * delta;
                }
                None => {
                    // `Equations.Sphere.MomentOfInertia(radius, mass)` (`DOTS/Equations.cs:683`).
                    let inertia = 0.4 * mass * b.radius.value * b.radius.value;
                    b.angular_velocity.value += math_s_rotate(q, t / inertia) * delta;
                }
            }
        }
        // Outside the gate: a rejected torque is thrown away, not deferred.
        b.torque.value = DVec3::ZERO;
    }
}

/// tidal §5.10: `BodyOrientationIntegratorJob.Execute` (`OrientationIntegratorSystem.cs:440-478`): after the turn, the
/// precession rotates the spin about the angular-momentum direction, the shape's change of inertia is taken out while
/// the deformation is resolved, and the tidal torque is added, all scaled by `dt (1 - SC)`.
// quirk kept (port guide §6.2): the precession angle is always positive about the angular-momentum direction.
fn integrate_deformable_spin(dt: f64, w: DVec3, aa: &AngularAcceleration, def: &DeformationState) -> DVec3 {
    let mut w = w;
    let s = dt * (1.0 - def.stability_criterion);
    let ib = def.inertia_tensor();
    // `math.mul(I, (float3)ω)`: the spin rounded to f32.
    let d = normalize_safe(mul_vec(&ib, w.as_vec3().as_dvec3()));
    let wperp = (w - d * w.dot(d)).length();
    let dp = aa.precession * s;
    let angle = (dp - d * dp.dot(d)).length() / wperp;
    if wperp < 1E-12 || angle < 1E-12 {
        w += dp;
    } else {
        // `quaternion.AxisAngle((float3)d, (float)angle)` = `(axis sin(angle / 2), cos(angle / 2))`, f32.
        let half = 0.5 * angle as f32;
        let (sin, cos) = ((half as f64).sin() as f32, (half as f64).cos() as f32);
        let axis = d.as_vec3();
        let rot = Quat::from_xyzw(axis.x * sin, axis.y * sin, axis.z * sin, cos);
        if normalize_safe(w.cross(d)) == DVec3::ZERO {
            w += dp;
        } else {
            w = rotate_f32(rot, w.as_vec3()).as_dvec3();
        }
    }
    if def.stability_criterion == 0.0 {
        w -= mul_vec(&inverse(&ib), mul_vec(&def.inertia_tensor_rate(), w)) * s;
    }
    w + aa.forces * s
}

/// grav §5.10, tidal §5.10: `OrientationIntegratorSystem`'s two jobs, once a substep for every `NBodyMember` with the
/// global substep `dt`: the rigid `OrientationIntegratorJob` (`:136`) and, for bodies with a `DeformationState`,
/// `BodyOrientationIntegratorJob` (`:440`). The accelerations `tides` wrote last frame are used on the first substep
/// that runs, then zeroed (tidal §4).
pub(crate) fn orientation_integrator_system(w: &mut UsWorld) {
    let dt = w.state.step_context.timestep;
    if dt <= 0.0 {
        return;
    }
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        if b.n_body_member.is_none() || b.is_light_only_sun() {
            continue;
        }
        b.rotation.value = integrate_orientation(dt, b.rotation.value, b.angular_velocity.value);
        let aa = &mut b.angular_acceleration;
        match b.deformation_state.as_deref() {
            Some(def) => b.angular_velocity.value = integrate_deformable_spin(dt, b.angular_velocity.value, aa, def),
            None => b.angular_velocity.value += (aa.precession + aa.forces) * dt,
        }
        aa.precession = DVec3::ZERO;
        aa.forces = DVec3::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::body::{Body, BodyKind};
    use crate::usim::config::Settings;
    use crate::usim::ids::BodyId;
    use crate::usim::quirks::Quirks;

    /// One golden frame at 600 s/s (port guide §5.4).
    const FRAME: f64 = 10.000000521540642;

    fn earth_world(quirks: Quirks) -> (UsWorld, BodyId) {
        let mut w = UsWorld::new(Settings::default(), quirks, 600.0);
        let mut b = Body::new(BodyKind::Celestial);
        b.mass.value = 5.9722e24;
        b.radius.value = 6.371e6;
        let id = w.add_body(b).unwrap();
        w.try_init_bodies();
        w.state.advance_time = FRAME;
        (w, id)
    }

    fn spin_kick(torque: DVec3, fix: bool) -> f64 {
        let (mut w, id) = earth_world(Quirks { t1_2_torque_kick_any: fix, ..Quirks::universe_sandbox() });
        let b = w.body_mut(id).unwrap();
        // The script's Earth, rigid (`TorqueJob`; FR's example uses `0.4 M R²`).
        b.deformation_state = None;
        b.mass.value = 5.9724e24;
        b.torque.value = torque;
        force_integration_system(&mut w);
        let b = w.body(id).unwrap();
        assert_eq!(b.torque.value, DVec3::ZERO, "the torque is used up either way");
        b.angular_velocity.value.length()
    }

    #[test]
    fn torque_kick_all_and_t1_2_any() {
        // FR T1.2 worked example (tools/t22_torque.py), Earth, identity rotation, one golden frame.
        let near = |x: f64, printed: f64| assert!(((x - printed) / printed).abs() < 1e-4, "{x:e} vs {printed:e}");
        assert_eq!(spin_kick(DVec3::new(0.0, 0.0, 1e26), false), 0.0, "US: a zero component blocks the kick");
        near(spin_kick(DVec3::new(0.0, 0.0, 1e26), true), 1.0313e-11);
        // The script's "7e25" is 7.0710678e25 (1e26 / sqrt 2).
        let t = 7.0710678e25;
        assert_eq!(spin_kick(DVec3::new(t, 0.0, t), false), 0.0);
        near(spin_kick(DVec3::new(t, 0.0, t), true), 1.0313e-11);
        near(spin_kick(DVec3::new(t, 1e-30, t), false), 1.0313e-11);
        near(spin_kick(DVec3::new(t, 1e-30, t), true), 1.0313e-11);
    }

    #[test]
    fn deformable_torque_uses_the_shapes_inertia() {
        // grav §5.11, tidal §5.10 `DeformableTorqueJob`: `inverse(InertiaTensor) / (M R²)`; a sphere's shape inertia is
        // 2I, so the kick is 1 / (2 M R²), 5 times smaller than the rigid `0.4 M R²` one. The T1.2 gate is the same.
        let (mut w, id) = earth_world(Quirks::universe_sandbox());
        let t = DVec3::new(1e26, 2e26, -3e26);
        w.body_mut(id).unwrap().torque.value = t;
        force_integration_system(&mut w);
        let b = w.body(id).unwrap();
        let expected = t / (2.0 * b.mass.value * b.radius.value * b.radius.value) * FRAME;
        assert!((b.angular_velocity.value - expected).length() < 1e-6 * expected.length(), "{}", b.angular_velocity.value);
        assert_eq!(b.torque.value, DVec3::ZERO);
    }

    #[test]
    fn force_kick_uses_last_frames_advance() {
        let (mut w, id) = earth_world(Quirks::universe_sandbox());
        w.body_mut(id).unwrap().force.value = DVec3::new(5.9722e24, 0.0, 0.0);
        force_integration_system(&mut w);
        let b = w.body(id).unwrap();
        assert_eq!(b.velocity.value, DVec3::new(FRAME, 0.0, 0.0));
        assert_eq!(b.force.value, DVec3::ZERO);
        // No time advanced last frame: nothing happens, the force waits.
        w.state.advance_time = 0.0;
        w.body_mut(id).unwrap().force.value = DVec3::X;
        force_integration_system(&mut w);
        assert_eq!(w.body(id).unwrap().force.value, DVec3::X);
    }

    #[test]
    fn free_spin_keeps_its_rate() {
        // port guide §4 step 5: a free spinning body keeps |ω|; its rotation turns by ω t about the spin axis.
        let (mut w, id) = earth_world(Quirks::universe_sandbox());
        let omega = DVec3::new(0.0, 7.2921159e-5, 0.0);
        w.body_mut(id).unwrap().angular_velocity.value = omega;
        w.state.step_context.timestep = 60.0;
        for _ in 0..100 {
            orientation_integrator_system(&mut w);
        }
        let b = w.body(id).unwrap();
        assert_eq!(b.angular_velocity.value, omega);
        let (axis, angle) = b.rotation.value.to_axis_angle();
        assert!((axis - Vec3::Y).length() < 1e-5, "{axis}");
        let expected = (omega.y * 60.0 * 100.0) as f32;
        assert!((angle - expected).abs() < 1e-4, "{angle} vs {expected}");
        assert!((quat_dot(b.rotation.value) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn small_angle_branch_and_accelerations_consumed() {
        // Below the 1e-6f half-angle the increment is (ω dt / 2, 1), normalised.
        let q = integrate_orientation(1.0, Quat::IDENTITY, DVec3::new(1e-7, 0.0, 0.0));
        assert_eq!(q, quat_normalize(Quat::from_xyzw(5e-8, 0.0, 0.0, 1.0)));
        let (mut w, id) = earth_world(Quirks::universe_sandbox());
        w.body_mut(id).unwrap().angular_acceleration =
            AngularAcceleration { precession: DVec3::new(1e-9, 0.0, 0.0), forces: DVec3::new(0.0, 2e-9, 0.0) };
        w.state.step_context.timestep = 10.0;
        orientation_integrator_system(&mut w);
        let b = w.body(id).unwrap();
        assert_eq!(b.angular_velocity.value, DVec3::new(1e-8, 2e-8, 0.0));
        assert_eq!(b.angular_acceleration, AngularAcceleration::default());
    }

    #[test]
    fn unity_quaternion_maths() {
        let a = Quat::from_rotation_y(0.3);
        let b = Quat::from_rotation_x(-0.7);
        assert!(quat_mul(a, b).abs_diff_eq(a * b, 1e-6));
        assert!(quat_mul(a, quat_inverse(a)).abs_diff_eq(Quat::IDENTITY, 1e-6));
        let v = Vec3::new(0.2, -1.0, 3.0);
        assert!(rotate_f32(a, v).abs_diff_eq(a * v, 1e-5));
        assert_eq!(math_s_rotate(a, DVec3::ZERO), DVec3::ZERO);
    }
}
