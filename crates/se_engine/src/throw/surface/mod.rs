//! Throw's surface grid on the GPU (architecture-throw.md B5, task P5b): US's surface maps of a collision (SI §3.2) and
//! the kernels that heat them, dig craters and reduce them for the readbacks. The core (`se_core::usim::surface`) does
//! everything US does on the CPU and lists each frame's GPU jobs; this module runs them.
//!
//! - Main world (the bridge's hook, [`SurfaceHook`]): a collision that starts while the kernels are ready and a set is
//!   free gets a set from the pool (`atlas.rs`) and its world the surface grid at the set's resolution; after each step
//!   its jobs go to the render world with the roles the maps play; arrived readbacks are given back before the next
//!   step; the target's tile is seeded from the game's own terrain (`seed.rs`). A collision that ends gives its set back.
//! - Render world: the jobs run in order (`executor.rs`) in the render graph, readbacks are mapped after the submit
//!   (`readback.rs`); [`SurfaceAtlases`] says which texture is each collision's datamap now (for a drawing task).
//! - `throw selftest` and the ignored GPU tests run the kernels on a small atlas against the worked values
//!   (`selftest.rs`).
//!
//! With no collision nothing is extracted, encoded or mapped.

mod atlas;
mod executor;
mod kernels;
mod readback;
mod seed;
mod selftest;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderAdapter, RenderAdapterInfo, RenderContext, RenderDevice, RenderGraph, RenderQueue};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::shader::{Shader, ShaderCacheError};
use se_core::catalog::ObjectRef;
use se_core::usim::surface::{GpuJob, Kernel};
use se_core::usim::{BodyId, Settings, UsWorld};

use self::atlas::{AtlasSet, DeviceKind, Pool, Roles};
use self::executor::{Executor, Run};
use self::readback::{Inbox, Pending};
use self::seed::SeedJob;
use super::worlds::{Collision, ThrowWorlds};
use crate::system::SystemBody;
use crate::terrain::Terrain;

/// What the main world sends the render world.
enum Message {
    /// A collision's frame of jobs.
    Work(Box<Work>),
    /// A collision ended: its datamap is no longer drawn from.
    Released(ObjectRef),
}

/// One collision's frame of jobs.
struct Work {
    target: ObjectRef,
    set: usize,
    generation: u32,
    atlas: Arc<AtlasSet>,
    /// The roles the maps play at the frame's start (the main world keeps the same bookkeeping).
    roles: Roles,
    jobs: Vec<GpuJob>,
    /// `throw surface dump`: the file, the tile's first texel and size.
    dump: Option<(PathBuf, [u32; 2], [u32; 2])>,
}

#[derive(Resource, Clone, Default)]
struct Outbox(Arc<Mutex<Vec<Message>>>);

/// Whether the kernels' pipelines are built (the render world says).
#[derive(Clone, Debug, Default, PartialEq)]
enum KernelState {
    #[default]
    Building,
    Ready,
    Failed(String),
}

#[derive(Resource, Clone, Default)]
struct KernelStatus(Arc<Mutex<KernelState>>);

impl KernelStatus {
    fn get(&self) -> KernelState {
        self.0.lock().map(|s| s.clone()).unwrap_or(KernelState::Failed("poisoned".into()))
    }

    fn set(&self, s: KernelState) {
        if let Ok(mut v) = self.0.lock() {
            *v = s;
        }
    }
}

#[derive(Resource, Clone, Default)]
struct InboxRes(Inbox);

/// The kernels' shaders, made from the asset files at start-up.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
struct KernelShaders(Vec<(Option<Kernel>, Handle<Shader>)>);

/// How a collision's target tile is seeded.
enum SeedState {
    /// Not seeded by the game (no surface grid, no terrain, or done).
    Idle,
    Sampling(SeedJob),
}

/// One collision's surface.
struct CollisionSurface {
    target: ObjectRef,
    user: u64,
    /// The collision's frame count when last seen (a new collision at the same target starts again at 0).
    frames: u64,
    set: Option<(usize, u32)>,
    roles: Roles,
    status: String,
    target_body: Option<BodyId>,
    seed: SeedState,
    seed_line: String,
    /// Jobs sent, by kernel: run (ported) and skipped (not ported yet).
    ran: BTreeMap<&'static str, u64>,
    skipped: BTreeMap<&'static str, u64>,
    answers: u64,
    failed_answers: u64,
    held_frames: u64,
}

