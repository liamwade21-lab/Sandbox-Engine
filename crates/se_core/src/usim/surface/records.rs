//! The GPU records the surface systems build, byte for byte as US's C# `StructLayout(Sequential)` structs (SI §3.4,
//! STF §3.3): f32 and i32 fields only, little-endian, no padding. Each has `as_bytes`, and a test of its size and of
//! every field's offset. A job's structured buffer is the records' bytes one after another (`records_bytes`).

use crate::usim::materials::MaterialParams;

/// A record a structured buffer holds: its byte size and its little-endian bytes.
pub trait GpuRecord {
    /// The C# struct's `Marshal.SizeOf`.
    const SIZE: usize;
    /// Appends the record's bytes.
    fn write(&self, out: &mut Vec<u8>);
    /// The record's bytes.
    fn as_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::SIZE);
        self.write(&mut out);
        out
    }
}

/// A buffer of records, one after another (`ComputeBuffer.SetData`).
pub fn records_bytes<T: GpuRecord>(records: &[T]) -> Vec<u8> {
    let mut out = Vec::with_capacity(records.len() * T::SIZE);
    for r in records {
        r.write(&mut out);
    }
    out
}

fn put(out: &mut Vec<u8>, values: &[f32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn put_i(out: &mut Vec<u8>, values: &[i32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// SI §3.4: `GPUImpact` (68 B), one per surface body of an `ImpactEvent` (`SurfaceImpactHeatSystem`). Read by
/// `ImpactArea` and `ImpactInfluence`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuImpact {
    /// (u, v) of the impact's first contact normal (SI §3.1 `LocalToSurface`).
    pub main_position: [f32; 2],
    /// (u, v) of the current contact normal.
    pub secondary_position: [f32; 2],
    /// Radians (shockwave radius / body radius).
    pub main_radius: f32,
    pub secondary_radius: f32,
    pub intersection_ring: f32,
    /// Never assigned in US: always 0 (SI §3.4).
    pub max_intersection_ring: f32,
    /// K, an absolute floor inside the ring (SI §5.5).
    pub ring_temperature: f32,
    /// K this frame.
    pub temperature_change: f32,
    pub atlas_index: f32,
    pub crater_radius: f32,
    pub max_crater_radius: f32,
    pub crater_fraction: f32,
    /// Not read by the kernel.
    pub hardness: f32,
    /// 1000 K.
    pub kinetic: f32,
    /// Read only by `ImpactInfluence`.
    pub pressure_factor: f32,
}

impl GpuRecord for GpuImpact {
    const SIZE: usize = 68;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.main_position);
        put(out, &self.secondary_position);
        put(
            out,
            &[
                self.main_radius,
                self.secondary_radius,
                self.intersection_ring,
                self.max_intersection_ring,
                self.ring_temperature,
                self.temperature_change,
                self.atlas_index,
                self.crater_radius,
                self.max_crater_radius,
                self.crater_fraction,
                self.hardness,
                self.kinetic,
                self.pressure_factor,
            ],
        );
    }
}

/// SI §3.4: `GPUHeat` (32 B), ejection heat (`SurfaceEjectionHeatSystem`, read by `HeatArea`). The system sets only
/// position, radius, value and atlas index.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuHeat {
    pub position: [f32; 2],
    pub radius: f32,
    pub value: f32,
    pub depth: f32,
    pub rim_height: f32,
    pub atlas_index: f32,
    pub hardness: f32,
}

impl GpuRecord for GpuHeat {
    const SIZE: usize = 32;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.position);
        put(out, &[self.radius, self.value, self.depth, self.rim_height, self.atlas_index, self.hardness]);
    }
}

/// SI §3.4: `GPUMaterialTransfer` (144 B), an impactor's deposit (`SurfaceMaterialTransferSystem`, read by
/// `MaterialTransfer`). The two `float4x4` are Unity's column-major matrices: element `k` (material slot `k`) is at
/// flat index `k` (`SetValue(k)` writes column `k / 4`, row `k % 4`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuMaterialTransfer {
    pub position: [f32; 2],
    pub atlas_index: f32,
    pub radius: f32,
    pub mat_radius: [f32; 16],
    pub mat_value: [f32; 16],
}

