//! What a collision with a star leaves on screen besides the bodies, drawn (port guide §9.2 rows 11, 12, 14; the
//! decompile's `docs/systems/rendering-impacts.md`, "RI"): the shockwave rings and glow marks (`marks.rs` fills
//! [`ImpactLook`]) and the supernovae's blobs (`nova.rs` fills [`NovaLook`]), each kind one instanced draw from one pooled
//! buffer made at start (`tune::RING_POOL`, `tune::MARK_POOL`, `tune::NOVA_POOL` novas of [`NOVA_BLOBS`]), in one pass of
//! their own after the main pass and the clouds (as the gas puffs', `fragments/gpu.rs`), over the solids' corner of the HDR
//! scene with `LoadOp::Load`, before the solids' upscale, `se_bloom` and the exposure: their light blooms and is exposed
//! as part of the scene. No depth attachment: US's ZTest LEqual is done in `usim/effects.wesl` against the scene's depth,
//! no depth is written. The pipelines (three kinds, both depth kinds) are queued at start, so the first ring waits for
//! nothing; the meshes' buffers (US's `QuadSphere_N8` for the rings, its `Cube` for the blobs) and the bind group are made
//! on the first frame with an effect, the scene depth's bind group again only when the depth texture is another one.
//! Nothing is made per ring, mark, blob or frame; with none nothing is written or drawn.

use std::sync::Arc;

use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, storage_buffer_read_only_sized, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::view::{ExtractedView, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bytemuck::{Pod, Zeroable};

use super::super::assets::{USIM_MESHES, USIM_TEXTURES, load_usim_mesh, load_usim_texture};
use super::super::fragments::gpu::{HDR_FORMAT, MainView, buffer, trilinear, vertex_layout, view_frame};
use super::super::fragments::{MeshRange, Vertex, convert_mesh};
use super::super::tune;

/// US's nova blobs at its High texture setting (`(3 - TextureResolution) * 20`, `Nova.cs` `Initialize`; RI §5.9).
pub(in crate::throw) const NOVA_BLOBS: usize = 60;
/// The blobs' pool.
const BLOB_POOL: usize = tune::NOVA_POOL * NOVA_BLOBS;

/// One shockwave ring as `usim/effects.wesl` reads it (`RingInstance` there; a test reads both files): 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct RingInstance {
    /// The struck body's centre, camera-relative render space.
    pub position: [f32; 3],
    /// The shell's radius: 1.01 of the drawn radius (`Shockwave.cs:33`), render units.
    pub scale: f32,
    /// The shell's turn (x, y, z, w): the mesh's Unity +Z (our -Z) towards the impact.
    pub rotation: [f32; 4],
    /// Towards the impact from the centre (render space) and `_Position` (the extents).
    pub normal: [f32; 3],
    pub extent: f32,
    /// `_Intensity`, `_Offset`, `_Temperature`, 0.
    pub look: [f32; 4],
}

/// One glow mark as `usim/effects.wesl` reads it (`MarkInstance` there; a test reads both files): 48 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct MarkInstance {
    /// Its centre on the ground (camera-relative render space) and half its side (render units).
    pub centre: [f32; 3],
    pub half_side: f32,
    /// The ground's up there (render space).
    pub normal: [f32; 3],
    pub pad: f32,
    /// Its colour times the envelope, as US's vertex colour (sRGB, decoded in the shader); w 0.
    pub color: [f32; 4],
}

/// One supernova blob as `usim/effects.wesl` reads it (`NovaBlob` there; a test reads both files): 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct NovaBlob {
    /// Camera-relative render-space place and `startSize` (render units).
    pub position: [f32; 3],
    pub size: f32,
    /// The particle's colour (speed x age, `DoubleData.z`, `GradientIndex`) and its turn about z (radians).
    pub color: [f32; 4],
    /// Its nova's `_WorldPosition` (the blobs' centroid) and `_Radius` (render space).
    pub centre: [f32; 3],
    pub radius: f32,
    /// `_RealRadius` (m), `_Age`, `_LuminositySun`, `_EmissionkWSqM`.
    pub nova: [f32; 4],
}

