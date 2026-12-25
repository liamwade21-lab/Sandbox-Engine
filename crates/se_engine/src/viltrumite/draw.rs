//! Drawing him (spec F13): `HeroMaterial`, his bone palette, his light (worked out by `light.rs`, which the sandbox, the
//! skater and the Sidewinder use too).
//!
//! - **Palette.** One `ShaderBuffer` (`HeroFrameGpu`) written in place each frame; the meshes' transform is
//!   the identity and the palette is camera-relative, worked out from his `UPos` after the camera has moved,
//!   so he never goes through the scaled space. His own attributes (`ATTR_HERO_JOINTS`, `ATTR_HERO_WEIGHTS`):
//!   Bevy's joint attributes would switch its pipeline to its own skinning.
//! - **Light.** One path: the ground's (`ground_light.wesl` `point_light_at`), run once a frame by a compute
//!   pass (`hero_light.wesl`; per vertex it would read 30 textures 165,706 times), its result read by his
//!   draws. Near a body with a fresh light record the frame holds that body's own light record and atmosphere, as the
//!   scatter's do. Otherwise (a body's record goes stale when it isn't resolved, its tables end at their top,
//!   and its own shine isn't in its record) the CPU fills the same record: the stars with their shadows and
//!   atmospheres on the way, no tables, and the further lights with his own normals.
//! - **Shadow.** The game has no shadow maps. A second entity per draw, the same meshes in a Multiply material, its
//!   vertices projected along the star onto the plane of the ground under him (`hero.wesl` `vertex_shadow`). To darken each
//!   pixel once however many triangles cover it, each fragment writes the depth of its own pixel's ray on that plane, the same
//!   bits for all of them, and the depth test is Greater, so the first one wins.
//! - **Off costs nothing.** All of this is made on first enable and then hidden, never respawned; the compute
//!   pipeline is queued then too, and no system does anything while the mod is off.
//! - **Loading.** The real meshes queue their pipelines (Bevy builds one the first time something would draw
//!   with it) under a palette of zeros, which puts every vertex at the camera, so no pixel is drawn until
//!   `pipeline_watch` says all of his are built: he appears whole, and the row stops reading Loading.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::core_pipeline::core_3d::main_opaque_pass_3d;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::math::{Affine3A, DVec3, Mat3A, Vec3A};
use bevy::mesh::{Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology, VertexAttributeValues, VertexFormat};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::ExtractedView;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::shader::ShaderRef;
use se_core::catalog::ObjectRef;
use se_core::hero_asset::{HeroDraw, HeroModel};
use se_core::upos::UPos;

use crate::camera::{FlyCamera, MainCamera};
use crate::mods::{HeroAssets, ModControl};
use crate::ship::BodyInfo;
use crate::terrain::Terrain;
use crate::volumetric_clouds::CloudShadowAssets;

use super::frames::{Frame, Ground};
use super::ground::{self, Footing, Soles};
use super::light::{LightParams, LightPass, LightProbe, LightTables, MainView, light_record, light_tables};
use super::solid::Solids;
use super::tune;
use super::{Hero, LightPath, mod_dds, smooth};

pub const ATTR_HERO_JOINTS: MeshVertexAttribute = MeshVertexAttribute::new("HeroJoints", 0x5E56_1001, VertexFormat::Uint8x4);
pub const ATTR_HERO_WEIGHTS: MeshVertexAttribute = MeshVertexAttribute::new("HeroWeights", 0x5E56_1002, VertexFormat::Unorm8x4);

/// One of his draws. Never changed after it is made: everything per-frame is in `frame`.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
#[bind_group_data(HeroMaterialKey)]
pub struct HeroMaterial {
    #[storage(0, read_only)]
    pub frame: Handle<ShaderBuffer>,
    #[storage(1, read_only)]
    pub light: Handle<ShaderBuffer>,
    #[texture(2)]
    #[sampler(3)]
    pub diffuse: Handle<Image>,
    #[texture(4)]
    #[sampler(5)]
    pub normal: Handle<Image>,
    #[texture(6)]
    #[sampler(7)]
    pub spec: Handle<Image>,
    pub cutout: bool,
    /// His shadow's second draw of the mesh.
    pub shadow: bool,
}

/// Cutouts take the entry point with the discard, in the alpha-mask phase; the opaque keep the early depth test; the shadow
/// has its own entry points.
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub struct HeroMaterialKey {
    cutout: bool,
    shadow: bool,
}