impl GpuRecord for GpuMaterialTransfer {
    const SIZE: usize = 144;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.position);
        put(out, &[self.atlas_index, self.radius]);
        put(out, &self.mat_radius);
        put(out, &self.mat_value);
    }
}

/// SI §3.4: `GPUVolumeChange` (24 B): `mode` 0 sets, 1 scales (a negative value sets |value|), 2 the gas mode no C#
/// caller uses (SI §5.8). `index` = (atlas index, material slot). Read by `ChangeMaterialVolume`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuVolumeChange {
    pub mode: f32,
    pub index: [f32; 2],
    /// (liquid, gas, solid).
    pub value: [f32; 3],
}

impl GpuRecord for GpuVolumeChange {
    const SIZE: usize = 24;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &[self.mode]);
        put(out, &self.index);
        put(out, &self.value);
    }
}

/// STF §3.3: `GPURamPressure` (40 B), read by `RamPressure`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuRamPressure {
    pub direction: [f32; 3],
    pub motion: [f32; 3],
    pub atlas_index: f32,
    pub temperature_change: f32,
    pub distance_to_atmosphere: f32,
    pub radius: f32,
}

impl GpuRecord for GpuRamPressure {
    const SIZE: usize = 40;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.direction);
        put(out, &self.motion);
        put(out, &[self.atlas_index, self.temperature_change, self.distance_to_atmosphere, self.radius]);
    }
}

/// SI §3.4: `HeightSampleData` (36 B), read by `InitializeElevation`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeightSampleData {
    pub atlas_index: i32,
    pub mix: [f32; 2],
    pub offset: [f32; 2],
    pub flip: [f32; 4],
}

impl GpuRecord for HeightSampleData {
    const SIZE: usize = 36;
    fn write(&self, out: &mut Vec<u8>) {
        put_i(out, &[self.atlas_index]);
        put(out, &self.mix);
        put(out, &self.offset);
        put(out, &self.flip);
    }
}

/// STF §3.3: `GPUFloat4` (16 B): `(atlas index, y, z, w)`. `ChangeSeaLevel` (map index, level, fill), `ChangeTemperature`
/// (value, surface change, mode), `ClearFlow`/`ScaleFlow` (atlas, liquid, gas, unused).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuFloat4 {
    pub value: [f32; 4],
}

impl GpuRecord for GpuFloat4 {
    const SIZE: usize = 16;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.value);
    }
}

/// STF §3.3: `GPUFloat3` (12 B): `(atlas index, map index, value)` (`RedistributeGas`, `InstantPhaseChange`,
/// `ReplaceMaterial`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuFloat3 {
    pub value: [f32; 3],
}

impl GpuRecord for GpuFloat3 {
    const SIZE: usize = 12;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.value);
    }
}

/// A `float2` record (8 B): `StartingTemperature`'s `(atlas index, T)` and `SteadyStateTemperature`'s
/// `(atlas index, notLocked)`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuFloat2 {
    pub value: [f32; 2],
}

impl GpuRecord for GpuFloat2 {
    const SIZE: usize = 8;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.value);
    }
}

/// An `int` record (4 B): atlas indices (`ClearData`, `Reorder`, the AdvanceSim chain's `indexBuffer`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuInt {
    pub value: i32,
}

impl GpuRecord for GpuInt {
    const SIZE: usize = 4;
    fn write(&self, out: &mut Vec<u8>) {
        put_i(out, &[self.value]);
    }
}

/// An `int2` record (8 B): `CopyFromArray`'s `(atlas index, texture k)`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuInt2 {
    pub value: [i32; 2],
}

impl GpuRecord for GpuInt2 {
    const SIZE: usize = 8;
    fn write(&self, out: &mut Vec<u8>) {
        put_i(out, &self.value);
    }
}

/// SI §3.4: the `DispatchPipeline` index table entry `int3(atlasIndex, firstRecord, recordCount)` (12 B), one per
/// distinct tile; the dispatch's z is the entry.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IndexEntry {
    pub atlas_index: i32,
    pub start: i32,
    pub count: i32,
}

impl GpuRecord for IndexEntry {
    const SIZE: usize = 12;
    fn write(&self, out: &mut Vec<u8>) {
        put_i(out, &[self.atlas_index, self.start, self.count]);
    }
}

