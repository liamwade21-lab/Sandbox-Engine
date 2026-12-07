//! The bridge's hook (`bridge.rs` `step_worlds`): each new collision's set and seed, readbacks given back before each
//! step, the frame's jobs sent to the render world after it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use se_core::usim::BodyId;
use se_core::usim::materials::WATER;
use se_core::usim::surface::{GpuJob, Map};

use super::super::draw::{RockAssets, RockLoading, height_map_layer};
use super::atlas::{self, Roles};
use super::draw::{self, DrawOrder, DrawState, SurfaceDraw};
use super::draw_gpu::DrawConstants;
use super::kernels;
use super::seed::SeedJob;
use super::walk::{self, WalkOrder, WalkState};
use super::{CollisionSurface, Grid, KernelState, Message, SeedState, SurfaceGpu, Work};
use crate::system::SystemBody;
use crate::terrain::Terrain;
use crate::throw::tune;
use crate::throw::worlds::{Collision, End, ThrowWorlds};

/// The render-only jobs (normals, phase colours: SI §3.2) skipped while nothing draws the surface (the core: the game
/// may): a skipped job's clear of the influence map still runs (its dispatch emptied), its swap does not.
pub(super) fn skip_render_only(jobs: &mut Vec<GpuJob>) {
    jobs.retain_mut(|j| {
        if !j.render_only {
            return true;
        }
        j.groups = [0, 0, 0];
        j.swap_after = None;
        j.clear_after.is_some()
    });
}

/// The seed line's end when the game's heights could not be had: the tile keeps the core's own start, US's
/// `InitializeElevation` (SI §5.3) from the body's own height maps (`Body::height_maps`): the shipped `planet<N>_height`
/// maps for a body US does not know; a catalog body's own map is not shipped, so its tile is flat (its own log line).
fn own_seed(c: &mut Collision, id: Option<BodyId>) -> String {
    let maps = id.and_then(|id| c.world().body(id)).and_then(|b| b.height_maps);
    let words = match maps {
        Some(m) => {
            let shipped = |k: usize| if height_map_layer(m.maps[k]).is_some() { "" } else { ", not shipped: Unity's grey, flat" };
            let used: Vec<String> = (0..2).filter(|&k| m.use_maps[k]).map(|k| format!("{} (mix {:.3}{})", m.maps[k].resource(), m.mix[k], shipped(k))).collect();
            if used.is_empty() { "no height map (flat)".to_string() } else { used.join(" and ") }
        }
        None => "no height maps (Unity's grey at mix 0: flat)".to_string(),
    };
    format!("seeded by US's own InitializeElevation from {words}")
}

/// The names of the bodies whose tiles are `tiles` (atlas indices), for the log.
fn tile_bodies(c: &mut Collision, tiles: &[i32]) -> String {
    let ids: Vec<BodyId> = c.world().bodies().filter(|(_, b)| b.surface.is_some_and(|s| tiles.contains(&s.atlas_index))).map(|(id, _)| id).collect();
    ids.into_iter().map(|id| c.label(id)).collect::<Vec<_>>().join(", ")
}

/// What the bridge does with a collision this frame.
pub(in crate::throw) enum Gate {
    /// Step it.
    Step,
    /// Hold it (its seed is being sampled; its clock makes the time up afterwards).
    Hold,
    /// End it, as the NaN safety net does.
    End(End),
}

/// The bridge's hook (`bridge.rs` `step_worlds`).
#[derive(SystemParam)]
pub(in crate::throw) struct SurfaceHook<'w, 's> {
    gpu: ResMut<'w, SurfaceGpu>,
    device: Option<Res<'w, RenderDevice>>,
    queue: Option<Res<'w, RenderQueue>>,
    terrains: Query<'w, 's, (&'static SystemBody, &'static Terrain)>,
    images: ResMut<'w, Assets<Image>>,
    draw: ResMut<'w, SurfaceDraw>,
    /// While the rocks' files are being read (`draw.rs`): the 16 height maps `InitializeElevation` binds are among them.
    rocks_loading: Option<Res<'w, RockLoading>>,
    /// The rocks' files once read: without them (their load failed) every height map is Unity's grey.
    rocks: Option<Res<'w, RockAssets>>,
    /// Where the CPU copy's window goes (`walk.rs`): round the point under the camera.
    cam: Res<'w, crate::camera::FlyCamera>,
    /// The temperature of each body's star: the ground's glow is weighed against it (`draw_maps.wesl` `glow_of`).
    lights: Query<'w, 's, (&'static SystemBody, &'static crate::system::BodyLighting)>,
}