impl From<&HeroMaterial> for HeroMaterialKey {
    fn from(m: &HeroMaterial) -> Self {
        Self { cutout: m.cutout, shadow: m.shadow }
    }
}

impl Material for HeroMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/hero.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "shaders/hero.wesl".into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        if self.shadow {
            AlphaMode::Multiply
        } else if self.cutout {
            AlphaMode::Mask(0.5)
        } else {
            AlphaMode::Opaque
        }
    }
    /// The sort key of the transparent phase: the shadow goes after the sea (1e10), which writes depth: drawn first, the plane just
    /// above the water would keep the sea out of his whole silhouette, its waves and glint with it.
    fn depth_bias(&self) -> f32 {
        if self.shadow { 2.0e10 } else { 0.0 }
    }
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let vertex_layout = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            Mesh::ATTRIBUTE_TANGENT.at_shader_location(3),
            ATTR_HERO_JOINTS.at_shader_location(4),
            ATTR_HERO_WEIGHTS.at_shader_location(5),
        ])?;
        descriptor.vertex.buffers = vec![vertex_layout];
        let (cutout, shadow) = (key.bind_group_data.cutout, key.bind_group_data.shadow);
        descriptor.vertex.entry_point = Some(if shadow { "vertex_shadow" } else { "vertex" }.into());
        if let Some(f) = descriptor.fragment.as_mut() {
            f.entry_point = Some(if shadow { "fragment_shadow" } else if cutout { "fragment_cutout" } else { "fragment" }.into());
        }
        if cutout || shadow {
            // The hair is thin cards, seen from both sides; projected onto a plane either side of a triangle can face up.
            descriptor.primitive.cull_mode = None;
        }
        if shadow {
            if let Some(d) = descriptor.depth_stencil.as_mut() {
                // Strictly nearer than what's there: the plane's depth is the same bits for every triangle of a pixel, so the
                // first one wins and the others don't darken it again.
                d.depth_compare = Some(CompareFunction::Greater);
                d.depth_write_enabled = Some(true);
            }
        }
        Ok(())
    }
}

/// What his first enable made, kept until quit.
#[derive(Resource)]
pub struct HeroDraws {
    entities: Vec<Entity>,
    /// His shadow's draws, and whether they're showing.
    shadows: Vec<Entity>,
    shadow_on: bool,
    /// The normal of its plane last frame, in the frame of that body.
    shadow_normal: Option<(ObjectRef, DVec3)>,
    frame_buffer: Handle<ShaderBuffer>,
    /// His frame's record (kept, so nothing is allocated a frame) with the street lamps' timer and task: the same probe the
    /// sandbox lights its props by, filled at his chest.
    probe: LightProbe,
    /// His pipelines are built: the palette is real from here on.
    ready: bool,
    /// Frames still to wait after they are built (each material's bind group a frame behind at worst).
    settle: u32,
    started: std::time::Instant,
    /// Which light he had last frame, for the log.
    was_near: Option<bool>,
    /// His body as capsules round his bones, as drawn this frame, which the craters leave alone.
    parts: super::impact::BodyParts,
}

impl HeroDraws {
    /// His body as capsules, as drawn this frame (`fx.rs` copies them into the craters' records).
    pub(super) fn parts(&self) -> &super::impact::BodyParts {
        &self.parts
    }

    /// His pipelines are built: he shows.
    pub(super) fn ready(&self) -> bool {
        self.ready
    }

    /// His frame's records (`HeroFrame`), written in place each frame: the broken ground reads his light's direction and up from it.
    pub(super) fn frame_buffer(&self) -> Handle<ShaderBuffer> {
        self.frame_buffer.clone()
    }

    /// Towards the star his light comes from.
    pub(super) fn sun_dir(&self) -> Vec3 {
        self.probe.frame.light.sun_dir.truncate().normalize_or(Vec3::Y)
    }

    /// The street lamps' light on him now (for the log).
    pub(super) fn town(&self) -> [f32; 3] {
        self.probe.frame.town.truncate().to_array()
    }
}

/// What the compute pass needs from the main world (made on first enable; off, `on` is false).
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct HeroLightInput {
    pub on: bool,
    frame: Handle<ShaderBuffer>,
    light: Handle<ShaderBuffer>,
    /// The near body's inscatter, transmittance and irradiance tables.
    tables: Option<LightTables>,
}

