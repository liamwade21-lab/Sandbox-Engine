//! The fragments' render-world half, after the scatter's pattern (`scatter/gpu.rs`): GPU objects made once (the instance
//! pool, its light indices, the indirect arguments and the frame's uniform at start; the meshes' buffers and the bind
//! group on the first frame with a fragment), written in place each frame with fragments, and two draws:
//! - the solids: one non-mesh item in Bevy's alpha-mask phase (US's queue 2450, AlphaTest) whose render command issues
//!   one indirect instanced draw per stone mesh, opaque, depth-tested and written in the main pass with the planet, the
//!   scatter and the thrown bodies (`usim/fragments.wesl`);
//! - the gas: two passes of its own after the main pass and the clouds, before the solids' upscale. One indirect instanced
//!   draw of `cross.obj` blended back to front into ONE pooled target at `1 / tune::GAS_DIVISOR` of the solids' size
//!   (cleared to nothing, so it holds the puffs' light premultiplied and their coverage), then that target laid over the
//!   solids' corner of the HDR scene (`LoadOp::Load`, blended One / OneMinusSrcAlpha: the same result as blending each
//!   puff over the scene in turn). No depth attachment: each puff reads the scene's depth for US's soft edge, which also
//!   hides it behind anything (`usim/gas.wesl`). The target and its bind group are made once and remade only when the
//!   view's size changes; the scene depth's view and bind group only when the depth texture is another one.
//!
//! Both are in the HDR scene before `se_bloom`, the exposure and the tone mapping (`Core3dSystems::PostProcess`), so the
//! glow blooms and is exposed as part of the scene. The pipelines are queued at start (the solids for 1 and 4 samples,
//! the gas for both depth kinds, the gas's composite), so the first impact waits for nothing. The solids are queued from
//! the frame just extracted (Bevy queues before it prepares), so a fragment is drawn in the frame it first exists. With
//! no fragment nothing is written or drawn.
//!
//! The thrown bodies' drawing (`draw/gpu.rs`) shares the view filter, the vertex layout, the HDR format and the helpers.

use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::core_3d::{AlphaMask3d, CORE_3D_DEPTH_FORMAT};
use bevy::core_pipeline::prepass::{OpaqueNoLightmap3dBatchSetKey, OpaqueNoLightmap3dBinKey};
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::ecs::query::ROQueryItem;
use bevy::ecs::system::SystemParamItem;
use bevy::ecs::system::lifetimeless::SRes;
use bevy::mesh::VertexBufferLayout;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::mesh::allocator::MeshSlabs;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::{
    AddRenderCommand, BinnedRenderPhaseType, DrawFunctionId, DrawFunctions, InputUniformIndex, PhaseItem, RenderCommand, RenderCommandResult,
    TrackedRenderPass, ViewBinnedRenderPhases,
};
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::sync_world::MainEntity;
use bevy::render::texture::GpuImage;
use bevy::render::view::{ExtractedView, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

use super::super::tune;
use super::{DRAWS, FragmentAssets, FragmentFrame, GAS_DRAW, InstanceData};
use crate::capture::CaptureView;
use crate::color_correction::ColorCorrection;

/// The view the fragments draw in: the main camera (as the scatter's).
pub(in crate::throw) type MainView = (With<ColorCorrection>, Without<CaptureView>);

/// The HDR main texture the passes draw into (and the gas's own target's format).
pub(in crate::throw) const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// The collisions' lights in the frame's record.
const COLLISIONS: usize = tune::MAX_COLLISIONS;

/// The frame's values (`usim/particle.wesl` `FrameGpu`; a test reads both files).
#[derive(Clone, Copy, Default, ShaderType)]
struct FrameGpu {
    clip_from_world: Mat4,
    /// xyz the camera in render space.
    camera: Vec4,
    /// The scene's view depth from the depth buffer: d = y / (raw + x) ([`depth_params`]).
    depth: Vec4,
    /// x the ambient light.
    ambient: Vec4,
    /// The hit ground's glow knee: `tune::GLOW_KNEE_K`, `GLOW_STEP`, `GLOW_MAX`.
    knee: Vec4,
    light_dir: [Vec4; COLLISIONS],
    light_color: [Vec4; COLLISIONS],
    /// x the sun's surface temperature, y its surface radiance times SE's self-emission setting.
    light_star: [Vec4; COLLISIONS],
}

/// A main-world entity whose id names the solids' phase item (bins are keyed by main entity).
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
struct SolidItem(Entity);

pub fn build(app: &mut App) {
    let item = app.world_mut().spawn_empty().id();
    app.insert_resource(SolidItem(item)).add_plugins((
        ExtractResourcePlugin::<SolidItem>::default(),
        ExtractResourcePlugin::<FragmentFrame>::default(),
        ExtractResourcePlugin::<FragmentAssets>::default(),
    ));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .init_resource::<SpecializedRenderPipelines<SolidPipeline>>()
        .init_resource::<GasTargets>()
        .add_render_command::<AlphaMask3d, DrawSolids>()
        .add_systems(RenderStartup, init_gpu)
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
        .add_systems(Render, queue.in_set(RenderSystems::Queue))
        // After the clouds (puffs are far above them), before the solids' upscale (they draw into its corner).
        .add_systems(
            Core3d,
            gas_pass
                .in_set(Core3dSystems::EarlyPostProcess)
                .after(crate::volumetric_clouds::CloudsPassSet)
                .before(crate::render_scale::SolidUpscaleSet)
                .run_if(gas_wanted),
        );
}

/// The solids' pipeline (specialised by the view's samples and format).
#[derive(Resource, Clone)]
struct SolidPipeline {
    layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
}

/// What an opaque pipeline of the main pass is specialised by: the view's samples and format.
#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub(in crate::throw) struct SolidKey {
    pub samples: u32,
    pub format: TextureFormat,
}

