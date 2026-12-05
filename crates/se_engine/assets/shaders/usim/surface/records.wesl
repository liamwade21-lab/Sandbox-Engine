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
