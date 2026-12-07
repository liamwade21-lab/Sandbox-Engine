//! Thrown bodies as Universe Sandbox draws a fresh rock (port guide §9.2 row 8; the decompile's
//! `docs/systems/rendering-surface.md` §5.1, §5.2, §5.5-§5.7, §5.14, §5.18 and `rendering-surface/fresh-rock.md`, "FR"):
//! US's quad-sphere (`QuadSphere_N2`..`N128`, picked by its size on screen), pushed in by two of US's 16 height maps
//! while it is light (lumpy below 1e17 kg, round from 1e19 kg: `Roughness`), coloured by its outer material's solid
//! colour as a ramp over the height maps (`SRP/Planet` with `CUSTOM_COLOR_ON`), lit by its collision's sun as the
//! fragments are. Every thrown body but the stars, white dwarfs and neutron stars (SE's own star sphere and sprite draw
//! them: `stars.rs`) and the black holes (US's screen-space lens takes their place: `lens.rs`). The shader is
//! `assets/shaders/usim/rock.wesl`; the render world's half is `draw/gpu.rs`. The effects of a collision with a star (the
//! shockwave rings, the glow marks, the supernovae's blobs) are drawn by `draw/effects.rs`, whose files are read on the
//! same thread.
//!
//! This half runs in the main world after the camera has moved: it turns this frame's thrown bodies of
//! [`ThrownBodies`] into [`RockInstance`] records grouped by mesh, in one [`RockFrame`] the render world copies. With no
//! thrown body it writes nothing (so nothing is extracted, written to the GPU or drawn), but the one frame that empties
//! it. US's files (the seven meshes, the 16 height maps and their normal maps, the materials' colours) are read on a
//! thread at start: the maps become two texture arrays, level 0 only (US's shader reads level 0 alone).
//!
//! A body's two maps, their mixes, offsets and flips are its own, as the core made them (`Body::height_maps`, carried by
//! `ThrownBody::height_maps`): the maps its surface tile was seeded from, so the rock looks like the ground its physics
//! has. Ours, not US's: the contrast is drawn from its id (`fragments::id_hash`) through .NET's generator (the core does
//! not hold a body's contrast; US draws it from one unseeded generator shared by every body: FR §2.1); a map the game
//! does not ship is drawn with a mix of 0 (the physics binds Unity's grey there: flat); the light and ambient as the
//! fragments'; the pool `tune::ROCK_POOL`. US applies `Roughness` only to a body with a surface tile (every body in US has one); here it applies
//! with or without (`SE_THROW_SURFACE`), so the look does not depend on that switch.
//!
//! Places as the fragments': camera-relative in f64, reduced to f32, by the far-space factor of the collision's centre,
//! so a rock has true depth among its fragments and its target. Meshes are converted once at load as the fragments' are
//! (`fragments::convert_mesh`). US's `N8` has no tangents: they are made as the other levels have them
//! ([`quad_sphere_tangents`]).

pub(super) mod effects;
pub(super) mod gpu;

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::render_resource::{Extent3d, TextureViewDescriptor, TextureViewDimension};
use bytemuck::{Pod, Zeroable};
use se_core::upos::UPos;
use se_core::usim::rng::DotNetRandom;
use se_core::usim::BodyId;
use se_core::usim::surface::{HeightMap, HeightMaps};

use super::assets::{TextureFile, USIM_MESHES, USIM_TEXTURES, UsmMesh, load_usim_mesh, load_usim_texture, read_usim};
use super::bridge::{ThrownBodies, ThrownBody, ThrownStar, ThrownStars};
use super::fragments::{Collisions, MeshRange, Vertex, convert_mesh, id_hash, inverse_screen_height};
use super::tune;
use super::worlds::Kind;
use crate::camera::{FlyCamera, MainCamera};
use crate::system::{AmbientLighting, BodyLighting, SystemBody};
use crate::universe::ScaledSpace;

/// The render world's halves: the thrown bodies' pass and the effects' pass.
pub(super) fn build_render(app: &mut App) {
    gpu::build(app);
    effects::build(app);
}

/// US's quad-sphere levels (`SphereLoD`, FR §5), coarsest first: one draw each.
const SPHERES: [&str; 7] = [
    "QuadSphere_N2_eqNZ_pad50",
    "QuadSphere_N4_eqNZ_pad50",
    "QuadSphere_N8_eqNZ_pad50",
    "QuadSphere_N16_eqNZ_pad50",
    "QuadSphere_N32_eqNZ_pad50",
    "QuadSphere_N64_eqNZ_pad50",
    "QuadSphere_N128_eqNZ_pad50",
];
pub(super) const LEVELS: usize = SPHERES.len();
/// `LoDHelper.cs:64-124`: a level up to each size (`ClampedPixelSize`), the finest past the last.
const LEVEL_UP_TO_PX: [f64; LEVELS - 1] = [10.0, 32.0, 64.0, 128.0, 512.0, 2048.0];
/// The height maps (`planet1_height`..`planet16_height`) and their normal maps: one array layer each, map N at N - 1.
const MAPS: usize = 16;

