//! Settled snow on a body's height grid. Loose material follows the terrain
//! tile through the quadtree. Boot marks, in contrast, belong to a place on
//! the body and survive a change of tile, local frame or floating origin.

use super::*;
use se_core::noise::gradient;
use se_core::proc_surface::SurfaceKind;
use se_core::surface_gen as sg;

mod mesh;
#[cfg(test)]
mod tests;
mod tracks;
pub(super) use mesh::{Patch, sync};
pub(crate) use tracks::{Foot, SnowSurface, Tracks, Trail};

const SIDE: usize = GRID - 1;
const COUNT: usize = GRID * GRID;
const MAX_EDGE_M: f64 = 48.0;
// Beyond this spacing only the material is needed. No fine map requests,
// collision samples, tracks or snow meshes for distant terrain.
const GRID_SPACING_M: f32 = 64.0;

#[cfg(test)]
pub(crate) fn test_patch(cover: f32) -> (Terrain, DVec3) {
    let mut t = super::tests::test_terrain(6_371_000.0);
    let key = TileKey { face: CubeFace::PosZ, level: 18, col: 131072, row: 131072 };
    t.has_ocean = false;
    t.node_heights.insert(key, Arc::new(vec![0.0; COUNT]));
    t.snow.insert(key, Grid::new(vec![cover; COUNT], 38.2));
    t.visible.push(key);
    let centre = key.center_dir() * t.radius;
    (t, centre)
}

/// Four bytes travel with the vegetation page. Only interactive patches
/// keep the detailed CPU grid as well, for walking and tessellation.
pub(super) struct Grid {
    pub(super) samples: Option<Arc<Vec<f32>>>,
    corners: u32,
}

impl Grid {
    pub(super) fn new(cover: Vec<f32>, edge: f64) -> Self {
        let corners = [0, SIDE, SIDE * GRID, COUNT - 1].map(|i| (cover[i] * 255.0).round() as u8);
        Self { samples: (edge <= MAX_EDGE_M).then(|| Arc::new(cover)), corners: u32::from_le_bytes(corners) }
    }
}

fn ramp(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SE_SNOW_TRACE").is_ok_and(|v| v == "1"))
}

// A unit body direction never has z = 2. The vertex shader recovers it
// from the node origin and position. No extra attribute on dry terrain.
pub(super) fn vertex_data(cover: f32, compression: f32) -> [f32; 3] {
    [cover, compression, 2.0]
}

/// Fine ground tiles are smaller than the pixels in most orbital maps.
/// Sample the four corners, including the border at a source tile change.
pub(super) struct Maps {
    corners: [Vec2; 4],
}

impl Maps {
    pub(super) fn read(key: TileKey, layers: &TerrainLayers, caches: &TileCaches, vfs: &Vfs) -> Self {
        let (u0, v0, size) = key.uv_rect();
        let corners = std::array::from_fn(|i| {
            let u = u0 + size * (i % 2) as f64;
            let v = v0 + size * (i / 2) as f64;
            let (rgb, water) = crate::road_level::ground_masks(layers, &caches.lums, vfs, key.face, u, v);
            let c = Vec3::from_array(rgb);
            let ice = c.min_element();
            let white = ramp(0.22, 0.55, ice) * (1.0 - ramp(0.10, 0.25, c.max_element() - ice));
            Vec2::new(white, ramp(0.10, 0.55, water))
        });
        Self { corners }
    }

    fn at(&self, uv: Vec2) -> Vec2 {
        let [a, b, c, d] = self.corners;
        a.lerp(b, uv.x).lerp(c.lerp(d, uv.x), uv.y)
    }
}

/// As in climate::liquid_depth_km, volatile masses are in Earth atmospheres.
/// The liquid inventory is a different phase and must not be counted twice.
pub(super) fn ice_column(model: Option<&se_core::climate::Completion>, radius: f64) -> f32 {
    let Some(c) = model.filter(|_| radius.is_finite() && radius > 0.0) else { return 0.0 };
    let water = c.volatiles.ice[se_core::climate::H2O];
    if !water.is_finite() || water <= 0.0 { return 0.0; }
    (f64::from(water) * 5.2e18 / (4.0 * std::f64::consts::PI * radius * radius)) as f32
}

