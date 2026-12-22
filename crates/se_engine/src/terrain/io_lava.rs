//! Io's incandescent areas. Resolve connected pools in the catalog glow tiles once on a
//! terrain worker. All LODs, camera collision and the animated surface share their levels.

use super::{CubeFace, DVec3, SOIL_WRAP_M, SurfaceParams, TileKey, TileLayer, Vfs, decode_height};
use std::collections::HashMap;

pub(crate) fn is_io(s: &SurfaceParams) -> bool {
    s.glow_permanent && s.glow_map.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("Io/Lights-SE"))
}

#[derive(Clone, Copy, Default)]
struct Sample {
    heat: f32,
    level: f32,
}

#[derive(Default)]
pub(super) struct Pools {
    side: i32,
    // Only the hot texels, less than 0.2% of Io. Coordinates span tiles on each face.
    pixels: HashMap<(CubeFace, i32, i32), Sample>,
}

const SPAN: i32 = 252;
const MIN_RED: u8 = 30;

fn linear_red(r: u8) -> f32 {
    ((r as f32 / 255.0 + 0.055) / 1.055).powf(2.4)
}

impl Pools {
    pub(super) fn read(vfs: &Vfs, lights: &TileLayer, bump: &TileLayer) -> Self {
        let level = lights.max_level.min(bump.max_level).min(3);
        let n = 1 << level;
        let mut pools = Self { side: SPAN * n, ..Default::default() };
        for face in CubeFace::ALL {
            for row in 0..n {
                for col in 0..n {
                    let key = TileKey { face, level, row: row as u32, col: col as u32 };
                    let Some(image) = vfs.read(&lights.tile_path(key)).ok().and_then(|b| image::load_from_memory(&b).ok()) else {
                        continue;
                    };
                    let rgb = image.to_rgb8();
                    if rgb.dimensions() != (256, 256) || !rgb.pixels().any(|p| p[0] >= MIN_RED) {
                        continue;
                    }
                    let Some(height) = vfs.read(&bump.tile_path(key)).ok().and_then(|b| decode_height(&b)) else {
                        continue;
                    };
                    for y in 0..SPAN {
                        for x in 0..SPAN {
                            let red = rgb.get_pixel((x + 2) as u32, (y + 2) as u32)[0];
                            if red < MIN_RED {
                                continue;
                            }
                            let level = height.sample((x as f64 + 0.5) / SPAN as f64, (y as f64 + 0.5) / SPAN as f64);
                            let sample = Sample { heat: linear_red(red), level: level as f32 };
                            pools.pixels.insert((face, col * SPAN + x, row * SPAN + y), sample);
                        }
                    }
                }
            }
        }
        let count = pools.level_basins();
        bevy::log::info!("Io: {count} lava basins, {} hot map samples", pools.pixels.len());
        pools
    }

    fn address(&self, face: CubeFace, x: i32, y: i32) -> (CubeFace, i32, i32) {
        if (0..self.side).contains(&x) && (0..self.side).contains(&y) {
            return (face, x, y);
        }
        // Project the neighbouring sample onto the adjacent cube face.
        let n = self.side as f64;
        let dir = face.uv_to_cube((x as f64 + 0.5) / n, (y as f64 + 0.5) / n);
        let (face, u, v) = CubeFace::from_dir(dir);
        (face, ((u * n) as i32).clamp(0, self.side - 1), ((v * n) as i32).clamp(0, self.side - 1))
    }