// US's own numbers (SpaceGoggles, port guide §9.4; FR §6).
/// `VisualBodyScaleMultiplier`: Exaggerated, 4 (`TransformToRenderSpaceSystem.cs:101-115`).
const BODY_SCALE_MULTIPLIER: f64 = 4.0;
/// The smallest a rock is drawn, as a radius on screen in px (`SystemBody::px_radius`'s measure): US's `px` (`record`) is
/// the radius over the distance times the screen's height over the half-angle's tangent, twice the radius on screen, so
/// its 4 is 4 px across. A thrown planet holds ground only above it (`thrown_planets.rs` `allot_grounds`): the rock and
/// the planet meet at one size.
pub(super) const ROCK_LEAST_PX_RADIUS: f64 = BODY_SCALE_MULTIPLIER / 2.0;
/// `Roughness` is 1 below this mass and 0 from the next (kg), linear between (`DetermineStateSystem.cs:99-123`).
const LUMPY_BELOW_KG: f64 = 1.0e17;
const ROUND_FROM_KG: f64 = 1.0e19;
/// The palette from a solid colour c: High = c^0.6, Low = c^1.5 (`AppearanceComponent.cs:1323-1352`).
const HIGH_POW: f32 = 0.6;
const LOW_POW: f32 = 1.5;

/// One thrown body as `rock.wesl` reads it (`RockInstance` there; a test reads both files): 160 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct RockInstance {
    /// Camera-relative render-space place.
    pub position: [f32; 3],
    /// US's `TransformedRadius` (render units): its radius, or 4 px's worth when that is more.
    pub scale: f32,
    /// Its turn (x, y, z, w), body to render space.
    pub rotation: [f32; 4],
    /// `_HighColor`, `_MidColor`, `_LowColor` (linear rgb); w: `_Contrast`, `_Roughness`, 0.
    pub high: [f32; 4],
    pub mid: [f32; 4],
    pub low: [f32; 4],
    /// `_HeightMapMix` (x, y) and `_HeightMapOffsets`' two longitudes (offset / 360): (mix A, mix B, offset A, offset B).
    pub mix_offsets: [f32; 4],
    /// `_HeightMapFlips`: (flip H A, flip V A, flip H B, flip V B), 0 or 1.
    pub flips: [f32; 4],
    /// The two maps' layers (0..15), the collision's light (an index into the frame's lights), 0.
    pub maps: [u32; 4],
    /// Its tidal shape (`ThrownBody::shape_frame`, `shape`): the turn from its body frame to the ellipsoid's axes (x, y,
    /// z, w) and the semi-axes over its radius (xyz; w 0). The identity and 1 draw it round, exactly as before.
    pub shape_frame: [f32; 4],
    pub shape: [f32; 4],
}

/// US's files the rocks use, read on a thread at start (their buffers are made in the render world on the first frame
/// with a thrown body).
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct RockAssets {
    pub vertices: Arc<Vec<Vertex>>,
    pub indices: Arc<Vec<u32>>,
    /// Per level, coarsest first.
    pub meshes: [MeshRange; LEVELS],
    /// The 16 height maps (R8: US's `.a` is `.r`) and their normal maps (xyz the normal, a the shape's height), as
    /// texture arrays.
    pub heights: Handle<Image>,
    pub normals: Handle<Image>,
    /// Each material's solid colour as stored (`MaterialData.Hashcode`, `GPUColorParams.solidColor`).
    pub colors: Arc<Vec<(i32, [f32; 3])>>,
}

/// This frame's thrown bodies, as the render world copies them.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct RockFrame {
    /// The records, by level (coarsest first).
    pub instances: Arc<Vec<RockInstance>>,
    /// Per level, its first record and how many.
    pub draws: [[u32; 2]; LEVELS],
    pub lights: [[Vec4; 2]; tune::MAX_COLLISIONS],
    pub ambient: f32,
}

impl RockFrame {
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }
}

/// The layer of one of the 16 shipped height maps (`planet<N>_height`, layer N - 1) in the rocks' arrays and the surface
/// kernels' views; `None` for a map the game does not ship (Unity's grey for an empty source, a catalog body's own map:
/// not shipped, decided 2026-12-06).
pub(super) fn height_map_layer(map: HeightMap) -> Option<u32> {
    match map {
        HeightMap::Planet(n) if (1..=MAPS as u8).contains(&n) => Some(u32::from(n) - 1),
        _ => None,
    }
}

