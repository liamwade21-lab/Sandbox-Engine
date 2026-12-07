//! Fragments as Universe Sandbox draws them (port guide §9.2 rows 1 and 2; the decompile's
//! `docs/systems/rendering-fragments.md`, "RF"): solid fragments are US's lit stone meshes (`Stone_5`..`Stone_2`,
//! `stones_color`, `stones_normal_smoothness`) glowing by temperature through the blackbody ramp, gas fragments are
//! `cross.obj` puffs that fade with their energy, sorted back to front. The shaders are `assets/shaders/usim/`
//! (`particle.wesl` the record and vertex maths, `fragments.wesl` the solids, `gas.wesl` the gas, `blackbody.wesl` the
//! glow); the render world's half is `fragments/gpu.rs`.
//!
//! This half runs in the main world after the camera has moved: it turns this frame's [`ThrownBodies`] fragments into
//! US's 112-byte instance records ([`InstanceData`], as `StandardParticleRenderer.FillBuffer` fills them, RF §3.1),
//! ordered by draw (the four stones, then the gas), in one [`FragmentFrame`] the render world copies. With no fragment
//! it writes nothing (so nothing is extracted, written to the GPU or drawn), but the one frame that empties it.
//!
//! Ours, not US's (each in `tune.rs` or said here): the light is the collision's target's `BodyLighting` (US's main
//! light), the ambient SE's `AmbientLighting` (US's SH ambient), the solids' glow at the hit ground's brightness with its
//! knee (US's ramp colour, `tune::GLOW_KNEE_K`; US's own brightness clipped to one flat cream above about 2,000 K: P8d),
//! the gas drawn at `1 / tune::GAS_DIVISOR` resolution, the gas
//! sort's fix `tune::SORT_GAS`, the pool's size `tune::FRAGMENT_POOL`, and each fragment's birth look drawn from its id
//! ([`birth_look`]; US draws it from `UnityEngine.Random`).
//!
//! The thrown bodies' drawing (`draw.rs`) shares this module's mesh conversion, view scale, collision lights and id hash.
//!
//! Frames: US's meshes are in Unity's left-handed object space; they are converted ONCE, when loaded ([`convert_mesh`]:
//! z negated with the normals' and tangents' z, the tangents' w negated, every triangle reversed), so in this engine's
//! right-handed render space they show as in US, counter-clockwise outside, and the ported shaders run unchanged. Places
//! are camera-relative (the floating origin) in f64, reduced to f32 here, with the far space's compression of the
//! collision's centre (`ThrownBody::centre`), as a planet's parts share their centre's factor: so the depth of a fragment
//! agrees with its planet's, the scatter's and the thrown bodies'.

pub(super) mod gpu;

use std::sync::Arc;

use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::extract_resource::ExtractResource;
use bytemuck::{Pod, Zeroable};
use se_core::catalog::ObjectRef;
use se_core::usim::BodyId;

use super::assets::{UsmMesh, USIM_MESHES, USIM_TEXTURES, load_usim_mesh, load_usim_texture};
use super::bridge::{ThrownBodies, ThrownBody};
use super::tune;
use super::worlds::Kind;
use crate::camera::{FlyCamera, MainCamera};
use crate::system::{AmbientLighting, BodyLighting, SystemBody};
use crate::terrain::SelfEmission;
use crate::universe::ScaledSpace;

pub(super) use gpu::build as build_render;

/// The stone meshes in US's bucket order: a fragment's `Seed` 0..3 picks `Stone_5`, `Stone_4`, `Stone_3`, `Stone_2`
/// (`Seed % 5` over five meshes, `Stone_1` never reached: RF §5.3).
pub const STONES: [&str; 4] = ["Stone_5", "Stone_4", "Stone_3", "Stone_2"];
/// The gas puff's mesh.
const GAS_MESH: &str = "cross.obj";
/// The draws: one per stone mesh, then the gas.
pub(super) const DRAWS: usize = 5;
const GAS_DRAW: usize = 4;