impl Terrain {
    /// A low freezing point sea can coexist with large independent H2O
    /// deposits. Only use the sea solvent for loose frost if water cannot
    /// support even the typical 15 cm snowpack at 100 kg/m³.
    fn solvent_frost(&self) -> bool {
        !self.ice_rich && self.liquid.is_some_and(|l| {
            let water = l.depth_m * l.density_kg_m3 * (1.0 - l.salinity) * l.water;
            self.water_ice_kg_m2 + water < 15.0
        })
    }

    pub(crate) fn snow_matches_precipitation(&self) -> bool {
        self.liquid.is_none_or(|l| l.water >= 0.5) || self.solvent_frost()
    }
}

/// The broad cap and snow line use the same height units and polar climate
/// as surface_class.wesl. A white pixel alone isn't snow (salt, sand, rock).
#[derive(Clone, Copy)]
pub(super) struct Climate {
    seed: u64,
    radius: f64,
    mean: f32,
    ocean: bool,
    icy: bool,
    moist: bool,
    /// Freezing point, temperature contrast and lapse rate of the local condensate.
    solvent: Option<Vec3>,
    polar_frost: bool,
    mapped: bool,
    locked: bool,
    sun: Vec3,
    cap: f32,
    snow_m: f32,
    pole: f32,
    spacing: f32,
    gravity: f32,
}

impl Climate {
    pub(super) fn for_body(t: &Terrain, body: &SystemBody, light: &BodyLighting, mean: f32) -> Option<Self> {
        if t.giant()
            || !mean.is_finite()
            || mean <= 0.0
            || mean > 365.0
            || (body.runtime && !t.ice_rich)
            || t.proc.kind == SurfaceKind::Lava
        {
            return None;
        }
        let g = &t.surf_gen;
        let icy = t.ice_rich;
        let mapped = t.surface.diff_map.is_some();
        // Dry worlds with dust clouds do not have a planet-wide water cycle.
        // Ice in a coloured map can still provide a local polar deposit.
        let solvent = t.solvent_frost().then(|| {
            let (phase, air) = crate::volumetric_clouds::precipitation_parameters(t.liquid, t.gravity, mean, false);
            Vec3::new(phase.x, air.x, air.y)
        });
        let moist = solvent.is_none()
            && (t.has_ocean || t.land_plants || (!mapped && t.proc.has_atmosphere && !t.clouds.is_empty() && g.v(sg::HUMIDITY) > 0.32));
        let polar_frost = solvent.is_none() && !moist && !icy && !t.stellar_lock && t.proc.has_atmosphere && !t.clouds.is_empty() && (145.0..255.0).contains(&mean);
        if solvent.is_none() && !icy && !moist && (!t.proc.has_atmosphere || g.classes.atmo == 0) {
            return None;
        }
        let sun = (body.orient.inverse() * light.sun_dir.as_dvec3()).as_vec3().normalize_or(Vec3::X);
        let snow_m = if t.proc.se.is_some() && g.v(sg::SNOW_LEVEL) < 1.0 {
            (g.v(sg::SNOW_LEVEL) - gen_ref(&t.proc) as f32) * t.proc.bump_m as f32
        } else {
            f32::INFINITY
        };
        Some(Self {
            seed: t.proc.seed,
            radius: t.radius,
            mean,
            ocean: t.has_ocean,
            icy,
            moist,
            solvent,
            mapped,
            polar_frost,
            sun,
            locked: t.stellar_lock,
            cap: g.v(sg::ICECAP_LATITUDE),
            pole: g.v(sg::CLIMATE_POLE),
            snow_m,
            spacing: 0.0,
            gravity: t.gravity,
        })
    }

    pub(super) fn for_tile(self, key: TileKey) -> Option<Self> {
        let edge = self.radius * std::f64::consts::FRAC_PI_2 * key.uv_rect().2;
        let spacing = (edge / SIDE as f64) as f32;
        (spacing < GRID_SPACING_M).then_some(Self { spacing, ..self })
    }

