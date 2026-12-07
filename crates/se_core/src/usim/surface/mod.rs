//! US's surface grid, CPU side (architecture-throw.md B5; SI = the decompile's `docs/systems/surface-impacts.md`,
//! STF = `surface-thermal-fluids.md`): the components, every system of the four surface groups in US's order, the GPU
//! records byte for byte, and what US does with each readback. The core never touches a GPU: where US dispatches a
//! kernel, a system queues a `GpuJob`; the game runs the frame's list on its atlas and hands the readbacks back.
//!
//! **The contract with the game** (everything public here and in `jobs`, `records`):
//! - After each `UsWorld::step_frame`, `UsWorld::take_surface_frame` gives the frame's jobs in US's playback order
//!   (SI §4: the dispatch closures of every surface system in insertion order, then the readback reductions). Run
//!   them in order on this world's atlas, sized by `UsWorld::surface_atlas` (it can change from frame to frame: a
//!   grid-size change brings its own `Reorder` jobs, new and freed tiles their `ClearData`).
//! - A job may carry a `ReadbackRequest`. When its data has arrived (a frame or more later), hand it to
//!   `UsWorld::give_surface_readback` before a later `step_frame`. One request of each kind is in flight at a time; the
//!   core resolves the data at that kind's readback system in the next frame, with the factors it noted at request
//!   time (SI §5.9, STF §5.3): tiles whose scale changed meanwhile are dropped, as US drops them. A request never
//!   answered blocks its kind (as a GPU readback that never completes does in US); an empty answer is a failed
//!   readback (US's `hasError`): dropped, and a new request follows the next frame.
//! - `UsWorld::seed_surface` writes a body's tile from the game's own terrain and sea level (BC §5.9, seeding.md).
//!   Its ocean is what the game's relief holds below that level: the seeding's pending sea level makes the next
//!   material-sums answer replace the water bucket's mass with what the map holds (US's rule, decided 2026-12-06 to be
//!   kept), so a seeded Earth carries 6.8 % less water than its catalog composition. Two of US's slips on a fresh
//!   seed have the port's own switches: `Quirks::p2_seed_temperature_lapse` (the first answer reads the body colder
//!   by its land's lapse) and `Quirks::p3_seeded_sea_level_kept` (the first answer moves the seeded sea level).
//! - `InitializeElevation` (a new tile's heights) binds the body's own height maps (`Body::height_maps`, the same the
//!   look reads): `Map::HeightMap(HeightMap::Planet(n))` is US's `planet<n>_height` (2048×1024; US samples alpha, the
//!   game's R8 copy holds it in red), `Map::HeightMap(HeightMap::Named(path))` a catalog body's own map (Earth's
//!   `Textures/Planets/earth_height`), `Map::Gray` an empty source. One job per map pair, all over one record buffer.
//! - With `Settings::surface_grid` off (the default) none of this runs: no body gets a `Surface`, the job list stays
//!   empty, and every body stays on the single-point temperature path (thermal §5.6), as US does without the surface
//!   simulation; `Settings::trust_untiled_surface_temperature` (off) keeps a body that should have a tile out of mass
//!   loss and volatilization, its single-point temperature not being trusted (B8). With it on, a body with a `Surface` takes `Temperature.Surface` only from the temperature readback
//!   (therm §5.7, STF §5.3) and keeps its temperature until the first one arrives; so a world whose jobs nobody runs
//!   keeps its grid bodies' temperatures where they started.

use glam::{Vec3, Vec4};

use crate::usim::body::{Body, BodyKind};
use crate::usim::ids::BodyId;
use crate::usim::materials::{determine_celestial_type, CelestialType, WATER};
use crate::usim::world::{UsWorld, UsimError};

mod advance;
mod edits;
mod geometry;
mod height_maps;
mod impacts;
mod init;
pub mod jobs;
mod readback;
pub mod records;
mod shared;
mod simulation;
mod tracking;

pub(crate) use advance::*;
pub(crate) use edits::*;
pub use geometry::cell_area;
pub use height_maps::{HeightMap, HeightMaps, Textures};
pub(crate) use impacts::*;
pub(crate) use init::*;
pub use jobs::*;
pub(crate) use readback::*;
pub(crate) use shared::surface_shared_data_system;
pub(crate) use simulation::*;
pub(crate) use tracking::*;

// ---- Components (SI §3.3, STF §3.2) -------------------------------------------------------------------------------