/// The main world's side.
#[derive(Resource)]
pub struct SurfaceGpu {
    /// `Err(why)` when the surface grid is off for every collision (the default; `SE_THROW_SURFACE=1` switches it on).
    enabled: Result<(), String>,
    pool: Pool<Arc<AtlasSet>>,
    collisions: Vec<CollisionSurface>,
    outbox: Outbox,
    inbox: Inbox,
    status: KernelStatus,
    first_res: Option<u32>,
    read_write: Option<bool>,
    next_user: u64,
    /// `throw surface dump FILE [BODY]` waiting for the next frame.
    dump: Option<(PathBuf, Option<String>)>,
}

impl Default for SurfaceGpu {
    fn default() -> Self {
        // Off by default until the rest of the kernels exist (P5c): `SE_THROW_SURFACE=1` switches it on.
        let on = std::env::var("SE_THROW_SURFACE").is_ok_and(|v| v.trim() == "1");
        SurfaceGpu {
            enabled: if on { Ok(()) } else { Err("off (SE_THROW_SURFACE=1 switches it on)".to_string()) },
            pool: Pool::default(),
            collisions: Vec::new(),
            outbox: Outbox::default(),
            inbox: Inbox::default(),
            status: KernelStatus::default(),
            first_res: None,
            read_write: None,
            next_user: 1,
            dump: None,
        }
    }
}

impl SurfaceGpu {
    /// The lines `throw state` adds: the pool and each collision's surface.
    fn state_lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        let kernels = match self.status.get() {
            KernelState::Building => "kernels building".to_string(),
            KernelState::Ready => "kernels ready".to_string(),
            KernelState::Failed(e) => format!("kernels failed: {e}"),
        };
        let sets: Vec<String> = self
            .pool
            .slots
            .iter()
            .enumerate()
            .map(|(i, s)| {
                format!(
                    "set {i}: {}×{} ({:.0} MB), {}",
                    s.res * 2,
                    s.res,
                    s.item.bytes as f64 / 1048576.0,
                    s.user.map_or("free".to_string(), |u| format!("in use (collision {u}, generation {})", s.generation))
                )
            })
            .collect();
        let on = match &self.enabled {
            Ok(()) => "on".to_string(),
            Err(e) => e.clone(),
        };
        out.push(format!("throw: surface: {on}; {kernels}; {} of {} sets made: {}", self.pool.slots.len(), atlas::MAX_SETS, sets.join("; ")));
        for c in &self.collisions {
            let skipped: Vec<String> = c.skipped.iter().map(|(k, n)| format!("{k} {n}")).collect();
            let ran: Vec<String> = c.ran.iter().map(|(k, n)| format!("{k} {n}")).collect();
            out.push(format!(
                "throw: surface of collision {} ({:?}): {}; {}; readbacks answered {} ({} failed); held {} frames for the seed; jobs run: {}; skipped jobs: {}",
                c.user,
                c.target,
                c.status,
                c.seed_line,
                c.answers,
                c.failed_answers,
                c.held_frames,
                ran.join(", "),
                if skipped.is_empty() { "none".to_string() } else { skipped.join(", ") }
            ));
        }
        out
    }

    fn release(&mut self, index: usize) {
        let c = self.collisions.remove(index);
        if c.set.is_some() {
            self.pool.release(c.user);
            if let Ok(mut o) = self.outbox.0.lock() {
                o.push(Message::Released(c.target));
            }
            info!("throw: surface: collision {} at {:?} gives its set back to the pool", c.user, c.target);
        }
        let in_use: Vec<(usize, u32)> = self.collisions.iter().filter_map(|c| c.set).collect();
        self.inbox.retain_users(&in_use);
    }
}

