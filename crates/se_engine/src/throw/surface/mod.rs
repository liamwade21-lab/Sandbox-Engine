//! Throw's surface grid on the GPU (architecture-throw.md B5, tasks P5b and P5c): US's surface maps of a collision
//! (SI §3.2) and the kernels that heat them, dig craters, move, mix and melt their material, and reduce them for the
//! readbacks. The core (`se_core::usim::surface`) does everything US does on the CPU and lists each frame's GPU jobs;
//! this module runs them.
//!
//! - At start (the first frame, once the settings are read): the switch (`SE_THROW_SURFACE=0`, `settings.cfg`'s
//!   `ThrowSurfaceGrid`), then whether the adapter can read and write RGBA32F storage textures; only then are the
//!   kernels' shaders made and their pipelines queued (so the first throw has no compile hitch). Off, or on an adapter
//!   that cannot: nothing of this module is made, every collision runs without a grid and the panel says why.
//! - Main world (the bridge's hook, [`SurfaceHook`]): a new collision gets a set from the pool (`atlas.rs`, made inside
//!   wgpu's error scopes, one size smaller down to US's smallest when it cannot be made) BEFORE its world's first step,
//!   and only then its world the grid at the set's size; after each step its jobs go to the render world with the
//!   roles the maps play; arrived readbacks are given back before the next step; the target's tile is seeded from the
//!   game's own terrain (`seed.rs`). A job the render world could not run ends that collision (the NaN safety net's
//!   way). A collision that ends gives its set back.
//! - Render world: the jobs run in order (`executor.rs`) in the render graph, readbacks are mapped after the submit
//!   (`readback.rs`); [`SurfaceAtlases`] says which textures are each collision's maps now (for the drawing).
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
use std::sync::atomic::{AtomicUsize, Ordering};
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
use se_core::usim::BodyId;
use se_core::usim::surface::{ATLAS_RESOLUTIONS, GpuJob, Kernel};

use self::atlas::{AtlasSet, Pool, Roles};
use self::executor::{Executor, Failure, Run};
use self::readback::{Inbox, Pending};
use self::seed::SeedJob;
use super::tune;
use super::worlds::{Collision, End, ThrowWorlds};
use crate::system::SystemBody;
use crate::terrain::Terrain;

/// `settings.cfg`'s `ThrowSurfaceGrid`: `auto` (the size rule in `tune.rs`), `off`, or one of US's atlas heights.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfaceGridSetting {
    #[default]
    Auto,
    Off,
    Size(u32),
}

impl SurfaceGridSetting {
    /// The setting a `settings.cfg` value names (`None` for one it does not).
    pub fn parse(value: &str) -> Option<SurfaceGridSetting> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(SurfaceGridSetting::Auto),
            "off" => Some(SurfaceGridSetting::Off),
            v => v.parse::<u32>().ok().filter(|r| ATLAS_RESOLUTIONS.contains(&(*r as i32))).map(SurfaceGridSetting::Size),
        }
    }

    /// The value `settings.cfg` stores.
    pub fn cfg_value(self) -> String {
        match self {
            SurfaceGridSetting::Auto => "auto".to_string(),
            SurfaceGridSetting::Off => "off".to_string(),
            SurfaceGridSetting::Size(r) => r.to_string(),
        }
    }
}