/// `DOTS.Surface` (SI §3.3, STF §3.2): a body's tile and what the readbacks tell about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    /// The tile; −1 until `SurfaceAtlasIndexer` assigns one.
    pub atlas_index: i32,
    /// Bit k: material slot k is in use.
    pub occupied_material_slots: i32,
    /// m represented by datamap y = 1.
    pub elevation_range: f32,
    /// An f32 value held in an f64 (seeding.md §2).
    pub elevation_to_radius_ratio: f64,
    /// m, the radius at the last rescale.
    pub last_radius: f64,
    /// Bumped on any rescale or reorder: readbacks requested before a bump are dropped.
    pub scale_epoch: i32,
    /// Bumped on significant material changes: material readbacks requested before are dropped.
    pub material_epoch: i32,
    /// m above the tile's zero elevation.
    pub sea_level: f32,
    /// Normalised volume to fill to levels 0.3, 0.4, 0.6, 0.8 (STF §5.6.2).
    pub sea_level_volume_curve: Vec4,
    /// `4π − Σ y·dΩ`.
    pub empty_elevation_volume: f32,
    /// m: (min, max, area-weighted mean).
    pub elevation: Vec3,
    /// K: (max, min, area mean) lapse-corrected surface temperature.
    pub temperature_surface: Vec3,
    /// K: (max, min, area mean) sea-level temperature.
    pub temperature_sea_level: Vec3,
    /// K/m.
    pub lapse_rate: f32,
    pub visibility_flags: i32,
    pub readback_received: bool,
    pub skip_readback: bool,
    pub update_composition_from_readback: bool,
    pub correct_from_buckets_after_readback: bool,
    pub gas_from_buckets_after_readback: bool,
    /// `float4x4`, column-major: element `slot` = the index of the slot's material in `MaterialsByDensityDescending`.
    pub material_indices: [f32; 16],
    /// Render only.
    pub phase_temps: Vec4,
    /// The port's own (`Quirks::p3_seeded_sea_level_kept`): a sea level `UsWorld::seed_surface` gave, kept by the
    /// elevation answers until the tracked liquid volume changes. Never set with the switch off.
    pub seeded_sea_level: Option<SeededSeaLevel>,
}

/// A seeded sea level held by `Quirks::p3_seeded_sea_level_kept`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeededSeaLevel {
    /// m above the tile's zero elevation, as seeded.
    pub level: f32,
    /// The first non-zero tracked liquid volume (m³) an elevation answer saw; 0 until then.
    pub volume: f32,
}

impl Surface {
    /// SI §5.1: what `GrantSurfaceJob` adds: `{ AtlasIndex = −1 }`, everything else 0.
    pub fn granted() -> Surface {
        Surface {
            atlas_index: -1,
            occupied_material_slots: 0,
            elevation_range: 0.0,
            elevation_to_radius_ratio: 0.0,
            last_radius: 0.0,
            scale_epoch: 0,
            material_epoch: 0,
            sea_level: 0.0,
            sea_level_volume_curve: Vec4::ZERO,
            empty_elevation_volume: 0.0,
            elevation: Vec3::ZERO,
            temperature_surface: Vec3::ZERO,
            temperature_sea_level: Vec3::ZERO,
            lapse_rate: 0.0,
            visibility_flags: 0,
            readback_received: false,
            skip_readback: false,
            update_composition_from_readback: false,
            correct_from_buckets_after_readback: false,
            gas_from_buckets_after_readback: false,
            material_indices: [0.0; 16],
            phase_temps: Vec4::ZERO,
            seeded_sea_level: None,
        }
    }

    /// `Surface.GetFreeSlot(maxSlots)` (`DOTS/Surface.cs:52`).
    pub fn get_free_slot(&self, max_slots: i32) -> i32 {
        if self.occupied_material_slots == 0 {
            return 0;
        }
        let all = (1 << max_slots) - 1;
        if self.occupied_material_slots & all == all {
            return -1;
        }
        (0..max_slots).find(|i| self.occupied_material_slots & (1 << i) == 0).unwrap_or(-1)
    }
}

/// `SurfaceMaterialFlags` (SI §3.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfaceMaterialFlags {
    #[default]
    None,
    Fresh,
    Update,
    Clear,
}

/// One `SurfaceMaterial` buffer entry (SI §3.3): a tracked material and its slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceMaterial {
    pub material_id: i32,
    /// kg.
    pub mass: f64,
    pub new_mass: f64,
    /// −1 is `LiquidSettled`.
    pub synced_mass: f64,
    pub restored: bool,
    pub map_index: i32,
    /// x solid, y liquid, z gas (the map channel order differs).
    pub fractions: Vec3,
    pub new_fractions: Vec3,
    pub flags: SurfaceMaterialFlags,
}

