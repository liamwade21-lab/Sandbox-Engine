//! `SurfaceInitGroup` (SI §4, §5.3, §5.4; STF §5.2.1; seeding.md): elevation and temperature seeding, the elevation
//! range following the radius, the custom-data copy; and `UsWorld::seed_surface`'s conversion (BC §5.9).

use super::geometry::{index_table, sort_by_atlas};
use super::records::{records_bytes, GpuFloat2, GpuFloat4, GpuInt2, GpuVolumeChange, HeightSampleData};
use super::{
    Access, Constants, GpuJob, GridConstants, InitializeElevationConstants, Kernel, Map, MapOffsetConstants,
    PendingSeaLevel, SurfaceSeed, TextureUpload,
};
use crate::usim::body::Tags;
use crate::usim::ids::BodyId;
use crate::usim::materials::{material, WATER};
use crate::usim::world::{Command, CommandBuffer, UsWorld, UsimError};

/// SI §5.3: `SurfaceInitElevationSystem.OnUpdate`: bodies with `InitializeSurface` or `InitializeElevation` (and
/// `Textures`) bump `ScaleEpoch` and get a `HeightSampleData`. No body here has an `AppearanceComponent`, so both
/// heightmaps are Unity's grey texture and `Textures.heightMapMix` keeps its default 0: the kernel writes
/// `y = 0·v1 + 0·v2 − z`.
pub(crate) fn surface_init_elevation_system(w: &mut UsWorld) {
    let mut records = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let r = b.surface_requests;
        if !b.tags.contains(Tags::TEXTURES) || !(r.initialize_surface || r.initialize_elevation) {
            continue;
        }
        let Some(s) = b.surface.as_mut() else { continue };
        s.scale_epoch += 1;
        // `Textures` defaults: mix (0, 0), no flips, offset 0 (`HeightMapOffset / 360`).
        records.push(HeightSampleData { atlas_index: s.atlas_index, ..Default::default() });
    }
    if records.is_empty() {
        return;
    }
    // `DispatchWork`: records grouped by heightmap pair (one pair here), one dispatch per pair with `_BaseIndex`.
    let size = w.surface.atlas_size();
    let gray = w.surface.map_size(Map::Gray);
    let constants = Constants::InitializeElevation(InitializeElevationConstants { base_index: 0, ..Default::default() });
    let job = GpuJob::new(Kernel::InitializeElevation, constants, records.len() as u32)
        .texture("heightmap1", Map::Gray, Access::Read, gray)
        .texture("heightmap2", Map::Gray, Access::Read, gray)
        .buffer("dataBuffer", records_bytes(&records))
        .texture("target", Map::Datamap, Access::ReadWrite, size);
    w.surface.add(job);
}

/// STF §5.2.1: `SurfaceInitTemperatureSystem.OnUpdate`: `CollectSignalSeedsJob` (bodies with `InitializeSurface`:
/// seed `Temperature.Surface`, or ask again later with `InitializeTemperature` while `NeedsInitialization`), then
/// `CollectRequestSeedsJob` (the pending requests whose temperature is ready), and one `StartingTemperature` dispatch.
pub(crate) fn surface_init_temperature_system(w: &mut UsWorld) {
    let mut seeds = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let (Some(s), Some(t)) = (b.surface, b.temperature) else { continue };
        if !b.surface_requests.initialize_surface {
            continue;
        }
        if t.needs_initialization {
            w.queue(
                CommandBuffer::EndSimulation,
                Command::EditBody(id, Box::new(|b| b.surface_requests.initialize_temperature = true)),
            );
        } else {
            seeds.push(GpuFloat2 { value: [s.atlas_index as f32, t.surface] });
        }
    }
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let (Some(s), Some(t)) = (b.surface, b.temperature) else { continue };
        if b.surface_requests.initialize_temperature && !t.needs_initialization && s.atlas_index >= 0 {
            seeds.push(GpuFloat2 { value: [s.atlas_index as f32, t.surface] });
            b.surface_requests.initialize_temperature = false;
        }
    }
    if seeds.is_empty() {
        return;
    }
    let size = w.surface.atlas_size();
    let job = GpuJob::new(Kernel::StartingTemperature, Constants::Grid(GridConstants::default()), seeds.len() as u32)
        .buffer("dataBuffer", records_bytes(&seeds))
        .texture("target", Map::Datamap, Access::ReadWrite, size);
    w.surface.add(job);
}

