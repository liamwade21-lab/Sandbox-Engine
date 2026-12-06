//! The thrown bodies' render-world half, as the solid fragments' (`fragments/gpu.rs`, whose helpers it shares): GPU
//! objects made once (the instance pool, the indirect arguments and the frame's uniform at start; the meshes' buffers and
//! the bind group on the first frame with a thrown body and US's maps on the GPU), written in place each frame with
//! thrown bodies, and one non-mesh item in Bevy's alpha-mask phase (US's queue AlphaTest, `SRP/Planet`) whose render
//! command issues one indirect instanced draw per quad-sphere level: opaque, depth tested and written in the main pass
//! with the planet and the fragments (`usim/rock.wesl`). The pipeline is queued at start for 1 and 4 samples. Queued from
//! the frame just extracted, so a body is drawn in the frame it is first there. With no thrown body nothing is written
//! or drawn.

use bevy::core_pipeline::core_3d::AlphaMask3d;
use bevy::ecs::query::ROQueryItem;
use bevy::ecs::system::SystemParamItem;
use bevy::ecs::system::lifetimeless::SRes;
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::{AddRenderCommand, DrawFunctions, PhaseItem, RenderCommand, RenderCommandResult, TrackedRenderPass, ViewBinnedRenderPhases};
use bevy::render::render_resource::binding_types::{sampler, storage_buffer_read_only_sized, texture_2d_array, uniform_buffer};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::sync_world::MainEntity;
use bevy::render::texture::GpuImage;
use bevy::render::view::ExtractedView;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

use super::super::fragments::gpu::{HDR_FORMAT, MainView, SolidKey, buffer, opaque_pipeline, queue_alpha_mask, trilinear, view_frame};
use super::super::tune;
use super::{LEVELS, RockAssets, RockFrame, RockInstance};

/// The collisions' lights in the frame's record.
const COLLISIONS: usize = tune::MAX_COLLISIONS;

/// The frame's values (`usim/rock.wesl` `RockFrameGpu`; a test reads both files).
#[derive(Clone, Copy, Default, ShaderType)]
struct RockFrameGpu {
    clip_from_world: Mat4,
    /// xyz the camera in render space.
    camera: Vec4,
    /// x the ambient light (SE's `AmbientLighting`: US's SH ambient).
    ambient: Vec4,
    light_dir: [Vec4; COLLISIONS],
    light_color: [Vec4; COLLISIONS],
}

/// A main-world entity whose id names the rocks' phase item.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
struct RockItem(Entity);

pub fn build(app: &mut App) {
    let item = app.world_mut().spawn_empty().id();
    app.insert_resource(RockItem(item)).add_plugins((
        ExtractResourcePlugin::<RockItem>::default(),
        ExtractResourcePlugin::<RockFrame>::default(),
        ExtractResourcePlugin::<RockAssets>::default(),
    ));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .init_resource::<SpecializedRenderPipelines<RockPipeline>>()
        .add_render_command::<AlphaMask3d, DrawRocks>()
        .add_systems(RenderStartup, init_gpu)
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
        .add_systems(Render, queue.in_set(RenderSystems::Queue));
}

/// The rocks' pipeline (specialised by the view's samples and format).
#[derive(Resource, Clone)]
struct RockPipeline {
    layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
}

impl SpecializedRenderPipeline for RockPipeline {
    type Key = SolidKey;

    /// US's state for `SRP/Planet` ForwardLit: opaque, depth tested and written, back faces culled.
    fn specialize(&self, key: SolidKey) -> RenderPipelineDescriptor {
        opaque_pipeline("throw_rocks", &self.layout, &self.shader, key)
    }
}

#[derive(Resource)]
struct RockGpu {
    frame: Buffer,
    instances: Buffer,
    args: Buffer,
    layout: BindGroupLayoutDescriptor,
    /// US's inline linear repeat sampler (the maps are read at level 0).
    repeat: Sampler,
    /// The meshes' vertex and index buffers.
    meshes: Option<(Buffer, Buffer)>,
    group: Option<BindGroup>,
    /// This frame's pipeline.
    pipeline: Option<CachedRenderPipelineId>,
    /// The rocks' item is in the phase (since last frame's queue).
    queued: bool,
    active: bool,
    /// This frame's records per level.
    counts: [u32; LEVELS],
}