/// Makes `world`'s surface grid run at `res` (before its first step). The core reads the resolution when a world is
/// made, so a world made at another one is made again with the same bodies, which keep their ids (all are still
/// waiting to join).
fn enable_grid(world: &mut UsWorld, res: u32) -> Result<(), String> {
    if world.settings().surface_resolution as u32 != res {
        let settings = Settings { surface_grid: true, surface_resolution: res as i32, ..world.settings().clone() };
        let mut fresh = UsWorld::new(settings, *world.quirks(), world.simulation().target_time_step_per_real_sec);
        let bodies: Vec<(BodyId, se_core::usim::Body)> = world.bodies().map(|(id, b)| (id, b.clone())).collect();
        for (id, b) in bodies {
            let again = fresh.add_body(b).map_err(|e| format!("the world could not be made again: {e}"))?;
            if again != id {
                return Err(format!("the world made again gave body {id:?} the id {again:?}"));
            }
        }
        *world = fresh;
    }
    world.settings_mut().surface_grid = true;
    Ok(())
}

/// The bridge's hook (`bridge.rs` `step_worlds`).
#[derive(SystemParam)]
pub(super) struct SurfaceHook<'w, 's> {
    gpu: ResMut<'w, SurfaceGpu>,
    device: Option<Res<'w, RenderDevice>>,
    queue: Option<Res<'w, RenderQueue>>,
    adapter: Option<Res<'w, RenderAdapter>>,
    adapter_info: Option<Res<'w, RenderAdapterInfo>>,
    terrains: Query<'w, 's, (&'static SystemBody, &'static Terrain)>,
}

impl SurfaceHook<'_, '_> {
    /// Gives back the sets of collisions that ended (every frame, also with no collision left).
    pub(super) fn begin(&mut self, worlds: &ThrowWorlds) {
        while let Some(i) = self.gpu.collisions.iter().position(|c| !worlds.contains(c.target)) {
            self.gpu.release(i);
        }
    }

    /// Before a collision's step: a new collision gets its set; arrived readbacks are given to its world. False while
    /// its world waits for its seed (the world is not stepped; its clock makes the time up afterwards).
    pub(super) fn before_step(&mut self, c: &mut Collision, fixed: bool) -> bool {
        let fresh = c.stats.frames == 0;
        if let Some(i) = self.gpu.collisions.iter().position(|s| s.target == c.target)
            && fresh
            && self.gpu.collisions[i].frames > 0
        {
            self.gpu.release(i);
        }
        if !self.gpu.collisions.iter().any(|s| s.target == c.target) {
            self.start(c, fresh);
        }
        let Some(i) = self.gpu.collisions.iter().position(|s| s.target == c.target) else { return true };
        let Some((set, generation)) = self.gpu.collisions[i].set else { return true };
        for (id, data) in self.gpu.inbox.take_for(set, generation) {
            let s = &mut self.gpu.collisions[i];
            s.answers += 1;
            s.failed_answers += u64::from(data.is_empty());
            if let Err(e) = c.world().give_surface_readback(id, &data) {
                debug!("throw: surface: readback {id:?} not taken: {e}");
            }
        }
        if c.stats.frames >= 1 && matches!(self.gpu.collisions[i].seed, SeedState::Sampling(_)) {
            self.try_seed(i, c, fixed);
            if matches!(self.gpu.collisions[i].seed, SeedState::Sampling(_)) {
                self.gpu.collisions[i].held_frames += 1;
                return false;
            }
        }
        true
    }

    /// After a collision's step: its jobs go to the render world; after its first frame its target is seeded.
    pub(super) fn after_step(&mut self, c: &mut Collision, fixed: bool) {
        let Some(i) = self.gpu.collisions.iter().position(|s| s.target == c.target) else { return };
        self.gpu.collisions[i].frames = c.stats.frames;
        let Some((set, generation)) = self.gpu.collisions[i].set else { return };
        let frame = c.world().take_surface_frame();
        if c.stats.frames == 1 && matches!(self.gpu.collisions[i].seed, SeedState::Sampling(_)) {
            self.try_seed(i, c, fixed);
        }
        let dump = self.dump_request(i, c);
        let slots = self.gpu.pool.get(set).map_or(4, |p| p.item.slots);
        let s = &mut self.gpu.collisions[i];
        let roles = s.roles.clone();
        for job in &frame.jobs {
            let counts = if kernels::kernel_def(job.kernel).is_some() { &mut s.ran } else { &mut s.skipped };
            *counts.entry(job.kernel.kernel_name()).or_default() += 1;
            if let Some((a, b)) = job.swap_after
                && executor::swaps(job.kernel)
            {
                s.roles.swap(a, b, slots);
            }
        }
        if frame.jobs.is_empty() && dump.is_none() {
            return;
        }
        let Some(atlas) = self.gpu.pool.get(set).map(|p| p.item.clone()) else { return };
        let work = Work { target: c.target, set, generation, atlas, roles, jobs: frame.jobs, dump };
        if let Ok(mut o) = self.gpu.outbox.0.lock() {
            o.push(Message::Work(Box::new(work)));
        }
    }