// US's own numbers (RF §5.2, §5.9, §6; the SpaceGoggles view, port guide §9.4).
/// `VisualParticleScaleMultiplier`: Exaggerated, 4 (a fragment is never under 4 px across).
const PARTICLE_SCALE_MULTIPLIER: f64 = 4.0;
/// `StandardParticleRenderer.MinimumSize`.
const MINIMUM_SIZE: f32 = 1.0;
/// `FillBuffer`'s `1f + 0.4f` on a gas particle's `PixelScale`.
const GAS_PIXEL_FACTOR: f32 = 1.4;
/// The gas visibility test (`Update` :467): `MinimumParticleOpacity`, `OpacityCoeff`, the cut.
const MINIMUM_PARTICLE_OPACITY: f64 = 0.2;
const OPACITY_COEFF: f64 = 0.1;
const OPACITY_CULL: f64 = 0.0038;
/// `dataA.w`'s `clamp01(80000 / SurfaceGravity / Radius)`, with the scene's gravity (`Simulation.savedGravity`).
const SPHERE_FACTOR: f64 = 80000.0;
const GRAVITY: f64 = 6.6740831E-11;
/// `HeatJob.STEFAN_BOLTZMANN`, for a temperature forced by `throw fragtemp` only (otherwise the world's own
/// `RadiatedPower` is used, as US does).
const STEFAN_BOLTZMANN: f64 = 5.6704E-08;
/// `VisualTemperature`'s clamp (`HeatComponent.cs:208-211`).
const MAX_RENDER_TEMPERATURE: f64 = 1.416784E+32;

/// US's `StandardParticleRenderer.InstanceData` (RF §3.1): 112 bytes, byte for byte (`usim/particle.wesl`
/// `InstanceData`; a test reads both files).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct InstanceData {
    /// Camera-relative render-space place.
    pub position: [f32; 3],
    /// The unit quaternion (x, y, z, w).
    pub rotation: [f32; 4],
    /// Uniform: max(radius, MinimumSize * PixelScale), render units.
    pub scale: [f32; 3],
    /// `GeometryColor`, linear.
    pub color: [f32; 4],
    /// Clear: no fragment has a custom blackbody colour.
    pub custom_blackbody_color: [f32; 4],
    /// clamp(CustomRadiativeFlux / 1000, 0, 65536).
    pub custom_blackbody_intensity: f32,
    /// x temperature (K), y 0.75, z optical depth (t/m²), w clamp01(80000 / g / R).
    pub data_a: [f32; 4],
    /// x `DoubleData.y`, y coverage², z lifetime used, w the batch's fade.
    pub data_b: [f32; 4],
    /// 1, read by no shader.
    pub soft_particle_fade: f32,
}

/// One vertex of the meshes as the shaders take them: position, normal, tangent (w the bitangent's sign), uv.
pub(super) type Vertex = [f32; 12];

/// A mesh's place in the shared buffers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct MeshRange {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
}

/// US's files the fragments use, loaded once at start (their buffers are made in the render world on the first frame
/// with a fragment).
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct FragmentAssets {
    pub vertices: Arc<Vec<Vertex>>,
    pub indices: Arc<Vec<u32>>,
    /// Per draw (the stones in [`STONES`]' order, then the gas puff).
    pub meshes: [MeshRange; DRAWS],
    pub diffuse: Handle<Image>,
    pub normal: Handle<Image>,
    pub ramp: Handle<Image>,
    pub noise: Handle<Image>,
    pub glow: Handle<Image>,
}

/// This frame's fragments, as the render world copies them.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct FragmentFrame {
    /// The records, by draw: the stones' in [`STONES`]' order, then the gas back to front.
    pub instances: Arc<Vec<InstanceData>>,
    /// Per record, which of `lights` lights it.
    pub light_index: Arc<Vec<u32>>,
    /// Per draw, its first record and how many.
    pub draws: [[u32; 2]; DRAWS],
    /// Per collision (in order of first appearance this frame): towards its target's sun (w 1 when lit), the sun's
    /// colour times its intensity, and its sun's surface temperature and radiance ([`Collisions`]).
    pub lights: [[Vec4; 3]; tune::MAX_COLLISIONS],
    pub ambient: f32,
    /// SE's self-emission setting (`terrain::SelfEmission`: the ground's glow takes it too).
    pub self_emission: f32,
}

impl FragmentFrame {
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }
}

/// `throw fragtemp K|off`: every fragment's drawn temperature forced (for comparing the glow with US's pictures at a
/// chosen temperature).
#[derive(Resource, Default)]
pub(super) struct FragTemperature(pub Option<f32>);

