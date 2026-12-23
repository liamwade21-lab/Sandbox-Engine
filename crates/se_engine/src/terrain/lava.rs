//! Permanent glow maps (including Io), hot and tidally heated lowlands and
//! simulation-driven melts all feed the same lake, wave and vent shaders.

use super::{
    ATTRIBUTE_BODY_DIR, ATTRIBUTE_HEIGHT, ATTRIBUTE_MORPH, BodyAttached, CubeFace, DVec3,
    HeightTile, NodeMap, NodeNoise, SOIL_WRAP_M, SurfaceParams, SystemBody, Terrain, TileKey,
    TileLayer, Vfs, decode_height, sample_grid,
};
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use se_core::{catalog::BodyRecord, climate::Completion, proc_surface::{ProcSurface, SurfaceKind}, surface_gen as sg};
use std::{collections::HashMap, sync::{Arc, OnceLock}};

#[derive(Clone, Default)]
pub(super) enum Source {
    #[default]
    Off,
    /// Each body owns its own flood fill. Io has NoLava to suppress *generated*
    /// volcanism, but its permanent lights explicitly locate real lakes.
    Map(Arc<OnceLock<Pools>>),
    /// Fraction of the surface, then its elevation threshold in metres. The
    /// threshold is chosen once from all six faces, independent of view order.
    Basins { fraction: f32, level_m: Option<f64> },
    /// A thrown rock before its first melt. Once hot, form real basins and
    /// leave the solidified crust in place if it later cools.
    DormantRock,
}

fn mapped(s: &SurfaceParams) -> bool {
    s.glow_permanent && s.glow_map.as_deref().is_some_and(|path| {
        let p = path.to_ascii_lowercase().replace('\\', "/");
        p == "io/lights-se" || p.split('/').any(|part| part.starts_with("lava") || part.starts_with("magma"))
    })
}

impl Source {
    pub(super) fn for_body(body: &BodyRecord, s: &SurfaceParams, p: &ProcSurface, g: &sg::SurfaceGen, c: Option<&Completion>) -> Self {
        if p.kind.is_giant() || g.classes.bulk >= sg::bulk::NEPTUNE {
            return Self::Off;
        }
        if mapped(s) {
            return Self::Map(Arc::default());
        }
        let block = &body.block;
        if block.bool("NoLava").unwrap_or(false) {
            return Self::Off;
        }
        if body.source == se_core::catalog::RUNTIME_SOURCE {
            // Ice melts into water, never into silicate lava.
            return if body.class.as_deref() == Some("Glacia") { Self::Off } else { Self::DormantRock };
        }
        let explicit = [sg::LAVA_COVER_SUN, sg::LAVA_COVER_TIDAL, sg::LAVA_COVER_YOUNG]
            .into_iter().filter_map(|i| g.get(i)).reduce(|a, b| a + b);
        // A catalog can override the computed coverage. The previous hot-rock
        // renderer used a half-covered world when no climate was supplied.
        let generated = c.map_or(0.0, |c| c.lava_coverage);
        let thermal = if p.kind == SurfaceKind::Lava {
            let heat = ((p.temperature_k - 900.0) / 1400.0).clamp(0.0, 1.0) as f32;
            0.06 + 0.74 * heat
        } else { 0.0 };
        let fraction = g.get(sg::LAVA_LEVEL).or(explicit).unwrap_or(generated.max(thermal));
        if fraction.is_finite() && fraction > 0.0 {
            Self::Basins { fraction: fraction.clamp(0.001, 1.0), level_m: None }
        } else {
            Self::Off
        }
    }

    pub(super) fn fraction(&self) -> f32 {
        match self { Self::Basins { fraction, .. } => *fraction, _ => 0.0 }
    }

    pub(super) fn activate(&mut self, kelvin: Option<f32>) -> bool {
        if !matches!(self, Self::DormantRock) { return false; }
        let Some(t) = kelvin.filter(|t| *t > 1050.0 && t.is_finite()) else { return false };
        let fraction = 0.15 + 0.8 * ((t - 1050.0) / 1200.0).min(1.0);
        *self = Self::Basins { fraction, level_m: None };
        true
    }

    pub(super) fn active(&self, body: &SystemBody) -> bool {
        match self {
            Self::Map(_) => true,
            Self::Basins { .. } => !body.runtime || body.temperature_k.is_some_and(|t| t > 1050.0),
            _ => false,
        }
    }

