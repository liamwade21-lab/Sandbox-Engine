//! The user-edit systems of `SurfaceReactiveGroup` (STF §5.2.3, §5.2.4, §5.4.4, §5.4.5, §5.5.2; SI §5.8, §5.11).
//! Each acts on a body's signal or request (`SurfaceRequests`); the game has no UI that sends them, so they run only
//! when something sets one.

use super::records::{records_bytes, GpuFloat2, GpuFloat3, GpuFloat4};
use super::{
    Access, Constants, GpuJob, GridConstants, InstantPhaseChange, Kernel, Map, MapOffsetConstants, MinMaxAverage,
    PhaseEnum, ReplaceMaterialConstants, SteadyStateConstants, SurfaceMaterial, SurfaceMaterialFlags,
};
use super::geometry::{index_table, sort_by_atlas};
use crate::usim::materials::replace_material;
use crate::usim::world::UsWorld;

/// STF §5.2.4: `SurfaceChangeTemperatureSystem.PrepareDataJob.Execute`: the record `(atlas, value, surface change,
/// mode)`.
fn change_temperature_record(s: &super::Surface, c: &super::ChangeTemperature) -> GpuFloat4 {
    let sc = if c.surface_change { 1.0 } else { 0.0 };
    let cur = if c.surface_change { s.temperature_surface } else { s.temperature_sea_level };
    let a = s.atlas_index as f32;
    let (value, mode) = match c.change {
        MinMaxAverage::Average if cur.z > 0.0 => (c.value / cur.z, 1.0),
        MinMaxAverage::Average => (c.value, 2.0),
        MinMaxAverage::Min if c.value < cur.y => (c.value - cur.y, 5.0),
        MinMaxAverage::Min => (c.value, 3.0),
        MinMaxAverage::Max if c.value > cur.x => (c.value - cur.x, 5.0),
        MinMaxAverage::Max => (c.value, 4.0),
    };
    GpuFloat4 { value: [a, value, sc, mode] }
}

/// STF §5.2.4: `SurfaceChangeTemperatureSystem.OnUpdate` and its dispatch (no atlas-index guard: STF §5; the
/// kernel's `seaLvlTmpBuffer` is never uploaded in US, so it is zeros).
// quirk kept (STF §5.2.4, §7): the kernel's min/max bounds read that never-uploaded buffer.
pub(crate) fn surface_change_temperature_system(w: &mut UsWorld) {
    let mut records = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if let (Some(s), Some(c)) = (b.surface, b.surface_requests.change_temperature) {
            records.push(change_temperature_record(&s, &c));
        }
    }
    if records.is_empty() {
        return;
    }
    let size = w.surface.atlas_size();
    let job = GpuJob::new(Kernel::ChangeTemperature, Constants::Grid(GridConstants::default()), records.len() as u32)
        .buffer("seaLvlTmpBuffer", vec![0u8; records.len() * 12])
        .buffer("dataBuffer", records_bytes(&records))
        .buffer("perObjectData", Vec::new())
        .texture("datamap", Map::Datamap, Access::ReadWrite, size);
    w.surface.add(job);
}

/// STF §5.2.3: `SurfaceSteadyStateTemperatureSystem` ("stabilize temperature"): `(atlas, notLocked)` with
/// `notLocked = |1 − (2π/|ω|) / orbitPeriod| >= 0.01`, and the `SteadyStateTemperature` dispatch.
pub(crate) fn surface_steady_state_temperature_system(w: &mut UsWorld) {
    let mut records = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let Some(s) = b.surface else { continue };
        if !b.surface_requests.steady_state {
            continue;
        }
        let period = 6.2831854820251465 / b.angular_velocity.value.length();
        let not_locked = (1.0 - period / b.orbital_info.orbit_state.orbit_period).abs() >= 0.01;
        records.push(GpuFloat2 { value: [s.atlas_index as f32, if not_locked { 1.0 } else { 0.0 }] });
    }
    if records.is_empty() {
        return;
    }
    let size = w.surface.atlas_size();
    let constants = Constants::SteadyState(SteadyStateConstants::default());
    let job = GpuJob::new(Kernel::SteadyStateTemperature, constants, records.len() as u32)
        .buffer("dataBuffer", records_bytes(&records))
        .buffer("_RadiativeSources", Vec::new())
        .buffer("perObjectData", Vec::new())
        .buffer("perObjectTransform", Vec::new())
        .texture("target", Map::Datamap, Access::ReadWrite, size);
    w.surface.add(job);
}

