//! Universe Sandbox's black-hole lens in place of a thrown black hole's body (port guide §9.2 row 15; the decompile's
//! `docs/systems/rendering-stars/compact-objects.md` §3.1, §3.2, §5.1; the spec's "Look" row for a black hole): black
//! inside its radius, the picture pulled in out to 4 radii, no disc, no glow, no light. The shader is
//! `assets/shaders/usim/lens.wesl`.
//!
//! The main world turns this frame's thrown black holes of [`ThrownBodies`] into US's `BlackHoleStruct` records, farthest
//! first (`BlackHoleRenderSystem.cs:42, :98`), each at least 2 px in radius (`Tweakables.BlackHoleMinPixelSize`, which
//! also stands in for US's 2-px dot, `SRP/BlackHole`, §5.2: below it the lens's black core is that dot), in one
//! [`LensFrame`] the render world copies; with none it writes nothing. The render world draws one full-screen triangle
//! over the HDR scene AFTER `se_bloom`, before the exposure's tone mapping (ours: US runs it before its
//! post-processing, `BeforeRenderingPostProcessing`, but this engine's bloom has no threshold and spread the bright
//! scene into a small hole's disc: at 31 radii its centre was (39, 50, 65) where the spec says black), reading the scene
//! through the view's post-process copy and the scene's depth. US's three slips are fixed behind `tune::LENS_FROM_WITHIN`,
//! `LENS_DEPTH` and `LENS_PULL_AT_HOLE` (compact-objects §5.1, lines 266-277; `lens.wesl`). Its uniform and record
//! buffer are made at start (`tune::LENS_POOL`), its pipelines (both depth kinds) queued then, its two bind groups (one
//! per side of the post-process copy) and the depth's made once and kept; nothing per hole or per frame. With no thrown
//! black hole nothing is written and the pass does not run.

use std::sync::Arc;

use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_resource::binding_types::{storage_buffer_read_only_sized, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ExtractedView, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bytemuck::{Pod, Zeroable};

use super::bridge::ThrownBodies;
use super::fragments::gpu::{HDR_FORMAT, MainView, buffer, view_frame};
use super::fragments::inverse_screen_height;
use super::tune;
use crate::camera::{FlyCamera, MainCamera};
use crate::universe::ScaledSpace;

/// `Tweakables.BlackHoleMinPixelSize` (compact-objects.md §3.2): a hole is never drawn smaller than this, in US's pixel
/// rule (`TransformToRenderSpaceSystem.UpdateBody` :71-138).
const MIN_PIXELS: f64 = 2.0;

/// US's `BlackHoleStruct` (48 bytes, compact-objects.md §3.1; `Hole` in `usim/lens.wesl`, a test reads both files).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Hole {
    /// xyz camera-relative render space, w `TransformedRadius` (render units).
    pub position: [f32; 4],
    /// The horizon's colour (US's default, black; alpha ignored).
    pub color: [f32; 4],
    /// `DataA`: read by no shader.
    pub data_a: [f32; 4],
}

/// This frame's holes, farthest first, as the render world copies them.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct LensFrame {
    pub holes: Arc<Vec<Hole>>,
}

/// A hole's record for a black hole `delta_m` from the camera of radius `radius_m`, at far-space factor `k`, with US's
/// `HFoV / Screen.height` `inverse_height`.
fn hole(delta_m: bevy::math::DVec3, radius_m: f64, k: f64, inverse_height: f64) -> Hole {
    let delta = delta_m * k;
    let r = (radius_m * k).max(MIN_PIXELS * inverse_height * delta.length());
    Hole { position: delta.as_vec3().extend(r as f32).to_array(), color: [0.0; 4], data_a: [0.0; 4] }
}

/// The holes in US's order (farthest first), the nearest `cap` kept.
fn arrange(mut holes: Vec<Hole>, cap: usize) -> Vec<Hole> {
    let dist = |h: &Hole| Vec3::from_slice(&h.position[..3]).length();
    holes.sort_by(|a, b| dist(b).total_cmp(&dist(a)));
    let over = holes.len().saturating_sub(cap);
    holes.drain(..over);
    holes
}

/// Builds this frame's [`LensFrame`]; writes nothing while there is no thrown black hole (only the frame that empties it).
pub(super) fn build_frame(
    bodies: Res<ThrownBodies>,
    mut frame: ResMut<LensFrame>,
    cam: Res<FlyCamera>,
    space: Res<ScaledSpace>,
    windows: Query<&Window>,
    projections: Query<&Projection, With<MainCamera>>,
) {
    if !bodies.0.iter().any(|b| b.black_hole) {
        if !frame.holes.is_empty() {
            *frame = LensFrame::default();
        }
        return;
    }
    let inverse_height = inverse_screen_height(&windows, &projections);
    let holes = bodies
        .0
        .iter()
        .filter(|b| b.black_hole)
        .map(|b| {
            let delta = b.pos.delta_m(cam.pos);
            hole(delta, b.radius_m, space.factor(delta.length()), inverse_height)
        })
        .collect();
    *frame = LensFrame { holes: Arc::new(arrange(holes, tune::LENS_POOL)) };
}