    pub(super) fn uniform(&self, terrain: &Terrain, ocean: bool, runtime: bool) -> Vec4 {
        let kind = match self {
            Self::Map(_) => 1.0,
            Self::Basins { .. } if runtime => 3.0,
            Self::Basins { .. } => 2.0,
            _ => 0.0,
        };
        let level = self.field(&terrain.proc, &terrain.surface, ocean).map_or(-1.0e9, |f| f.level as f32);
        Vec4::new(kind, terrain.gravity, if ocean && kind >= 2.0 { LAND_CODE } else { 0.0 }, level)
    }

    pub(super) fn needs_level(&self) -> bool {
        matches!(self, Self::Basins { level_m: None, .. })
    }

    /// The normal map and terrain workers get the same, fixed waterline. Read a
    /// sparse, uniformly spaced subset of the already generated root grids.
    pub(super) fn choose_level(&mut self, roots: [&HeightTile; 6], reference: f64, span_m: f64, ocean: bool) {
        let Self::Basins { fraction, level_m } = self else { return };
        let mut heights = Vec::with_capacity(6 * 32 * 32);
        for tile in roots {
            for y in 0..32 {
                for x in 0..32 {
                    let h = (tile.sample((x as f64 + 0.5) / 32.0, (y as f64 + 0.5) / 32.0) - reference) * span_m;
                    if h.is_finite() && (!ocean || h > DRY_M) {
                        heights.push(h);
                    }
                }
            }
        }
        // A water world with no exposed rock has no place to put a lava pool.
        if heights.is_empty() {
            *level_m = Some(0.0);
            return;
        }
        let k = ((heights.len() - 1) as f32 * *fraction).round() as usize;
        // Flat floors need a little depth too, even if a large part of the
        // height distribution is tied at its minimum.
        *level_m = Some(*heights.select_nth_unstable_by(k, f64::total_cmp).1 + (span_m * 0.0002).clamp(0.25, 3.0));
    }

    pub(super) fn field(&self, p: &ProcSurface, s: &SurfaceParams, ocean: bool) -> Option<Field> {
        let Self::Basins { fraction, level_m } = self else { return None };
        // Bodies with catalog relief or the CPU generator have no GPU grids.
        let span = if p.bump_m > 0.0 { p.bump_m } else if s.bump_height_km > 0.0 { s.bump_height_km * 1000.0 } else { p.relief_m };
        let base = if s.bump_map.is_some() { -s.bump_offset_km * 1000.0 } else if p.se.is_some() { -super::gen_ref(p) * span } else { -0.35 * span };
        let fallback = base + (0.08 + 0.72 * f64::from(*fraction)) * span;
        let level = level_m.unwrap_or(if ocean { fallback.max(DRY_M + span * 0.04) } else { fallback });
        Some(Field { level, scale: (span * 0.018).clamp(1.0, 250.0), ocean })
    }
}

// For mixed worlds the lower two thirds of the normal map's alpha still
// encode sea level. Only dry ground well clear of the beach uses the rest.
const LAND_CODE: f32 = 170.0 / 255.0;
const DRY_M: f64 = 32.0;

#[derive(Clone, Copy, Debug)]
pub(super) struct Field {
    level: f64,
    scale: f64,
    ocean: bool,
}

