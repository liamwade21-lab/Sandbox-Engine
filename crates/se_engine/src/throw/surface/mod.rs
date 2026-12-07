//! Throw's surface grid on the GPU (architecture-throw.md B5, tasks P5b and P5c): US's surface maps of a collision
//! (SI §3.2) and the kernels that heat them, dig craters, move, mix and melt their material, and reduce them for the
//! readbacks. The core (`se_core::usim::surface`) does everything US does on the CPU and lists each frame's GPU jobs;
//! this module runs them.
//!
//! - At start (the first frame, once the settings are read): the switch (`SE_THROW_SURFACE=0`, `settings.cfg`'s
//!   `ThrowSurfaceGrid`), then whether the adapter can read and write RGBA32F storage textures; only then are the
//!   kernels' shaders made and their pipelines queued (so the first throw has no compile hitch). Off, or on an adapter
//!   that cannot: nothing of this module is made, every collision runs without a grid and the panel says why.
//! - Main world (the bridge's hook, [`SurfaceHook`]): a new collision gets a set from the pool (`atlas.rs`, one size
//!   smaller down to US's smallest when the GPU's limits do not allow it) BEFORE its world's first step,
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
mod draw;
mod draw_gpu;
mod executor;
mod hook;
mod kernels;
mod mapping;
mod readback;
mod render;
mod seed;
mod selftest;
mod setting;
mod walk;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::TextureView;
use bevy::render::renderer::{RenderDevice, RenderGraph, RenderQueue};
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::shader::Shader;
use se_core::catalog::ObjectRef;
use se_core::usim::BodyId;
use se_core::usim::surface::{GpuJob, Kernel, Map};

use self::atlas::{AtlasSet, Pool, Roles};
use self::draw::{DrawMaps, DrawOrder, DrawState};
use self::draw_gpu::{DrawAssets, DrawStarted};
use self::executor::Failure;
use self::readback::Inbox;
use self::render::{RenderSurface, extract_work, map_readbacks, prepare_draw, prepare_kernels, run_jobs};
use self::setting::decide_grid;
use self::seed::SeedJob;
use self::walk::{WalkInbox, WalkOrder, WalkState};
use super::worlds::ThrowWorlds;

pub(super) use self::hook::{Gate, SurfaceHook};
pub use self::draw::{GroundMaps, SurfaceDraw};
pub use self::setting::SurfaceGridSetting;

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
    /// `throw surface dump`: the file, the tile's first texel and size, the map.
    dump: Option<(PathBuf, [u32; 2], [u32; 2], Map)>,
    /// The draw maps to fill (or take the start copy of) after the jobs.
    draw: Option<DrawOrder>,
    /// A window of the draw maps to read back for the CPU copy after them (`walk.rs`).
    walk: Option<WalkOrder>,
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
struct WalkInboxRes(WalkInbox);