/// The fragments' look given at birth, drawn from its id with a documented hash so it stays for its life and test runs
/// repeat (US draws it from `UnityEngine.Random`, RF §5.5, §3.2): which stone mesh (US's `Seed`, 0..3), the base colour
/// (`ColorHelper.RandomBodyColor`: HSL(U(0, 0.14), U(0, 0.4), 0.35), linear) and `DoubleData.y` (U(-0.05, 0.05), the gas
/// noise's offset).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BirthLook {
    pub mesh: usize,
    pub rgb: [f32; 3],
    pub double_y: f32,
}

/// Each look takes its own 16 bits of [`id_hash`].
pub fn birth_look(id: BodyId) -> BirthLook {
    let z = id_hash(id);
    let unit = |shift: u32| ((z >> shift) & 0xFFFF) as f32 / 65536.0;
    let (h, s) = (unit(16) * 0.14, unit(32) * 0.4);
    BirthLook { mesh: (z & 3) as usize, rgb: hsl_to_rgb(h, s, 0.35), double_y: unit(48) * 0.1 - 0.05 }
}

/// SplitMix64's finaliser (Steele, Lea and Flood 2014) on a body's id, index and version: well spread for neighbouring
/// ids. What the drawing draws from an id where US draws from an unseeded generator, so a body keeps its look for life
/// and test runs repeat.
pub fn id_hash(id: BodyId) -> u64 {
    let mut z = ((id.version as u32 as u64) << 32 | id.index as u32 as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// HSL to RGB, as US's `ColorHSL` does (the standard conversion, RF §5.5).
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0)]
}

/// The view's numbers a record needs.
#[derive(Clone, Copy, Debug)]
struct ViewScale {
    /// US's `HFoV / Screen.height * mult`: a fragment's `PixelScale` is this times its render-space distance.
    pixel_per_distance: f64,
}

/// US's `ScaledInverseScreenHeight`, `HFoV / Screen.height` with `HFoV = tan(fov / 2)` (`Camera6DOF.cs:737-743`): times a
/// render-space distance, the size there of one pixel of US's pixel rules (RF §5.2; `TransformToRenderSpaceSystem`).
pub(super) fn inverse_screen_height(windows: &Query<&Window>, projections: &Query<&Projection, With<MainCamera>>) -> f64 {
    let h = windows.iter().next().map_or(900.0, |w| w.physical_height().max(1) as f64);
    let fov = projections.iter().next().map_or(1.0, |p| match p {
        Projection::Perspective(p) => p.fov as f64,
        _ => 1.0,
    });
    (fov * 0.5).tan() / h
}

/// The collisions met in a frame's [`ThrownBodies`], in order of first appearance (at most four): each one's light
/// (towards its target's sun, w 1 when lit, and the sun's colour times its intensity: US's main light, ours the target's
/// `BodyLighting`; then x the sun's surface temperature and y its surface radiance in the light's units, `luma(E) / ω`
/// times URP's diffuse share 0.96 for a sun of solid angle π ω: a glow at the ground's brightness, `knee_glow`, stands
/// to a fragment's sunlit side as the ground's glow, `planet.wesl`, to the sunlit ground) and its far-space factor
/// (`ScaledSpace` at its centre, `ThrownBody::centre`: a collision is scaled into the far space as a whole, as a planet's
/// parts share their centre's factor).
pub(super) struct Collisions {
    targets: Vec<ObjectRef>,
    factors: [f64; tune::MAX_COLLISIONS],
    pub lights: [[Vec4; 3]; tune::MAX_COLLISIONS],
}

impl Default for Collisions {
    fn default() -> Self {
        Collisions { targets: Vec::new(), factors: [1.0; tune::MAX_COLLISIONS], lights: [[Vec4::Y, Vec4::ZERO, Vec4::ZERO]; tune::MAX_COLLISIONS] }
    }
}

/// URP's diffuse share of a non-metal (`SRP/Particles`: albedo × 0.96).
const URP_DIFFUSE: f32 = 0.96;