    /// A new collision: a set if one can be had (only before its world's first step), and its seed started.
    fn start(&mut self, c: &mut Collision, fresh: bool) {
        let user = self.gpu.next_user;
        self.gpu.next_user += 1;
        let mut s = CollisionSurface {
            target: c.target,
            user,
            frames: c.stats.frames,
            set: None,
            roles: Roles::identity(4),
            status: String::new(),
            target_body: None,
            seed: SeedState::Idle,
            seed_line: "not seeded by the game".to_string(),
            ran: BTreeMap::new(),
            skipped: BTreeMap::new(),
            answers: 0,
            failed_answers: 0,
            held_frames: 0,
        };
        let got = if fresh { self.grid_for(c, user) } else { Err("the collision started before the surface could run".to_string()) };
        match got {
            Ok((set, generation, res, made)) => {
                let atlas = &self.gpu.pool.slots[set].item;
                s.roles = Roles::identity(atlas.slots);
                s.set = Some((set, generation));
                s.status = format!("set {set} ({}×{res}, {})", res * 2, if made { "made now" } else { "reused: no texture made" });
                let ids: Vec<BodyId> = c.world().bodies().map(|(id, _)| id).collect();
                s.target_body = ids.into_iter().find(|&id| c.label(id) == c.name);
                // The seed is sampled for the tile of a 2×2 grid (two bodies with a surface: the target and the rock);
                // a later throw that makes the grid bigger before the seed lands samples again.
                match self.terrains.iter().find(|(b, _)| b.obj == c.target) {
                    Some((_, t)) => {
                        s.seed = SeedState::Sampling(SeedJob::start(t.ground_sampler(), [res, res / 2]));
                        s.seed_line = "seed being sampled from the terrain".to_string();
                    }
                    None => s.seed_line = "no terrain: US's own elevation seeding".to_string(),
                }
                info!("throw: surface: {}'s collision {user} runs the surface grid on {}", c.name, s.status);
            }
            Err(e) => {
                s.status = format!("no surface grid: {e}");
                info!("throw: surface: {}'s collision {user} runs without a surface grid: {e}", c.name);
            }
        }
        self.gpu.collisions.push(s);
    }