impl HeroLightInput {
    /// The near body's atmosphere tables for the light pass, when they change.
    fn take_tables(&mut self, near_body: Option<&Terrain>) {
        let tables = light_tables(near_body);
        if self.tables != tables {
            self.tables = tables;
        }
    }
}

/// The compute pass's pipeline, queued on first enable.
#[derive(Resource, Default)]
struct HeroLightPass(LightPass);

pub fn build(app: &mut App) {
    app.add_plugins(MaterialPlugin::<HeroMaterial>::default()).add_plugins(ExtractResourcePlugin::<HeroLightInput>::default());
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .init_resource::<HeroLightPass>()
        .add_systems(Render, prepare_light_pass.in_set(RenderSystems::PrepareBindGroups).run_if(resource_exists::<HeroLightInput>))
        .add_systems(Core3d, light_pass.in_set(Core3dSystems::Prepass).before(main_opaque_pass_3d));
}

/// One draw as a mesh of its own vertices.
fn draw_mesh(model: &HeroModel, d: &HeroDraw) -> Mesh {
    let vs = &model.vertices[d.first_vertex as usize..(d.first_vertex + d.vertex_count) as usize];
    let idx = model.indices[d.first_index as usize..(d.first_index + d.index_count) as usize].to_vec();
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vs.iter().map(|v| v.position).collect::<Vec<_>>())
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vs.iter().map(|v| v.normal).collect::<Vec<_>>())
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vs.iter().map(|v| v.uv).collect::<Vec<_>>())
        .with_inserted_attribute(Mesh::ATTRIBUTE_TANGENT, vs.iter().map(|v| v.tangent).collect::<Vec<_>>())
        .with_inserted_attribute(ATTR_HERO_JOINTS, VertexAttributeValues::Uint8x4(vs.iter().map(|v| v.joints).collect()))
        .with_inserted_attribute(ATTR_HERO_WEIGHTS, VertexAttributeValues::Unorm8x4(vs.iter().map(|v| v.weights).collect()))
        .with_inserted_indices(Indices::U32(idx))
}

/// A texture of `tex/`, once; a missing or bad one is a neutral colour, never a failure (the first enable's
/// checks have already looked inside every file).
fn texture(id: &str, name: &str, srgb: bool, neutral: [u8; 4], images: &mut Assets<Image>, cache: &mut HashMap<(String, bool), Handle<Image>>) -> Handle<Image> {
    if let Some(h) = cache.get(&(name.to_string(), srgb)) {
        return h.clone();
    }
    let read = || mod_dds(id, &format!("tex/{name}.dds"), srgb);
    let image = (!name.is_empty()).then(read).unwrap_or_else(|| Err("no texture".to_string())).unwrap_or_else(|e| {
        if !name.is_empty() {
            warn!("viltrumite: texture {name}: {e}");
        }
        let mut i = crate::ship_assets::image_with_mips(neutral.to_vec(), 1, 1, if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm });
        i.asset_usage = RenderAssetUsages::RENDER_WORLD;
        i
    });
    let h = images.add(image);
    cache.insert((name.to_string(), srgb), h.clone());
    h
}

