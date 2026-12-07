//! The kernels (architecture-throw.md B5): which WESL file and entry point each ported `Kernel` runs, its bindings
//! (named as the core's jobs name them, in the shader's binding order after the constants at binding 0), the shader
//! text composed from its imports, and the pipelines. In the game they are queued on Bevy's pipeline cache at start-up
//! (a shader error surfaces there, as `terrain_gen.rs` handles it); the self-test and the GPU tests make them directly
//! on their device. A kernel with no entry here is skipped by the executor (task P5c ports the rest).

use std::collections::HashMap;
use bevy::render::render_resource::*;
use bevy::render::renderer::RenderDevice;
use se_core::usim::surface::records::{GpuRecord, HeightSampleData};
use se_core::usim::surface::{Access, BufferBinding, Constants, GpuJob, Kernel, Map, TextureBinding};

use super::super::draw::height_map_layer;

/// Where the kernels' sources sit under the game's assets.
pub(super) const SHADER_DIR: &str = "shaders/usim/surface";

/// A storage texture's format: the atlas maps are RGBA32F (read-write), the influence map R32F (read-write), the
/// render-only normal map RGBA8 and the phase colours RGBA8 arrays of 3 layers (both written only: SI §3.2's ARGB32).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Rgba,
    R,
    Rgba8,
    Rgba8Array,
}

impl Format {
    pub(super) fn texture_format(self) -> TextureFormat {
        match self {
            Format::Rgba => TextureFormat::Rgba32Float,
            Format::R => TextureFormat::R32Float,
            Format::Rgba8 | Format::Rgba8Array => TextureFormat::Rgba8Unorm,
        }
    }

    fn access(self) -> StorageTextureAccess {
        match self {
            Format::Rgba | Format::R => StorageTextureAccess::ReadWrite,
            Format::Rgba8 | Format::Rgba8Array => StorageTextureAccess::WriteOnly,
        }
    }

    fn dimension(self) -> TextureViewDimension {
        match self {
            Format::Rgba8Array => TextureViewDimension::D2Array,
            _ => TextureViewDimension::D2,
        }
    }
}

