//! A settlement's distance from active lava. The regional footprint survives
//! terrain splits. Each finer grid can also reveal small, previously unseen pools.
//! Only inhabited volcanic terrain builds these maps, in its existing workers.

use super::{GRID, HeightTile, NORMAL_RES, TileKey, lava};
use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::Image,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

const N: usize = NORMAL_RES;
const PAD: usize = 8; // the generator's border, including across cube faces
const SIDE: usize = N + 2 * PAD;

/// The group of settlements around a large lake and the streets beside
/// smaller pools each use a fixed grid, even after a close approach.
/// Keep these with the generated tiles so eviction also frees their maps.
pub(super) const LEVELS: [u8; 2] = [2, 6];

pub(super) fn regional(tile: &HeightTile, key: TileKey, field: lava::Field, reference: f64, metres: f64) -> Option<&Mask> {
    tile.setback.get_or_init(|| {
        let (u0, v0, size) = key.uv_rect();
        Mask::build(key.uv_rect(), &[], |u, v| {
            let rock = (tile.sample((u - u0) / size, (v - v0) / size) - reference) * metres;
            field.sample(rock).1 > 0.012
        })
    }).as_ref()
}

/// Zero inside a pool and on the unbuilt shore. Farther out, towns and farms
/// come back gradually. Ordinary water is not a lava source.
#[derive(Clone)]
pub(super) struct Mask {
    rect: (f64, f64, f64),
    values: Vec<u8>,
}

impl Mask {
    pub(super) fn build(rect: (f64, f64, f64), regional: &[&Self], hot: impl Fn(f64, f64) -> bool) -> Option<Self> {
        let (u0, v0, size) = rect;
        let step = size / (N - 1) as f64;
        let uv = |i: usize, base: f64| base + (i as f64 - PAD as f64) * step;
        let mut dist = vec![9.0f32; SIDE * SIDE];
        let mut active = false;
        for y in 0..SIDE {
            for x in 0..SIDE {
                if hot(uv(x, u0), uv(y, v0)) {
                    dist[y * SIDE + x] = 0.0;
                    active = true;
                }
            }
        }
        if !active && regional.is_empty() {
            return None;
        }
        // Two sweeps measure distance to the nearest hot sample, including
        // those across a tile edge. The full falloff fits in the shared border.
        if active {
            let diag = std::f32::consts::SQRT_2;
            for y in 1..SIDE {
                for x in 1..SIDE - 1 {
                    let i = y * SIDE + x;
                    dist[i] = dist[i]
                        .min(dist[i - 1].min(dist[i - SIDE]) + 1.0)
                        .min(dist[i - SIDE - 1].min(dist[i - SIDE + 1]) + diag);
                }
            }
            for y in (0..SIDE - 1).rev() {
                for x in (1..SIDE - 1).rev() {
                    let i = y * SIDE + x;
                    dist[i] = dist[i]
                        .min(dist[i + 1].min(dist[i + SIDE]) + 1.0)
                        .min(dist[i + SIDE - 1].min(dist[i + SIDE + 1]) + diag);
                }
            }
        }
        // Scale the orbital gap with the world, independent of screen pixels.
        // Leave room for the bilinear lava edge and the normal map's jitter.
        let radians = (step * std::f64::consts::FRAC_PI_2) as f32;
        let clear = (0.0045 / radians + 0.55).clamp(1.05, 3.3);
        let full = (0.016 / radians + 0.55).clamp(2.3, 7.5);
        let mut data = Vec::with_capacity(N * N);
        let mut restricted = false;
        for y in PAD..N + PAD {
            for x in PAD..N + PAD {
                let d = dist[y * SIDE + x];
                let t = ((d - clear) / (full - clear)).clamp(0.0, 1.0);
                let mut keep = t * t * (3.0 - 2.0 * t);
                for map in regional {
                    let (u, v, side) = map.rect;
                    keep = keep.min(map.sample((uv(x, u0) - u) / side, (uv(y, v0) - v) / side));
                }
                let value = (keep * 255.0).round() as u8;
                restricted |= value < 255;
                data.push(value);
            }
        }
        restricted.then_some(Self { rect, values: data })
    }

