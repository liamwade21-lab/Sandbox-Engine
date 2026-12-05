//! A new body's orientation and spin (BC §3, §5.1): the catalog axis, `LookRotation(orthogonal(axis), axis)`, and the
//! `RotationPeriod` setter, which spins the body about its own `_rotationAxis` (`Vector3D.Down` for a new body).

use glam::{DVec3, Mat3, Quat, Vec3};

/// US's spin of a new body: the ECS `Rotation` (f32, body to world) and `AngularVelocity` (rad/s, body frame).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SpinState {
    pub rotation: Quat,
    pub angular_velocity: DVec3,
}

impl Default for SpinState {
    /// `new Body()`: identity orientation, no spin (`Body.cs:2706-2750`).
    fn default() -> Self {
        SpinState { rotation: Quat::IDENTITY, angular_velocity: DVec3::ZERO }
    }
}

/// `Vector3D.UnitDirection`: `v × (1 / sqrt(|v|²))`, zero stays zero.
fn unit_direction(v: DVec3) -> DVec3 {
    let l2 = v.length_squared();
    if l2 == 0.0 {
        return DVec3::ZERO;
    }
    v * (1.0 / l2.sqrt())
}

/// `Vector3D.Cross`.
fn cross(a: DVec3, b: DVec3) -> DVec3 {
    DVec3::new(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x)
}

/// BC §5.1: `SurfaceAtmosphereUtils.GetInitialWorldSpaceRotationAxis(RA, Dec)`: `DistanceRaDecToXYZ(1, RA, Dec)`
/// (with `OrbitalElementsUtils.RotateVector3D`'s swap into US's Y-up frame), then equatorial to ecliptic.
pub(super) fn initial_world_space_rotation_axis(ra_deg: f64, dec_deg: f64) -> DVec3 {
    let ra = ra_deg * (std::f64::consts::PI / 180.0);
    let dec = dec_deg * (std::f64::consts::PI / 180.0);
    let c = dec.cos();
    let (x, y, z) = (c * ra.cos(), c * ra.sin(), dec.sin());
    let v = DVec3::new(-x, z, -y);
    if v.length() <= 0.0 {
        return v;
    }
    let e: f64 = 0.4090926102968565;
    DVec3::new(v.x, e.cos() * v.y + e.sin() * v.z, -e.sin() * v.y + e.cos() * v.z)
}

/// `Vector3D.GenerateOrthogonalVector`.
fn generate_orthogonal_vector(v: DVec3) -> DVec3 {
    let v = unit_direction(v);
    if v.x > -0.95 && v.x < 0.95 {
        return cross(v, DVec3::X);
    }
    if v.y > -0.95 && v.y < 0.95 {
        return cross(v, DVec3::Y);
    }
    // `Vector3D.Backward` is +Z.
    cross(v, DVec3::Z)
}

/// Unity's `Vector3.Normalize`: zero at or below a magnitude of 1e-5.
fn unity_normalize(v: Vec3) -> Vec3 {
    let m = ((v.x * v.x + v.y * v.y + v.z * v.z) as f64).sqrt() as f32;
    if m > 1e-5 {
        v / m
    } else {
        Vec3::ZERO
    }
}

/// Unity's `Quaternion.LookRotation(forward, up)` (left-handed: +Z forward, +Y up), in f32. [assumed] Unity's
/// native code builds the basis `right = up × forward`, `up' = forward × right` and converts it the usual way; its
/// last bit may differ.
fn look_rotation(forward: Vec3, up: Vec3) -> Quat {
    let f = unity_normalize(forward);
    if f == Vec3::ZERO {
        return Quat::IDENTITY;
    }
    let r = unity_normalize(up.cross(f));
    let u = f.cross(r);
    Quat::from_mat3(&Mat3::from_cols(r, u, f))
}

/// BC §5.1: `body.UnityOrientation = LookRotation(GenerateOrthogonalVector(axis), axis)` (`Vector3D.ToVector3`).
pub(super) fn orientation_from_axis(axis: DVec3) -> Quat {
    look_rotation(generate_orthogonal_vector(axis).as_vec3(), axis.as_vec3())
}

/// BC §5.1: the `RotationPeriod` setter on a new body: a negative period flips `_rotationAxis` (`Vector3D.Down`) and
/// is made positive; `AngularVelocity = AngularVelocityFromRotationPeriod(P, axis) = unit(axis) × 2π / P` (zero
/// for 0 or a non-finite P).
pub(super) fn angular_velocity_from_period(period: f64) -> DVec3 {
    let (axis, p) = if period < 0.0 { (DVec3::Y, -period) } else { (DVec3::NEG_Y, period) };
    if p != 0.0 && p.is_finite() {
        unit_direction(axis) * (std::f64::consts::PI * 2.0) / p
    } else {
        DVec3::ZERO
    }
}

/// BC §5.4: `Utilities.AngularFrequencyToRotationPeriod(ω°/day) = 360 / ω × 86400`.
pub(super) fn angular_frequency_to_rotation_period(omega: f64) -> f64 {
    360.0 / omega * 86400.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_axis_and_spin() {
        // BC §5.1: an unknown planet's axis is `Vector3D.Up`; its orthogonal vector is `Up × Right = (0, 0, -1)`, so
        // `LookRotation((0, 0, -1), Up)` is half a turn about Y.
        assert_eq!(generate_orthogonal_vector(DVec3::Y), DVec3::new(0.0, 0.0, -1.0));
        let q = orientation_from_axis(DVec3::Y);
        assert!((q.dot(Quat::from_xyzw(0.0, 1.0, 0.0, 0.0)).abs() - 1.0).abs() < 1e-7, "{q:?}");
        assert!((q * Vec3::Y - Vec3::Y).length() < 1e-6, "the body's Y is the axis");
        // A prograde day spins about the body's -Y (the new body's `_rotationAxis`), a retrograde one about +Y.
        let w = angular_velocity_from_period(86400.0);
        assert_eq!(w, DVec3::new(0.0, -std::f64::consts::PI * 2.0 / 86400.0, 0.0));
        assert_eq!(angular_velocity_from_period(-86400.0), -w);
        assert_eq!(angular_velocity_from_period(0.0), DVec3::ZERO);
        // The Moon's 13.17635815°/day (its `AngularFrequency`) is a 27.32 day period.
        assert!((angular_frequency_to_rotation_period(13.17635815) / 86400.0 - 27.3216).abs() < 1e-3);
    }

    #[test]
    fn catalog_axis_is_tilted_by_the_obliquity() {
        // RA 0, Dec 90 (Earth's row): the celestial pole, (0, 1, 0) in US's frame, tipped by 0.40909 rad into the
        // ecliptic frame: (0, cos ε, -sin ε).
        let a = initial_world_space_rotation_axis(0.0, 90.0);
        let e: f64 = 0.4090926102968565;
        assert!((a - DVec3::new(0.0, e.cos(), -e.sin())).length() < 1e-15, "{a}");
        let q = orientation_from_axis(a);
        assert!((q * Vec3::Y - a.as_vec3()).length() < 1e-6);
    }
}