#[derive(Resource, Clone, Default)]
struct GroupCount(Arc<AtomicUsize>, Arc<AtomicUsize>);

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
    /// The draw maps' state (`draw.rs`).
    draw: DrawState,
    /// The CPU copy of its target's changed ground (`walk.rs`).
    walk: WalkState,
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
    /// The render world's bind groups kept and its staging buffers (`throw state`).
    groups: Arc<AtomicUsize>,
    staging: Arc<AtomicUsize>,
    next_user: u64,
    /// `throw surface dump ["BODY"] [MAP] FILE` waiting for the next frame.
    dump: Option<(PathBuf, Option<String>, Map)>,
    /// Whether the render-only maps (normals, phase colours) are made each frame: only while something draws them.
    render_maps: bool,
    /// Each set's draw maps (by the set's index in the pool), made with it.
    draw_maps: Vec<DrawMaps>,
    /// Which set generations' start copies the render world has taken.
    draw_started: DrawStarted,
    /// `throw surface glow off`: the draw maps carry no glow (to see the ground under it).
    glow_off: bool,
    /// The CPU copies arriving from the render world (`walk.rs`), and a count of the changes of which collision has which
    /// copy (`walk::apply_copies` tells the terrains only when it moves).
    walk_inbox: WalkInbox,
    walk_revision: u64,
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
            staging: Arc::default(),
            next_user: 1,
            dump: None,
            render_maps: false,
            draw_maps: Vec::new(),
            draw_started: DrawStarted::default(),
            glow_off: false,
            walk_inbox: WalkInbox::default(),
            walk_revision: 0,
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
                    "set {i}: {}×{} ({:.0} MB with its draw maps), {}",
                    s.res * 2,
                    s.res,
                    (s.item.bytes + self.draw_maps.get(i).map_or(0, |m| m.bytes)) as f64 / 1048576.0,
                    s.user.map_or("free".to_string(), |u| format!("in use (collision {u}, generation {})", s.generation))
                )
            })
            .collect();
        out.push(format!("throw: surface: {grid}; {kernels}; {} of {} sets made: {}", self.pool.slots.len(), atlas::MAX_SETS, sets.join("; ")));
        for c in &self.collisions {
            let ran: Vec<String> = c.ran.iter().map(|(k, n)| format!("{k} {n}")).collect();
            out.push(format!(
                "throw: surface of collision {} ({}): {}; {}; readbacks answered {} ({} failed); held {} frames for the seed; draw maps: {}; jobs run: {}",
                c.user,
                c.name,
                c.status,
                c.seed_line,
                c.answers,
                c.failed_answers,
                c.held_frames,
                c.draw.line(),
                ran.join(", "),
            ));
        }
        out
    }

    /// The surface's drawing asks for the render-only maps (normals, phase colours) to be made each frame from now on
    /// (off: they are skipped, `after_step`).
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

    fn release(&mut self, index: usize, draw: &mut SurfaceDraw) {
        let c = self.collisions.remove(index);
        draw.unbind(c.target);
        if c.set.is_some() {
            self.pool.release(c.user);
            if let Ok(mut o) = self.outbox.0.lock() {
                o.push(Message::Released(c.target));
            }
            info!("throw: surface: collision {} at {} gives its set back to the pool", c.user, c.name);
        }
        let in_use: Vec<(usize, u32)> = self.collisions.iter().filter_map(|c| c.set).collect();
        self.inbox.retain_users(&in_use);
        self.walk_inbox.retain_users(&in_use);
        self.walk_revision += 1;
        if let Ok(mut f) = self.failures.0.lock() {
            f.retain(|x| in_use.contains(&(x.set, x.generation)));
        }
    }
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
    let groups = GroupCount(gpu.groups.clone(), gpu.staging.clone());
    let started = gpu.draw_started.clone();
    let walks = WalkInboxRes(gpu.walk_inbox.clone());
    app.insert_resource(gpu)
        .init_resource::<SurfaceGridSetting>()
        // (The render world's extract reads it from the main world.)
        .insert_resource(outbox.clone())
        .init_resource::<KernelShaders>()
        .init_resource::<SurfaceDraw>()
        .init_resource::<DrawAssets>()
        .add_plugins(ExtractResourcePlugin::<KernelShaders>::default())
        .add_plugins(ExtractResourcePlugin::<DrawAssets>::default())
        .add_systems(Update, decide_grid.run_if(|gpu: Res<SurfaceGpu>| gpu.grid == Grid::Undecided))
        .add_systems(Update, walk::apply_copies);
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .insert_resource(outbox)
        .insert_resource(inbox)
        .insert_resource(walks)
        .insert_resource(status)
        .insert_resource(failures)
        .insert_resource(groups)
        .insert_resource(started)
        .init_resource::<RenderSurface>()
        .init_resource::<SurfaceAtlases>()
        .add_systems(ExtractSchedule, extract_work)
        .add_systems(Render, (prepare_kernels, prepare_draw).in_set(RenderSystems::PrepareResources))
        .add_systems(Render, map_readbacks.in_set(RenderSystems::Cleanup))
        .add_systems(RenderGraph, run_jobs);
}

/// `throw state`'s surface lines.
pub(super) fn log_state(world: &mut World) {
    for line in world.resource::<SurfaceGpu>().state_lines() {
        info!("{line}");
    }
    let groups = world.resource::<SurfaceGpu>().groups.load(Ordering::Relaxed);
    let staging = world.resource::<SurfaceGpu>().staging.load(Ordering::Relaxed);
    info!("throw: surface: {groups} bind groups kept (the draw maps' included), {staging} staging buffers");
    // Each target's CPU copy (`walk.rs`) under the camera.
    let cam = world.resource::<crate::camera::FlyCamera>().pos;
    let mut bodies = world.query::<&crate::system::SystemBody>();
    let gpu = world.resource::<SurfaceGpu>();
    for c in &gpu.collisions {
        let under = bodies.iter(world).find(|b| b.obj == c.target).and_then(|b| walk::camera_dir(b, cam));
        let copy = match (&c.walk.copy, under) {
            (Some(copy), Some(dir)) => copy.line(dir),
            (Some(_), None) => "the camera is at the body's centre".to_string(),
            (None, _) => "none yet".to_string(),
        };
        let mean_ms = c.walk.micros as f64 / 1000.0 / c.walk.received.max(1) as f64;
        info!("throw: surface: {}'s CPU copy ({} asked, {} received in {} frames, {mean_ms:.3} ms to decode each): {copy}", c.name, c.walk.asked, c.walk.received, c.frames);
    }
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
        // What `ComputeTemperature` balances a texel with (STF §5.2.2, from `PerObjectData`), and the mass loss that
        // volatilization turns into gas fragments (frag §5.9).
        if let Some(t) = b.temperature {
            let mean = f64::from(s.temperature_surface.z);
            let radiated = (1.0 - f64::from(t.emissivity_factor)) * 5.6704e-8 * mean.powi(4);
            let loss: f64 = b.material_buckets.iter().map(|k| k.mass_loss_rate.max(0.0)).sum();
            info!(
                "throw: surface: {name}: heat: surface heat capacity {:.4e} J/(m² K), emissivity factor {:.4}, non-directional power {:.4e} W, stellar flux {:.1} W/m²; at the mean {mean:.1} K a texel radiates {radiated:.4e} W/m² ({:.4} K/s); mass loss {loss:.4e} kg/s",
                t.surface_heat_capacity,
                t.emissivity_factor,
                t.non_directional_power(),
                t.stellar_flux,
                radiated / f64::from(t.surface_heat_capacity.max(1.0))
            );
        }
    }
}

