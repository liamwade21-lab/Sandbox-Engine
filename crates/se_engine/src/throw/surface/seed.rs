//! Seeding a collision's target tile from the game's own planet (the decompile's `body-creation/seeding.md` §4.3-§4.5,
//! architecture-throw.md B5), so starting a collision changes nothing about its surface: each texel's height is the
//! game's own ground at the texel's direction (SI §3.1's cell → direction rule, in the body's frame, which is the
//! world body's own: `frames::BODY_TURN` is the identity), sampled from the terrain's loaded nodes as the camera and
//! the walker see them, and the sea is the game's sea level (0 m on a body with an ocean). Two million texels are
//! sampled off the main thread, in bands; the seed reaches the world through `UsWorld::seed_surface`.

use std::f64::consts::{PI, TAU};

use bevy::math::DVec3;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use se_core::usim::surface::SurfaceSeed;

use crate::terrain::GroundSampler;

/// How many tasks share a seed's rows.
const BANDS: u32 = 16;

/// The body-local direction of texel (i, j) of a `size` tile: SI §3.1 `LocalToSurface` turned round
/// (`u = 0.5 + atan2(−p.x, p.z)/2π`, `v = 0.5 + asin(p.y)/π`, texel (i, j) at `u = i/w`, `v = j/h`: row 0 the south
/// pole, `u = 0.5` the body's +Z).
pub(super) fn texel_direction(i: u32, j: u32, size: [u32; 2]) -> DVec3 {
    let u = f64::from(i) / f64::from(size[0]);
    let v = f64::from(j) / f64::from(size[1]);
    let (lat, lon) = ((v - 0.5) * PI, (u - 0.5) * TAU);
    DVec3::new(-lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos())
}

/// Rows `rows` of the tile's heights (m above the terrain's datum; NaN where nothing is loaded).
fn band(sample: &dyn Fn(DVec3) -> Option<f64>, rows: std::ops::Range<u32>, size: [u32; 2]) -> Vec<f32> {
    let mut out = Vec::with_capacity((rows.len() as u32 * size[0]) as usize);
    for j in rows {
        for i in 0..size[0] {
            out.push(sample(texel_direction(i, j, size)).map_or(f32::NAN, |h| h as f32));
        }
    }
    out
}

/// What the seed was made of, for the log.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SeedReport {
    pub missing: usize,
    pub clamped: usize,
    pub lowest_m: f64,
    pub highest_m: f64,
}

/// A band's heights with the texels nothing was loaded for at the datum's 0 m, and the band's report (`clamped` 0):
/// the part of `assemble` done off the main thread.
fn clean(mut heights: Vec<f32>) -> (Vec<f32>, SeedReport) {
    let missing = heights.iter().filter(|h| h.is_nan()).count();
    for h in heights.iter_mut().filter(|h| h.is_nan()) {
        *h = 0.0;
    }
    let lowest_m = heights.iter().fold(f64::INFINITY, |m, &h| m.min(f64::from(h)));
    let highest_m = heights.iter().fold(f64::NEG_INFINITY, |m, &h| m.max(f64::from(h)));
    (heights, SeedReport { missing, clamped: 0, lowest_m, highest_m })
}

/// The seed from cleaned heights and their report: the datum `base` is the lowest ground (or the sea, if lower), so
/// `y >= 0`; heights above `base + ER` are clamped to it (`y <= 1`: seeding.md §4.3), texels with nothing loaded take
/// the datum's 0 m. Fails when nothing at all was loaded.
fn finish_seed(mut heights: Vec<f32>, mut report: SeedReport, size: [u32; 2], er_m: f64, sea_level_m: Option<f64>) -> Result<(SurfaceSeed, SeedReport), String> {
    if report.missing == heights.len() {
        return Err("none of the planet's ground is loaded".to_string());
    }
    let base = sea_level_m.map_or(report.lowest_m, |s| report.lowest_m.min(s)).floor();
    let top = base + er_m;
    for h in heights.iter_mut() {
        if f64::from(*h) > top {
            *h = top as f32;
            report.clamped += 1;
        }
    }
    Ok((SurfaceSeed { width: size[0], height: size[1], heights_m: heights, base_m: base, sea_level_m }, report))
}