/// This frame's rings and marks (`marks.rs`), as the render world copies them.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(in crate::throw) struct ImpactLook {
    pub rings: Arc<Vec<RingInstance>>,
    pub marks: Arc<Vec<MarkInstance>>,
}

impl ImpactLook {
    pub fn is_empty(&self) -> bool {
        self.rings.is_empty() && self.marks.is_empty()
    }
}

/// This frame's supernova blobs (`nova.rs`), back to front, as the render world copies them.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(in crate::throw) struct NovaLook {
    pub blobs: Arc<Vec<NovaBlob>>,
    /// Real seconds (the blobs' shimmer, URP's `_Time`).
    pub seconds: f32,
}

impl NovaLook {
    pub fn is_empty(&self) -> bool {
        self.blobs.is_empty()
    }
}

/// US's files the effects use (read on the rocks' loading thread, `draw.rs`).
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub(in crate::throw) struct EffectAssets {
    pub vertices: Arc<Vec<Vertex>>,
    pub indices: Arc<Vec<u32>>,
    /// The ring's shell (`QuadSphere_N8_eqNZ_pad50`) and the blob (`Cube`, three crossed diamonds).
    pub shell: MeshRange,
    pub cube: MeshRange,
    pub ramp: Handle<Image>,
    pub molten: Handle<Image>,
    pub noise: Handle<Image>,
    pub colors: Handle<Image>,
}

/// What the loading thread reads for the effects.
pub(in crate::throw) struct EffectFiles {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    shell: MeshRange,
    cube: MeshRange,
    images: [Image; 4],
}

/// Reads the effects' meshes and textures (on the loading thread; an `Err` names what is missing or damaged).
pub(in crate::throw) fn load_files() -> Result<EffectFiles, String> {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    let mut mesh = |name: &str| -> Result<MeshRange, String> {
        let f = USIM_MESHES.iter().find(|m| m.name == name).ok_or_else(|| format!("{name}: not in the asset list"))?;
        let (v, i) = convert_mesh(&load_usim_mesh(f)?);
        let range = MeshRange { first_index: indices.len() as u32, index_count: i.len() as u32, base_vertex: vertices.len() as i32 };
        vertices.extend(v);
        indices.extend(i);
        Ok(range)
    };
    let (shell, cube) = (mesh("QuadSphere_N8_eqNZ_pad50")?, mesh("Cube")?);
    let texture = |name: &str| -> Result<Image, String> {
        load_usim_texture(USIM_TEXTURES.iter().find(|t| t.name == name).ok_or_else(|| format!("{name}: not in the asset list"))?)
    };
    let images = [texture("LDR_Blackbody_Temperature_Ramp")?, texture("molten_01")?, texture("cloudnoise_3layer_02")?, texture("crab_nebula_lookup")?];
    Ok(EffectFiles { vertices, indices, shell, cube, images })
}

impl EffectFiles {
    /// The files as the game keeps them, their images added.
    pub fn into_assets(self, images: &mut Assets<Image>) -> EffectAssets {
        let [ramp, molten, noise, colors] = self.images.map(|i| images.add(i));
        EffectAssets { vertices: Arc::new(self.vertices), indices: Arc::new(self.indices), shell: self.shell, cube: self.cube, ramp, molten, noise, colors }
    }
}

/// The frame's values (`usim/effects.wesl` `EffectFrameGpu`; a test reads both files).
#[derive(Clone, Copy, Default, ShaderType)]
struct EffectFrameGpu {
    clip_from_world: Mat4,
    /// xyz the camera in render space; w real seconds / 20 (URP's `_Time.x`).
    camera: Vec4,
}

pub fn build(app: &mut App) {
    app.init_resource::<ImpactLook>().init_resource::<NovaLook>().add_plugins((
        ExtractResourcePlugin::<ImpactLook>::default(),
        ExtractResourcePlugin::<NovaLook>::default(),
        ExtractResourcePlugin::<EffectAssets>::default(),
    ));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .add_systems(RenderStartup, init_gpu)
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            effects_pass
                .in_set(Core3dSystems::EarlyPostProcess)
                .after(crate::volumetric_clouds::CloudsPassSet)
                .before(crate::render_scale::SolidUpscaleSet)
                .run_if(effects_wanted),
        );
}