/// SI §5.4: `ElevationRangeDataJob.Execute`: the elevation range follows the radius; a rescale scales every tracked
/// material map by `s = (ER/newER)·(LastRadius/R)²` (mode 1). `None`: nothing to emit.
pub(super) fn elevation_range_job(s: &mut super::Surface, radius: f64) -> Option<f32> {
    if s.elevation_range == 0.0 {
        s.elevation_range = (radius * s.elevation_to_radius_ratio).max(1.0) as f32;
    }
    if s.last_radius == 0.0 {
        s.last_radius = radius;
    }
    if radius <= 0.0 {
        return None;
    }
    let er = s.elevation_range;
    let new_er = (s.elevation_to_radius_ratio * radius).max(1.0) as f32;
    if er == new_er || new_er <= 0.0 || (new_er - er).abs() < 0.005f32 * er {
        return None;
    }
    let scale = (er / new_er) * ((s.last_radius / radius).powf(2.0) as f32);
    if !scale.is_finite() {
        return None;
    }
    let k = new_er / er;
    s.sea_level *= k;
    s.elevation *= k;
    s.elevation_range = new_er;
    s.last_radius = radius;
    s.scale_epoch += 1;
    Some(scale)
}

/// SI §5.4: `SurfaceElevationRangeSystem.OnUpdate` and its `DispatchWork` (`ChangeMaterialVolume` mode 1 over the
/// material maps, then `ScaleFlow` with `float4(atlas, s, s, 0)` per tile).
pub(crate) fn surface_elevation_range_system(w: &mut UsWorld) {
    let mut records = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let radius = b.radius.value;
        let (Some(s), Some(materials)) = (b.surface.as_mut(), b.surface_materials.as_ref()) else { continue };
        let Some(scale) = elevation_range_job(s, radius) else { continue };
        for m in materials {
            if material(m.material_id).is_some() {
                records.push(GpuVolumeChange {
                    mode: 1.0,
                    index: [s.atlas_index as f32, m.map_index as f32],
                    value: [scale; 3],
                });
            }
        }
    }
    queue_volume_changes(w, records, |r| [r.value[0], r.value[1]]);
}

/// The `ChangeMaterialVolume` batches and the `ScaleFlow` that follow a volume-change pipeline (SI §5.4, §5.8):
/// `flow` gives each index-table entry's (liquid, gas) flow scale from its first record.
pub(crate) fn queue_volume_changes(
    w: &mut UsWorld,
    mut records: Vec<GpuVolumeChange>,
    flow: impl Fn(&GpuVolumeChange) -> [f32; 2],
) {
    if records.is_empty() {
        return;
    }
    sort_by_atlas(&mut records, |r| r.index[0]);
    let table = index_table(&records.iter().map(|r| r.index[0]).collect::<Vec<_>>());
    let data = records_bytes(&records);
    let index = records_bytes(&table);
    for batch in 0..w.surface.config.batches() {
        let constants = Constants::MapOffset(MapOffsetConstants { map_index_offset: (batch * 4) as f32, ..Default::default() });
        let job = GpuJob::new(Kernel::ChangeMaterialVolume, constants, table.len() as u32)
            .buffer("indexBuffer", index.clone())
            .buffer("dataBuffer", data.clone())
            .buffer("perObjectData", Vec::new());
        let job = w.surface.with_batch_maps(job, batch);
        w.surface.add(job);
    }
    let scales: Vec<GpuFloat4> = table
        .iter()
        .map(|e| {
            let [l, g] = flow(&records[e.start as usize]);
            GpuFloat4 { value: [e.atlas_index as f32, l, g, 0.0] }
        })
        .collect();
    queue_scale_flow(w, scales);
}

/// STF §5.4.4: a `ScaleFlow` dispatch over `float4(atlas, liquid scale, gas scale, 0)` records.
pub(crate) fn queue_scale_flow(w: &mut UsWorld, scales: Vec<GpuFloat4>) {
    let size = w.surface.atlas_size();
    let job = GpuJob::new(Kernel::ScaleFlow, Constants::Grid(GridConstants::default()), scales.len() as u32)
        .buffer("dataBuffer", records_bytes(&scales))
        .texture("liquidFlowMap", Map::LiquidFlow, Access::ReadWrite, size)
        .texture("gasFlowMap", Map::GasFlow, Access::ReadWrite, size);
    w.surface.add(job);
}