/// STF §3.3: `GPURadiationSource` (16 B): world position (f32) and luminosity (W).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuRadiationSource {
    pub position: [f32; 3],
    pub luminosity: f32,
}

impl GpuRecord for GpuRadiationSource {
    const SIZE: usize = 16;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.position);
        put(out, &[self.luminosity]);
    }
}

/// rendering-surface.md §3: `MaterialColors` (60 B, `MaterialColors.cs`), one per material in
/// `MaterialsByDensityDescending` order: `gasColor` @0, `liquidColor` @16, `solidColor` @32 (RGBA f32),
/// `liquidBackScatterDistance` @48, `rayleighScatteringFactor` @52, `atmosphereOpacityFactor` @56.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuMaterialColors {
    pub gas_color: [f32; 4],
    pub liquid_color: [f32; 4],
    pub solid_color: [f32; 4],
    pub liquid_back_scatter_distance: f32,
    pub rayleigh_scattering_factor: f32,
    pub atmosphere_opacity_factor: f32,
}

impl GpuRecord for GpuMaterialColors {
    const SIZE: usize = 60;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.gas_color);
        put(out, &self.liquid_color);
        put(out, &self.solid_color);
        put(out, &[self.liquid_back_scatter_distance, self.rayleigh_scattering_factor, self.atmosphere_opacity_factor]);
    }
}

/// STF §5.1: `UpdateMaterialColorsJob` (`SurfaceSharedDataSystem.cs:20-44`) for one material: its `GPUColorParams`
/// (the custom colours replace them only when the user picks one, which nothing here can) with
/// `rayleighScatteringFactor = RayleighScatteringFactor`.
pub fn material_colors_gpu(m: &crate::usim::materials::Material) -> GpuMaterialColors {
    let c = &m.colors;
    GpuMaterialColors {
        gas_color: c.gas_color,
        liquid_color: c.liquid_color,
        solid_color: c.solid_color,
        liquid_back_scatter_distance: c.liquid_back_scatter_distance,
        rayleigh_scattering_factor: m.rayleigh_scattering_factor(),
        atmosphere_opacity_factor: c.atmosphere_opacity_factor,
    }
}

/// SI §3.4, STF §3.3: `SurfaceGridSystem.PerObjectData` (212 B), indexed by atlas index, filled by
/// `SurfaceSharedDataSystem` (STF §5.1).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerObjectData {
    pub albedo: f32,
    pub non_directional_power: f32,
    pub localized_power: f32,
    pub volume_power: f32,
    pub radius: f32,
    pub mass: f32,
    pub elevation_range: f32,
    pub elevation_min: f32,
    pub rotation_average: f32,
    pub surface_gravity: f32,
    pub spin_vector: [f32; 3],
    /// `float3x3`, column-major (columns c0, c1, c2).
    pub tidal_tensor: [f32; 9],
    pub sea_level_elevation: f32,
    pub lapse_rate: f32,
    /// (min, max) sea-level temperature.
    pub sea_level_temperature: [f32; 2],
    pub geostrophic_wind_speed: f32,
    pub boiling_point: f32,
    pub freezing_point: f32,
    pub surface_heat_capacity: f32,
    pub specific_heat_capacity: f32,
    pub emissivity_factor: f32,
    pub heating_flags: i32,
    pub material_flags: i32,
    pub simulation_flags: i32,
    pub visibility_flags: i32,
    pub surface_normal_strength: [f32; 4],
    pub sea_level_scale: f32,
    pub cloud_opacity: f32,
    pub cloud_coverage: f32,
    pub cloud_a_index: i32,
    pub cloud_b_index: i32,
    pub cloud_band_a_rotation: f32,
    pub cloud_band_b_rotation: f32,
    pub cloud_pole_a_rotation: f32,
    pub cloud_pole_b_rotation: f32,
    pub cloud_a_height_scale: f32,
    pub cloud_b_height_scale: f32,
    pub atmosphere_height: f32,
    pub atmosphere_height_scale: f32,
}

