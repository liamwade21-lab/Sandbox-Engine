//! A screen grid for large nebulae. Only the light and transmission of the gas are
//! sampled here. The mesh still applies them in the normal transparency order over the
//! full-resolution stars. Each grid is rebuilt from this frame's rays, including in motion.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::asset::RenderAssetUsages;
use bevy::camera::{MainPassResolutionOverride, Viewport};
use bevy::render::camera::ExtractedCamera;
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, texture_storage_2d, uniform_buffer};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::view::{Msaa, ViewDepthStencilTexture};
use bevy::render::{RenderApp, RenderStartup};

use super::RaymarchParams;
use crate::color_correction::ColorCorrection;

// No persistent full-screen stack for the many distant, small volumes. Two RGBA16F
// grids cost 19 MiB at 3440 x 1440 and the default 0.5 volume resolution.
const MAX_GRIDS: usize = 2;
const FORMAT: TextureFormat = TextureFormat::Rgba16Float;

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(crate) struct Frame {
    ready: Arc<AtomicBool>,
    jobs: Vec<(RaymarchParams, Handle<Image>)>,
    noise: Handle<Image>,
}

#[derive(Default)]
pub(super) struct Grids {
    size: UVec2,
    textures: Vec<Handle<Image>>,
}

fn grid_size(size: UVec2, scale: f32, budget_mb: u64) -> Option<UVec2> {
    if !scale.is_finite() || scale >= 1.0 || size.min_element() < 540 {
        return None;
    }
    let grid = (size.as_vec2() * scale.max(0.5)).ceil().as_uvec2();
    (grid != size && crate::memory::volume_target_fits(grid, budget_mb)).then_some(grid)
}

impl Frame {
    pub(super) fn start(&mut self, grids: &mut Grids, size: UVec2, scale: f32, noise: &Handle<Image>) {
        self.jobs.clear();
        self.noise = noise.clone();
        let next = grid_size(size, scale, crate::memory::gpu_budget_mb()).unwrap_or_default();
        if next != grids.size {
            grids.textures.clear();
            grids.size = next;
        }
    }

    pub(super) fn request(&mut self, grids: &mut Grids, images: &mut Assets<Image>, u: &RaymarchParams) -> Option<Handle<Image>> {
        let slot = self.jobs.len();
        if slot >= MAX_GRIDS || grids.size == UVec2::ZERO || !self.ready.load(Ordering::Relaxed) {
            return None;
        }
        if slot == grids.textures.len() {
            let size = Extent3d { width: grids.size.x, height: grids.size.y, depth_or_array_layers: 1 };
            let mut image = Image::new_uninit(size, TextureDimension::D2, FORMAT, RenderAssetUsages::RENDER_WORLD);
            image.texture_descriptor.usage = TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING;
            image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                mag_filter: ImageFilterMode::Linear,
                min_filter: ImageFilterMode::Linear,
                ..default()
            });
            grids.textures.push(images.add(image));
        }
        let grid = grids.textures[slot].clone();
        self.jobs.push((*u, grid.clone()));
        Some(grid)
    }

    pub(super) fn finish(&self, grids: &mut Grids) {
        grids.textures.truncate(self.jobs.len());
    }
}

#[derive(Resource)]
struct Pipeline {
    variants: [(BindGroupLayoutDescriptor, CachedComputePipelineId); 2],
}

pub(super) fn build(app: &mut App) {
    app.init_resource::<Frame>().add_plugins(ExtractResourcePlugin::<Frame>::default());
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render.add_systems(RenderStartup, init)
        .add_systems(Core3d, compute.in_set(Core3dSystems::MainPass).after(main_opaque_pass_3d).before(main_transparent_pass_3d));
}

fn init(mut commands: Commands, assets: Res<AssetServer>, cache: Res<PipelineCache>) {
    let variants = [false, true].map(|ms| {
        let depth = if ms { texture_depth_2d_multisampled() } else { texture_depth_2d() };
        let layout = BindGroupLayoutDescriptor::new(
            "nebula_volume_grid",
            &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (
                uniform_buffer::<RaymarchParams>(false),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_storage_2d(FORMAT, StorageTextureAccess::WriteOnly),
                depth,
            )),
        );
        let mode = if ms { "GRID_DEPTH_MS" } else { "GRID_DEPTH" };
        let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("nebula_volume_grid".into()),
            layout: vec![layout.clone()],
            shader: assets.load("shaders/galaxy_nebula_raymarch.wesl"),
            shader_defs: vec!["NEBULA_GRID".into(), mode.into()],
            entry_point: Some("march_grid".into()),
            ..default()
        });
        (layout, id)
    });
    commands.insert_resource(Pipeline { variants });
}