    fn level_basins(&mut self) -> usize {
        // Flood across tile boundaries as well. Using the height of the hot interior
        // prevents a raised rim from setting the level of the entire lake.
        let mut seeds: Vec<_> = self.pixels.keys().copied().collect();
        seeds.sort_unstable();
        let mut component = Vec::new();
        let mut count = 0;
        for seed in seeds {
            if self.pixels[&seed].heat < 0.0 {
                continue;
            }
            component.clear();
            component.push(seed);
            self.pixels.get_mut(&seed).unwrap().heat *= -1.0;
            let (mut sum, mut weight) = (0.0, 0.0);
            let mut next = 0;
            while next < component.len() {
                let key @ (face, x, y) = component[next];
                next += 1;
                let s = self.pixels[&key];
                let w = (s.heat as f64).powi(2);
                sum += w * s.level as f64;
                weight += w;
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let adjacent = self.address(face, x + dx, y + dy);
                    if let Some(s) = self.pixels.get_mut(&adjacent)
                        && s.heat > 0.0
                    {
                        s.heat *= -1.0;
                        component.push(adjacent);
                    }
                }
            }
            for p in &component {
                self.pixels.get_mut(p).unwrap().level = (sum / weight) as f32;
            }
            count += 1;
        }
        for p in self.pixels.values_mut() {
            p.heat = p.heat.abs();
        }
        count
    }

    fn sample(&self, face: CubeFace, u: f64, v: f64) -> Sample {
        let n = self.side as f64;
        let (x, y) = (u * n - 0.5, v * n - 0.5);
        let (i, j) = (x.floor() as i32, y.floor() as i32);
        let (tx, ty) = ((x - i as f64) as f32, (y - j as f64) as f32);
        let mut s = Sample::default();
        for (dx, wx) in [(0, 1.0 - tx), (1, tx)] {
            for (dy, wy) in [(0, 1.0 - ty), (1, ty)] {
                if let Some(p) = self.pixels.get(&self.address(face, i + dx, j + dy)) {
                    let w = p.heat * wx * wy;
                    s.heat += w;
                    s.level += w * p.level;
                }
            }
        }
        s.level /= s.heat.max(1e-10);
        s
    }

    pub(super) fn height(&self, surface: &SurfaceParams, face: CubeFace, u: f64, v: f64, rock: f64) -> f64 {
        let s = self.sample(face, u, v);
        let t = ((s.heat as f64 - 0.015) / 0.075).clamp(0.0, 1.0);
        let floor = surface.height_m(s.level as f64) - 24.0;
        rock + (floor - rock) * t * t * (3.0 - 2.0 * t)
    }
}

/// The normal terrain grid and skirts keep their original indices and collision samples.
/// Only a molten patch gets extra triangles, and only at a level that can resolve them.
pub(super) struct Vents<'a> {
    pub positions: &'a mut Vec<[f32; 3]>,
    pub normals: &'a mut Vec<[f32; 3]>,
    pub uvs: &'a mut Vec<[f32; 2]>,
    pub heights: &'a mut Vec<f32>,
    pub dirs: &'a mut Vec<[f32; 3]>,
    pub morph: &'a mut Vec<[f32; 4]>,
    pub indices: &'a mut Vec<u32>,
}

fn hash(mut n: u32) -> u32 {
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846ca68b);
    n ^ (n >> 16)
}