/// Whether the grid runs, and why not: `Ok(first set's height)` or `Err(why)` (B5's order: the switch, then the
/// adapter). `SE_THROW_SURFACE=0` is off; `SE_THROW_SURFACE_RES` (one of US's heights) wins over the setting; `auto` is
/// `tune::surface_resolution`; never wider than the device's largest texture.
fn choose(off: Option<&str>, res: Option<&str>, setting: SurfaceGridSetting, discrete: bool, read_write: bool, max_texture: u32) -> Result<u32, String> {
    if off.is_some_and(|v| v.trim() == "0") {
        return Err("off (SE_THROW_SURFACE=0)".to_string());
    }
    let forced = res.and_then(|v| SurfaceGridSetting::parse(v)).and_then(|s| match s {
        SurfaceGridSetting::Size(r) => Some(r),
        _ => None,
    });
    let mut size = match (forced, setting) {
        (Some(r), _) => r,
        (None, SurfaceGridSetting::Off) => return Err("off (settings.cfg: ThrowSurfaceGrid \"off\")".to_string()),
        (None, SurfaceGridSetting::Size(r)) => r,
        (None, SurfaceGridSetting::Auto) => tune::surface_resolution(discrete),
    };
    if !read_write {
        return Err("off: this graphics card cannot read and write float textures in place".to_string());
    }
    while size > atlas::SMALLEST && size * 2 > max_texture {
        size /= 2;
    }
    Ok(size)
}

/// What the main world sends the render world.
enum Message {
    /// A collision's frame of jobs.
    Work(Box<Work>),
    /// A collision ended: its maps are no longer drawn from.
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

/// Frames the render world stopped at a job that could not run, for the main world to end their collisions.
#[derive(Resource, Clone, Default)]
struct Failures(Arc<Mutex<Vec<Failure>>>);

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

#[derive(Resource, Clone, Default)]
struct GroupCount(Arc<AtomicUsize>);

/// The kernels' shaders, made from the asset files once the grid is on.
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
    name: String,
    user: u64,
    /// The collision's frame count when last seen (a new collision at the same target starts again at 0).
    frames: u64,
    set: Option<(usize, u32)>,
    roles: Roles,
    status: String,
    target_body: Option<BodyId>,
    seed: SeedState,
    seed_line: String,
    /// Jobs sent, by kernel.
    ran: BTreeMap<&'static str, u64>,
    answers: u64,
    failed_answers: u64,
    held_frames: u64,
}

/// Whether the grid runs (decided on the first frame).
#[derive(Clone, Debug, PartialEq)]
enum Grid {
    Undecided,
    /// On: the first set's height.
    On(u32),
    Off(String),
}

/// The main world's side.
#[derive(Resource)]
pub struct SurfaceGpu {
    grid: Grid,
    pool: Pool<Arc<AtlasSet>>,
    collisions: Vec<CollisionSurface>,
    outbox: Outbox,
    inbox: Inbox,
    failures: Failures,
    status: KernelStatus,
    /// The render world's bind groups kept (`throw state`).
    groups: Arc<AtomicUsize>,
    next_user: u64,
    /// `throw surface dump FILE [BODY]` waiting for the next frame.
    dump: Option<(PathBuf, Option<String>)>,
    /// Whether the render-only maps (normals, phase colours) are made each frame: only while something draws them.
    render_maps: bool,
}

impl Default for SurfaceGpu {
    fn default() -> Self {
        SurfaceGpu {
            grid: Grid::Undecided,
            pool: Pool::default(),
            collisions: Vec::new(),
            outbox: Outbox::default(),
            inbox: Inbox::default(),
            failures: Failures::default(),
            status: KernelStatus::default(),
            groups: Arc::default(),
            next_user: 1,
            dump: None,
            render_maps: false,
        }
    }
}

impl SurfaceGpu {
    /// The lines `throw state` adds: the pool and each collision's surface.
    fn state_lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        let grid = match &self.grid {
            Grid::Undecided => "not decided yet".to_string(),
            Grid::On(r) => format!("on (first set {}×{r})", r * 2),
            Grid::Off(why) => why.clone(),
        };
        let kernels = match (&self.grid, self.status.get()) {
            (Grid::On(_), KernelState::Building) => "kernels building".to_string(),
            (Grid::On(_), KernelState::Ready) => "kernels ready".to_string(),
            (Grid::On(_), KernelState::Failed(e)) => format!("kernels failed: {e}"),
            _ => "no kernel built".to_string(),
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
        out.push(format!("throw: surface: {grid}; {kernels}; {} of {} sets made: {}", self.pool.slots.len(), atlas::MAX_SETS, sets.join("; ")));
        for c in &self.collisions {
            let ran: Vec<String> = c.ran.iter().map(|(k, n)| format!("{k} {n}")).collect();
            out.push(format!(
                "throw: surface of collision {} ({}): {}; {}; readbacks answered {} ({} failed); held {} frames for the seed; jobs run: {}",
                c.user,
                c.name,
                c.status,
                c.seed_line,
                c.answers,
                c.failed_answers,
                c.held_frames,
                ran.join(", "),
            ));
        }
        out
    }