/// The three kinds, in the order they are drawn.
#[derive(Clone, Copy)]
enum Kind {
    Ring,
    Mark,
    Blob,
}

const KINDS: [Kind; 3] = [Kind::Ring, Kind::Mark, Kind::Blob];

#[derive(Resource)]
struct EffectGpu {
    frame: Buffer,
    rings: Buffer,
    marks: Buffer,
    blobs: Buffer,
    layout: BindGroupLayoutDescriptor,
    depth_layouts: [BindGroupLayoutDescriptor; 2],
    /// Per kind, [no MSAA, MSAA].
    pipelines: [[CachedRenderPipelineId; 2]; 3],
    clamp: Sampler,
    repeat: Sampler,
    meshes: Option<(Buffer, Buffer)>,
    group: Option<BindGroup>,
    /// The scene depth's bind group: the texture and MSAA it was made for.
    depth: Option<(TextureId, usize, BindGroup)>,
    /// This frame's counts per kind (0 when not drawn).
    counts: [u32; 3],
    /// The two meshes' ranges (from the assets).
    shell: MeshRange,
    cube: MeshRange,
}

fn init_gpu(mut commands: Commands, device: Res<RenderDevice>, assets: Res<AssetServer>, cache: Res<PipelineCache>) {
    let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
    let filt = || texture_2d(TextureSampleType::Float { filterable: true });
    let sized = |n: usize| storage_buffer_read_only_sized(false, std::num::NonZero::new(n as u64));
    let layout = BindGroupLayoutDescriptor::new(
        "throw_effects",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                uniform_buffer::<EffectFrameGpu>(false),
                sized(size_of::<RingInstance>()),
                sized(size_of::<MarkInstance>()),
                sized(size_of::<NovaBlob>()),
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
            "throw_effects_depth",
            &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, if msaa { texture_depth_2d_multisampled() } else { texture_depth_2d() }),
        )
    });
    let shader: Handle<Shader> = assets.load("shaders/usim/effects.wesl");
    // The colour's alpha is left as it is (the scene's alpha is read by nothing after; US writes it, unused).
    let keep_alpha = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
    // The ring and the marks: US's Blend SrcAlpha One, written premultiplied here (`effects.wesl`): One One.
    let add = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
    // The blobs: US's Blend SrcAlpha OneMinusSrcAlpha.
    let over = BlendComponent { src_factor: BlendFactor::SrcAlpha, dst_factor: BlendFactor::OneMinusSrcAlpha, operation: BlendOperation::Add };
    let pipelines = KINDS.map(|kind| {
        let (name, color, cull, mesh) = match kind {
            // US: Cull Back (the shell's near side), Cull Back (the mark seen from above), Cull Off (the crossed quads).
            Kind::Ring => ("ring", add, Some(Face::Back), true),
            Kind::Mark => ("mark", add, Some(Face::Back), false),
            Kind::Blob => ("nova", over, None, true),
        };
        [0, 1].map(|m| {
            let defs = vec![["NO_MSAA", "MSAA"][m].into()];
            cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(format!("throw_effects_{name}").into()),
                layout: vec![layout.clone(), depth_layouts[m].clone()],
                vertex: VertexState {
                    shader: shader.clone(),
                    shader_defs: defs.clone(),
                    entry_point: Some(format!("{name}_vertex").into()),
                    buffers: if mesh { vec![vertex_layout()] } else { vec![] },
                    ..default()
                },
                fragment: Some(FragmentState {
                    shader: shader.clone(),
                    shader_defs: defs,
                    entry_point: Some(format!("{name}_fragment").into()),
                    targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend: Some(BlendState { color, alpha: keep_alpha }), write_mask: ColorWrites::ALL })],
                    ..default()
                }),
                primitive: PrimitiveState { cull_mode: cull, ..default() },
                ..default()
            })
        })
    });
    commands.insert_resource(EffectGpu {
        frame: buffer(&device, "throw_effects_frame", EffectFrameGpu::min_size().get(), BufferUsages::UNIFORM | BufferUsages::COPY_DST),
        rings: buffer(&device, "throw_effects_rings", (tune::RING_POOL * size_of::<RingInstance>()) as u64, storage),
        marks: buffer(&device, "throw_effects_marks", (tune::MARK_POOL * size_of::<MarkInstance>()) as u64, storage),
        blobs: buffer(&device, "throw_effects_blobs", (BLOB_POOL * size_of::<NovaBlob>()) as u64, storage),
        layout,
        depth_layouts,
        pipelines,
        clamp: trilinear(&device, "throw_effects_clamp", AddressMode::ClampToEdge),
        repeat: trilinear(&device, "throw_effects_repeat", AddressMode::Repeat),
        meshes: None,
        group: None,
        depth: None,
        counts: [0; 3],
        shell: MeshRange::default(),
        cube: MeshRange::default(),
    });
}