/// `throw surface dump ["BODY"] [MAP] FILE` (`args`, the rest of the line after `dump`): the next frame writes that
/// collision's (or the first one's) target tile of the datamap, or of MAP: `acc` (the accumulated phase: x liquid
/// height / ER, y gas pressure in Pa, z solid height / ER, w snow) or `mat0` to `mat3` (a material slot's map, the same
/// channels). The rest of the line is the path, spaces and all; a body name goes first, in double quotes.
pub(super) fn dump_command(world: &mut World, args: &str) {
    let Some((file, body)) = dump_args(args) else {
        warn!("throw: surface dump wants [\"BODY\"] [MAP] FILE, not {args:?}");
        return;
    };
    let (map, file) = dump_map(file);
    let mut gpu = world.resource_mut::<SurfaceGpu>();
    if !gpu.collisions.iter().any(|c| c.set.is_some()) {
        warn!("throw: surface dump: no collision has a surface grid");
        return;
    }
    info!("throw: surface dump: {map:?} to {file} requested");
    gpu.dump = Some((PathBuf::from(file), body.map(str::to_string), map));
}

/// A dump's map named before its file (`acc`, `mat0`..`mat3`), and the file; the datamap when none is named.
fn dump_map(file: &str) -> (Map, &str) {
    let Some((word, rest)) = file.split_once(' ') else { return (Map::Datamap, file) };
    let map = match word {
        "acc" => Map::AccumulatedPhase,
        _ => match word.strip_prefix("mat").and_then(|k| k.parse::<u8>().ok()) {
            Some(k) if k < 4 => Map::Material(k),
            _ => return (Map::Datamap, file),
        },
    };
    (map, rest.trim_start())
}

/// `["BODY"] FILE`: the file (the rest, trimmed) and the body, if one was named.
fn dump_args(args: &str) -> Option<(&str, Option<&str>)> {
    let args = args.trim();
    let (body, file) = match args.strip_prefix('"') {
        Some(rest) => {
            let (body, file) = rest.split_once('"')?;
            (Some(body.trim()), file.trim())
        }
        None => (None, args),
    };
    (!file.is_empty() && body != Some("")).then_some((file, body))
}

/// `throw surface glow on|off`: whether the draw maps carry US's glow (a test aid: the ground under a hot crater).
pub(super) fn glow_command(world: &mut World, arg: &str) {
    let off = match arg.trim() {
        "off" => true,
        "on" => false,
        other => {
            warn!("throw: surface glow wants on or off, not {other:?}");
            return;
        }
    };
    world.resource_mut::<SurfaceGpu>().glow_off = off;
    info!("throw: surface glow {}", if off { "off" } else { "on" });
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
    use super::{Map, dump_args, dump_map};

    #[test]
    fn a_dump_path_keeps_its_spaces() {
        let path = "C:/Users/liamw/Desktop/Sandbox Engine/x.f32";
        assert_eq!(dump_args(path), Some((path, None)));
        assert_eq!(dump_args(&format!(" \"Earth\" {path} ")), Some((path, Some("Earth"))));
        assert_eq!(dump_args(&format!("\"Alpha Centauri A\" {path}")), Some((path, Some("Alpha Centauri A"))));
        assert_eq!(dump_args(""), None);
        assert_eq!(dump_args("\"Earth\""), None);
        assert_eq!(dump_args("\"Earth x.f32"), None);
        // A map named before the path; a path's own first word is never taken for one.
        assert_eq!(dump_map(path), (Map::Datamap, path));
        assert_eq!(dump_map(&format!("acc {path}")), (Map::AccumulatedPhase, path));
        assert_eq!(dump_map(&format!("mat2 {path}")), (Map::Material(2), path));
        assert_eq!(dump_map("mat7 x.f32"), (Map::Datamap, "mat7 x.f32"));
    }
}