    /// A set for a new collision and its world switched to the grid: (set, generation, resolution, made now).
    fn grid_for(&mut self, c: &mut Collision, user: u64) -> Result<(usize, u32, u32, bool), String> {
        self.gpu.enabled.clone()?;
        match self.gpu.status.get() {
            KernelState::Ready => {}
            KernelState::Building => return Err("the kernels are still being built".to_string()),
            KernelState::Failed(e) => return Err(format!("the kernels failed: {e}")),
        }
        let (Some(device), Some(queue)) = (self.device.as_deref(), self.queue.as_deref()) else { return Err("no GPU".to_string()) };
        let read_write = *self.gpu.read_write.get_or_insert_with(|| {
            let ok = |f| self.adapter.as_ref().is_some_and(|a| a.get_texture_format_features(f).flags.contains(TextureFormatFeatureFlags::STORAGE_READ_WRITE));
            let rw = ok(TextureFormat::Rgba32Float) && ok(TextureFormat::R32Float);
            info!("throw: surface: the GPU {} read and write RGBA32F and R32F storage textures in place", if rw { "can" } else { "cannot" });
            rw
        });
        let first = *self.gpu.first_res.get_or_insert_with(|| {
            let kind = match self.adapter_info.as_ref().map(|i| format!("{:?}", i.device_type)) {
                Some(t) if t.contains("Discrete") => DeviceKind::Discrete,
                Some(t) if t.contains("Integrated") => DeviceKind::Integrated,
                _ => DeviceKind::Other,
            };
            let res = atlas::first_resolution(kind, device.limits().max_texture_dimension_2d, std::env::var("SE_THROW_SURFACE_RES").ok().as_deref());
            info!("throw: surface: a {kind:?} GPU: the first set is {}×{res}, the others {}×{}", res * 2, atlas::set_resolution(1, res) * 2, atlas::set_resolution(1, res));
            res
        });
        let slots = match c.world().settings().surface_material_slots {
            s if s <= 0 => 4,
            s => s as u32,
        };
        if slots > 4 {
            return Err(format!("{slots} material slots (this game makes 4)"));
        }
        let (set, generation, made) = self.gpu.pool.acquire(user, |i| {
            let res = atlas::set_resolution(i, first);
            let t0 = std::time::Instant::now();
            let made = atlas::make_set(device, queue, res, slots, read_write)?;
            info!(
                "throw: surface: set {i} made: {}×{res}, {:.0} MB of video memory, in {:.1} ms",
                res * 2,
                made.bytes as f64 / 1048576.0,
                t0.elapsed().as_secs_f64() * 1000.0
            );
            Ok((Arc::new(made), res))
        })?;
        let res = self.gpu.pool.slots[set].res;
        if !made {
            info!("throw: surface: set {set} ({}×{res}) reused from the pool: no texture made", res * 2);
        }
        if let Err(e) = enable_grid(c.world(), res) {
            self.gpu.pool.release(user);
            return Err(e);
        }
        Ok((set, generation, res, made))
    }

    /// Seeds the target when its seed is ready (or at once, waiting for it, in a test run's fixed frames, so runs
    /// repeat), at the grid's tile size (the core takes it once the body has its `Surface`, before its seeding frame);
    /// a seed sampled for another tile size is sampled again.
    fn try_seed(&mut self, i: usize, c: &mut Collision, fixed: bool) {
        let s = &mut self.gpu.collisions[i];
        let SeedState::Sampling(job) = &s.seed else { return };
        if !fixed && !job.ready() {
            return;
        }
        let Some(id) = s.target_body else {
            s.seed = SeedState::Idle;
            s.seed_line = "not seeded: the target's body was not found".to_string();
            return;
        };
        let atlas = c.world().surface_atlas();
        let Some(surface) = c.world().body(id).and_then(|b| b.surface) else {
            s.seed = SeedState::Idle;
            s.seed_line = "not seeded: the target has no surface".to_string();
            return;
        };
        if job.size != atlas.tile_size {
            if let Some((_, t)) = self.terrains.iter().find(|(b, _)| b.obj == c.target) {
                s.seed = SeedState::Sampling(SeedJob::start(t.ground_sampler(), atlas.tile_size));
                s.seed_line = format!("sampled again for a {:?} tile", atlas.tile_size);
            }
            return;
        }
        let SeedState::Sampling(job) = std::mem::replace(&mut s.seed, SeedState::Idle) else { return };
        let er = f64::from(surface.elevation_range);
        s.seed_line = match job.finish(er) {
            Ok((seed, r)) => {
                let (base, sea) = (seed.base_m, seed.sea_level_m);
                match c.world().seed_surface(id, seed) {
                    Ok(()) => format!(
                        "seeded from the terrain at {:?}: ground {:.0}..{:.0} m, datum {base:.0} m, sea {}, elevation range {er:.0} m, \
                         {} texels unloaded, {} clamped",
                        atlas.tile_size,
                        r.lowest_m,
                        r.highest_m,
                        sea.map_or("none".to_string(), |v| format!("{v:.0} m")),
                        r.missing,
                        r.clamped
                    ),
                    Err(e) => format!("not seeded: {e}"),
                }
            }
            Err(e) => format!("not seeded: {e}"),
        };
        info!("throw: surface: {}: {}", c.name, s.seed_line);
    }