/// The frame's values (`usim/lens.wesl` `LensFrameGpu`; a test reads both files).
#[derive(Clone, Copy, Default, ShaderType)]
struct LensFrameGpu {
    world_from_clip: Mat4,
    clip_from_world: Mat4,
    view_from_world: Mat4,
    /// xyz the camera in render space; w the number of holes.
    camera: Vec4,
    /// The fixes of US's slips, 1 on: `tune::LENS_FROM_WITHIN`, `LENS_DEPTH`, `LENS_PULL_AT_HOLE`; w 0.
    fix: Vec4,
    /// xy the scene depth's drawn size (the solids' corner, px).
    depth: Vec4,
}

/// The switches as the shader takes them.
fn fixes() -> Vec4 {
    let on = |b: bool| if b { 1.0 } else { 0.0 };
    Vec4::new(on(tune::LENS_FROM_WITHIN), on(tune::LENS_DEPTH), on(tune::LENS_PULL_AT_HOLE), 0.0)
}

pub(super) fn build(app: &mut App) {
    app.init_resource::<LensFrame>().add_plugins(ExtractResourcePlugin::<LensFrame>::default());
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app.add_systems(RenderStartup, init_gpu).add_systems(Render, prepare.in_set(RenderSystems::PrepareResources)).add_systems(
        Core3d,
        lens_pass.in_set(Core3dSystems::PostProcess).after(crate::bloom::SeBloomSet).before(tonemapping).run_if(lens_wanted),
    );
}

#[derive(Resource)]
struct LensGpu {
    frame: Buffer,
    holes: Buffer,
    layout: BindGroupLayoutDescriptor,
    /// The scene depth's, [no MSAA, MSAA].
    depth_layouts: [BindGroupLayoutDescriptor; 2],
    pipelines: [CachedRenderPipelineId; 2],
    /// The bind groups for the two sides of the view's post-process copy, by the source's view.
    groups: [Option<(TextureViewId, BindGroup)>; 2],
    /// The scene depth's bind group: the texture and MSAA it was made for.
    depth: Option<(TextureId, usize, BindGroup)>,
    /// This frame's holes.
    count: u32,
}

fn init_gpu(mut commands: Commands, device: Res<RenderDevice>, assets: Res<AssetServer>, cache: Res<PipelineCache>, fullscreen: Res<FullscreenShader>) {
    let layout = BindGroupLayoutDescriptor::new(
        "throw_lens",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<LensFrameGpu>(false),
                storage_buffer_read_only_sized(false, std::num::NonZero::new(size_of::<Hole>() as u64)),
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
        ),
    );
    let depth_layouts = [false, true].map(|msaa| {
        BindGroupLayoutDescriptor::new(
            "throw_lens_depth",
            &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, if msaa { texture_depth_2d_multisampled() } else { texture_depth_2d() }),
        )
    });
    let shader: Handle<Shader> = assets.load("shaders/usim/lens.wesl");
    // US's state: Blend One Zero (the pixel replaced), no depth, no culling.
    let pipelines = [0, 1].map(|m| {
        cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("throw_lens".into()),
            layout: vec![layout.clone(), depth_layouts[m].clone()],
            vertex: fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: shader.clone(),
                shader_defs: vec![["NO_MSAA", "MSAA"][m].into()],
                entry_point: Some("fragment".into()),
                targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend: None, write_mask: ColorWrites::ALL })],
                ..default()
            }),
            ..default()
        })
    });
    commands.insert_resource(LensGpu {
        frame: buffer(&device, "throw_lens_frame", LensFrameGpu::min_size().get(), BufferUsages::UNIFORM | BufferUsages::COPY_DST),
        holes: buffer(&device, "throw_lens_holes", (tune::LENS_POOL * size_of::<Hole>()) as u64, BufferUsages::STORAGE | BufferUsages::COPY_DST),
        layout,
        depth_layouts,
        pipelines,
        groups: [None, None],
        depth: None,
        count: 0,
    });
}

#[allow(clippy::type_complexity)]
fn prepare(
    mut gpu: ResMut<LensGpu>,
    frame: Option<Res<LensFrame>>,
    queue: Res<RenderQueue>,
    views: Query<(&ExtractedView, &ExtractedCamera, Option<&MainPassResolutionOverride>), MainView>,
) {
    gpu.count = 0;
    let (Some(frame), Some((view, camera, low))) = (frame.filter(|f| !f.holes.is_empty()), views.iter().next()) else { return };
    let Some(full) = camera.physical_viewport_size.filter(|s| s.x > 0 && s.y > 0) else { return };
    // The depth is drawn at the solids' size in its corner (`render_scale.rs`).
    let solid = low.map_or(full, |l| l.0.min(full)).max(UVec2::ONE);
    let n = frame.holes.len().min(tune::LENS_POOL);
    queue.write_buffer(&gpu.holes, 0, bytemuck::cast_slice(&frame.holes[..n]));
    let (clip_from_world, cam) = view_frame(view);
    let f = LensFrameGpu {
        world_from_clip: clip_from_world.inverse(),
        clip_from_world,
        view_from_world: view.world_from_view.to_matrix().inverse(),
        camera: cam.truncate().extend(n as f32),
        fix: fixes(),
        depth: solid.as_vec2().extend(0.0).extend(0.0),
    };
    let mut bytes = encase::UniformBuffer::new(Vec::<u8>::new());
    if bytes.write(&f).is_err() {
        return;
    }
    queue.write_buffer(&gpu.frame, 0, bytes.as_ref());
    gpu.count = n as u32;
}