/// First enable: his meshes, textures, materials, buffers and entities. Hidden, never respawned, afterwards.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_hero(
    mut commands: Commands,
    control: Res<ModControl>,
    mut assets: ResMut<HeroAssets>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<HeroMaterial>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut hero: ResMut<Hero>,
) {
    let started = std::time::Instant::now();
    let id = control.active.clone().unwrap_or_default();
    let probe = LightProbe::new();
    let frame_buffer = buffers.add(ShaderBuffer::new(probe.frame_bytes(), RenderAssetUsages::default()));
    let light = buffers.add(ShaderBuffer::new(LightProbe::light_bytes(), RenderAssetUsages::RENDER_WORLD));
    let mut cache = HashMap::new();
    let model = &assets.model;
    hero.soles = Soles::of(model);
    if hero.soles.is_none() {
        warn!("viltrumite: no foot bones in the model: his feet go by the clips alone");
    }
    let mut shadows = Vec::new();
    let entities = model
        .draws
        .iter()
        .map(|d| {
            let material = HeroMaterial {
                frame: frame_buffer.clone(),
                light: light.clone(),
                diffuse: texture(&id, &d.diffuse, true, [160, 160, 160, 255], &mut images, &mut cache),
                normal: texture(&id, &d.normal, false, [128, 128, 255, 255], &mut images, &mut cache),
                spec: texture(&id, &d.spec, false, [0, 0, 0, 255], &mut images, &mut cache),
                cutout: d.cutout(),
                shadow: false,
            };
            let mesh = meshes.add(draw_mesh(model, d));
            // The shadow leaves out the cutouts (over half his triangles are hair, cut by a texture this draw doesn't read).
            if !d.cutout() {
                shadows.push(
                    commands
                        .spawn((
                            Name::new(format!("Hero shadow {}", d.name)),
                            Mesh3d(mesh.clone()),
                            MeshMaterial3d(materials.add(HeroMaterial { shadow: true, ..material.clone() })),
                            Transform::IDENTITY,
                            Visibility::Visible,
                            NoFrustumCulling,
                            RenderLayers::layer(crate::ship::warp::SHIP_LAYER),
                        ))
                        .id(),
                );
            }
            commands
                .spawn((
                    Name::new(format!("Hero {}", d.name)),
                    Mesh3d(mesh),
                    MeshMaterial3d(materials.add(material)),
                    Transform::IDENTITY,
                    Visibility::Visible,
                    NoFrustumCulling,
                    RenderLayers::layer(crate::ship::warp::SHIP_LAYER),
                ))
                .id()
        })
        .collect();
    // The meshes are on their way to the GPU: the main world keeps only the skeleton and the clips.
    assets.model.vertices = Vec::new();
    assets.model.indices = Vec::new();
    info!("viltrumite: meshes and {} textures made in {} ms", cache.len(), started.elapsed().as_millis());
    super::fx::spawn(&mut commands, &mut buffers, light.clone());
    super::aero::spawn(&mut commands, &mut buffers, light.clone());
    commands.insert_resource(HeroLightInput { on: true, frame: frame_buffer.clone(), light, tables: None });
    commands.insert_resource(HeroDraws { entities, shadows, shadow_on: true, shadow_normal: None, frame_buffer, probe, ready: false, settle: 4, started, was_near: None, parts: default() });
}

/// He shows while the mod is on. Runs only after the first enable.
pub(super) fn sync_visibility(control: Res<ModControl>, mut draws: ResMut<HeroDraws>, mut vis: Query<&mut Visibility>, mut input: ResMut<HeroLightInput>) {
    if !control.is_changed() && !draws.is_added() {
        return;
    }
    let want = if control.hero { Visibility::Visible } else { Visibility::Hidden };
    for &e in &draws.entities {
        if let Ok(mut v) = vis.get_mut(e) {
            if *v != want {
                *v = want;
            }
        }
    }
    if !control.hero && draws.shadow_on {
        draws.shadow_on = false;
        for &e in &draws.shadows {
            if let Ok(mut v) = vis.get_mut(e) {
                *v = Visibility::Hidden;
            }
        }
    }
    if input.on != control.hero {
        input.on = control.hero;
    }
}

/// The body he's attached to, as the frames see it, and his place in its frame.
fn attached_body<'a>(hero: &Hero, p: &'a LightParams) -> Option<(BodyInfo<'a>, DVec3)> {
    let Frame::Attached { obj, local_pos, .. } = hero.frame else { return None };
    let (_, b, t) = p.bodies.iter().find(|(_, b, _)| b.obj == obj)?;
    Some((BodyInfo { obj, pos: b.pos, orient: b.orient, radius: b.radius_m, shape: b.shape, gm: 0.0, terrain: t }, local_pos))
}

/// Where the star's ray through `p` meets the ground (body frame; `l` towards the star), and `None` where nothing is loaded or a star
/// that low never gets there. By steps of a share of what the height says is left, exact on flat ground, then bisection: over
/// uneven ground, or with the star low, one long step overshoots by many times the height.
fn ray_landing(ground: impl Fn(DVec3) -> Ground, p: DVec3, l: DVec3) -> Option<DVec3> {
    let over = |q: DVec3| {
        let g = ground(q);
        g.level.map(|_| q.length() - g.radial)
    };
    let sine = l.dot(p.normalize_or(DVec3::Y));
    let cos = sine.max(tune::SHADOW_RAY_MIN_COS);
    let (mut last, mut h) = (0.0, over(p)?);
    if h <= 0.0 {
        return Some(p);
    }
    if sine <= 0.0 {
        return None;
    }
    for _ in 0..tune::SHADOW_RAY_STEPS {
        let t = last + (h / cos * tune::SHADOW_RAY_SHARE).max(tune::SHADOW_RAY_MIN_STEP_M);
        let hq = over(p - l * t)?;
        if hq <= 0.0 {
            let (mut above, mut under) = (last, t);
            for _ in 0..tune::SHADOW_RAY_BISECT {
                let mid = 0.5 * (above + under);
                if over(p - l * mid)? <= 0.0 {
                    under = mid;
                } else {
                    above = mid;
                }
            }
            return Some(p - l * under);
        }
        (last, h) = (t, hq);
    }
    None
}

