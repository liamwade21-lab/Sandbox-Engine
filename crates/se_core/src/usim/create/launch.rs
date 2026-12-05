//! US's launch maths (BC §5.8, `body-creation/launching.md`): the Collision preset's "touch at speed v after t
//! seconds" and the Add tool's Launch mode (spawn point, automatic launch speed, the velocity at release). Pure
//! functions: the game's path preview uses them.

use glam::{DVec3, Vec3};

/// The Add tool's `LaunchVelocity` default and its fallback with no attracting body (launching.md, data model).
pub const DEFAULT_LAUNCH_VELOCITY: f64 = 10000.0;

/// The Add tool's spawn distance on desktop, in radii of the thrown body (`AddBodyTool.cs:288`, an f32 `8f`).
pub const SPAWN_DISTANCE_RADII: f64 = 8.0;

/// launching.md §1: `Equations.Physics.Gravity.Acceleration(M, d, G) = (0 - G M) / d²` (negative = toward).
pub fn gravity_acceleration(mass: f64, distance: f64, g: f64) -> f64 {
    (0.0 - g * mass) / (distance * distance)
}

/// launching.md §2: `DistanceFromFreeFallTimeWithNoAcceleration`: the centre gap at which, closing at a constant
/// speed, the surfaces touch after `t`.
pub fn distance_from_free_fall_time_with_no_acceleration(ra: f64, rb: f64, speed_toward: f64, t: f64) -> f64 {
    ra + rb + speed_toward * t
}

/// launching.md §3: `DistanceAndInitialVelocity`, the test-particle overload (A fixed, B massless): the fall run
/// backwards from contact, semi-implicit Euler, `dt = t / 10000`, `while s < t` (10000 or 10001 steps). Returns the
/// start gap and B's initial speed toward A.
pub fn distance_and_initial_velocity_test_particle(ma: f64, ra: f64, rb: f64, final_speed: f64, t: f64, g: f64) -> (f64, f64) {
    let offset = 0.0;
    let mut d = ra + rb;
    let mut v = 0.0 - final_speed;
    let dt = t / 10000.0;
    let mut s = 0.0;
    while s < t {
        v -= gravity_acceleration(ma, d - offset, g) * dt;
        d += (0.0 - v) * dt;
        s += dt;
    }
    (d, 0.0 - v)
}

/// launching.md §4: `DistanceAndInitialVelocity`, the two-body overload (the Collision preset's): both bodies fall,
/// each pulled with the gap from before the step. Returns the start gap and the closing speed (positive = toward).
pub fn distance_and_initial_velocity(ma: f64, ra: f64, mb: f64, rb: f64, final_speed: f64, t: f64, g: f64) -> (f64, f64) {
    let mut xa = 0.0;
    let mut xb = ra + rb;
    let mut va = 0.0;
    let mut vb = 0.0 - final_speed;
    let dt = t / 10000.0;
    let mut s = 0.0;
    while s < t {
        vb -= gravity_acceleration(ma, xb - xa, g) * dt;
        va += gravity_acceleration(mb, xb - xa, g) * dt;
        xa -= va * dt;
        xb += (0.0 - vb) * dt;
        s += dt;
    }
    (xb - xa, 0.0 - vb + va)
}

/// launching.md §5: the Collision preset's start gap and closing speed for one collider (`CollisionPreset.cs:228-232`):
/// with `velocity_is_impact_velocity` the backward fall of [`distance_and_initial_velocity`], else the constant-speed
/// gap at `speed`; a gap below contact (not a NaN one) falls back to the constant-speed gap at `speed`.
#[allow(clippy::too_many_arguments)]
pub fn collision_preset_start(
    ma: f64,
    ra: f64,
    mb: f64,
    rb: f64,
    speed: f64,
    t: f64,
    g: f64,
    velocity_is_impact_velocity: bool,
) -> (f64, f64) {
    let (mut gap, mut initial_speed) = if velocity_is_impact_velocity {
        distance_and_initial_velocity(ma, ra, mb, rb, speed, t, g)
    } else {
        // `initialVelocityB` keeps its value from before the loop, `Speed`.
        (distance_from_free_fall_time_with_no_acceleration(ra, rb, speed, t), speed)
    };
    if gap < ra + rb {
        initial_speed = speed;
        gap = distance_from_free_fall_time_with_no_acceleration(ra, rb, speed, t);
    }
    (gap, initial_speed)
}

/// launching.md §7: the pending body's place, `camera + ray × R_body × 8` on the cursor ray.
pub fn spawn_position(camera_position: DVec3, ray_direction: DVec3, body_radius: f64) -> DVec3 {
    camera_position + ray_direction * body_radius * SPAWN_DISTANCE_RADII
}

