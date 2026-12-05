//! The tile maths the CPU side does (SI §3.1, §3.4, §5): body direction → (u, v), cell areas, dispatch sizes and the
//! `DispatchPipeline` index table.

use glam::{Quat, Vec3};

use super::records::IndexEntry;
use crate::usim::spin::{normalize_f32, rotate_f32};

/// `quaternion.Euler(0, π/2, 0)` in f32 as Unity.Mathematics builds it (ZXY): `(0, sin(π/4), 0, cos(π/4))`, the
/// half angle from `MathF.PI / 2f`.
fn quarter_turn_about_y() -> Quat {
    let half = 0.5f32 * (std::f32::consts::PI / 2.0);
    Quat::from_xyzw(0.0, half.sin(), 0.0, half.cos())
}

/// SI §3.1: `LocalToSurface` (f32): `p' = rotate(Euler(0, π/2, 0), normalize(p))`, `u = 0.5 + atan2(p'.z, p'.x)/(2π)`,
/// `v = 0.5 + asin(p'.y)·(1/π)`. `divide_by_pi`: `SurfaceMaterialTransferSystem`'s `asin(p'.y) / MathF.PI` (the
/// impact and ejection systems multiply by `1f/MathF.PI`; the two can differ by 1 ulp).
pub(crate) fn local_to_surface(point: Vec3, divide_by_pi: bool) -> [f32; 2] {
    let p = rotate_f32(quarter_turn_about_y(), normalize_f32(point));
    let u = 0.5f32 + p.z.atan2(p.x) / (std::f32::consts::PI * 2.0);
    let v = if divide_by_pi {
        0.5f32 + p.y.asin() / std::f32::consts::PI
    } else {
        0.5f32 + p.y.asin() * (1.0f32 / std::f32::consts::PI)
    };
    [u, v]
}

/// SI §5: `cell_area(row)` = `(2π/TS.x)·|cos(row·π/TS.y) − cos((row+1)·π/TS.y)|`, the steradian area of a cell of a
/// tile row (f32).
pub fn cell_area(row: u32, tile_size: [u32; 2]) -> f32 {
    let pi = std::f32::consts::PI;
    let a = row as f32 * pi / tile_size[1] as f32;
    let b = (row + 1) as f32 * pi / tile_size[1] as f32;
    (2.0 * pi / tile_size[0] as f32) * (a.cos() - b.cos()).abs()
}

/// `ComputeShaderExtensions.SafeDispatch` (SI §5, §7): `max(1, TS/8)` groups per axis (integer division), z = count.
pub(crate) fn safe_dispatch(tile_size: [i32; 2], count: u32) -> [u32; 3] {
    [(tile_size[0] / 8).max(1) as u32, (tile_size[1] / 8).max(1) as u32, count]
}

/// SI §5.5 dispatch: `SortListJob` with `AtlasIndexComparer` (`float.CompareTo`, ascending). Unity's sort is unstable;
/// the port sorts stably (the records of one tile keep their order) [assumed equal for small lists].
pub(crate) fn sort_by_atlas<T>(records: &mut [T], atlas: impl Fn(&T) -> f32) {
    records.sort_by(|a, b| atlas(a).total_cmp(&atlas(b)));
}

/// SI §3.4: `BuildIndexLookupJob`: one `(atlasIndex, start, count)` per run of equal `(int)atlasIndex` in the sorted
/// records.
pub(crate) fn index_table(atlas_indices: &[f32]) -> Vec<IndexEntry> {
    let mut out = Vec::new();
    let Some(&first) = atlas_indices.first() else { return out };
    let mut count = 0;
    let mut start = 0;
    let mut current = first as i32;
    for (i, &a) in atlas_indices.iter().enumerate() {
        let a = a as i32;
        if a != current {
            out.push(IndexEntry { atlas_index: current, start, count });
            count = 0;
            start = i as i32;
            current = a;
        }
        count += 1;
    }
    out.push(IndexEntry { atlas_index: current, start, count });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn local_to_surface_directions() {
        // SI §3.1: p' = (p.z, p.y, −p.x): +Z is the tile centre, +Y the north pole (v = 1), −Y the south pole.
        assert!(close(local_to_surface(Vec3::Z, false), [0.5, 0.5]));
        assert!(close(local_to_surface(Vec3::new(0.0, 0.0, 7.0), true), [0.5, 0.5]), "normalised first");
        assert!(close(local_to_surface(Vec3::X, false), [0.25, 0.5]));
        assert!(close(local_to_surface(Vec3::NEG_X, false), [0.75, 0.5]));
        let north = local_to_surface(Vec3::Y, false);
        assert!((north[1] - 1.0).abs() < 1e-6);
        let south = local_to_surface(Vec3::NEG_Y, false);
        assert!(south[1].abs() < 1e-6);
        // The seam: −Z is u = 0 or 1 (atan2 of ±0 against −1).
        let seam = local_to_surface(Vec3::NEG_Z, false);
        assert!(seam[0].abs() < 1e-6 || (seam[0] - 1.0).abs() < 1e-6, "{seam:?}");
        assert!((seam[1] - 0.5).abs() < 1e-6);
        // 45° north on the centre meridian: v = 0.75.
        assert!(close(local_to_surface(Vec3::new(0.0, 1.0, 1.0), false), [0.5, 0.75]));
        // The two forms agree to an ulp.
        let d = Vec3::new(0.3, -0.7, 0.2);
        let (a, b) = (local_to_surface(d, false), local_to_surface(d, true));
        assert_eq!(a[0], b[0]);
        assert!((a[1] - b[1]).abs() <= f32::EPSILON);
    }

    #[test]
    fn cell_areas_sum_to_the_sphere() {
        let ts = [16, 8];
        let total: f32 = (0..ts[1]).map(|r| cell_area(r, ts) * ts[0] as f32).sum();
        assert!((total - 4.0 * std::f32::consts::PI).abs() < 1e-5);
        assert!((cell_area(0, ts) - cell_area(ts[1] - 1, ts)).abs() < 1e-6, "symmetric about the equator");
    }

    #[test]
    fn dispatch_sizes_and_index_table() {
        assert_eq!(safe_dispatch([1024, 512], 3), [128, 64, 3]);
        assert_eq!(safe_dispatch([4, 2], 1), [1, 1, 1], "tiles under 8 still get one group (SI §7)");
        assert_eq!(safe_dispatch([12, 6], 1), [1, 1, 1], "the remainder is left out (SI §7)");
        let t = index_table(&[-1.0, 0.0, 0.0, 3.0]);
        assert_eq!(
            t,
            vec![
                IndexEntry { atlas_index: -1, start: 0, count: 1 },
                IndexEntry { atlas_index: 0, start: 1, count: 2 },
                IndexEntry { atlas_index: 3, start: 3, count: 1 }
            ]
        );
        assert!(index_table(&[]).is_empty());
    }
}