/// Where his shadow falls, in the body's frame: the ground the star's ray through his soles lands on and the one through his
/// head does, and the ground's normal along that. Their line is what the shadow's plane contains, so the shadow starts at his
/// boots and ends where the ground really is there, whatever it does between.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShadowFall {
    start: DVec3,
    end: DVec3,
    normal: DVec3,
    /// How strong (1 up to `SHADOW_FADE_M.0` over the ground, to 0).
    strength: f64,
}

/// `None`: no shadow, and nothing for the ground to hold still for: nothing to stand on, nothing loaded, or he's too high.
/// (On a building's roof the roof is the ground: `solids`, standing on `b`.)
fn shadow_fall(b: &BodyInfo, local: DVec3, sun: DVec3, solids: Option<&Solids>) -> Option<ShadowFall> {
    if ground::footing(b, local) == Footing::Nothing {
        return None;
    }
    fall_over(|p: DVec3| ground::with_roof(ground::support_height(b, p, None, 0.0), solids, p, 0.0), local, (b.orient.inverse() * sun).normalize_or(local.normalize_or(DVec3::Y)))
}

/// The same over any ground, `l` towards the star, both in the body's frame.
fn fall_over(ground: impl Fn(DVec3) -> Ground, local: DVec3, l: DVec3) -> Option<ShadowFall> {
    let up = local.normalize_or(DVec3::Y);
    let g = ground(local);
    g.level?;
    let height = local.length() - g.radial - tune::STAND_M;
    let (from, to) = tune::SHADOW_FADE_M;
    let strength = 1.0 - smooth(from, to, height);
    if strength <= 0.0 {
        return None;
    }
    let soles = local - up * tune::STAND_M;
    let head = soles + up * tune::SHADOW_TALL_M;
    // On the ground under the place, if the star's too low for its ray to get there.
    let on_ground = |p: DVec3| p.normalize_or(up) * ground(p).radial;
    let start = ray_landing(&ground, soles, l).unwrap_or_else(|| on_ground(soles));
    // (Far out at a low sun the star's light on the plane is next to nothing, and its reach is what the ground is held for.)
    let reach = smooth(tune::SHADOW_LOW_SUN.0, tune::SHADOW_LOW_SUN.1, l.dot(up)) * tune::SHADOW_REACH_M;
    let end = ray_landing(&ground, head, l).map_or(start, |e| start + (e - start).clamp_length_max(reach));
    let end = on_ground(end);
    let [p0, p1, p2] = ground::ground_triangle(&ground, (start + end) * 0.5, tune::SHADOW_SPAN_M)?;
    let n = (p1 - p0).cross(p2 - p0).normalize_or(up);
    let n = if n.dot(up) < 0.0 { -n } else { n };
    // That plane, turned to contain the line, by how long the line is.
    let along = end - start;
    let len = along.length();
    let flat = if len > 1e-3 { (n - along / len * n.dot(along) / len).normalize_or(n) } else { n };
    let normal = n.lerp(flat, smooth(tune::SHADOW_LINE_M.0, tune::SHADOW_LINE_M.1, len)).normalize_or(n);
    Some(ShadowFall { start, end, normal, strength })
}

/// The plane his shadow falls on, in the render frame (xyz its normal, w so `dot(n, x) + w` is the height over it), lifted a little.
fn shadow_plane(b: &BodyInfo, fall: &ShadowFall, normal: DVec3, cam: UPos) -> Vec4 {
    let n_world = b.orient * normal;
    let base = b.pos.offset_m(b.orient * fall.start).delta_m(cam);
    n_world.as_vec3().extend((-n_world.dot(base) - tune::SHADOW_LIFT_M) as f32)
}

/// Model space (Z up, +Y forward) to the port's (Y up, -Z forward); +X stays his right hand.
fn model_to_port() -> Mat3A {
    Mat3A::from_cols(Vec3A::X, Vec3A::new(0.0, 0.0, -1.0), Vec3A::Y)
}