/// An opaque pipeline drawn in the main pass with the planet (the solids', the thrown bodies'): `vertex` and `fragment`
/// of `shader`, the meshes' vertex layout, opaque, depth tested and written (this engine's reversed depth:
/// GreaterEqual), back faces culled (US's meshes are counter-clockwise outside once converted).
pub(in crate::throw) fn opaque_pipeline(label: &'static str, layout: &BindGroupLayoutDescriptor, shader: &Handle<Shader>, key: SolidKey) -> RenderPipelineDescriptor {
    RenderPipelineDescriptor {
        label: Some(label.into()),
        layout: vec![layout.clone()],
        vertex: VertexState { shader: shader.clone(), entry_point: Some("vertex".into()), buffers: vec![vertex_layout()], ..default() },
        fragment: Some(FragmentState {
            shader: shader.clone(),
            entry_point: Some("fragment".into()),
            targets: vec![Some(ColorTargetState { format: key.format, blend: None, write_mask: ColorWrites::ALL })],
            ..default()
        }),
        primitive: PrimitiveState { cull_mode: Some(Face::Back), ..default() },
        depth_stencil: Some(DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: default(),
            bias: default(),
        }),
        multisample: MultisampleState { count: key.samples, mask: !0, alpha_to_coverage_enabled: false },
        ..default()
    }
}

/// Puts one non-mesh item (`main` names it) in each main view's alpha-mask phase when `wanted` (US's queue AlphaTest; as
/// the scatter's), with the pipeline `pipeline` gives for the view, else takes it out. `was` says whether it was put in
/// last frame (kept here): not wanted and not there, nothing is done. Gives the last pipeline queued.
#[allow(clippy::too_many_arguments)]
pub(in crate::throw) fn queue_alpha_mask(
    main: MainEntity,
    draw_function: DrawFunctionId,
    wanted: bool,
    was: &mut bool,
    phases: &mut ViewBinnedRenderPhases<AlphaMask3d>,
    views: &Query<(&ExtractedView, &Msaa), MainView>,
    mut pipeline: impl FnMut(SolidKey) -> CachedRenderPipelineId,
) -> Option<CachedRenderPipelineId> {
    if !wanted && !*was {
        return None;
    }
    *was = wanted;
    let mut queued = None;
    for (view, msaa) in views {
        let Some(phase) = phases.get_mut(&view.retained_view_entity) else { continue };
        phase.remove(main);
        if !wanted {
            continue;
        }
        let id = pipeline(SolidKey { samples: msaa.samples(), format: view.target_format });
        queued = Some(id);
        phase.add(
            OpaqueNoLightmap3dBatchSetKey { pipeline: id, draw_function, material_bind_group_index: None, slabs: MeshSlabs::default() },
            OpaqueNoLightmap3dBinKey { asset_id: AssetId::<Mesh>::default().untyped() },
            (Entity::PLACEHOLDER, main),
            InputUniformIndex::default(),
            BinnedRenderPhaseType::NonMesh,
        );
    }
    queued
}

