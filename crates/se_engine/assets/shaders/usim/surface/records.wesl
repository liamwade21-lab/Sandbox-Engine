// The GPU records the surface kernels read, the byte twins of se_core's `surface::records` (SI §3.4, STF §3.3): every
// field a 4-byte scalar (a Rust array `name: [f32; N]` is spelled `name_0 .. name_{N-1}`), so a structured buffer's
// stride is the C# record's size. Tied by the two-file tests in throw/surface/kernels.rs.

// SI §3.4 `GPUImpact` (68 B).
struct GpuImpact {
    main_position_0: f32,
    main_position_1: f32,
    secondary_position_0: f32,
    secondary_position_1: f32,
    main_radius: f32,
    secondary_radius: f32,
    intersection_ring: f32,
    max_intersection_ring: f32,
    ring_temperature: f32,
    temperature_change: f32,
    atlas_index: f32,
    crater_radius: f32,
    max_crater_radius: f32,
    crater_fraction: f32,
    hardness: f32,
    kinetic: f32,
    pressure_factor: f32,
}

// SI §3.4 `GPUHeat` (32 B).
struct GpuHeat {
    position_0: f32,
    position_1: f32,
    radius: f32,
    value: f32,
    depth: f32,
    rim_height: f32,
    atlas_index: f32,
    hardness: f32,
}

// SI §3.4 `HeightSampleData` (36 B).
struct HeightSampleData {
    atlas_index: i32,
    mix_0: f32,
    mix_1: f32,
    offset_0: f32,
    offset_1: f32,
    flip_0: f32,
    flip_1: f32,
    flip_2: f32,
    flip_3: f32,
}

// SI §3.4 the `DispatchPipeline` index table entry `int3(atlasIndex, firstRecord, recordCount)` (12 B).
struct IndexEntry {
    atlas_index: i32,
    start: i32,
    count: i32,
}

// STF §3.3 `GPURadiationSource` (16 B).
struct GpuRadiationSource {
    position_0: f32,
    position_1: f32,
    position_2: f32,
    luminosity: f32,
}

// A 12-byte `float3` record (`ChangeTemperature`'s `seaLvlTmpBuffer`).
struct Float3 {
    value_0: f32,
    value_1: f32,
    value_2: f32,
}

// SI §3.4, STF §3.3 `PerObjectData` (212 B), indexed by atlas index.
struct PerObjectData {
    albedo: f32,
    non_directional_power: f32,
    localized_power: f32,
    volume_power: f32,
    radius: f32,
    mass: f32,
    elevation_range: f32,
    elevation_min: f32,
    rotation_average: f32,
    surface_gravity: f32,
    spin_vector_0: f32,
    spin_vector_1: f32,
    spin_vector_2: f32,
    tidal_tensor_0: f32,
    tidal_tensor_1: f32,
    tidal_tensor_2: f32,
    tidal_tensor_3: f32,
    tidal_tensor_4: f32,
    tidal_tensor_5: f32,
    tidal_tensor_6: f32,
    tidal_tensor_7: f32,
    tidal_tensor_8: f32,
    sea_level_elevation: f32,
    lapse_rate: f32,
    sea_level_temperature_0: f32,
    sea_level_temperature_1: f32,
    geostrophic_wind_speed: f32,
    boiling_point: f32,
    freezing_point: f32,
    surface_heat_capacity: f32,
    specific_heat_capacity: f32,
    emissivity_factor: f32,
    heating_flags: i32,
    material_flags: i32,
    simulation_flags: i32,
    visibility_flags: i32,
    surface_normal_strength_0: f32,
    surface_normal_strength_1: f32,
    surface_normal_strength_2: f32,
    surface_normal_strength_3: f32,
    sea_level_scale: f32,
    cloud_opacity: f32,
    cloud_coverage: f32,
    cloud_a_index: i32,
    cloud_b_index: i32,
    cloud_band_a_rotation: f32,
    cloud_band_b_rotation: f32,
    cloud_pole_a_rotation: f32,
    cloud_pole_b_rotation: f32,
    cloud_a_height_scale: f32,
    cloud_b_height_scale: f32,
    atmosphere_height: f32,
    atmosphere_height_scale: f32,
}

