//! `SurfaceAdvanceSimSystem` (SI §4, STF §4): the per-frame kernel chain over every tile, and the unbuilt cell
//! inspector.

use super::records::{records_bytes, GpuInt};
use super::{
    Access, ComputeTemperatureConstants, Constants, FlowConstants, GpuJob, GridConstants, Kernel, Map,
    MapOffsetConstants, PhaseChangeConstants, PhaseColorsConstants,
};
use crate::usim::world::UsWorld;

/// STF §4: `SurfaceAdvanceSimSystem.OnUpdate` (`PrepareDataJob`: each tile's atlas index, bodies with `Surface` and
/// `SurfaceCleanup`) and its `DispatchWork`: CombineMaterials, the phase colours (render), the temperature step,
/// diffusion, out- and in-flow, phase change (each gated as STF §4 lists), the normals (render), then the influence
/// map cleared.
pub(crate) fn surface_advance_sim_system(w: &mut UsWorld) {
    let indices: Vec<GpuInt> = w
        .live_ids()
        .into_iter()
        .filter_map(|id| w.live_body(id))
        .filter(|b| b.surface_cleanup.is_some())
        .filter_map(|b| b.surface.map(|s| GpuInt { value: s.atlas_index }))
        .collect();
    if indices.is_empty() {
        return;
    }
    let count = indices.len() as u32;
    let index = records_bytes(&indices);
    let delta = w.state.advance_time as f32;
    let s = w.settings.clone();
    let config = w.surface.config;
    let size = w.surface.atlas_size();
    let mut jobs = Vec::new();
    // `CombineMaterials`: the first batch writes, later ones add (`_MapIndexOffset`).
    for batch in 0..config.batches() {
        let c = Constants::MapOffset(MapOffsetConstants { map_index_offset: (batch * 4) as f32, ..Default::default() });
        let job = GpuJob::new(Kernel::CombineMaterials, c, count).buffer("indexBuffer", index.clone());
        let job = w.surface.with_batch_maps(job, batch).texture("target", Map::AccumulatedPhase, Access::ReadWrite, size);
        jobs.push(job);
    }
    // `CreatePhaseColors` (render only).
    // quirk kept (STF §4): `Mathf.CeilToInt(MaterialSlots / 4)` divides in integers first, so slots past a multiple
    // of 4 get no colour batch.
    for batch in 0..config.material_slots / 4 {
        let mut job = GpuJob::new(
            Kernel::ComputePhaseColors,
            Constants::PhaseColors(PhaseColorsConstants {
                map_start_index: (batch * 4) as f32,
                batch_number: batch as f32,
                map_count: (0..4).filter(|j| batch * 4 + j < config.material_slots).count() as f32,
                ..Default::default()
            }),
            count,
        )
        .buffer("materialIndices", Vec::new())
        .buffer("_MaterialColors", Vec::new())
        .buffer("indexBuffer", index.clone())
        .texture("accumulatedPhase", Map::AccumulatedPhase, Access::Read, size);
        for j in 0..4 {
            let map = config.batch_map(batch, j);
            job = job.texture(["source0", "source1", "source2", "source3"][j as usize], map, Access::Read, w.surface.map_size(map));
        }
        job = job
            .texture("sourceArray", Map::PhaseColors, Access::Read, size)
            .texture("target", Map::PhaseColorsTemp, Access::ReadWrite, size);
        job.swap_after = Some((Map::PhaseColors, Map::PhaseColorsTemp));
        job.render_only = true;
        jobs.push(job);
    }
    let mut borders = GpuJob::new(Kernel::ComputePhaseColorBorders, Constants::PhaseColors(PhaseColorsConstants::default()), count)
        .buffer("indexBuffer", index.clone())
        .texture("accumulatedPhase", Map::AccumulatedPhase, Access::Read, size)
        .texture("sourceArray", Map::PhaseColors, Access::Read, size)
        .texture("target", Map::PhaseColorsTemp, Access::ReadWrite, size);
    borders.swap_after = Some((Map::PhaseColors, Map::PhaseColorsTemp));
    borders.render_only = true;
    jobs.push(borders);
    // `SurfaceTemperature`.
    if delta != 0.0 && s.enable_heating && (s.enable_surface_heating || s.enable_heat_flow) {
        let c = Constants::ComputeTemperature(ComputeTemperatureConstants {
            delta,
            heat_flow_capacity: s.heat_flow_capacity,
            ..Default::default()
        });
        let mut job = GpuJob::new(Kernel::ComputeTemperature, c, count)
            .buffer("_RadiativeSources", Vec::new())
            .buffer("perObjectData", Vec::new())
            .buffer("perObjectTransform", Vec::new())
            .buffer("indexBuffer", index.clone())
            .texture("source", Map::Datamap, Access::Read, size)
            .texture("target", Map::TempSurface, Access::ReadWrite, size);
        job.swap_after = Some((Map::Datamap, Map::TempSurface));
        jobs.push(job);
    }
    // `MaterialDiffusion`, one slot at a time.
    if delta != 0.0 && s.enable_diffusion {
        for slot in 0..config.material_slots {
            let map = Map::Material(slot as u8);
            let mut job = GpuJob::new(Kernel::MaterialDiffusion, Constants::Grid(GridConstants::default()), count)
                .texture("source", map, Access::Read, size)
                .texture("totalmaterialmap", Map::AccumulatedPhase, Access::Read, size)
                .buffer("indexBuffer", index.clone())
                .texture("target", Map::TempSurface, Access::ReadWrite, size);
            job.swap_after = Some((map, Map::TempSurface));
            jobs.push(job);
        }
    }
    if delta != 0.0 {
        // `MaterialOutFlow`.
        let c = Constants::Flow(FlowConstants { delta, ..Default::default() });
        jobs.push(
            GpuJob::new(Kernel::MaterialOutFlow, c, count)
                .texture("datamap", Map::Datamap, Access::Read, size)
                .texture("totalmaterialmap", Map::AccumulatedPhase, Access::Read, size)
                .texture("influencemap", Map::InfluenceMap, Access::Read, size)
                .buffer("perObjectData", Vec::new())
                .buffer("indexBuffer", index.clone())
                .texture("liquidflowmap", Map::LiquidFlow, Access::ReadWrite, size)
                .texture("gasflowmap", Map::GasFlow, Access::ReadWrite, size),
        );
        // `MaterialInFlow` (`Batch` with no offset constant).
        for batch in 0..config.batches() {
            let job = GpuJob::new(Kernel::MaterialInFlow, c, count)
                .texture("liquidflowmap", Map::LiquidFlow, Access::Read, size)
                .texture("gasflowmap", Map::GasFlow, Access::Read, size)
                .texture("totalmaterialmap", Map::AccumulatedPhase, Access::Read, size)
                .buffer("perObjectData", Vec::new())
                .buffer("indexBuffer", index.clone());
            jobs.push(w.surface.with_batch_maps(job, batch));
        }
    }
    // `MaterialPhaseChange`.
    if delta != 0.0 && s.enable_phases {
        for batch in 0..config.batches() {
            let c = Constants::PhaseChange(PhaseChangeConstants {
                delta,
                map_index_offset: (batch * 4) as f32,
                ..Default::default()
            });
            let job = GpuJob::new(Kernel::MaterialPhaseChange, c, count)
                .texture("datamap", Map::Datamap, Access::Read, size)
                .texture("totalmaterialmap", Map::AccumulatedPhase, Access::Read, size)
                .buffer("materialIndices", Vec::new())
                .buffer("perObjectData", Vec::new())
                .buffer("materialData", Vec::new())
                .buffer("indexBuffer", index.clone());
            jobs.push(w.surface.with_batch_maps(job, batch));
        }
    }
    // `CreateNormals` (render only), then the influence map cleared to 0.
    let mut normals = GpuJob::new(Kernel::ComputeNormals, Constants::Grid(GridConstants::default()), count)
        .texture("_DataMap", Map::Datamap, Access::Read, size)
        .texture("_WaterMap", Map::AccumulatedPhase, Access::Read, size)
        .buffer("perObjectData", Vec::new())
        .buffer("indexBuffer", index)
        .texture("target", Map::Normalmap, Access::ReadWrite, size);
    normals.render_only = true;
    normals.clear_after = Some(Map::InfluenceMap);
    jobs.push(normals);
    for job in jobs {
        w.surface.add(job);
    }
}

/// `SurfaceCellInspectorSystem` is not built: it reads one cell back for the UI's inspector.
pub(crate) fn surface_cell_inspector_system(_w: &mut UsWorld) {}