/// One binding after the constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    /// A structured buffer (read-only storage, bound with a dynamic offset into the frame's arena).
    Buffer(&'static str),
    /// A `t` texture read with `textureLoad`.
    Read(&'static str),
    /// A `t` texture array (the phase colours' 3 layers) read with `textureLoad`.
    ReadArray(&'static str),
    /// A `t` texture sampled with the kernel's linear repeat sampler (the last binding).
    Filtered(&'static str),
    /// A `u` texture, read-write in place.
    Storage(&'static str, Format),
}

impl Slot {
    fn name(self) -> &'static str {
        match self {
            Slot::Buffer(n) | Slot::Read(n) | Slot::ReadArray(n) | Slot::Filtered(n) | Slot::Storage(n, _) => n,
        }
    }
}

/// A ported kernel.
#[derive(Debug)]
pub(super) struct KernelDef {
    pub file: &'static str,
    pub entry: &'static str,
    pub slots: &'static [Slot],
    pub sampler: bool,
}

use Format::{R, Rgba, Rgba8, Rgba8Array};
use Slot::{Buffer, Filtered, Read, ReadArray, Storage};

const MAPS4: [Slot; 4] = [Storage("map0", Rgba), Storage("map1", Rgba), Storage("map2", Rgba), Storage("map3", Rgba)];

const fn def(file: &'static str, entry: &'static str, slots: &'static [Slot]) -> KernelDef {
    KernelDef { file, entry, slots, sampler: false }
}

static CLEAR_DATA: KernelDef = def("clear_data.wesl", "main", &[Buffer("indexBuffer"), MAPS4[0], MAPS4[1], MAPS4[2], MAPS4[3]]);
static REORDER: KernelDef =
    def("reorder.wesl", "main", &[Read("source"), Buffer("dataBuffer"), Buffer("indexBuffer"), Storage("target", Rgba)]);
static INITIALIZE_ELEVATION: KernelDef = KernelDef {
    file: "initialize_elevation.wesl",
    entry: "main",
    slots: &[Filtered("heightmap1"), Filtered("heightmap2"), Buffer("dataBuffer"), Storage("target", Rgba)],
    sampler: true,
};
static COPY_FROM_ARRAY: KernelDef = def(
    "copy_from_array.wesl",
    "main",
    &[
        Read("texture0"),
        Read("texture1"),
        Read("texture2"),
        Read("texture3"),
        Read("texture4"),
        Buffer("dataBuffer"),
        Storage("target", Rgba),
    ],
);
static IMPACT_AREA: KernelDef =
    def("impact_area.wesl", "main", &[Buffer("indexBuffer"), Buffer("dataBuffer"), Storage("datamap", Rgba)]);
static IMPACT_INFLUENCE: KernelDef =
    def("impact_influence.wesl", "main", &[Buffer("indexBuffer"), Buffer("dataBuffer"), Storage("influenceMap", R)]);
static HEAT_AREA: KernelDef = def("heat_area.wesl", "main", &[Buffer("indexBuffer"), Buffer("dataBuffer"), Storage("datamap", Rgba)]);
static COMBINE_MATERIALS: KernelDef = def(
    "combine_materials.wesl",
    "main",
    &[Buffer("indexBuffer"), MAPS4[0], MAPS4[1], MAPS4[2], MAPS4[3], Storage("target", Rgba)],
);
static REDUCE_ELEVATION: KernelDef = def("reduce_elevation.wesl", "main", &[Read("source"), Storage("target", Rgba)]);
static REDUCE_ELEVATION_SECOND: KernelDef = def("reduce_elevation.wesl", "second_pass", &[Read("source"), Storage("target", Rgba)]);
static REDUCE_MATERIAL_SUMS: KernelDef = def(
    "reduce_material_sums.wesl",
    "main",
    &[
        Read("source"),
        Read("source1"),
        Read("source2"),
        Read("source3"),
        Storage("target", Rgba),
        Storage("target1", Rgba),
        Storage("target2", Rgba),
        Storage("target3", Rgba),
    ],
);
static SELECT_CHANNEL: KernelDef =
    def("reduce_select_channel.wesl", "main", &[Read("source"), Buffer("perObjectData"), Storage("target", Rgba)]);
static COMPUTE_REDUCTION: KernelDef = def("reduce_compute_reduction.wesl", "main", &[Read("source"), Storage("target", Rgba)]);
static SEA_LEVEL_CURVE: KernelDef = def("reduce_sea_level_curve.wesl", "main", &[Read("source"), Storage("target", Rgba)]);
static SEA_LEVEL_SUM: KernelDef =
    def("reduce_sea_level_curve.wesl", "compute_sum_reduction", &[Read("source"), Storage("target", Rgba)]);
static STARTING_TEMPERATURE: KernelDef =
    def("starting_temperature.wesl", "main", &[Buffer("dataBuffer"), Storage("target", Rgba)]);
static COMPUTE_TEMPERATURE: KernelDef = def(
    "compute_temperature.wesl",
    "main",
    &[
        Buffer("_RadiativeSources"),
        Buffer("perObjectData"),
        Buffer("perObjectTransform"),
        Buffer("indexBuffer"),
        Read("source"),
        Storage("target", Rgba),
    ],
);
static STEADY_STATE: KernelDef = def(
    "steady_state_temperature.wesl",
    "main",
    &[
        Buffer("dataBuffer"),
        Buffer("_RadiativeSources"),
        Buffer("perObjectData"),
        Buffer("perObjectTransform"),
        Storage("target", Rgba),
    ],
);
static CHANGE_TEMPERATURE: KernelDef = def(
    "change_temperature.wesl",
    "main",
    &[Buffer("seaLvlTmpBuffer"), Buffer("dataBuffer"), Buffer("perObjectData"), Storage("datamap", Rgba)],
);

static MATERIAL_TRANSFER: KernelDef =
    def("material_transfer.wesl", "main", &[Buffer("indexBuffer"), Buffer("dataBuffer"), MAPS4[0], MAPS4[1], MAPS4[2], MAPS4[3]]);
static CHANGE_MATERIAL_VOLUME: KernelDef = def(
    "change_material_volume.wesl",
    "main",
    &[Buffer("indexBuffer"), Buffer("dataBuffer"), Buffer("perObjectData"), MAPS4[0], MAPS4[1], MAPS4[2], MAPS4[3]],
);
static REPLACE_MATERIAL: KernelDef = def(
    "replace_material.wesl",
    "main",
    &[Buffer("indexBuffer"), Buffer("dataBuffer"), Storage("map0", Rgba), Storage("map1", Rgba)],
);
static RAM_PRESSURE: KernelDef =
    def("ram_pressure.wesl", "main", &[Buffer("indexBuffer"), Buffer("dataBuffer"), Storage("datamap", Rgba)]);
static MATERIAL_OUT_FLOW: KernelDef = def(
    "material_out_flow.wesl",
    "main",
    &[
        Read("datamap"),
        Read("totalmaterialmap"),
        Read("influencemap"),
        Buffer("perObjectData"),
        Buffer("indexBuffer"),
        Storage("liquidflowmap", Rgba),
        Storage("gasflowmap", Rgba),
    ],
);
/// One slot of a `MaterialInFlow` job (`expand`): the slot's map read as it was before the dispatch (`map`), its new
/// values written to tempSurface (`target`), then the two swapped (the core's contract: double-buffer US's race).
static MATERIAL_IN_FLOW: KernelDef = def(
    "material_in_flow.wesl",
    "main",
    &[
        Read("liquidflowmap"),
        Read("gasflowmap"),
        Read("totalmaterialmap"),
        Buffer("perObjectData"),
        Buffer("indexBuffer"),
        Read("map"),
        Storage("target", Rgba),
    ],
);
static MATERIAL_DIFFUSION: KernelDef = def(
    "material_diffusion.wesl",
    "main",
    &[Read("source"), Read("totalmaterialmap"), Buffer("indexBuffer"), Storage("target", Rgba)],
);
static CLEAR_FLOW: KernelDef =
    def("clear_flow.wesl", "main", &[Buffer("dataBuffer"), Storage("liquidFlowMap", Rgba), Storage("gasFlowMap", Rgba)]);
static SCALE_FLOW: KernelDef =
    def("clear_flow.wesl", "scale_flow", &[Buffer("dataBuffer"), Storage("liquidFlowMap", Rgba), Storage("gasFlowMap", Rgba)]);
static REDISTRIBUTE_GAS: KernelDef =
    def("redistribute_gas.wesl", "main", &[Buffer("indexBuffer"), Buffer("dataBuffer"), MAPS4[0], MAPS4[1], MAPS4[2], MAPS4[3]]);
static MATERIAL_PHASE_CHANGE: KernelDef = def(
    "material_phase_change.wesl",
    "main",
    &[
        Read("datamap"),
        Read("totalmaterialmap"),
        Buffer("materialIndices"),
        Buffer("perObjectData"),
        Buffer("materialData"),
        Buffer("indexBuffer"),
        MAPS4[0],
        MAPS4[1],
        MAPS4[2],
        MAPS4[3],
    ],
);
static INSTANT_PHASE_CHANGE: KernelDef = def(
    "instant_phase_change.wesl",
    "main",
    &[
        Read("datamap"),
        Buffer("indexBuffer"),
        Buffer("dataBuffer"),
        Buffer("perObjectData"),
        Buffer("materialIndices"),
        Buffer("materialData"),
        MAPS4[0],
        MAPS4[1],
        MAPS4[2],
        MAPS4[3],
    ],
);
static CHANGE_SEA_LEVEL: KernelDef = def(
    "change_sea_level.wesl",
    "main",
    &[Buffer("indexBuffer"), Buffer("dataBuffer"), Read("datamap"), MAPS4[0], MAPS4[1], MAPS4[2], MAPS4[3]],
);
static COMPUTE_PHASE_COLORS: KernelDef = def(
    "compute_phase_colors.wesl",
    "main",
    &[
        Buffer("materialIndices"),
        Buffer("_MaterialColors"),
        Buffer("indexBuffer"),
        Read("accumulatedPhase"),
        Read("source0"),
        Read("source1"),
        Read("source2"),
        Read("source3"),
        ReadArray("sourceArray"),
        Storage("target", Rgba8Array),
    ],
);
static COMPUTE_PHASE_COLOR_BORDERS: KernelDef = def(
    "compute_phase_color_borders.wesl",
    "main",
    &[Buffer("indexBuffer"), Read("accumulatedPhase"), ReadArray("sourceArray"), Storage("target", Rgba8Array)],
);
static COMPUTE_NORMALS: KernelDef = def(
    "compute_normals.wesl",
    "main",
    &[Read("_DataMap"), Read("_WaterMap"), Buffer("perObjectData"), Buffer("indexBuffer"), Storage("target", Rgba8)],
);

/// Ours: a job's `clear_after` of the influence map (`clear_map.wesl`; its map is binding 0, no constants).
pub(super) static CLEAR_MAP: KernelDef = def("clear_map.wesl", "main", &[Storage("map", R)]);

/// Every kernel the core's jobs name (the game runs them all), in no particular order.
pub(super) const PORTED: [Kernel; 35] = [
    Kernel::ClearData,
    Kernel::Reorder,
    Kernel::InitializeElevation,
    Kernel::CopyFromArray,
    Kernel::ImpactArea,
    Kernel::ImpactInfluence,
    Kernel::HeatArea,
    Kernel::CombineMaterials,
    Kernel::ReduceElevation,
    Kernel::ReduceElevationSecondPass,
    Kernel::ReduceMaterialSums,
    Kernel::ReduceTemperatureSelectChannel,
    Kernel::ReduceTemperatureComputeReduction,
    Kernel::ReduceSeaLevelCurve,
    Kernel::ReduceSeaLevelCurveComputeSumReduction,
    Kernel::StartingTemperature,
    Kernel::ComputeTemperature,
    Kernel::SteadyStateTemperature,
    Kernel::ChangeTemperature,
    Kernel::MaterialTransfer,
    Kernel::ChangeMaterialVolume,
    Kernel::ReplaceMaterial,
    Kernel::RamPressure,
    Kernel::MaterialOutFlow,
    Kernel::MaterialInFlow,
    Kernel::MaterialDiffusion,
    Kernel::ClearFlow,
    Kernel::ScaleFlow,
    Kernel::RedistributeGas,
    Kernel::MaterialPhaseChange,
    Kernel::InstantPhaseChange,
    Kernel::ChangeSeaLevel,
    Kernel::ComputePhaseColors,
    Kernel::ComputePhaseColorBorders,
    Kernel::ComputeNormals,
];

/// A kernel's definition (every kernel the core names has one; the `Option` keeps a future one the game lacks a
/// contract break, not a panic).
pub(super) fn kernel_def(kernel: Kernel) -> Option<&'static KernelDef> {
    Some(match kernel {
        Kernel::ClearData => &CLEAR_DATA,
        Kernel::Reorder => &REORDER,
        Kernel::InitializeElevation => &INITIALIZE_ELEVATION,
        Kernel::CopyFromArray => &COPY_FROM_ARRAY,
        Kernel::ImpactArea => &IMPACT_AREA,
        Kernel::ImpactInfluence => &IMPACT_INFLUENCE,
        Kernel::HeatArea => &HEAT_AREA,
        Kernel::CombineMaterials => &COMBINE_MATERIALS,
        Kernel::ReduceElevation => &REDUCE_ELEVATION,
        Kernel::ReduceElevationSecondPass => &REDUCE_ELEVATION_SECOND,
        Kernel::ReduceMaterialSums => &REDUCE_MATERIAL_SUMS,
        Kernel::ReduceTemperatureSelectChannel => &SELECT_CHANNEL,
        Kernel::ReduceTemperatureComputeReduction => &COMPUTE_REDUCTION,
        Kernel::ReduceSeaLevelCurve => &SEA_LEVEL_CURVE,
        Kernel::ReduceSeaLevelCurveComputeSumReduction => &SEA_LEVEL_SUM,
        Kernel::StartingTemperature => &STARTING_TEMPERATURE,
        Kernel::ComputeTemperature => &COMPUTE_TEMPERATURE,
        Kernel::SteadyStateTemperature => &STEADY_STATE,
        Kernel::ChangeTemperature => &CHANGE_TEMPERATURE,
        Kernel::MaterialTransfer => &MATERIAL_TRANSFER,
        Kernel::ChangeMaterialVolume => &CHANGE_MATERIAL_VOLUME,
        Kernel::ReplaceMaterial => &REPLACE_MATERIAL,
        Kernel::RamPressure => &RAM_PRESSURE,
        Kernel::MaterialOutFlow => &MATERIAL_OUT_FLOW,
        Kernel::MaterialInFlow => &MATERIAL_IN_FLOW,
        Kernel::MaterialDiffusion => &MATERIAL_DIFFUSION,
        Kernel::ClearFlow => &CLEAR_FLOW,
        Kernel::ScaleFlow => &SCALE_FLOW,
        Kernel::RedistributeGas => &REDISTRIBUTE_GAS,
        Kernel::MaterialPhaseChange => &MATERIAL_PHASE_CHANGE,
        Kernel::InstantPhaseChange => &INSTANT_PHASE_CHANGE,
        Kernel::ChangeSeaLevel => &CHANGE_SEA_LEVEL,
        Kernel::ComputePhaseColors => &COMPUTE_PHASE_COLORS,
        Kernel::ComputePhaseColorBorders => &COMPUTE_PHASE_COLOR_BORDERS,
        Kernel::ComputeNormals => &COMPUTE_NORMALS,
    })
}

/// What one slot of a job is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bound {
    /// The job's buffer at this index.
    Buffer(usize),
    /// A map the job names.
    Texture(Map),
    /// A read slot the job leaves out (a part-filled reduction batch): the black texture.
    ReadFallback,
    /// A write slot the job leaves out: a scratch texture whose writes nothing reads.
    StorageFallback,
}

/// The job's buffers and textures in the kernel's binding order. Fails when the job names a binding the kernel does not
/// have, binds one with the other access, or leaves out a buffer (a contract break: the job is not run).
pub(super) fn bind(def: &KernelDef, job: &GpuJob) -> Result<Vec<Bound>, String> {
    for b in &job.buffers {
        if !def.slots.contains(&Slot::Buffer(b.name)) {
            return Err(format!("{:?}: no buffer binding {}", job.kernel, b.name));
        }
    }
    for t in &job.textures {
        let slot = def.slots.iter().find(|s| s.name() == t.name && !matches!(s, Slot::Buffer(_)));
        match (slot, t.access) {
            (Some(Slot::Read(_) | Slot::ReadArray(_) | Slot::Filtered(_)), Access::Read) | (Some(Slot::Storage(..)), Access::ReadWrite) => {}
            _ => return Err(format!("{:?}: no {:?} texture binding {}", job.kernel, t.access, t.name)),
        }
    }
    def.slots
        .iter()
        .map(|s| match *s {
            Slot::Buffer(n) => job
                .buffers
                .iter()
                .position(|b| b.name == n)
                .map(Bound::Buffer)
                .ok_or_else(|| format!("{:?}: the job has no buffer {n}", job.kernel)),
            Slot::Read(n) | Slot::Filtered(n) => Ok(job.textures.iter().find(|t| t.name == n).map_or(Bound::ReadFallback, |t| Bound::Texture(t.map))),
            Slot::ReadArray(n) => job
                .textures
                .iter()
                .find(|t| t.name == n)
                .map(|t| Bound::Texture(t.map))
                .ok_or_else(|| format!("{:?}: the job has no texture array {n}", job.kernel)),
            Slot::Storage(n, _) => Ok(job.textures.iter().find(|t| t.name == n).map_or(Bound::StorageFallback, |t| Bound::Texture(t.map))),
        })
        .collect()
}

/// A job as the game runs it: one dispatch, or (`MaterialInFlow`, a `CopyFromArray` carrying several seeds) several in
/// a row, each a job of its own. The core's job is taken by value, so a seed's texels are moved, never copied.
/// - `MaterialInFlow`: one job per slot of the batch that is a material map (a slot past the last material, Unity's
///   black texture, has nothing to move), reading the slot's map (`map`) and writing tempSurface (`target`), then
///   swapping the two: the double buffer the core's contract asks for (STF §5.4.2).
/// - `CopyFromArray`: one job per seed, its texture as `texture0` and its record `(atlas index, 0)`.
pub(super) fn expand(mut job: GpuJob) -> Vec<GpuJob> {
    match job.kernel {
        Kernel::MaterialInFlow => {
            let shared: Vec<TextureBinding> = job.textures.iter().filter(|t| !MAP_NAMES.contains(&t.name)).cloned().collect();
            job.textures
                .iter()
                .filter(|t| MAP_NAMES.contains(&t.name) && matches!(t.map, Map::Material(_)))
                .map(|t| {
                    let mut one = GpuJob { textures: shared.clone(), uploads: Vec::new(), ..job.clone() };
                    one.textures.push(TextureBinding { name: "map", map: t.map, access: Access::Read, size: t.size });
                    one.textures.push(TextureBinding { name: "target", map: Map::TempSurface, access: Access::ReadWrite, size: t.size });
                    one.swap_after = Some((t.map, Map::TempSurface));
                    one
                })
                .collect()
        }
        Kernel::CopyFromArray if job.uploads.len() > 1 => {
            let records = job.buffers.iter().find(|b| b.name == "dataBuffer").map(|b| b.bytes.clone()).unwrap_or_default();
            let target = job.textures.iter().find(|t| t.name == "target").cloned();
            let black = job.textures.iter().find(|t| t.map == Map::Black).map_or([4, 4], |t| t.size);
            let uploads = std::mem::take(&mut job.uploads);
            let mut out = Vec::with_capacity(uploads.len());
            for (k, upload) in uploads.into_iter().enumerate() {
                // The record naming this seed's texture (`int2(atlas index, k)`).
                let atlas = records.chunks_exact(8).find(|r| i32::from_le_bytes([r[4], r[5], r[6], r[7]]) == k as i32).map(|r| [r[0], r[1], r[2], r[3]]);
                let mut one = GpuJob { buffers: Vec::new(), textures: Vec::new(), uploads: Vec::new(), groups: [job.groups[0], job.groups[1], 1], ..job.clone() };
                let mut record = atlas.map_or_else(Vec::new, |a| a.to_vec());
                record.extend_from_slice(&0i32.to_le_bytes());
                one.buffers.push(BufferBinding { name: "dataBuffer", bytes: record });
                one.textures.push(TextureBinding { name: "texture0", map: upload.map, access: Access::Read, size: upload.size });
                for name in ["texture1", "texture2", "texture3", "texture4"] {
                    one.textures.push(TextureBinding { name, map: Map::Black, access: Access::Read, size: black });
                }
                one.textures.extend(target.clone());
                one.uploads.push(upload);
                out.push(one);
            }
            out
        }
        _ => vec![job],
    }
}

/// The maps a job swaps once it has run, in order, as `expand`'s jobs do them (the main world keeps the same roles as
/// the render world with it, without expanding).
pub(super) fn swaps_of(job: &GpuJob) -> Vec<(Map, Map)> {
    match job.kernel {
        // (A job `expand` made carries its own swap.)
        Kernel::MaterialInFlow if job.textures.iter().any(|t| MAP_NAMES.contains(&t.name)) => job
            .textures
            .iter()
            .filter(|t| MAP_NAMES.contains(&t.name) && matches!(t.map, Map::Material(_)))
            .map(|t| (t.map, Map::TempSurface))
            .collect(),
        _ => job.swap_after.into_iter().collect(),
    }
}

/// A height map the game does not ship (a catalog body's own, `Textures/Planets/earth_height` and the rest: not shipped,
/// decided 2026-12-06) is bound as Unity's grey texture, as US binds it for an empty source, so that body's tile is
/// seeded flat; the 16 shipped maps stay, unless their files could not be loaded (`shipped` false: every map is stood
/// in for, as for one not shipped). Returns the resources stood in for (none: the job is unchanged).
pub(super) fn stand_in_missing_maps(job: &mut GpuJob, shipped: bool) -> Vec<String> {
    let mut missing = Vec::new();
    for t in &mut job.textures {
        if let Map::HeightMap(m) = t.map
            && (!shipped || height_map_layer(m).is_none())
        {
            missing.push(m.resource());
            // Unity's grey texture, 4×4 (the core's `map_size` of `Map::Gray`).
            t.map = Map::Gray;
            t.size = [4, 4];
        }
    }
    missing
}

/// The atlas indices an `InitializeElevation` job seeds: its records from `_BaseIndex`, one a dispatch
/// (`HeightSampleData`, the index first).
pub(super) fn seeded_tiles(job: &GpuJob) -> Vec<i32> {
    let Constants::InitializeElevation(c) = &job.constants else { return Vec::new() };
    let Some(records) = job.buffers.iter().find(|b| b.name == "dataBuffer") else { return Vec::new() };
    records
        .bytes
        .chunks_exact(HeightSampleData::SIZE)
        .skip(c.base_index.max(0) as usize)
        .take(job.groups[2] as usize)
        .map(|r| i32::from_le_bytes([r[0], r[1], r[2], r[3]]))
        .collect()
}

/// The batch textures' names in the core's jobs.
const MAP_NAMES: [&str; 4] = ["map0", "map1", "map2", "map3"];

/// The bind group layout of a kernel: binding 0 the constants (a uniform with a dynamic offset), then its slots, then
/// its sampler. `CLEAR_MAP` has no constants: its map is binding 0.
pub(super) fn layout_entries(def: &KernelDef) -> Vec<BindGroupLayoutEntry> {
    let constants = !std::ptr::eq(def, &CLEAR_MAP);
    let mut entries = Vec::new();
    let entry = |binding: u32, ty: BindingType| BindGroupLayoutEntry { binding, visibility: ShaderStages::COMPUTE, ty, count: None };
    if constants {
        entries.push(entry(0, BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: None }));
    }
    for (k, slot) in def.slots.iter().enumerate() {
        let binding = k as u32 + u32::from(constants);
        let ty = match *slot {
            Slot::Buffer(_) => BindingType::Buffer {
                ty: BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: true,
                min_binding_size: None,
            },
            Slot::Read(_) => BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: false },
                view_dimension: TextureViewDimension::D2,
                multisampled: false,
            },
            Slot::ReadArray(_) => BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: false },
                view_dimension: TextureViewDimension::D2Array,
                multisampled: false,
            },
            Slot::Filtered(_) => BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: true },
                view_dimension: TextureViewDimension::D2,
                multisampled: false,
            },
            Slot::Storage(_, f) => BindingType::StorageTexture { access: f.access(), format: f.texture_format(), view_dimension: f.dimension() },
        };
        entries.push(entry(binding, ty));
    }
    if def.sampler {
        entries.push(entry(def.slots.len() as u32 + 1, BindingType::Sampler(SamplerBindingType::Filtering)));
    }
    entries
}