    /// `throw surface dump`'s copy of the target's datamap tile, for this collision if it is the one asked for.
    fn dump_request(&mut self, i: usize, c: &mut Collision) -> Option<(PathBuf, [u32; 2], [u32; 2])> {
        let (path, body) = self.gpu.dump.clone()?;
        if body.as_deref().is_some_and(|b| !b.eq_ignore_ascii_case(&c.name)) {
            return None;
        }
        self.gpu.dump = None;
        let id = self.gpu.collisions[i].target_body?;
        let atlas = c.world().surface_atlas();
        let Some(&(_, a)) = atlas.tiles.iter().find(|t| t.0 == id) else {
            warn!("throw: surface dump: {} has no tile", c.name);
            return None;
        };
        let (g, ts) = (atlas.grid_size as i32, atlas.tile_size);
        let origin = [(a % g) as u32 * ts[0], (a / g) as u32 * ts[1]];
        info!("throw: surface dump: {}'s tile {a} (grid {g}, at {origin:?}, {ts:?}) to {}", c.name, path.display());
        Some((path, origin, ts))
    }
}

/// The render world's side.
#[derive(Resource, Default)]
struct RenderSurface {
    exec: Executor,
    works: Vec<Box<Work>>,
    pending: Vec<Pending>,
    kernels: Option<kernels::Kernels>,
    queued: Vec<(Option<Kernel>, CachedComputePipelineId, BindGroupLayoutDescriptor)>,
    done: bool,
}

/// Each collision's datamap as the render world has it now (the texture playing the role after its last frame ran),
/// for drawing the surface (a later task).
#[derive(Resource, Default)]
pub struct SurfaceAtlases {
    datamaps: HashMap<ObjectRef, TextureView>,
}

impl SurfaceAtlases {
    /// The datamap of the collision at `target` (RGBA32F: x sea-level temperature K, y elevation / ER, z displacement
    /// / ER, w crater mark; SI §3.2), if it has a surface grid.
    #[allow(dead_code)] // (read by the surface's drawing, a later task)
    pub fn datamap(&self, target: ObjectRef) -> Option<&TextureView> {
        self.datamaps.get(&target)
    }
}

/// Wires the surface grid into the app (called from `ThrowPlugin`).
pub(super) fn build(app: &mut App) {
    let gpu = SurfaceGpu::default();
    let (outbox, inbox, status) = (gpu.outbox.clone(), InboxRes(gpu.inbox.clone()), gpu.status.clone());
    app.insert_resource(gpu)
        // (The render world's extract reads it from the main world.)
        .insert_resource(outbox.clone())
        .init_resource::<KernelShaders>()
        .add_plugins(ExtractResourcePlugin::<KernelShaders>::default())
        .add_systems(Startup, load_shaders);
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .insert_resource(outbox)
        .insert_resource(inbox)
        .insert_resource(status)
        .init_resource::<RenderSurface>()
        .init_resource::<SurfaceAtlases>()
        .add_systems(ExtractSchedule, extract_work)
        .add_systems(Render, prepare_kernels.in_set(RenderSystems::PrepareResources))
        .add_systems(Render, map_readbacks.in_set(RenderSystems::Cleanup))
        .add_systems(RenderGraph, run_jobs);
}

/// The kernels' shaders from the asset files (each file composed with its imports once).
fn load_shaders(mut shaders: ResMut<Assets<Shader>>, mut out: ResMut<KernelShaders>, gpu: Res<SurfaceGpu>) {
    let mut by_file: HashMap<&str, Handle<Shader>> = HashMap::new();
    for (kernel, def) in kernels::all_defs() {
        let handle = match by_file.get(def.file) {
            Some(h) => h.clone(),
            None => match kernels::compose(&kernels::read_asset, def.file) {
                Ok(source) => {
                    let h = shaders.add(Shader::from_wgsl(source, format!("{}/{}", kernels::SHADER_DIR, def.file)));
                    by_file.insert(def.file, h.clone());
                    h
                }
                Err(e) => {
                    error!("throw: surface: {e}");
                    gpu.status.set(KernelState::Failed(e));
                    return;
                }
            },
        };
        out.0.push((kernel, handle));
    }
}