impl Collisions {
    /// The slot of `b`'s collision and its far-space factor; `None` past the fourth collision.
    pub fn slot(&mut self, b: &ThrownBody, cam: &FlyCamera, space: &ScaledSpace, lit: &Query<(&SystemBody, &BodyLighting)>) -> Option<(u32, f64)> {
        if let Some(s) = self.targets.iter().position(|c| *c == b.collision) {
            return Some((s as u32, self.factors[s]));
        }
        let s = self.targets.len();
        if s >= tune::MAX_COLLISIONS {
            return None;
        }
        if let Some((sb, l)) = lit.iter().find(|(sb, _)| sb.obj == b.collision) {
            let on = if l.sun_intensity > 0.0 { 1.0 } else { 0.0 };
            let e = l.sun_color * l.sun_intensity;
            // The sun's solid angle over π (`terrain.rs`'s `thermal2`, the ground's same scale).
            let omega = (l.star_radius_m / l.star_pos.delta_m(sb.pos).length().max(1.0)).powi(2).max(1e-30);
            let radiance = e.dot(Vec3::new(0.2126, 0.7152, 0.0722)) * URP_DIFFUSE / omega as f32;
            self.lights[s] = [l.sun_dir.extend(on), e.extend(0.0), Vec4::new(l.star_teff, radiance, 0.0, 0.0)];
        }
        self.factors[s] = space.factor(b.centre.delta_m(cam.pos).length());
        self.targets.push(b.collision);
        Some((s as u32, self.factors[s]))
    }
}

/// One fragment, ready to place in the frame.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    record: InstanceData,
    draw: usize,
    light: u32,
    /// Render-space distance from the camera.
    distance: f64,
    /// How big it is on screen (true radius over distance): the pool keeps the biggest.
    size: f64,
}

/// A fragment's record (`FillBuffer`, RF §3.1), or `None` for a gas puff US's visibility test drops (RF §5.9).
fn candidate(b: &ThrownBody, cam: se_core::upos::UPos, k: f64, view: ViewScale, light: u32, forced: Option<f32>) -> Option<Candidate> {
    let gas = b.kind == Kind::GasFragment;
    if gas && !gas_visible(b.density_kg_m3, b.radius_m) {
        return None;
    }
    let look = birth_look(b.id);
    let delta = b.pos.delta_m(cam) * k;
    let distance = delta.length();
    // `TransformedRadius` (= `ScaleSize` for a particle) and `PixelScale` (x 1.4 for gas), in render units.
    let radius = (b.radius_m * k) as f32;
    let mut pixel_scale = (view.pixel_per_distance * distance) as f32;
    if gas {
        pixel_scale *= GAS_PIXEL_FACTOR;
    }
    let scale = radius.max(MINIMUM_SIZE * pixel_scale);
    let coverage = (radius / radius.max(MINIMUM_SIZE * pixel_scale)).clamp(0.0, 1.0);
    let temperature = forced.map_or(b.temperature_k as f64, f64::from).clamp(0.0, MAX_RENDER_TEMPERATURE);
    // `CustomRadiativeFlux` = RadiatedPower / max(1, 4πR²) (`HeatComponent.cs:782-786`).
    let area = 4.0 * std::f64::consts::PI * b.radius_m * b.radius_m;
    let power = if forced.is_some() { STEFAN_BOLTZMANN * temperature.powi(4) * area } else { b.radiated_power_w };
    let intensity = ((power / area.max(1.0) / 1000.0) as f32).clamp(0.0, 65536.0);
    let gravity = GRAVITY * b.mass_kg / (b.radius_m * b.radius_m);
    let life = (1.0 - (b.energy * b.inverse_start_energy).clamp(0.0, 1.0)) as f32;
    let q = b.orient.as_quat().normalize();
    let record = InstanceData {
        position: delta.as_vec3().to_array(),
        rotation: q.to_array(),
        scale: [scale; 3],
        color: [look.rgb[0], look.rgb[1], look.rgb[2], 1.0],
        custom_blackbody_color: [0.0; 4],
        custom_blackbody_intensity: intensity,
        data_a: [
            temperature as f32,
            0.75,
            (b.density_kg_m3 * 0.0010000000474974513) as f32 * 2.0 * b.radius_m as f32,
            (SPHERE_FACTOR / gravity / b.radius_m).clamp(0.0, 1.0) as f32,
        ],
        data_b: [look.double_y, coverage * coverage, if b.start_energy > 0.0 { life } else { 0.0 }, 1.0],
        soft_particle_fade: 1.0,
    };
    let draw = if gas { GAS_DRAW } else { look.mesh };
    Some(Candidate { record, draw, light, distance, size: b.radius_m * k / distance.max(f64::MIN_POSITIVE) })
}