fn init_gpu(
    mut commands: Commands,
    device: Res<RenderDevice>,
    assets: Res<AssetServer>,
    cache: Res<PipelineCache>,
    mut specialized: ResMut<SpecializedRenderPipelines<RockPipeline>>,
) {
    let maps = || texture_2d_array(TextureSampleType::Float { filterable: true });
    let layout = BindGroupLayoutDescriptor::new(
        "throw_rocks",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                uniform_buffer::<RockFrameGpu>(false),
                storage_buffer_read_only_sized(false, std::num::NonZero::new(size_of::<RockInstance>() as u64)),
                maps(),
                maps(),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let pipeline = RockPipeline { layout: layout.clone(), shader: assets.load("shaders/usim/rock.wesl") };
    // Built at start: no MSAA and 4x, the HDR target.
    for samples in [1, 4] {
        specialized.specialize(&cache, &pipeline, SolidKey { samples, format: HDR_FORMAT });
    }
    commands.insert_resource(pipeline);
    commands.insert_resource(RockGpu {
        frame: buffer(&device, "throw_rocks_frame", RockFrameGpu::min_size().get(), BufferUsages::UNIFORM | BufferUsages::COPY_DST),
        instances: buffer(&device, "throw_rocks_instances", (tune::ROCK_POOL * size_of::<RockInstance>()) as u64, BufferUsages::STORAGE | BufferUsages::COPY_DST),
        args: buffer(&device, "throw_rocks_args", (LEVELS * 20) as u64, BufferUsages::INDIRECT | BufferUsages::COPY_DST),
        layout,
        repeat: trilinear(&device, "throw_rocks_repeat", AddressMode::Repeat),
        meshes: None,
        group: None,
        pipeline: None,
        queued: false,
        active: false,
        counts: [0; LEVELS],
    });
}

#[allow(clippy::too_many_arguments)]
fn prepare(
    mut gpu: ResMut<RockGpu>,
    frame: Option<Res<RockFrame>>,
    assets: Option<Res<RockAssets>>,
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
            init("throw_rocks_vertices", bytemuck::cast_slice(assets.vertices.as_slice()), BufferUsages::VERTEX),
            init("throw_rocks_indices", bytemuck::cast_slice(assets.indices.as_slice()), BufferUsages::INDEX),
        ));
    }
    if gpu.group.is_none()
        && let (Some(heights), Some(normals)) = (images.get(&assets.heights), images.get(&assets.normals))
    {
        gpu.group = Some(device.create_bind_group(
            "throw_rocks",
            &cache.get_bind_group_layout(&gpu.layout),
            &BindGroupEntries::sequential((gpu.frame.as_entire_binding(), gpu.instances.as_entire_binding(), &heights.texture_view, &normals.texture_view, &gpu.repeat)),
        ));
    }
    let (Some(view), Some(_)) = (views.iter().next(), gpu.group.as_ref()) else { return };
    // (The main world never sends more than the pool: `draw::arrange`.)
    let n = frame.instances.len().min(tune::ROCK_POOL);
    queue.write_buffer(&gpu.instances, 0, bytemuck::cast_slice(&frame.instances[..n]));
    let mut args = [0u32; LEVELS * 5];
    for (l, &[first, count]) in frame.draws.iter().enumerate() {
        let m = assets.meshes[l];
        args[l * 5..l * 5 + 5].copy_from_slice(&[m.index_count, count, m.first_index, m.base_vertex as u32, first]);
        gpu.counts[l] = count;
    }
    queue.write_buffer(&gpu.args, 0, bytemuck::cast_slice(&args));
    let (clip_from_world, camera) = view_frame(view);
    let f = RockFrameGpu {
        clip_from_world,
        camera,
        ambient: Vec4::new(frame.ambient, 0.0, 0.0, 0.0),
        light_dir: frame.lights.map(|l| l[0]),
        light_color: frame.lights.map(|l| l[1]),
    };
    let mut bytes = encase::UniformBuffer::new(Vec::<u8>::new());
    if bytes.write(&f).is_err() {
        return;
    }
    queue.write_buffer(&gpu.frame, 0, bytes.as_ref());
    gpu.active = true;
}

/// Puts the rocks in the alpha-mask phase when this frame has any (from the frame just extracted: Bevy queues before it
/// prepares; the draw checks that `prepare` succeeded).
#[allow(clippy::too_many_arguments)]
fn queue(
    item: Option<Res<RockItem>>,
    frame: Option<Res<RockFrame>>,
    mut gpu: ResMut<RockGpu>,
    pipeline: Res<RockPipeline>,
    cache: Res<PipelineCache>,
    mut specialized: ResMut<SpecializedRenderPipelines<RockPipeline>>,
    fns: Res<DrawFunctions<AlphaMask3d>>,
    mut phases: ResMut<ViewBinnedRenderPhases<AlphaMask3d>>,
    views: Query<(&ExtractedView, &Msaa), MainView>,
) {
    let Some(item) = item else { return };
    let wanted = frame.is_some_and(|f| !f.is_empty());
    let draw_fn = fns.read().id::<DrawRocks>();
    let gpu = &mut *gpu;
    if let Some(id) = queue_alpha_mask(MainEntity::from(item.0), draw_fn, wanted, &mut gpu.queued, &mut phases, &views, |key| specialized.specialize(&cache, &pipeline, key)) {
        gpu.pipeline = Some(id);
    }
}

/// Draws each quad-sphere level with its indirect arguments.
struct DrawRocks;

impl<P: PhaseItem> RenderCommand<P> for DrawRocks {
    type Param = (SRes<RockGpu>, SRes<PipelineCache>);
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
            (gpu.pipeline.and_then(|id| cache.get_render_pipeline(id)), gpu.group.as_ref(), gpu.meshes.as_ref())
        else {
            return RenderCommandResult::Success;
        };
        pass.set_render_pipeline(pipe);
        pass.set_bind_group(0, group, &[]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), IndexFormat::Uint32);
        for l in 0..LEVELS {
            if gpu.counts[l] > 0 {
                pass.draw_indexed_indirect(&gpu.args, (l * 20) as u64);
            }
        }
        RenderCommandResult::Success
    }
}

#[cfg(test)]
mod tests {
    use crate::shader_text::{assert_same_record, shader, source};

    /// The frame's uniform is the shader's field for field.
    #[test]
    fn the_frame_record_is_the_shaders() {
        assert_same_record(&source("throw/draw/gpu.rs"), "RockFrameGpu", &shader("usim/rock.wesl"), "RockFrameGpu", &[("COLLISIONS", 4)], &[]);
    }
}