impl SurfaceMaterial {
    /// `LiquidMass`: `(float)(Mass * LiquidFraction)`.
    pub fn liquid_mass(&self) -> f32 {
        (self.mass * self.fractions.y as f64) as f32
    }

    /// `GasMass`: `(float)(Mass * GasFraction)`.
    pub fn gas_mass(&self) -> f32 {
        (self.mass * self.fractions.z as f64) as f32
    }
}

/// `SurfaceCleanup` (SI §5.2): the tile a body held, kept until the indexer frees it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SurfaceCleanup {
    pub atlas_index: i32,
    pub pool_version: i32,
}

/// `GeostrophicWind` (STF §3.4), an enableable component: a custom wind speed (m/s) when enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GeostrophicWind {
    pub speed: f32,
    pub enabled: bool,
}

/// `MinMaxAverage` (STF §5.2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinMaxAverage {
    Min = 0,
    Max = 1,
    Average = 2,
}

/// `ChangeTemperature` (STF §5.2.4), a user-edit signal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChangeTemperature {
    pub change: MinMaxAverage,
    pub value: f32,
    pub surface_change: bool,
}

/// `ChangeSeaLevel` (STF §5.6.1), a signal: `value` in m above the tile's zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChangeSeaLevel {
    pub value: f64,
    pub material_id: i32,
    pub conserve_mass: bool,
}

/// `PendingSeaLevel` (STF §5.6.1), an enableable request: `level` is already ER-normalised; below 0 the level comes
/// from `target_volume` (m³) once the curve readback has arrived.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PendingSeaLevel {
    pub level: f32,
    pub material_id: i32,
    pub target_volume: f64,
}

/// `PhaseEnum` (STF §5.5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseEnum {
    None = 0,
    Gas = 1,
    Liquid = 2,
    Solid = 3,
    All = 4,
}

/// `InstantPhaseChange` (STF §5.5.2), an enableable request. `material_id > 0` picks a material, else `map_index >= 0`
/// a slot, else every slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InstantPhaseChange {
    pub material_id: i32,
    pub phase: PhaseEnum,
    pub map_index: i32,
}

/// `ReplaceMaterial` (SI §5.8), a signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplaceMaterial {
    pub from_material_id: i32,
    pub to_material_id: i32,
}

/// The surface signals and requests a body can carry (US's one-frame `ISignal` components and enableable requests).
/// The game has no UI that sends the user edits; they exist for the systems that read them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceRequests {
    /// `InitializeSurface` (signal): the tile is seeded this frame (added by the indexer at the end of a frame).
    pub initialize_surface: bool,
    /// `InitializeElevation` (signal): the heightmap path rewrites y.
    pub initialize_elevation: bool,
    /// `InitializeTemperature` (enableable request): seed the temperature once `NeedsInitialization` is false.
    pub initialize_temperature: bool,
    /// The component stays once consumed (disabled): material tracking still reads it (`pending_sea_level_enabled`).
    pub pending_sea_level: Option<PendingSeaLevel>,
    pub pending_sea_level_enabled: bool,
    pub change_sea_level: Option<ChangeSeaLevel>,
    pub change_temperature: Option<ChangeTemperature>,
    /// `SteadyState` (signal): the "stabilize temperature" button.
    pub steady_state: bool,
    /// `ClearFlow { phases }` (signal): x clears the liquid flow, y the gas flow (STF §5.4.4).
    pub clear_flow: Option<Vec3>,
    /// `RedistGas` (signal): the "stabilize gas" button.
    pub redist_gas: bool,
    pub instant_phase_change: Option<InstantPhaseChange>,
    pub replace_material: Option<ReplaceMaterial>,
    /// `RestoreAtlasIndex { Value }`: a body restored from a save (never set: saves are not ported).
    pub restore_atlas_index: Option<i32>,
}

/// `TransferredSurfaceMaterial` (SI §5.7): one material an impact moved into its primary, on the pair's entity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransferredSurfaceMaterial {
    pub material_id: i32,
    /// kg.
    pub mass: f64,
}

// ---- The contract's types -----------------------------------------------------------------------------------------

