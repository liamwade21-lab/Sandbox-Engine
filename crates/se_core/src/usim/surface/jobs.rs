//! The job list: what the game runs on its GPU for the surface grid (architecture-throw.md B5). Every type here is
//! part of the public contract; the doc comments are written for the game's side, which reads only them.
//!
//! A `GpuJob` is one compute dispatch of one of US's live kernels (port guide §7's table; the decompile's
//! `shaders/compute/<Shader>/<kernel>__v0.wgsl`, with bindings and constant offsets in that folder's `meta.json`), with
//! everything it binds: its constants (US's `$Globals` cbuffer, byte for byte, then one `quirks` word), its structured
//! buffers by name and contents, its textures by name (`Map`) and access, and its thread-group counts. Jobs run in list
//! order. Some jobs carry a readback request (the last pass of a reduction) or a swap of two maps (US's
//! `SwapDispatch`).

use crate::usim::quirks::Quirks;

// ---- The kernel fixes the game carries (one `quirks` word in every job's constants) --------------------------------

/// FR T2.2 (SI §7, §8): the crater's centre texel takes `atan2(0, 0) = 0` (so `ang = π`) and keeps its bowl.
pub const QUIRK_T2_2_CRATER_CENTRE: u32 = 1 << 0;
/// FR T2.3 (SI §5.5, §7; STF §5 prologue): a record whose atlas index is `< 0` or `>= G²` is skipped
/// (`if (a < 0 || a >= G*G) return;`) instead of writing into tile 0 or outside the atlas, in the 8 kernels FR lists
/// (ImpactArea, ImpactInfluence, HeatArea, ChangeTemperature, SteadyStateTemperature, ClearFlow, and the unbuilt Laser
/// and Paint) and, as cheap safety, every other kernel that decodes a record's atlas index.
pub const QUIRK_T2_3_ATLAS_INDEX_GUARD: u32 = 1 << 1;
/// FR T2.7, phase-cap part (STF §5.5.1): `MaterialPhaseChange`'s freeze and boil share one cap,
/// `s = (fz + bo > mL) ? mL / (fz + bo) : 1`.
pub const QUIRK_T2_7_JOINT_PHASE_CAP: u32 = 1 << 2;
/// FR T2.7, boiling-point part (STF §1, §5.5.1): `TbHi = min(((Ptot − P1)/(Pc − P1))·(Tc − Tb2) + Tb2, Tc)`.
pub const QUIRK_T2_7_BOILING_POINT: u32 = 1 << 3;
/// FR T2.9, liquid part (STF §5.4.2): `sL = (0 < ΣLf) ? min(A·liq / (max(dtL, 1)·ΣLf), 1) : 0`.
pub const QUIRK_T2_9_FLOW_LIMITER_LIQUID: u32 = 1 << 4;
/// FR T2.9, gas part (STF §5.4.2): `sG = (0 < ΣGf) ? min((A·gas/g)·(1 − f) / ΣGf, 1) : 0`, `f` InFlow's wind fraction.
pub const QUIRK_T2_9_FLOW_LIMITER_GAS: u32 = 1 << 5;

/// The `quirks` word for a world's switches: 0 is US's behaviour.
pub fn kernel_quirks(q: &Quirks) -> u32 {
    let mut word = 0;
    for (on, bit) in [
        (q.t2_2_crater_centre_atan2, QUIRK_T2_2_CRATER_CENTRE),
        (q.t2_3_atlas_index_negative, QUIRK_T2_3_ATLAS_INDEX_GUARD),
        (q.t2_7_phase_cap_overdraw, QUIRK_T2_7_JOINT_PHASE_CAP),
        (q.t2_7_boiling_point_tc_clamp, QUIRK_T2_7_BOILING_POINT),
        (q.t2_9_flow_limiter_liquid, QUIRK_T2_9_FLOW_LIMITER_LIQUID),
        (q.t2_9_flow_limiter_gas, QUIRK_T2_9_FLOW_LIMITER_GAS),
    ] {
        if on {
            word |= bit;
        }
    }
    word
}

// ---- Kernels ----------------------------------------------------------------------------------------------------