impl GpuRecord for PerObjectData {
    const SIZE: usize = 212;
    fn write(&self, out: &mut Vec<u8>) {
        put(
            out,
            &[
                self.albedo,
                self.non_directional_power,
                self.localized_power,
                self.volume_power,
                self.radius,
                self.mass,
                self.elevation_range,
                self.elevation_min,
                self.rotation_average,
                self.surface_gravity,
            ],
        );
        put(out, &self.spin_vector);
        put(out, &self.tidal_tensor);
        put(out, &[self.sea_level_elevation, self.lapse_rate]);
        put(out, &self.sea_level_temperature);
        put(
            out,
            &[
                self.geostrophic_wind_speed,
                self.boiling_point,
                self.freezing_point,
                self.surface_heat_capacity,
                self.specific_heat_capacity,
                self.emissivity_factor,
            ],
        );
        put_i(out, &[self.heating_flags, self.material_flags, self.simulation_flags, self.visibility_flags]);
        put(out, &self.surface_normal_strength);
        put(out, &[self.sea_level_scale, self.cloud_opacity, self.cloud_coverage]);
        put_i(out, &[self.cloud_a_index, self.cloud_b_index]);
        put(
            out,
            &[
                self.cloud_band_a_rotation,
                self.cloud_band_b_rotation,
                self.cloud_pole_a_rotation,
                self.cloud_pole_b_rotation,
                self.cloud_a_height_scale,
                self.cloud_b_height_scale,
                self.atmosphere_height,
                self.atmosphere_height_scale,
            ],
        );
    }
}

/// STF §3.3: `SurfaceGridSystem.PerObjectTransform` (120 B), indexed by atlas index.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerObjectTransform {
    /// World position, f32.
    pub position: [f32; 3],
    /// xyzw: `body rotation · quaternion.Euler(90°, 90°, 0)`.
    pub rotation: [f32; 4],
    /// `float4x4`, column-major.
    pub deformation: [f32; 16],
    /// Never set: 0.
    pub prev_position: [f32; 3],
    /// Never set: 0.
    pub prev_rotation: [f32; 4],
}

impl GpuRecord for PerObjectTransform {
    const SIZE: usize = 120;
    fn write(&self, out: &mut Vec<u8>) {
        put(out, &self.position);
        put(out, &self.rotation);
        put(out, &self.deformation);
        put(out, &self.prev_position);
        put(out, &self.prev_rotation);
    }
}