    /// The last shared climate vector feeds snow.wesl on every level,
    /// including the first coarse mesh visible during a fast approach.
    /// Zero is reserved for a body on which snow cannot settle.
    pub(super) fn material(self) -> Vec4 {
        let flags = 1 | (self.moist as u32) << 1 | (self.icy as u32) << 2
            | (self.polar_frost as u32) << 3 | (self.locked as u32) << 4
            | (self.ocean as u32) << 5 | (self.mapped as u32) << 6;
        if let Some(v) = self.solvent {
            // Bit seven selects the condensate model instead of an H2O snow line.
            return Vec4::new((flags | 128) as f32, v.x, v.y, v.z);
        }
        let generated = if self.mapped { 0.0 } else { ramp(0.89, 0.93, self.pole) };
        Vec4::new(flags as f32, self.cap, self.snow_m.min(1.0e20), generated)
    }

    fn cover(&self, dir: Vec3, height: f32, grade: f32, map: Vec2) -> f32 {
        if map.y >= 1.0 || grade >= 0.46 || (self.ocean && height <= 0.0) {
            return 0.0;
        }
        // Long term snowpack uses the annual mean, rather than flipping at
        // sundown. On synchronous bodies the cold pole faces away from the star.
        let lat = if self.locked { 1.0 - dir.dot(self.sun) } else { dir.y.abs() };
        let b = lat.min(1.0);
        let shore = if self.ocean { ramp(0.05, 0.7, height) } else { 1.0 };
        let bank = (1.0 - map.y) * shore * (1.0 - ramp(0.12, 0.46, grade));
        if let Some(v) = self.solvent {
            // Use the annual mean with the cloud solver's thermal gradient.
            // The zero phase marks a body with no stable falling condensate.
            if v.x <= 0.0 { return 0.0; }
            let change = 40.0 * (0.35 - b * b) - 50.0 * (b - 0.7).max(0.0);
            let temp = self.mean + v.y * change - v.z * height.max(0.0);
            return (1.0 - ramp(v.x * 0.975, v.x, temp)) * bank;
        }
        let temp = self.mean + 40.0 * (0.35 - b * b) - 50.0 * (b - 0.7).max(0.0) - 0.0065 * height.max(0.0);
        // A winter freeze alone doesn't make permanent snow on bare land.
        let frost = 1.0 - ramp(261.0, 268.0, temp);
        let cap = ramp(self.cap - 0.004, self.cap + 0.012, lat);
        let peak = if self.snow_m.is_finite() { ramp(self.snow_m, self.snow_m + 100.0, height) } else { 0.0 };
        let generated = if self.mapped { 0.0 } else { cap.max(peak) * ramp(0.89, 0.93, self.pole) };
        let mut loose = if self.icy {
            // A thin, sintered crust on the windswept parts of an icy moon.
            (0.79 + 0.21 * map.x) * (1.0 - ramp(263.0, 279.0, temp))
        } else {
            0.0
        };
        if self.moist {
            // On mapped, rotating worlds, leave lowlands exposed where
            // the pack thaws in summer. The map supplies permanent ice
            // below that line. Cold worlds stay frozen all year.
            let thaw = if self.mapped && !self.locked { 15.0 * b * ramp(255.0, 280.0, self.mean) } else { 0.0 };
            loose = loose.max(1.0 - ramp(261.0, 268.0, temp + thaw));
        }
        if self.polar_frost {
            // Cold, dry atmospheres leave powder around the poles even
            // where dust has darkened the frozen cap in the orbital map.
            loose = loose.max(ramp(0.978, 0.997, b) * frost);
        }
        loose = loose.max(generated);
        // Mapped polar deposits on dry planets (including seasonal frost).
        if self.mean < 320.0 {
            loose = loose.max(map.x * (1.0 - ramp(277.0, 291.0, temp)));
        }
        loose * bank
    }

    /// Evaluate in double precision on the sphere, independently of cube
    /// face, tile level, body spin and the camera. Filter ripples too small
    /// for this level. Amount and depth are distinct from the bare relief.
    fn depth(&self, p: DVec3, amount: f32) -> f32 {
        let swell = gradient(p * 0.118, self.seed) as f32;
        let bank = gradient(p * 0.48, self.seed ^ 0x59e1) as f32;
        let density = (9.81 / self.gravity.max(0.5)).powf(0.10).clamp(0.83, 1.21);
        let depth = 0.154 + 0.132 * swell + 0.069 * bank * (1.0 - ramp(0.4, 1.5, self.spacing));
        amount * density * depth.clamp(0.085, 0.29) * (1.0 - ramp(2.0, 6.0, self.spacing))
    }