/// The vertex layout of `fragments::Vertex`: position, normal, tangent, uv.
pub(in crate::throw) fn vertex_layout() -> VertexBufferLayout {
    VertexBufferLayout::from_vertex_formats(
        VertexStepMode::Vertex,
        [VertexFormat::Float32x3, VertexFormat::Float32x3, VertexFormat::Float32x4, VertexFormat::Float32x2],
    )
}

impl SpecializedRenderPipeline for SolidPipeline {
    type Key = SolidKey;

    /// US's state for `SRP/Particles` (shader_solid_gas.md §4.6): opaque, depth tested and written, back faces culled.
    fn specialize(&self, key: SolidKey) -> RenderPipelineDescriptor {
        opaque_pipeline("throw_fragments_solid", &self.layout, &self.shader, key)
    }
}

#[derive(Resource)]
struct FragmentGpu {
    frame: Buffer,
    instances: Buffer,
    light_index: Buffer,
    args: Buffer,
    layout: BindGroupLayoutDescriptor,
    /// The gas pass's scene depth, [no MSAA, MSAA].
    depth_layouts: [BindGroupLayoutDescriptor; 2],
    gas: [CachedRenderPipelineId; 2],
    /// The gas's target laid over the scene.
    composite_layout: BindGroupLayoutDescriptor,
    composite: CachedRenderPipelineId,
    clamp: Sampler,
    repeat: Sampler,
    /// The meshes' vertex and index buffers.
    meshes: Option<(Buffer, Buffer)>,
    group: Option<BindGroup>,
    /// This frame's solids' pipeline.
    solid: Option<CachedRenderPipelineId>,
    /// The solids' item is in the phase (since last frame's queue).
    queued: bool,
    active: bool,
    /// This frame's records per draw.
    counts: [u32; DRAWS],
}

pub(in crate::throw) fn buffer(device: &RenderDevice, label: &'static str, size: u64, usage: BufferUsages) -> Buffer {
    device.create_buffer(&BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false })
}

/// A trilinear sampler with one address mode on every axis.
pub(in crate::throw) fn trilinear(device: &RenderDevice, label: &'static str, address_mode: AddressMode) -> Sampler {
    device.create_sampler(&SamplerDescriptor {
        label: Some(label),
        address_mode_u: address_mode,
        address_mode_v: address_mode,
        address_mode_w: address_mode,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..default()
    })
}

/// A view's render-space-to-clip matrix and its camera (`ExtractedView`'s, or worked out from its two matrices).
pub(in crate::throw) fn view_frame(view: &ExtractedView) -> (Mat4, Vec4) {
    let clip_from_world = view.clip_from_world.unwrap_or_else(|| view.clip_from_view * view.world_from_view.to_matrix().inverse());
    (clip_from_world, view.world_from_view.translation().extend(1.0))
}