/// STF §3.3: the `materialData` element (88 B, `MaterialParams`, mat §3.1) as US uploads it: from the asset's
/// `GPUParams`, where `heatCapacity`, `molecularWeight`, `referenceDensityLiquid`, `layerDepth` and `eosType` are 0
/// (the blob's overrides are not used here). No live kernel reads those five.
// quirk kept (STF §3.3): the GPU copy of a material has those five fields at 0.
pub fn material_params_gpu_bytes(p: &MaterialParams) -> Vec<u8> {
    let mut out = Vec::with_capacity(88);
    put(
        &mut out,
        &[
            p.liquid_density,
            p.solid_density,
            p.heat_of_fusion,
            p.heat_of_vaporization,
            p.specific_gas_constant,
            p.reference_temp,
            p.reference_pressure,
            p.normal_melting_point,
            p.normal_boiling_point,
            p.melting_point_pressure,
            p.triple_point_temp,
            p.triple_point_pressure,
            p.critical_point_temp,
            p.critical_point_pressure,
            p.reference_high_pressure_point,
            p.reference_high_pressure_melting_temperature,
            0.0, // referenceDensityLiquid
            p.snow_gas_threshold,
            0.0, // heatCapacity
            0.0, // molecularWeight
            0.0, // layerDepth
        ],
    );
    put_i(&mut out, &[0]); // eosType
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    fn f32_at(bytes: &[u8], offset: usize) -> f32 {
        f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    /// Fills every word with its own index, writes it, and checks that word k sits at byte 4k.
    fn check_words<T: GpuRecord>(bytes: &[u8]) {
        assert_eq!(bytes.len(), T::SIZE);
        assert_eq!(T::SIZE % 4, 0);
    }

    #[test]
    fn gpu_impact_layout() {
        // SI §3.4's table.
        assert_eq!(size_of::<GpuImpact>(), 68);
        let offsets = [
            offset_of!(GpuImpact, main_position),
            offset_of!(GpuImpact, secondary_position),
            offset_of!(GpuImpact, main_radius),
            offset_of!(GpuImpact, secondary_radius),
            offset_of!(GpuImpact, intersection_ring),
            offset_of!(GpuImpact, max_intersection_ring),
            offset_of!(GpuImpact, ring_temperature),
            offset_of!(GpuImpact, temperature_change),
            offset_of!(GpuImpact, atlas_index),
            offset_of!(GpuImpact, crater_radius),
            offset_of!(GpuImpact, max_crater_radius),
            offset_of!(GpuImpact, crater_fraction),
            offset_of!(GpuImpact, hardness),
            offset_of!(GpuImpact, kinetic),
            offset_of!(GpuImpact, pressure_factor),
        ];
        assert_eq!(offsets, [0, 8, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 60, 64]);
        let r = GpuImpact {
            main_position: [1.0, 2.0],
            secondary_position: [3.0, 4.0],
            main_radius: 5.0,
            secondary_radius: 6.0,
            intersection_ring: 7.0,
            max_intersection_ring: 8.0,
            ring_temperature: 9.0,
            temperature_change: 10.0,
            atlas_index: 11.0,
            crater_radius: 12.0,
            max_crater_radius: 13.0,
            crater_fraction: 14.0,
            hardness: 15.0,
            kinetic: 16.0,
            pressure_factor: 17.0,
        };
        let b = r.as_bytes();
        check_words::<GpuImpact>(&b);
        for k in 0..17 {
            assert_eq!(f32_at(&b, 4 * k), (k + 1) as f32, "word {k}");
        }
    }

    #[test]
    fn gpu_heat_layout() {
        // SI §3.4: position 0, radius 8, value 12, depth 16, rimHeight 20, atlasIndex 24, hardness 28.
        assert_eq!(size_of::<GpuHeat>(), 32);
        assert_eq!(
            [
                offset_of!(GpuHeat, position),
                offset_of!(GpuHeat, radius),
                offset_of!(GpuHeat, value),
                offset_of!(GpuHeat, depth),
                offset_of!(GpuHeat, rim_height),
                offset_of!(GpuHeat, atlas_index),
                offset_of!(GpuHeat, hardness)
            ],
            [0, 8, 12, 16, 20, 24, 28]
        );
        let b = GpuHeat { radius: 3.0, atlas_index: 7.0, ..Default::default() }.as_bytes();
        check_words::<GpuHeat>(&b);
        assert_eq!((f32_at(&b, 8), f32_at(&b, 24)), (3.0, 7.0));
    }

    #[test]
    fn gpu_material_transfer_layout() {
        // SI §3.4: position 0, atlasIndex 8, radius 12, matRadius 16..79, matValue 80..143.
        assert_eq!(size_of::<GpuMaterialTransfer>(), 144);
        assert_eq!(
            [
                offset_of!(GpuMaterialTransfer, position),
                offset_of!(GpuMaterialTransfer, atlas_index),
                offset_of!(GpuMaterialTransfer, radius),
                offset_of!(GpuMaterialTransfer, mat_radius),
                offset_of!(GpuMaterialTransfer, mat_value)
            ],
            [0, 8, 12, 16, 80]
        );
        let mut r = GpuMaterialTransfer::default();
        r.mat_radius[2] = 0.5;
        r.mat_value[2] = 0.25;
        let b = r.as_bytes();
        check_words::<GpuMaterialTransfer>(&b);
        assert_eq!((f32_at(&b, 16 + 8), f32_at(&b, 80 + 8)), (0.5, 0.25), "slot 2 = column 0, row 2");
    }

    #[test]
    fn small_record_layouts() {
        // SI §3.4: GPUVolumeChange mode 0, index 4, value 12.
        assert_eq!(size_of::<GpuVolumeChange>(), 24);
        assert_eq!(
            [offset_of!(GpuVolumeChange, mode), offset_of!(GpuVolumeChange, index), offset_of!(GpuVolumeChange, value)],
            [0, 4, 12]
        );
        check_words::<GpuVolumeChange>(&GpuVolumeChange::default().as_bytes());
        // STF §3.3: GPURamPressure direction 0, motion 12, atlasIndex 24, temperatureChange 28, distanceToAtmosphere
        // 32, radius 36.
        assert_eq!(size_of::<GpuRamPressure>(), 40);
        assert_eq!(
            [
                offset_of!(GpuRamPressure, direction),
                offset_of!(GpuRamPressure, motion),
                offset_of!(GpuRamPressure, atlas_index),
                offset_of!(GpuRamPressure, temperature_change),
                offset_of!(GpuRamPressure, distance_to_atmosphere),
                offset_of!(GpuRamPressure, radius)
            ],
            [0, 12, 24, 28, 32, 36]
        );
        check_words::<GpuRamPressure>(&GpuRamPressure::default().as_bytes());
        // SI §3.4: HeightSampleData atlasIndex 0, mix 4, offset 12, flip 20.
        assert_eq!(size_of::<HeightSampleData>(), 36);
        assert_eq!(
            [
                offset_of!(HeightSampleData, atlas_index),
                offset_of!(HeightSampleData, mix),
                offset_of!(HeightSampleData, offset),
                offset_of!(HeightSampleData, flip)
            ],
            [0, 4, 12, 20]
        );
        let b = HeightSampleData { atlas_index: -1, ..Default::default() }.as_bytes();
        check_words::<HeightSampleData>(&b);
        assert_eq!(i32::from_le_bytes(b[0..4].try_into().unwrap()), -1);
        assert_eq!(size_of::<IndexEntry>(), 12);
        assert_eq!(size_of::<GpuRadiationSource>(), 16);
        assert_eq!(size_of::<GpuFloat4>(), 16);
        assert_eq!(size_of::<GpuFloat3>(), 12);
        assert_eq!(size_of::<GpuFloat2>(), 8);
        assert_eq!(records_bytes(&[GpuInt { value: 3 }, GpuInt { value: 1 }]), vec![3, 0, 0, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn per_object_data_layout() {
        // SI §3.4 and STF §3.3's table.
        assert_eq!(size_of::<PerObjectData>(), 212);
        let o = [
            offset_of!(PerObjectData, albedo),
            offset_of!(PerObjectData, non_directional_power),
            offset_of!(PerObjectData, localized_power),
            offset_of!(PerObjectData, volume_power),
            offset_of!(PerObjectData, radius),
            offset_of!(PerObjectData, mass),
            offset_of!(PerObjectData, elevation_range),
            offset_of!(PerObjectData, elevation_min),
            offset_of!(PerObjectData, rotation_average),
            offset_of!(PerObjectData, surface_gravity),
            offset_of!(PerObjectData, spin_vector),
            offset_of!(PerObjectData, tidal_tensor),
            offset_of!(PerObjectData, sea_level_elevation),
            offset_of!(PerObjectData, lapse_rate),
            offset_of!(PerObjectData, sea_level_temperature),
            offset_of!(PerObjectData, geostrophic_wind_speed),
            offset_of!(PerObjectData, boiling_point),
            offset_of!(PerObjectData, freezing_point),
            offset_of!(PerObjectData, surface_heat_capacity),
            offset_of!(PerObjectData, specific_heat_capacity),
            offset_of!(PerObjectData, emissivity_factor),
            offset_of!(PerObjectData, heating_flags),
            offset_of!(PerObjectData, material_flags),
            offset_of!(PerObjectData, simulation_flags),
            offset_of!(PerObjectData, visibility_flags),
            offset_of!(PerObjectData, surface_normal_strength),
            offset_of!(PerObjectData, sea_level_scale),
            offset_of!(PerObjectData, atmosphere_height_scale),
        ];
        assert_eq!(
            o,
            [0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 52, 88, 92, 96, 104, 108, 112, 116, 120, 124, 128, 132, 136, 140, 144, 160, 208]
        );
        let p = PerObjectData {
            elevation_range: 21000.0,
            sea_level_elevation: 11000.0,
            lapse_rate: 0.5,
            heating_flags: 3,
            surface_gravity: 9.8,
            atmosphere_height_scale: 1.5,
            ..Default::default()
        };
        let b = p.as_bytes();
        check_words::<PerObjectData>(&b);
        assert_eq!((f32_at(&b, 24), f32_at(&b, 36), f32_at(&b, 88), f32_at(&b, 92)), (21000.0, 9.8, 11000.0, 0.5));
        assert_eq!(i32::from_le_bytes(b[128..132].try_into().unwrap()), 3);
        assert_eq!(f32_at(&b, 208), 1.5);
    }

    #[test]
    fn per_object_transform_layout() {
        // STF §3.3: 0 Position, 12 Rotation, 28 Deformation, 92 PrevPosition, 104 PrevRotation.
        assert_eq!(size_of::<PerObjectTransform>(), 120);
        assert_eq!(
            [
                offset_of!(PerObjectTransform, position),
                offset_of!(PerObjectTransform, rotation),
                offset_of!(PerObjectTransform, deformation),
                offset_of!(PerObjectTransform, prev_position),
                offset_of!(PerObjectTransform, prev_rotation)
            ],
            [0, 12, 28, 92, 104]
        );
        check_words::<PerObjectTransform>(&PerObjectTransform::default().as_bytes());
    }

    #[test]
    fn material_params_gpu_layout() {
        // STF §3.3: liquidDensity 0 ... snowGasThreshold 68, heatCapacity 72, molecularWeight 76, layerDepth 80,
        // eosType 84; the five asset-only fields are 0 on the GPU.
        assert_eq!(size_of::<MaterialParams>(), 88);
        assert_eq!(offset_of!(MaterialParams, snow_gas_threshold), 68);
        assert_eq!(offset_of!(MaterialParams, eos_type), 84);
        let water = crate::usim::materials::material(crate::usim::materials::WATER).unwrap().params;
        let b = material_params_gpu_bytes(&water);
        assert_eq!(b.len(), 88);
        assert_eq!(f32_at(&b, 0), water.liquid_density);
        assert_eq!(f32_at(&b, 32), water.normal_boiling_point);
        assert_eq!(f32_at(&b, 52), water.critical_point_pressure);
        assert_eq!(f32_at(&b, 68), water.snow_gas_threshold);
        for offset in [64, 72, 76, 80, 84] {
            assert_eq!(f32_at(&b, offset), 0.0, "offset {offset}");
        }
    }

    #[test]
    fn material_colors_record() {
        // rendering-surface.md §3: stride 60, the colours at 0, 16, 32, the three factors at 48, 52, 56.
        assert_eq!(std::mem::size_of::<GpuMaterialColors>(), 60);
        assert_eq!(
            [
                offset_of!(GpuMaterialColors, liquid_color),
                offset_of!(GpuMaterialColors, solid_color),
                offset_of!(GpuMaterialColors, liquid_back_scatter_distance),
                offset_of!(GpuMaterialColors, rayleigh_scattering_factor),
                offset_of!(GpuMaterialColors, atmosphere_opacity_factor),
            ],
            [16, 32, 48, 52, 56]
        );
        // Water's `GPUColorParams` (data/t08/materials.json, typed in) and its `RayleighScatteringFactor`
        // (`MaterialData.cs:247-258`, worked in f64 with the f32 `GasIOR − 1f`: 0.13521232).
        let water = crate::usim::materials::material(crate::usim::materials::WATER).unwrap();
        let b = records_bytes(&[material_colors_gpu(water)]);
        assert_eq!(b.len(), 60);
        let floats: Vec<f32> = (0..15).map(|k| f32_at(&b, 4 * k)).collect();
        assert_eq!(&floats[0..4], &[0.9490197, 1.0, 1.0, 1.0]);
        assert_eq!(&floats[4..8], &[0.43921572, 0.89019614, 0.9294118, 0.9411765]);
        assert_eq!(&floats[8..12], &[0.86666673, 0.8980393, 0.91372555, 1.0]);
        assert_eq!(floats[12], 24.0);
        assert_eq!(floats[13], 0.13521231710910797f64 as f32);
        assert_eq!(floats[14], 0.1054);
        let nitrogen = crate::usim::materials::material(crate::usim::materials::NITROGEN).unwrap();
        assert_eq!(material_colors_gpu(nitrogen).rayleigh_scattering_factor, 0.17487506568431854f64 as f32);
    }
}
