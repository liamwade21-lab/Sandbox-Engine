//! The render world's side: the kernels' pipelines, the frame's jobs run in the render graph, readbacks mapped after
//! the submit.

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use bevy::prelude::*;
use bevy::render::Extract;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::shader::ShaderCacheError;
use se_core::usim::surface::Kernel;

use super::super::draw::RockAssets;
use super::draw_gpu::{self, DrawAssets, DrawPass, DrawPipes, DrawStarted};
use super::executor::{Executor, Run};
use super::readback::{self, Pending};
use super::{atlas, kernels};
use super::{Failures, GroupCount, InboxRes, KernelShaders, KernelState, KernelStatus, Message, Outbox, SurfaceAtlases, SurfaceViews, WalkInboxRes, Work, walk};

/// The render world's side.
#[derive(Resource, Default)]
pub(super) struct RenderSurface {
    exec: Executor,
    works: Vec<Box<Work>>,
    pending: Vec<Pending>,
    kernels: Option<kernels::Kernels>,
    queued: Vec<(Option<Kernel>, CachedComputePipelineId, BindGroupLayoutDescriptor)>,
    done: bool,
    /// The draw maps' pass (`draw_gpu.rs`): its two pipelines once queued, and whether they failed.
    pub(super) draw: DrawPass,
    draw_queued: Option<(CachedComputePipelineId, CachedComputePipelineId, BindGroupLayoutDescriptor)>,
    draw_failed: bool,
}

/// Queues the draw maps' two pipelines once their shader is here (with the kernels', at start: the first throw
/// compiles nothing); when both are built the pass gets them.
pub(super) fn prepare_draw(assets: Option<Res<DrawAssets>>, cache: Res<PipelineCache>, device: Res<RenderDevice>, mut rs: ResMut<RenderSurface>) {
    if rs.draw.pipes.is_some() || rs.draw_failed {
        return;
    }
    let Some(shader) = assets.and_then(|a| a.shader.clone()) else { return };
    let Some((fill, poles, layout)) = rs.draw_queued.clone() else {
        let layout = draw_gpu::layout();
        let queue = |entry: &'static str| {
            cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some(entry.into()),
                layout: vec![layout.clone()],
                shader: shader.clone(),
                entry_point: Some(entry.into()),
                ..default()
            })
        };
        rs.draw_queued = Some((queue("fill"), queue("poles"), layout));
        return;
    };
    for id in [fill, poles] {
        match cache.get_compute_pipeline_state(id) {
            CachedPipelineState::Err(ShaderCacheError::ShaderNotLoaded(_) | ShaderCacheError::ShaderImportNotYetAvailable) => return,
            CachedPipelineState::Err(e) => {
                error!("throw: surface: the draw maps' pipeline failed: {e}");
                rs.draw_failed = true;
                return;
            }
            _ => {}
        }
    }
    let (Some(f), Some(p)) = (cache.get_compute_pipeline(fill), cache.get_compute_pipeline(poles)) else { return };
    rs.draw.pipes = Some(DrawPipes::new(&device, f.clone(), p.clone(), cache.get_bind_group_layout(&layout)));
    info!("throw: surface: the draw maps' pass is built");
}

/// Queues the pipelines once the shaders are here (only when the grid is on); when every one is built, the executor
/// gets them.
pub(super) fn prepare_kernels(shaders: Option<Res<KernelShaders>>, cache: Res<PipelineCache>, mut rs: ResMut<RenderSurface>, status: Res<KernelStatus>) {
    if rs.done {
        return;
    }
    let Some(shaders) = shaders.filter(|s| !s.0.is_empty()) else { return };
    if rs.queued.is_empty() {
        for (kernel, handle) in &shaders.0 {
            let def = match kernel {
                Some(k) => kernels::kernel_def(*k).expect("every kernel has a definition"),
                None => &kernels::CLEAR_MAP,
            };
            let layout = BindGroupLayoutDescriptor::new(def.file, &kernels::layout_entries(def));
            let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some(def.entry.into()),
                layout: vec![layout.clone()],
                shader: handle.clone(),
                entry_point: Some(def.entry.into()),
                ..default()
            });
            rs.queued.push((*kernel, id, layout));
        }
        return;
    }
    let mut pipes = HashMap::new();
    let mut clear = None;
    for (kernel, id, layout) in &rs.queued {
        match cache.get_compute_pipeline_state(*id) {
            CachedPipelineState::Err(ShaderCacheError::ShaderNotLoaded(_) | ShaderCacheError::ShaderImportNotYetAvailable) => return,
            CachedPipelineState::Err(e) => {
                let line = format!("{kernel:?}: {e}");
                error!("throw: surface: a kernel's pipeline failed: {line}");
                status.set(KernelState::Failed(line));
                rs.done = true;
                return;
            }
            _ => {}
        }
        let Some(pipeline) = cache.get_compute_pipeline(*id) else { return };
        let pipe = kernels::Pipe { pipeline: pipeline.clone(), layout: cache.get_bind_group_layout(layout) };
        match kernel {
            Some(k) => {
                pipes.insert(*k, pipe);
            }
            None => clear = Some(pipe),
        }
    }
    let Some(clear) = clear else { return };
    rs.kernels = Some(kernels::Kernels { pipes, clear });
    rs.done = true;
    status.set(KernelState::Ready);
    info!("throw: surface: {} kernels built", rs.queued.len());
}