/// One live kernel. Bindings are listed in `meta.json` order as (name, register); "t" = read (structured buffer or
/// texture), "u" = read-write texture. Every kernel runs 8×8×1 threads per group; thread (i, j) of group z covers texel
/// (i, j) of the tile that z names (SI §3.1: texel = `(col·TS.x + i, row·TS.y + j)`, `col = a mod G`,
/// `row = floor(a/G)`). The maths of each kernel is the spec section named.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kernel {
    /// `ClearData/ClearData` (SI §5.2): writes `float4(0)` over each listed tile of `map0..map3`. Bindings:
    /// `indexBuffer` t0 (int), `map0..map3` u0-u3. Constants `GridConstants`.
    ClearData,
    /// `ReOrder/Reorder` (SI §5.2; edge logic `Reorder__v0.asm`:57-125): resamples tile `dataBuffer[new]` of the old
    /// grid into tile `new = indexBuffer[z]` of the new one; bilinear with longitude wrap and pole reflection when
    /// `_Displacement > 0` (the datamap), nearest otherwise. Bindings: `source` t0, `dataBuffer` t1 (int, indexed by the
    /// new atlas index: the old one), `indexBuffer` t2 (int), `target` u0. Constants `ReorderConstants`. The job swaps
    /// `source` and `target` afterwards (`swap_after`).
    Reorder,
    /// `InitializeElevation/InitializeElevation` (SI §5.3): `datamap.y = h − datamap.z` from two heightmaps (alpha,
    /// linear repeat sampler). Bindings: `heightmap1` t0, `heightmap2` t1, `dataBuffer` t2 (`HeightSampleData`, record
    /// `_BaseIndex + z`), `target` u0 (datamap). Constants `InitializeElevationConstants`.
    InitializeElevation,
    /// `CopyFromArray/CopyFromArray` (seeding.md §4.1): datamap (or a material map) texel = `texture[k]` sampled with a
    /// linear clamp sampler at the texel corner `(i/TS.x, j/TS.y)`, all four channels. Bindings: `texture0..4` t0-t4,
    /// `dataBuffer` t5 (`int2(atlas index, k)`), `target` u0. Constants `GridConstants`. A `SurfaceSeed`'s job
    /// uploads a texture exactly the tile's size: write texel (i, j) = source (i, j) straight (seeding.md §4.1, "Port":
    /// US's corner sampling would blur it by half a texel).
    CopyFromArray,
    /// `ImpactArea/ImpactArea` (SI §5.5): heat, crater, mark. Bindings: `indexBuffer` t0 (`IndexEntry`), `dataBuffer` t1
    /// (`GpuImpact`), `datamap` u0. Constants `ImpactAreaConstants`. Quirk bits T2.2, T2.3.
    ImpactArea,
    /// `ImpactArea/ImpactInfluence` (SI §5.5): adds pressure influence. Bindings: `indexBuffer` t0, `dataBuffer` t1
    /// (`GpuImpact`), `influenceMap` u0 (R32F). Constants `GridConstants48`. Quirk bit T2.3.
    ImpactInfluence,
    /// `HeatArea/HeatArea` (SI §5.6; `.asm` only: the WGSL translation failed): ejection heat. Bindings: `indexBuffer`
    /// t0, `dataBuffer` t1 (`GpuHeat`), `datamap` u0. Constants `HeatAreaConstants`. Quirk bit T2.3.
    HeatArea,
    /// `MaterialTransfer/MaterialTransfer` (SI §5.7): a hemispherical liquid deposit per slot. Bindings: `indexBuffer`
    /// t0, `dataBuffer` t1 (`GpuMaterialTransfer`), `map0..map3` u0-u3 (the batch's material maps). Constants
    /// `MapOffsetConstants` (`batchIndex`).
    MaterialTransfer,
    /// `ChangeMaterialVolume/ChangeMaterialVolume` (SI §5.8). Bindings: `indexBuffer` t0, `dataBuffer` t1
    /// (`GpuVolumeChange`), `perObjectData` t2, `map0..map3` u0-u3. Constants `MapOffsetConstants`
    /// (`_MapIndexOffset`).
    ChangeMaterialVolume,
    /// `CombineMaterials/CombineMaterials` (SI §5.8): `target = Σ map` (the first batch writes, later ones add).
    /// Bindings: `indexBuffer` t0 (int), `map0..map3` u0-u3, `target` u4 (accumulatedPhase). Constants
    /// `MapOffsetConstants`.
    CombineMaterials,
    /// `ReplaceMaterial/ReplaceMaterial` (SI §5.8): `map1 += map0; map0 = 0`. Bindings: `indexBuffer` t0, `dataBuffer`
    /// t1 (`GpuFloat3`), `map0` u0, `map1` u1. Constants `ReplaceMaterialConstants`.
    ReplaceMaterial,
    /// `ReduceElevation/ReduceElevation` (SI §5.9), a reduction's first pass. Bindings: `source` t0, `target` u0.
    /// Constants `ReduceConstants`.
    ReduceElevation,
    /// `ReduceElevation/SecondPass` (SI §5.9), the later passes. Bindings and constants as `ReduceElevation`.
    ReduceElevationSecondPass,
    /// `ReduceMaterialSums/ReduceMaterialSums` (SI §5.9): up to four maps per pass, every pass. Bindings: `source`,
    /// `source1..3` t0-t3, `target`, `target1..3` u0-u3. Constants `ReduceConstants`.
    ReduceMaterialSums,
    /// `ReduceTemperature/SelectChannel` (STF §5.3), first pass. Bindings: `source` t0, `perObjectData` t1, `target`
    /// u0. Constants `SelectChannelConstants`.
    ReduceTemperatureSelectChannel,
    /// `ReduceTemperature/ComputeReduction` (STF §5.3), later passes. Bindings: `source` t0, `target` u0. Constants
    /// `ComputeReductionConstants`.
    ReduceTemperatureComputeReduction,
    /// `ReduceSeaLevelCurve/ReduceSeaLevelCurve` (STF §5.6.2), first pass. Bindings: `source` t0, `target` u0.
    /// Constants `SeaLevelCurveConstants`.
    ReduceSeaLevelCurve,
    /// `ReduceSeaLevelCurve/ComputeSumReduction` (STF §5.6.2), later passes. As `ReduceSeaLevelCurve`.
    ReduceSeaLevelCurveComputeSumReduction,
    /// `StartingTemperature/StartingTemperature` (STF §5.2.1). Bindings: `dataBuffer` t0 (`GpuFloat2`: atlas index, T;
    /// record z), `target` u0 (datamap). Constants `GridConstants`.
    StartingTemperature,
    /// `SurfaceTemperature/ComputeTemperature` (STF §5.2.2). Bindings: `_RadiativeSources` t0
    /// (`GpuRadiationSource`), `perObjectData` t1, `perObjectTransform` t2, `indexBuffer` t3 (int), `source` t4
    /// (datamap), `target` u0 (tempSurface). Constants `ComputeTemperatureConstants`. Swaps datamap and tempSurface.
    ComputeTemperature,
    /// `SteadyStateTemperature/SteadyStateTemperature` (STF §5.2.3). Bindings: `dataBuffer` t0 (`GpuFloat2`: atlas
    /// index, notLocked; record z), `_RadiativeSources` t1, `perObjectData` t2, `perObjectTransform` t3, `target` u0
    /// (datamap, in place). Constants `SteadyStateConstants`. Quirk bit T2.3.
    SteadyStateTemperature,
    /// `ChangeTemperature/ChangeTemperature` (STF §5.2.4). Bindings: `seaLvlTmpBuffer` t0 (float3; US never uploads it:
    /// zeros), `dataBuffer` t1 (`GpuFloat4`; record z), `perObjectData` t2, `datamap` u0. Constants `GridConstants`.
    /// Quirk bit T2.3.
    ChangeTemperature,
    /// `RamPressure/RamPressure` (STF §5.2.5). Bindings: `indexBuffer` t0, `dataBuffer` t1 (`GpuRamPressure`),
    /// `datamap` u0. Constants `GridConstants`.
    RamPressure,
    /// `MaterialOutFlow/MaterialOutFlow` (STF §5.4.1). Bindings: `datamap` t0, `totalmaterialmap` t1 (accumulatedPhase),
    /// `influencemap` t2, `perObjectData` t3, `indexBuffer` t4 (int), `liquidflowmap` u0, `gasflowmap` u1. Constants
    /// `FlowConstants`. Quirk bits T2.9 (both).
    MaterialOutFlow,
    /// `MaterialInFlow/MaterialInFlow` (STF §5.4.2). Bindings: `liquidflowmap` t0, `gasflowmap` t1, `totalmaterialmap`
    /// t2, `perObjectData` t3, `indexBuffer` t4 (int), `map0..map3` u0-u3. Constants `FlowConstants`. Read the slot maps'
    /// neighbours from their values before this dispatch (STF §5.4.2: US's in-place race; double-buffer).
    MaterialInFlow,
    /// `MaterialDiffusion/MaterialDiffusion` (STF §5.4.3), one slot per job. Bindings: `source` t0 (the slot's map),
    /// `totalmaterialmap` t1, `indexBuffer` t2 (int), `target` u0 (tempSurface). Constants `GridConstants`. Swaps the slot
    /// map and tempSurface.
    MaterialDiffusion,
    /// `ClearFlow/ClearFlow` (STF §5.4.4). Bindings: `dataBuffer` t0 (`GpuFloat4`; record z), `liquidFlowMap` u0,
    /// `gasFlowMap` u1. Constants `GridConstants`. Quirk bit T2.3.
    ClearFlow,
    /// `ClearFlow/ScaleFlow` (STF §5.4.4). As `ClearFlow`.
    ScaleFlow,
    /// `RedistributeGas/RedistributeGas` (STF §5.4.5). Bindings: `indexBuffer` t0, `dataBuffer` t1 (`GpuFloat3`),
    /// `map0..map3` u0-u3. Constants `MapOffsetConstants`.
    RedistributeGas,
    /// `MaterialPhaseChange/MaterialPhaseChange` (STF §5.5.1). Bindings: `datamap` t0, `totalmaterialmap` t1,
    /// `materialIndices` t2 (float4x4 per atlas index), `perObjectData` t3, `materialData` t4 (`MaterialParams`),
    /// `indexBuffer` t5 (int), `map0..map3` u0-u3. Constants `PhaseChangeConstants`. Quirk bits T2.7 (both).
    MaterialPhaseChange,
    /// `InstantPhaseChange/InstantPhaseChange` (STF §5.5.2). Bindings: `datamap` t0, `indexBuffer` t1, `dataBuffer` t2
    /// (`GpuFloat3`), `perObjectData` t3, `materialIndices` t4, `materialData` t5, `map0..map3` u0-u3. Constants
    /// `MapOffsetConstants`.
    InstantPhaseChange,
    /// `ChangeSeaLevel/ChangeSeaLevel` (STF §5.6.1). Bindings: `indexBuffer` t0, `dataBuffer` t1 (`GpuFloat4`),
    /// `datamap` t2, `map0..map3` u0-u3. Constants `MapOffsetConstants`.
    ChangeSeaLevel,
    /// `GeneratePhaseColors/ComputePhaseColors` (render only, STF §5.5.2). Bindings: `materialIndices` t0,
    /// `_MaterialColors` t1 (`GpuMaterialColors`, one per material),
    /// `indexBuffer` t2, `accumulatedPhase` t3, `source0..3` t4-t7, `sourceArray` t8 (phasecolors), `target` u0
    /// (phasecolorsTemp). Constants `PhaseColorsConstants`. Swaps phasecolors and phasecolorsTemp.
    ComputePhaseColors,
    /// `GeneratePhaseColors/ComputePhaseColorBorders` (render only). Bindings: `indexBuffer` t0, `accumulatedPhase` t1,
    /// `sourceArray` t2, `target` u0. Constants `PhaseColorsConstants`. Swaps phasecolors and phasecolorsTemp.
    ComputePhaseColorBorders,
    /// `GenerateNormals/ComputeNormals` (render only). Bindings: `_DataMap` t0, `_WaterMap` t1 (accumulatedPhase),
    /// `perObjectData` t2, `indexBuffer` t3 (int), `target` u0 (normalmap). Constants `GridConstants`.
    ComputeNormals,
}