/// US's gas visibility (`Update` :467): `max(clamp01(1 - 0.1^(ρ/1000 · 2R)), MinimumParticleOpacity) >= 0.0038`.
fn gas_visible(density: f64, radius: f64) -> bool {
    (1.0 - OPACITY_COEFF.powf(density / 1000.0 * 2.0 * radius)).clamp(0.0, 1.0).max(MINIMUM_PARTICLE_OPACITY) >= OPACITY_CULL
}

/// The frame's records from the candidates: at most `cap` of them (the biggest on screen kept; `true` when some were
/// left out), grouped by draw, the gas back to front when `sort_gas`, else in the order given (US's).
fn arrange(mut cands: Vec<Candidate>, cap: usize, sort_gas: bool) -> (Vec<InstanceData>, Vec<u32>, [[u32; 2]; DRAWS], bool) {
    let over = cands.len() > cap;
    if over {
        cands.sort_by(|a, b| b.size.total_cmp(&a.size));
        cands.truncate(cap);
    }
    let mut by_draw: [Vec<Candidate>; DRAWS] = Default::default();
    for c in cands {
        by_draw[c.draw].push(c);
    }
    if sort_gas {
        // Farthest first (US's `PositionComparer`), stable so equal distances keep their order.
        by_draw[GAS_DRAW].sort_by(|a, b| b.distance.total_cmp(&a.distance));
    }
    let (mut records, mut lights, mut draws) = (Vec::new(), Vec::new(), [[0u32; 2]; DRAWS]);
    for (d, group) in by_draw.iter().enumerate() {
        draws[d] = [records.len() as u32, group.len() as u32];
        records.extend(group.iter().map(|c| c.record));
        lights.extend(group.iter().map(|c| c.light));
    }
    (records, lights, draws, over)
}

/// Builds this frame's [`FragmentFrame`] from [`ThrownBodies`]; writes nothing while there is no fragment (only the
/// frame that empties it).
#[allow(clippy::too_many_arguments)]
pub(super) fn build_frame(
    bodies: Res<ThrownBodies>,
    mut frame: ResMut<FragmentFrame>,
    cam: Res<FlyCamera>,
    space: Res<ScaledSpace>,
    forced: Res<FragTemperature>,
    ambient: Res<AmbientLighting>,
    emission: Res<SelfEmission>,
    windows: Query<&Window>,
    projections: Query<&Projection, With<MainCamera>>,
    lit: Query<(&SystemBody, &BodyLighting)>,
    mut warned: Local<bool>,
) {
    if !bodies.0.iter().any(|b| b.kind != Kind::Thrown) {
        if !frame.is_empty() {
            *frame = FragmentFrame::default();
            *warned = false;
        }
        return;
    }
    // US's `HFoV / Screen.height * mult` (`VirtualSpace.cs:410`).
    let view = ViewScale { pixel_per_distance: inverse_screen_height(&windows, &projections) * PARTICLE_SCALE_MULTIPLIER };
    let mut collisions = Collisions::default();
    let mut cands = Vec::new();
    for b in bodies.0.iter().filter(|b| b.kind != Kind::Thrown) {
        let Some((slot, k)) = collisions.slot(b, &cam, &space, &lit) else { continue };
        cands.extend(candidate(b, cam.pos, k, view, slot, forced.0));
    }
    let lights = collisions.lights;
    let n = cands.len();
    let (instances, light_index, draws, over) = arrange(cands, tune::FRAGMENT_POOL, tune::SORT_GAS);
    if over && !*warned {
        warn!("throw: {n} fragments to draw, more than the pool's {}: the largest on screen are drawn", tune::FRAGMENT_POOL);
        *warned = true;
    }
    *frame = FragmentFrame { instances: Arc::new(instances), light_index: Arc::new(light_index), draws, lights, ambient: ambient.0, self_emission: emission.scale() };
}

/// US's mesh in this engine's right-handed space: z negated (positions, normals, tangents), the tangents' w negated (the
/// bitangent's sign flips with the axis: AL §2.2), every triangle reversed so its outside is counter-clockwise. A mesh
/// without tangents (the gas puff: no normal map) gets +x.
pub(super) fn convert_mesh(m: &UsmMesh) -> (Vec<Vertex>, Vec<u32>) {
    let vertices = (0..m.positions.len())
        .map(|i| {
            let [px, py, pz] = m.positions[i];
            let [nx, ny, nz] = m.normals.as_ref().map_or([0.0, 1.0, 0.0], |n| n[i]);
            let [tx, ty, tz, tw] = m.tangents.as_ref().map_or([-1.0, 0.0, 0.0, -1.0], |t| t[i]);
            let [u, v] = m.uv0.as_ref().map_or([0.0, 0.0], |uv| uv[i]);
            [px, py, -pz, nx, ny, -nz, tx, ty, -tz, -tw, u, v]
        })
        .collect();
    let indices = m.indices.chunks_exact(3).flat_map(|t| [t[0], t[2], t[1]]).collect();
    (vertices, indices)
}