fn init_gpu(
    mut commands: Commands,
    device: Res<RenderDevice>,
    assets: Res<AssetServer>,
    cache: Res<PipelineCache>,
    fullscreen: Res<FullscreenShader>,
    mut specialized: ResMut<SpecializedRenderPipelines<SolidPipeline>>,
) {
    let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
    let filt = || texture_2d(TextureSampleType::Float { filterable: true });
    let layout = BindGroupLayoutDescriptor::new(
        "throw_fragments",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                uniform_buffer::<FrameGpu>(false),
                storage_buffer_read_only_sized(false, std::num::NonZero::new(size_of::<InstanceData>() as u64)),
                storage_buffer_read_only_sized(false, std::num::NonZero::new(4)),
                filt(),
                filt(),
                filt(),
                filt(),
                filt(),
                sampler(SamplerBindingType::Filtering),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let depth_layouts = [false, true].map(|msaa| {
        BindGroupLayoutDescriptor::new(
            "throw_gas_depth",
            &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, if msaa { texture_depth_2d_multisampled() } else { texture_depth_2d() }),
        )
    });
    let solid = SolidPipeline { layout: layout.clone(), shader: assets.load("shaders/usim/fragments.wesl") };
    // Built at start (as the scatter's): no MSAA and 4x, the HDR target.
    for samples in [1, 4] {
        specialized.specialize(&cache, &solid, SolidKey { samples, format: HDR_FORMAT });
    }
    let gas_shader: Handle<Shader> = assets.load("shaders/usim/gas.wesl");
    // US's state for `SRP/Transparent Particles` (§5.6): Blend SrcAlpha OneMinusSrcAlpha (alpha One OneMinusSrcAlpha),
    // no depth write, no culling. Into a target cleared to nothing that leaves the puffs' light premultiplied and their
    // coverage, which the composite lays over the scene with One OneMinusSrcAlpha: blending is associative, so that is
    // the scene each puff was blended over in turn.
    let color = BlendComponent { src_factor: BlendFactor::SrcAlpha, dst_factor: BlendFactor::OneMinusSrcAlpha, operation: BlendOperation::Add };
    let alpha = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::OneMinusSrcAlpha, operation: BlendOperation::Add };
    let composite_layout = BindGroupLayoutDescriptor::new(
        "throw_gas_composite",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            ((1, texture_2d(TextureSampleType::Float { filterable: true })), (2, sampler(SamplerBindingType::Filtering))),
        ),
    );
    let composite = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("throw_gas_composite".into()),
        layout: vec![layout.clone(), composite_layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: gas_shader.clone(),
            shader_defs: vec!["NO_MSAA".into()],
            entry_point: Some("composite".into()),
            targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend: Some(BlendState { color: alpha, alpha }), write_mask: ColorWrites::ALL })],
            ..default()
        }),
        ..default()
    });
    let gas = [0, 1].map(|m| {
        let defs = vec![["NO_MSAA", "MSAA"][m].into()];
        cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("throw_fragments_gas".into()),
            layout: vec![layout.clone(), depth_layouts[m].clone()],
            vertex: VertexState { shader: gas_shader.clone(), shader_defs: defs.clone(), entry_point: Some("vertex".into()), buffers: vec![vertex_layout()], ..default() },
            fragment: Some(FragmentState {
                shader: gas_shader.clone(),
                shader_defs: defs,
                entry_point: Some("fragment".into()),
                targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend: Some(BlendState { color, alpha }), write_mask: ColorWrites::ALL })],
                ..default()
            }),
            primitive: PrimitiveState { cull_mode: None, ..default() },
            ..default()
        })
    });
    commands.insert_resource(solid);
    commands.insert_resource(FragmentGpu {
        frame: buffer(&device, "throw_fragments_frame", FrameGpu::min_size().get(), BufferUsages::UNIFORM | BufferUsages::COPY_DST),
        instances: buffer(&device, "throw_fragments_instances", (tune::FRAGMENT_POOL * size_of::<InstanceData>()) as u64, storage),
        light_index: buffer(&device, "throw_fragments_lights", (tune::FRAGMENT_POOL * 4) as u64, storage),
        args: buffer(&device, "throw_fragments_args", (DRAWS * 20) as u64, BufferUsages::INDIRECT | BufferUsages::COPY_DST),
        layout,
        depth_layouts,
        gas,
        composite_layout,
        composite,
        clamp: trilinear(&device, "throw_fragments_clamp", AddressMode::ClampToEdge),
        repeat: trilinear(&device, "throw_fragments_repeat", AddressMode::Repeat),
        meshes: None,
        group: None,
        solid: None,
        queued: false,
        active: false,
        counts: [0; DRAWS],
    });
}

/// The view's projection as the scene's view depth from a depth-buffer value: with clip z = a (-d) + b and clip w = d
/// (a perspective projection), raw = b / d - a, so d = b / (raw + a). This engine's infinite reversed one has a = 0,
/// b = the near plane.
fn depth_params(clip_from_view: &Mat4) -> Vec4 {
    Vec4::new(clip_from_view.z_axis.z, clip_from_view.w_axis.z, 0.0, 0.0)
}