/// A kernel's shader as one WGSL text: its file without its `import super::NAME::{..};` statements, then each imported
/// file once (WGSL's declarations are order-free; the imported files import nothing).
pub(super) fn compose(read: &dyn Fn(&str) -> Result<String, String>, file: &str) -> Result<String, String> {
    let text = read(file)?;
    let mut body = String::with_capacity(text.len());
    let mut modules: Vec<String> = Vec::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find("import super::") {
        let line_start = rest[..at].rfind('\n').map_or(0, |n| n + 1);
        if !rest[line_start..at].trim().is_empty() {
            body.push_str(&rest[..at + 1]);
            rest = &rest[at + 1..];
            continue;
        }
        body.push_str(&rest[..at]);
        let end = rest[at..].find(';').ok_or_else(|| format!("{file}: an import without ';'"))? + at;
        let module = rest[at + "import super::".len()..end].split("::").next().unwrap_or("").trim().to_string();
        if module.is_empty() {
            return Err(format!("{file}: an import names no module"));
        }
        if !modules.contains(&module) {
            modules.push(module);
        }
        rest = &rest[end + 1..];
    }
    body.push_str(rest);
    for m in modules {
        body.push('\n');
        body.push_str(&read(&format!("{m}.wesl"))?);
    }
    Ok(body)
}

