//! Near water optics. Snapshot lit opaque colour with its linear depth just
//! before the transparent sea. The submerged pass also sees ship hulls,
//! sandbox props and the sky, including pixels without a terrain fragment.
use super::gpu::{Atlas, OceanFrame};
use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::*;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, storage_buffer_sized, texture_2d, texture_2d_array, texture_depth_2d,
    texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::texture::GpuImage;
use bevy::render::view::{ViewDepthStencilTexture, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{RenderApp, RenderStartup};
use crate::volumetric_clouds::{CloudView, CloudsPassSet, HDR_FORMAT};

#[derive(Resource)]
struct Optics {
    passes: [(BindGroupLayoutDescriptor, CachedRenderPipelineId, CachedRenderPipelineId); 2],
    sampler: Sampler,
}

#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub(super) struct WaterColumn;

pub(super) fn install(app: &mut App) {
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render
        .add_systems(RenderStartup, init)
        .add_systems(Core3d, draw::<false>.in_set(Core3dSystems::MainPass)
            .after(main_opaque_pass_3d).before(main_transparent_pass_3d)
            .run_if(|atlas: Option<Res<Atlas>>| atlas.is_some_and(|a| a.snapshot)))
        .add_systems(Core3d, draw::<true>.in_set(Core3dSystems::EarlyPostProcess)
            .in_set(WaterColumn).after(CloudsPassSet).before(crate::render_scale::SolidUpscaleSet)
            .run_if(|atlas: Option<Res<Atlas>>| atlas.is_some_and(|a| a.submerged || a.spume)));
}

fn init(mut commands: Commands, assets: Res<AssetServer>, cache: Res<PipelineCache>,
    fullscreen: Res<FullscreenShader>, device: Res<RenderDevice>) {
    let shader: Handle<Shader> = assets.load("shaders/ocean_optics.wesl");
    let passes = [false, true].map(|msaa| {
        let layout = BindGroupLayoutDescriptor::new("ocean optics",
            &BindGroupLayoutEntries::sequential(ShaderStages::FRAGMENT, (
                uniform_buffer::<ViewUniform>(true),
                storage_buffer_read_only_sized(false, Some(OceanFrame::min_size())),
                if msaa { texture_depth_2d_multisampled() } else { texture_depth_2d() },
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_2d_array(TextureSampleType::Float { filterable: true }),
                storage_buffer_sized(false, BufferSize::new(4)),
            )));
        let def = if msaa { "MSAA" } else { "NO_MSAA" };
        let queue = |entry: &'static str| cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some(format!("ocean_{entry}").into()), layout: vec![layout.clone()],
            vertex: fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: shader.clone(), shader_defs: vec![def.into(), "OCEAN_RANGE".into()], entry_point: Some(entry.into()),
                targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend: None, write_mask: ColorWrites::ALL })],
                ..default()
            }),
            ..default()
        });
        let copy = queue("background");
        let column = queue("submerge");
        (layout, copy, column)
    });
    let sampler = device.create_sampler(&SamplerDescriptor {
        min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, ..default()
    });
    commands.insert_resource(Optics { passes, sampler });
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn draw<const UNDER: bool>(
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, &bevy::render::camera::ExtractedCamera,
        &ViewUniformOffset, &Msaa, Option<&MainPassResolutionOverride>), With<CloudView>>,
    pass: Res<Optics>, atlas: Res<Atlas>, cache: Res<PipelineCache>, uniforms: Res<ViewUniforms>,
    images: Res<RenderAssets<GpuImage>>, buffers: Res<RenderAssets<GpuShaderBuffer>>, mut ctx: RenderContext,
) {
    let (target, depth, camera, offset, msaa, low) = view.into_inner();
    let (layout, copy, column) = &pass.passes[(msaa.samples() > 1) as usize];
    let id = if UNDER { *column } else { *copy };
    let (Some(pipeline), Some(view_binding), Some(records), Some(grid), Some(back)) = (
        cache.get_render_pipeline(id), uniforms.uniforms.binding(), buffers.get(&atlas.state),
        images.get(&atlas.grid), images.get(&atlas.scene)
    ) else { return };
    let Some(nearby) = buffers.get(&atlas.nearby) else { return };
    let Some(size) = low.map(|l| l.0).or(camera.physical_viewport_size) else { return };
    if size.min_element() == 0 || target.main_texture_format() != HDR_FORMAT { return; }
    let depth_view = depth.texture().create_view(&TextureViewDescriptor { aspect: TextureAspect::DepthOnly, ..default() });
    let label = if UNDER { "ocean_volume" } else { "ocean_background" };
    // Only advance the view after every dependency is available.
    let (src, dst, area) = if UNDER {
        let post = target.post_process_write();
        (post.source, post.destination, size)
    } else {
        (target.main_texture_view(), &back.texture_view, UVec2::new(back.texture.width(), back.texture.height()))
    };
    let group = ctx.render_device().create_bind_group(label, &cache.get_bind_group_layout(layout),
        &BindGroupEntries::sequential((view_binding, records.buffer.as_entire_binding(), &depth_view,
            src, &pass.sampler, &grid.texture_view, nearby.buffer.as_entire_binding())));
    let colour = RenderPassColorAttachment {
        view: dst, depth_slice: None, resolve_target: None,
        ops: Operations::default(),
    };
    use bevy::render::diagnostic::RecordDiagnostics;
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), label);
    if !UNDER {
        ctx.command_encoder().clear_buffer(&nearby.buffer, 0, None);
    }
    let mut p = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some(label), color_attachments: &[Some(colour)], depth_stencil_attachment: None,
        timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
    });
    p.set_viewport(0., 0., area.x as f32, area.y as f32, 0., 1.);
    p.set_bind_group(0, &group, &[offset.offset]);
    p.set_pipeline(pipeline);
    p.draw(0..3, 0..1);
    drop(p);
    span.end(ctx.command_encoder());
}