/// STF §1: `SurfacePaintSystem` is not built: its compute shader field (`surfacePaint`) is null in US's
/// `SurfaceSimulationManagedData`, and this game has no paint tool.
pub(crate) fn surface_paint_system(_w: &mut UsWorld) {}

/// STF §5.4.4: `SurfaceClearFlowSystem`: `float4(atlas, phases)` per body with a `ClearFlow` signal, and the
/// `ClearFlow` dispatch (x clears the liquid flow, y the gas flow).
pub(crate) fn surface_clear_flow_system(w: &mut UsWorld) {
    let mut records = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if let (Some(s), Some(p)) = (b.surface, b.surface_requests.clear_flow) {
            records.push(GpuFloat4 { value: [s.atlas_index as f32, p.x, p.y, p.z] });
        }
    }
    if records.is_empty() {
        return;
    }
    let size = w.surface.atlas_size();
    let job = GpuJob::new(Kernel::ClearFlow, Constants::Grid(GridConstants::default()), records.len() as u32)
        .buffer("dataBuffer", records_bytes(&records))
        .texture("liquidFlowMap", Map::LiquidFlow, Access::ReadWrite, size)
        .texture("gasFlowMap", Map::GasFlow, Access::ReadWrite, size);
    w.surface.add(job);
}

/// SI §5.11: `SurfaceLaserSystem` is not built: this game has no laser tool, so no `LaserEvent` is ever made.
pub(crate) fn surface_laser_system(_w: &mut UsWorld) {}

/// Queues one `Batch` job per material-map batch over sorted `GpuFloat3` records (`DispatchPipeline` + `Batch`).
fn queue_batched(w: &mut UsWorld, kernel: Kernel, mut records: Vec<GpuFloat3>, extra: impl Fn(GpuJob) -> GpuJob) {
    if records.is_empty() {
        return;
    }
    sort_by_atlas(&mut records, |r| r.value[0]);
    let table = index_table(&records.iter().map(|r| r.value[0]).collect::<Vec<_>>());
    let (data, index) = (records_bytes(&records), records_bytes(&table));
    for batch in 0..w.surface.config.batches() {
        let constants = Constants::MapOffset(MapOffsetConstants { map_index_offset: (batch * 4) as f32, ..Default::default() });
        let job = extra(GpuJob::new(kernel, constants, table.len() as u32).buffer("indexBuffer", index.clone()).buffer("dataBuffer", data.clone()));
        let job = w.surface.with_batch_maps(job, batch);
        w.surface.add(job);
    }
}

/// SI §5.8: `SurfaceReplaceMaterialSystem`: the `From` entry is renamed `To`; if `To` was tracked too, the kernel adds
/// the `To` slot's map into the `From` slot's and zeroes the `To` slot's (`map1 += map0; map0 = 0`, `map0` = the `To`
/// slot); the buckets merge (`materials::replace_material`).
// quirk kept (SI §5.8): both entries stay, now with one ID, and `OccupiedMaterialSlots` is unchanged.
pub(crate) fn surface_replace_material_system(w: &mut UsWorld) {
    let mut records = Vec::new();
    let mut pairs: Vec<[i32; 2]> = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let (Some(s), Some(r)) = (b.surface, b.surface_requests.replace_material) else { continue };
        let Some(materials) = b.surface_materials.as_mut() else { continue };
        if r.from_material_id == r.to_material_id {
            continue;
        }
        if let Some(k) = materials.iter().position(|m| m.material_id == r.from_material_id) {
            let to = materials.iter().position(|m| m.material_id == r.to_material_id);
            materials[k].material_id = r.to_material_id;
            if let Some(t) = to {
                let pair = [materials[t].map_index, materials[k].map_index];
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
                records.push(GpuFloat3 { value: [s.atlas_index as f32, pair[0] as f32, pair[1] as f32] });
            }
        }
        replace_material(&mut b.material_buckets, r.from_material_id, r.to_material_id);
    }
    if records.is_empty() {
        return;
    }
    sort_by_atlas(&mut records, |r| r.value[0]);
    let table = index_table(&records.iter().map(|r| r.value[0]).collect::<Vec<_>>());
    let (data, index) = (records_bytes(&records), records_bytes(&table));
    let size = w.surface.atlas_size();
    // One dispatch per distinct (To slot, From slot) pair (`uniqueFromTo`; US's hash-set order, the port's first-seen).
    for [to, from] in pairs {
        let constants =
            Constants::ReplaceMaterial(ReplaceMaterialConstants { map_index_pair: [to as f32, from as f32], ..Default::default() });
        let job = GpuJob::new(Kernel::ReplaceMaterial, constants, table.len() as u32)
            .buffer("indexBuffer", index.clone())
            .buffer("dataBuffer", data.clone())
            .texture("map0", Map::Material(to as u8), Access::ReadWrite, size)
            .texture("map1", Map::Material(from as u8), Access::ReadWrite, size);
        w.surface.add(job);
    }
}