impl Field {
    /// Height for the mesh, its parents, the normals and CPU collision, and
    /// how deep the original rock lies under the melt. Keep the coast and
    /// seabed intact where ordinary water coexists with active volcanism.
    #[inline]
    pub(super) fn sample(self, rock: f64) -> (f64, f32) {
        let depth = self.level - rock;
        if depth <= 0.0 || (self.ocean && rock <= DRY_M) {
            return (rock, 0.0);
        }
        let edge = if self.ocean {
            let t = ((rock - DRY_M) / ((self.level - DRY_M) * 0.5).max(1.0)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        } else { 1.0 };
        let depth_heat = (depth / self.scale).min(1.0).sqrt();
        (rock + depth * edge, (depth_heat * ((edge - 0.97) / 0.03).clamp(0.0, 1.0)) as f32)
    }

    #[inline]
    pub(super) fn encode(self, shore: f32, heat: f32) -> f32 {
        if self.ocean { LAND_CODE * shore + (1.0 - LAND_CODE) * heat } else { heat }
    }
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
    pub(super) fn read(vfs: &Vfs, lights: &TileLayer, bump: Option<&TileLayer>, surface: &SurfaceParams, proc: &ProcSurface) -> Self {
        // A mod may supply a lava map on top of generated relief. Use a
        // coarser grid in that case to bound CPU height generation costs.
        let level = lights.max_level.min(bump.map_or(1, |b| b.max_level)).min(3);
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
                    let height = bump.and_then(|b| vfs.read(&b.tile_path(key)).ok()).and_then(|b| decode_height(&b));
                    pools.add_tile(key, &rgb, height.as_ref(), surface, proc);
                }
            }
        }
        let count = pools.level_basins();
        bevy::log::info!("Mapped lava: {count} basins, {} hot map samples", pools.pixels.len());
        pools
    }

    fn add_tile(&mut self, key: TileKey, rgb: &image::RgbImage, height: Option<&HeightTile>, surface: &SurfaceParams, proc: &ProcSurface) {
        let (u0, v0, size) = key.uv_rect();
        let spacing = proc.radius_m * std::f64::consts::FRAC_PI_2 / self.side as f64;
        for y in 0..SPAN {
            for x in 0..SPAN {
                let red = rgb.get_pixel((x + 2) as u32, (y + 2) as u32)[0];
                if red < MIN_RED { continue; }
                let (u, v) = ((x as f64 + 0.5) / SPAN as f64, (y as f64 + 0.5) / SPAN as f64);
                let metres = if let Some(tile) = height {
                    surface.height_m(tile.sample(u, v))
                } else {
                    let dir = key.face.uv_to_dir(u0 + size * u, v0 + size * v);
                    proc.height_m_lod(dir, spacing)
                };
                let sample = Sample { heat: linear_red(red), level: metres as f32 };
                self.pixels.insert((key.face, key.col as i32 * SPAN + x, key.row as i32 * SPAN + y), sample);
            }
        }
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

    pub(super) fn heat(&self, face: CubeFace, u: f64, v: f64) -> f32 {
        self.sample(face, u, v).heat
    }

    pub(super) fn hot_patch(&self, key: TileKey) -> bool {
        let (u, v, size) = key.uv_rect();
        // Vents only resolve at the finest levels, finer than a map texel.
        [0.0, 0.5, 1.0].into_iter().any(|x| [0.0, 0.5, 1.0].into_iter().any(|y|
            self.sample(key.face, u + size * x, v + size * y).heat > 0.10))
    }

    pub(super) fn height(&self, face: CubeFace, u: f64, v: f64, rock: f64) -> f64 {
        let s = self.sample(face, u, v);
        let t = ((s.heat as f64 - 0.015) / 0.075).clamp(0.0, 1.0);
        let floor = s.level as f64 - 24.0;
        rock + (floor - rock) * t * t * (3.0 - 2.0 * t)
    }
}

/// Candidate patches only exist in the last kilometre of terrain LODs.
/// Keep only visible vents resident. The GPU checks the actual heat at each
/// vent centre, so an impact on an already resident patch can boil and cool
/// without remeshing the ground.
#[derive(Component)]
pub(super) struct VentPatch {
    pub key: TileKey,
    pub hot: bool,
}

pub(super) fn sync_vents(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    draw: Res<crate::throw::SurfaceDraw>,
    bodies: Query<(&SystemBody, &Terrain)>,
    patches: Query<(Entity, &VentPatch, &BodyAttached, &NodeNoise)>,
    mut live: Local<NodeMap<Entity, Option<Entity>>>,
) {
    let active = |patch: &VentPatch, a: &BodyAttached| {
        let (body, terrain) = bodies.get(a.body).ok()?;
        ((patch.hot && terrain.lava.active(body)) || terrain.impact_lava(body, &draw)).then_some(terrain)
    };
    live.retain(|parent, child| {
        if patches.get(*parent).is_ok_and(|(_, p, a, _)| active(p, a).is_some()) {
            return true;
        }
        if let Some(e) = child {
            commands.entity(*e).try_despawn();
        }
        false
    });
    for (e, patch, a, node) in &patches {
        if live.contains_key(&e) { continue; }
        let Some(terrain) = active(patch, a) else { continue };
        let Some(grid) = terrain.node_grid(&patch.key) else { continue };
        let mut vents = Vents::default();
        vents.build(patch.key, terrain.radius, a.center, grid);
        let child = (!vents.positions.is_empty()).then(|| {
            commands.spawn((
                Mesh3d(meshes.add(vents.mesh())),
                MeshMaterial3d(node.ground.clone()),
                Transform::IDENTITY,
                Visibility::Inherited,
                // The CPU vertices sit at their launch point. The GPU can
                // throw them past that box, or move them with a crater floor.
                bevy::camera::visibility::NoFrustumCulling,
                ChildOf(e),
            )).id()
        });
        live.insert(e, child);
    }
}

#[derive(Default)]
struct Vents {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    heights: Vec<f32>,
    dirs: Vec<[f32; 3]>,
    morph: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

fn hash(mut n: u32) -> u32 {
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846ca68b);
    n ^ (n >> 16)
}