/// A body's height maps as US's material reads them (`AppearanceComponent.cs:1658-1668`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// The two maps' layers ([`height_map_layer`]; 0 for a map with a mix of 0).
    pub layers: [u32; 2],
    /// `_HeightMapMix`: (Mix0 · UseHeightMap0, Mix1 · UseHeightMap1), negative inverting its map; 0 for a map the game
    /// does not ship.
    pub mix: [f32; 2],
    /// `_HeightMapOffsets`' longitudes (offset / 360).
    pub offsets: [f32; 2],
    /// `_HeightMapFlips`, 0 or 1.
    pub flips: [f32; 4],
}

/// The look of a body's own height maps; with none (no appearance) both mixes are 0: a smooth body, as US draws it.
pub fn look(maps: Option<&HeightMaps>) -> Look {
    let Some(m) = maps else { return Look::default() };
    let layer = |k: usize| height_map_layer(m.maps[k]).filter(|_| m.use_maps[k]);
    let (l0, l1) = (layer(0), layer(1));
    let f = |b: bool| f32::from(u8::from(b));
    Look {
        layers: [l0.unwrap_or(0), l1.unwrap_or(0)],
        mix: [if l0.is_some() { m.mix[0] } else { 0.0 }, if l1.is_some() { m.mix[1] } else { 0.0 }],
        offsets: [m.offset_degrees[0] / 360.0, m.offset_degrees[1] / 360.0],
        flips: m.flips.map(f),
    }
}

/// `Contrast` = u³ (`PlanetAppearance.Randomize`, FR §2.1). The core does not hold a body's contrast, so it is ours:
/// drawn from the body's id through .NET's generator (US's `RandomExtension.Float()`), stable for its life.
pub fn contrast(id: BodyId) -> f32 {
    let u = DotNetRandom::new(id_hash(id) as i32).next_double() as f32;
    u * u * u
}

/// `Roughness` (`DetermineStateSystem.cs:99-123`): `InverseLerp(1e19, 1e17, M)`, by the CURRENT mass (FR §6.1).
pub fn roughness(mass_kg: f64) -> f32 {
    ((mass_kg - ROUND_FROM_KG) / (LUMPY_BELOW_KG - ROUND_FROM_KG)).clamp(0.0, 1.0) as f32
}

/// The quad-sphere level for a size on screen (`ClampedPixelSize`, `LoDHelper.cs:64-124`).
pub fn level(clamped_px: f64) -> usize {
    LEVEL_UP_TO_PX.iter().position(|&up_to| clamped_px <= up_to).unwrap_or(LEVELS - 1)
}

/// Unity's `GammaToLinearSpace`: what `Material.SetColor` does to a colour in a linear project (rendering-surface.md
/// §5.18: the shader sees the colours decoded).
fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// `_HighColor`, `_MidColor`, `_LowColor` from a material's solid colour (as stored): c^0.6, c, c^1.5 per channel, then
/// decoded to linear.
pub fn palette(solid: [f32; 3]) -> [[f32; 3]; 3] {
    let ramp = |p: f32| solid.map(|c| to_linear(c.powf(p)));
    [ramp(HIGH_POW), ramp(1.0), ramp(LOW_POW)]
}

/// The tangents US's other quad-sphere levels carry (`N8` has none): along the longitude, `normalize(-n.z, 0, n.x)` in
/// Unity's space, w -1; +x on the poles.
fn quad_sphere_tangents(normals: &[[f32; 3]]) -> Vec<[f32; 4]> {
    normals
        .iter()
        .map(|&[x, _, z]| {
            let t = Vec3::new(-z, 0.0, x).try_normalize().unwrap_or(Vec3::X);
            [t.x, t.y, t.z, -1.0]
        })
        .collect()
}

/// The view's numbers a record needs.
#[derive(Clone, Copy, Debug)]
struct View {
    cam: UPos,
    /// US's `HFoV / Screen.height` (`fragments::inverse_screen_height`).
    inverse_height: f64,
}