/// Reads a kernel source from the game's assets (`config::asset_file`).
pub(super) fn read_asset(file: &str) -> Result<String, String> {
    let rel = std::path::Path::new(SHADER_DIR).join(file);
    let path = crate::config::asset_file(&rel).ok_or_else(|| format!("{} not found in the assets", rel.display()))?;
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every definition the game makes a pipeline of: the ported kernels and `CLEAR_MAP`.
pub(super) fn all_defs() -> Vec<(Option<Kernel>, &'static KernelDef)> {
    let mut defs: Vec<(Option<Kernel>, &'static KernelDef)> =
        PORTED.iter().map(|&k| (Some(k), kernel_def(k).expect("a ported kernel has a definition"))).collect();
    defs.push((None, &CLEAR_MAP));
    defs
}

/// One kernel's pipeline and bind group layout.
#[derive(Clone)]
pub(super) struct Pipe {
    pub pipeline: ComputePipeline,
    pub layout: BindGroupLayout,
}

/// Every kernel's pipeline, ready to dispatch.
#[derive(Clone)]
pub(super) struct Kernels {
    pub pipes: HashMap<Kernel, Pipe>,
    pub clear: Pipe,
}

impl Kernels {
    pub(super) fn get(&self, kernel: Kernel) -> Option<&Pipe> {
        self.pipes.get(&kernel)
    }
}

/// The pipelines made straight on a device (the self-test, the GPU tests). A shader error is wgpu's (on a device of
/// Bevy's it stops the renderer: the game makes them this way only after the pipeline cache built every one).
pub(super) fn build_direct(device: &RenderDevice, read: &dyn Fn(&str) -> Result<String, String>) -> Result<Kernels, String> {
    let mut pipes = HashMap::new();
    let mut clear = None;
    for (kernel, d) in all_defs() {
        let source = compose(read, d.file)?;
        let module = device.wgpu_device().create_shader_module(ShaderModuleDescriptor {
            label: Some(d.file),
            source: ShaderSource::Wgsl(source.into()),
        });
        let layout = device.create_bind_group_layout(d.file, &layout_entries(d));
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some(d.file),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&RawComputePipelineDescriptor {
            label: Some(d.entry),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(d.entry),
            compilation_options: PipelineCompilationOptions::default(),
            cache: None,
        });
        let pipe = Pipe { pipeline, layout };
        match kernel {
            Some(k) => {
                pipes.insert(k, pipe);
            }
            None => clear = Some(pipe),
        }
    }
    Ok(Kernels { pipes, clear: clear.ok_or("no clear kernel")? })
}

#[cfg(test)]
mod tests;