#[allow(clippy::too_many_arguments)]
fn prepare(
    mut gpu: ResMut<FragmentGpu>,
    frame: Option<Res<FragmentFrame>>,
    assets: Option<Res<FragmentAssets>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    views: Query<&ExtractedView, MainView>,
) {
    gpu.active = false;
    let (Some(frame), Some(assets)) = (frame, assets) else { return };
    if frame.is_empty() {
        return;
    }
    let gpu = &mut *gpu;
    if gpu.meshes.is_none() {
        let init = |label: &'static str, contents: &[u8], usage: BufferUsages| device.create_buffer_with_data(&BufferInitDescriptor { label: Some(label), contents, usage });
        gpu.meshes = Some((
            init("throw_fragments_vertices", bytemuck::cast_slice(assets.vertices.as_slice()), BufferUsages::VERTEX),
            init("throw_fragments_indices", bytemuck::cast_slice(assets.indices.as_slice()), BufferUsages::INDEX),
        ));
    }
    if gpu.group.is_none() {
        let get = |h: &Handle<Image>| images.get(h).map(|i| &i.texture_view);
        if let (Some(diffuse), Some(normal), Some(ramp), Some(noise), Some(glow)) =
            (get(&assets.diffuse), get(&assets.normal), get(&assets.ramp), get(&assets.noise), get(&assets.glow))
        {
            gpu.group = Some(device.create_bind_group(
                "throw_fragments",
                &cache.get_bind_group_layout(&gpu.layout),
                &BindGroupEntries::sequential((
                    gpu.frame.as_entire_binding(),
                    gpu.instances.as_entire_binding(),
                    gpu.light_index.as_entire_binding(),
                    diffuse,
                    normal,
                    ramp,
                    noise,
                    glow,
                    &gpu.clamp,
                    &gpu.repeat,
                )),
            ));
        }
    }
    let Some(view) = views.iter().next() else { return };
    if gpu.group.is_none() {
        return;
    }
    // (The main world never sends more than the pool: `fragments::arrange`.)
    let n = frame.instances.len().min(tune::FRAGMENT_POOL);
    queue.write_buffer(&gpu.instances, 0, bytemuck::cast_slice(&frame.instances[..n]));
    queue.write_buffer(&gpu.light_index, 0, bytemuck::cast_slice(&frame.light_index[..n]));
    let mut args = [0u32; DRAWS * 5];
    for (d, &[first, count]) in frame.draws.iter().enumerate() {
        let m = assets.meshes[d];
        args[d * 5..d * 5 + 5].copy_from_slice(&[m.index_count, count, m.first_index, m.base_vertex as u32, first]);
        gpu.counts[d] = count;
    }
    queue.write_buffer(&gpu.args, 0, bytemuck::cast_slice(&args));
    let (clip_from_world, camera) = view_frame(view);
    let f = FrameGpu {
        clip_from_world,
        camera,
        depth: depth_params(&view.clip_from_view),
        ambient: Vec4::new(frame.ambient, 0.0, 0.0, 0.0),
        knee: Vec4::new(tune::GLOW_KNEE_K, tune::GLOW_STEP, tune::GLOW_MAX, 0.0),
        light_dir: frame.lights.map(|l| l[0]),
        light_color: frame.lights.map(|l| l[1]),
        light_star: frame.lights.map(|l| l[2] * Vec4::new(1.0, frame.self_emission, 0.0, 0.0)),
    };
    let mut bytes = encase::UniformBuffer::new(Vec::<u8>::new());
    if bytes.write(&f).is_err() {
        return;
    }
    queue.write_buffer(&gpu.frame, 0, bytes.as_ref());
    gpu.active = true;
}

/// Puts the solids in the alpha-mask phase when this frame has any. Bevy queues before it prepares, so this reads the
/// frame just extracted, not what `prepare` writes (that is last frame's until it runs: the solids came a frame late);
/// the draw itself checks that `prepare` succeeded.
#[allow(clippy::too_many_arguments)]
fn queue(
    item: Option<Res<SolidItem>>,
    frame: Option<Res<FragmentFrame>>,
    mut gpu: ResMut<FragmentGpu>,
    pipeline: Res<SolidPipeline>,
    cache: Res<PipelineCache>,
    mut specialized: ResMut<SpecializedRenderPipelines<SolidPipeline>>,
    fns: Res<DrawFunctions<AlphaMask3d>>,
    mut phases: ResMut<ViewBinnedRenderPhases<AlphaMask3d>>,
    views: Query<(&ExtractedView, &Msaa), MainView>,
) {
    let Some(item) = item else { return };
    let solids = frame.is_some_and(|f| f.draws[..GAS_DRAW].iter().any(|d| d[1] > 0));
    let draw_fn = fns.read().id::<DrawSolids>();
    let gpu = &mut *gpu;
    if let Some(id) = queue_alpha_mask(MainEntity::from(item.0), draw_fn, solids, &mut gpu.queued, &mut phases, &views, |key| specialized.specialize(&cache, &pipeline, key)) {
        gpu.solid = Some(id);
    }
}