/// A thrown body's record, its level and how big it is on screen (true radius over distance: the pool keeps the
/// biggest). Its size (`TransformToRenderSpaceSystem.cs:101-115`, rendering-stars.md §5.1): `px = H / (HFoV d) · R`,
/// and under 4 a 4 px sphere.
fn record(b: &ThrownBody, view: View, k: f64, light: u32, colors: &[(i32, [f32; 3])]) -> (RockInstance, usize, f64) {
    let delta = b.pos.delta_m(view.cam) * k;
    let d = delta.length();
    let r = b.radius_m * k;
    let px = r / (view.inverse_height * d);
    let grown = px < BODY_SCALE_MULTIPLIER;
    let (scale, clamped_px) = if grown { (BODY_SCALE_MULTIPLIER * view.inverse_height * d, BODY_SCALE_MULTIPLIER) } else { (r, px) };
    let maps = look(b.height_maps.as_ref());
    // A material missing from the table (none of US's 13 is): white, US's third way of filling the palette.
    let solid = b.outer_material.and_then(|m| colors.iter().find(|c| c.0 == m)).map_or([1.0; 3], |c| c.1);
    let [high, mid, low] = palette(solid);
    let rough = roughness(b.mass_kg);
    let rec = RockInstance {
        position: delta.as_vec3().to_array(),
        scale: scale as f32,
        rotation: b.orient.as_quat().normalize().to_array(),
        high: [high[0], high[1], high[2], contrast(b.id)],
        mid: [mid[0], mid[1], mid[2], rough],
        low: [low[0], low[1], low[2], 0.0],
        mix_offsets: [maps.mix[0], maps.mix[1], maps.offsets[0], maps.offsets[1]],
        flips: maps.flips,
        maps: [maps.layers[0], maps.layers[1], light, 0],
        shape_frame: b.shape_frame.as_quat().normalize().to_array(),
        shape: b.shape.as_vec3().extend(0.0).to_array(),
    };
    (rec, level(clamped_px), r / d.max(f64::MIN_POSITIVE))
}

/// Whether a body (`star`: its star-like entry, if it has one) is drawn here: thrown (a main body after a takeover too),
/// and not a star, white dwarf, neutron star (`stars.rs` draws those) or black hole (US draws no body for one: its lens
/// takes its place, `lens.rs`; port guide §9.2 row 15), nor a thrown planet its `SystemBody` draws (`thrown_planets.rs`).
fn drawn(b: &ThrownBody, star: Option<&ThrownStar>) -> bool {
    b.kind == Kind::Thrown && !b.black_hole && star.is_none() && !b.as_body
}

/// The frame's records: at most `cap` (the biggest on screen kept; `true` when some were left out), grouped by level.
fn arrange(mut recs: Vec<(RockInstance, usize, f64)>, cap: usize) -> (Vec<RockInstance>, [[u32; 2]; LEVELS], bool) {
    let over = recs.len() > cap;
    if over {
        recs.sort_by(|a, b| b.2.total_cmp(&a.2));
        recs.truncate(cap);
    }
    // Stable: equal levels keep their order.
    recs.sort_by_key(|r| r.1);
    let mut draws = [[0u32; 2]; LEVELS];
    for (i, r) in recs.iter().enumerate() {
        let d = &mut draws[r.1];
        if d[1] == 0 {
            d[0] = i as u32;
        }
        d[1] += 1;
    }
    (recs.into_iter().map(|r| r.0).collect(), draws, over)
}

/// Builds this frame's [`RockFrame`] from [`ThrownBodies`]; writes nothing while there is no thrown body (only the frame
/// that empties it). Before US's files are read, nothing is drawn.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_frame(
    bodies: Res<ThrownBodies>,
    stars: Res<ThrownStars>,
    mut frame: ResMut<RockFrame>,
    assets: Option<Res<RockAssets>>,
    cam: Res<FlyCamera>,
    space: Res<ScaledSpace>,
    ambient: Res<AmbientLighting>,
    windows: Query<&Window>,
    projections: Query<&Projection, With<MainCamera>>,
    lit: Query<(&SystemBody, &BodyLighting)>,
    mut warned: Local<bool>,
) {
    let here = |&(i, b): &(usize, &ThrownBody)| drawn(b, stars.at(i));
    let (true, Some(assets)) = (bodies.0.iter().enumerate().any(|x| here(&x)), assets) else {
        if !frame.is_empty() {
            *frame = RockFrame::default();
            *warned = false;
        }
        return;
    };
    let view = View { cam: cam.pos, inverse_height: inverse_screen_height(&windows, &projections) };
    let mut collisions = Collisions::default();
    let mut recs = Vec::new();
    for (_, b) in bodies.0.iter().enumerate().filter(here) {
        let Some((light, k)) = collisions.slot(b, &cam, &space, &lit) else { continue };
        recs.push(record(b, view, k, light, &assets.colors));
    }
    let n = recs.len();
    let (instances, draws, over) = arrange(recs, tune::ROCK_POOL);
    if over && !*warned {
        warn!("throw: {n} thrown bodies to draw, more than the pool's {}: the largest on screen are drawn", tune::ROCK_POOL);
        *warned = true;
    }
    *frame = RockFrame { instances: Arc::new(instances), draws, lights: collisions.lights.map(|l| [l[0], l[1]]), ambient: ambient.0 };
}

/// What the loading thread hands over: the meshes, the two arrays' images and the colours.
struct Loaded {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    meshes: [MeshRange; LEVELS],
    heights: Image,
    normals: Image,
    colors: Vec<(i32, [f32; 3])>,
    effects: effects::EffectFiles,
}