/// seeding.md §4.1: `SurfaceInitCustomDataSystem.OnUpdate`: a body with `InitializeSurface` and a `SavedData` tile
/// gets it copied over its tile (`MultiBlitBatcher`: up to five textures per `CopyFromArray` dispatch). US's other
/// source, `DataSeedMap`, is empty for every catalog body (seeding.md §2).
pub(crate) fn surface_init_custom_data_system(w: &mut UsWorld) {
    let mut entries: Vec<(i32, Vec<[f32; 4]>, [u32; 2])> = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let Some(s) = b.surface else { continue };
        if !b.surface_requests.initialize_surface || b.managed.is_none() {
            continue;
        }
        if let Some((_, texels, size)) = w.surface.saved_data.iter().find(|(k, _, _)| *k == id) {
            entries.push((s.atlas_index, texels.clone(), *size));
        }
    }
    let atlas = w.surface.atlas_size();
    let black = w.surface.map_size(Map::Black);
    for chunk in entries.chunks(5) {
        let mut job = GpuJob::new(Kernel::CopyFromArray, Constants::Grid(GridConstants::default()), chunk.len() as u32);
        let mut records = Vec::new();
        for k in 0..5 {
            let name = ["texture0", "texture1", "texture2", "texture3", "texture4"][k];
            match chunk.get(k) {
                Some((atlas_index, texels, size)) => {
                    let map = Map::Seed(w.surface.next_seed);
                    w.surface.next_seed = w.surface.next_seed.wrapping_add(1);
                    job.uploads.push(TextureUpload { map, size: *size, texels: texels.clone() });
                    job = job.texture(name, map, Access::Read, *size);
                    records.push(GpuInt2 { value: [*atlas_index, k as i32] });
                }
                None => job = job.texture(name, Map::Black, Access::Read, black),
            }
        }
        let job = job.buffer("dataBuffer", records_bytes(&records)).texture("target", Map::Datamap, Access::ReadWrite, atlas);
        w.surface.add(job);
    }
}

/// STF §5.2.1: the `StartingTemperature` profile for tile row `lj` of `rows` (f32, as the kernel computes it).
pub(crate) fn starting_temperature(t: f32, lj: u32, rows: u32) -> f32 {
    (std::f32::consts::PI / rows as f32 * lj as f32).sin().abs() * (t * 0.13999999) * 1.2732395 + t * 0.86
}

/// seeding.md §4.3-§4.5: `UsWorld::seed_surface`.
pub(crate) fn seed_surface(w: &mut UsWorld, id: BodyId, seed: SurfaceSeed) -> Result<(), UsimError> {
    let b = w.live_body(id).ok_or(UsimError::NoSuchBody(id))?;
    if b.destroy_entity.is_some() {
        return Err(UsimError::Rejected("seed", "the body is being removed"));
    }
    let Some(s) = b.surface.filter(|s| s.atlas_index >= 0) else {
        return Err(UsimError::Rejected("seed", "the body has no surface tile"));
    };
    // The tile is seeded by the next frame's `SurfaceInitCustomDataSystem`, which reads the `InitializeSurface` signal
    // the indexer gave with the tile; once that frame has run the copy would never happen.
    if !b.surface_requests.initialize_surface {
        return Err(UsimError::Rejected("seed", "the tile's seeding frame has passed"));
    }
    let tile = w.surface.config.tile_size();
    if [seed.width as i64, seed.height as i64] != [tile[0] as i64, tile[1] as i64] {
        return Err(UsimError::Rejected("seed", "its size is not the tile's (AtlasInfo::tile_size)"));
    }
    if seed.heights_m.len() as u64 != seed.width as u64 * seed.height as u64 {
        return Err(UsimError::Rejected("seed", "heights do not fill width × height"));
    }
    if !seed.base_m.is_finite() || seed.heights_m.iter().any(|h| !h.is_finite()) {
        return Err(UsimError::NotFinite("seed heights"));
    }
    if seed.sea_level_m.is_some_and(|l| !l.is_finite()) {
        return Err(UsimError::NotFinite("seed sea level"));
    }
    let er = s.elevation_range as f64;
    let t = b.temperature.map_or(0.0, |t| t.surface);
    let mut texels = Vec::with_capacity(seed.heights_m.len());
    for j in 0..seed.height {
        let x = starting_temperature(t, j, seed.height);
        for i in 0..seed.width {
            let h = seed.heights_m[j as usize * seed.width as usize + i as usize] as f64;
            texels.push([x, ((h - seed.base_m) / er) as f32, 0.0, 0.0]);
        }
    }
    w.surface.saved_data.retain(|(k, _, _)| *k != id);
    w.surface.saved_data.push((id, texels, [seed.width, seed.height]));
    if let Some(level) = seed.sea_level_m {
        let l = ((level - seed.base_m) / er) as f32;
        if let Some(b) = w.bodies.get_mut(id) {
            b.surface_requests.pending_sea_level = Some(PendingSeaLevel { level: l, material_id: WATER, target_volume: 0.0 });
            b.surface_requests.pending_sea_level_enabled = true;
            if let Some(s) = b.surface.as_mut() {
                s.sea_level = l * s.elevation_range;
            }
        }
    }
    Ok(())
}
