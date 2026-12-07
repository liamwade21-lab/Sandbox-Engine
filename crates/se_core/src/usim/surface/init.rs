//! `SurfaceInitGroup` (SI §4, §5.3, §5.4; STF §5.2.1; seeding.md): elevation and temperature seeding, the elevation
//! range following the radius, the custom-data copy; and `UsWorld::seed_surface`'s conversion (BC §5.9).

use super::geometry::{index_table, sort_by_atlas};
use super::records::{records_bytes, GpuFloat2, GpuFloat4, GpuInt2, GpuVolumeChange, HeightSampleData};
use super::{
    Access, Constants, GpuJob, GridConstants, HeightMap, InitializeElevationConstants, Kernel, Map, MapOffsetConstants,
    PendingSeaLevel, SeededSeaLevel, SurfaceSeed, TextureUpload, Textures,
};
use crate::usim::body::Tags;
use crate::usim::ids::BodyId;
use crate::usim::materials::{determine_celestial_type, material, WATER};
use crate::usim::world::{Command, CommandBuffer, UsWorld, UsimError};

/// SI §5.3, seeding.md §4.2: `SurfaceInitElevationSystem.OnUpdate` (`SurfaceInitElevationSystem.cs:243-281`): bodies
/// with `InitializeSurface` or `InitializeElevation` (and `Textures`) bump `ScaleEpoch` and get a `HeightSampleData`
/// from their appearance's height maps (`Body::height_maps`; [`HeightMaps::textures`] with the type now). A body with
/// no appearance keeps `Textures`' defaults (mix 0, no flips, offset 0) and Unity's grey maps: `y = 0·v1 + 0·v2 − z`.
pub(crate) fn surface_init_elevation_system(w: &mut UsWorld) {
    let g = w.config.g;
    let mut pending: Vec<(HeightSampleData, [Map; 2])> = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let r = b.surface_requests;
        if !b.tags.contains(Tags::TEXTURES) || !(r.initialize_surface || r.initialize_elevation) {
            continue;
        }
        let ty = determine_celestial_type(b.mass.value, b.radius.value, b.composition.gas_thickness, g);
        let maps = b.height_maps;
        let Some(s) = b.surface.as_mut() else { continue };
        s.scale_epoch += 1;
        let (textures, bound) = match maps {
            Some(m) => (m.textures(ty), m.maps.map(bound_map)),
            None => (Textures::default(), [Map::Gray; 2]),
        };
        pending.push((textures.sample_data(s.atlas_index), bound));
    }
    if pending.is_empty() {
        return;
    }
    // `DispatchWork`: the records grouped by heightmap pair in first-seen order, all in one buffer, then one dispatch
    // per pair with its maps and `_BaseIndex`.
    let mut pairs: Vec<([Map; 2], Vec<HeightSampleData>)> = Vec::new();
    for (record, bound) in pending {
        match pairs.iter_mut().find(|(p, _)| *p == bound) {
            Some((_, group)) => group.push(record),
            None => pairs.push((bound, vec![record])),
        }
    }
    let records: Vec<HeightSampleData> = pairs.iter().flat_map(|(_, group)| group.iter().copied()).collect();
    let bytes = records_bytes(&records);
    let size = w.surface.atlas_size();
    let mut base_index = 0;
    for ([hm1, hm2], group) in pairs {
        let constants = Constants::InitializeElevation(InitializeElevationConstants { base_index, ..Default::default() });
        let job = GpuJob::new(Kernel::InitializeElevation, constants, group.len() as u32)
            .texture("heightmap1", hm1, Access::Read, w.surface.map_size(hm1))
            .texture("heightmap2", hm2, Access::Read, w.surface.map_size(hm2))
            .buffer("dataBuffer", bytes.clone())
            .texture("target", Map::Datamap, Access::ReadWrite, size);
        w.surface.add(job);
        base_index += group.len() as i32;
    }
}