impl Kernel {
    /// The shader folder in the decompile's `shaders/compute/`.
    pub fn shader_folder(self) -> &'static str {
        use Kernel::*;
        match self {
            ClearData => "ClearData",
            Reorder => "ReOrder",
            InitializeElevation => "InitializeElevation",
            CopyFromArray => "CopyFromArray",
            ImpactArea | ImpactInfluence => "ImpactArea",
            HeatArea => "HeatArea",
            MaterialTransfer => "MaterialTransfer",
            ChangeMaterialVolume => "ChangeMaterialVolume",
            CombineMaterials => "CombineMaterials",
            ReplaceMaterial => "ReplaceMaterial",
            ReduceElevation | ReduceElevationSecondPass => "ReduceElevation",
            ReduceMaterialSums => "ReduceMaterialSums",
            ReduceTemperatureSelectChannel | ReduceTemperatureComputeReduction => "ReduceTemperature",
            ReduceSeaLevelCurve | ReduceSeaLevelCurveComputeSumReduction => "ReduceSeaLevelCurve",
            StartingTemperature => "StartingTemperature",
            ComputeTemperature => "SurfaceTemperature",
            SteadyStateTemperature => "SteadyStateTemperature",
            ChangeTemperature => "ChangeTemperature",
            RamPressure => "RamPressure",
            MaterialOutFlow => "MaterialOutFlow",
            MaterialInFlow => "MaterialInFlow",
            MaterialDiffusion => "MaterialDiffusion",
            ClearFlow | ScaleFlow => "ClearFlow",
            RedistributeGas => "RedistributeGas",
            MaterialPhaseChange => "MaterialPhaseChange",
            InstantPhaseChange => "InstantPhaseChange",
            ChangeSeaLevel => "ChangeSeaLevel",
            ComputePhaseColors | ComputePhaseColorBorders => "GeneratePhaseColors",
            ComputeNormals => "GenerateNormals",
        }
    }

    /// The kernel's name inside its shader (`<kernel>__v0.wgsl`).
    pub fn kernel_name(self) -> &'static str {
        use Kernel::*;
        match self {
            ReduceElevationSecondPass => "SecondPass",
            ReduceTemperatureSelectChannel => "SelectChannel",
            ReduceTemperatureComputeReduction => "ComputeReduction",
            ReduceSeaLevelCurveComputeSumReduction => "ComputeSumReduction",
            SteadyStateTemperature => "SteadyStateTemperature",
            _ => match self.shader_folder() {
                "ReOrder" => "Reorder",
                _ => self.short_name(),
            },
        }
    }

    fn short_name(self) -> &'static str {
        use Kernel::*;
        match self {
            ClearData => "ClearData",
            InitializeElevation => "InitializeElevation",
            CopyFromArray => "CopyFromArray",
            ImpactArea => "ImpactArea",
            ImpactInfluence => "ImpactInfluence",
            HeatArea => "HeatArea",
            MaterialTransfer => "MaterialTransfer",
            ChangeMaterialVolume => "ChangeMaterialVolume",
            CombineMaterials => "CombineMaterials",
            ReplaceMaterial => "ReplaceMaterial",
            ReduceElevation => "ReduceElevation",
            ReduceMaterialSums => "ReduceMaterialSums",
            ReduceSeaLevelCurve => "ReduceSeaLevelCurve",
            StartingTemperature => "StartingTemperature",
            ComputeTemperature => "ComputeTemperature",
            ChangeTemperature => "ChangeTemperature",
            RamPressure => "RamPressure",
            MaterialOutFlow => "MaterialOutFlow",
            MaterialInFlow => "MaterialInFlow",
            MaterialDiffusion => "MaterialDiffusion",
            ClearFlow => "ClearFlow",
            ScaleFlow => "ScaleFlow",
            RedistributeGas => "RedistributeGas",
            MaterialPhaseChange => "MaterialPhaseChange",
            InstantPhaseChange => "InstantPhaseChange",
            ChangeSeaLevel => "ChangeSeaLevel",
            ComputePhaseColors => "ComputePhaseColors",
            ComputePhaseColorBorders => "ComputePhaseColorBorders",
            ComputeNormals => "ComputeNormals",
            _ => "",
        }
    }
}