/// `clean` then `finish_seed` in one (the tests' way).
#[cfg(test)]
fn assemble(heights: Vec<f32>, size: [u32; 2], er_m: f64, sea_level_m: Option<f64>) -> Result<(SurfaceSeed, SeedReport), String> {
    let (heights, report) = clean(heights);
    finish_seed(heights, report, size, er_m, sea_level_m)
}

/// A seed being sampled.
pub(super) struct SeedJob {
    pub size: [u32; 2],
    sea_level_m: Option<f64>,
    bands: Vec<Task<(Vec<f32>, SeedReport)>>,
}

impl SeedJob {
    /// Starts sampling `ground` for a `size` tile (each band sampled and cleaned off the main thread).
    pub(super) fn start(ground: GroundSampler, size: [u32; 2]) -> SeedJob {
        let sea_level_m = ground.has_ocean.then_some(0.0);
        let pool = AsyncComputeTaskPool::get();
        let step = size[1].div_ceil(BANDS).max(1);
        let bands = (0..size[1])
            .step_by(step as usize)
            .map(|j0| {
                let ground = ground.clone();
                let rows = j0..(j0 + step).min(size[1]);
                pool.spawn(async move { clean(band(&|d| ground.ground_height(d), rows, size)) })
            })
            .collect();
        SeedJob { size, sea_level_m, bands }
    }

    pub(super) fn ready(&self) -> bool {
        self.bands.iter().all(|t| t.is_finished())
    }

    /// The seed for a tile of elevation range `er_m` (waits for the bands still running): the bands joined, their
    /// reports merged, the clamp applied.
    pub(super) fn finish(self, er_m: f64) -> Result<(SurfaceSeed, SeedReport), String> {
        let mut heights = Vec::with_capacity((self.size[0] * self.size[1]) as usize);
        let mut report = SeedReport { missing: 0, clamped: 0, lowest_m: f64::INFINITY, highest_m: f64::NEG_INFINITY };
        for t in self.bands {
            let (h, r) = block_on(t);
            heights.extend_from_slice(&h);
            report.missing += r.missing;
            report.lowest_m = report.lowest_m.min(r.lowest_m);
            report.highest_m = report.highest_m.max(r.highest_m);
        }
        finish_seed(heights, report, self.size, er_m, self.sea_level_m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The direction of a texel goes back to the texel by SI §3.1's `LocalToSurface` (f64 here).
    #[test]
    fn texel_directions_follow_local_to_surface() {
        let size = [64, 32];
        for (i, j) in [(0, 16), (16, 16), (32, 16), (40, 8), (63, 30)] {
            let p = texel_direction(i, j, size);
            let pr = DVec3::new(p.z, p.y, -p.x);
            let u = 0.5 + pr.z.atan2(pr.x) / TAU;
            let v = 0.5 + pr.y.asin() / PI;
            assert!((u * 64.0 - f64::from(i)).abs() < 1e-9 && (v * 32.0 - f64::from(j)).abs() < 1e-9, "{i} {j}: {u} {v}");
        }
        // u = 0.5 is the body's +Z, the top row's first texel near the north pole.
        assert!((texel_direction(32, 16, size) - DVec3::Z).length() < 1e-12);
        assert!(texel_direction(0, 0, size).y < -0.999);
    }

    #[test]
    fn a_seed_keeps_heights_inside_the_elevation_range() {
        let ground = |d: DVec3| if d.y > 0.0 { Some(9000.0 * d.y) } else if d.y < -0.9 { None } else { Some(-11000.0 * -d.y) };
        let size = [16, 8];
        let heights = band(&ground, 0..8, size);
        assert!(heights[0].is_nan());
        let (seed, report) = assemble(heights, size, 15000.0, Some(0.0)).unwrap();
        assert_eq!((seed.width, seed.height, seed.heights_m.len()), (16, 8, 128));
        assert_eq!(seed.base_m, report.lowest_m.floor());
        assert!(report.missing > 0 && report.clamped > 0);
        assert!(seed.heights_m.iter().all(|&h| f64::from(h) >= seed.base_m && f64::from(h) <= seed.base_m + 15000.0));
        assert!(assemble(vec![f32::NAN; 4], [2, 2], 1.0, None).is_err());
    }
}