/// The texture a height map is bound as: an empty source is `ResourceDB`'s `blank_elevation`, Unity's grey texture.
fn bound_map(map: HeightMap) -> Map {
    match map {
        HeightMap::Blank => Map::Gray,
        other => Map::HeightMap(other),
    }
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
    if let Some(seeded) = s.seeded_sea_level.as_mut() {
        seeded.level *= k;
    }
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
/// source, `DataSeedMap`, is empty for every catalog body (seeding.md §2). The seed is turned into texels here, once,
/// straight into the upload (`SavedSeed::texels`).
pub(crate) fn surface_init_custom_data_system(w: &mut UsWorld) {
    let mut entries: Vec<(i32, SavedSeed)> = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let Some(s) = b.surface else { continue };
        if !b.surface_requests.initialize_surface || b.managed.is_none() {
            continue;
        }
        if let Some(k) = w.surface.saved_data.iter().position(|seed| seed.body == id) {
            entries.push((s.atlas_index, w.surface.saved_data.swap_remove(k)));
        }
    }
    let atlas = w.surface.atlas_size();
    let black = w.surface.map_size(Map::Black);
    let mut entries = entries.into_iter().peekable();
    while entries.peek().is_some() {
        let chunk: Vec<(i32, SavedSeed)> = entries.by_ref().take(5).collect();
        let mut job = GpuJob::new(Kernel::CopyFromArray, Constants::Grid(GridConstants::default()), chunk.len() as u32);
        let mut records = Vec::new();
        let mut chunk = chunk.into_iter();
        for (k, name) in ["texture0", "texture1", "texture2", "texture3", "texture4"].into_iter().enumerate() {
            match chunk.next() {
                Some((atlas_index, seed)) => {
                    let map = Map::Seed(w.surface.next_seed);
                    w.surface.next_seed = w.surface.next_seed.wrapping_add(1);
                    let size = seed.size;
                    job.uploads.push(TextureUpload { map, size, texels: seed.texels() });
                    job = job.texture(name, map, Access::Read, size);
                    records.push(GpuInt2 { value: [atlas_index, k as i32] });
                }
                None => job = job.texture(name, Map::Black, Access::Read, black),
            }
        }
        let job = job.buffer("dataBuffer", records_bytes(&records)).texture("target", Map::Datamap, Access::ReadWrite, atlas);
        w.surface.add(job);
    }
}

/// A body's tile seed waiting for its seeding frame (`UsWorld::seed_surface`): the game's heights as given, and what
/// turns them into the tile's texels.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SavedSeed {
    pub body: BodyId,
    /// Texels (width, height).
    pub size: [u32; 2],
    heights_m: Vec<f32>,
    base_m: f64,
    /// m: the tile's `ElevationRange` at the seed.
    elevation_range: f64,
    /// K: the sea-level temperature the `StartingTemperature` profile is built from.
    temperature: f32,
}

impl SavedSeed {
    /// seeding.md §4.3: `(StartingTemperature profile, (h − base) / ER, 0, 0)` per texel, row-major from row 0.
    pub(crate) fn texels(&self) -> Vec<[f32; 4]> {
        let [width, height] = self.size;
        let mut texels = Vec::with_capacity(self.heights_m.len());
        for (j, row) in self.heights_m.chunks_exact(width as usize).enumerate() {
            let x = starting_temperature(self.temperature, j as u32, height);
            let (base, er) = (self.base_m, self.elevation_range);
            texels.extend(row.iter().map(|&h| [x, ((h as f64 - base) / er) as f32, 0.0, 0.0]));
        }
        texels
    }
}

/// STF §5.2.1: the `StartingTemperature` profile for tile row `lj` of `rows` (f32, as the kernel computes it).
pub(crate) fn starting_temperature(t: f32, lj: u32, rows: u32) -> f32 {
    (std::f32::consts::PI / rows as f32 * lj as f32).sin().abs() * (t * 0.13999999) * 1.2732395 + t * 0.86
}

/// The reductions' area weight of tile row `j` of `rows` (`band_area` without its constant `dLon`; SI §5.9).
fn band_weight(j: u32, rows: u32) -> f64 {
    let d = std::f64::consts::PI / rows as f64;
    ((j as f64 * d).cos() - ((j + 1) as f64 * d).cos()).abs()
}