// ---- Constants ----------------------------------------------------------------------------------------------------

/// One constant's bytes (f32, i32, u32 little-endian; vectors as their components).
trait ConstField {
    fn put(&self, out: &mut [u8], offset: usize);
}

impl ConstField for f32 {
    fn put(&self, out: &mut [u8], offset: usize) {
        out[offset..offset + 4].copy_from_slice(&self.to_le_bytes());
    }
}

impl ConstField for i32 {
    fn put(&self, out: &mut [u8], offset: usize) {
        out[offset..offset + 4].copy_from_slice(&self.to_le_bytes());
    }
}

impl ConstField for u32 {
    fn put(&self, out: &mut [u8], offset: usize) {
        out[offset..offset + 4].copy_from_slice(&self.to_le_bytes());
    }
}

impl<const N: usize> ConstField for [f32; N] {
    fn put(&self, out: &mut [u8], offset: usize) {
        for (k, v) in self.iter().enumerate() {
            v.put(out, offset + 4 * k);
        }
    }
}

/// Defines a constants struct: `_GridSize` (f32 @0) and `_TileSize` (float2 @4) first, as every surface kernel has
/// them, then the listed fields with their `meta.json` name and offset; `quirks` (u32) right after US's cbuffer.
macro_rules! constants {
    ($(#[$m:meta])* $name:ident, $size:expr, { $($(#[$fm:meta])* $field:ident ($meta:literal): $ty:ty = $off:expr),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $name {
            /// `_GridSize` (f32 @0): tiles per side, G.
            pub grid_size: f32,
            /// `_TileSize` (float2 @4): the tile's texels (TS.x, TS.y); for a reduction pass, the source tile.
            pub tile_size: [f32; 2],
            $($(#[$fm])* pub $field: $ty,)*
            /// The kernel fixes' bits (`QUIRK_*`), at byte `SIZE`: 0 is US.
            pub quirks: u32,
        }

        impl $name {
            /// US's cbuffer size (`meta.json` `byteSize`); `quirks` sits at this offset.
            pub const SIZE: usize = $size;

            /// US's cbuffer bytes, then a 16-byte block whose first word is `quirks` (`SIZE + 16` bytes).
            pub fn as_bytes(&self) -> Vec<u8> {
                let mut out = vec![0u8; $size + 16];
                self.grid_size.put(&mut out, 0);
                self.tile_size.put(&mut out, 4);
                $(self.$field.put(&mut out, $off);)*
                self.quirks.put(&mut out, $size);
                out
            }

            /// Each constant's `meta.json` name and byte offset.
            pub fn layout() -> &'static [(&'static str, usize)] {
                &[("_GridSize", 0), ("_TileSize", 4), $(($meta, $off),)*]
            }
        }
    };
}