/// `Vector3D.Normalize` / `UnitDirection`: zero stays zero.
fn unit(v: DVec3) -> DVec3 {
    let l2 = v.length_squared();
    if l2 == 0.0 {
        DVec3::ZERO
    } else {
        v * (1.0 / l2.sqrt())
    }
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

/// launching.md §6: `Utilities.CalcOrbit2DVelocity` with a parent at rest at the origin: the horizontal circular
/// velocity.
fn calc_orbit_2d_velocity(position: DVec3, parent_mass: f64, g: f64) -> DVec3 {
    let dir = unit(position);
    let r = position.length();
    let s = if r > 0.0 { (g * parent_mass / r).sqrt() } else { 0.0 };
    let mut v = DVec3::new(dir.z.abs() * s, 0.0, dir.x.abs() * s);
    if 0.0 > position.x {
        v.z = -v.z;
    }
    if 0.0 < position.z {
        v.x = -v.x;
    }
    v
}

/// launching.md §6: `Utilities.UpAxis(a, b) = unit(((b - a) × UP) × (b - a))`.
fn up_axis(a: DVec3, b: DVec3) -> DVec3 {
    let d = b - a;
    unit(d.cross(DVec3::Y).cross(d))
}

/// launching.md §6: `Utilities.RightAngleToNormal(n, b)` in f32 (Unity `Vector3`, `Matrix4x4.MultiplyPoint`).
fn right_angle_to_normal(normal: DVec3, base: DVec3) -> DVec3 {
    let n = normal.as_vec3();
    let b = base.as_vec3();
    let r0 = unity_normalize(n.cross(Vec3::Z));
    let r2 = unity_normalize(n.cross(Vec3::Z).cross(n));
    unity_normalize(Vec3::new(r0.dot(b), n.dot(b), r2.dot(b))).as_dvec3()
}

/// launching.md §6: `Utilities.CalcOrbit3DVelocity(pos, parentPos, parentVel, M, G)` (the five-argument "tilted"
/// one Launch mode uses): the circular speed `sqrt(G M / r)` along a tangent turned into the local up's frame. A NaN
/// or infinite G becomes the literal G; 0 stays 0 (gravity off).
pub fn calc_orbit_3d_velocity_tilted(position: DVec3, parent_position: DVec3, parent_velocity: DVec3, parent_mass: f64, g: f64) -> DVec3 {
    let g = if g.is_finite() { g } else { 6.6740831E-11 };
    let mut h = position - parent_position;
    let r = h.length();
    h.y = 0.0;
    h = unit(h) * r;
    let v2 = calc_orbit_2d_velocity(h, parent_mass, g);
    let u = right_angle_to_normal(up_axis(parent_position, position), unit(v2));
    parent_velocity + u * v2.length()
}

/// The strongest attractor's state for the Add tool's automatic speed (US picks it by the largest `G M / d³`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaunchAttractor {
    pub position: DVec3,
    pub velocity: DVec3,
    pub mass: f64,
}

/// launching.md §7: `AddBodyTool.UpdateAutoLaunchVelocity` in Launch mode: the circular speed about the attractor
/// at the spawn point, relative to the camera target, × the factor; 10000 when nothing attracts.
pub fn auto_launch_velocity(
    spawn: DVec3,
    attractor: Option<LaunchAttractor>,
    camera_target_velocity: Option<DVec3>,
    launch_velocity_factor: f64,
    g: f64,
) -> f64 {
    let Some(a) = attractor else { return DEFAULT_LAUNCH_VELOCITY };
    let mut v = calc_orbit_3d_velocity_tilted(spawn, a.position, a.velocity, a.mass, g);
    if v.length().is_nan() {
        return DEFAULT_LAUNCH_VELOCITY;
    }
    if let Some(t) = camera_target_velocity {
        v -= t;
    }
    v.length() * launch_velocity_factor
}