/// Draws each stone mesh with its indirect arguments.
struct DrawSolids;

impl<P: PhaseItem> RenderCommand<P> for DrawSolids {
    type Param = (SRes<FragmentGpu>, SRes<PipelineCache>);
    type ViewQuery = ();
    type ItemQuery = ();

    fn render<'w>(
        _: &P,
        _: ROQueryItem<'w, '_, Self::ViewQuery>,
        _: Option<ROQueryItem<'w, '_, Self::ItemQuery>>,
        (gpu, cache): SystemParamItem<'w, '_, Self::Param>,
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        let (gpu, cache) = (gpu.into_inner(), cache.into_inner());
        if !gpu.active {
            return RenderCommandResult::Success;
        }
        let (Some(pipe), Some(group), Some((vertices, indices))) =
            (gpu.solid.and_then(|id| cache.get_render_pipeline(id)), gpu.group.as_ref(), gpu.meshes.as_ref())
        else {
            return RenderCommandResult::Success;
        };
        pass.set_render_pipeline(pipe);
        pass.set_bind_group(0, group, &[]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), IndexFormat::Uint32);
        for d in 0..GAS_DRAW {
            if gpu.counts[d] > 0 {
                pass.draw_indexed_indirect(&gpu.args, (d * 20) as u64);
            }
        }
        RenderCommandResult::Success
    }
}

fn gas_wanted(gpu: Res<FragmentGpu>) -> bool {
    gpu.active && gpu.counts[GAS_DRAW] > 0
}

/// The gas pass's own GPU objects, kept across frames: its reduced target with the bind group that reads it (remade only
/// when the view's size changes) and the scene depth's bind group (remade only when the depth texture is another one, or
/// MSAA is switched). Nothing of the gas is made per frame.
#[derive(Resource, Default)]
struct GasTargets {
    low: Option<LowTarget>,
    depth: Option<SceneDepth>,
}

struct LowTarget {
    /// The view's full size it was made for (it holds `full / tune::GAS_DIVISOR`).
    full: UVec2,
    view: TextureView,
    composite: BindGroup,
}

struct SceneDepth {
    texture: TextureId,
    msaa: usize,
    group: BindGroup,
}

/// The size the gas is drawn at for a solids' (or full) size: whole blocks of `tune::GAS_DIVISOR` pixels each way.
fn gas_size(solid: UVec2) -> UVec2 {
    UVec2::new(solid.x.div_ceil(tune::GAS_DIVISOR), solid.y.div_ceil(tune::GAS_DIVISOR)).max(UVec2::ONE)
}