    /// The surface's drawing asks for the render-only maps (normals, phase colours) to be made each frame from now on
    /// (off: they are skipped, `after_step`).
    #[allow(dead_code)] // (called by the surface's drawing, a later task)
    pub fn draw_surface_maps(&mut self, on: bool) {
        self.render_maps = on;
    }

    /// The panel's one line about the surface map, when a collision runs without one: why.
    pub(super) fn panel_line(&self) -> Option<String> {
        if let Grid::Off(why) = &self.grid {
            return (!self.collisions.is_empty()).then(|| format!("Surface map {why}"));
        }
        self.collisions.iter().find(|c| c.set.is_none()).map(|c| format!("{}: no surface map ({})", c.name, c.status.trim_start_matches("no surface grid: ")))
    }

    fn release(&mut self, index: usize) {
        let c = self.collisions.remove(index);
        if c.set.is_some() {
            self.pool.release(c.user);
            if let Ok(mut o) = self.outbox.0.lock() {
                o.push(Message::Released(c.target));
            }
            info!("throw: surface: collision {} at {} gives its set back to the pool", c.user, c.name);
        }
        let in_use: Vec<(usize, u32)> = self.collisions.iter().filter_map(|c| c.set).collect();
        self.inbox.retain_users(&in_use);
        if let Ok(mut f) = self.failures.0.lock() {
            f.retain(|x| in_use.contains(&(x.set, x.generation)));
        }
    }
}

/// What the bridge does with a collision this frame.
pub(super) enum Gate {
    /// Step it.
    Step,
    /// Hold it (its seed is being sampled; its clock makes the time up afterwards).
    Hold,
    /// End it, as the NaN safety net does.
    End(End),
}

/// The bridge's hook (`bridge.rs` `step_worlds`).
#[derive(SystemParam)]
pub(super) struct SurfaceHook<'w, 's> {
    gpu: ResMut<'w, SurfaceGpu>,
    device: Option<Res<'w, RenderDevice>>,
    queue: Option<Res<'w, RenderQueue>>,
    terrains: Query<'w, 's, (&'static SystemBody, &'static Terrain)>,
}

impl SurfaceHook<'_, '_> {
    /// Gives back the sets of collisions that ended (every frame, also with no collision left).
    pub(super) fn begin(&mut self, worlds: &ThrowWorlds) {
        while let Some(i) = self.gpu.collisions.iter().position(|c| !worlds.contains(c.target)) {
            self.gpu.release(i);
        }
    }

