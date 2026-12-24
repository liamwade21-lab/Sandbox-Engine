//! Animate the terrain's original lava colour, mapped glow and actual impact
//! melt. The material never chooses sites, a lake level or an area budget.

#[cfg(test)]
mod inventory;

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
use se_core::{catalog::BodyRecord, proc_surface::{ProcSurface, SurfaceKind}, surface_gen as sg};
use std::{collections::HashMap, sync::{Arc, OnceLock}};

#[derive(Clone, Default)]
pub(super) enum Source {
    #[default]
    Off,
    /// Each body owns its own flood fill. Io has NoLava to suppress *generated*
    /// volcanism, but its permanent lights explicitly locate real lakes.
    Map(Arc<OnceLock<Pools>>),
    /// The same LavaLevel uniform used by the rocky thermal shader. Its
    /// support and the original biome blend are evaluated on the surface.
    Terrain { level: f32 },
}

/// For scripted captures compare the real surface mask, independently of
/// red illumination, city lights or the colours of ordinary ground.
pub(super) fn show_mask() -> bool {
    static MASK: OnceLock<bool> = OnceLock::new();
    *MASK.get_or_init(|| std::env::var("SE_LAVA_MASK").as_deref() == Ok("1"))
}

fn mapped(s: &SurfaceParams) -> bool {
    s.glow_permanent && s.glow_map.as_deref().is_some_and(|path| {
        let p = path.to_ascii_lowercase().replace('\\', "/");
        p == "io/lights-se" || p.split('/').any(|part| part.starts_with("lava") || part.starts_with("magma"))
    })
}

impl Source {
    pub(super) fn for_body(body: &BodyRecord, s: &SurfaceParams, p: &ProcSurface, g: &sg::SurfaceGen) -> Self {
        if p.kind.is_giant() || g.classes.bulk >= sg::bulk::NEPTUNE {
            return Self::Off;
        }
        if mapped(s) {
            return Self::Map(Arc::default());
        }
        // An impact carries its own time-dependent melt in the dent texture.
        // The temperature of a thrown body alone is blackbody emission.
        if body.source == se_core::catalog::RUNTIME_SOURCE || body.block.bool("NoLava").unwrap_or(false) {
            return Self::Off;
        }
        // Original terrain.rs thermal_uniform. This is a height parameter,
        // never the fraction of the planet to bury under a new flat surface.
        let level = g.get(sg::LAVA_LEVEL).unwrap_or(if p.kind == SurfaceKind::Lava { 0.5 } else { 0.0 });
        let designed = p.se.is_none() && p.kind == SurfaceKind::Lava && s.diff_map.is_none();
        if level > 0.01 || designed { Self::Terrain { level } } else { Self::Off }
    }

    pub(super) fn level(&self) -> f32 {
        match self {
            Self::Terrain { level } => *level,
            _ => 0.0,
        }
    }

    pub(super) fn active(&self) -> bool {
        !matches!(self, Self::Off)
    }

    pub(super) fn trace(&self, body: &BodyRecord, p: &ProcSurface, climate: Option<&se_core::climate::Completion>) {
        static TRACE: OnceLock<bool> = OnceLock::new();
        if !*TRACE.get_or_init(|| std::env::var("SE_LAVA_TRACE").as_deref() == Ok("1")) { return; }
        let name = body.names.first().map_or("?", String::as_str);
        let mode = match self { Self::Off => "none", Self::Map(_) => "map", Self::Terrain { .. } => "terrain" };
        info!("lava source: {name} K {:.2} mode {mode} level {:.6} thermal {:.2}",
            p.mean_temperature(climate), self.level(), p.temperature_k);
    }

    pub(super) fn uniform(&self, gravity: f32) -> Vec4 {
        let kind = match self {
            Self::Off => 0.0,
            Self::Map(_) => 1.0,
            Self::Terrain { .. } => 2.0,
        };
        Vec4::new(kind, gravity, 0.0, 0.0)
    }