impl SurfaceHook<'_, '_> {
    /// Gives back the sets of collisions that ended (every frame, also with no collision left).
    pub(in crate::throw) fn begin(&mut self, worlds: &ThrowWorlds) {
        while let Some(i) = self.gpu.collisions.iter().position(|c| !worlds.contains(c.target)) {
            self.gpu.release(i, &mut self.draw);
        }
        // The render-only maps (phase colours, normals) are made only while a target with a surface set is drawn.
        let targets: Vec<_> = self.gpu.collisions.iter().filter(|c| c.set.is_some()).map(|c| c.target).collect();
        let drawn = targets.into_iter().any(|t| self.ground_drawn(t));
        self.gpu.draw_surface_maps(drawn);
    }

    /// Whether `target`'s ground is drawn now (resolved on screen, not gone, with a terrain).
    fn ground_drawn(&self, target: se_core::catalog::ObjectRef) -> bool {
        self.terrains.iter().any(|(b, _)| b.obj == target && b.px_radius > 0.5 && !b.gone)
    }

    /// Before a collision's step: a new collision gets its set (before its world's first step); a job of it the render
    /// world could not run ends it; arrived readbacks are given to its world; it is held while its seed is sampled.
    pub(in crate::throw) fn before_step(&mut self, c: &mut Collision, fixed: bool) -> Gate {
        let fresh = c.stats.frames == 0;
        if let Some(i) = self.gpu.collisions.iter().position(|s| s.target == c.target)
            && fresh
            && self.gpu.collisions[i].frames > 0
        {
            self.gpu.release(i, &mut self.draw);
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
        // A world with a grid waits for the shipped height maps (read on a thread at start, about 0.4 s): its first
        // `InitializeElevation` binds them.
        if self.rocks_loading.is_some() {
            self.gpu.collisions[i].held_frames += 1;
            return Gate::Hold;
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
    pub(in crate::throw) fn after_step(&mut self, c: &mut Collision, fixed: bool) {
        let Some(i) = self.gpu.collisions.iter().position(|s| s.target == c.target) else { return };
        self.gpu.collisions[i].frames = c.stats.frames;
        let Some((set, generation)) = self.gpu.collisions[i].set else { return };
        let frame = c.world().take_surface_frame();
        if c.stats.frames == 1 && matches!(self.gpu.collisions[i].seed, SeedState::Sampling(_)) {
            self.try_seed(i, c, fixed);
        }
        let s = &mut self.gpu.collisions[i];
        if s.draw.start_after.is_none() && matches!(s.seed, SeedState::Idle) {
            // (Not seeded from SE's terrain: the start is the core's own seeding.)
            s.draw.start_after = Some(c.stats.frames);
        }
        let dump = self.dump_request(i, c);
        let slots = self.gpu.pool.get(set).map_or(4, |p| p.item.slots);
        let mut jobs = frame.jobs;
        if !self.gpu.render_maps {
            skip_render_only(&mut jobs);
        }
        // (A failed load of the rocks' files binds Unity's grey for every map, as for one not shipped; only a load still
        // going on holds the world: `before_step`.)
        let shipped = self.rocks.is_some();
        for job in &mut jobs {
            let missing = kernels::stand_in_missing_maps(job, shipped);
            if !missing.is_empty() {
                let bodies = tile_bodies(c, &kernels::seeded_tiles(job));
                let why = if shipped { "is not shipped" } else { "could not be loaded (the rocks' files failed to load)" };
                info!(
                    "throw: surface: {}: the height map {} of {bodies} {why}: Unity's grey is bound in its place (a flat tile, unless the game seeds it from its own terrain)",
                    c.name,
                    missing.join(" and ")
                );
            }
        }
        let s = &mut self.gpu.collisions[i];
        let roles = s.roles.clone();
        for job in &jobs {
            *s.ran.entry(job.kernel.kernel_name()).or_default() += 1;
            for (a, b) in kernels::swaps_of(job) {
                s.roles.swap(a, b, slots);
            }
        }
        let draw = self.draw_order(i, c, set, generation, !jobs.is_empty());
        let walk = self.walk_order(i, set, draw.is_some(), c.stats.frames);
        if jobs.is_empty() && dump.is_none() && draw.is_none() && walk.is_none() {
            return;
        }
        let Some(atlas) = self.gpu.pool.get(set).map(|p| p.item.clone()) else { return };
        let work = Work { target: c.target, set, generation, atlas, roles, jobs, dump, draw, walk };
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
            draw: DrawState::default(),
            walk: WalkState::default(),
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
                    None => s.seed_line = format!("not seeded from the terrain (it has none): {}", own_seed(c, s.target_body)),
                }
                info!("throw: surface: {}'s collision {user} runs the surface grid on {}; {}", c.name, s.status, s.seed_line);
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
        let images = &mut self.images;
        let gpu = &mut *self.gpu;
        let draw_maps = &mut gpu.draw_maps;
        let (set, generation, made) = gpu.pool.acquire(user, |i| {
            let mut res = atlas::set_resolution(i, first);
            loop {
                let t0 = std::time::Instant::now();
                match atlas::make_set(device, queue, res, slots) {
                    Ok(made) => {
                        // Its draw maps, made with it (`draw.rs`), at the same index.
                        let maps = draw::make_draw_maps(images, res);
                        info!(
                            "throw: surface: set {i} made: {}×{res}, {:.0} MB of video memory ({:.0} of it the draw maps), in {:.1} ms",
                            res * 2,
                            (made.bytes + maps.bytes) as f64 / 1048576.0,
                            maps.bytes as f64 / 1048576.0,
                            t0.elapsed().as_secs_f64() * 1000.0
                        );
                        debug_assert_eq!(draw_maps.len(), i);
                        draw_maps.push(maps);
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
                let t1 = std::time::Instant::now();
                match c.world().seed_surface(id, seed) {
                    Ok(()) => {
                        s.draw.start_after = Some(c.stats.frames);
                        format!(
                        "seeded from the terrain at {:?}: ground {:.0}..{:.0} m, datum {base:.0} m, sea {}, elevation range {er:.0} m, \
                         {} texels unloaded, {} clamped, {:.1} ms on the main thread ({:.1} of it in the core's seed_surface)",
                        atlas.tile_size,
                        r.lowest_m,
                        r.highest_m,
                        sea.map_or("none".to_string(), |v| format!("{v:.0} m")),
                        r.missing,
                        r.clamped,
                        t0.elapsed().as_secs_f64() * 1000.0,
                        t1.elapsed().as_secs_f64() * 1000.0
                        )
                    }
                    Err(e) => format!("not seeded from the terrain ({e}): {}", own_seed(c, Some(id))),
                }
            }
            Err(e) => format!("not seeded from the terrain ({e}): {}", own_seed(c, Some(id))),
        };
        info!("throw: surface: {}: {}", c.name, s.seed_line);
    }

    /// What the render world does with this collision's draw maps after its jobs (`draw.rs`): the start copy is ordered
    /// once the seeding has finished (and taken by the render world the first time it can); then, while the target's
    /// ground is drawn and its jobs ran, a fill every `tune::DRAW_FILL_EVERY` frames. The ground is given the maps
    /// (`SurfaceDraw`) once the render world says the start copy was taken, so it never shows another collision's maps.
    fn draw_order(&mut self, i: usize, c: &mut Collision, set: usize, generation: u32, changed: bool) -> Option<DrawOrder> {
        let maps = self.gpu.draw_maps.get(set)?.clone();
        let target = self.gpu.collisions[i].target;
        let drawn = self.ground_drawn(target);
        let started = self.gpu.draw_started.is(set, generation);
        let frames = c.stats.frames;
        let id = self.gpu.collisions[i].target_body?;
        let atlas = c.world().surface_atlas();
        let &(_, a) = atlas.tiles.iter().find(|t| t.0 == id)?;
        let surface = c.world().body(id).and_then(|b| b.surface)?;
        let water = c.world().body(id).and_then(|b| b.surface_materials.as_ref()).and_then(|ms| ms.iter().find(|m| m.material_id == WATER)).and_then(|m| u8::try_from(m.map_index).ok());
        let light = self.lights.iter().find(|(b, _)| b.obj == target);
        let star_k = light.map_or(draw::GLOW_STAR_K, |(_, l)| l.star_teff);
        let knee_cap = light.map_or(0.0, |(b, l)| draw::knee_local_cap(l.star_pos.delta_m(b.pos).length(), l.star_radius_m, l.sun_intensity));
        let s = &mut self.gpu.collisions[i].draw;
        if frames < s.start_after? + tune::DRAW_START_AFTER {
            return None;
        }
        if started && !s.bound {
            self.draw.bind(target, &maps, surface.elevation_range);
            s.bound = true;
            let er = self.draw.ground(target).map_or(0.0, |g| g.elevation_range_m);
            info!("throw: surface: {}'s ground draws its collision's surface (set {set}, elevation range {er:.0} m)", c.name);
        }
        let first = s.started.is_none();
        if !first && !(drawn && changed && frames >= s.last_fill + tune::DRAW_FILL_EVERY) {
            return None;
        }
        if first {
            s.start_range_m = surface.elevation_range;
        }
        s.started.get_or_insert(frames);
        s.last_fill = frames;
        s.fills += 1;
        let (g, ts) = (atlas.grid_size as i32, atlas.tile_size);
        let constants = DrawConstants {
            tile: UVec4::new((a % g) as u32 * ts[0], (a / g) as u32 * ts[1], ts[0], ts[1]),
            map: UVec4::new(maps.size[0], maps.size[1], 0, 0),
            surface: Vec4::new(surface.elevation_range, surface.sea_level, surface.lapse_rate, s.start_range_m),
            phase_temps: surface.phase_temps,
            weight: Vec4::new(tune::DRAW_CRATER_M.0, tune::DRAW_CRATER_M.1, tune::DRAW_HEAT_K.0, tune::DRAW_HEAT_K.1),
            glow: Vec4::new(draw::GLOW_STORE, star_k, 0.0, if self.gpu.glow_off { 0.0 } else { 1.0 }),
            knee: Vec4::new(tune::GLOW_KNEE_K, tune::GLOW_STEP, tune::GLOW_MAX, knee_cap),
            snow: draw::snow_linear(),
            veg_t: Vec4::from_array(draw::VEGETATION_T_K),
            veg_p: Vec4::from_array(draw::VEGETATION_P_PA),
            city_t: Vec4::from_array(draw::CITY_T_K),
            city_p: Vec4::from_array(draw::CITY_P_PA),
            dug: Vec4::new(draw::DUG_M.0, draw::DUG_M.1, 0.0, f32::from(draw::SMOOTH_TEXELS)),
        };
        Some(DrawOrder { maps, constants, water })
    }

    /// The CPU copy's read-back of this collision's draw maps (`walk.rs`): once its ground has the maps and is drawn,
    /// after a fill (`filled`), when the point under the camera nears the window's edge, or with no copy yet.
    fn walk_order(&mut self, i: usize, set: usize, filled: bool, frame: u64) -> Option<WalkOrder> {
        let c = &self.gpu.collisions[i];
        if !c.draw.bound {
            return None;
        }
        let target = c.target;
        let maps = self.gpu.draw_maps.get(set)?.clone();
        let (b, _) = self.terrains.iter().find(|(b, _)| b.obj == target && b.px_radius > 0.5 && !b.gone)?;
        let centre = walk::texel_under(walk::camera_dir(b, self.cam.pos)?, maps.size);
        let (window, seq) = self.gpu.collisions[i].walk.order(filled, centre, maps.size, frame)?;
        Some(WalkOrder { state: maps.state, start: maps.start, look: maps.look, map: maps.size, window, seq })
    }

    /// `throw surface dump`'s copy of a datamap tile, for this collision if it is the one asked for: its target's (no
    /// name, or the target's), or its first thrown body of the kind named (`rock`, `iron`, `ice`).
    fn dump_request(&mut self, i: usize, c: &mut Collision) -> Option<(PathBuf, [u32; 2], [u32; 2], Map)> {
        let (path, body, map) = self.gpu.dump.clone()?;
        let id = match body.as_deref() {
            Some(b) if !b.eq_ignore_ascii_case(&c.name) => {
                let ids: Vec<BodyId> = c.world().bodies().map(|(id, _)| id).collect();
                ids.into_iter().find(|&id| c.label(id).eq_ignore_ascii_case(b))?
            }
            _ => self.gpu.collisions[i].target_body?,
        };
        self.gpu.dump = None;
        let label = c.label(id);
        let atlas = c.world().surface_atlas();
        let Some(&(_, a)) = atlas.tiles.iter().find(|t| t.0 == id) else {
            warn!("throw: surface dump: {label} of {} has no tile", c.name);
            return None;
        };
        let (g, ts) = (atlas.grid_size as i32, atlas.tile_size);
        let origin = [(a % g) as u32 * ts[0], (a / g) as u32 * ts[1]];
        info!("throw: surface dump: {label}'s tile {a} of {map:?} in {}'s collision (grid {g}, at {origin:?}, {ts:?}) to {}", c.name, path.display());
        Some((path, origin, ts, map))
    }
}