    pub(super) fn sample(&self, u: f64, v: f64) -> f32 {
        let coord = |s: f64| {
            let t = s.clamp(0.0, 1.0) * (N - 1) as f64;
            let i = (t as usize).min(N - 2);
            (i, (t - i as f64) as f32)
        };
        let ((x, tx), (y, ty)) = (coord(u), coord(v));
        let row = |i: usize| self.values[i] as f32 * (1.0 - tx) + self.values[i + 1] as f32 * tx;
        (row(y * N + x) * (1.0 - ty) + row((y + 1) * N + x) * ty) / 255.0
    }

    pub(super) fn closed(&self) -> bool {
        self.values.iter().all(|&v| v == 0)
    }

    /// One bit per ground quad. Reject whole lots even when just one corner
    /// reaches the buffer. Buildings, street furniture and traffic share it.
    pub(super) fn blocked(&self) -> Blocks {
        let mut rows = [0u32; GRID - 1];
        let stride = (N - 1) / (GRID - 1);
        for (y, row) in rows.iter_mut().enumerate() {
            for x in 0..GRID - 1 {
                if (y * stride..=(y + 1) * stride).any(|j| {
                    self.values[j * N + x * stride..=j * N + (x + 1) * stride].iter().any(|&s| s < 128)
                }) {
                    *row |= 1 << x;
                }
            }
        }
        rows
    }

    pub(super) fn image(self) -> Image {
        let mut image = Image::new(
            Extent3d { width: N as u32, height: N as u32, depth_or_array_layers: 1 },
            TextureDimension::D2,
            self.values,
            TextureFormat::R8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::linear();
        image
    }
}

pub(super) type Blocks = [u32; GRID - 1];

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: (f64, f64, f64) = (0.0, 0.0, 1.0);

    #[test]
    fn towns_leave_a_bare_bank_then_return_gradually() {
        assert!(Mask::build(ROOT, &[], |_, _| false).is_none());
        let coast = Mask::build(ROOT, &[], |u, _| u <= 0.5).unwrap();
        assert_eq!(coast.sample(0.4, 0.5), 0.0);
        assert_eq!(coast.sample(0.507, 0.5), 0.0);
        let taper = coast.sample(0.515625, 0.5);
        assert!(taper > 0.0 && taper < 1.0);
        assert_eq!(coast.sample(0.55, 0.5), 1.0);
        assert!(!coast.closed());
        let blocks = coast.blocked();
        assert!(blocks.iter().all(|row| row & (1 << 16) != 0 && row & (1 << 17) == 0));
    }

    #[test]
    fn molten_ground_outside_a_tile_still_keeps_its_neighbour_clear() {
        let hot = |u: f64, v: f64| u <= 0.498 && (v - 0.25).abs() < 0.1;
        let west = Mask::build((0.0, 0.0, 0.5), &[], hot).unwrap();
        let east = Mask::build((0.5, 0.0, 0.5), &[], hot).unwrap();
        for i in 0..N {
            let t = i as f64 / (N - 1) as f64;
            assert_eq!(west.sample(1.0, t), east.sample(0.0, t));
        }
        assert_eq!(east.sample(0.0, 0.5), 0.0);
        assert_eq!(east.sample(0.1, 0.5), 1.0);
    }

    #[test]
    fn splitting_keeps_the_regional_buffer_and_detects_small_pools() {
        let root = Mask::build(ROOT, &[], |u, _| u <= 0.5).unwrap();
        let child = Mask::build((0.5, 0.0, 0.125), &[&root], |u, v| {
            (u - 0.59375).abs() < 0.001 && (v - 0.0625).abs() < 0.001
        }).unwrap();
        assert_eq!(child.sample(0.05, 0.5), 0.0);
        assert_eq!(child.sample(0.45, 0.5), 1.0);
        assert_eq!(child.sample(0.765625, 0.5), 0.0);
        assert_eq!(child.sample(0.9, 0.5), 1.0);
    }

    #[test]
    fn a_wholly_molten_tile_has_no_street_cells() {
        let mask = Mask::build(ROOT, &[], |_, _| true).unwrap();
        assert!(mask.closed());
        assert_eq!(mask.blocked(), [u32::MAX; GRID - 1]);
    }
}