    /// Conservative bound for culling vent meshes and excluding buildings.
    /// This cannot change the colour, height or coverage of the surface.
    pub(super) fn ceiling(&self, p: &ProcSurface) -> Option<f64> {
        let Self::Terrain { level } = *self else { return None };
        // The rocky shader's height factor hits zero at (.4 + .4 L) / .8.
        // The designed lava biome ends at h/relief + noise * .08 = .3.
        let thermal = if level > 0.01 { 0.5 + 0.5 * f64::from(level) } else { 0.0 };
        let max_h = if thermal > 1.0 { f64::INFINITY } else { thermal.max(0.38) };
        Some(p.relief_m.max(1.0) * max_h)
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
        ((patch.hot && terrain.lava.active()) || terrain.impact_lava(body, &draw)).then_some(terrain)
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

    pub(super) fn rock() -> BodyRecord {
        let mut cat = se_core::catalog::Catalog::default();
        cat.load_sc(r#"Planet "Rock" { ParentBody "Sol" Class "Terra" Mass 1 Radius 6371 }"#, "test.sc");
        cat.bodies.pop().unwrap()
    }

    pub(super) fn generated() -> sg::SurfaceGen {
        sg::SurfaceGen { p: [sg::UNSET; sg::N_PARAMS], color: None, classes: sg::Classes { bulk: sg::bulk::TERRA, ..Default::default() } }
    }

    pub(super) fn planet(k: f64) -> ProcSurface {
        ProcSurface::for_body("Rock", Some("Terra"), 6371e3, 6e24, k, false, false, false)
    }

    #[test]
    fn animation_uses_the_original_terrain_level_and_ignores_activity_and_area_budgets() {
        let mut b = rock();
        let mut g = generated();
        let s = SurfaceParams::default();
        let cool = planet(240.0);
        let hot = planet(1300.0);
        b.tag = se_core::catalog::BodyTag::Moon;
        g.p[sg::LAVA_COVER_TIDAL] = 0.125;
        g.p[sg::LAVA_COVER_YOUNG] = 0.25;
        g.p[sg::LAVA_COVER_SUN] = 0.125;
        for p in [cool, planet(295.), planet(760.)] {
            assert!(!Source::for_body(&b, &s, &p, &g).active());
        }
        let original = Source::for_body(&b, &s, &hot, &g);
        assert_eq!(original.level(), 0.5);
        assert_eq!(original.ceiling(&hot), Some(0.75 * hot.relief_m));
        g.p[sg::LAVA_LEVEL] = 0.07;
        assert_eq!(Source::for_body(&b, &s, &hot, &g).level(), 0.07);
        g.p[sg::LAVA_LEVEL] = 0.0;
        assert_eq!(Source::for_body(&b, &s, &hot, &g).level(), 0.0);
    }

    #[test]
    fn explicit_maps_win_over_no_lava_and_do_not_share_their_basins() {
        let mut b = rock();
        b.block = se_core::sc::parse("NoLava true");
        let src = |s: &SurfaceParams| Source::for_body(&b, s, &planet(1900.0), &generated());
        assert!(matches!(src(&SurfaceParams::default()), Source::Off));
        let Source::Map(io_pool) = src(&io()) else { panic!("lost Io's explicit map") };
        let other = SurfaceParams { glow_map: Some("Moon/LavaMap".into()), ..io() };
        let Source::Map(moon_pool) = src(&other) else { panic!("lost custom map") };
        assert!(!Arc::ptr_eq(&io_pool, &moon_pool));
    }

    #[test]
    fn gas_or_a_simulation_temperature_cannot_place_new_lakes() {
        let mut g = generated();
        g.classes.bulk = sg::bulk::NEPTUNE;
        let mut b = rock();
        let s = SurfaceParams::default();
        assert!(!Source::for_body(&b, &s, &planet(2200.0), &g).active());
        b.source = se_core::catalog::RUNTIME_SOURCE.into();
        for k in [180., 900., 1900., 2200.] {
            assert!(!Source::for_body(&b, &s, &planet(k), &generated()).active());
        }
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