constants!(
    /// `ClearData`, `CopyFromArray`, `StartingTemperature`, `ChangeTemperature`, `RamPressure`, `MaterialDiffusion`,
    /// `ClearFlow`, `ScaleFlow`, `ComputeNormals` (32-byte cbuffer: only the grid).
    GridConstants, 32, {}
);
constants!(
    /// `ImpactInfluence` (its own 48-byte cbuffer, only the grid).
    GridConstants48, 48, {}
);
constants!(
    /// `Reorder` (`ReOrder/meta.json`).
    ReorderConstants, 48, {
        /// The old grid size.
        small_grid_size ("_SmallGridSize"): f32 = 32,
        /// 1 for the datamap (bilinear), 0 for the others (nearest).
        displacement ("_Displacement"): f32 = 36,
    }
);
constants!(
    /// `InitializeElevation`.
    InitializeElevationConstants, 48, {
        /// The first record of this heightmap pair's group.
        base_index ("_BaseIndex"): i32 = 32,
    }
);
constants!(
    /// `ImpactArea`. US also sets `_Displace = 1`, which the kernel does not declare.
    ImpactAreaConstants, 48, {
        /// 1.1.
        inflation ("_Inflation"): f32 = 32,
        /// `Tweakables.craterDepth` (2.0).
        crater_depth ("_CraterDepth"): f32 = 36,
    }
);
constants!(
    /// `HeatArea`.
    HeatAreaConstants, 48, {
        /// 1.
        displace ("_Displace"): f32 = 32,
        /// 1.1.
        inflation ("_Inflation"): f32 = 36,
    }
);
constants!(
    /// `MaterialTransfer` (`batchIndex`), `ChangeMaterialVolume`, `CombineMaterials`, `RedistributeGas`,
    /// `InstantPhaseChange`, `ChangeSeaLevel` (`_MapIndexOffset`): the batch's first slot, 4·batch.
    MapOffsetConstants, 48, {
        /// `_MapIndexOffset` (or `batchIndex` for `MaterialTransfer`), f32.
        map_index_offset ("_MapIndexOffset"): f32 = 32,
    }
);
constants!(
    /// `ReplaceMaterial`.
    ReplaceMaterialConstants, 48, {
        /// (slot of the `To` material, slot of the `From` material).
        map_index_pair ("_MapIndexPair"): [f32; 2] = 32,
    }
);
constants!(
    /// `ReduceElevation`, `SecondPass`, `ReduceMaterialSums`.
    ReduceConstants, 48, {
        /// 2 or 1 (uint).
        scansize ("scansize"): u32 = 32,
        /// uint 0/1.
        use_area ("useArea"): u32 = 36,
    }
);
constants!(
    /// `SelectChannel`.
    SelectChannelConstants, 48, {
        channel ("channel"): u32 = 32,
        scansize ("scansize"): u32 = 36,
        use_area ("useArea"): u32 = 40,
        use_lapse ("useLapse"): u32 = 44,
    }
);
constants!(
    /// `ComputeReduction` (its own cbuffer: no `channel`, no `useLapse`).
    ComputeReductionConstants, 48, {
        scansize ("scansize"): u32 = 36,
        use_area ("useArea"): u32 = 40,
    }
);
constants!(
    /// `ReduceSeaLevelCurve`, `ComputeSumReduction` (`useArea` is set by US but not in the cbuffer).
    SeaLevelCurveConstants, 48, {
        scansize ("scansize"): u32 = 32,
    }
);
constants!(
    /// `ComputeTemperature`. `_InvGridSize` is set by US but compiled out.
    ComputeTemperatureConstants, 48, {
        /// `(float)AdvanceTime`.
        delta ("_Delta"): f32 = 28,
        /// The radiative source count, as a float.
        radiative_source_count ("_RadiativeSourceCount"): f32 = 32,
        /// `Settings.Simulation.HeatFlowCapacity`.
        heat_flow_capacity ("_HeatFlowCapacity"): f32 = 36,
    }
);
constants!(
    /// `SteadyStateTemperature`.
    SteadyStateConstants, 48, {
        radiative_source_count ("_RadiativeSourceCount"): f32 = 32,
    }
);
constants!(
    /// `MaterialOutFlow`, `MaterialInFlow`.
    FlowConstants, 32, {
        /// `1f / TileSize`.
        inverse_tile_size ("_InverseTileSize"): [f32; 2] = 16,
        delta ("_Delta"): f32 = 28,
    }
);
constants!(
    /// `MaterialPhaseChange`.
    PhaseChangeConstants, 48, {
        delta ("_Delta"): f32 = 28,
        map_index_offset ("_MapIndexOffset"): f32 = 32,
    }
);
constants!(
    /// `ComputePhaseColors`, `ComputePhaseColorBorders` (render only). US never sets `Epsilon`: 0.
    PhaseColorsConstants, 64, {
        map_count ("MapCount"): f32 = 32,
        map_start_index ("MapStartIndex"): f32 = 36,
        batch_number ("BatchNumber"): f32 = 40,
        epsilon ("Epsilon"): [f32; 4] = 48,
    }
);