impl FragmentAssets {
    /// Loads the meshes and textures from `assets/usim` (an `Err` names what is missing or damaged).
    fn load(images: &mut Assets<Image>) -> Result<FragmentAssets, String> {
        let mesh = |name: &str| {
            let f = USIM_MESHES.iter().find(|m| m.name == name).ok_or_else(|| format!("{name}: not in the asset list"))?;
            load_usim_mesh(f)
        };
        let (mut vertices, mut indices, mut meshes) = (Vec::new(), Vec::new(), [MeshRange::default(); DRAWS]);
        for (d, name) in STONES.iter().chain([&GAS_MESH]).enumerate() {
            let (v, i) = convert_mesh(&mesh(name)?);
            meshes[d] = MeshRange { first_index: indices.len() as u32, index_count: i.len() as u32, base_vertex: vertices.len() as i32 };
            vertices.extend(v);
            indices.extend(i);
        }
        let mut texture = |name: &str| -> Result<Handle<Image>, String> {
            let t = USIM_TEXTURES.iter().find(|t| t.name == name).ok_or_else(|| format!("{name}: not in the asset list"))?;
            Ok(images.add(load_usim_texture(t)?))
        };
        Ok(FragmentAssets {
            vertices: Arc::new(vertices),
            indices: Arc::new(indices),
            meshes,
            diffuse: texture("stones_color")?,
            normal: texture("stones_normal_smoothness")?,
            ramp: texture("LDR_Blackbody_Temperature_Ramp")?,
            noise: texture("gas_particle_noise")?,
            glow: texture("glow_04")?,
        })
    }
}