pub(super) fn extract_work(outbox: Extract<Res<Outbox>>, mut rs: ResMut<RenderSurface>, mut atlases: ResMut<SurfaceAtlases>) {
    let messages = match outbox.0.lock() {
        Ok(mut m) if !m.is_empty() => std::mem::take(&mut *m),
        _ => return,
    };
    for m in messages {
        match m {
            Message::Work(w) => rs.works.push(w),
            Message::Released(t) => {
                atlases.maps.remove(&t);
            }
        }
    }
}

/// Runs the frame's jobs of every collision, in the order they came (each job as `kernels::expand` splits it).
pub(super) fn run_jobs(
    mut ctx: RenderContext,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut rs: ResMut<RenderSurface>,
    mut atlases: ResMut<SurfaceAtlases>,
    failures: Res<Failures>,
    groups: Res<GroupCount>,
    (images, draw_assets, started, rocks): (Res<RenderAssets<GpuImage>>, Option<Res<DrawAssets>>, Res<DrawStarted>, Option<Res<RockAssets>>),
) {
    if rs.works.is_empty() {
        return;
    }
    let RenderSurface { exec, works, pending, kernels, draw, .. } = &mut *rs;
    let Some(kernels) = kernels.as_ref() else {
        works.clear();
        return;
    };
    // The shipped height maps `InitializeElevation` binds: the rocks' own array texture, viewed layer by layer.
    if let Some(heights) = rocks.as_deref().and_then(|r| images.get(&r.heights)) {
        exec.set_height_maps(&heights.texture);
    }
    let mut works = std::mem::take(works);
    for w in works.iter_mut() {
        w.jobs = std::mem::take(&mut w.jobs).into_iter().flat_map(kernels::expand).collect();
    }
    // (`SE_PERF` lists the jobs' GPU time as `throw_surface`.)
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "throw_surface");
    let encoder = ctx.command_encoder();
    let mut failed = Vec::new();
    {
        let mut runs: Vec<Run> = works
            .iter_mut()
            .map(|w| Run { atlas: &w.atlas, roles: &mut w.roles, jobs: &w.jobs, set: w.set, generation: w.generation })
            .collect();
        exec.run(&device, &queue, encoder, kernels, &mut runs, pending, &mut failed);
    }
    groups.0.store(exec.cached_groups() + draw.groups(), Ordering::Relaxed);
    groups.1.store(exec.staging.buffers.len(), Ordering::Relaxed);
    for f in &failed {
        error!("throw: surface: set {}: {}", f.set, f.why);
    }
    if !failed.is_empty()
        && let Ok(mut all) = failures.0.lock()
    {
        all.extend(failed);
    }
    for w in works.iter_mut() {
        if let Some((path, origin, size, map)) = w.dump.take() {
            exec.dump(&device, encoder, &w.atlas, &w.roles, (origin, size, map), path, pending);
        }
        let view = |role: usize| w.roles.0.get(role).map(|&t| w.atlas.maps[t].view.clone());
        let phase = atlas::role_of(se_core::usim::surface::Map::PhaseColors, w.atlas.slots).and_then(view);
        if let (Some(datamap), Some(accumulated_phase), Some(phase_colors)) = (view(0), view(4), phase) {
            let normalmap = w.atlas.normal.view.clone();
            atlases.maps.insert(w.target, SurfaceViews { datamap, accumulated_phase, normalmap, phase_colors });
        }
    }
    span.end(ctx.command_encoder());
    // The draw maps of the collisions that asked (`SE_PERF` lists them as `throw_draw_maps`).
    if let Some(assets) = draw_assets.as_deref()
        && works.iter().any(|w| w.draw.is_some())
    {
        let span = diagnostics.time_span(ctx.command_encoder(), "throw_draw_maps");
        let encoder = ctx.command_encoder();
        for w in works.iter().filter(|w| w.draw.is_some()) {
            if let Some(order) = &w.draw {
                draw.run(&device, &queue, encoder, &images, assets, &w.atlas, &w.roles, w.set, w.generation, order, &started);
            }
        }
        span.end(ctx.command_encoder());
    }
    // The CPU copies' windows of the draw maps, after their fill (`walk.rs`).
    if let Some(extent) = draw.pipes.as_ref().map(|p| &p.extent) {
        for w in works.iter().filter(|w| w.walk.is_some()) {
            if let Some(order) = &w.walk {
                walk::encode_copy(&device, ctx.command_encoder(), &images, &mut exec.staging, extent, order, (w.set, w.generation), pending);
            }
        }
    }
}

pub(super) fn map_readbacks(mut rs: ResMut<RenderSurface>, inbox: Res<InboxRes>, walks: Res<WalkInboxRes>) {
    if rs.pending.is_empty() {
        return;
    }
    let pending = std::mem::take(&mut rs.pending);
    readback::map_pending(pending, &rs.exec.staging, &inbox.0, &walks.0);
}