fn compute(
    view: ViewQuery<
        (&ExtractedCamera, &ViewDepthStencilTexture, &Msaa, Option<&MainPassResolutionOverride>),
        (With<ColorCorrection>, Without<crate::capture::CaptureView>),
    >,
    frame: Res<Frame>,
    pipe: Res<Pipeline>,
    cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    mut ctx: RenderContext,
) {
    // Both variants must be ready before a change to MSAA can take effect.
    let (camera, depth, msaa, resolution) = view.into_inner();
    let (descriptor, id) = &pipe.variants[(msaa.samples() > 1) as usize];
    let pipeline = cache.get_compute_pipeline(*id);
    frame.ready.store(pipe.variants.iter().all(|(_, id)| cache.get_compute_pipeline(*id).is_some()), Ordering::Relaxed);
    if frame.jobs.is_empty() {
        return;
    }
    let (Some(pipeline), Some(noise)) = (pipeline, images.get(&frame.noise)) else { return };
    let device = ctx.render_device().clone();
    // A reduced solids pass only uses the upper left of the depth texture.
    // Never reject gas behind depth from a different part of the window.
    let size = match Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution) {
        Some(v) if v.physical_position == UVec2::ZERO => v.physical_size,
        Some(_) => UVec2::ZERO,
        None => UVec2::new(depth.texture().width(), depth.texture().height()),
    };
    let depth = depth.texture().create_view(&TextureViewDescriptor { aspect: TextureAspect::DepthOnly, ..default() });
    let layout = cache.get_bind_group_layout(descriptor);
    let diag = ctx.diagnostic_recorder();
    let diag = diag.as_deref();
    let span = diag.time_span(ctx.command_encoder(), "nebula_grid");
    for (u, handle) in &frame.jobs {
        let Some(grid) = images.get(handle) else { continue };
        let mut bytes = encase::UniformBuffer::new(Vec::<u8>::new());
        let mut params = *u;
        params.right.w = size.x as f32;
        params.up.w = size.y as f32;
        bytes.write(&params).expect("nebula uniform layout");
        let buffer = device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("nebula_view"), contents: bytes.as_ref(), usage: BufferUsages::UNIFORM,
        });
        let group = device.create_bind_group("nebula_grid", &layout, &BindGroupEntries::sequential((
            buffer.as_entire_binding(), &noise.texture_view, &noise.sampler, &grid.texture_view, &depth,
        )));
        let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
            label: Some("nebula_grid"), timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(grid.texture.width().div_ceil(8), grid.texture.height().div_ceil(8), 1);
    }
    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_direct_and_grid_pipelines_share_one_uniform() {
        use crate::shader_text::{assert_same_record, shader, source};
        assert_same_record(
            &source("nebula_raymarch.rs"), "RaymarchParams", &shader("galaxy_nebula_raymarch.wesl"), "Vol",
            &[("FLOAT_SLOTS", super::super::FLOAT_SLOTS)], &[],
        );
    }

    #[test]
    fn grid_keeps_the_edges_and_respects_native_quality() {
        assert_eq!(grid_size(UVec2::new(3441, 1441), 0.5, 2048), Some(UVec2::new(1721, 721)));
        assert_eq!(grid_size(UVec2::new(3440, 1440), 1.0, 8192), None);
        assert_eq!(grid_size(UVec2::new(1024, 512), 0.5, 8192), None);
        assert_eq!(grid_size(UVec2::ZERO, 0.5, 8192), None);
        assert_eq!(grid_size(UVec2::new(3840, 2160), 0.5, 1024), None);
        assert_eq!(grid_size(UVec2::new(3840, 2160), 0.5, 2048), Some(UVec2::new(1920, 1080)));
        assert_eq!(grid_size(UVec2::new(3840, 2160), 0.99999, 8192), None);
        assert_eq!(grid_size(UVec2::new(7680, 4320), 0.75, 24576), None);
    }
}