/// The aftermath (F3: the mod off, craters kept): the broken ground and the crater bowls take his light record (`hero_debris.wesl`,
/// `hero_fx.wesl` `light_on`), so it's worked out at the crater (or dust) nearest the camera instead of him, and the light pass runs for it while
/// there's one. Frozen at the hand-back, a crater's rocks stayed in the afternoon's sun into the night. While he's on, `update_hero`
/// writes it; with the pools empty this turns the light pass off again (the last frame these systems run).
#[allow(clippy::too_many_arguments)]
pub(super) fn aftermath_light(
    control: Res<ModControl>,
    cam: Res<FlyCamera>,
    impacts: Res<super::impact::Impacts>,
    mut draws: ResMut<HeroDraws>,
    mut input: ResMut<HeroLightInput>,
    mut fx: ResMut<super::fx::FxDraws>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    p: LightParams,
) {
    if control.hero {
        return;
    }
    let spot = impacts.light_spot();
    if input.on != spot.is_some() {
        input.on = spot.is_some();
    }
    let Some(pos) = spot else { return };
    let draws = &mut *draws;
    let f = &mut *draws.probe.frame;
    let (_, near_body) = light_record(f, &p, pos, cam.pos, cam.rot * DVec3::Y, LightPath::Auto);
    input.take_tables(near_body);
    fx.records.sun = f.light.sun_dir.truncate().normalize_or(Vec3::Y).extend(0.0);
    crate::stars::write_in_place(&mut buffers, &draws.frame_buffer, &*f);
}