impl GasTargets {
    /// The target and the depth's bind group for this frame's view, made or remade when they no longer fit.
    fn fit(&mut self, device: &RenderDevice, cache: &PipelineCache, gpu: &FragmentGpu, full: UVec2, depth: &Texture, msaa: usize) {
        if self.low.as_ref().is_none_or(|l| l.full != full) {
            let size = gas_size(full);
            let texture = device.create_texture(&TextureDescriptor {
                label: Some("throw_gas_low"),
                size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: HDR_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&TextureViewDescriptor::default());
            let composite = device.create_bind_group(
                "throw_gas_composite",
                &cache.get_bind_group_layout(&gpu.composite_layout),
                &BindGroupEntries::with_indices(((1, &view), (2, &gpu.clamp))),
            );
            info!("throw: the gas's target is made ({}x{} for a {}x{} view)", size.x, size.y, full.x, full.y);
            self.low = Some(LowTarget { full, view, composite });
        }
        if self.depth.as_ref().is_none_or(|d| d.texture != depth.id() || d.msaa != msaa) {
            let view = depth.create_view(&TextureViewDescriptor { aspect: TextureAspect::DepthOnly, ..default() });
            let group = device.create_bind_group("throw_gas_depth", &cache.get_bind_group_layout(&gpu.depth_layouts[msaa]), &BindGroupEntries::single(&view));
            self.depth = Some(SceneDepth { texture: depth.id(), msaa, group });
        }
    }
}

/// The gas puffs: drawn into the reduced target (cleared to nothing), reading the scene's depth, then that target laid
/// over the solids' corner of the scene.
#[allow(clippy::type_complexity)]
fn gas_pass(
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, &ExtractedCamera, &Msaa, Option<&MainPassResolutionOverride>), MainView>,
    gpu: Res<FragmentGpu>,
    cache: Res<PipelineCache>,
    mut targets: ResMut<GasTargets>,
    mut ctx: RenderContext,
) {
    let (target, depth, camera, msaa, low) = view.into_inner();
    let m = (msaa.samples() > 1) as usize;
    let (Some(pipeline), Some(composite), Some(group), Some((vertices, indices))) =
        (cache.get_render_pipeline(gpu.gas[m]), cache.get_render_pipeline(gpu.composite), gpu.group.as_ref(), gpu.meshes.as_ref())
    else {
        return;
    };
    let Some(full) = camera.physical_viewport_size.filter(|s| s.x > 0 && s.y > 0) else { return };
    let solid = low.map_or(full, |l| l.0.min(full));
    if target.main_texture_format() != HDR_FORMAT || solid.x == 0 || solid.y == 0 {
        return;
    }
    let device = ctx.render_device().clone();
    targets.fit(&device, &cache, &gpu, full, depth.texture(), m);
    let (Some(low_target), Some(scene_depth)) = (targets.low.as_ref(), targets.depth.as_ref()) else { return };
    let size = gas_size(solid);
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "throw_gas");
    let encoder = ctx.command_encoder();
    let clear = RenderPassColorAttachment {
        view: &low_target.view,
        depth_slice: None,
        resolve_target: None,
        // (Cleared to (0, 0, 0, 0): no light, no coverage.)
        ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
    };
    let mut p = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("throw_gas"),
        color_attachments: &[Some(clear)],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    p.set_viewport(0.0, 0.0, size.x as f32, size.y as f32, 0.0, 1.0);
    p.set_pipeline(pipeline);
    p.set_bind_group(0, group, &[]);
    p.set_bind_group(1, &scene_depth.group, &[]);
    p.set_vertex_buffer(0, *vertices.slice(..));
    p.set_index_buffer(*indices.slice(..), IndexFormat::Uint32);
    p.draw_indexed_indirect(&gpu.args, (GAS_DRAW * 20) as u64);
    drop(p);
    // Over the scene: its colour is loaded (the default would clear it).
    let scene = RenderPassColorAttachment { view: target.main_texture_view(), depth_slice: None, resolve_target: None, ops: Operations { load: LoadOp::Load, store: StoreOp::Store } };
    let mut p = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("throw_gas_composite"),
        color_attachments: &[Some(scene)],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    p.set_viewport(0.0, 0.0, solid.x as f32, solid.y as f32, 0.0, 1.0);
    p.set_pipeline(composite);
    p.set_bind_group(0, group, &[]);
    p.set_bind_group(1, &low_target.composite, &[]);
    p.draw(0..3, 0..1);
    drop(p);
    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::{gas_size, tune};
    use crate::shader_text::{assert_same_record, const_value, shader, source};
    use bevy::math::UVec2;

    /// The frame's uniform is the shaders' field for field.
    #[test]
    fn the_frame_record_is_the_shaders() {
        assert_same_record(&source("throw/fragments/gpu.rs"), "FrameGpu", &shader("usim/particle.wesl"), "FrameGpu", &[("COLLISIONS", 4)], &[]);
    }

    /// The gas's reduced size is the shader's: it reads the scene's depth and lays the target over the scene by it.
    #[test]
    fn the_gas_divisor_is_the_shaders() {
        assert_eq!(const_value(&shader("usim/gas.wesl"), "GAS_DIVISOR"), format!("{:.1}", tune::GAS_DIVISOR as f32));
        // Whole blocks, never empty: an odd size rounds up.
        assert_eq!(gas_size(UVec2::new(3440, 1440)), UVec2::new(1720, 720));
        assert_eq!(gas_size(UVec2::new(1361, 765)), UVec2::new(681, 383));
        assert_eq!(gas_size(UVec2::new(1, 0)), UVec2::new(1, 1));
    }
}