/// STF §5.5.2: `SurfaceInstantPhaseChangeSystem.SurfaceReady`: an index, some materials, none `Fresh`.
fn surface_ready(s: &super::Surface, materials: &[SurfaceMaterial]) -> bool {
    s.atlas_index >= 0 && !materials.is_empty() && materials.iter().all(|m| m.flags != SurfaceMaterialFlags::Fresh)
}

/// STF §5.5.2: `RequestCovers`.
fn request_covers(r: &InstantPhaseChange, m: &SurfaceMaterial) -> bool {
    if r.material_id > 0 {
        return m.material_id == r.material_id;
    }
    if r.map_index >= 0 {
        return m.map_index == r.map_index;
    }
    true
}

/// STF §5.5.2: `SurfaceInstantPhaseChangeSystem` (`PreparePhaseChangeJob` and the `InstantPhaseChange` batches): a
/// request waits until the surface is ready, then is consumed; `Phase.None` is consumed at once.
pub(crate) fn surface_instant_phase_change_system(w: &mut UsWorld) {
    let mut records = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let (Some(s), Some(r)) = (b.surface, b.surface_requests.instant_phase_change) else { continue };
        let Some(materials) = b.surface_materials.as_ref() else { continue };
        if r.phase == PhaseEnum::None {
            b.surface_requests.instant_phase_change = None;
            continue;
        }
        if !surface_ready(&s, materials) {
            continue;
        }
        for m in materials.iter().filter(|m| request_covers(&r, m)) {
            records.push(GpuFloat3 { value: [s.atlas_index as f32, m.map_index as f32, r.phase as i32 as f32] });
        }
        b.surface_requests.instant_phase_change = None;
    }
    let size = w.surface.atlas_size();
    queue_batched(w, Kernel::InstantPhaseChange, records, |job| {
        job.texture("datamap", Map::Datamap, Access::Read, size)
            .buffer("perObjectData", Vec::new())
            .buffer("materialIndices", Vec::new())
            .buffer("materialData", Vec::new())
    });
}

/// STF §5.4.5: `SurfaceRedistGasSystem` ("stabilize gas"): every slot's gas pressure becomes
/// `GasMass·(G·M/R²)/(4πR²)` (f64, then f32), and the `RedistributeGas` batches.
pub(crate) fn surface_redist_gas_system(w: &mut UsWorld) {
    let g = w.config.g;
    let mut records = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let (Some(s), Some(materials)) = (b.surface, b.surface_materials.as_ref()) else { continue };
        if !b.surface_requests.redist_gas {
            continue;
        }
        let r2 = b.radius.value * b.radius.value;
        let k = (g * b.mass.value / r2) / (12.566370964050293 * r2);
        for m in materials {
            records.push(GpuFloat3 { value: [s.atlas_index as f32, m.map_index as f32, (m.gas_mass() as f64 * k) as f32] });
        }
    }
    queue_batched(w, Kernel::RedistributeGas, records, |job| job);
}