impl Vents {
    fn mesh(self) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs)
            .with_inserted_attribute(ATTRIBUTE_HEIGHT, self.heights)
            .with_inserted_attribute(ATTRIBUTE_BODY_DIR, self.dirs)
            .with_inserted_attribute(ATTRIBUTE_MORPH, self.morph)
            .with_inserted_indices(Indices::U32(self.indices))
    }

    fn build(&mut self, key: TileKey, radius: f64, center: DVec3, grid: &[f32]) {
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
                    let (u, v) = (x / span, y / span);
                    let dir = key.face.uv_to_dir(u, v);
                    let height = sample_grid(key, grid, u, v);
                    let origin = dir * (radius + height) - center;
                    // The shader samples the same heat field as the liquid.
                    // Store its coordinates and an independent vent threshold.
                    let site = [((x - x0) / edge) as f32, ((y - y0) / edge) as f32, 0.165 + 0.12 * rand(19) as f32];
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
                                self.dirs.push(site);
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
    use super::super::GRID;

    fn rock() -> BodyRecord {
        let mut cat = se_core::catalog::Catalog::default();
        cat.load_sc(r#"Planet "Rock" { ParentBody "Sol" Class "Terra" Mass 1 Radius 6371 }"#, "test.sc");
        cat.bodies.pop().unwrap()
    }

    fn generated() -> sg::SurfaceGen {
        sg::SurfaceGen { p: [sg::UNSET; sg::N_PARAMS], color: None, classes: sg::Classes { bulk: sg::bulk::TERRA, ..Default::default() } }
    }

    fn planet(k: f64) -> ProcSurface {
        ProcSurface::for_body("Rock", Some("Terra"), 6371e3, 6e24, k, false, false, false)
    }

    #[test]
    fn planets_and_moons_use_catalog_climate_or_temperature_in_that_order() {
        let mut b = rock();
        let mut g = generated();
        let s = SurfaceParams::default();
        let c = Completion { lava_coverage: 0.42, ..Default::default() };
        let cool = planet(240.0);
        let hot = planet(1200.0);
        assert!(matches!(Source::for_body(&b, &s, &cool, &g, None), Source::Off));
        assert!(Source::for_body(&b, &s, &hot, &g, None).fraction() > 0.0);
        b.tag = se_core::catalog::BodyTag::Moon;
        assert_eq!(Source::for_body(&b, &s, &cool, &g, Some(&c)).fraction(), 0.42);
        g.p[sg::LAVA_COVER_TIDAL] = 0.125;
        g.p[sg::LAVA_COVER_YOUNG] = 0.25;
        g.p[sg::LAVA_COVER_SUN] = 0.125;
        assert_eq!(Source::for_body(&b, &s, &hot, &g, Some(&c)).fraction(), 0.5);
        g.p[sg::LAVA_LEVEL] = 0.07;
        assert_eq!(Source::for_body(&b, &s, &hot, &g, Some(&c)).fraction(), 0.07);
        g.p[sg::LAVA_LEVEL] = 0.0;
        assert!(matches!(Source::for_body(&b, &s, &hot, &g, Some(&c)), Source::Off));
    }

    #[test]
    fn explicit_maps_win_over_no_lava_and_do_not_share_their_basins() {
        let mut b = rock();
        b.block = se_core::sc::parse("NoLava true");
        let src = |s: &SurfaceParams| Source::for_body(&b, s, &planet(1900.0), &generated(), None);
        assert!(matches!(src(&SurfaceParams::default()), Source::Off));
        let Source::Map(io_pool) = src(&io()) else { panic!("lost Io's explicit map") };
        let other = SurfaceParams { glow_map: Some("Moon/LavaMap".into()), ..io() };
        let Source::Map(moon_pool) = src(&other) else { panic!("lost custom map") };
        assert!(!Arc::ptr_eq(&io_pool, &moon_pool));
    }

    #[test]
    fn a_hot_giant_never_grows_vents_and_a_thrown_rock_cools_dynamically() {
        let mut g = generated();
        g.classes.bulk = sg::bulk::NEPTUNE;
        let mut b = rock();
        let s = SurfaceParams::default();
        assert!(matches!(Source::for_body(&b, &s, &planet(2200.0), &g, None), Source::Off));
        b.source = se_core::catalog::RUNTIME_SOURCE.into();
        let mut source = Source::for_body(&b, &s, &planet(180.0), &generated(), None);
        assert!(!source.activate(None));
        assert!(!source.activate(Some(180.0)));
        assert!(source.activate(Some(1900.0)));
        assert!(source.needs_level());
        let initial = source.fraction();
        assert!(initial > 0.5 && initial < 1.0);
        assert!(!source.activate(Some(500.0)));
        assert!(!source.activate(Some(2200.0)));
        assert_eq!(source.fraction(), initial, "heating and cooling must not move the terrain");
        b.class = Some("Glacia".into());
        assert!(matches!(Source::for_body(&b, &s, &planet(180.0), &generated(), None), Source::Off));
    }

    #[test]
    fn the_lake_level_uses_all_faces_and_leaves_high_ground_untouched() {
        let tiles: [HeightTile; 6] = std::array::from_fn(|i| HeightTile {
            w: 4, h: 4, data: vec![i as f32 * 0.125; 16], border: 1.0, span: 1.0, setback: default(),
        });
        let level = |order: [usize; 6]| {
            let mut source = Source::Basins { fraction: 0.4, level_m: None };
            assert!(source.needs_level());
            source.choose_level(order.map(|i| &tiles[i]), 0.0, 1000.0, false);
            assert!(!source.needs_level());
            source.field(&planet(1200.0), &SurfaceParams::default(), false).unwrap()
        };
        let a = level([0,1,2,3,4,5]);
        let b = level([5,3,1,2,0,4]);
        assert_eq!(a.level, b.level);
        assert!((250.0..251.0).contains(&a.level));
        assert_eq!(a.sample(60.0).0, a.sample(240.0).0);
        assert!(a.sample(60.0).1 > a.sample(240.0).1);
        assert_eq!(a.sample(400.0), (400.0, 0.0));
    }

    #[test]
    fn ocean_depth_and_beaches_survive_mixed_lava_and_water() {
        let f = Field { level: 850.0, scale: 50.0, ocean: true };
        for h in [-200.0, -1.0, 0.0, 2.0, 30.0, 920.0] {
            assert_eq!(f.sample(h), (h, 0.0));
        }
        assert_eq!(f.sample(650.0), (850.0, 1.0));
        for shore in [0.0, 0.3, 0.5, 0.7, 1.0] {
            let encoded = (f.encode(shore, 0.0) * 255.0).round() / 255.0;
            assert!((encoded / LAND_CODE - shore).abs() < 0.003);
            assert!(encoded <= LAND_CODE);
        }
        assert_eq!(f.encode(1.0, 1.0), 1.0);
    }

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
        assert!(mapped(&io()));
        assert!(!mapped(&SurfaceParams { glow_permanent: false, ..io() }));
        assert!(!mapped(&SurfaceParams { glow_map: Some("Earth/Lights-SE".into()), ..io() }));
        assert!(!mapped(&SurfaceParams::default()));
    }

    #[test]
    fn a_mapped_lake_can_use_procedural_relief_without_a_height_map() {
        let mut pools = Pools { side: SPAN, ..Default::default() };
        let mut image = image::RgbImage::new(256, 256);
        image.put_pixel(52, 62, image::Rgb([255, 40, 0]));
        image.put_pixel(53, 62, image::Rgb([255, 40, 0]));
        let key = TileKey::root(CubeFace::PosX);
        pools.add_tile(key, &image, None, &SurfaceParams::default(), &planet(1250.0));
        assert_eq!(pools.level_basins(), 1);
        let h = |x| pools.height(key.face, x / SPAN as f64, 60.5 / SPAN as f64, 127.0);
        assert!(h(50.5).is_finite());
        assert_eq!(h(50.5), h(51.5));
        assert_eq!(h(55.5), 127.0);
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
            lake.pixels.insert(key, Sample { level: io().height_m(level) as f32, heat: 1.0 });
        }
        assert_eq!(lake.level_basins(), 2);
        let n = lake.side as f64;
        let level = |x, y| lake.height(face, x / n, y / n, 742.0);
        for x in [-0.5, 0.0, 0.5] {
            assert_eq!(level(SPAN as f64 + x, 6.5), -24.0);
        }
        assert_eq!(level(n, 20.5), 1476.0);
        assert_eq!(level(42.5, 50.5), 742.0);
        assert_eq!(lake.pixels[&adjacent].level, 1500.0);
    }

    #[test]
    fn each_vent_has_one_owner_when_its_parent_splits() {
        let face = CubeFace::PosY;
        let radius = 64.0 / std::f64::consts::FRAC_PI_2;
        let vents = |key| {
            let mut v = Vents::default();
            v.build(key, radius, DVec3::ZERO, &[0.0; GRID * GRID]);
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