/// What the game needs to size and address this world's atlas (SI §3.1).
#[derive(Clone, Debug, PartialEq)]
pub struct AtlasInfo {
    /// `Resolution`: the atlas height in texels.
    pub resolution: u32,
    /// `DomainSize` = (2·Res, Res): every atlas map's size.
    pub domain_size: [u32; 2],
    /// G: tiles per side (G×G tiles).
    pub grid_size: u32,
    /// `DomainSize / G` (integer division): one tile's texels, 2:1.
    pub tile_size: [u32; 2],
    /// Material maps (`Map::Material(0..material_slots)`).
    pub material_slots: u32,
    /// Each body with an assigned tile and its atlas index (tile at column `a mod G`, row `a / G`), in rising body
    /// index order.
    pub tiles: Vec<(BodyId, i32)>,
}

/// A tile's seed from the game's own terrain (BC §5.9, seeding.md §4.3-4.5). The grid is the tile's equirectangular
/// layout: texel (i, j) is the point `u = i/width`, `v = j/height` (its corner), row 0 the south pole, `u = 0.5` the
/// body's +Z direction and `v` growing to +Y (SI §3.1 `LocalToSurface`; sample the terrain with that same mapping).
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceSeed {
    /// Texels per row. `width × height` must be the tile's size (`AtlasInfo::tile_size`).
    pub width: u32,
    pub height: u32,
    /// Ground height above the game's datum (m), `width × height`, row-major from row 0.
    pub heights_m: Vec<f32>,
    /// The datum height (m) that becomes elevation 0: at or below the lowest ground (seeding.md §4.3: readbacks treat
    /// y ≤ 0 as 0 and impacts clamp y to 0..1, so `0 <= y <= 1` needs `base <= h_min` and `h_max <= base + ER`).
    pub base_m: f64,
    /// Sea level above the same datum (m); `None` for no ocean.
    pub sea_level_m: Option<f64>,
}

// ---- The world's surface state -----------------------------------------------------------------------------------

/// `SurfaceSimulationConfig` (SI §3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SurfaceConfig {
    pub resolution: i32,
    pub grid_size: i32,
    pub material_slots: i32,
}

impl SurfaceConfig {
    pub fn domain_size(&self) -> [i32; 2] {
        [self.resolution * 2, self.resolution]
    }

    pub fn tile_size(&self) -> [i32; 2] {
        let d = self.domain_size();
        [d[0] / self.grid_size, d[1] / self.grid_size]
    }

    pub fn tile_size_f32(&self) -> [f32; 2] {
        let t = self.tile_size();
        [t[0] as f32, t[1] as f32]
    }

    pub fn domain_u32(&self) -> [u32; 2] {
        let d = self.domain_size();
        [d[0] as u32, d[1] as u32]
    }

    /// `Mathf.CeilToInt(MaterialSlots / 4f)`: dispatches per `SurfaceUtils.Batch`.
    pub fn batches(&self) -> i32 {
        (self.material_slots + 3) / 4
    }

    /// `SurfaceUtils.Batch`'s `map0..map3` for batch `b`: the slot's map, or the black texture past the last slot.
    pub fn batch_map(&self, batch: i32, j: i32) -> Map {
        let slot = batch * 4 + j;
        if slot < self.material_slots {
            Map::Material(slot as u8)
        } else {
            Map::Black
        }
    }
}

/// The singleton atlas-index pool (`AtlasIndexPool` + its `AtlasIndexElement` buffer, SI §5.2).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AtlasIndexPool {
    pub size: i32,
    pub version: i32,
    pub free: Vec<i32>,
}

impl AtlasIndexPool {
    /// `EnsureIndexPoolSizeJob`: a size change resets the pool to `[0..size−1]` and bumps the version.
    pub fn ensure_size(&mut self, size: i32) {
        if self.size != size {
            self.reset(size);
        }
    }

    pub fn reset(&mut self, size: i32) {
        self.size = size;
        self.version += 1;
        self.free = (0..size).collect();
    }

    /// `CreateAtlasIndicesJob` (SI §5.2): sorted descending, popped from the end (the smallest first); an empty pool
    /// hands out `size + i`.
    pub fn take(&mut self, count: usize) -> Vec<i32> {
        self.free.sort_by(|a, b| b.cmp(a));
        (0..count)
            .map(|i| self.free.pop().unwrap_or(self.size + i as i32))
            .collect()
    }

    /// `ReleaseAtlasIndicesJob`: back into the pool, deduplicated, ignored when out of range.
    pub fn release(&mut self, indices: &[i32]) {
        for &a in indices {
            if a < 0 || a >= self.size || self.free.contains(&a) {
                continue;
            }
            self.free.push(a);
        }
    }
}