/// His frame for this GPU frame, after the camera has moved. Everything he shows is worked out here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_hero(
    mut control: ResMut<ModControl>,
    mut sandbox: ResMut<crate::sandbox::Sandbox>,
    time: Res<Time<Real>>,
    cam: Res<FlyCamera>,
    assets: Res<HeroAssets>,
    pipes: Res<crate::pipeline_watch::GroundPipelines>,
    mut hero: ResMut<Hero>,
    mut draws: ResMut<HeroDraws>,
    mut input: ResMut<HeroLightInput>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut proj: Query<&mut Projection, With<MainCamera>>,
    mut vis: Query<&mut Visibility>,
    mut soil: ResMut<crate::volumetric_clouds::HeroSoil>,
    solids: Res<Solids>,
    p: LightParams,
) {
    let dt = time.delta_secs().min(0.1);
    // His place in the universe (`hero::hero_move`, earlier this frame).
    let (pos, rot) = hero.world;
    let rel = pos.delta_m(cam.pos);
    // F7: `near_plane` is 30 m at 30 km height: pull it in so he isn't cut.
    let dist = rel.length();
    let near = (dist * tune::NEAR_SHARE).clamp(tune::NEAR_MIN_M, tune::NEAR_MAX_M) as f32;
    for mut pr in &mut proj {
        if let Projection::Perspective(q) = pr.as_mut() {
            if q.near > near {
                q.near = near;
            }
        }
    }
    // Loading: he stays degenerate until his pipelines are all built.
    if !draws.ready {
        let (built, building, _) = pipes.hero();
        if built >= HERO_PIPELINES && building == 0 {
            if draws.settle == 0 {
                draws.ready = true;
                control.loading = false;
                info!("viltrumite: ready, {built} pipelines, {:.1} s after the first enable", draws.started.elapsed().as_secs_f32());
            } else {
                draws.settle -= 1;
            }
        }
    } else if control.loading {
        control.loading = false;
    }
    let draws = &mut *draws;
    let f = &mut *draws.probe.frame;
    let body = attached_body(&hero, &p);
    // The buildings' roofs, where they stand on his body (step 9): his feet and his shadow take them as the ground.
    let solids = body.as_ref().and_then(|(b, _)| Some(&*solids).filter(|s| s.on(b.obj)));
    let up_there = body.as_ref().map(|(b, local)| b.orient * local.normalize_or(DVec3::Y));
    if draws.ready {
        let hero = &mut *hero;
        hero.sampler.advance(&assets.clips, dt);
        hero.sampler.sample(&assets.model, &assets.clips);
        let lift = ground::post_pose(hero, &assets.clips, body.as_ref(), solids, dt as f64, &mut sandbox);
        let lifted = rel + up_there.unwrap_or(DVec3::Y) * lift;
        // He floats when he hangs still, and the air shakes him past the barrier (`feel.rs`): only as he's drawn.
        let (off, sway) = hero.feel.body_off(hero.clock, if hero.state.on_foot() { 0.0 } else { hero.buffet });
        let (lifted, rot) = (lifted + rot * off, rot * sway);
        let place = Affine3A { matrix3: Mat3A::from_quat(rot.as_quat()) * model_to_port(), translation: lifted.as_vec3().into() };
        hero.sampler.write_palette(place, &mut f.joints);
        draws.parts.place(&hero.sampler, &assets.model, place);
    }
    // His chest: the light there, and the street lamps'.
    let (nearest, near_body) = draws.probe.fill_with(&p, pos, cam.pos, cam.rot * DVec3::Y, hero.light_path);
    let f = &mut *draws.probe.frame;
    if draws.was_near != Some(near_body.is_some()) {
        draws.was_near = Some(near_body.is_some());
        info!("viltrumite: his light is now {} ({:.0} m above the nearest radius)", if near_body.is_some() { "the near body's" } else { "the CPU's" }, nearest.map_or(0.0, |n| n.2));
    }
    let fall = body.as_ref().and_then(|(b, local)| Some((b, shadow_fall(b, *local, f.light.sun_dir.truncate().as_dvec3(), solids)?)));
    // The ground holds still where his feet and his shadow lie (`planet.wesl`), a line in the camera's frame, until the shadow has nearly
    // faded, and as that goes, so nothing changes at one height.
    let soil_now = match &fall {
        Some((b, fall)) if !hero.soil_off && ground::footing(b, fall.start) == Footing::Land => {
            let at = |p: DVec3| b.pos.offset_m(b.orient * p).delta_m(cam.pos).as_vec3();
            let hold = (fall.strength / tune::SOIL_HOLD_SHARE).min(1.0) as f32;
            crate::volumetric_clouds::HeroSoil { start: at(fall.start).extend(hold), end: at(fall.end).extend(0.0) }
        }
        _ => default(),
    };
    if *soil != soil_now {
        *soil = soil_now;
    }
    // His shadow: only while there's a plane to fall on; hidden, its 100,000 triangles aren't drawn. The plane's turn is eased, or at a
    // low sun its far end, grazing over bumps, flicks it as he walks; it still goes through where his soles' ray lands.
    let shadow = fall.filter(|_| !hero.shadow_off).map(|(b, fall)| {
        let eased = draws.shadow_normal.filter(|(obj, _)| *obj == b.obj).map_or(fall.normal, |(_, was)| was.lerp(fall.normal, 1.0 - (-(dt as f64) / tune::SHADOW_EASE_S).exp()).normalize_or(fall.normal));
        draws.shadow_normal = Some((b.obj, eased));
        (shadow_plane(b, &fall, eased, cam.pos), fall.strength as f32)
    });
    (f.shadow_plane, f.shadow) = shadow.map_or((Vec4::ZERO, Vec4::ZERO), |(plane, k)| (plane, Vec4::new(k, 0.0, 0.0, 0.0)));
    if draws.ready && draws.shadow_on != shadow.is_some() {
        draws.shadow_on = shadow.is_some();
        let want = if shadow.is_some() { Visibility::Visible } else { Visibility::Hidden };
        for &e in &draws.shadows {
            if let Ok(mut v) = vis.get_mut(e) {
                *v = want;
            }
        }
    }
    input.take_tables(near_body);
    // In place: the buffer and his materials' bind groups stay.
    crate::stars::write_in_place(&mut buffers, &draws.frame_buffer, &*f);
}

/// The pipelines he needs before he shows: opaque, cutout, the shadow, the light's compute.
const HERO_PIPELINES: u32 = 4;

#[allow(clippy::too_many_arguments)]
fn prepare_light_pass(
    input: Res<HeroLightInput>,
    mut pass: ResMut<HeroLightPass>,
    shadow: Option<Res<CloudShadowAssets>>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    images: Res<RenderAssets<GpuImage>>,
    fallback: Res<FallbackImage>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    assets: Res<AssetServer>,
) {
    pass.0.prepare(input.on, &input.frame, &input.light, None, input.tables.as_ref(), shadow.as_deref(), &buffers, &images, &fallback, &cache, &device, &assets);
}