/// The thread reading US's files for the rocks (until it is done).
#[derive(Resource)]
pub(super) struct RockLoading(Mutex<Option<JoinHandle<Result<Loaded, String>>>>);

/// The 16 maps of one kind (`planet<N>_height` or `..._normals`) as one texture array, level 0 of each (all 2048 x
/// 1024, one format: anything else is an `Err`). The surface kernels' self-test reads the height maps through it too.
pub(super) fn map_array(suffix: &str) -> Result<Image, String> {
    let files: Vec<&TextureFile> = (1..=MAPS)
        .map(|n| {
            let name = format!("planet{n}_height{suffix}");
            USIM_TEXTURES.iter().find(|t| t.name == name).ok_or(format!("{name}: not in the asset list"))
        })
        .collect::<Result<_, _>>()?;
    let mut data = Vec::new();
    let mut first: Option<Image> = None;
    for t in files {
        let img = load_usim_texture(t)?;
        let td = &img.texture_descriptor;
        let (bw, bh) = td.format.block_dimensions();
        let bytes = td.format.block_copy_size(None).ok_or(format!("{}: a format without a block size", t.file))?;
        let level0 = (td.size.width.div_ceil(bw) * td.size.height.div_ceil(bh) * bytes) as usize;
        let pixels = img.data.as_deref().filter(|d| d.len() >= level0).ok_or(format!("{}: shorter than its first level", t.file))?;
        if let Some(f) = &first
            && (f.texture_descriptor.size != td.size || f.texture_descriptor.format != td.format)
        {
            return Err(format!("{}: not the size and format of the first map", t.file));
        }
        data.extend_from_slice(&pixels[..level0]);
        first.get_or_insert(img);
    }
    let first = first.ok_or("no maps")?;
    let mut td = first.texture_descriptor.clone();
    td.size = Extent3d { depth_or_array_layers: MAPS as u32, ..td.size };
    td.mip_level_count = 1;
    let view = TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..default() };
    Ok(Image { data: Some(data), texture_descriptor: td, texture_view_descriptor: Some(view), asset_usage: RenderAssetUsages::RENDER_WORLD, ..first })
}

/// The materials' solid colours from the shipped table (`tables/material_colors.json`, AL's data table 11).
fn material_colors() -> Result<Vec<(i32, [f32; 3])>, String> {
    const FILE: &str = "tables/material_colors.json";
    let json: serde_json::Value = serde_json::from_slice(&read_usim(FILE)?).map_err(|e| format!("{FILE}: {e}"))?;
    let rows = json.as_array().ok_or(format!("{FILE}: not a list"))?;
    rows.iter()
        .map(|m| {
            let id = m["Hashcode"].as_i64().and_then(|h| i32::try_from(h).ok());
            let c = m["GPUColorParams"]["solidColor"].as_array().filter(|c| c.len() >= 3);
            match (id, c) {
                (Some(id), Some(c)) => Ok((id, [0, 1, 2].map(|i| c[i].as_f64().unwrap_or(1.0) as f32))),
                _ => Err(format!("{FILE}: a material without a Hashcode or a solidColor")),
            }
        })
        .collect()
}

/// Reads everything (on the loading thread).
fn load() -> Result<Loaded, String> {
    let (mut vertices, mut indices, mut meshes) = (Vec::new(), Vec::new(), [MeshRange::default(); LEVELS]);
    for (l, name) in SPHERES.iter().enumerate() {
        let f = USIM_MESHES.iter().find(|m| m.name == *name).ok_or(format!("{name}: not in the asset list"))?;
        let mut m: UsmMesh = load_usim_mesh(f)?;
        if m.tangents.is_none() {
            m.tangents = m.normals.as_deref().map(quad_sphere_tangents);
        }
        let (v, i) = convert_mesh(&m);
        meshes[l] = MeshRange { first_index: indices.len() as u32, index_count: i.len() as u32, base_vertex: vertices.len() as i32 };
        vertices.extend(v);
        indices.extend(i);
    }
    Ok(Loaded {
        vertices,
        indices,
        meshes,
        heights: map_array("")?,
        normals: map_array("_normals")?,
        colors: material_colors()?,
        effects: effects::load_files()?,
    })
}

/// Starts reading US's files for the rocks on a thread (about 100 MB: the start does not wait for it).
pub(super) fn start_loading(mut commands: Commands) {
    commands.insert_resource(RockLoading(Mutex::new(Some(std::thread::spawn(load)))));
}