fn lens_wanted(gpu: Res<LensGpu>) -> bool {
    gpu.count > 0
}

/// The lens over the whole bloomed scene: read through the post-process copy and the scene's depth, written to the copy's
/// other side.
fn lens_pass(view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, &Msaa), MainView>, mut gpu: ResMut<LensGpu>, cache: Res<PipelineCache>, mut ctx: RenderContext) {
    let (target, depth, msaa) = view.into_inner();
    let m = (msaa.samples() > 1) as usize;
    let Some(pipeline) = cache.get_render_pipeline(gpu.pipelines[m]) else { return };
    if target.main_texture_format() != HDR_FORMAT {
        return;
    }
    let gpu = &mut *gpu;
    let texture = depth.texture();
    if gpu.depth.as_ref().is_none_or(|d| d.0 != texture.id() || d.1 != m) {
        let view = texture.create_view(&TextureViewDescriptor { aspect: TextureAspect::DepthOnly, ..default() });
        let group = ctx.render_device().create_bind_group("throw_lens_depth", &cache.get_bind_group_layout(&gpu.depth_layouts[m]), &BindGroupEntries::single(&view));
        gpu.depth = Some((texture.id(), m, group));
    }
    let post = target.post_process_write();
    let id = post.source.id();
    let slot = match gpu.groups.iter().position(|g| g.as_ref().is_some_and(|g| g.0 == id)) {
        Some(i) => i,
        None => {
            // (A view resized: both sides are new; the first free slot, else the older one.)
            let i = gpu.groups.iter().position(Option::is_none).unwrap_or(0);
            let group = ctx.render_device().create_bind_group(
                "throw_lens",
                &cache.get_bind_group_layout(&gpu.layout),
                &BindGroupEntries::sequential((gpu.frame.as_entire_binding(), gpu.holes.as_entire_binding(), post.source)),
            );
            if gpu.groups.iter().all(Option::is_some) {
                gpu.groups = [None, None];
            }
            gpu.groups[i] = Some((id, group));
            i
        }
    };
    let (Some((_, group)), Some((_, _, depth_group))) = (gpu.groups[slot].as_ref(), gpu.depth.as_ref()) else { return };
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "throw_lens");
    let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("throw_lens"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: post.destination,
            depth_slice: None,
            resolve_target: None,
            // (Every pixel is written.)
            ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.set_bind_group(1, depth_group, &[]);
    pass.draw(0..3, 0..1);
    drop(pass);
    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use bevy::math::DVec3;

    use super::*;
    use crate::shader_text::{assert_same_bytes, assert_same_record, shader, source};

    /// The record is US's 48 bytes and the shader's; the frame's uniform field for field.
    #[test]
    fn the_lens_records_are_the_shaders() {
        assert_eq!(assert_same_bytes(&source("throw/lens.rs"), "Hole", &shader("usim/lens.wesl"), "Hole", &[]), 48);
        assert_same_record(&source("throw/lens.rs"), "LensFrameGpu", &shader("usim/lens.wesl"), "LensFrameGpu", &[], &[]);
    }

    /// A hole is its true radius near, 2 px far (US's minimum); the farthest come first and the nearest are kept.
    #[test]
    fn holes_follow_us_size_and_order() {
        let inv = (22.5f64.to_radians()).tan() / 1080.0;
        // 14.8 km at 100 radii: its true radius (about 7 px at 1080 lines).
        let near = hole(DVec3::new(0.0, 0.0, -1.48e6), 1.48e4, 1.0, inv);
        assert_eq!(near.position[3], 1.48e4);
        // From 1,000,000 km: 2 px.
        let far = hole(DVec3::new(0.0, 0.0, -1.0e9), 1.48e4, 1.0, inv);
        assert!((f64::from(far.position[3]) - 2.0 * inv * 1.0e9).abs() < 1.0);
        let at = |z: f32| Hole { position: [0.0, 0.0, z, 1.0], ..Default::default() };
        let order = arrange(vec![at(-5.0), at(-50.0), at(-1.0), at(-20.0)], 3);
        assert_eq!(order.iter().map(|h| h.position[2]).collect::<Vec<_>>(), [-20.0, -5.0, -1.0]);
    }
}