fn light_pass(_view: ViewQuery<&ExtractedView, MainView>, pass: Res<HeroLightPass>, cache: Res<PipelineCache>, mut ctx: RenderContext) {
    pass.0.run(&cache, &mut ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: f64 = 1.0e6;

    /// x metres along the ground from the place under him, h over the radius.
    fn at(x: f64, h: f64) -> DVec3 {
        DVec3::new(x, R, 0.0).normalize() * (R + h)
    }

    fn over(height: impl Fn(f64) -> f64) -> impl Fn(DVec3) -> Ground {
        move |p: DVec3| Ground { radial: R + height((p / p.y).x * R), level: Some(9) }
    }

    /// The star at this height, on the -x side: the shadow falls towards +x.
    fn sun(deg: f64) -> DVec3 {
        let (s, c) = deg.to_radians().sin_cos();
        DVec3::new(-c, s, 0.0)
    }

    fn along(p: DVec3) -> f64 {
        (p / p.y).x * R
    }

    fn standing() -> DVec3 {
        at(0.0, tune::STAND_M)
    }

    #[test]
    fn on_flat_ground_it_starts_at_his_soles() {
        let f = fall_over(over(|_| 0.0), standing(), sun(30.0)).unwrap();
        assert!(along(f.start).abs() < 0.01, "{}", along(f.start));
        assert!((along(f.end) - tune::SHADOW_TALL_M / 30f64.to_radians().tan()).abs() < 0.1, "{}", along(f.end));
        assert!(f.normal.dot(DVec3::Y) > 0.9999, "{}", f.normal);
        assert_eq!(f.strength, 1.0);
    }

    /// The ground rising from 2 m out on the side away from the sun: the plane is through his soles and where the shadow's end really
    /// is. (From a triangle at the ray's landing alone it passed 0.25 m under his feet, and the shadow began 1.5 m from his boots.)
    #[test]
    fn on_uneven_ground_it_runs_from_his_boots_to_where_it_ends() {
        let tan = 10f64.to_radians().tan();
        let f = fall_over(over(move |x| (x - 2.0).max(0.0) * tan), standing(), sun(15.0)).unwrap();
        assert!(along(f.start).abs() < 0.01 && (f.start.length() - R).abs() < 0.01, "{}", f.start);
        // 1.9 - 0.268 x = 0.176 (x - 2)
        assert!((along(f.end) - 5.07).abs() < 0.1, "{}", along(f.end));
        assert!(f.normal.dot(f.end - f.start).abs() < 0.03, "the line is in the plane: {}", f.normal.dot(f.end - f.start));
        assert!(f.normal.dot(DVec3::Y) > 0.9, "{}", f.normal);
    }

    /// A slope steeper than the sun is high: one long step would land many times too far off.
    #[test]
    fn a_low_sun_on_a_slope_does_not_overshoot() {
        let tan = 10f64.to_radians().tan();
        let f = fall_over(over(move |x| x.max(0.0) * tan), standing(), sun(3.0)).unwrap();
        // 1.9 - 0.0524 x = 0.1763 x
        assert!((along(f.end) - 8.31).abs() < 0.2, "{}", along(f.end));
        assert!(along(f.start).abs() < 0.3, "{}", along(f.start));
    }

    #[test]
    fn a_star_under_the_horizon_leaves_his_feet_alone() {
        let f = fall_over(over(|_| 0.0), standing(), sun(-10.0)).unwrap();
        assert!(along(f.start).abs() < 0.01 && (f.end - f.start).length() < 0.01, "{f:?}");
        assert!(f.normal.dot(DVec3::Y) > 0.9999);
        // Just on the horizon, the same: nothing to jump when it crosses.
        let f = fall_over(over(|_| 0.0), standing(), sun(1.0)).unwrap();
        assert!((f.end - f.start).length() < 0.01, "{f:?}");
    }

    #[test]
    fn it_fades_as_he_climbs_and_needs_the_ground() {
        let f = fall_over(over(|_| 0.0), at(0.0, 100.0), sun(45.0)).unwrap();
        assert!(f.strength > 0.0 && f.strength < 1.0, "{f:?}");
        // Under him, down the ray: as far along as he's high.
        assert!((along(f.start) - (100.0 - tune::STAND_M)).abs() < 0.3, "{f:?}");
        assert!(fall_over(over(|_| 0.0), at(0.0, 300.0), sun(45.0)).is_none());
        assert!(fall_over(|p: DVec3| Ground { radial: p.length() - 1.0, level: None }, standing(), sun(45.0)).is_none());
    }
}