impl Vents<'_> {
    pub fn build(&mut self, pools: &Pools, key: TileKey, radius: f64, surface: &SurfaceParams, center: DVec3) {
        let span = radius * std::f64::consts::FRAC_PI_2;
        let (u, v, size) = key.uv_rect();
        let (x0, y0, edge) = (u * span, v * span, size * span);
        // A single owner for each vent at every quadtree level. The position, cycle,
        // radius and fragments come from the cell, never a frame or a node number.
        for pitch in [4.0, 16.0, 64.0, 256.0] {
            if edge > pitch * 4.0 {
                continue;
            }
            for j in (y0 / pitch).floor() as u32..=((y0 + edge) / pitch).floor() as u32 {
                for i in (x0 / pitch).floor() as u32..=((x0 + edge) / pitch).floor() as u32 {
                    let seed = hash(i ^ hash(j) ^ hash(key.face.index() as u32 + pitch as u32));
                    let rand = |salt| (hash(seed ^ salt) >> 8) as f64 / 16777216.0;
                    let x = (i as f64 + 0.14 + 0.72 * rand(11)) * pitch;
                    let y = (j as f64 + 0.14 + 0.72 * rand(17)) * pitch;
                    if !(x0..x0 + edge).contains(&x) || !(y0..y0 + edge).contains(&y) {
                        continue;
                    }
                    let s = pools.sample(key.face, x / span, y / span);
                    if s.heat < 0.165 + 0.12 * rand(19) as f32 {
                        continue;
                    }
                    let dir = key.face.uv_to_dir(x / span, y / span);
                    let origin = dir * (radius + surface.height_m(s.level as f64) - 24.0) - center;
                    let r = (0.085 + 0.17 * rand(23)) * pitch.powf(0.66);
                    let data = [r as f32, rand(29) as f32, x.rem_euclid(SOIL_WRAP_M) as f32, y.rem_euclid(SOIL_WRAP_M) as f32];
                    for id in 0..=4 {
                        // Negative UV.x identifies the lava geometry in planet.wesl. Normal
                        // is a unit sphere in the vent's tangent frame. Morph holds radius,
                        // phase and wrapped surface coordinates for the animated wave height.
                        let (sides, rings) = if id == 0 { (14, 8) } else { (7, 4) };
                        let base = self.positions.len() as u32;
                        for k in 0..=rings {
                            let (st, ct) = (std::f32::consts::PI * k as f32 / rings as f32).sin_cos();
                            for m in 0..sides {
                                let (sp, cp) = (std::f32::consts::TAU * m as f32 / sides as f32).sin_cos();
                                self.positions.push(origin.as_vec3().to_array());
                                self.normals.push([st * cp, ct, st * sp]);
                                self.uvs.push([-2.0 - id as f32, rand(41 + id) as f32]);
                                self.heights.push(pitch as f32);
                                self.dirs.push(dir.as_vec3().to_array());
                                self.morph.push(data);
                                if k < rings {
                                    let a = base + k * sides + m;
                                    let b = base + k * sides + (m + 1) % sides;
                                    if k > 0 {
                                        self.indices.extend([a, b, a + sides]);
                                    }
                                    if k + 1 < rings {
                                        self.indices.extend([a + sides, b, b + sides]);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn io() -> SurfaceParams {
        SurfaceParams {
            glow_map: Some("Io/Lights-SE".into()),
            glow_permanent: true,
            bump_height_km: 6.0,
            bump_offset_km: 3.0,
            ..Default::default()
        }
    }

    #[test]
    fn city_lights_and_unrelated_permanent_glows_are_not_lava() {
        assert!(is_io(&io()));
        assert!(!is_io(&SurfaceParams { glow_permanent: false, ..io() }));
        assert!(!is_io(&SurfaceParams { glow_map: Some("Earth/Lights-SE".into()), ..io() }));
        assert!(!is_io(&SurfaceParams::default()));
    }

    #[test]
    fn lake_heights_cross_tile_and_face_edges_without_flattening_outside() {
        let mut lake = Pools { side: SPAN * 2, ..Default::default() };
        let face = CubeFace::PosZ;
        let adjacent = lake.address(face, lake.side, 20);
        assert_ne!(adjacent.0, face);
        for (key, level) in [
            ((face, SPAN - 1, 6), 0.25),
            ((face, SPAN, 6), 0.75),
            ((face, lake.side - 1, 20), 0.625),
            (adjacent, 0.875),
        ] {
            lake.pixels.insert(key, Sample { level, heat: 1.0 });
        }
        assert_eq!(lake.level_basins(), 2);
        let n = lake.side as f64;
        let level = |x, y| lake.height(&io(), face, x / n, y / n, 742.0);
        for x in [-0.5, 0.0, 0.5] {
            assert_eq!(level(SPAN as f64 + x, 6.5), -24.0);
        }
        assert_eq!(level(n, 20.5), 1476.0);
        assert_eq!(level(42.5, 50.5), 742.0);
        assert_eq!(lake.pixels[&adjacent].level, 0.75);
    }

    #[test]
    fn each_vent_has_one_owner_when_its_parent_splits() {
        let face = CubeFace::PosY;
        let mut lake = Pools { side: 16, ..Default::default() };
        for y in 0..16 {
            for x in 0..16 {
                lake.pixels.insert((face, x, y), Sample { heat: 1.0, level: 0.5 });
            }
        }
        let radius = 64.0 / std::f64::consts::FRAC_PI_2;
        let vents = |key| {
            let mut v = Vents {
                positions: &mut vec![], normals: &mut vec![], uvs: &mut vec![], heights: &mut vec![],
                dirs: &mut vec![], morph: &mut vec![], indices: &mut vec![],
            };
            v.build(&lake, key, radius, &io(), DVec3::ZERO);
            let n = v.positions.len();
            assert_eq!([v.normals.len(), v.uvs.len(), v.heights.len(), v.dirs.len(), v.morph.len()], [n; 5]);
            assert_eq!(v.indices.len() % 3, 0);
            assert!(v.indices.iter().all(|&i| (i as usize) < n));
            let mut ids: Vec<_> = v.morph.iter().map(|v| v.map(f32::to_bits)).collect();
            ids.dedup();
            ids.sort_unstable();
            ids
        };
        let parent = TileKey { face, level: 2, col: 1, row: 1 };
        let whole = vents(parent);
        assert!(whole.len() >= 16);
        let mut children: Vec<_> = parent.children().into_iter().flat_map(vents).collect();
        children.sort_unstable();
        assert_eq!(children, whole);
        assert!(whole.windows(2).all(|p| p[0] != p[1]));
    }
}