    /// Before a collision's step: a new collision gets its set (before its world's first step); a job of it the render
    /// world could not run ends it; arrived readbacks are given to its world; it is held while its seed is sampled.
    pub(super) fn before_step(&mut self, c: &mut Collision, fixed: bool) -> Gate {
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
        let Some(i) = self.gpu.collisions.iter().position(|s| s.target == c.target) else { return Gate::Step };
        let Some((set, generation)) = self.gpu.collisions[i].set else { return Gate::Step };
        let failed = self.gpu.failures.0.lock().ok().and_then(|f| f.iter().find(|x| x.set == set && x.generation == generation).cloned());
        if let Some(f) = failed {
            return Gate::End(c.broken(&format!("its surface grid stopped ({})", f.why)));
        }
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
                return Gate::Hold;
            }
        }
        Gate::Step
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
        let mut jobs = frame.jobs;
        if !self.gpu.render_maps {
            // The render-only jobs (normals, phase colours: SI §3.2) are skipped while nothing draws the surface (the
            // core: the game may); a skipped job's clear of the influence map still runs (its dispatch emptied), its
            // swap does not.
            jobs.retain_mut(|j| {
                if !j.render_only {
                    return true;
                }
                j.groups = [0, 0, 0];
                j.swap_after = None;
                j.clear_after.is_some()
            });
        }
        let s = &mut self.gpu.collisions[i];
        let roles = s.roles.clone();
        for job in &jobs {
            *s.ran.entry(job.kernel.kernel_name()).or_default() += 1;
            for (a, b) in kernels::swaps_of(job) {
                s.roles.swap(a, b, slots);
            }
        }
        if jobs.is_empty() && dump.is_none() {
            return;
        }
        let Some(atlas) = self.gpu.pool.get(set).map(|p| p.item.clone()) else { return };
        let work = Work { target: c.target, set, generation, atlas, roles, jobs, dump };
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
            name: c.name.clone(),
            user,
            frames: c.stats.frames,
            set: None,
            roles: Roles::identity(4),
            status: String::new(),
            target_body: None,
            seed: SeedState::Idle,
            seed_line: "not seeded by the game".to_string(),
            ran: BTreeMap::new(),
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

    /// A set for a new collision, then its world switched to the grid at the set's size (the world has not stepped:
    /// no body has a tile yet): (set, generation, resolution, made now). A set that cannot be made at its size is tried
    /// one size smaller, down to US's smallest; failing that, the world keeps the grid off.
    fn grid_for(&mut self, c: &mut Collision, user: u64) -> Result<(usize, u32, u32, bool), String> {
        let first = match &self.gpu.grid {
            Grid::On(r) => *r,
            Grid::Off(why) => return Err(why.clone()),
            Grid::Undecided => return Err("the surface grid is not decided yet".to_string()),
        };
        match self.gpu.status.get() {
            KernelState::Ready => {}
            KernelState::Building => return Err("the kernels are still being built".to_string()),
            KernelState::Failed(e) => return Err(format!("the kernels failed: {e}")),
        }
        let (Some(device), Some(queue)) = (self.device.as_deref(), self.queue.as_deref()) else { return Err("no GPU".to_string()) };
        let slots = match c.world().settings().surface_material_slots {
            s if s <= 0 => 4,
            s => s as u32,
        };
        if slots != 4 {
            return Err(format!("{slots} material slots (this game makes 4)"));
        }
        let (set, generation, made) = self.gpu.pool.acquire(user, |i| {
            let mut res = atlas::set_resolution(i, first);
            loop {
                let t0 = std::time::Instant::now();
                match atlas::make_set(device, queue, res, slots) {
                    Ok(made) => {
                        info!(
                            "throw: surface: set {i} made: {}×{res}, {:.0} MB of video memory, in {:.1} ms",
                            res * 2,
                            made.bytes as f64 / 1048576.0,
                            t0.elapsed().as_secs_f64() * 1000.0
                        );
                        return Ok((Arc::new(made), res));
                    }
                    Err(e) if res > atlas::SMALLEST => {
                        warn!("throw: surface: set {i}: {e}; trying one size smaller");
                        res /= 2;
                    }
                    Err(e) => return Err(format!("no surface set could be made ({e})")),
                }
            }
        })?;
        let res = self.gpu.pool.slots[set].res;
        if !made {
            info!("throw: surface: set {set} ({}×{res}) reused from the pool: no texture made", res * 2);
        }
        let switched = c.world().set_surface_resolution(res as i32).and_then(|()| c.world().set_surface_grid(true));
        if let Err(e) = switched {
            self.gpu.pool.release(user);
            return Err(format!("the world refused the grid: {e}"));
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
        let t0 = std::time::Instant::now();
        s.seed_line = match job.finish(er) {
            Ok((seed, r)) => {
                let (base, sea) = (seed.base_m, seed.sea_level_m);
                match c.world().seed_surface(id, seed) {
                    Ok(()) => format!(
                        "seeded from the terrain at {:?}: ground {:.0}..{:.0} m, datum {base:.0} m, sea {}, elevation range {er:.0} m, \
                         {} texels unloaded, {} clamped, {:.1} ms on the main thread",
                        atlas.tile_size,
                        r.lowest_m,
                        r.highest_m,
                        sea.map_or("none".to_string(), |v| format!("{v:.0} m")),
                        r.missing,
                        r.clamped,
                        t0.elapsed().as_secs_f64() * 1000.0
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

/// One collision's maps as the render world has them now (the textures playing each role after its last frame ran).
#[derive(Clone)]
#[allow(dead_code)] // (read by the surface's drawing, a later task)
pub struct SurfaceViews {
    /// RGBA32F: x sea-level temperature K, y elevation / ER, z displacement / ER, w crater mark (SI §3.2).
    pub datamap: TextureView,
    /// RGBA32F: Σ of the material maps (x liquid / ER, y gas Pa, z solid / ER, w snow).
    pub accumulated_phase: TextureView,
    /// RGBA8: xy the ground's normal (blended toward the crater's), zw the water surface's (STF `ComputeNormals`).
    pub normalmap: TextureView,
    /// RGBA8 array of 3 layers (0 solid, 1 liquid, 2 gas): the phase colours (`ComputePhaseColors`, borders bled).
    pub phase_colors: TextureView,
}

/// Each collision's surface maps, for drawing the surface (a later task).
#[derive(Resource, Default)]
pub struct SurfaceAtlases {
    maps: HashMap<ObjectRef, SurfaceViews>,
}

impl SurfaceAtlases {
    /// The maps of the collision at `target`, if it has a surface grid. Its tile in them: `UsWorld::surface_atlas`.
    #[allow(dead_code)] // (read by the surface's drawing, a later task)
    pub fn maps(&self, target: ObjectRef) -> Option<&SurfaceViews> {
        self.maps.get(&target)
    }
}

/// Wires the surface grid into the app (called from `ThrowPlugin`).
pub(super) fn build(app: &mut App) {
    let gpu = SurfaceGpu::default();
    let (outbox, inbox, status, failures) = (gpu.outbox.clone(), InboxRes(gpu.inbox.clone()), gpu.status.clone(), gpu.failures.clone());
    let groups = GroupCount(gpu.groups.clone());
    app.insert_resource(gpu)
        .init_resource::<SurfaceGridSetting>()
        // (The render world's extract reads it from the main world.)
        .insert_resource(outbox.clone())
        .init_resource::<KernelShaders>()
        .add_plugins(ExtractResourcePlugin::<KernelShaders>::default())
        .add_systems(Update, decide_grid.run_if(|gpu: Res<SurfaceGpu>| gpu.grid == Grid::Undecided));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .insert_resource(outbox)
        .insert_resource(inbox)
        .insert_resource(status)
        .insert_resource(failures)
        .insert_resource(groups)
        .init_resource::<RenderSurface>()
        .init_resource::<SurfaceAtlases>()
        .add_systems(ExtractSchedule, extract_work)
        .add_systems(Render, prepare_kernels.in_set(RenderSystems::PrepareResources))
        .add_systems(Render, map_readbacks.in_set(RenderSystems::Cleanup))
        .add_systems(RenderGraph, run_jobs);
}

/// The first frame (the settings are read at `PostStartup`): the switch, then the adapter; only with both the kernels'
/// shaders are made (their pipelines are then queued by the render world).
fn decide_grid(
    mut gpu: ResMut<SurfaceGpu>,
    setting: Res<SurfaceGridSetting>,
    adapter: Option<Res<RenderAdapter>>,
    info: Option<Res<RenderAdapterInfo>>,
    device: Option<Res<RenderDevice>>,
    mut shaders: ResMut<Assets<Shader>>,
    mut out: ResMut<KernelShaders>,
) {
    let read_write = |f| adapter.as_ref().is_some_and(|a| a.get_texture_format_features(f).flags.contains(TextureFormatFeatureFlags::STORAGE_READ_WRITE));
    let rw = read_write(TextureFormat::Rgba32Float) && read_write(TextureFormat::R32Float);
    let discrete = info.as_ref().is_some_and(|i| format!("{:?}", i.device_type).contains("Discrete"));
    let max_texture = device.as_ref().map_or(0, |d| d.limits().max_texture_dimension_2d);
    let env = |k| std::env::var(k).ok();
    gpu.grid = match choose(env("SE_THROW_SURFACE").as_deref(), env("SE_THROW_SURFACE_RES").as_deref(), *setting, discrete, rw, max_texture) {
        Ok(res) => Grid::On(res),
        Err(why) => Grid::Off(why),
    };
    match &gpu.grid {
        Grid::On(res) => {
            info!(
                "throw: surface: the grid is on: a {} GPU, the first set {}×{res}, the others {}×{}",
                if discrete { "discrete" } else { "non-discrete" },
                res * 2,
                atlas::set_resolution(1, *res) * 2,
                atlas::set_resolution(1, *res)
            );
            load_shaders(&mut shaders, &mut out, &gpu.status);
        }
        Grid::Off(why) => info!("throw: surface: the surface grid is {why}: no kernel or surface texture is made"),
        Grid::Undecided => {}
    }
}

/// The kernels' shaders from the asset files (each file composed with its imports once).
fn load_shaders(shaders: &mut Assets<Shader>, out: &mut KernelShaders, status: &KernelStatus) {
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
                    status.set(KernelState::Failed(e));
                    out.0.clear();
                    return;
                }
            },
        };
        out.0.push((kernel, handle));
    }
}

/// Queues the pipelines once the shaders are here (only when the grid is on); when every one is built, the executor
/// gets them.
fn prepare_kernels(shaders: Option<Res<KernelShaders>>, cache: Res<PipelineCache>, mut rs: ResMut<RenderSurface>, status: Res<KernelStatus>) {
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

fn extract_work(outbox: Extract<Res<Outbox>>, mut rs: ResMut<RenderSurface>, mut atlases: ResMut<SurfaceAtlases>) {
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
fn run_jobs(
    mut ctx: RenderContext,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut rs: ResMut<RenderSurface>,
    mut atlases: ResMut<SurfaceAtlases>,
    failures: Res<Failures>,
    groups: Res<GroupCount>,
) {
    if rs.works.is_empty() {
        return;
    }
    let RenderSurface { exec, works, pending, kernels, .. } = &mut *rs;
    let Some(kernels) = kernels.as_ref() else {
        works.clear();
        return;
    };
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
    groups.0.store(exec.cached_groups(), Ordering::Relaxed);
    for f in &failed {
        error!("throw: surface: set {}: {}", f.set, f.why);
    }
    if !failed.is_empty()
        && let Ok(mut all) = failures.0.lock()
    {
        all.extend(failed);
    }
    for w in works {
        if let Some((path, origin, size)) = w.dump {
            exec.dump(&device, encoder, &w.atlas, &w.roles, origin, size, path, pending);
        }
        let view = |role: usize| w.roles.0.get(role).map(|&t| w.atlas.maps[t].view.clone());
        let phase = atlas::role_of(se_core::usim::surface::Map::PhaseColors, w.atlas.slots).and_then(view);
        if let (Some(datamap), Some(accumulated_phase), Some(phase_colors)) = (view(0), view(4), phase) {
            let normalmap = w.atlas.normal.view.clone();
            atlases.maps.insert(w.target, SurfaceViews { datamap, accumulated_phase, normalmap, phase_colors });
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
    let groups = world.resource::<SurfaceGpu>().groups.load(Ordering::Relaxed);
    info!("throw: surface: {groups} bind groups kept");
    // Each target's readbacks as the core holds them: its sea level, its surface temperature, its surface materials.
    let mut worlds = world.resource_mut::<ThrowWorlds>();
    for c in worlds.iter_mut() {
        let name = c.name.clone();
        let ids: Vec<BodyId> = c.world().bodies().map(|(id, _)| id).collect();
        let Some(id) = ids.into_iter().find(|&id| c.label(id) == name) else { continue };
        let Some(b) = c.world().body(id) else { continue };
        let Some(s) = b.surface else { continue };
        let materials: Vec<String> = b
            .material_buckets
            .iter()
            .filter_map(|k| se_core::usim::materials::material(k.material_id).filter(|m| m.surface_simulated).map(|m| (m.name, k)))
            .map(|(m, k)| format!("{m} {:.6e} kg (solid {:.4}, liquid {:.4}, gas {:.4})", k.mass, k.phases.x, k.phases.y, k.phases.z))
            .collect();
        info!(
            "throw: surface: {name}: sea level {:.3} m, elevation (min, max, mean) {:?} m, surface T (max, min, mean) {:?} K, readback received {}; {}",
            s.sea_level,
            s.elevation.to_array(),
            s.temperature_surface.to_array(),
            s.readback_received,
            materials.join("; ")
        );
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

/// `throw selftest`: the kernels against their worked values on a small atlas of their own (only when the grid is on:
/// with it off, nothing of this module may be made).
pub(super) fn selftest_command(world: &mut World) {
    let gpu = world.resource::<SurfaceGpu>();
    if let Grid::Off(why) = &gpu.grid {
        warn!("throw: selftest: the surface grid is {why}: nothing is run");
        return;
    }
    if gpu.status.get() != KernelState::Ready {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_comes_before_the_adapter() {
        use SurfaceGridSetting::{Auto, Off, Size};
        // `auto`: US's size for an 8 GB card on a discrete adapter, US's smallest on any other.
        assert_eq!(choose(None, None, Auto, true, true, 16384), Ok(2048));
        assert_eq!(choose(None, None, Auto, false, true, 16384), Ok(256));
        assert_eq!(choose(None, None, Size(512), true, true, 16384), Ok(512));
        // The environment wins: off, or a size US can have.
        assert!(choose(Some("0"), Some("512"), Auto, true, true, 16384).unwrap_err().contains("SE_THROW_SURFACE=0"));
        assert_eq!(choose(Some("1"), Some("512"), Off, true, true, 16384), Ok(512));
        assert_eq!(choose(None, Some("700"), Auto, true, true, 16384), Ok(2048));
        assert!(choose(None, None, Off, true, false, 16384).unwrap_err().contains("ThrowSurfaceGrid"));
        // An adapter that cannot read and write float storage in place: off, with why.
        assert!(choose(None, None, Auto, true, false, 16384).unwrap_err().contains("cannot read and write"));
        // Never wider than the GPU's largest texture.
        assert_eq!(choose(None, None, Auto, true, true, 2048), Ok(1024));
    }

    #[test]
    fn the_setting_reads_back_what_it_writes() {
        for s in [SurfaceGridSetting::Auto, SurfaceGridSetting::Off, SurfaceGridSetting::Size(256), SurfaceGridSetting::Size(2048)] {
            assert_eq!(SurfaceGridSetting::parse(&s.cfg_value()), Some(s));
        }
        assert_eq!(SurfaceGridSetting::parse(" OFF "), Some(SurfaceGridSetting::Off));
        assert_eq!(SurfaceGridSetting::parse("300"), None);
        assert_eq!(SurfaceGridSetting::parse("4096"), None);
    }
}