/// A job's constants: the struct of its kernel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Constants {
    Grid(GridConstants),
    Grid48(GridConstants48),
    Reorder(ReorderConstants),
    InitializeElevation(InitializeElevationConstants),
    ImpactArea(ImpactAreaConstants),
    HeatArea(HeatAreaConstants),
    MapOffset(MapOffsetConstants),
    ReplaceMaterial(ReplaceMaterialConstants),
    Reduce(ReduceConstants),
    SelectChannel(SelectChannelConstants),
    ComputeReduction(ComputeReductionConstants),
    SeaLevelCurve(SeaLevelCurveConstants),
    ComputeTemperature(ComputeTemperatureConstants),
    SteadyState(SteadyStateConstants),
    Flow(FlowConstants),
    PhaseChange(PhaseChangeConstants),
    PhaseColors(PhaseColorsConstants),
}

macro_rules! each_constants {
    ($self:expr, $c:ident => $body:expr) => {
        match $self {
            Constants::Grid($c) => $body,
            Constants::Grid48($c) => $body,
            Constants::Reorder($c) => $body,
            Constants::InitializeElevation($c) => $body,
            Constants::ImpactArea($c) => $body,
            Constants::HeatArea($c) => $body,
            Constants::MapOffset($c) => $body,
            Constants::ReplaceMaterial($c) => $body,
            Constants::Reduce($c) => $body,
            Constants::SelectChannel($c) => $body,
            Constants::ComputeReduction($c) => $body,
            Constants::SeaLevelCurve($c) => $body,
            Constants::ComputeTemperature($c) => $body,
            Constants::SteadyState($c) => $body,
            Constants::Flow($c) => $body,
            Constants::PhaseChange($c) => $body,
            Constants::PhaseColors($c) => $body,
        }
    };
}

impl Constants {
    /// The bytes to copy into the job's uniform buffer: US's cbuffer, then `quirks` (see each struct).
    pub fn as_bytes(&self) -> Vec<u8> {
        each_constants!(self, c => c.as_bytes())
    }

    pub fn grid_size(&self) -> f32 {
        each_constants!(self, c => c.grid_size)
    }

    pub fn tile_size(&self) -> [f32; 2] {
        each_constants!(self, c => c.tile_size)
    }

    pub fn quirks(&self) -> u32 {
        each_constants!(self, c => c.quirks)
    }

    /// Sets the grid (`_GridSize`, `_TileSize`) as US's dispatch closures read it, at playback.
    pub(crate) fn set_grid(&mut self, grid_size: f32, tile_size: [f32; 2]) {
        each_constants!(self, c => {
            c.grid_size = grid_size;
            c.tile_size = tile_size;
        })
    }

    pub(crate) fn set_quirks(&mut self, quirks: u32) {
        each_constants!(self, c => c.quirks = quirks)
    }
}

// ---- Textures, buffers, readbacks ---------------------------------------------------------------------------------