/// A GPU buffer the shared systems upload and several kernels bind (STF §3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SharedBuffer {
    PerObjectData,
    PerObjectTransform,
    RadiativeSources,
    MaterialData,
    MaterialIndices,
    MaterialColors,
}

impl SharedBuffer {
    pub fn binding_name(self) -> &'static str {
        match self {
            SharedBuffer::PerObjectData => "perObjectData",
            SharedBuffer::PerObjectTransform => "perObjectTransform",
            SharedBuffer::RadiativeSources => "_RadiativeSources",
            SharedBuffer::MaterialData => "materialData",
            SharedBuffer::MaterialIndices => "materialIndices",
            SharedBuffer::MaterialColors => "_MaterialColors",
        }
    }

    fn from_name(name: &str) -> Option<SharedBuffer> {
        [
            SharedBuffer::PerObjectData,
            SharedBuffer::PerObjectTransform,
            SharedBuffer::RadiativeSources,
            SharedBuffer::MaterialData,
            SharedBuffer::MaterialIndices,
            SharedBuffer::MaterialColors,
        ]
        .into_iter()
        .find(|b| b.binding_name() == name)
    }
}

/// One closure on `SurfaceSimulationDispatcher` (SI §4), played back in insertion order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Queued {
    /// A dispatch; its grid constants, groups and shared buffers are filled at playback, as US's closures read them.
    Job(Box<GpuJob>),
    /// A shared buffer's `SetData`.
    Upload(SharedBuffer, Vec<u8>),
}

/// The batch textures' names in the kernels.
pub(crate) const MAP_NAMES: [&str; 4] = ["map0", "map1", "map2", "map3"];

/// The world's surface state: US's surface singletons and the systems' own fields.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SurfaceWorld {
    pub config: SurfaceConfig,
    pub pool: AtlasIndexPool,
    /// `SurfaceAtlasIndexer.poolNeedsReset`, set by the scene load (`OnSimLoading`): a new world starts loaded.
    pub pool_needs_reset: bool,
    /// The `SurfaceCleanup` records the indexer last saw, so a destroyed body's tile is freed (Unity keeps a destroyed
    /// entity alive while it has a cleanup component; the port's body is gone, its record stays here).
    pub known_cleanups: Vec<(BodyId, SurfaceCleanup)>,
    /// `SurfaceAtlasLayoutSystem.shrinkDelay`.
    pub shrink_delay: i32,
    /// This frame's dispatcher closures.
    pub queue: Vec<Queued>,
    /// The frame's jobs, waiting for the game.
    pub frame: Vec<GpuJob>,
    /// The shared GPU buffers as last uploaded.
    pub buffers: shared::SharedContents,
    /// `SurfaceSharedDataSystem`'s and `SurfaceMaterialTrackingSystem`'s host arrays (persistent: stale entries stay).
    pub host: shared::HostArrays,
    pub readbacks: readback::Readbacks,
    /// `SurfaceGridComponent.SavedData`: a seed per body waiting for its seeding frame, kept as the game gave it and
    /// turned into texels only when that frame's `CopyFromArray` is made (which takes it: the port saves nothing).
    pub(crate) saved_data: Vec<init::SavedSeed>,
    /// The next `Map::Seed` number.
    pub next_seed: u32,
}

impl SurfaceWorld {
    pub fn new(resolution: i32, material_slots: i32) -> SurfaceWorld {
        SurfaceWorld {
            // SI §6: GridSize starts at 2; `MaterialSlots` 4 when the preference is not above 0.
            config: SurfaceConfig {
                resolution,
                grid_size: 2,
                material_slots: if material_slots <= 0 { 4 } else { material_slots },
            },
            pool: AtlasIndexPool::default(),
            pool_needs_reset: true,
            known_cleanups: Vec::new(),
            shrink_delay: 0,
            queue: Vec::new(),
            frame: Vec::new(),
            buffers: shared::SharedContents::default(),
            host: shared::HostArrays::default(),
            readbacks: readback::Readbacks::default(),
            saved_data: Vec::new(),
            next_seed: 0,
        }
    }

    /// `SurfaceSimulationDispatcher.Add` of a dispatch.
    pub fn add(&mut self, job: GpuJob) {
        self.queue.push(Queued::Job(Box::new(job)));
    }

    /// The size of an atlas map.
    pub fn atlas_size(&self) -> [u32; 2] {
        self.config.domain_u32()
    }