/// seeding.md §4.3-§4.5: `UsWorld::seed_surface`. The seed is checked in one pass over its heights and kept as given
/// (`SavedSeed`); its texels are made at the seeding frame.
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
    let SurfaceSeed { width, height, heights_m, base_m, sea_level_m } = seed;
    if [width as i64, height as i64] != [tile[0] as i64, tile[1] as i64] {
        return Err(UsimError::Rejected("seed", "its size is not the tile's (AtlasInfo::tile_size)"));
    }
    if heights_m.len() as u64 != width as u64 * height as u64 {
        return Err(UsimError::Rejected("seed", "heights do not fill width × height"));
    }
    if !base_m.is_finite() || !heights_m.iter().all(|h| h.is_finite()) {
        return Err(UsimError::NotFinite("seed heights"));
    }
    if sea_level_m.is_some_and(|l| !l.is_finite()) {
        return Err(UsimError::NotFinite("seed sea level"));
    }
    let er = s.elevation_range as f64;
    let level = sea_level_m.map(|level| ((level - base_m) / er) as f32);
    let mut temperature = b.temperature.map_or(0.0, |t| t.surface);
    if w.quirks.p2_seed_temperature_lapse {
        // P2 fix (US's behaviour: `SurfaceInitTemperatureSystem.cs:142, :439` seed `StartingTemperature` with
        // `Temperature.Surface` as the sea-level temperature; `ReduceTemperatureSelectChannel` with `useLapse = 1` then
        // reads `max(T_sl − lapse·max(y·ER − seaLevel, 0), 0)`): the profile from `t + L`, `L` the reductions' area mean of `lapse · max(y·ER − seaLevel, 0)` (the
        // kernel's f32 terms) over the seed, with the lapse `SurfaceSharedDataSystem` will give the body.
        let mut tile_now = s;
        if !tile_now.readback_received {
            tile_now.temperature_sea_level = glam::Vec3::splat(temperature);
        }
        let g = w.config.g;
        let gravity = super::shared::clamp_f32(g * b.mass.value / (b.radius.value * b.radius.value));
        let ty = determine_celestial_type(b.mass.value, b.radius.value, b.composition.gas_thickness, g);
        let lapse = super::shared::lapse_rate(b.atmosphere.as_ref(), gravity, &tile_now, ty, w.settings.cmb_temperature);
        let sea = level.map_or(s.sea_level, |l| l * s.elevation_range);
        let (mut land, mut area) = (0.0f64, 0.0f64);
        for (j, row) in heights_m.chunks_exact(width as usize).enumerate() {
            let weight = band_weight(j as u32, height);
            let sum: f64 = row
                .iter()
                .map(|&h| (((h as f64 - base_m) / er) as f32 * s.elevation_range - sea).max(0.0) as f64)
                .sum();
            land += weight * sum;
            area += weight * width as f64;
        }
        if area > 0.0 {
            temperature += (lapse * land / area) as f32;
        }
    }
    // quirk kept with the switch off (P2; `SurfaceInitTemperatureSystem.cs:142, :439`): the seed's sea-level profile is
    // built from `Temperature.Surface` itself.
    w.surface.saved_data.retain(|saved| saved.body != id);
    w.surface.saved_data.push(SavedSeed {
        body: id,
        size: [width, height],
        heights_m,
        base_m,
        elevation_range: er,
        temperature,
    });
    if let Some(l) = level {
        let keep = w.quirks.p3_seeded_sea_level_kept;
        if let Some(b) = w.bodies.get_mut(id) {
            b.surface_requests.pending_sea_level = Some(PendingSeaLevel { level: l, material_id: WATER, target_volume: 0.0 });
            b.surface_requests.pending_sea_level_enabled = true;
            if let Some(s) = b.surface.as_mut() {
                s.sea_level = l * s.elevation_range;
                // P3 fix (US's behaviour: `ResolveElevationReadbackJob.cs:158-191` replaces it on the first answer):
                // the elevation answers keep this level until the tracked liquid volume changes.
                s.seeded_sea_level = keep.then_some(SeededSeaLevel { level: s.sea_level, volume: 0.0 });
            }
        }
    }
    Ok(())
}