/// A texture by name. The atlas maps (SI §3.2) are all `AtlasInfo::domain_size` (2·Res × Res), linear, point
/// filtered, clamped, read-write; RGBA32F except `InfluenceMap` (R32F), `Normalmap` (RGBA8) and the phase colours
/// (RGBA8 arrays of 3 layers). The game keeps them from frame to frame (the atlas is the simulation's state).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Map {
    /// x sea-level temperature (K), y elevation / ER, z displacement / ER, w crater mark.
    Datamap,
    /// Material slot 0..MaterialSlots−1: x liquid height / ER, y gas pressure (Pa), z solid height / ER, w snow.
    Material(u8),
    /// Each cell's outgoing liquid flux to S, E, N, W (STF §3.1).
    LiquidFlow,
    /// Each cell's outgoing gas flux to S, E, N, W.
    GasFlow,
    /// The ping-pong scratch map.
    TempSurface,
    /// Σ of the material maps (`CombineMaterials`).
    AccumulatedPhase,
    /// Per-frame pressure influence (R32F), cleared to 0 at the end of the AdvanceSim chain.
    InfluenceMap,
    /// Render only (RGBA8).
    Normalmap,
    /// Render only (RGBA8 array, 3 layers).
    PhaseColors,
    /// Render only (RGBA8 array, 3 layers).
    PhaseColorsTemp,
    /// Unity's `Texture2D.blackTexture` (4×4, all 0), bound for a batch's slots beyond `MaterialSlots`; writes to it
    /// are dropped.
    Black,
    /// Unity's `Texture2D.grayTexture` (4×4, 0.5 in every channel): the heightmap of a body without one.
    Gray,
    /// One of US's height maps (never [`HeightMap::Blank`](super::HeightMap::Blank), which is bound as `Gray`): a
    /// read-only texture the game loads (US samples its alpha; the game's R8 copies hold it in red). Bound by
    /// `InitializeElevation`.
    HeightMap(super::HeightMap),
    /// A texture the job uploads (`GpuJob::uploads`): a seeded tile.
    Seed(u32),
    /// A reduction's temporary target: pass `pass` (0 first) of material slot `slot` (0 for single-map reductions) of
    /// readback `readback`. Size in the binding; create it for the job, keep it until the readback's last pass ran.
    Reduction { readback: ReadbackId, slot: u8, pass: u8 },
}

/// How a job uses a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// A texture SRV (`t` register).
    Read,
    /// A read-write storage texture (`u` register).
    ReadWrite,
}

/// One texture binding of a job, by its name in the kernel.
#[derive(Clone, Debug, PartialEq)]
pub struct TextureBinding {
    pub name: &'static str,
    pub map: Map,
    pub access: Access,
    /// The texture's size in texels (width, height).
    pub size: [u32; 2],
}

/// One structured buffer of a job, by its name in the kernel: the records' bytes (`records` module types).
#[derive(Clone, Debug, PartialEq)]
pub struct BufferBinding {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

/// A texture the game makes (or refills) before the job: RGBA32F texels, row-major from row 0 (the south pole).
#[derive(Clone, Debug, PartialEq)]
pub struct TextureUpload {
    pub map: Map,
    pub size: [u32; 2],
    pub texels: Vec<[f32; 4]>,
}

/// Names a readback request; the game hands the data back with it (`UsWorld::give_surface_readback`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReadbackId(pub u64);

/// The four readback systems (SI §5.9, STF §5.3, §5.6.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReadbackKind {
    /// `SurfaceReadbackTemperatureSystem`: per tile (max, min, area mean, sum) temperature, alternating sea-level and
    /// surface (lapse-corrected) requests.
    Temperature,
    /// `SurfaceReadbackSeaLevelSystem`: the 4-point sea-level volume curve.
    SeaLevel,
    /// `SurfaceReadbackMaterialSumsSystem`: per slot and tile (Σ liquid·dΩ, Σ gas·dΩ, Σ solid·dΩ, 0).
    MaterialSums,
    /// `SurfaceReadbackElevationSystem`: per tile (max, min, mean, Σ e·dΩ) elevation.
    Elevation,
}

/// Read these textures back after the job that carries the request (asynchronously; hand the data back when it has
/// arrived). Each source is `size` = (2G, G) RGBA32F texels; the data handed back is every source's texels in order
/// (sources in slot order, rows from 0, each row left to right), as f32 x, y, z, w: `4·2G·G·sources.len()` floats.
/// Texel pair (2c, 2c+1) of row r belongs to atlas index `r·G + c`.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadbackRequest {
    pub id: ReadbackId,
    pub kind: ReadbackKind,
    pub sources: Vec<Map>,
    pub size: [u32; 2],
}

/// One dispatch.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuJob {
    pub kernel: Kernel,
    pub constants: Constants,
    /// Structured buffers in the kernel's binding order.
    pub buffers: Vec<BufferBinding>,
    /// Textures in the kernel's binding order (`Read` ones first, as `meta.json` lists them).
    pub textures: Vec<TextureBinding>,
    /// Thread groups (x, y, z): `max(1, TS/8)` per axis (US's `SafeDispatch`, integer division, so a tile that is not
    /// a multiple of 8 leaves texels out and one under 8 runs past the tile: SI §7), z = the dispatch count.
    pub groups: [u32; 3],
    /// Textures to create or fill before the dispatch.
    pub uploads: Vec<TextureUpload>,
    /// After the dispatch, the two maps exchange roles (US's `SwapDispatch` swaps the C# references; copying the second
    /// into the first is equivalent).
    pub swap_after: Option<(Map, Map)>,
    /// After the dispatch, clear this texture to 0 (US's `GL.Clear` of the influence map at the end of the AdvanceSim
    /// chain). Do it even when skipping a render-only job.
    pub clear_after: Option<Map>,
    /// After the dispatch, read these back.
    pub readback: Option<ReadbackRequest>,
    /// Draws only (normals, phase colours): no simulated value reads its output; the game may run or skip it.
    pub render_only: bool,
}