    /// `SurfaceUtils.Batch`'s textures for batch `batch`: `map0..map3` = the batch's material maps (black past the
    /// last slot), read-write.
    pub fn with_batch_maps(&self, mut job: GpuJob, batch: i32) -> GpuJob {
        for (j, name) in MAP_NAMES.iter().enumerate() {
            let map = self.config.batch_map(batch, j as i32);
            job = job.texture(name, map, Access::ReadWrite, self.map_size(map));
        }
        job
    }

    /// The size of a named map: Unity's dummy textures are 4×4, the 16 random height maps 2048×1024 (fresh-rock.md
    /// §4.1), a catalog body's own height map 0×0 (its size is the game's texture's: not in the decompile's notes),
    /// every other one the atlas.
    pub fn map_size(&self, map: Map) -> [u32; 2] {
        match map {
            Map::Black | Map::Gray => [4, 4],
            Map::HeightMap(HeightMap::Planet(_)) => [2048, 1024],
            Map::HeightMap(_) => [0, 0],
            _ => self.atlas_size(),
        }
    }
}

/// SI §4: `SurfaceSimulationDispatcher.Playback`: every closure in insertion order, each reading the grid as it is
/// now; then `Clear`.
pub(crate) fn playback(w: &mut UsWorld) {
    let quirks = kernel_quirks(&w.quirks);
    let config = w.surface.config;
    for queued in std::mem::take(&mut w.surface.queue) {
        match queued {
            Queued::Upload(buffer, bytes) => w.surface.buffers.set(buffer, bytes),
            Queued::Job(job) => {
                let mut job = *job;
                // quirk kept (SI §7, "Grid resize frame"): a closure reads `GridSize`/`TileSize` at playback, after
                // `SurfaceAtlasLayoutSystem` wrote the new grid, while its records were made with the old indices.
                job.constants.set_grid(config.grid_size as f32, config.tile_size_f32());
                job.constants.set_quirks(quirks);
                job.groups = geometry::safe_dispatch(config.tile_size(), job.groups[2]);
                let sources = w.surface.buffers.radiative_source_count();
                let ts = config.tile_size_f32();
                match &mut job.constants {
                    Constants::ComputeTemperature(c) => c.radiative_source_count = sources,
                    Constants::SteadyState(c) => c.radiative_source_count = sources,
                    // `_InverseTileSize = 1f / (float2)TileSize`.
                    Constants::Flow(c) => c.inverse_tile_size = [1.0 / ts[0], 1.0 / ts[1]],
                    _ => {}
                }
                for b in job.buffers.iter_mut() {
                    if let Some(shared) = SharedBuffer::from_name(b.name) {
                        b.bytes = w.surface.buffers.get(shared).to_vec();
                    }
                }
                w.surface.frame.push(job);
            }
        }
    }
}

/// `Body.cs:3258-3290` (SI §5.1 main path, seeding.md §3 step 1): a celestial gets its `Surface` when its ECS entity
/// is made, if it is not a prefab (none in this port), has a `SurfaceGrid` (every managed celestial here) and is a
/// terrestrial planet, planetoid or gas giant by `DetermineCelestialType(M, R, 0, Simulation.Gravity)`.
pub(crate) fn on_entity_created(b: &mut Body, g: f64) {
    if b.kind != BodyKind::Celestial {
        return;
    }
    let Some(grid) = b.managed.as_ref().map(|m| m.surface_grid) else { return };
    let ty = determine_celestial_type(b.mass.value, b.radius.value, 0.0, g);
    if !matches!(ty, CelestialType::TerrestrialPlanet | CelestialType::Planetoid | CelestialType::GasGiant) {
        return;
    }
    let ratio = grid.elevation_to_radius_ratio;
    let mut s = Surface::granted();
    // `SurfaceGrid.SafeElevationRange` = `Mathf.Max((float)((double)ratio·R), 1f)` (seeding.md §2).
    s.elevation_range = ((ratio as f64 * b.radius.value) as f32).max(1.0);
    s.elevation_to_radius_ratio = ratio as f64;
    s.last_radius = b.radius.value;
    // `GasFromBucketsAfterReadback = SurfaceGrid.OverrideStartingGas`: false (only `GridPreset` sets it).
    b.surface = Some(s);
    // `GeostrophicWind { Speed = Composition.GeostrophicWindSpeed }`, enabled only in the Custom wind mode (never here).
    b.geostrophic_wind = Some(GeostrophicWind::default());
    // `PendingSeaLevel` when `OverrideStartingSeaLevel && (StartingSeaLevel >= 0 || StartingOceanVolume > 0)`.
    if grid.override_starting_sea_level && grid.starting_sea_level >= 0.0 {
        b.surface_requests.pending_sea_level =
            Some(PendingSeaLevel { level: grid.starting_sea_level, material_id: WATER, target_volume: 0.0 });
        b.surface_requests.pending_sea_level_enabled = true;
    }
}