/// Queues the pipelines once the shaders are here; when every one is built, the executor gets them.
fn prepare_kernels(shaders: Option<Res<KernelShaders>>, cache: Res<PipelineCache>, mut rs: ResMut<RenderSurface>, status: Res<KernelStatus>) {
    if rs.done {
        return;
    }
    let Some(shaders) = shaders.filter(|s| !s.0.is_empty()) else { return };
    if rs.queued.is_empty() {
        for (kernel, handle) in &shaders.0 {
            let def = match kernel {
                Some(k) => kernels::kernel_def(*k).expect("a ported kernel"),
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

fn extract_work(outbox: Extract<Res<Outbox>>, mut rs: ResMut<RenderSurface>, mut atlases: ResMut<SurfaceAtlases>) {
    let messages = match outbox.0.lock() {
        Ok(mut m) if !m.is_empty() => std::mem::take(&mut *m),
        _ => return,
    };
    for m in messages {
        match m {
            Message::Work(w) => rs.works.push(w),
            Message::Released(t) => {
                atlases.datamaps.remove(&t);
            }
        }
    }
}

/// Runs the frame's jobs of every collision, in the order they came.
fn run_jobs(mut ctx: RenderContext, device: Res<RenderDevice>, queue: Res<RenderQueue>, mut rs: ResMut<RenderSurface>, mut atlases: ResMut<SurfaceAtlases>) {
    if rs.works.is_empty() {
        return;
    }
    let RenderSurface { exec, works, pending, kernels, .. } = &mut *rs;
    let Some(kernels) = kernels.as_ref() else {
        works.clear();
        return;
    };
    let mut works = std::mem::take(works);
    // (`SE_PERF` lists the jobs' GPU time as `throw_surface`.)
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "throw_surface");
    let encoder = ctx.command_encoder();
    {
        let mut runs: Vec<Run> = works
            .iter_mut()
            .map(|w| Run { atlas: &w.atlas, roles: &mut w.roles, jobs: &w.jobs, set: w.set, generation: w.generation })
            .collect();
        exec.run(&device, &queue, encoder, kernels, &mut runs, pending);
    }
    for w in works {
        if let Some((path, origin, size)) = w.dump {
            exec.dump(&device, encoder, &w.atlas, &w.roles, origin, size, path, pending);
        }
        if let Some(&t) = w.roles.0.first() {
            atlases.datamaps.insert(w.target, w.atlas.maps[t].view.clone());
        }
    }
    span.end(ctx.command_encoder());
}

fn map_readbacks(mut rs: ResMut<RenderSurface>, inbox: Res<InboxRes>) {
    if rs.pending.is_empty() {
        return;
    }
    let pending = std::mem::take(&mut rs.pending);
    readback::map_pending(pending, &rs.exec.staging, &inbox.0);
}

/// `throw state`'s surface lines.
pub(super) fn log_state(world: &mut World) {
    for line in world.resource::<SurfaceGpu>().state_lines() {
        info!("{line}");
    }
}

/// `throw surface dump FILE [BODY]`: the next frame writes that collision's (or the first one's) target datamap tile.
pub(super) fn dump_command(world: &mut World, file: &str, body: Option<&str>) {
    let mut gpu = world.resource_mut::<SurfaceGpu>();
    if !gpu.collisions.iter().any(|c| c.set.is_some()) {
        warn!("throw: surface dump: no collision has a surface grid");
        return;
    }
    gpu.dump = Some((PathBuf::from(file), body.map(str::to_string)));
    info!("throw: surface dump: {file} requested");
}

/// `throw selftest`: the kernels against their worked values on a small atlas of its own.
pub(super) fn selftest_command(world: &mut World) {
    if world.resource::<SurfaceGpu>().status.get() != KernelState::Ready {
        warn!("throw: selftest: the kernels are not built (yet); try again in a moment");
        return;
    }
    let (Some(device), Some(queue)) = (world.get_resource::<RenderDevice>().cloned(), world.get_resource::<RenderQueue>().cloned()) else {
        warn!("throw: selftest: no GPU");
        return;
    };
    let results = selftest::run_all(&device, &queue, &kernels::read_asset);
    let failed = results.iter().filter(|r| !r.pass).count();
    for r in &results {
        info!("{}", r.line());
    }
    info!("throw: selftest: {} checks, {} failed", results.len(), failed);
}