#[allow(clippy::too_many_arguments)]
fn prepare(
    mut gpu: ResMut<EffectGpu>,
    impacts: Option<Res<ImpactLook>>,
    novas: Option<Res<NovaLook>>,
    assets: Option<Res<EffectAssets>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    views: Query<&ExtractedView, MainView>,
) {
    gpu.counts = [0; 3];
    let (impacts, novas) = (impacts.filter(|f| !f.is_empty()), novas.filter(|f| !f.is_empty()));
    let (Some(assets), true) = (assets, impacts.is_some() || novas.is_some()) else { return };
    let gpu = &mut *gpu;
    if gpu.meshes.is_none() {
        let init = |label: &'static str, contents: &[u8], usage: BufferUsages| device.create_buffer_with_data(&BufferInitDescriptor { label: Some(label), contents, usage });
        gpu.meshes = Some((
            init("throw_effects_vertices", bytemuck::cast_slice(assets.vertices.as_slice()), BufferUsages::VERTEX),
            init("throw_effects_indices", bytemuck::cast_slice(assets.indices.as_slice()), BufferUsages::INDEX),
        ));
        (gpu.shell, gpu.cube) = (assets.shell, assets.cube);
    }
    if gpu.group.is_none() {
        let get = |h: &Handle<Image>| images.get(h).map(|i| &i.texture_view);
        if let (Some(ramp), Some(molten), Some(noise), Some(colors)) = (get(&assets.ramp), get(&assets.molten), get(&assets.noise), get(&assets.colors)) {
            gpu.group = Some(device.create_bind_group(
                "throw_effects",
                &cache.get_bind_group_layout(&gpu.layout),
                &BindGroupEntries::sequential((
                    gpu.frame.as_entire_binding(),
                    gpu.rings.as_entire_binding(),
                    gpu.marks.as_entire_binding(),
                    gpu.blobs.as_entire_binding(),
                    ramp,
                    molten,
                    noise,
                    colors,
                    &gpu.clamp,
                    &gpu.repeat,
                )),
            ));
        }
    }
    let (Some(view), Some(_)) = (views.iter().next(), gpu.group.as_ref()) else { return };
    // (The main world never sends more than the pools: `marks.rs`, `nova.rs`.)
    if let Some(f) = &impacts {
        let (r, m) = (f.rings.len().min(tune::RING_POOL), f.marks.len().min(tune::MARK_POOL));
        queue.write_buffer(&gpu.rings, 0, bytemuck::cast_slice(&f.rings[..r]));
        queue.write_buffer(&gpu.marks, 0, bytemuck::cast_slice(&f.marks[..m]));
        gpu.counts[0] = r as u32;
        gpu.counts[1] = m as u32;
    }
    let mut seconds = 0.0;
    if let Some(f) = &novas {
        let n = f.blobs.len().min(BLOB_POOL);
        seconds = f.seconds;
        queue.write_buffer(&gpu.blobs, 0, bytemuck::cast_slice(&f.blobs[..n]));
        gpu.counts[2] = n as u32;
    }
    let (clip_from_world, camera) = view_frame(view);
    let f = EffectFrameGpu { clip_from_world, camera: camera.truncate().extend(seconds / 20.0) };
    let mut bytes = encase::UniformBuffer::new(Vec::<u8>::new());
    if bytes.write(&f).is_err() {
        gpu.counts = [0; 3];
        return;
    }
    queue.write_buffer(&gpu.frame, 0, bytes.as_ref());
}