/// launching.md §7: the velocity a launched body gets at release, `ray × LaunchVelocity × factor + target velocity`.
// quirk kept (BC §5.8): with the automatic speed the factor is applied twice (once in `auto_launch_velocity`),
// harmless at the default 1.0.
pub fn launch_velocity(ray_direction: DVec3, launch_velocity: f64, launch_velocity_factor: f64, camera_target_velocity: Option<DVec3>) -> DVec3 {
    ray_direction * launch_velocity * launch_velocity_factor + camera_target_velocity.unwrap_or(DVec3::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M_EARTH: f64 = 5.97219E+24;
    const R_EARTH: f64 = 6371010.0;
    const G: f64 = 6.6740831E-11;

    /// launching.md's worked example: Earth and a 50 km, 1.4e18 kg rock, 20 km/s at contact (digits:
    /// `data/t21/launch_example.txt`, printed to 3 and 6 decimals).
    #[test]
    fn worked_example() {
        let d0 = distance_from_free_fall_time_with_no_acceleration(R_EARTH, 50000.0, 20000.0, 600.0);
        assert_eq!(d0, 18421010.0);
        let (d1, v1) = distance_and_initial_velocity_test_particle(M_EARTH, R_EARTH, 50000.0, 20000.0, 600.0, G);
        assert!((d1 - 17595754.961).abs() < 5e-4 && (v1 - 17920.475249).abs() < 5e-7, "{d1} {v1}");
        let (d2, v2) = distance_and_initial_velocity(M_EARTH, R_EARTH, 1.4e18, 50000.0, 20000.0, 600.0, G);
        assert!((d2 - 17595754.764).abs() < 5e-4 && (v2 - 17920.474747).abs() < 5e-7, "{d2} {v2}");
        let (d3, v3) = distance_and_initial_velocity(M_EARTH, R_EARTH, 1.4e18, 50000.0, 20000.0, 3600.0, G);
        assert!((d3 - 69271860.589).abs() < 5e-4 && (v3 - 16949.552732).abs() < 5e-7, "{d3} {v3}");
        // A non-positive or NaN time never steps: touching, at the final speed.
        assert_eq!(distance_and_initial_velocity(M_EARTH, R_EARTH, 1.0, 1.0, 5.0, f64::NAN, G), (R_EARTH + 1.0, 5.0));
    }

    #[test]
    fn collision_preset_falls_back_below_contact() {
        // launching.md §5, edge cases: the preset's own numbers when the fall is fine; the constant-speed gap when
        // not impact speed; and `Speed = 0` in impact mode always ends in the fallback (touching, at rest).
        let (d, v) = collision_preset_start(M_EARTH, R_EARTH, 1.4e18, 50000.0, 20000.0, 600.0, G, true);
        assert_eq!((d, v), distance_and_initial_velocity(M_EARTH, R_EARTH, 1.4e18, 50000.0, 20000.0, 600.0, G));
        let (d, v) = collision_preset_start(M_EARTH, R_EARTH, 1.4e18, 50000.0, 20000.0, 600.0, G, false);
        assert_eq!((d, v), (18421010.0, 20000.0));
        let (gap, _) = distance_and_initial_velocity(M_EARTH, R_EARTH, 1.4e18, 50000.0, 0.0, 600.0, G);
        assert!(gap < R_EARTH + 50000.0, "the backward fall ends inside contact: {gap}");
        let (d, v) = collision_preset_start(M_EARTH, R_EARTH, 1.4e18, 50000.0, 0.0, 600.0, G, true);
        assert_eq!((d, v), (R_EARTH + 50000.0, 0.0));
    }

    #[test]
    fn add_tool_auto_speed() {
        // launching.md's example: camera 20,000 km from Earth aiming at it, the rock spawned 8 radii (400 km) ahead,
        // 19,600 km from the centre; target = Earth: 4509.564 m/s. Gravity off: 0. Nothing attracting: 10000.
        let camera = DVec3::new(20000e3, 0.0, 0.0);
        let spawn = spawn_position(camera, DVec3::NEG_X, 50000.0);
        assert_eq!(spawn, DVec3::new(19600e3, 0.0, 0.0));
        let earth = LaunchAttractor { position: DVec3::ZERO, velocity: DVec3::new(0.0, 0.0, 29780.0), mass: M_EARTH };
        let v = auto_launch_velocity(spawn, Some(earth), Some(earth.velocity), 1.0, G);
        assert!((v - 4509.564).abs() < 5e-4, "{v}");
        // Off the orbit plane too: only the magnitude counts when the target moves with the attractor.
        let above = spawn_position(DVec3::new(10000e3, 15000e3, -9000e3), DVec3::ZERO, 1.0);
        let r = above.length();
        let v = auto_launch_velocity(above, Some(earth), Some(earth.velocity), 1.0, G);
        assert!((v / (G * M_EARTH / r).sqrt() - 1.0).abs() < 1e-6, "{v}");
        assert_eq!(auto_launch_velocity(spawn, Some(earth), Some(earth.velocity), 1.0, 0.0), 0.0);
        assert_eq!(auto_launch_velocity(spawn, None, None, 1.0, G), DEFAULT_LAUNCH_VELOCITY);
        // At release: the factor again, plus the target's velocity.
        let out = launch_velocity(DVec3::NEG_X, 4509.564, 2.0, Some(earth.velocity));
        assert_eq!(out, DVec3::new(-9019.128, 0.0, 29780.0));
    }
}
