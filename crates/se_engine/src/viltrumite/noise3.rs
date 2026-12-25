//! The effects' 3D noise: one small tiling texture the vapour, the contrails, the dust and the plasma are shaped by
//! (`hero_aero.wesl` `noise_at`), worked out once on a worker when the mod is first turned on.
//!
//! r: smooth billows (gradient noise, two octaves), g: cauliflower edges (inverted cells, two octaves), b: fine wisps (gradient noise),
//! a: fine cells. Every channel tiles over the cube, about 0.5 in the middle, using most of 0..1.

use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::math::{IVec3, Vec3};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// Texels a side.
pub const SIZE: usize = 64;

fn hash(p: IVec3, seed: u32) -> u32 {
    let mut h = (p.x as u32).wrapping_mul(0x8da6_b343) ^ (p.y as u32).wrapping_mul(0xd816_3841) ^ (p.z as u32).wrapping_mul(0xcb1a_b31f) ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// Three numbers 0..1 from a lattice point.
fn hash3(p: IVec3, seed: u32) -> Vec3 {
    let h = hash(p, seed);
    Vec3::new((h & 0x3ff) as f32, (h >> 10 & 0x3ff) as f32, (h >> 20 & 0x3ff) as f32) / 1023.0
}

/// Gradient noise with `cells` lattice cells a side, tiling: about -1..1.
fn gradient(at: Vec3, cells: i32, seed: u32) -> f32 {
    let p = at * cells as f32;
    let (i, f) = (p.floor().as_ivec3(), p - p.floor());
    let w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let corner = |o: IVec3| {
        let g = hash3((i + o).rem_euclid(IVec3::splat(cells)), seed) * 2.0 - 1.0;
        g.normalize_or_zero().dot(f - o.as_vec3())
    };
    let mut sum = 0.0;
    for k in 0..8 {
        let o = IVec3::new(k & 1, k >> 1 & 1, k >> 2 & 1);
        let share = |w: f32, one: i32| if one == 1 { w } else { 1.0 - w };
        sum += corner(o) * share(w.x, o.x) * share(w.y, o.y) * share(w.z, o.z);
    }
    sum * 1.55
}

/// The distance to the nearest of one point a cell, tiling: 0 at a point, about 1 between them.
fn cells(at: Vec3, cells: i32, seed: u32) -> f32 {
    let p = at * cells as f32;
    let (i, f) = (p.floor().as_ivec3(), p - p.floor());
    let mut near = 9.0f32;
    for z in -1..=1 {
        for y in -1..=1 {
            for x in -1..=1 {
                let o = IVec3::new(x, y, z);
                let point = o.as_vec3() + hash3((i + o).rem_euclid(IVec3::splat(cells)), seed);
                near = near.min(point.distance_squared(f));
            }
        }
    }
    near.sqrt().min(1.0)
}

/// The texels, rgba, x first.
pub fn texels() -> Vec<u8> {
    let mut out = Vec::with_capacity(SIZE * SIZE * SIZE * 4);
    let level = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
    for z in 0..SIZE {
        for y in 0..SIZE {
            for x in 0..SIZE {
                let at = (Vec3::new(x as f32, y as f32, z as f32) + 0.5) / SIZE as f32;
                let billow = 0.68 * gradient(at, 4, 1) + 0.32 * gradient(at, 8, 2);
                let puffs = 0.66 * (1.0 - cells(at, 5, 3)) + 0.34 * (1.0 - cells(at, 11, 4));
                let wisps = 0.6 * gradient(at, 11, 5) + 0.4 * gradient(at, 21, 6);
                out.extend([level(0.5 + 0.62 * billow), level((puffs - 0.28) * 1.55), level(0.5 + 0.62 * wisps), level(1.15 * (1.0 - cells(at, 16, 7)))]);
            }
        }
    }
    out
}

pub fn image(texels: Vec<u8>) -> Image {
    let side = SIZE as u32;
    let mut image = Image::new(Extent3d { width: side, height: side, depth_or_array_layers: side }, TextureDimension::D3, texels, TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD);
    let repeat = ImageAddressMode::Repeat;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: repeat,
        address_mode_v: repeat,
        address_mode_w: repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..Default::default()
    });
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each channel spreads over its range about its middle, and has no seam where the cube repeats: across it neighbours differ no more
    /// than inside.
    #[test]
    fn the_noise_fills_its_range_and_tiles() {
        let t = texels();
        assert_eq!(t.len(), SIZE * SIZE * SIZE * 4);
        let at = |x: usize, y: usize, z: usize, c: usize| t[(z * SIZE * SIZE + y * SIZE + x) * 4 + c] as f32 / 255.0;
        for c in 0..4 {
            let all: Vec<f32> = t.iter().skip(c).step_by(4).map(|&v| v as f32 / 255.0).collect();
            let mean = all.iter().sum::<f32>() / all.len() as f32;
            let spread = (all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt();
            assert!((0.3..0.7).contains(&mean) && spread > 0.1, "channel {c}: mean {mean}, spread {spread}");
            let step = |a: usize, b: usize| {
                let mut sum = 0.0;
                for z in 0..SIZE {
                    for y in 0..SIZE {
                        sum += (at(a, y, z, c) - at(b, y, z, c)).abs();
                    }
                }
                sum / (SIZE * SIZE) as f32
            };
            assert!(step(SIZE - 1, 0) < 1.6 * step(20, 21).max(step(41, 42)), "channel {c}: a seam");
        }
    }
}