fn effects_wanted(gpu: Res<EffectGpu>) -> bool {
    gpu.counts.iter().any(|&c| c > 0)
}

/// The rings, the marks and the blobs over the solids' corner of the scene, each kind one instanced draw.
#[allow(clippy::type_complexity)]
fn effects_pass(
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, &ExtractedCamera, &Msaa, Option<&MainPassResolutionOverride>), MainView>,
    mut gpu: ResMut<EffectGpu>,
    cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (target, depth, camera, msaa, low) = view.into_inner();
    let m = (msaa.samples() > 1) as usize;
    let Some(full) = camera.physical_viewport_size.filter(|s| s.x > 0 && s.y > 0) else { return };
    let solid = low.map_or(full, |l| l.0.min(full));
    if target.main_texture_format() != HDR_FORMAT || solid.x == 0 || solid.y == 0 {
        return;
    }
    let gpu = &mut *gpu;
    let texture = depth.texture();
    if gpu.depth.as_ref().is_none_or(|d| d.0 != texture.id() || d.1 != m) {
        let view = texture.create_view(&TextureViewDescriptor { aspect: TextureAspect::DepthOnly, ..default() });
        let group = ctx.render_device().create_bind_group("throw_effects_depth", &cache.get_bind_group_layout(&gpu.depth_layouts[m]), &BindGroupEntries::single(&view));
        gpu.depth = Some((texture.id(), m, group));
    }
    let (Some(group), Some((vertices, indices)), Some((_, _, depth_group))) = (gpu.group.as_ref(), gpu.meshes.as_ref(), gpu.depth.as_ref()) else { return };
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "throw_effects");
    let scene = RenderPassColorAttachment { view: target.main_texture_view(), depth_slice: None, resolve_target: None, ops: Operations { load: LoadOp::Load, store: StoreOp::Store } };
    let mut p = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("throw_effects"),
        color_attachments: &[Some(scene)],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    p.set_viewport(0.0, 0.0, solid.x as f32, solid.y as f32, 0.0, 1.0);
    p.set_bind_group(0, group, &[]);
    p.set_bind_group(1, depth_group, &[]);
    p.set_vertex_buffer(0, *vertices.slice(..));
    p.set_index_buffer(*indices.slice(..), IndexFormat::Uint32);
    for (k, kind) in KINDS.iter().enumerate() {
        let count = gpu.counts[k];
        let Some(pipeline) = cache.get_render_pipeline(gpu.pipelines[k][m]).filter(|_| count > 0) else { continue };
        p.set_pipeline(pipeline);
        match kind {
            Kind::Mark => p.draw(0..6, 0..count),
            Kind::Ring | Kind::Blob => {
                let r = if matches!(kind, Kind::Ring) { gpu.shell } else { gpu.cube };
                p.draw_indexed(r.first_index..r.first_index + r.index_count, r.base_vertex, 0..count);
            }
        }
    }
    drop(p);
    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_text::{assert_same_bytes, assert_same_record, shader, source};

    /// The records are the shader's, byte for byte; the frame's uniform field for field.
    #[test]
    fn the_effect_records_are_the_shaders() {
        let (src, wgsl) = (source("throw/draw/effects.rs"), shader("usim/effects.wesl"));
        for (name, size) in [("RingInstance", 64), ("MarkInstance", 48), ("NovaBlob", 64)] {
            assert_eq!(assert_same_bytes(&src, name, &wgsl, name, &[]), size, "{name}");
        }
        assert_eq!(size_of::<RingInstance>() + size_of::<NovaBlob>() + size_of::<MarkInstance>(), 176);
        assert_same_record(&src, "EffectFrameGpu", &wgsl, "EffectFrameGpu", &[], &[]);
    }

    /// The effects' files are shipped and read: US's shell of 415 vertices and its 12-vertex `Cube` (RI §6.1).
    #[test]
    fn the_effect_files_load() {
        let f = load_files().unwrap();
        assert_eq!(f.shell.index_count, 768 * 3);
        assert_eq!(f.cube.index_count, 6 * 3);
        assert_eq!(f.vertices.len(), 415 + 12);
    }
}