/// The atlas heights US can have: every value `SurfaceSimulationConfig.DetermineBestAtlasSize` returns (SI §3.1, all
/// its rows). The only ones a world takes.
pub const ATLAS_RESOLUTIONS: [i32; 4] = [256, 512, 1024, 2048];

/// SI §3.1: `SurfaceSimulationConfig.DetermineBestAtlasSize`, its row for a desktop card (not Apple silicon, not an
/// Intel HD class, not mobile): the atlas height for `video_memory_bytes` of video memory. US compares Unity's
/// `SystemInfo.graphicsMemorySize`, whole MB.
pub fn determine_best_atlas_size(video_memory_bytes: u64) -> i32 {
    let mb = video_memory_bytes / (1024 * 1024);
    if mb > 6051 {
        2048
    } else if mb > 4000 {
        1024
    } else if mb > 1536 {
        512
    } else {
        256
    }
}

/// The smallest atlas height a world takes. Ours, not US's (its rule never goes below 256): the game's GPU tests run
/// the kernels on a tiny atlas. Every power of two from here to 2048 keeps the tile maths whole up to a grid of 16
/// (more than 64 bodies with a surface); at 16 a grid of 32 or 64 gives tiles of no texels, which run (the reduction
/// stops at one pass) but cover nothing.
pub const MIN_ATLAS_RESOLUTION: i32 = 16;

/// Whether a world takes this atlas height: a power of two from `MIN_ATLAS_RESOLUTION` to the largest of
/// `ATLAS_RESOLUTIONS` (2048).
pub fn is_allowed_atlas_resolution(resolution: i32) -> bool {
    (MIN_ATLAS_RESOLUTION..=ATLAS_RESOLUTIONS[ATLAS_RESOLUTIONS.len() - 1]).contains(&resolution)
        && resolution.count_ones() == 1
}

/// `Settings::surface_resolution` as a world takes it: a value it cannot take (`is_allowed_atlas_resolution`) is
/// US's default (`Settings::default`), said once through the log.
pub(crate) fn checked_resolution(resolution: i32) -> i32 {
    if is_allowed_atlas_resolution(resolution) {
        return resolution;
    }
    let default = crate::usim::config::Settings::default().surface_resolution;
    log::warn!("usim: surface resolution {resolution} is not a power of two from {MIN_ATLAS_RESOLUTION} to 2048; {default} is used");
    default
}

/// Whether the surface group runs this frame: `Settings::surface_grid`, which cannot be turned off once a body has a
/// `Surface` (such a body takes its temperature only from the grid's readbacks, and would freeze). `set_surface_grid`
/// refuses that; a change made through `settings_mut` is put back here, with one line in the log.
pub(crate) fn surface_grid_on(w: &mut UsWorld) -> bool {
    if !w.settings.surface_grid && w.has_surfaces() {
        log::warn!("usim: the surface grid cannot be turned off while a body has a surface; it stays on");
        w.settings.surface_grid = true;
    }
    w.settings.surface_grid
}

impl UsWorld {
    /// The GPU work of the newest frame, in US's playback order (empty with `Settings::surface_grid` off). Call it
    /// after each `step_frame` and run the jobs before the next step's jobs. A frame's jobs not taken before the next
    /// step are dropped, and their readbacks are never answered (B5: a world whose jobs nobody runs behaves as US
    /// does for a gridless body).
    pub fn take_surface_frame(&mut self) -> SurfaceFrame {
        SurfaceFrame { jobs: std::mem::take(&mut self.surface.frame) }
    }

    /// Sets the atlas height (`Settings::surface_resolution`). `Err` for a value a world cannot take
    /// (`is_allowed_atlas_resolution`: a power of two from 16 to 2048) and once a body has a surface tile (the atlas
    /// is laid out at its size).
    pub fn set_surface_resolution(&mut self, resolution: i32) -> Result<(), UsimError> {
        if !is_allowed_atlas_resolution(resolution) {
            return Err(UsimError::Rejected("surface resolution", "a power of two from 16 to 2048"));
        }
        if self.has_surface_tiles() {
            return Err(UsimError::Rejected("surface resolution", "a body already has a surface tile"));
        }
        self.surface.config.resolution = resolution;
        self.settings.surface_resolution = resolution;
        Ok(())
    }