/// Takes the files once the thread is done (runs only while [`RockLoading`] exists); without them thrown bodies are
/// not drawn (one warning).
pub(super) fn finish_loading(mut commands: Commands, loading: Res<RockLoading>, mut images: ResMut<Assets<Image>>) {
    let Ok(mut slot) = loading.0.lock() else { return };
    if !slot.as_ref().is_some_and(JoinHandle::is_finished) {
        return;
    }
    let done = slot.take().map(JoinHandle::join);
    commands.remove_resource::<RockLoading>();
    match done {
        Some(Ok(Ok(l))) => {
            info!("throw: Universe Sandbox's rock files are read ({} vertices in {LEVELS} levels, {MAPS} maps)", l.vertices.len());
            commands.insert_resource(RockAssets {
                vertices: Arc::new(l.vertices),
                indices: Arc::new(l.indices),
                meshes: l.meshes,
                heights: images.add(l.heights),
                normals: images.add(l.normals),
                colors: Arc::new(l.colors),
            });
            commands.insert_resource(l.effects.into_assets(&mut images));
        }
        Some(Ok(Err(e))) => warn!("throw: Universe Sandbox's rock and effect files did not load ({e}): thrown bodies and effects are not drawn"),
        _ => warn!("throw: the thread reading Universe Sandbox's rock and effect files failed: thrown bodies and effects are not drawn"),
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::math::{DQuat, DVec3};
    use se_core::catalog::ObjectRef;
    use se_core::usim::StarKind;

    use super::*;
    use crate::shader_text::{assert_same_bytes, shader, source};

    /// The record is the shader's, byte for byte.
    #[test]
    fn the_rock_record_is_the_shaders() {
        let size = assert_same_bytes(&source("throw/draw.rs"), "RockInstance", &shader("usim/rock.wesl"), "RockInstance", &[]);
        assert_eq!(size, 160);
        assert_eq!(size, std::mem::size_of::<RockInstance>());
    }

    /// US's size rules: lumpy below 1e17 kg, round from 1e19 kg, linear between in mass (FR §8: a 50 km rock of 2.25e18
    /// kg is 0.782); the levels by size on screen (`LoDHelper`).
    #[test]
    fn us_size_rules() {
        assert_eq!(roughness(1.8e16), 1.0);
        assert_eq!(roughness(4.87e20), 0.0);
        assert!((roughness(2.25e18) - 0.782).abs() < 1e-3);
        assert!((roughness(5.05e18) - 0.5).abs() < 1e-3);
        assert_eq!([4.0, 10.0, 10.5, 32.0, 64.0, 100.0, 512.0, 2048.0, 2049.0].map(level), [0, 0, 1, 1, 2, 3, 4, 5, 6]);
    }

    /// The palette as US's shader sees it (rendering-surface.md §5.18's table: silicate, iron, water).
    #[test]
    fn the_palette_is_us_linear_one() {
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 2e-4);
        let [high, mid, low] = palette([0.76078, 0.66275, 0.57647]);
        assert!(close(mid, [0.5395, 0.3968, 0.2918]) && close(high, [0.6897, 0.5726, 0.4749]) && close(low, [0.3979, 0.2525, 0.1608]), "{high:?} {mid:?} {low:?}");
        let [high, mid, low] = palette([0.86667, 0.89804, 0.91373]);
        assert!(close(mid, [0.7231, 0.7835, 0.8149]) && close(high, [0.8229, 0.8637, 0.8843]) && close(low, [0.6155, 0.6940, 0.7358]));
    }

    /// The shipped colour table holds every material a thrown rock, iron or ice body is made of (the ids are the core's).
    #[test]
    fn every_thrown_material_has_a_colour() {
        let colors = material_colors().unwrap();
        assert_eq!(colors.len(), 13);
        for mix in [se_core::usim::RockMix::Rock, se_core::usim::RockMix::Iron, se_core::usim::RockMix::Ice] {
            let b = se_core::usim::rock(10_000.0, mix, true, Some(280.0)).unwrap();
            assert!(!b.material_buckets.is_empty());
            for bucket in &b.material_buckets {
                assert!(colors.iter().any(|c| c.0 == bucket.material_id), "{mix:?}: material {} has no colour", bucket.material_id);
            }
        }
        // Silicate's, as stored.
        let silicate = colors.iter().find(|c| c.0 == -215752588).unwrap();
        assert!((silicate.1[0] - 0.76078).abs() < 1e-5);
    }

    /// A rock's look is the core's own height maps: the two shipped maps' layers, `mix · use`, offsets / 360, flips. A
    /// map the game does not ship (a catalog body's, Unity's grey) gets a mix of 0; no maps at all is a smooth body.
    #[test]
    fn the_look_is_the_bodys_own_maps() {
        let mut rock = se_core::usim::rock(10_000.0, se_core::usim::RockMix::Rock, true, Some(280.0)).unwrap();
        se_core::usim::create::initialize_appearance(&mut rock, &mut se_core::usim::CreationRandom::new(11));
        let m = rock.height_maps.unwrap();
        let (HeightMap::Planet(a), HeightMap::Planet(b)) = (m.maps[0], m.maps[1]) else { panic!("{m:?}") };
        let l = look(Some(&m));
        assert_eq!(l.layers, [u32::from(a) - 1, u32::from(b) - 1]);
        assert_eq!(l.mix, [m.mix[0], if m.use_maps[1] { m.mix[1] } else { 0.0 }]);
        assert_eq!(l.offsets, [m.offset_degrees[0] / 360.0, m.offset_degrees[1] / 360.0]);
        assert_eq!(l.flips, m.flips.map(|f| if f { 1.0 } else { 0.0 }));
        let earth = HeightMaps { maps: [HeightMap::Named("Textures/Planets/earth_height"), HeightMap::Blank], ..HeightMaps::default() };
        assert_eq!(look(Some(&earth)).mix, [0.0, 0.0]);
        assert_eq!(look(None), Look::default());
        assert_eq!([1, 16, 17].map(|n| height_map_layer(HeightMap::Planet(n))), [Some(0), Some(15), None]);
    }

    /// The contrast is stable for a body and spread as u³ (mean 1/4).
    #[test]
    fn the_contrast_is_stable_and_spread() {
        let id = |index: i32| BodyId { index, version: 1 };
        assert_eq!(contrast(id(3)), contrast(id(3)));
        let all: Vec<f32> = (0..4000).map(|i| contrast(id(i))).collect();
        assert!(all.iter().all(|c| (0.0..1.0).contains(c)));
        let mean = all.iter().map(|&c| f64::from(c)).sum::<f64>() / 4000.0;
        assert!((mean - 0.25).abs() < 0.02, "{mean}");
    }

    /// The made tangents are those US's other levels carry (N16's, the poles aside).
    #[test]
    fn made_tangents_match_us_levels() {
        let m = load_usim_mesh(USIM_MESHES.iter().find(|f| f.name == SPHERES[3]).unwrap()).unwrap();
        let (n, t) = (m.normals.as_ref().unwrap(), m.tangents.as_ref().unwrap());
        let made = quad_sphere_tangents(n);
        let mut checked = 0;
        for i in (0..n.len()).filter(|&i| n[i][1].abs() < 0.99) {
            let d = (0..4).map(|k| (made[i][k] - t[i][k]).abs()).fold(0.0f32, f32::max);
            assert!(d < 2e-3, "vertex {i}: {:?} against {:?}", made[i], t[i]);
            checked += 1;
        }
        assert!(checked > 1500);
    }

    fn body(kind: Kind, radius_m: f64, mass_kg: f64, z: f64) -> ThrownBody {
        ThrownBody {
            pos: UPos::from_meters(DVec3::new(0.0, 0.0, z)),
            radius_m,
            mass_kg,
            orient: DQuat::IDENTITY,
            shape: DVec3::ONE,
            shape_frame: DQuat::IDENTITY,
            temperature_k: 280.0,
            kind,
            collision: ObjectRef::Body(3),
            id: BodyId { index: 9, version: 1 },
            centre: UPos::ZERO,
            density_kg_m3: 3000.0,
            radiated_power_w: 0.0,
            energy: 0.0,
            start_energy: 0.0,
            inverse_start_energy: 0.0,
            black_hole: false,
            outer_material: Some(-215752588),
            height_maps: None,
            planet: None,
            as_body: false,
        }
    }

    /// A small far rock is a 4 px lumpy sphere of the coarsest level; a big near one its true size, round and fine.
    #[test]
    fn a_record_follows_us_size_rules() {
        let view = View { cam: UPos::ZERO, inverse_height: (22.5f64.to_radians()).tan() / 1080.0 };
        let colors = [(-215752588, [0.76078, 0.66275, 0.57647])];
        let (far, lvl, _) = record(&body(Kind::Thrown, 5_000.0, 1.8e16, -1.0e9), view, 1.0, 2, &colors);
        assert_eq!(lvl, 0);
        assert!(((far.scale as f64) - 4.0 * view.inverse_height * 1.0e9).abs() < 1.0);
        assert_eq!((far.mid[3], far.maps[2]), (1.0, 2));
        assert!((far.mid[0] - 0.5395).abs() < 2e-4);
        // US's px = H / (HFoV d) R = 782 here: N64.
        let (near, lvl, _) = record(&body(Kind::Thrown, 1.5e6, 3.0e22, -5.0e6), view, 1.0, 0, &colors);
        assert_eq!(lvl, 5);
        assert_eq!((near.scale, near.mid[3]), (1.5e6, 0.0));
        assert_eq!(near.position, [0.0, 0.0, -5.0e6]);
    }

    fn world(bodies: Vec<ThrownBody>) -> World {
        let mut w = World::new();
        w.insert_resource(ThrownBodies(bodies));
        w.init_resource::<ThrownStars>();
        w.init_resource::<RockFrame>();
        w.init_resource::<FlyCamera>();
        w.init_resource::<ScaledSpace>();
        w.init_resource::<AmbientLighting>();
        let image = Handle::<Image>::default();
        w.insert_resource(RockAssets {
            vertices: Arc::default(),
            indices: Arc::default(),
            meshes: [MeshRange::default(); LEVELS],
            heights: image.clone(),
            normals: image,
            colors: Arc::new(vec![(-215752588, [0.76078, 0.66275, 0.57647])]),
        });
        w
    }

    /// With no thrown body nothing is written (so nothing is extracted or drawn); fragments, stars and black holes are not
    /// rocks (a black hole's lens is `lens.rs`); the frame that loses the last rock empties it once.
    #[test]
    fn no_thrown_body_writes_nothing() {
        let mut w = world(vec![body(Kind::SolidFragment, 1.0e3, 1.0e13, -1.0e7), body(Kind::GasFragment, 1.0e3, 1.0e13, -1.0e7)]);
        let changed = |w: &mut World| {
            let tick = w.change_tick();
            w.increment_change_tick();
            w.run_system_once(build_frame).unwrap();
            w.get_resource_change_ticks::<RockFrame>().unwrap().is_changed(tick, w.change_tick())
        };
        assert!(!changed(&mut w));
        let hole = ThrownBody { black_hole: true, ..body(Kind::Thrown, 1.0e3, 1.0e13, -1.0e7) };
        let star = body(Kind::Thrown, 7.0e8, 2.0e30, -1.0e10);
        w.resource_mut::<ThrownBodies>().0 = vec![hole, body(Kind::Thrown, 5.0e3, 1.8e16, -1.0e7), star];
        w.resource_mut::<ThrownStars>().0 = vec![
            ThrownStar { index: 0, kind: StarKind::BlackHole, luminosity_w: 0.0 },
            ThrownStar { index: 2, kind: StarKind::Star, luminosity_w: 3.8e26 },
        ];
        assert!(changed(&mut w));
        assert_eq!(w.resource::<RockFrame>().instances.len(), 1);
        assert_eq!(w.resource::<RockFrame>().draws.iter().map(|d| d[1]).sum::<u32>(), 1);
        // Only the star left: nothing for this pass.
        w.resource_mut::<ThrownBodies>().0.drain(..2);
        w.resource_mut::<ThrownStars>().0 = vec![ThrownStar { index: 0, kind: StarKind::Star, luminosity_w: 3.8e26 }];
        assert!(changed(&mut w));
        assert!(w.resource::<RockFrame>().is_empty());
        w.resource_mut::<ThrownStars>().0.clear();
        w.resource_mut::<ThrownBodies>().0 = vec![body(Kind::Thrown, 5.0e3, 1.8e16, -1.0e7)];
        assert!(changed(&mut w));
        w.resource_mut::<ThrownBodies>().0.clear();
        assert!(changed(&mut w));
        assert!(w.resource::<RockFrame>().is_empty());
        assert!(!changed(&mut w));
    }

    /// A thrown planet its `SystemBody` draws gets no rock; until then its rock is drawn (`thrown_planets.rs`).
    #[test]
    fn a_thrown_planet_drawn_as_a_body_is_no_rock() {
        let rock = body(Kind::Thrown, 5.0e3, 1.8e16, -1.0e7);
        let mut w = world(vec![rock, ThrownBody { planet: Some(ObjectRef::Body(77)), as_body: true, ..rock }, ThrownBody { planet: Some(ObjectRef::Body(78)), ..rock }]);
        w.run_system_once(build_frame).unwrap();
        assert_eq!(w.resource::<RockFrame>().instances.len(), 2, "the plain rock and the planet not drawn as a body");
    }

    /// More bodies than the pool: the biggest on screen are kept, the draws are in bounds and by level.
    #[test]
    fn the_pool_keeps_the_biggest() {
        let recs: Vec<(RockInstance, usize, f64)> =
            (0..300).map(|i| (RockInstance { scale: i as f32, ..Default::default() }, (i * 7) % LEVELS, i as f64)).collect();
        let (instances, draws, over) = arrange(recs, 256);
        assert!(over);
        assert_eq!(instances.len(), 256);
        assert!(instances.iter().all(|r| r.scale >= 44.0));
        assert_eq!(draws.iter().map(|d| d[1]).sum::<u32>(), 256);
        let mut at = 0;
        for d in draws.iter().filter(|d| d[1] > 0) {
            assert_eq!(d[0], at);
            at += d[1];
        }
    }
}