/// Loads US's files for the fragments at start; without them fragments are not drawn (one warning).
pub(super) fn load_assets(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    match FragmentAssets::load(&mut images) {
        Ok(a) => commands.insert_resource(a),
        Err(e) => warn!("throw: Universe Sandbox's fragment files did not load ({e}): fragments are not drawn"),
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::math::{DQuat, DVec3};
    use se_core::upos::UPos;

    use super::*;
    use crate::shader_text::{assert_same_bytes, shader, source};

    /// The instance record is the shader's, byte for byte, and US's 112 bytes.
    #[test]
    fn the_instance_record_is_the_shaders() {
        let renamed = [
            ("rotation", "rotation_x"),
            ("scale", "scale_x"),
            ("color", "color_rg"),
            ("custom_blackbody_color", "custom_blackbody_color_rg"),
            ("data_a", "data_a_x"),
            ("data_b", "data_b_x"),
        ];
        let size = assert_same_bytes(&source("throw/fragments.rs"), "InstanceData", &shader("usim/particle.wesl"), "InstanceData", &renamed);
        assert_eq!(size, 112);
        assert_eq!(size, std::mem::size_of::<InstanceData>());
    }

    /// A fragment keeps its look (the same id gives the same look) and the looks are spread: every mesh about a quarter
    /// of the time, the hue, saturation and noise offset over their whole ranges, the colours dull browns and greys.
    #[test]
    fn the_birth_look_is_stable_and_spread() {
        let id = |index: i32, version: i32| BodyId { index, version };
        assert_eq!(birth_look(id(7, 1)), birth_look(id(7, 1)));
        assert_ne!(birth_look(id(7, 1)), birth_look(id(7, 2)));
        let n = 4000;
        let looks: Vec<BirthLook> = (0..n).map(|i| birth_look(id(i, 1))).collect();
        for m in 0..4 {
            let share = looks.iter().filter(|l| l.mesh == m).count() as f64 / n as f64;
            assert!((share - 0.25).abs() < 0.03, "mesh {m}: {share}");
        }
        let (lo, hi) = looks.iter().fold((f32::MAX, f32::MIN), |(lo, hi), l| (lo.min(l.double_y), hi.max(l.double_y)));
        assert!(lo >= -0.05 && lo < -0.049 && hi < 0.05 && hi > 0.049, "{lo} {hi}");
        for l in &looks {
            let [r, g, b] = l.rgb;
            // Lightness 0.35, saturation under 0.4, hue from red to orange: r >= g >= b, all within 0.35 ± 0.14.
            assert!(r >= g && g >= b && r <= 0.35 * 1.4 + 1e-6 && b >= 0.35 * 0.6 - 1e-6, "{:?}", l.rgb);
        }
        // Neighbouring ids differ in colour.
        assert!(looks.windows(2).filter(|w| w[0].rgb == w[1].rgb).count() < 5);
        assert_eq!(hsl_to_rgb(0.0, 0.0, 0.35), [0.35, 0.35, 0.35]);
    }

    fn cand(draw: usize, distance: f64, size: f64, tag: f32) -> Candidate {
        let record = InstanceData { soft_particle_fade: tag, ..Default::default() };
        Candidate { record, draw, light: draw as u32, distance, size }
    }

    /// The gas is drawn back to front, farthest first, only when the fix is on; the stones by mesh, in their order.
    #[test]
    fn the_gas_is_sorted_back_to_front() {
        let cands = vec![cand(GAS_DRAW, 10.0, 1.0, 1.0), cand(1, 5.0, 1.0, 2.0), cand(GAS_DRAW, 30.0, 1.0, 3.0), cand(GAS_DRAW, 20.0, 1.0, 4.0), cand(0, 7.0, 1.0, 5.0)];
        let tags = |r: &[InstanceData]| r.iter().map(|i| i.soft_particle_fade).collect::<Vec<_>>();
        let (records, lights, draws, over) = arrange(cands.clone(), 100, true);
        assert!(!over);
        assert_eq!(tags(&records), [5.0, 2.0, 3.0, 4.0, 1.0]);
        assert_eq!(lights, [0, 1, 4, 4, 4]);
        assert_eq!(draws, [[0, 1], [1, 1], [2, 0], [2, 0], [2, 3]]);
        let (records, ..) = arrange(cands, 100, false);
        assert_eq!(tags(&records), [5.0, 2.0, 1.0, 3.0, 4.0]);
    }

    /// More fragments than the pool: the biggest on screen are kept, the draws stay in bounds, nothing panics.
    #[test]
    fn the_pool_keeps_the_biggest() {
        let cands: Vec<Candidate> = (0..1000).map(|i| cand(i % DRAWS, 1.0, i as f64, i as f32)).collect();
        let (records, lights, draws, over) = arrange(cands, 100, true);
        assert!(over);
        assert_eq!((records.len(), lights.len()), (100, 100));
        assert!(records.iter().all(|r| r.soft_particle_fade >= 900.0));
        assert_eq!(draws.iter().map(|d| d[1]).sum::<u32>(), 100);
        assert!(draws.iter().all(|d| (d[0] + d[1]) as usize <= records.len()));
        assert_eq!(arrange(Vec::new(), 100, true).0.len(), 0);
    }

    /// US's meshes converted to right-handed space: z negated, tangent w negated, and every triangle of the stones faces
    /// outward counter-clockwise (so Cull Back keeps the outside).
    #[test]
    fn the_stones_face_outward_once_converted() {
        for name in STONES {
            let m = load_usim_mesh(USIM_MESHES.iter().find(|f| f.name == name).unwrap()).unwrap();
            let (v, i) = convert_mesh(&m);
            assert_eq!(v[0][2], -m.positions[0][2]);
            assert_eq!(v[0][9], -m.tangents.as_ref().unwrap()[0][3]);
            let p = |k: u32| Vec3::new(v[k as usize][0], v[k as usize][1], v[k as usize][2]);
            let centre = v.iter().fold(Vec3::ZERO, |s, x| s + Vec3::new(x[0], x[1], x[2])) / v.len() as f32;
            let outward = i.chunks_exact(3).filter(|t| (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).dot((p(t[0]) + p(t[1]) + p(t[2])) / 3.0 - centre) > 0.0).count();
            assert_eq!(outward, i.len() / 3, "{name}");
        }
    }

    fn body(kind: Kind) -> ThrownBody {
        ThrownBody {
            pos: UPos::from_meters(DVec3::new(0.0, 0.0, -1.0e7)),
            radius_m: 5.0e4,
            mass_kg: 1.0e18,
            orient: DQuat::IDENTITY,
            shape: DVec3::ONE,
            shape_frame: DQuat::IDENTITY,
            temperature_k: 3000.0,
            kind,
            collision: ObjectRef::Body(3),
            id: BodyId { index: 5, version: 1 },
            centre: UPos::ZERO,
            density_kg_m3: 3000.0,
            radiated_power_w: 0.0,
            energy: 1800.0,
            start_energy: 3600.0,
            inverse_start_energy: 1.0 / 3600.0,
            black_hole: false,
            outer_material: None,
            height_maps: None,
            planet: None,
            as_body: false,
        }
    }

    fn world(bodies: Vec<ThrownBody>) -> World {
        let mut w = World::new();
        w.insert_resource(ThrownBodies(bodies));
        w.init_resource::<FragmentFrame>();
        w.init_resource::<FlyCamera>();
        w.init_resource::<ScaledSpace>();
        w.init_resource::<FragTemperature>();
        w.init_resource::<AmbientLighting>();
        w.init_resource::<SelfEmission>();
        w
    }

    /// With no fragment nothing is written (so nothing is extracted or drawn); fragments are written; the frame that
    /// loses them empties it once, and the next writes nothing again.
    #[test]
    fn no_fragment_writes_nothing() {
        let mut w = world(vec![body(Kind::Thrown)]);
        let changed = |w: &mut World| {
            let tick = w.change_tick();
            w.increment_change_tick();
            w.run_system_once(build_frame).unwrap();
            w.get_resource_change_ticks::<FragmentFrame>().unwrap().is_changed(tick, w.change_tick())
        };
        assert!(!changed(&mut w));
        w.resource_mut::<ThrownBodies>().0 = vec![body(Kind::SolidFragment), body(Kind::GasFragment)];
        assert!(changed(&mut w));
        let f = w.resource::<FragmentFrame>().clone();
        assert_eq!(f.instances.len(), 2);
        assert_eq!(f.draws[GAS_DRAW], [1, 1]);
        // The record's fields as `FillBuffer` writes them (radius 50 km, 3000 kg/m³, half its energy).
        let r = f.instances[0];
        assert_eq!(r.position, [0.0, 0.0, -1.0e7]);
        assert_eq!(r.data_a[2], (3000.0f64 * 0.0010000000474974513) as f32 * 2.0 * 5.0e4);
        assert_eq!(r.data_a[3], 1.0);
        assert_eq!(r.data_b[2], 0.5);
        assert_eq!(r.custom_blackbody_intensity, 0.0);
        w.resource_mut::<ThrownBodies>().0.clear();
        assert!(changed(&mut w));
        assert!(w.resource::<FragmentFrame>().is_empty());
        assert!(!changed(&mut w));
    }

    /// A forced temperature gives US's σT⁴/1000 (RF §8's worked example: 3000 K gives 4593.0).
    #[test]
    fn a_forced_temperature_glows_as_us() {
        let b = body(Kind::SolidFragment);
        let c = candidate(&b, UPos::ZERO, 1.0, ViewScale { pixel_per_distance: 0.0 }, 0, Some(3000.0)).unwrap();
        assert!((c.record.custom_blackbody_intensity - 4593.0).abs() < 0.1, "{}", c.record.custom_blackbody_intensity);
        assert_eq!(c.record.data_a[0], 3000.0);
        // RF §8 A: PixelScale 1534.1 m at 1000 km on 1080 lines; the true radius 50 km wins.
        let view = ViewScale { pixel_per_distance: (22.5f64.to_radians()).tan() / 1080.0 * PARTICLE_SCALE_MULTIPLIER };
        let near = ThrownBody { pos: UPos::from_meters(DVec3::new(0.0, 0.0, -1.0e6)), ..b };
        let c = candidate(&near, UPos::ZERO, 1.0, view, 0, None).unwrap();
        assert_eq!(c.record.scale, [5.0e4; 3]);
        // A tiny fragment far away: drawn 4 px across (its scale is PixelScale, a radius of 2 px), coverage under 1.
        let far = ThrownBody { radius_m: 1.0, ..near };
        let c = candidate(&far, UPos::ZERO, 1.0, view, 0, None).unwrap();
        assert!((c.record.scale[0] as f64 - 1534.1).abs() < 0.1, "{}", c.record.scale[0]);
        assert!(c.record.data_b[1] < 1e-6);
    }
}