// STF §3.3 `PerObjectTransform` (120 B), indexed by atlas index.
struct PerObjectTransform {
    position_0: f32,
    position_1: f32,
    position_2: f32,
    rotation_0: f32,
    rotation_1: f32,
    rotation_2: f32,
    rotation_3: f32,
    deformation_0: f32,
    deformation_1: f32,
    deformation_2: f32,
    deformation_3: f32,
    deformation_4: f32,
    deformation_5: f32,
    deformation_6: f32,
    deformation_7: f32,
    deformation_8: f32,
    deformation_9: f32,
    deformation_10: f32,
    deformation_11: f32,
    deformation_12: f32,
    deformation_13: f32,
    deformation_14: f32,
    deformation_15: f32,
    prev_position_0: f32,
    prev_position_1: f32,
    prev_position_2: f32,
    prev_rotation_0: f32,
    prev_rotation_1: f32,
    prev_rotation_2: f32,
    prev_rotation_3: f32,
}

// SI §3.4 `GPUMaterialTransfer` (144 B): Unity's two `float4x4` as their 16 floats in memory order (slot k at index k).
struct GpuMaterialTransfer {
    position_0: f32,
    position_1: f32,
    atlas_index: f32,
    radius: f32,
    mat_radius: array<f32, 16>,
    mat_value: array<f32, 16>,
}

// SI §3.4 `GPUVolumeChange` (24 B).
struct GpuVolumeChange {
    mode: f32,
    index_0: f32,
    index_1: f32,
    value_0: f32,
    value_1: f32,
    value_2: f32,
}

// STF §3.3 `GPURamPressure` (40 B).
struct GpuRamPressure {
    direction_0: f32,
    direction_1: f32,
    direction_2: f32,
    motion_0: f32,
    motion_1: f32,
    motion_2: f32,
    atlas_index: f32,
    temperature_change: f32,
    distance_to_atmosphere: f32,
    radius: f32,
}

// STF §3.3 the `materialData` element (88 B, mat §3.1 `MaterialParams`), in se_core `material_params_gpu_bytes`'s order.
struct MaterialParams {
    liquid_density: f32,
    solid_density: f32,
    heat_of_fusion: f32,
    heat_of_vaporization: f32,
    specific_gas_constant: f32,
    reference_temp: f32,
    reference_pressure: f32,
    normal_melting_point: f32,
    normal_boiling_point: f32,
    melting_point_pressure: f32,
    triple_point_temp: f32,
    triple_point_pressure: f32,
    critical_point_temp: f32,
    critical_point_pressure: f32,
    reference_high_pressure_point: f32,
    reference_high_pressure_melting_temperature: f32,
    reference_density_liquid: f32,
    snow_gas_threshold: f32,
    heat_capacity: f32,
    molecular_weight: f32,
    layer_depth: f32,
    eos_type: i32,
}

// STF §3.3 `materialIndices`: per atlas index a `float4x4` of material indices, slot k at memory index k.
struct MaterialIndices {
    value: array<f32, 16>,
}

// US's `MaterialColors` record (60 B), render data the core does not describe (it sends none): read by
// `ComputePhaseColors` at the byte offsets its `.asm` uses (liquid colour @16, gas colour @0, solid colour @32, the
// liquid's alpha source @48, the gas's alpha @56).
struct MaterialColors {
    gas_0: f32,
    gas_1: f32,
    gas_2: f32,
    pad0: f32,
    liquid_0: f32,
    liquid_1: f32,
    liquid_2: f32,
    pad1: f32,
    solid_0: f32,
    solid_1: f32,
    solid_2: f32,
    solid_3: f32,
    liquid_alpha: f32,
    pad2: f32,
    gas_alpha: f32,
}
