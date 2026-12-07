//! Where a body's surface tile lies on the body (SI §3.1's `LocalToSurface` and its inverse): the ONE mapping between a
//! tile's u, v and a direction in the body's frame. Seeding reads SE's terrain at `tile_direction` of each texel
//! (`seed.rs`); the ground's shader finds its texel by `tile_uv` of its own direction (`usim/surface/dent.wesl`
//! `dent_coord`, the same formula in WGSL), and so does the CPU copy (`walk.rs`). u = 0.5 is the body's +Z, u grows eastward (towards -X), v = 0 is the south pole; texel (i, j)
//! of a `w × h` tile lies at u = i / w, v = j / h. The tile's frame is the world body's own, SE's body frame turned by
//! `frames::BODY_TURN` (the identity: both put the pole on +Y), which `SurfaceDraw` hands the ground as `turn`.

use std::f64::consts::{PI, TAU};

use bevy::math::{DMat3, DVec3};

use super::super::frames::BODY_TURN;

/// The turn from SE's body frame to the tile's frame.
pub(super) fn tile_turn() -> DMat3 {
    DMat3::from_quat(BODY_TURN)
}

/// The unit direction (tile frame) of tile coordinates `u`, `v` (0..1).
pub(super) fn tile_direction(u: f64, v: f64) -> DVec3 {
    let (lat, lon) = ((v - 0.5) * PI, (u - 0.5) * TAU);
    DVec3::new(-lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos())
}

/// The tile coordinates (u in 0..1, v in 0..1) of a direction (tile frame, any length but 0): `tile_direction`
/// turned round.
pub(super) fn tile_uv(d: DVec3) -> (f64, f64) {
    let d = d.normalize();
    ((0.5 + (-d.x).atan2(d.z) / TAU).rem_euclid(1.0), 0.5 + d.y.clamp(-1.0, 1.0).asin() / PI)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_directions_are_one_mapping() {
        for (u, v) in [(0.5, 0.5), (0.0, 0.5), (0.25, 0.1), (0.999, 0.97), (0.73, 0.003)] {
            let (u2, v2) = tile_uv(tile_direction(u, v));
            assert!((u2 - u).abs() < 1e-12 && (v2 - v).abs() < 1e-12, "{u} {v}: {u2} {v2}");
        }
        assert!((tile_direction(0.5, 0.5) - DVec3::Z).length() < 1e-12);
        assert!((tile_direction(0.75, 0.5) + DVec3::X).length() < 1e-12, "east of +Z is -X");
        assert!(tile_direction(0.3, 0.0).y < -0.999 && tile_direction(0.3, 1.0).y > 0.999);
        assert_eq!(tile_turn(), DMat3::IDENTITY);
    }

    /// The ground's shader computes the same u, v (`usim/surface/dent.wesl` `dent_coord`, which planet.wesl and the
    /// scatter call): its formula is this one's.
    #[test]
    fn the_ground_finds_its_texel_by_the_same_formula() {
        let s = crate::shader_text::shader("usim/surface/dent.wesl");
        assert!(s.contains("0.5 + atan2(-p.x, p.z) / (2.0 * DENT_PI)"), "u");
        assert!(s.contains("0.5 + asin(clamp(p.y, -1.0, 1.0)) / DENT_PI"), "v");
        for user in ["planet.wesl", "scatter.wesl"] {
            assert!(crate::shader_text::shader(user).contains("import super::usim::surface::dent::{dent_coord"), "{user}");
        }
    }
}