    pub(super) fn settle(
        self,
        key: TileKey,
        map: &Maps,
        positions: &mut [[f32; 3]],
        normals: &mut [[f32; 3]],
        heights: &mut [f32],
        heat: impl Fn(f64, f64, DVec3) -> f32,
    ) -> Option<Vec<f32>> {
        let (u0, v0, size) = key.uv_rect();
        let center = key.center_dir() * self.radius;
        let mut cover = vec![0.0; COUNT];
        let mut any = false;
        for i in 0..COUNT {
            let uv = Vec2::new((i % GRID) as f32, (i / GRID) as f32) / SIDE as f32;
            let pos = Vec3::from_array(positions[i]);
            let dir = (center + pos.as_dvec3()).normalize();
            let up = dir.as_vec3();
            let grade = 1.0 - Vec3::from_array(normals[i]).dot(up);
            let mut amount = self.cover(up, heights[i], grade, map.at(uv));
            if !(amount > 0.001) {
                continue;
            }
            let hot = heat(u0 + size * uv.x as f64, v0 + size * uv.y as f64, dir);
            amount *= 1.0 - ramp(0.0, 0.012, hot);
            if amount <= 0.001 {
                continue;
            }
            if self.spacing < 6.0 {
                let depth = self.depth(dir * self.radius, amount);
                positions[i] = (pos + up * depth).to_array();
                heights[i] += depth;
            }
            cover[i] = amount;
            any = true;
        }
        if !any {
            return None;
        }
        if self.spacing >= 6.0 {
            return Some(cover);
        }
        // Smooth derivatives of the drift for the ordinary mesh. The close
        // mesh derives its own normals after it is cut by boots.
        for i in 0..COUNT {
            if cover[i] == 0.0 {
                continue;
            }
            let p = |k| Vec3::from_array(positions[k]);
            let dx = p(if i % GRID == SIDE { i } else { i + 1 }) - p(if i % GRID == 0 { i } else { i - 1 });
            let dy = p(if i / GRID == SIDE { i } else { i + GRID }) - p(if i < GRID { i } else { i - GRID });
            normals[i] = dy.cross(dx).normalize_or(Vec3::from_array(normals[i])).to_array();
        }
        Some(cover)
    }
}

impl Terrain {
    pub(crate) fn has_snow(&self) -> bool {
        !self.snow.is_empty()
    }

    pub(crate) fn snow_corners(&self, key: &TileKey) -> u32 {
        self.snow.get(key).map_or(0, |grid| grid.corners)
    }

    pub(crate) fn log_snow(&self, dir: DVec3) {
        let classes = &self.surf_gen.classes;
        info!(
            "snow: sample kind {:?}, bulk {}, volq {}, surface {}, mean {:.1} K, air {}, ocean {}, water ice {:.3} kg/m2, solvent frost {}, ice mask {}, humidity {:.2}, grid {:?}, tiles {}, powder {:.3}",
            self.proc.kind,
            classes.bulk,
            classes.volq,
            classes.surface,
            self.proc.mean_temperature(None),
            self.proc.has_atmosphere,
            self.has_ocean,
            self.water_ice_kg_m2,
            self.solvent_frost(),
            self.surface.diff_map_alpha_ice,
            self.surf_gen.v(sg::HUMIDITY),
            self.ground_sample(dir),
            self.snow.len(),
            self.powder(dir)
        );
    }

    /// The exact triangle under a boot. Never sample a hidden child during
    /// a terrain transition or stamp the bottom of a flooded crater.
    pub(crate) fn powder(&self, dir: DVec3) -> f32 {
        if self.snow.is_empty() || self.sea_at(dir) == Some(true) {
            return 0.0;
        }
        let (face, u, v) = CubeFace::from_dir(dir);
        let Some((_, level)) = self.ground_sample(dir) else { return 0.0 };
        let n = 1u32 << level;
        let cell = |x: f64| ((x * n as f64) as u32).min(n - 1);
        let key = TileKey { face, level, col: cell(u), row: cell(v) };
        self.snow.get(&key).and_then(|g| g.samples.as_ref()).map_or(0.0, |grid| sample_grid(key, grid, u, v) as f32)
    }
}