    /// Turns the surface grid on or off (`Settings::surface_grid`). `Err` for turning it off once a body has a
    /// `Surface`: that body takes its temperature only from the grid's readbacks.
    pub fn set_surface_grid(&mut self, on: bool) -> Result<(), UsimError> {
        if !on && self.has_surfaces() {
            return Err(UsimError::Rejected("surface grid", "a body has a surface"));
        }
        self.settings.surface_grid = on;
        Ok(())
    }

    /// Whether any body has a `Surface`.
    fn has_surfaces(&self) -> bool {
        self.bodies.iter().any(|(_, b)| b.surface.is_some())
    }

    /// Whether any tile is handed out: a body's, or a destroyed body's not yet given back.
    fn has_surface_tiles(&self) -> bool {
        !self.surface.known_cleanups.is_empty()
            || self.bodies.iter().any(|(_, b)| b.surface.is_some_and(|s| s.atlas_index >= 0))
    }

    /// Hands back a readback's data: every source texel of the request, x, y, z, w each (`ReadbackRequest`'s layout),
    /// or an empty slice for a readback that failed. Resolved at that kind's readback system in the next frame.
    /// `Err` for an id that is not in flight (an answer to a request already answered or never made) or data of the
    /// wrong length.
    pub fn give_surface_readback(&mut self, id: ReadbackId, data: &[f32]) -> Result<(), UsimError> {
        self.surface.readbacks.arrive(id, data)
    }

    /// This world's atlas: its size, grid and which body holds which tile.
    pub fn surface_atlas(&self) -> AtlasInfo {
        let c = self.surface.config;
        let t = c.tile_size();
        let tiles = self
            .bodies
            .iter()
            .filter_map(|(id, b)| b.surface.filter(|s| s.atlas_index >= 0).map(|s| (id, s.atlas_index)))
            .collect();
        AtlasInfo {
            resolution: c.resolution as u32,
            domain_size: c.domain_u32(),
            grid_size: c.grid_size as u32,
            tile_size: [t[0] as u32, t[1] as u32],
            material_slots: c.material_slots as u32,
            tiles,
        }
    }

    /// Seeds a body's tile from the game's terrain (BC §5.9; seeding.md §4.1, §4.3-§4.5), US's custom-data path: the
    /// tile becomes the body's `SavedData`, copied over the tile by `SurfaceInitCustomDataSystem` (`CopyFromArray`)
    /// on the frame the body's tile is (re)initialised, after the elevation and temperature seeding, so it wins.
    ///
    /// Per texel: `y = (f32)((h − base) / ER)`, `z = 0`, `w = 0`, `x` = US's starting-temperature profile of the body's
    /// `Temperature.Surface` (STF §5.2.1: `0.86·T` at the poles, `1.0383·T` at the equator, area mean T). With a sea
    /// level `S`: `L = (f32)((S − base) / ER)`; the body gets US's `PendingSeaLevel { Level = L, Water }`, so the water
    /// slot becomes `max(L − y, 0)` on the seeding frame and the composition's water mass follows the measured level
    /// (STF §5.6.1); `Surface.SeaLevel = L·ER` at once (seeding.md §5 item 10; the elevation readback later replaces it
    /// with its curve estimate, as in US).
    ///
    /// Call it after the frame in which the body got its tile (the frame it joined) and before the next `step_frame`,
    /// with a seed of the tile's size (`surface_atlas().tile_size`). `Err` for a body that is gone or being removed,
    /// one with no tile, a seed after that next frame (its seeding has happened), a seed of another size, and
    /// non-finite heights or sea level; nothing is changed then. **Nothing moves on the
    /// first frame** (seeding.md §5) when also: the body's temperature is initialised (`NeedsInitialization` false:
    /// make it with a starting temperature), so no later `StartingTemperature` overwrites x; `0 <= y <= 1`; the radius
    /// does not change (ER stays `(f32)max(ratio·R, 1)`: a body made with `keep_radius`, or a catalog planet above the
    /// hydrostatic gate, keeps it); the grid size does not change later (a `Reorder` resamples the tile); water is the
    /// only liquid; the spin and tidal liquid flow effects are off (`Settings`), or the sea tilts toward the equator
    /// over ~5e4 frames; the simulation starts paused or with heating near steady state.
    pub fn seed_surface(&mut self, body: BodyId, seed: SurfaceSeed) -> Result<(), UsimError> {
        init::seed_surface(self, body, seed)
    }
}

#[cfg(test)]
mod tests;
