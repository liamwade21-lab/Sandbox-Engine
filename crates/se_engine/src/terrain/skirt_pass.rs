//! Keep the opaque and mask phases in the same order, but record them on
//! separate encoders for dense terrain. Bevy finishes encoders in parallel.
//! Otherwise one worker validates both the ground and every wall below it
//! while the rest of the render graph waits to submit the frame.

use bevy::camera::{MainPassResolutionOverride, Viewport};
use bevy::core_pipeline::core_3d::{AlphaMask3d, main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::skybox::SkyboxPipelineId;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::batching::gpu_preprocessing::GpuPreprocessingMode;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_phase::{BinnedRenderPhase, ViewBinnedRenderPhases};
use bevy::render::render_resource::{RenderPassDescriptor, StoreOp};
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::view::{ExtractedView, RetainedViewEntity, ViewDepthStencilTexture, ViewTarget};

type Masks = ViewBinnedRenderPhases<AlphaMask3d>;
type MainView = (
    With<crate::color_correction::ColorCorrection>,
    Without<crate::capture::CaptureView>,
    Without<SkyboxPipelineId>,
);

#[derive(Resource, Default)]
struct Saved(Option<(RetainedViewEntity, BinnedRenderPhase<AlphaMask3d>)>);

pub(super) fn build(app: &mut App) {
    if std::env::var_os("SE_TERRAIN_SINGLE_PASS").is_some() {
        return;
    }
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render.init_resource::<Saved>()
        .add_systems(Core3d, split.in_set(Core3dSystems::MainPass).before(main_opaque_pass_3d))
        .add_systems(Core3d, (draw, restore).chain().in_set(Core3dSystems::MainPass)
            .after(main_opaque_pass_3d).before(main_transparent_pass_3d));
}

// The camera driver runs Core3d for one view at a time. Only change the
// phase during that view's main pass. The empty placeholder has no draws
// or batches and never needs GPU preprocessing.
fn split(
    view: ViewQuery<(&ExtractedView, &ExtractedCamera, &ViewTarget, &ViewDepthStencilTexture), MainView>,
    mut phases: ResMut<Masks>,
    mut saved: ResMut<Saved>,
) {
    let key = view.into_inner().0.retained_view_entity;
    let Some(mask) = phases.get(&key) else { return };
    if mask.batchable_meshes.len() + mask.unbatchable_meshes.len() < 128 {
        return;
    }
    saved.0 = phases.remove(&key).map(|phase| (key, phase));
    phases.prepare_for_new_frame(key, GpuPreprocessingMode::None);
}

fn draw(
    world: &World,
    view: ViewQuery<(&ExtractedCamera, &ViewTarget, &ViewDepthStencilTexture, Option<&MainPassResolutionOverride>), MainView>,
    saved: Res<Saved>,
    mut ctx: RenderContext,
) {
    let Some((_, phase)) = &saved.0 else { return };
    let entity = view.entity();
    let (camera, target, depth, resolution) = view.into_inner();
    let diagnostics = ctx.diagnostic_recorder();
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("terrain_skirts"),
        color_attachments: &[Some(target.get_color_attachment())],
        depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.pass_span(&mut pass, "terrain_skirts");
    if let Some(viewport) = Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution) {
        pass.set_camera_viewport(&viewport);
    }
    if let Err(err) = phase.render(&mut pass, world, entity) {
        error!("Terrain mask pass failed: {err:?}");
    }
    span.end(&mut pass);
}

// Keep Bevy's phase cache and draw metadata intact for the next frame.
fn restore(mut phases: ResMut<Masks>, mut saved: ResMut<Saved>) {
    if let Some((key, phase)) = saved.0.take() {
        phases.insert(key, phase);
    }
}