impl GpuJob {
    pub(crate) fn new(kernel: Kernel, constants: Constants, count: u32) -> GpuJob {
        GpuJob {
            kernel,
            constants,
            buffers: Vec::new(),
            textures: Vec::new(),
            groups: [1, 1, count],
            uploads: Vec::new(),
            swap_after: None,
            clear_after: None,
            readback: None,
            render_only: false,
        }
    }

    pub(crate) fn buffer(mut self, name: &'static str, bytes: Vec<u8>) -> GpuJob {
        self.buffers.push(BufferBinding { name, bytes });
        self
    }

    pub(crate) fn texture(mut self, name: &'static str, map: Map, access: Access, size: [u32; 2]) -> GpuJob {
        self.textures.push(TextureBinding { name, map, access, size });
        self
    }
}

/// The frame's GPU work, in US's playback order (SI §4: each system's dispatch closure in insertion order, then the
/// readback systems' reductions).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceFrame {
    pub jobs: Vec<GpuJob>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_layouts_match_meta_json() {
        // The decompile's meta.json `$Globals` (typed in): name, offset, byte size.
        assert_eq!(GridConstants::SIZE, 32);
        assert_eq!(GridConstants48::SIZE, 48);
        assert_eq!(ReorderConstants::layout(), &[("_GridSize", 0), ("_TileSize", 4), ("_SmallGridSize", 32), ("_Displacement", 36)]);
        assert_eq!(InitializeElevationConstants::layout()[2], ("_BaseIndex", 32));
        assert_eq!(ImpactAreaConstants::layout()[2..], [("_Inflation", 32), ("_CraterDepth", 36)]);
        assert_eq!(HeatAreaConstants::layout()[2..], [("_Displace", 32), ("_Inflation", 36)]);
        assert_eq!(MapOffsetConstants::layout()[2], ("_MapIndexOffset", 32));
        assert_eq!(ReplaceMaterialConstants::layout()[2], ("_MapIndexPair", 32));
        assert_eq!(ReduceConstants::layout()[2..], [("scansize", 32), ("useArea", 36)]);
        assert_eq!(SelectChannelConstants::layout()[2..], [("channel", 32), ("scansize", 36), ("useArea", 40), ("useLapse", 44)]);
        assert_eq!(ComputeReductionConstants::layout()[2..], [("scansize", 36), ("useArea", 40)]);
        assert_eq!(SeaLevelCurveConstants::layout()[2], ("scansize", 32));
        assert_eq!(
            ComputeTemperatureConstants::layout()[2..],
            [("_Delta", 28), ("_RadiativeSourceCount", 32), ("_HeatFlowCapacity", 36)]
        );
        assert_eq!(SteadyStateConstants::layout()[2], ("_RadiativeSourceCount", 32));
        assert_eq!(FlowConstants::SIZE, 32);
        assert_eq!(FlowConstants::layout()[2..], [("_InverseTileSize", 16), ("_Delta", 28)]);
        assert_eq!(PhaseChangeConstants::layout()[2..], [("_Delta", 28), ("_MapIndexOffset", 32)]);
        assert_eq!(PhaseColorsConstants::SIZE, 64);
        assert_eq!(PhaseColorsConstants::layout()[5], ("Epsilon", 48));
    }

    #[test]
    fn constants_bytes() {
        let c = ComputeTemperatureConstants {
            grid_size: 2.0,
            tile_size: [1024.0, 512.0],
            delta: 60.0,
            radiative_source_count: 1.0,
            heat_flow_capacity: 2.08E-07,
            quirks: QUIRK_T2_3_ATLAS_INDEX_GUARD,
        };
        let b = c.as_bytes();
        assert_eq!(b.len(), 48 + 16);
        let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!((f(0), f(4), f(8), f(28), f(32), f(36)), (2.0, 1024.0, 512.0, 60.0, 1.0, 2.08E-07));
        assert_eq!(u32::from_le_bytes(b[48..52].try_into().unwrap()), 2);
        let r = SelectChannelConstants { scansize: 2, use_lapse: 1, ..Default::default() }.as_bytes();
        assert_eq!(u32::from_le_bytes(r[36..40].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(r[44..48].try_into().unwrap()), 1);
    }

    #[test]
    fn quirk_word() {
        assert_eq!(kernel_quirks(&Quirks::universe_sandbox()), 0);
        let q = Quirks { t2_2_crater_centre_atan2: true, t2_9_flow_limiter_gas: true, ..Quirks::default() };
        assert_eq!(kernel_quirks(&q), QUIRK_T2_2_CRATER_CENTRE | QUIRK_T2_9_FLOW_LIMITER_GAS);
    }

    #[test]
    fn kernel_names() {
        assert_eq!((Kernel::Reorder.shader_folder(), Kernel::Reorder.kernel_name()), ("ReOrder", "Reorder"));
        assert_eq!(Kernel::ComputeTemperature.shader_folder(), "SurfaceTemperature");
        assert_eq!(Kernel::ReduceElevationSecondPass.kernel_name(), "SecondPass");
        assert_eq!(Kernel::ImpactInfluence.shader_folder(), "ImpactArea");
        assert_eq!(Kernel::ScaleFlow.kernel_name(), "ScaleFlow");
    }
}
