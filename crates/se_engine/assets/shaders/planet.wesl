// Planet terrain patch: textured with SpaceEngine cube-map tiles, lit through
// the body's precomputed atmosphere when it has one.

import bevy_pbr::render::mesh_functions::{get_world_from_local, mesh_position_local_to_world, mesh_normal_local_to_world};
import bevy_pbr::render::view_transformations::position_world_to_clip;
import bevy_pbr::render::mesh_view_bindings::{globals, view};
import super::atmosphere_common::{AtmParams, ATM_AMBIENT_SCALE, atm_sky_radiance, atm_surface_light, atm_received, atm_apply_aerial};
import super::eclipse::{EclipseLight, eclipse_light};
import super::terrain_gradients::noise_tex;
import super::ocean_common::{OceanFrame, light_flux, port_hit, CAP_LAYER, wave_mode, visible_return, surface_return};
import super::ocean_sampling::{SeaWindow, sample_sea_filtered, sample_band, sample_shore};
import super::lava::{lava_swell, lava_lake, lava_eruption, lava_globule};
import super::snow::{snow_surface, settled_snow, FRESH_SNOW};
import super::pits::{PITS, PitTable, pit_one};
import super::usim::blackbody::{knee_glow};
import super::cloud_cover::{weather_cover, weather_shaped, climb_dist};
import super::gas_giant::{GiantParams, gas_giant_albedo, gg_fbm, gg_hash, gg_hash1, gg_isf, gg_noise, gg_rotate};
// The light record, the clouds' shadow, the terminator and the haze, shared with the objects on the
// ground (scatter_draw.wesl). PatchLight: the node's lighting (terrain.rs), one record per node in the
// material's light page, at `planet.slot`.
import super::ground_light::{PatchLight, CloudShadow, cloud_shadow_at, horizon_shadow_at, city_night, ground_haze, ship_beam_at, ship_beam_texels, beam_texel, ship_shade_at};
// The biome weights and their noises, shared with the objects placed on the ground (the scatter's cull
// pass). The wrappers below (`terra_noise`, `se_terra_snow`, `se_terra_weights`, `biome_weights`, ...)
// pass them this material's values.
import super::vegetation::{lin_to_srgb255, veg_classes, map_noise, map_forest, canopy_shade};
import super::settlement::{settlements, st_fields, st_points};
import super::city::{city_pos, city_ground, village_ground, CityGround, ct_dome_mask};
import super::surface_class::{TerraMix, hash31, vnoise, fbm3, ter_oct, ter_fbm, ter_fbm3d, terra_noise_at, terra_climate_noise_at, snow_vary_at, se_terra_snow_at, se_terra_climate_at, plants_ptf_at, se_terra_weights_at, designed_noise_at, biome_weights_at};
// Throw's dent in the ground and what still stands on it, shared with the scatter's `drawn_vertex` (the one place).
import super::usim::surface::dent::{dent_coord, dent_state, dent_displacement, dent_look, dent_bilinear, dent_alive};

// The fixed part of the material. The components marked "slot" are read from `lit`.
struct Planet {
    planet: vec4<f32>,
    rect_color: vec4<f32>,
    rect_lights: vec4<f32>,
    rect_water: vec4<f32>,
    rect_clouds: vec4<f32>,
    // rgb fallback albedo; w (slot) ambient.
    base_color: vec4<f32>,
    // x (slot) glow brightness, y water specular, z cloud opacity, w water roughness.
    params: vec4<f32>,
    // rgb SE's WaterSurfColor (linear), w 1 when the body has water.
    ocean_sea: vec4<f32>,
    liquid: vec4<f32>,
    // SE's WaterFogColor: the water's absorption, rgb and opacity, per km.
    water_fog: vec4<f32>,
    // x: (slot) atmosphere enabled, y: sun irradiance scale for the tables (SE hdrPlanetSurfaceBright),
    // z: the scattered light (haze, the sky seen in water) relative to y: Bright x hdrAtmoScatterBright / y
    atm_flags: vec4<f32>,
    proc_pal0: vec4<f32>,
    proc_pal1: vec4<f32>,
    proc_pal2: vec4<f32>,
    proc_pal3: vec4<f32>,
    // x: surface kind id, y: relief (m), z: temperature (K), w: has life
    proc_params: vec4<f32>,
    // x: radius (m), y: seed fraction, z: procedural colour enabled, w: SE's volatiles class
    proc_params2: vec4<f32>,
    atm: AtmParams,
    // Own rings: x inner, y outer radius (planet radii), z opacity, w 0 none / 0.5 untextured / 1 textured.
    ring: vec4<f32>,
    // xyz: ring plane normal (render orientation).
    ring_normal: vec4<f32>,
    // xy: node corner on its cube face (m, wrapped), z: node edge (m); for soil textures.
    // w (slot): split distance in node edges, for the geomorph (0: none).
    soil_tile: vec4<f32>,
    // xyz: the node's +u axis (body frame), for the waves; w: 1 on the water surface material.
    water: vec4<f32>,
    // rgb: SE's ModulateColor x ModulateBright on the colour map; w: Hapke (0 Lambert .. 1 Hapke BRDF).
    modulate: vec4<f32>,
    // SE's HapkeParams: SpotBright, 1 / SpotWidth, SpotBrightCB, 1 / SpotWidthCB.
    hapke: vec4<f32>,
    // SE's thermal emission: x base temperature (kK), y lava level, z subsolar sun heating
    // (kK^4), w 1 for giants.
    thermal: vec4<f32>,
    // x star surface radiance per its irradiance here (1 / (pi (R*/d)^2)), y star temperature (K),
    // z ThermalEmissionShift (kK), w (slot) self-emission scale (EnableSelfEmission x SelfEmissionBright).
    thermal2: vec4<f32>,
    // SE's GlowColor: rgb the glow map's tint, w the mode (1 Night, 0 Permanent).
    glow: vec4<f32>,
    // Original lava material source and local gravity.
    lava: vec4<f32>,
    // SE's ice glint: x SpecBrightIce, y RoughnessIce, z 1 when the colour map's alpha is the ice mask;
    // w (slot) SE's WaterSurfColor.a, the water display (ShowWater) level.
    ice: vec4<f32>,
    // A generated planet's civilization (settlement.wesl): x level (0 none), y culture seed, z its
    // lights' brightness, w its liking for the coast; its lights' colour; its towns' colour by day.
    civ: vec4<f32>,
    civ_light: vec4<f32>,
    civ_urban: vec4<f32>,
    // The city layout's frame (city.wesl): the node corner's 4,096 m tile of face metres and the cube
    // face; the true metres per face metre along u and v, the culture's grid turn.
    city_tile: vec4<i32>,
    city_frame: vec4<f32>,
    // x the ground's lowest point (m above the radius), y its height range (m)
    city_land: vec4<f32>,
    // Throw's draw maps (terrain.rs `PlanetUniform::surface`): x 1 while a collision's are bound (2 on a giant: its
    // heat only), y, z their size (texels); 0 on every other body, which never reads them.
    surface: vec4<f32>,
    // The turn from the body frame to the surface tile's, as rows.
    surface_turn: array<vec4<f32>, 3>,
    // The node's record in `lit`.
    slot: u32,
};

// Biome texturing of the body (see surface_tex.rs). Slots: 0 bottom, 1 shelf, 2 beach,
// 3 lowland, 4 upland, 5 rock, 6 snow, 7 ice, 8 lava, 9 steppe, 10 grass, 11 forest.
struct Biomes {
    // rgb tint (linear)
    color: array<vec4<f32>, 12>,
    // x array layer (-1 none), y period (m), z strength, w share of the texture's own colour
    large: array<vec4<f32>, 12>,
    small: array<vec4<f32>, 12>,
    // soils: x detail layer (-1 none), y period (m), z modulation layer, w period (m)
    soil: array<vec4<f32>, 32>,
    // per soil: the modulation layer's share in x colour, y normals, z roughness, w height
    soil_mod: array<vec4<f32>, 32>,
    // per soil: x BiasRough, y ScaleRough, z and w the detail and Modul layers' rotation flags
    soil_bias: array<vec4<f32>, 32>,
    // per soil: xyz its Color in HSV (SE's rgb2hsl of the stored colour), w its Slope
    soil_color: array<vec4<f32>, 32>,
    // per soil: x ScaleHeight, y BiasHeight, z the displacement (m) of a unit of height (0: none)
    soil_height: array<vec4<f32>, 32>,
    // x biomes on, y soils on, z vegetation on, w number of soils
    flags: vec4<f32>,
    // SE climate parameters (surface_tex::climate_uniform); climate[4].w 0 when unused.
    climate: array<vec4<f32>, 12>,
    // xyz SE's ColorVary (linear), w 1 to apply it
    color_vary: vec4<f32>,
    // SE's gas giant clouds: the preset's CloudsPalette (gamma encoded) and parameters, see
    // `surface_tex::BiomeUniform::giant` (giant[1].y 1 when on).
    giant_palette: array<vec4<f32>, 8>,
    giant: array<vec4<f32>, 5>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> patches: array<Planet, 16>;
@group(constants::MATERIAL_BIND_GROUP) @binding(15) var<uniform> patch_slot: u32;
@group(constants::MATERIAL_BIND_GROUP) @binding(37) var<uniform> biomes: Biomes;
@group(constants::MATERIAL_BIND_GROUP) @binding(38) var<storage, read> sea_frame: OceanFrame;
@group(constants::MATERIAL_BIND_GROUP) @binding(39) var ocean_grid: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(40) var ocean_scene: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(41) var ocean_facets: texture_3d<f32>;
@if(OCEAN_RANGE) @group(constants::MATERIAL_BIND_GROUP) @binding(42) var<storage, read> sea_nearby: u32;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var color_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var color_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var lights_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var lights_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var water_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var water_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var clouds_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var clouds_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(9) var inscatter_tex: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(10) var atm_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(11) var transmittance_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(12) var irradiance_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(13) var ring_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(14) var ring_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(16) var sample_tex: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(17) var sample_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(18) var soil_tex: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(19) var soil_smp: sampler;
// The node's normals (body frame, 0..1 encoded), finer than its mesh.
@group(constants::MATERIAL_BIND_GROUP) @binding(20) var normal_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(21) var normal_smp: sampler;
// The soils' normal (BC5 xy) and roughness / height / occlusion maps, layers as in soil_tex.
@group(constants::MATERIAL_BIND_GROUP) @binding(22) var soil_norm_tex: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(23) var soil_rhao_tex: texture_2d_array<f32>;
// The sample layers' relief: normal xy (rg, x along u), roughness (b), height (a).
@group(constants::MATERIAL_BIND_GROUP) @binding(24) var sample_relief_tex: texture_2d_array<f32>;
// SE's 64^3 Noise3DSampler (textureLoad, repeating), as the height generator reads it.
// Binding 25 is shared by airless noise and terra gradients (terrain_gradients.wesl).
// The light page holding this node's PatchLight (at `planet.slot`).
@group(constants::MATERIAL_BIND_GROUP) @binding(26) var<storage, read> lit: array<PatchLight>;

// The volumetric clouds' shadow on the ground of the body they draw (volumetric_clouds.rs
// `CloudShadow`): their cover map (a cube, a channel per layer, each in its layer's frame) and the
// layers.
@group(constants::MATERIAL_BIND_GROUP) @binding(27) var cloud_cover: texture_cube<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(28) var cloud_cover_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(29) var<storage, read> cloud_sh: CloudShadow;
@group(constants::MATERIAL_BIND_GROUP) @binding(30) var cloud_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(31) var cloud_map_smp: sampler;
// The body's weather (volumetric_clouds weather_sim.wesl `sim_out`): R the cover multiplier / 2, G
// the cover offset x 0.5 + 0.5.
@group(constants::MATERIAL_BIND_GROUP) @binding(32) var cloud_weather: texture_cube<f32>;
// The weather's own cloud's pattern (volumetric_clouds.wesl `weather_pattern`), with the cover's sampler.
@group(constants::MATERIAL_BIND_GROUP) @binding(33) var cloud_pattern: texture_cube<f32>;
// A ship's shadow maps (the outside set's moments, volumetric_clouds.rs `SHIP_SHADE_IMAGE`), read through
// `cloud_map_smp` (ground_light.wesl `ship_shade_at` only gathers) and only while `cloud_sh.shade.live.x` is 1.
@group(constants::MATERIAL_BIND_GROUP) @binding(34) var ship_moments: texture_2d<f32>;
// Throw's draw maps (throw/surface/draw.rs), read only while `planet.surface.x` is set: x the displacement from the
// tile's start (m, up), yzw the glow (US's colour at SE's brightness, times `GLOW_STORE` in the star's surface
// radiance), the last row the poles' means (x 0 south, 1 north); and the look: layer 0 the
// liquid's transmittance and wet mask, 1 the liquid's light and the weight, 2 ice and snow's colour and cover.
@group(constants::MATERIAL_BIND_GROUP) @binding(35) var surf_state: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(36) var surf_look: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(43) var<storage, read> pit_table: PitTable;

// The light left by the volumetric clouds over the body-frame direction `bdir` at `height` m: near
// the camera their shadow map (traced through the clouds themselves), farther out each layer's cover
// where the star's ray crosses the layer's cloud mass, as the map's mean.
fn cloud_shadow(bdir: vec3<f32>, height: f32) -> f32 {
    let planet = &patches[patch_slot];
    return cloud_shadow_at(cloud_sh, cloud_cover, cloud_cover_smp, cloud_map, cloud_map_smp, cloud_weather, cloud_pattern, planet.planet.w, planet.proc_params2.xy, bdir, height);
}

// A ship's headlights' profile at texel coordinate `x` (ground_light.wesl `ship_beam_texels`), read through this binding: the
// two texels the ship's linear sampler blends; 0 where the lamp gives nothing (`beam_texel_x`'s -1).
fn beam_profile(x: f32) -> f32 {
    // (-1: the lamp gives nothing here, nothing is read.)
    if x < 0.0 {
        return 0.0;
    }
    let a = beam_texel(x, 0u);
    let c = beam_texel(x, 1u);
    return mix(cloud_sh.beam.profile[a.x][a.y], cloud_sh.beam.profile[c.x][c.y], fract(x));
}

const PI: f32 = 3.14159265359;

// ---- Throw: what a collision did to this ground (architecture-throw.md B9; throw/surface/draw.rs) ----

// The draw maps' texel coordinates of a body-frame direction (the tile mapping: usim/surface/dent.wesl).
fn surf_coord(b: vec3<f32>) -> vec2<f32> {
    let planet = &patches[patch_slot];
    let t = planet.surface_turn;
    return dent_coord(t[0].xyz, t[1].xyz, t[2].xyz, planet.surface.yz, b);
}

// Matched to Biomes::standard_ground. The material key changes together
// with the patch's draw maps, so impacts and resets switch both stages.
fn special_surface() -> bool {
    @if(STANDARD_GROUND) {
        return false;
    }
    @if(!STANDARD_GROUND) {
        return true;
    }
}

// A vertex's dent (m along the radial up) at its node-local place `local`: 0 on every body without a collision's
// maps, on a giant and on the sea surface.
fn surf_vertex_dent(local: vec3<f32>) -> f32 {
    let planet = &patches[patch_slot];
    if !special_surface() || planet.surface.x < 0.5 || planet.surface.x > 1.5 || planet.water.w > 0.5 {
        return 0.0;
    }
    return dent_displacement(surf_state, planet.surface.yz, surf_coord(normalize(local - planet.planet.xyz))).x;
}

// US's look over the ground at a pixel (rendering-surface.md §5.5-§5.12, worked out per texel by the draw maps'
// pass): `n` tilted by the dent's slope; the weight (0: the pixel is SE's own, nothing else is read), the wet mask,
// the liquid's transmittance and light, ice and snow as one cover, the glow, what still stands (x the
// vegetation's share, y a settlement's) and how much of SE's sea is drawn (all 1 where the weight is 0).
struct SurfGround {
    n: vec3<f32>,
    weight: f32,
    wet: f32,
    e1: vec3<f32>,
    m: vec3<f32>,
    cover: vec4<f32>,
    glow: vec3<f32>,
    alive: vec2<f32>,
    sea: f32,
    melt: f32,
}

fn surf_ground(in: VertexOut, n: vec3<f32>) -> SurfGround {
    let planet = &patches[patch_slot];
    var o: SurfGround;
    o.n = n;
    o.weight = 0.0;
    o.alive = vec2<f32>(1.0);
    o.sea = 1.0;
    if !special_surface() || planet.surface.x < 0.5 {
        return o;
    }
    let bdir = normalize(in.body_dir);
    let c = surf_coord(bdir);
    // The normal takes the dent's true slope (the vertices really moved), not on the sea surface or a giant.
    if planet.surface.x < 1.5 && planet.water.w < 0.5 {
        let d = dent_displacement(surf_state, planet.surface.yz, c);
        if d.y != 0.0 || d.z != 0.0 {
            let t = planet.surface_turn;
            let p = vec3<f32>(dot(t[0].xyz, bdir), dot(t[1].xyz, bdir), dot(t[2].xyz, bdir));
            let lat = asin(clamp(p.y, -1.0, 1.0));
            let lon = atan2(-p.x, p.z);
            let east = vec3<f32>(-cos(lon), 0.0, -sin(lon));
            let north = vec3<f32>(sin(lat) * sin(lon), cos(lat), -sin(lat) * cos(lon));
            let r = planet.planet.w;
            let per_x = r * max(cos(lat), 1e-3) * 2.0 * PI / planet.surface.y;
            let per_y = r * PI / planet.surface.z;
            let s = east * (d.y / per_x) + north * (d.z / per_y);
            let sb = t[0].xyz * s.x + t[1].xyz * s.y + t[2].xyz * s.z;
            let g = in.axis_x * sb.x + in.axis_y * sb.y + in.axis_z * sb.z;
            o.n = normalize(n - (g - n * dot(g, n)));
        }
    }
    let i = vec2<i32>(floor(c));
    let k = dent_bilinear(c);
    let sz = planet.surface.yz;
    let l1 = array<vec4<f32>, 4>(dent_look(surf_look, sz, i.x, i.y, 1), dent_look(surf_look, sz, i.x + 1, i.y, 1), dent_look(surf_look, sz, i.x, i.y + 1, 1), dent_look(surf_look, sz, i.x + 1, i.y + 1, 1));
    o.weight = dot(vec4<f32>(l1[0].a, l1[1].a, l1[2].a, l1[3].a), k);
    if o.weight <= 0.0 {
        o.weight = 0.0;
        return o;
    }
    let l0 = dent_look(surf_look, sz, i.x, i.y, 0) * k.x + dent_look(surf_look, sz, i.x + 1, i.y, 0) * k.y + dent_look(surf_look, sz, i.x, i.y + 1, 0) * k.z + dent_look(surf_look, sz, i.x + 1, i.y + 1, 0) * k.w;
    let l2 = dent_look(surf_look, sz, i.x, i.y, 2) * k.x + dent_look(surf_look, sz, i.x + 1, i.y, 2) * k.y + dent_look(surf_look, sz, i.x, i.y + 1, 2) * k.z + dent_look(surf_look, sz, i.x + 1, i.y + 1, 2) * k.w;
    let st = dent_state(surf_state, sz, i.x, i.y) * k.x + dent_state(surf_state, sz, i.x + 1, i.y) * k.y + dent_state(surf_state, sz, i.x, i.y + 1) * k.z + dent_state(surf_state, sz, i.x + 1, i.y + 1) * k.w;
    o.e1 = l0.rgb;
    o.wet = l0.a;
    o.m = l1[0].rgb * k.x + l1[1].rgb * k.y + l1[2].rgb * k.z + l1[3].rgb * k.w;
    o.cover = l2;
    o.glow = st.yzw;
    // (Below 1 only where a texel's weight is above 0: the draw maps' pass fades from 1 by the weight.)
    let alive = dent_alive(surf_look, sz, c);
    o.alive = alive.xy;
    o.sea = alive.z;
    o.melt = select(0.0, alive.w, planet.surface.x == 1.0);
    return o;
}

struct Vertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) height: f32,
    @location(4) body_dir: vec3<f32>,
    // Offset to the parent node's surface (xyz, m) and its height difference (w).
    @location(5) morph: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    // Snow uses the displaced mesh normal. w is its local coverage.
    @location(1) world_normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
    // Direction from planet centre (world), for smooth terminator lighting.
    @location(3) up: vec4<f32>, // w is boot compression
    @location(4) height: f32,
    // xyz planet centre (render space), w planet radius (render units).
    @location(5) @interpolate(flat) centre: vec4<f32>,
    @location(6) body_dir: vec3<f32>,
    // Camera height above sea level (m), negative under water.
    @location(7) @interpolate(flat) cam_alt: f32,
    // The node's +u axis (world), for the waves.
    @location(8) @interpolate(flat) tangent_u: vec3<f32>,
    // The node frame's axes in world space (unit), for the normal map.
    @location(9) @interpolate(flat) axis_x: vec3<f32>,
    @location(10) @interpolate(flat) axis_y: vec3<f32>,
    @location(11) @interpolate(flat) axis_z: vec3<f32>,
    // The node frame's scale along those axes (render units per node unit): the body's ellipsoid.
    @location(12) @interpolate(flat) axis_len: vec3<f32>,
    // The airless worlds' kilometre-scale colour noises (`selena_noise`), on nodes fine enough to
    // carry them at their vertices (terrain.rs `vertex_noise`).
    @if(SELENA_AT_VERTICES) @location(13) selena: vec3<f32>,
    // The same for SE's terra worlds (terrain.rs `vertex_noise`): xyz `terra_noise`, w with
    // `TERRA_CLIMATE_AT_VERTICES` `terra_climate_noise`. A world has one generator, so never both.
    @if(TERRA_AT_VERTICES) @location(13) terra: vec4<f32>,
    // With `TERRA_PARTIAL` (coarser nodes): `terra` holds the first `vertex_octaves` of each of
    // `terra_noise`'s sums, and this their shared warp (`terra_noise`'s `avd`).
    @if(TERRA_PARTIAL) @location(14) terra_avd: vec3<f32>,
    // How many octaves of each sum the vertices took (the same at all of a node's vertices; passed
    // on so the pixels never disagree with them by an octave at a rounding edge).
    @if(TERRA_PARTIAL) @location(15) @interpolate(flat) terra_k: vec3<f32>,
};

// Camera height above the sphere of radius planet.w (m). Exact to centimetres: worked out from
// the camera in node-local metres (small near the camera) rather than from planet-scale floats.
// The node centre lies on that sphere. The node's axes are the body's, scaled per axis by its
// ellipsoid (MeterScale), so the inverse divides each axis by its own squared scale.
fn camera_local(world_from_local: mat4x4<f32>) -> vec3<f32> {
    let m = mat3x3<f32>(world_from_local[0].xyz, world_from_local[1].xyz, world_from_local[2].xyz);
    let s2 = vec3<f32>(dot(m[0], m[0]), dot(m[1], m[1]), dot(m[2], m[2]));
    return (transpose(m) * -world_from_local[3].xyz) / s2;
}

fn radial_height(x: vec3<f32>) -> f32 {
    let planet = &patches[patch_slot];
    let r = planet.planet.w;
    let a = dot(normalize(-planet.planet.xyz), x);
    let b2 = max(dot(x, x) - a * a, 0.0);
    return (2.0 * r * a + a * a + b2) / (sqrt((r + a) * (r + a) + b2) + r);
}

fn camera_altitude(world_from_local: mat4x4<f32>) -> f32 {
    return radial_height(camera_local(world_from_local));
}

// Original tg_terra_glow / tg_selena_glow colour field. Use exactly the same
// seed, normalized relief and LavaLevel as the unanimated terrain. Evaluate
// this once per shaded point for both its radiance and its animation mask.
fn rocky_temperature(dir: vec3<f32>, h: f32) -> f32 {
    let planet = &patches[patch_slot];
    let lava = planet.thermal.y;
    let t0 = planet.thermal.x;
    let cover = clamp(2.0 * (lava * 0.4 + 0.4 - 0.8 * h), 0.0, 1.0);
    if lava <= 0.01 || cover <= 0.0 { return 0.0; }
    let s = planet.proc_params2.y;
    let p = dir * 600.0 + vec3<f32>(s * 113.0, s * 71.0, s * 29.0);
    let dist = 10.0 * (fbm3(p * 0.2, 5) * 2.0 - 1.0);
    let glob = 0.95 - abs(fbm3((p + dist) * 0.01, 3) * 2.0 - 1.0) * 0.08;
    let vary = abs(fbm3(p + dist, 8) * 2.0 - 1.0);
    return t0 * (glob + vary * 0.08) * cover * clamp((lava - 0.01) * 25.0, 0.0, 1.0);
}

// The rocky glow uses T^4. Compare its strength to a fixed 1500 K
// reference so equally hot patches animate alike on different bodies.
// Keep the original temperature field and fade its faint edges.
fn rocky_power(t: f32) -> f32 {
    let relative = clamp(t / 1.50, 0.0, 1.0);
    let square = relative * relative;
    return square * square;
}

fn lava_brightness() -> f32 {
    let planet = &patches[patch_slot];
    // Bodies without a catalog glow map have no GlowBright. Use the same
    // self-emission control for liquid, bubble skins and airborne fragments.
    return select(1.5 * lit[planet.slot].levels.z, lit[planet.slot].levels.y,
        planet.lava.x == 1.0 && planet.rect_lights.w > 0.5);
}

fn lava_at_vertex(uv: vec2<f32>, dir: vec3<f32>, height: f32) -> f32 {
    let planet = &patches[patch_slot];
    var heat = 0.0;
    if planet.lava.x == 1.0 && planet.rect_lights.w > 0.5 {
        heat = textureSampleLevel(lights_tex, lights_smp, tile_uv(planet.rect_lights, uv), 0.0).r;
    } else if planet.lava.x == 2.0 && lit[planet.slot].heat.x <= 0.0 {
        let h = clamp(height / max(planet.proc_params.y, 1.0), 0.0, 1.0);
        let t = rocky_temperature(dir, h);
        // Only displace a hot interior. Solar illumination on its own
        // cannot open a vent or move a cold patch of rock.
        heat = smoothstep(0.45, 0.80, t) * rocky_power(t);
    }
    if planet.surface.x == 1.0 {
        heat = max(heat, dent_alive(surf_look, planet.surface.yz, surf_coord(dir)).w);
    }
    return heat;
}

// Each nearby vent mesh inherits its terrain patch's transform, depth and
// material. The negative UV distinguishes its vertices from normal ground.
fn lava_vertex(v: Vertex, world_from_local: mat4x4<f32>) -> VertexOut {
    let planet = &patches[patch_slot];
    var o: VertexOut;
    o.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let radial = normalize(v.position - planet.planet.xyz);
    let origin = v.position + radial * surf_vertex_dent(v.position);
    let distance = length(origin - camera_local(world_from_local));
    if distance >= v.height * 8.0 || lava_at_vertex(v.body_dir.xy, radial, radial_height(v.position)) < v.body_dir.z {
        return o;
    }
    let blob = lava_eruption(v.normal, -2.0 - v.uv.x, v.uv.y, v.height, v.morph, cloud_sh.map_e1.w, distance, planet.lava.y);
    let east = normalize(cross(select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(radial.y) > 0.95), radial));
    let axes = mat3x3<f32>(east, radial, cross(east, radial));
    let local = origin + axes * blob.xyz;
    let world = mesh_position_local_to_world(world_from_local, vec4<f32>(local, 1.0));
    o.clip = select(vec4<f32>(2.0, 2.0, 2.0, 1.0), position_world_to_clip(world.xyz), blob.w > 0.0);
    o.world_pos = world.xyz;
    o.world_normal = vec4<f32>(mesh_normal_local_to_world(axes * v.normal, v.instance_index), 0.0);
    o.uv = v.uv;
    o.height = blob.w;
    o.body_dir = v.normal;
    return o;
}

// Near water can use a denser reference grid, independent of the
// terrain underneath. The water material's palette contains the four
// node-local corners. Its lights slot holds the original f32 bed in RGBA8.
// Follow the exact diagonal used by terrain::sample_grid and collisions.
fn bed_corner(ij: vec2<i32>) -> f32 {
    return bitcast<f32>(pack4x8unorm(textureLoad(lights_tex, ij, 0)));
}

fn bed_height(uv: vec2<f32>) -> f32 {
    let xy = clamp(uv * 32.0, vec2<f32>(0.0), vec2<f32>(32.0));
    let low = min(vec2<i32>(xy), vec2<i32>(31));
    let t = xy - vec2<f32>(low);
    let upper = t.x + t.y > 1.0;
    let a = bed_corner(low + select(vec2<i32>(0), vec2<i32>(1), upper));
    let b = bed_corner(low + vec2<i32>(1,0));
    let c = bed_corner(low + vec2<i32>(0,1));
    let f = select(t, vec2<f32>(1.0) - t.yx, upper);
    return a + dot(vec2<f32>(b, c) - a, f);
}

fn sheet(uv: vec2<f32>) -> vec3<f32> {
    let planet = &patches[patch_slot];
    let a = mix(planet.proc_pal0.xyz, planet.proc_pal1.xyz, uv.x);
    let b = mix(planet.proc_pal2.xyz, planet.proc_pal3.xyz, uv.x);
    return mix(a, b, uv.y);
}

fn refine(input: Vertex, transform: mat4x4<f32>) -> Vertex {
    var v = input;
    let planet = &patches[patch_slot];
    let distance = length(sheet(input.uv) - camera_local(transform));
    let projected = distance * planet.proc_pal1.w * max(1.0, distance / 38.0);
    let pitch = max(planet.proc_pal0.w, projected) / max(0.001, sea_frame.potential[1].w);
    var n = -input.body_dir.z;
    let edge = planet.soil_tile.z;
    let margin = clamp(input.uv, vec2<f32>(0.0), vec2<f32>(1.0));
    var uv = margin;
    // Before a coarser grid replaces this patch, intermediate vertices
    // have slid onto its lattice. Shared edges use the same camera range.
    for (var i = 0; i < 3; i += 1) {
        let cell = edge / n;
        if n <= 32.0 || pitch <= cell { break; }
        n *= 0.5;
        let parent = floor(margin * n) / n;
        uv = mix(uv, parent, smoothstep(cell, 2.0 * cell, pitch));
    }
    let border = input.uv - margin;
    uv += border;
    var q = sheet(uv);
    let unit = normalize(q - planet.planet.xyz);
    // Project onto the sphere using the difference of squares. A
    // subtraction of two radii in f32 would lose the entire ripple.
    let r = planet.planet.w;
    let lift = (2.0 * dot(q, planet.planet.xyz) - dot(q, q)) / (2.0 * r);
    let drop = select(0.0, 0.0001 * edge / 32.0, any(border != vec2<f32>(0.0)));
    q += unit * (lift - drop);
    v.position = q;
    v.normal = unit;
    v.uv = uv;
    v.height = bed_height(uv);
    v.body_dir = unit;
    return v;
}

@vertex
fn vertex(input: Vertex) -> VertexOut {
    let planet = &patches[patch_slot];
    let world_from_local = get_world_from_local(input.instance_index);
    var v = input;
    @if(SEA_SURFACE) {
        if input.body_dir.z < -1.5 { v = refine(input, world_from_local); }
    }
    @if(!SEA_SURFACE) {
        if v.uv.x < -1.0 {
            // A vent can briefly share a patch still waiting for its impact maps.
            if special_surface() {
                return lava_vertex(v, world_from_local);
            }
            var hidden: VertexOut;
            hidden.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
            return hidden;
        }
    }
    // Node-local position is authoritative on a snow tile. Only those
    // tiles reuse the direction attribute (terrain/snow.rs vertex_data).
    var dir = v.body_dir;
    var powder = vec2<f32>(0.0);
    if v.body_dir.z > 1.5 {
        powder = v.body_dir.xy;
        dir = normalize(v.position - planet.planet.xyz);
    }
    // The same low frequencies feed vertex displacement and surface colour.
    // These variants guarantee their full octaves fit the vertex spacing.
    @if(SELENA_AT_VERTICES) {
        g_selena = selena_noise(normalize(dir), 0.0);
    }
    @if(TERRA_AT_VERTICES) {
        @if(!TERRA_PARTIAL) {
            g_terra = vec4<f32>(terra_noise(normalize(dir), 0.0), 0.0);
        }
        @if(TERRA_CLIMATE_AT_VERTICES) {
            // Preserve the value for interpolation into adjoining shallow pixels.
            g_terra.w = terra_climate_noise(normalize(dir), 0.0, 0.0);
        }
    }
    // Geomorph: on the parent's shape where the node has just split from it (twice the split
    // distance), its own from 1.4 times the split distance in.
    var morph = 1.0;
    let split_m = planet.soil_tile.z * lit[planet.slot].flags.y;
    if split_m > 0.0 {
        let offset = v.position - camera_local(world_from_local);
        var d = length(offset);
        // Match water_grid::Focus in the quadtree. A magnified coast
        // would otherwise stay on its parent's coarser bed forever.
        let focal = abs(view.clip_from_view[1][1]);
        if planet.ocean_sea.w > 0.5 && focal > 2.41421356 {
            let gain = smoothstep(16000.0, 80000.0, camera_altitude(world_from_local));
            let forward = -vec3<f32>(view.view_from_world[0].z, view.view_from_world[1].z, view.view_from_world[2].z);
            let m = mat3x3<f32>(world_from_local[0].xyz, world_from_local[1].xyz, world_from_local[2].xyz);
            let s2 = vec3<f32>(dot(m[0], m[0]), dot(m[1], m[1]), dot(m[2], m[2]));
            let axis = normalize((transpose(m) * forward) / s2);
            let amount = gain * (1.0 - max(0.0002, 2.41421356 / focal));
            d = length(offset - axis * (amount * max(dot(axis, offset), 0.0)));
        }
        morph = clamp((2.0 * split_m - d) / (0.6 * split_m), 0.0, 1.0);
    }
    var local = v.position + v.morph.xyz * (1.0 - morph);
    var height = v.height + v.morph.w * (1.0 - morph);
    @if(!SEA_SURFACE) {
        var liquid = 0.0;
        if special_surface() && (planet.lava.x > 0.5 || planet.surface.x == 1.0) && planet.soil_tile.z < 2000.0 {
            let heat = lava_at_vertex(v.uv, normalize(dir), height);
            liquid = smoothstep(0.045, 0.116, heat);
            if liquid > 0.0 {
                let xy = planet.soil_tile.xy + v.uv * planet.soil_tile.z;
                let spacing = (2.0 - morph) * planet.soil_tile.z / 32.0;
                let lift = liquid * lava_swell(xy, cloud_sh.map_e1.w, spacing);
                local += normalize(local - planet.planet.xyz) * lift;
                height += lift;
            }
        }
        // SE's detail displacement ("3D stones", planet.glsl DET + DISP): within the soils' 2 km the
        // ground rises and falls by the soils' height maps. Not on the water surface.
        if biomes.flags.y > 0.5 && liquid < 1.0 {
            let scale = length(world_from_local[0].xyz);
            let w0 = (world_from_local * vec4<f32>(local, 1.0)).xyz;
            var fade = clamp(2.0 - length(w0) / max(scale, 1e-30) / 1000.0, 0.0, 1.0);
            fade *= 1.0 - smoothstep(0.0, 0.8, powder.x);
            // The Viltrumite mod's hero: his feet and his shadow's plane go by the ground's heights, which don't hold the stones, so they
            // hold still round his soles' place on the ground and along his shadow from there (the normal maps keep them), as much as
            // `hero.w` says. With the mod off, nothing.
            if cloud_sh.hero.w > 0.0 {
                let along = cloud_sh.hero_end.xyz - cloud_sh.hero.xyz;
                let p = w0 / max(scale, 1e-30) - cloud_sh.hero.xyz;
                let d = length(p - along * clamp(dot(p, along) / max(dot(along, along), 1e-6), 0.0, 1.0));
                fade *= mix(1.0, smoothstep(1.5, 8.0, d), cloud_sh.hero.w);
            }
            if fade > 0.0 {
                let up_l = normalize(local - planet.planet.xyz);
                let slope = 1.0 - clamp(dot(normalize(v.normal), up_l), 0.0, 1.0);
                let l = normalize(lit[planet.slot].sun_dir.xyz);
                g_sun_body = normalize(vec3<f32>(
                    dot(normalize(world_from_local[0].xyz), l),
                    dot(normalize(world_from_local[1].xyz), l),
                    dot(normalize(world_from_local[2].xyz), l)) + vec3<f32>(1e-12));
                let spacing = planet.soil_tile.z / 32.0;
                let ground = soil_ground_v(v.uv, normalize(dir), height, slope, spacing);
                let xy = planet.soil_tile.xy + v.uv * planet.soil_tile.z;
                // Read at the vertex spacing, the parent's where the node is still on its shape.
                var d = soil_disp_v(xy, spacing, 1.0 - morph, ground, slope) * fade * (1.0 - liquid);
                if local_sea() && dot(sea_frame.coast_map.zw, sea_frame.coast_map.zw) > 1e-10 {
                    // Bedload smooths loose material on a beach. Do not let
                    // large soil displacement raise a sand patch above the
                    // flow that carries the swimmer. Keep outcrops and banks.
                    let p = water_xy(local - camera_local(world_from_local));
                    let shore = shoreline(p);
                    let sand = (1.0 - smoothstep(0.014, 0.078, slope)) * shore.w;
                    let bed = abs(height - sea_frame.east.w);
                    let bank_weight = 1.0 - smoothstep(0.94, 1.65, bed);
                    let pebbles = d * (0.013 / (0.013 + abs(d)));
                    d = mix(d, pebbles, sand * bank_weight);
                }
                local += up_l * d;
                height += d;
            }
        }
    }
    @if(SEA_SURFACE) {
        if local_sea() {
            let w = water_crest(v, local, world_from_local);
            local += normalize(dir) * w.x;
            powder = vec2<f32>(w.x, w.w);
        }
    }
    // Pits punched in the ground (terrain/pits.rs): the same shape he walks on.
    @if(!SEA_SURFACE) {
        let pits = min(u32(pit_table.head.x), PITS);
        if pits > 0u && planet.water.w < 0.5 {
            let q = (world_from_local * vec4<f32>(local, 1.0)).xyz / max(length(world_from_local[0].xyz), 1e-30);
            var down = 0.0;
            var high = 0.0;
            for (var k = 0u; k < pits; k++) {
                let d = pit_one(q, pit_table.pits[k].at, pit_table.pits[k].up);
                down = min(down, d);
                high = max(high, d);
            }
            let d = select(high, down, down < 0.0);
            local += normalize(local - planet.planet.xyz) * d;
            height += d;
        }
    }
    // A collision's dent belongs to the bed. The sea has its own displacement.
    @if(!SEA_SURFACE) {
        let dent = surf_vertex_dent(local);
        if dent != 0.0 {
            local += normalize(local - planet.planet.xyz) * dent;
            height += dent;
        }
    }
    let world = mesh_position_local_to_world(world_from_local, vec4<f32>(local, 1.0));
    var o: VertexOut;
    o.clip = position_world_to_clip(world.xyz);
    o.world_pos = world.xyz;
    o.world_normal = vec4<f32>(mesh_normal_local_to_world(v.normal, v.instance_index), powder.x);
    o.uv = v.uv;
    let centre = (world_from_local * vec4<f32>(planet.planet.xyz, 1.0)).xyz;
    o.up = vec4<f32>(normalize(world.xyz - centre), powder.y);
    o.height = height;
    o.axis_x = normalize(world_from_local[0].xyz);
    o.axis_y = normalize(world_from_local[1].xyz);
    o.axis_z = normalize(world_from_local[2].xyz);
    o.axis_len = vec3<f32>(length(world_from_local[0].xyz), length(world_from_local[1].xyz), length(world_from_local[2].xyz));
    o.centre = vec4<f32>(centre, planet.planet.w * length(world_from_local[0].xyz));
    o.body_dir = dir;
    // All octaves: on these nodes every pixel keeps them.
    @if(SELENA_AT_VERTICES) {
        o.selena = g_selena;
    }
    @if(TERRA_AT_VERTICES) {
        @if(!TERRA_PARTIAL) {
            o.terra = g_terra;
        }
        @if(TERRA_PARTIAL) {
            let tp = terra_noise_coarse(normalize(dir));
            o.terra = vec4<f32>(tp.sums, 0.0);
            o.terra_avd = tp.avd;
            o.terra_k = tp.k;
        }
    }
    o.cam_alt = camera_altitude(world_from_local);
    if planet.ocean_sea.w > 0.5 && local_sea() { o.cam_alt = sea_frame.key.w; }
    // Throw: a camera under the sea's level in a place a collision dried (the tile's liquid: SE's sea is not drawn there)
    // is not under the sea (none of SE's underwater fog in a dry crater).
    if special_surface() && o.cam_alt < 0.0 && planet.surface.x > 0.5 {
        let cam_dir = normalize(camera_local(world_from_local) - planet.planet.xyz);
        if dent_alive(surf_look, planet.surface.yz, surf_coord(cam_dir)).z < 0.5 {
            o.cam_alt = 0.0;
        }
    }
    o.tangent_u = normalize((world_from_local * vec4<f32>(planet.water.xyz, 0.0)).xyz);
    return o;
}

// ---------------------------------------------------------------------------
// Procedural surface colour (bodies without texture maps). `hash31`, `vnoise` and `fbm3` are in
// surface_class.wesl.

// fBm whose octaves fade out as their feature size (m) approaches the pixel
// footprint (m), preventing sub-pixel noise from aliasing into speckle.
fn fbm3_aa(p: vec3<f32>, octaves: i32, feature_m: f32, footprint_m: f32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var q = p;
    var size = feature_m;
    for (var o = 0; o < octaves; o = o + 1) {
        let w = 1.0 - smoothstep(0.25, 1.0, footprint_m / size);
        if w <= 0.0 {
            break;
        }
        sum += amp * w * vnoise(q);
        q = q * 2.03 + vec3<f32>(1.7, 9.2, 3.1);
        amp *= 0.5;
        size *= 0.5;
    }
    return sum;
}

fn proc_albedo(dir: vec3<f32>, height: f32, slope: f32, footprint_m: f32) -> vec3<f32> {
    let planet = &patches[patch_slot];
    let kind = planet.proc_params.x;
    let relief = max(planet.proc_params.y, 1.0);
    let temp = planet.proc_params.z;
    let radius = planet.proc_params2.x;
    let seed = vec3<f32>(planet.proc_params2.y * 917.0, planet.proc_params2.y * 331.0, planet.proc_params2.y * 613.0);
    let p0 = planet.proc_pal0.rgb;
    let p1 = planet.proc_pal1.rgb;
    let p2 = planet.proc_pal2.rgb;
    let p3 = planet.proc_pal3.rgb;
    if kind > 5.5 && kind < 7.5 {
        // Giants: latitude bands distorted by turbulence.
        let lat = dir.y;
        let turb = fbm3_aa(dir * 3.0 + seed, 6, radius / 3.0, footprint_m);
        let fine = fbm3_aa(dir * 18.0 + seed, 4, radius / 18.0, footprint_m);
        var freq = 21.0;
        if kind > 6.5 {
            freq = 7.0;
        }
        let band = sin((lat + turb * 0.06) * freq + seed.x);
        let band2 = sin((lat + turb * 0.04 + fine * 0.01) * freq * 2.3 + seed.y);
        var c = mix(p0, p2, band * 0.5 + 0.5);
        c = mix(c, p1, (band2 * 0.5 + 0.5) * 0.45);
        c = mix(c, p3, smoothstep(0.7, 0.97, abs(lat)));
        return c * (0.92 + 0.16 * fine);
    }
    let h = height / relief;
    let n_mid = fbm3_aa(dir * (radius / 40000.0) + seed, 5, 40000.0, footprint_m);
    let n_fine = fbm3_aa(dir * (radius / 1500.0) + seed, 6, 1500.0, footprint_m);
    var c = mix(p0, p1, smoothstep(-0.05, 0.35, h + n_mid * 0.2));
    c = mix(c, p2, smoothstep(0.35, 0.8, h + n_mid * 0.1));
    // Bare rock on steep slopes.
    c = mix(c, p2 * 0.8, smoothstep(0.2, 0.55, slope));
    // Nonwater frost comes from settled_snow at the solvent freezing point.
    if temp < 300.0 && (u32(biomes.climate[11].x) & 128u) == 0u {
        let cold = clamp((300.0 - temp) / 120.0, 0.0, 1.0);
        let polar = smoothstep(0.9 - 0.5 * cold, 0.97 - 0.4 * cold, abs(dir.y) + n_mid * 0.06);
        let peaks = smoothstep(0.7, 0.95, h + n_fine * 0.05) * (0.3 + 0.7 * cold);
        c = mix(c, p3, clamp(max(polar, peaks) * (1.0 - smoothstep(0.35, 0.6, slope) * 0.6), 0.0, 1.0));
    }
    return c * (0.85 + 0.3 * (n_fine * 0.5 + 0.5));
}

// SE's thermal emission (planet.glsl THERM). Giants glow over their decks.
// RGB is the original radiance. W identifies the rocky lava term only.
// Neither sunlight, a hot gas deck nor a bulk simulation temperature places lava.
// Add stellar heating with T = (heat n.l + T^4)^(1/4).
// SE samples its Planck texture; here the radiance ratio to the star's surface at 610/550/465 nm,
// times the star's surface radiance as the port's irradiance scale implies (white balanced to the
// star, as the port's light is).
fn thermal_emission(dir: vec3<f32>, height: f32, nl: f32, e_sun: vec3<f32>) -> vec4<f32> {
    let planet = &patches[patch_slot];
    let t0 = planet.thermal.x;
    let h = clamp(height / max(planet.proc_params.y, 1.0), 0.0, 1.0);
    // A body whose surface temperature a simulation gives (a thrown planet, terrain.rs PatchLight `heat`): its temperature
    // now, cooler with height as SE's own hot worlds (the giants' branch), capped by the one knee Throw's hot things use.
    let heat = lit[planet.slot].heat;
    var t = 0.0;
    var native = 0.0;
    if heat.x > 0.0 {
        t = (1.0 - 0.2 * h) * heat.x / 1000.0;
    } else if planet.thermal.w > 0.5 {
        t = (1.0 - 0.2 * h) * t0;
    } else if planet.thermal.y > 0.01 {
        t = rocky_temperature(dir, h);
        native = rocky_power(t);
    }
    let t4 = planet.thermal.z * max(nl, 0.0) + t * t * t * t;
    let tk = (sqrt(sqrt(t4)) + planet.thermal2.z) * 1000.0;
    // Below 450 K nothing visible glows.
    if tk < 450.0 {
        return vec4<f32>(0.0);
    }
    let ts = planet.thermal2.y;
    let c = vec3<f32>(23587.0, 26160.0, 30942.0);
    let ratio = exp(c * (1.0 / ts - 1.0 / tk)) * (1.0 - exp(-c / ts)) / (1.0 - exp(-c / tk));
    if heat.x > 0.0 {
        return vec4<f32>(luma(e_sun) * planet.thermal2.x * knee_glow(ratio, tk, ts, vec4<f32>(heat.yzw, 0.0)), 0.0);
    }
    return vec4<f32>(luma(e_sun) * planet.thermal2.x * ratio, native);
}

// ---------------------------------------------------------------------------
// Biome and soil detail textures.

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// SE's anti-tiling (`DetailTextureNoTiled`, TILING_FIX_MODE 4, tg_common.glh:611-649 and
// tg_detail_maps.glsl): a smooth noise, one random value a repeat, picks one of 8 zones, each the
// texture shifted and turned and, from zone 4, flipped; neighbouring zones blend. Zone axes:
// uv' = S R(a) uv, S swapping x and y when `flip`.
fn zone_xf(v: vec2<f32>, a: f32, flip: bool) -> vec2<f32> {
    let s = sin(a);
    let c = cos(a);
    let r = vec2<f32>(c * v.x - s * v.y, s * v.x + c * v.y);
    return select(r, r.yx, flip);
}

// A gradient or a normal's tilt in zone axes, back in the texture's own (the transpose).
fn zone_back(g: vec2<f32>, a: f32, flip: bool) -> vec2<f32> {
    let f = select(g, g.yx, flip);
    let s = sin(a);
    let c = cos(a);
    return vec2<f32>(c * f.x + s * f.y, -s * f.x + c * f.y);
}

// The biome sample layers' zones: shifted up to half a repeat, turned by the zone's number in radians.
fn zone_uv(uv: vec2<f32>, z: f32) -> vec2<f32> {
    return zone_xf(uv + sin(vec2<f32>(3.0, 7.0) * z) * 0.5, z, z >= 4.0);
}

fn zone_sample(layer: i32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, z: f32) -> vec4<f32> {
    return textureSampleGrad(sample_tex, sample_smp, zone_uv(uv, z), layer, zone_xf(dx, z, z >= 4.0), zone_xf(dy, z, z >= 4.0));
}

fn zone_relief(layer: i32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, z: f32) -> vec3<f32> {
    let r = textureSampleGrad(sample_relief_tex, sample_smp, zone_uv(uv, z), layer, zone_xf(dx, z, z >= 4.0), zone_xf(dy, z, z >= 4.0));
    return vec3<f32>(zone_back(relief_grad(r.xy), z, z >= 4.0), r.z);
}

// One biome sample layer in zone `z`, triplanar in body space (planes of weight 0 are not read).
fn triplanar(layer: i32, p: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, w: vec3<f32>, z: f32) -> vec3<f32> {
    var c = vec3<f32>(0.0);
    if w.x > 0.0 {
        c += zone_sample(layer, p.yz, dx.yz, dy.yz, z).rgb * w.x;
    }
    if w.y > 0.0 {
        c += zone_sample(layer, p.zx, dx.zx, dy.zx, z).rgb * w.y;
    }
    if w.z > 0.0 {
        c += zone_sample(layer, p.xy, dx.xy, dy.xy, z).rgb * w.z;
    }
    return c;
}

// Height gradient (per texture unit) of an encoded relief normal.
fn relief_grad(xy: vec2<f32>) -> vec2<f32> {
    let n = xy * 2.0 - 1.0;
    return -n / sqrt(max(1.0 - dot(n, n), 0.04));
}

// A layer's relief in zone `z`, triplanar: the height gradient in body axes (per texture unit,
// which is per metre per metre of the layer's own scale) and the roughness.
fn triplanar_relief(layer: i32, p: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, w: vec3<f32>, z: f32) -> vec4<f32> {
    var o = vec4<f32>(0.0);
    if w.x > 0.0 {
        let a = zone_relief(layer, p.yz, dx.yz, dy.yz, z);
        o += vec4<f32>(0.0, a.x, a.y, a.z) * w.x;
    }
    if w.y > 0.0 {
        let b = zone_relief(layer, p.zx, dx.zx, dy.zx, z);
        o += vec4<f32>(b.y, 0.0, b.x, b.z) * w.y;
    }
    if w.z > 0.0 {
        let c = zone_relief(layer, p.xy, dx.xy, dy.xy, z);
        o += vec4<f32>(c.x, c.y, 0.0, c.z) * w.z;
    }
    return o;
}

// Pixel footprint in body metres, set at the start of `fragment` (derivatives need uniform control flow).
var<private> g_footprint_m: f32 = 1.0;
@if(!SEA_SURFACE) var<private> g_shore_alpha: f32;

// A sample layer at a point: colour factor around 1, relief gradient (body axes, m per m),
// roughness and the layer's strength.
struct SampleLook {
    col: vec3<f32>,
    grad: vec3<f32>,
    rough: f32,
    k: f32,
};

// A sample layer's texture coordinates at a point and their screen derivatives. Kept apart from
// the sampling so a caller can take the derivatives in uniform control flow and sample in a branch.
struct LayerPos {
    p: vec3<f32>,
    dx: vec3<f32>,
    dy: vec3<f32>,
};

fn layer_pos(l: vec4<f32>, pos_m: vec3<f32>) -> LayerPos {
    // A slow warp bends the texture grid so its repeats do not line up into a visible pattern.
    let p0 = pos_m / l.y;
    var o: LayerPos;
    o.p = p0 + vec3<f32>(vnoise(p0 * 0.07 + vec3<f32>(3.1)), vnoise(p0 * 0.07 + vec3<f32>(7.7)), vnoise(p0 * 0.07 + vec3<f32>(1.3))) * 1.2;
    o.dx = dpdx(o.p);
    o.dy = dpdy(o.p);
    return o;
}

// As a factor around 1: the texture divided by its mean (the 1x1 mip), so far away (where the
// mips average it) it fades to 1 and never shifts the albedo. `lp` is `layer_pos(l, ..)`.
fn sample_layer(l: vec4<f32>, lp: LayerPos, w: vec3<f32>) -> SampleLook {
    let layer = i32(max(l.x, 0.0));
    let p = lp.p;
    let dx = lp.dx;
    let dy = lp.dy;
    // A layer whose repeat covers only a few dozen pixels would show as a grid (SE's surfaces are
    // smooth from orbit): its contrast fades in as the repeat grows on screen.
    let on_screen = smoothstep(48.0, 384.0, l.y / max(g_footprint_m, 1.0e-3));
    let k = select(0.0, l.z, l.x >= 0.0) * on_screen;
    // Seen closer than its texels (up to 512 a period), a layer shows its bilinear blobs: its relief
    // fades out from 2 to 8 screen pixels a texel and its colour to half (SE's ground is plain
    // between the soils' metres and the samples' scale, a few hundred metres up).
    let close = 1.0 - smoothstep(2.0, 8.0, l.y / f32(textureDimensions(sample_tex).x) / max(g_footprint_m, 1.0e-4));
    var o: SampleLook;
    o.col = vec3<f32>(1.0);
    o.grad = vec3<f32>(0.0);
    o.rough = 1.0;
    o.k = k;
    // Nothing to read where the layer has faded out (its roughness counts by `k`).
    if k <= 0.0 {
        return o;
    }
    // Planes under 2% go (the rest renormalised, so nothing jumps): most points read one or two.
    let w2 = max(w - vec3<f32>(0.02), vec3<f32>(0.0));
    let tw = w2 / max(w2.x + w2.y + w2.z, 1e-6);
    let kz = 8.0 * clamp(vnoise(p) * 0.5 + 0.5, 0.0, 0.9999);
    let za = floor(kz);
    let fr = kz - za;
    // One zone where the blend has not begun or is done: its colour term moves it by 0.1 at most
    // for any but very different texels.
    var ca = vec3<f32>(0.0);
    var cb = vec3<f32>(0.0);
    if fr < 0.9 {
        ca = triplanar(layer, p, dx, dy, tw, za);
    }
    if fr >= 0.1 {
        cb = triplanar(layer, p, dx, dy, tw, za + 1.0);
    }
    var m = select(0.0, 1.0, fr >= 0.9);
    if fr >= 0.1 && fr < 0.9 {
        m = smoothstep(0.2, 0.8, fr - 0.1 * dot(ca - cb, vec3<f32>(1.0)));
    }
    let t = mix(ca, cb, m);
    let mean = textureSampleLevel(sample_tex, sample_smp, vec2<f32>(0.5), layer, 20.0).rgb;
    let n = t / max(mean, vec3<f32>(0.02));
    let f = mix(vec3<f32>(luma(n)), n, l.w);
    o.col = mix(vec3<f32>(1.0), f, k * mix(0.5, 1.0, close));
    // Up close the relief has faded and the soils' roughness takes over (where there are soils).
    if close > 0.0 || biomes.flags.y < 0.5 {
        var ra = vec4<f32>(0.0);
        var rb = vec4<f32>(0.0);
        if m < 1.0 {
            ra = triplanar_relief(layer, p, dx, dy, tw, za);
        }
        if m > 0.0 {
            rb = triplanar_relief(layer, p, dx, dy, tw, za + 1.0);
        }
        o.grad = mix(ra.xyz, rb.xyz, m) * k * close;
        o.rough = mix(ra.w, rb.w, m);
    }
    return o;
}

// Generic snow and ice slots would mask the dry rock under the local
// condensate. Let settled_snow add the frost in its stable temperature band.
fn frost_substrate(w: ptr<function, array<f32, 12>>) {
    if (u32(biomes.climate[11].x) & 128u) != 0u {
        (*w)[5] += (*w)[6] + (*w)[7];
        (*w)[6] = 0.0;
        (*w)[7] = 0.0;
    }
}

// Relative weights of the 12 biome slots (designed worlds): surface_class.wesl `biome_weights_at`
// with this material's values. SE's terrain noises (`ter_oct`, `ter_fbm`, `ter_fbm3d`, `ter_rmf`) are
// there too.
fn biome_weights(h: f32, slope: f32, lat: f32, n: f32, moist: f32) -> array<f32, 12> {
    let planet = &patches[patch_slot];
    return biome_weights_at(h, slope, lat, n, moist, planet.proc_params, planet.ocean_sea.w > 0.5, biomes.flags.z > 0.5);
}

// ---------------------------------------------------------------------------
// SE's airless colour noises (tg_common.glh), on SE's noise texture and hash Perlin as the height
// generator (tg_height.wesl) reads them, so the colour's craters, cracks and freckles fall on its.

fn se_noise_texel(c: vec3<f32>) -> vec4<f32> {
    let w = c - 64.0 * floor(c / 64.0);
    return textureLoad(noise_tex, vec3<i32>(w), 0);
}

// Cell3Noise2Color: the two nearest feature distances over the 3x3x3 cells, and the nearest one's
// random colour.
fn se_cell3_noise2_color(p: vec3<f32>, color: ptr<function, vec4<f32>>) -> vec2<f32> {
    let cell = floor(p);
    let offs = p - cell;
    var d1 = 1.0e38;
    var d2 = 1.0e38;
    var best = vec4<f32>(1.0);
    for (var z = -1; z < 2; z++) {
        for (var y = -1; y < 2; y++) {
            for (var x = -1; x < 2; x++) {
                let d = vec3<f32>(f32(x), f32(y), f32(z));
                let rnd = se_noise_texel(cell + d);
                let pos = rnd.xyz + d - offs;
                let dist = dot(pos, pos);
                if dist < d1 {
                    d2 = d1;
                    d1 = dist;
                    best = rnd;
                } else {
                    d2 = min(d2, dist);
                }
            }
        }
    }
    *color = best;
    return sqrt(vec2<f32>(d1, d2));
}

// Cell2Noise2: the same over the 2x2x2 cells around the nearest corner.
fn se_cell2_noise2(p: vec3<f32>) -> vec2<f32> {
    let cell = floor(p);
    let offs = p - cell - vec3<f32>(0.5);
    var d1 = 1.0e38;
    var d2 = 1.0e38;
    for (var z = -1; z < 1; z++) {
        for (var y = -1; y < 1; y++) {
            for (var x = -1; x < 1; x++) {
                let d = vec3<f32>(f32(x), f32(y), f32(z));
                let pos = se_noise_texel(cell + d).xyz + d - offs;
                let dist = dot(pos, pos);
                if dist < d1 {
                    d2 = d1;
                    d1 = dist;
                } else {
                    d2 = min(d2, dist);
                }
            }
        }
    }
    return sqrt(vec2<f32>(d1, d2));
}

// SE's NoiseDeriv (hash Perlin surflets): xyz the derivatives, w the noise.
fn se_noise_deriv(p: vec3<f32>) -> vec4<f32> {
    let Pi = floor(p);
    let Pf = p - Pi;
    let Pf1 = Pf - 1.0;
    let h = gg_hash(Pi);
    let C = vec4<f32>(0.49999);
    var gx0 = h[0] - C;
    var gy0 = h[1] - C;
    var gz0 = h[2] - C;
    let n0 = inverseSqrt(gx0 * gx0 + gy0 * gy0 + gz0 * gz0);
    gx0 *= n0;
    gy0 *= n0;
    gz0 *= n0;
    var gx1 = h[3] - C;
    var gy1 = h[4] - C;
    var gz1 = h[5] - C;
    let n1 = inverseSqrt(gx1 * gx1 + gy1 * gy1 + gz1 * gz1);
    gx1 *= n1;
    gy1 *= n1;
    gz1 *= n1;
    let px = vec2<f32>(Pf.x, Pf1.x).xyxy;
    let py = vec2<f32>(Pf.y, Pf1.y).xxyy;
    let r0 = px * gx0 + py * gy0 + Pf.zzzz * gz0;
    let r1 = px * gx1 + py * gy1 + Pf1.zzzz * gz1;
    let sq = Pf * Pf;
    let sq1 = Pf1 * Pf1;
    let lsq = vec2<f32>(sq.x, sq1.x).xyxy + vec2<f32>(sq.y, sq1.y).xxyy;
    let m0 = max(1.0 - (lsq + sq.zzzz), vec4<f32>(0.0));
    let m20 = m0 * m0;
    let m30 = m0 * m20;
    let m1 = max(1.0 - (lsq + sq1.zzzz), vec4<f32>(0.0));
    let m21 = m1 * m1;
    let m31 = m1 * m21;
    let t0 = -6.0 * m20 * r0;
    let t1 = -6.0 * m21 * r1;
    let d0 = vec3<f32>(dot(t0, px) + dot(m30, gx0), dot(t0, py) + dot(m30, gy0), dot(t0, Pf.zzzz) + dot(m30, gz0));
    let d1 = vec3<f32>(dot(t1, px) + dot(m31, gx1), dot(t1, py) + dot(m31, gy1), dot(t1, Pf1.zzzz) + dot(m31, gz1));
    return vec4<f32>(d0 + d1, dot(m30, r0) + dot(m31, r1)) * 2.3703703703703703;
}

// SE's JordanTurbulence as tg_selena_color calls it for the freckles: gains 0.8 / 0.5, warps
// 0.6 / 0.35, damps 1.0 / 0.8, damp scale 1, lacunarity 2.
fn se_jordan(point: vec3<f32>, octaves: f32) -> f32 {
    // One noise call per pass (the first octave's weights folded in): half the code of SE's form.
    var summ = 0.0;
    var warp = vec3<f32>(0.0);
    var damp = vec3<f32>(0.0);
    var gain_warp = 0.6;
    var gain_damp = 1.0;
    var amp = 0.8;
    var freq = 1.0;
    var damped = 1.0;
    for (var i = 0; f32(i) < max(octaves, 1.0); i++) {
        let nd = se_noise_deriv(point * freq + warp);
        let nd2 = nd * nd.w;
        summ += damped * nd2.w;
        warp += gain_warp * nd2.xyz;
        damp += gain_damp * nd2.xyz;
        gain_warp = 0.35;
        gain_damp = 0.8;
        if i > 0 {
            amp *= 0.5;
        }
        damped = select(amp * (1.0 - 1.0 / (1.0 + dot(damp, damp))), amp * 0.5, i == 0);
        freq *= 2.0;
    }
    return summ;
}

// SE's DistFbm: Fbm of noise displaced by its own NoiseVec3 x `dist`.
fn se_dist_fbm(point: vec3<f32>, dist: f32, octaves: f32) -> f32 {
    var pt = point;
    var sum = 0.0;
    var ampl = 1.0;
    let lac = 2.218281828459;
    let gain = pow(lac, -0.5);
    for (var i = 0; f32(i) < octaves; i++) {
        let q = pt + 0.5;
        let w = vec3<f32>(gg_noise(q), gg_noise(q + vec3<f32>(3.33, 5.71, 1.96)), gg_noise(q + vec3<f32>(7.77, 2.65, 4.37)));
        sum += gg_noise(pt + w * dist) * ampl;
        ampl *= gain;
        pt *= lac;
    }
    return sum;
}

// SE's RayedCraterColorFunc (radRim 0.03, radOuter 0.8): the ejecta at `r` crater radii from the
// centre, `fi` the bearing (turns), `rnd` the crater's seed. `k` 0..1: how far the rays are resolved
// (thinner than a pixel they fade to their mean).
fn se_rayed_color_func(r: f32, fi: f32, rnd: f32, k: f32) -> f32 {
    let t = saturate((0.8 - r) / (0.8 - 0.03));
    let d4 = mix(0.08, pow(gg_noise(vec3<f32>(70.3 * fi, rnd, rnd)) * 0.5 + 0.5, 4.0), k);
    let fade = pow(t, 6.0) * 0.5 + smoothstep(0.03 * 1.1, 0.03 * 0.9, r) * 0.3;
    return fade * pow(saturate(1.0 - smoothstep(d4, d4 + 0.5, r)), 3.5);
}

// SE's RayedCraterColorNoise: the young craters' bright rays and ejecta, over the same spherical
// Fibonacci cells (and per-octave rotations) as the generator's RayedCraterNoise. Octaves whose
// craters are below about a pixel (`fp`) are left out.
fn se_rayed_crater_color(point_in: vec3<f32>, freq: f32, sqrt_density: f32, octaves: f32, fp: f32) -> f32 {
    let rnd = biomes.climate[6].xyz;
    let lac = 2.218281828459;
    var point = point_in;
    let binormal = normalize(vec3<f32>(-point.z, 0.0, point.x));
    let rot = normalize(rnd);
    let shape_dist = 1.0 + 2.5 * 0.03 * ter_fbm(point * 419.54, ter_oct(3.0, 419.54, lac, fp), lac);
    let color_dist = 1.0 - 0.3 * ter_fbm(point * 315.16, ter_oct(3.0, 315.16, lac, fp), lac);
    var color = 0.0;
    var rad_factor = shape_dist / max(sqrt_density, 1e-3);
    var fib = 2.0 * freq;
    for (var i = 0; f32(i) < octaves; i++) {
        // The cells' spacing on the unit sphere, sqrt(4 pi / n), against the pixel.
        if sqrt(4.0 * PI / fib) < 2.0 * fp {
            break;
        }
        var centre = vec3<f32>(0.0);
        let cell = gg_isf(point, fib, &centre);
        let rad = gg_hash1(cell.x * 743.1) * 0.9 + 0.1;
        let fi = acos(clamp(dot(binormal, normalize(centre - point + vec3<f32>(1e-12))), -1.0, 1.0)) / (2.0 * PI);
        // A ray is 1/70 turn wide at its crater's radius, rad / rad_factor.
        let ray_w = 2.0 * PI * rad / rad_factor / 70.3;
        color += se_rayed_color_func(cell.y * rad_factor / rad, fi, 48.3 * dot(centre, rnd), saturate(ray_w / (2.0 * fp) - 0.5));
        if octaves > 1.0 {
            point = gg_rotate(2.0 * PI * gg_hash1(f32(i)), rot, point);
            fib *= 1.8;
            rad_factor *= sqrt(1.8);
        }
    }
    return min(color, 1.0) * color_dist;
}

// SE's CrackHeightFunc in its colour use (height 1): a dark-rimmed line where `r` < 1.
fn se_crack_func(last: f32, lastlast: f32, r: f32, p_in: vec3<f32>, noise_ok: bool) -> f32 {
    var p = p_in;
    p.x += 0.05 * r;
    let inner = smoothstep(0.0, 0.5, r);
    let outer = smoothstep(0.5, 1.0, r);
    let n = select(0.0, gg_noise(p * 625.7), noise_ok);
    let cracks = 0.4 * n * (1.0 - inner) + inner * (1.0 - outer);
    return mix(cracks, mix(last, lastlast, r), outer);
}

// SE's CrackColorNoise: the ice cracks' lines (the colour factor) and `mask`, 0 on them, which keeps
// the freckles off. SE's lines are 1/250 of a cell wide; thinner than a pixel they widen to it and
// fade by the share of it they cover.
fn se_crack_color(point_in: vec3<f32>, fp: f32, mask: ptr<function, f32>) -> f32 {
    let rnd = biomes.climate[6].xyz;
    let lac = 2.218281828459;
    var scale = biomes.climate[9].w;
    var point = (point_in + rnd) * scale;
    var new_land = 0.0;
    var last = 0.0;
    var lastlast = 0.0;
    *mask = 1.0;
    for (var i = 0; f32(i) < biomes.climate[10].x; i++) {
        let w = max(1.0 / 250.0, fp * scale);
        let cover = (1.0 / 250.0) / w;
        let cell = se_cell2_noise2(point + 0.02 * ter_fbm3d(1.8 * point, ter_oct(6.0, 1.8 * scale, lac, fp)));
        let r = smoothstep(0.0, 1.0, abs(cell.y - cell.x) / w);
        lastlast = last;
        last = new_land;
        new_land = mix(last, se_crack_func(lastlast, last, r, point, 625.7 * scale * fp < 0.5), cover);
        point = point * 1.2 + rnd;
        scale *= 1.2;
        *mask *= mix(1.0, smoothstep(0.6, 1.0, r), cover);
    }
    return pow(saturate(1.0 - new_land), 2.0);
}

// The direction to the star in the body frame (set by `lit_ground`): the substellar point that SE's
// colour shaders put on +x for tidally locked worlds.
var<private> g_sun_body: vec3<f32> = vec3<f32>(1.0, 0.0, 0.0);

// The pixel's `VertexOut::selena` and `terra` (set by `fragment`).
@if(SELENA_AT_VERTICES) var<private> g_selena: vec3<f32>;
@if(TERRA_AT_VERTICES) var<private> g_terra: vec4<f32>;
@if(TERRA_PARTIAL) var<private> g_terra_avd: vec3<f32>;
@if(TERRA_PARTIAL) var<private> g_terra_k: vec3<f32>;

// `plants_coeff`, `blend_slot` and `TerraMix` (a point's slot weights and colour terms) are in
// surface_class.wesl.

// The airless worlds' colour noises that vary only over kilometres (tg_selena_color.glsl): x the
// latitude's noise, y the albedo variation's Fbm, z the young terrain's Fbm (0 without young terrain).
fn selena_noise(point: vec3<f32>, fp: f32) -> vec3<f32> {
    let rnd = biomes.climate[6].xyz;
    let lac = 2.218281828459;
    let lat_noise = 0.15 * (ter_fbm(point * 0.7 + rnd, ter_oct(6.0, 0.7, lac, fp), lac) - 1.0);
    let avd = ter_fbm3d((point + rnd) * 0.07, ter_oct(3.0, 0.07, lac, fp)) * (1.5 + biomes.climate[8].y);
    let vary = ter_fbm((point + avd) * 0.378, ter_oct(8.0, 0.378, lac, fp), lac);
    var young = 0.0;
    if biomes.climate[7].w > 0.05 {
        let yd = ter_fbm3d((point - rnd) * 0.07, ter_oct(4.0, 0.07, lac, fp)) * 1.1;
        young = ter_fbm(point + yd, ter_oct(8.0, 1.0, lac, fp), lac);
    }
    return vec3<f32>(lat_noise, vary, young);
}

// SE's ColorMapSelena (tg_selena_color.glsl), airless worlds: the base surface by height bands, an
// albedo variation weakened on slopes and, on cratered worlds, outside younger patches, cut by the
// ice cracks' lines (CrackColorNoise) and the Europa-like freckles (JordanTurbulence in the hills
// biome); the leading/trailing hemisphere darkening (drivenDarkening), the young craters' bright rays
// (RayedCraterColorNoise) and the thin polar frost whitened. SE's asteroids (tg_asteroid_color.glsl)
// take the base surface by a noise instead of the height and darken flat ground (x (0.5 + slope)).
// The shield volcanoes' lava, which only steers SE's rock texture choice, is not ported. Cracks,
// freckles, rays and the asteroid look only on `procedural` worlds: a colour map has its own (the
// Moon's Tycho).
fn se_selena_mix(point: vec3<f32>, h: f32, slope: f32, fp: f32, procedural: bool) -> TerraMix {
    if biomes.climate[7].z > 1.5 && procedural {
        let c0 = biomes.climate[0];
        let rnd = biomes.climate[6].xyz;
        let sea = c0.x;
        let lac = 2.218281828459;
        var o: TerraMix;
        o.rock_tint = vec3<f32>(1.0);
        var w: array<f32, 12>;
        let hn = se_dist_fbm(point * 3.7 + rnd, 1.5, ter_oct(5.0, 3.7, lac, fp));
        let ha = (hn - sea) / max(1.0 - sea, 1e-3) * 4.0 + 2.0;
        let a0 = clamp(i32(floor(ha)), 0, 5);
        w[a0] += 1.0 - fract(ha);
        w[clamp(a0 + 1, 0, 5)] += fract(ha);
        o.w = w;
        o.vary = 1.0;
        // SE's slope is 1 - cos^6 of the tilt (GetSurfaceHeightAndSlope), the port's 1 - cos.
        o.dark = 0.5 + 1.0 - pow(1.0 - slope, 6.0);
        o.white = 0.0;
        return o;
    }
    return se_selena_terms(point, h, slope, fp, procedural, selena_noise(point, fp));
}

// `se_selena_mix` past the asteroids, given `selena_noise` (`n`). The nodes that carry it at their
// vertices (`SELENA_AT_VERTICES`) pass the pixel's interpolated values: their cells are so fine
// against its features that the two differ by under a thousandth (below what 8-bit colour shows),
// and their pixels skip its 43 noises, most of the ground's cost on such worlds.
fn se_selena_terms(point: vec3<f32>, h: f32, slope: f32, fp: f32, procedural: bool, n: vec3<f32>) -> TerraMix {
    let c0 = biomes.climate[0];
    let rnd = biomes.climate[6].xyz;
    let sea = c0.x;
    let lac = 2.218281828459;
    var o: TerraMix;
    o.rock_tint = vec3<f32>(1.0);
    o.dark = 1.0;
    var w: array<f32, 12>;
    let lat_noise = n.x;
    var latitude: f32;
    if biomes.climate[6].w <= 0.0 {
        latitude = saturate(abs(point.y) + lat_noise);
    } else {
        latitude = 1.0 - dot(point, g_sun_body) + lat_noise;
    }
    let hb = (h - sea) / max(1.0 - sea, 1e-3) * 4.0 + 2.0;
    let h0 = clamp(i32(floor(hb)), 0, 5);
    let h1 = clamp(h0 + 1, 0, 5);
    let dh = fract(hb);
    w[h0] += 1.0 - dh;
    w[h1] += dh;
    let slope_mod = 1.0 - slope;
    var vary = saturate(1.0 - n.y * slope_mod * slope_mod * 2.0);
    if biomes.climate[7].w > 0.05 {
        var young = 1.0 - n.z;
        young = smoothstep(0.0, 1.0, young * young * young);
        vary = mix(0.0, vary, young);
    }
    var mask = 1.0;
    if biomes.climate[10].x > 0.0 && procedural {
        vary *= se_crack_color(point, fp, &mask);
    }
    // The freckles, in the generator's hills biome (its Cell3Noise2Color domains by mainFreq).
    let c10 = biomes.climate[10];
    let hills_freq = biomes.climate[7].x;
    if c10.z > c10.y && procedural && ter_oct(10.0, hills_freq, 2.0, fp) > 0.0 {
        let p = point * c10.w + rnd;
        var col: vec4<f32>;
        let cell = se_cell3_noise2_color(p * 2.3 + 13.5 * ter_fbm3d(p * 0.06, ter_oct(6.0, 0.06 * c10.w, lac, fp)), &col);
        if col.r > c10.y && col.r < c10.z {
            let scale = saturate(2.0 * (pow(abs(cell.y - cell.x), 0.7) - 0.05));
            vary *= 1.0 - saturate(2.0 * mask * scale * se_jordan(point * hills_freq + rnd, ter_oct(10.0, hills_freq, 2.0, fp)));
        }
    }
    o.vary = vary;
    let dd = biomes.climate[8].x;
    if dd != 0.0 {
        var z = -point.z * sign(dd) + 0.2 * ter_fbm(point * 1.63, ter_oct(3.0, 1.63, lac, fp), lac);
        z = saturate(1.0 - z);
        z *= z;
        o.dark = mix(1.0 - abs(dd), 1.0, z);
    }
    // The rayed craters (the generator's craterRayed density and octaves), then the frost.
    let c9 = biomes.climate[9];
    let sd = biomes.climate[7].w;
    var rays = 0.0;
    if sd * sd * c9.z > 0.05 * 0.05 && procedural {
        rays = se_rayed_crater_color(point, c9.x, sd * sqrt(c9.z), floor(c9.y * c9.z), fp);
    }
    o.white = 1.0 - (1.0 - rays) * (1.0 - 0.8 * saturate((latitude - c0.z + 0.3) * 2.0));
    o.w = w;
    return o;
}

// SE's ColorMapTerra (tg_terra_color.glsl) as slot weights: the climate from the latitude
// (Fbm-distorted; on tidally locked worlds from the substellar point, +x), the tropic band, the
// height temperature gradient, the snow line and ice caps, then the flatland climate distortion
// (ridged multifractals by hillsFreq / hillsMagn, colorDistFreq); the base surface by height bands
// from the beach at sea level to rock at the top (GetBaseSurface); steppe, forest and grass by their
// climate ranges where humid enough (ModifySurfaceByPlants); snow above climate 0.9; layered rock
// on slopes over 0.35. `h` is the height as a fraction of BumpHeight from the bottom (SE's height map
// value). Cracks and the volcano masks are not ported.
// SE's ColorMapTerra in three stages, so the vertex stage can run it (`se_terra_mix_v`): the
// fragment softens its two sharp transitions by their screen derivatives between them.
fn se_terra_mix(point: vec3<f32>, h: f32, slope: f32, fp: f32) -> TerraMix {
    return se_terra_mix_n(point, h, slope, fp, terra_noise(point, fp), terra_climate_noise(point, fp, slope));
}

// `se_terra_mix` given `terra_noise` (`n`) and `terra_climate_noise` (`cv`). The nodes that carry
// them at their vertices (`TERRA_AT_VERTICES`, `TERRA_CLIMATE_AT_VERTICES`) pass the pixel's
// interpolated values: their cells are so fine against those noises' features that the colour
// differs by far less than 8-bit colour shows, and their pixels skip most of the ground's cost.
fn se_terra_mix_n(point: vec3<f32>, h: f32, slope: f32, fp: f32, n: vec3<f32>, cv: f32) -> TerraMix {
    // A neighbour above the snow line needs this lane's actual snow height
    // too. Include both neighbours used by the fine derivatives below.
    let upper = h + 0.53 * slope;
    let s = se_terra_snow(point, h, slope, fp, n.x, upper + fwidthFine(upper));
    let c = se_terra_climate(slope, s, fwidthFine(s.y), cv);
    return se_terra_weights(point, h, slope, fp, c, fwidth(c.x), n);
}

// The vertex stage's: transitions as sharp as SE's.
fn se_terra_mix_v(point: vec3<f32>, h: f32, slope: f32, fp: f32) -> TerraMix {
    var n: vec3<f32>;
    @if(TERRA_AT_VERTICES) {
        @if(!TERRA_PARTIAL) {
            n = g_terra.xyz;
        }
        @if(TERRA_PARTIAL) {
            n = terra_noise(point, fp);
        }
    }
    @if(!TERRA_AT_VERTICES) {
        n = terra_noise(point, fp);
    }
    var cv: f32;
    @if(TERRA_CLIMATE_AT_VERTICES) {
        cv = g_terra.w;
    }
    @if(!TERRA_CLIMATE_AT_VERTICES) {
        cv = terra_climate_noise(point, fp, slope);
    }
    let s = se_terra_snow(point, h, slope, fp, n.x, h + 0.53 * slope);
    let c = se_terra_climate(slope, s, 0.0, cv);
    return se_terra_weights(point, h, slope, fp, c, 0.0, n);
}

// SE's ColorMapTerra noises that vary only over kilometres (surface_class.wesl `terra_noise_at`): x
// the latitude's noise, y the albedo variation, z on worlds with plants the humidity's Fbm (else 0).
fn terra_noise(point: vec3<f32>, fp: f32) -> vec3<f32> {
    return terra_noise_at(point, fp, biomes.climate[6].xyz, biomes.flags.z > 0.5);
}

// The finest frequency on the unit sphere whose features a node's vertices carry for its pixels to
// interpolate: cells (1.5 times their mean on the cube face) at most 1/16 of the feature, as
// terrain.rs `vertex_noise` decides it.
fn vertex_freq() -> f32 {
    let planet = &patches[patch_slot];
    return planet.proc_params2.x / max(16.0 * planet.soil_tile.z / 32.0 * 1.5, 1e-6);
}

// How many of a sum's octaves, from frequency `freq` by `lac`, the node's vertices carry.
fn vertex_octaves(octaves: f32, freq: f32, lac: f32) -> f32 {
    return clamp(floor(log2(vertex_freq() / freq) / log2(lac)) + 1.0, 0.0, octaves);
}

// Octaves `first` and on of `ter_fbm(point, octaves, lac)` (the same points and amplitudes as its loop).
fn ter_fbm_from(point: vec3<f32>, octaves: f32, lac: f32, first: f32) -> f32 {
    var pt = point;
    var sum = 0.0;
    var ampl = 1.0;
    let gain = pow(lac, -0.5);
    for (var i = 0; f32(i) < octaves; i++) {
        if f32(i) >= first {
            sum += gg_noise(pt) * ampl;
        }
        ampl *= gain;
        pt *= lac;
    }
    return sum;
}

struct TerraCoarse {
    // The latitude's, the variation's and the humidity's Fbm over their first `vertex_octaves`.
    sums: vec3<f32>,
    avd: vec3<f32>,
    // Their octave counts.
    k: vec3<f32>,
};

// The vertex stage's share of `terra_noise` on nodes too coarse for all of it (`TERRA_PARTIAL`):
// each sum's octaves fine enough for the vertices, and the warp whole (`vertex_noise` asks it to fit).
fn terra_noise_coarse(point: vec3<f32>) -> TerraCoarse {
    let rnd = biomes.climate[6].xyz;
    let lac = 2.218281828459;
    var o: TerraCoarse;
    o.k = vec3<f32>(vertex_octaves(6.0, 0.7, lac), vertex_octaves(8.0, 1.0, lac), vertex_octaves(8.0, 1.73, lac));
    o.avd = ter_fbm3d((point + rnd) * 0.07, 4.0) * 1.3;
    o.sums.x = ter_fbm(point * 0.7 + rnd, o.k.x, lac);
    o.sums.y = ter_fbm(point + o.avd, o.k.y, lac);
    o.sums.z = 0.0;
    if biomes.flags.z > 0.5 {
        o.sums.z = ter_fbm((point + o.avd) * 1.73, o.k.z, lac);
    }
    return o;
}

// `terra_noise` with the vertices' share (`terra_noise_coarse`, interpolated: `v`, `avd_v`; `k` its
// octave counts) and the
// pixel's own finer octaves. A sum of which the pixel keeps fewer octaves than the vertices carry,
// or whose warp it cuts, is worked out whole here, as `terra_noise` does.
fn terra_noise_split(point: vec3<f32>, fp: f32, v: vec3<f32>, avd_v: vec3<f32>, k: vec3<f32>) -> vec3<f32> {
    let rnd = biomes.climate[6].xyz;
    let lac = 2.218281828459;
    let n_lat = ter_oct(6.0, 0.7, lac, fp);
    let k_lat = k.x;
    var lat: f32;
    if n_lat >= k_lat {
        lat = v.x + ter_fbm_from(point * 0.7 + rnd, n_lat, lac, k_lat);
    } else {
        lat = ter_fbm(point * 0.7 + rnd, n_lat, lac);
    }
    let n_avd = ter_oct(4.0, 0.07, lac, fp);
    let whole_warp = n_avd >= 4.0;
    var avd = avd_v;
    if !whole_warp {
        avd = ter_fbm3d((point + rnd) * 0.07, n_avd) * 1.3;
    }
    let n_av = ter_oct(8.0, 1.0, lac, fp);
    let k_av = k.y;
    var avf: f32;
    if whole_warp && n_av >= k_av {
        avf = v.y + ter_fbm_from(point + avd, n_av, lac, k_av);
    } else {
        avf = ter_fbm(point + avd, n_av, lac);
    }
    var humidity = 0.0;
    if biomes.flags.z > 0.5 {
        let n_h = ter_oct(8.0, 1.73, lac, fp);
        let k_h = k.z;
        if whole_warp && n_h >= k_h {
            humidity = v.z + ter_fbm_from((point + avd) * 1.73, n_h, lac, k_h);
        } else {
            humidity = ter_fbm((point + avd) * 1.73, n_h, lac);
        }
    }
    return vec3<f32>(0.15 * (lat - 1.0), 1.0 - 0.5 * avf, humidity);
}

// SE's flatland climate distortion (surface_class.wesl `terra_climate_noise_at`).
fn terra_climate_noise(point: vec3<f32>, fp: f32, slope: f32) -> f32 {
    // The flatland variation is multiplied by saturate(1 - 3 * slope).
    if 3.0 * slope >= 1.0 {
        return 0.0;
    }
    return terra_climate_noise_at(point, fp, biomes.climate[6].xyz, biomes.climate[7], biomes.climate[5].y);
}

// x the climate (before the snow), y the snow line, z the latitude. `lat_noise`: `terra_noise`'s x.
// gg_noise has unit gradients and a maximum interpolated magnitude of 1.
// At gain 1/sqrt(3.5) the five octaves displace snow by at most 0.52 * slope.
// Below that bound the snow mix is zero regardless of the noise.
fn se_terra_snow(point: vec3<f32>, h: f32, slope: f32, fp: f32, lat_noise: f32, upper: f32) -> vec3<f32> {
    var vary = 0.0;
    if upper >= biomes.climate[0].y {
        vary = snow_vary_at(point, fp, biomes.climate[6].xyz);
    }
    return se_terra_snow_at(point, h, slope, lat_noise, vary, biomes.climate[0], biomes.climate[1], biomes.climate[2], biomes.climate[6].w > 0.0, g_sun_body);
}

// x the climate, y the ice cap. `ws`: the snow line's change over a pixel; `vary`:
// `terra_climate_noise`.
fn se_terra_climate(slope: f32, s: vec3<f32>, ws: f32, vary: f32) -> vec2<f32> {
    return se_terra_climate_at(slope, s, ws, vary, biomes.climate[0], biomes.climate[1]);
}

// The slots' weights. `c`: the climate and ice cap; `cw`: the climate's change over a pixel;
// `n`: `terra_noise`.
fn se_terra_weights(point: vec3<f32>, h: f32, slope: f32, fp: f32, c: vec2<f32>, cw: f32, n: vec3<f32>) -> TerraMix {
    let plants = biomes.flags.z > 0.5;
    var ptf = 0.0;
    if plants {
        ptf = plants_ptf_at(point, fp);
    }
    return se_terra_weights_at(point, h, slope, fp, c, cw, n, ptf, biomes.climate[0], biomes.climate[2], biomes.climate[3], biomes.climate[4], plants, true);
}

// The ground's biome look: colour, relief gradient (body axes, m per m), roughness and how much
// the sample layers show (for the roughness).
struct BiomeLook {
    col: vec3<f32>,
    grad: vec3<f32>,
    rough: f32,
    k: f32,
    // SE's colour variation, darkening and whitening (TerraMix), for the caller (vary < 0: none).
    vary: f32,
    dark: f32,
    white: f32,
    // The forest slot's weight (the scatter's trees stand by it on SE's terra worlds), and how
    // fertile the ground is (steppe, grass, forest: settlements prefer it).
    forest: f32,
    fertile: f32,
    lava: f32,
};

// One biome slot: its large and small sample layers (colours multiplied, reliefs added), times
// its tint if `tinted`. `la`/`lb` are the layers' `layer_pos`.
fn biome_look(k: i32, la: LayerPos, lb: LayerPos, tw: vec3<f32>, tinted: bool) -> BiomeLook {
    let tint = select(vec3<f32>(1.0), biomes.color[k].rgb, tinted);
    let a = sample_layer(biomes.large[k], la, tw);
    let b = sample_layer(biomes.small[k], lb, tw);
    var o: BiomeLook;
    o.col = tint * a.col * b.col;
    o.grad = a.grad + b.grad;
    o.k = max(a.k, b.k);
    o.rough = (a.rough * a.k + b.rough * b.k) / max(a.k + b.k, 1e-4);
    return o;
}

// The two strongest biomes at this point, blended: tint times detail, or (untinted) the
// detail alone as a factor around 1.
// These variants are selected only for the matching generator (vertex_noise).
// Let the compiler drop the unrelated generators from both shader stages.
fn se_generator() -> bool {
    @if(TERRA_AT_VERTICES || SELENA_AT_VERTICES) {
        return true;
    }
    @if(!TERRA_AT_VERTICES && !SELENA_AT_VERTICES) {
        return biomes.climate[4].w > 0.5;
    }
}

fn airless_generator() -> bool {
    @if(SELENA_AT_VERTICES) {
        return true;
    }
    @if(TERRA_AT_VERTICES) {
        return false;
    }
    @if(!TERRA_AT_VERTICES && !SELENA_AT_VERTICES) {
        return biomes.climate[7].z > 0.5;
    }
}

fn biome_albedo(dir: vec3<f32>, h: f32, slope: f32, tinted: bool, fp: f32) -> BiomeLook {
    let planet = &patches[patch_slot];
    let radius = planet.proc_params2.x;
    let seed = vec3<f32>(planet.proc_params2.y * 917.0, planet.proc_params2.y * 331.0, planet.proc_params2.y * 613.0);
    var w: array<f32, 12>;
    var rock_tint = vec3<f32>(1.0);
    let se = se_generator();
    var m: TerraMix;
    m.vary = -1.0;
    m.dark = 1.0;
    if se {
        // SE's height map value: sea level (or the dry worlds' reference) plus the height in
        // BumpHeights. SE's generator: 0 terra, 1 selena (airless), 2 asteroid (as selena here).
        let hv = biomes.climate[5].z + h / max(biomes.climate[4].z, 1.0);
        if airless_generator() {
            // On nodes that carry them, the kilometre-scale noises come from the vertices.
            @if(SELENA_AT_VERTICES) {
                m = se_selena_terms(dir, hv, slope, fp, tinted, g_selena);
            }
            @if(!SELENA_AT_VERTICES) {
                m = se_selena_mix(dir, hv, slope, fp, tinted);
            }
        } else {
            @if(TERRA_AT_VERTICES) {
                var cv: f32;
                @if(TERRA_CLIMATE_AT_VERTICES) {
                    cv = g_terra.w;
                }
                @if(!TERRA_CLIMATE_AT_VERTICES) {
                    cv = terra_climate_noise(dir, fp, slope);
                }
                var tn = g_terra.xyz;
                @if(TERRA_PARTIAL) {
                    tn = terra_noise_split(dir, fp, g_terra.xyz, g_terra_avd, g_terra_k);
                }
                m = se_terra_mix_n(dir, hv, slope, fp, tn, cv);
            }
            @if(!TERRA_AT_VERTICES) {
                m = se_terra_mix(dir, hv, slope, fp);
            }
        }
        w = m.w;
        rock_tint = m.rock_tint;
    } else {
        let dn = designed_noise_at(dir, radius, planet.proc_params2.y);
        w = biome_weights(h, slope, abs(dir.y), dn.x, dn.y);
    }
    frost_substrate(&w);
    var k1 = 3;
    var k2 = 4;
    var w1 = -1.0;
    var w2 = -1.0;
    for (var k = 0; k < 12; k = k + 1) {
        let v = w[k];
        if v > w1 {
            k2 = k1;
            w2 = w1;
            k1 = k;
            w1 = v;
        } else if v > w2 {
            k2 = k;
            w2 = v;
        }
    }
    let pos_m = dir * radius;
    var tw = pow(abs(dir), vec3<f32>(4.0));
    tw = tw / (tw.x + tw.y + tw.z);
    let t = clamp(max(w2, 0.0) / max(w1 + max(w2, 0.0), 1e-4), 0.0, 0.5);
    var b1 = biome_look(k1, layer_pos(biomes.large[k1], pos_m), layer_pos(biomes.small[k1], pos_m), tw, tinted);
    if k1 == 5 {
        b1.col *= rock_tint;
    }
    // The second biome is read only where it shows (t > 0; at t = 0 the mixes below give b1
    // exactly). Its derivatives are taken here, outside the per-pixel branch.
    let l2a = layer_pos(biomes.large[k2], pos_m);
    let l2b = layer_pos(biomes.small[k2], pos_m);
    var b2 = b1;
    if t > 0.0 {
        b2 = biome_look(k2, l2a, l2b, tw, tinted);
        if k2 == 5 {
            b2.col *= rock_tint;
        }
    }
    // Designed worlds: albedo patches a few hundred km across (SE's own albedoVary is applied with
    // its ColorVary by the caller; textured bodies keep their maps).
    var albedo_patch = 1.0;
    if tinted && !se {
        albedo_patch += 0.22 * fbm3(dir * (radius / 250000.0) + seed.yzx, 4);
    }
    var o: BiomeLook;
    o.col = mix(b1.col, b2.col, t) * albedo_patch;
    // Use only the slot that contributed to this very pixel's colour.
    if tinted {
        o.lava = select(0.0, 1.0 - t, k1 == 8) + select(0.0, t, k2 == 8);
    }
    o.grad = mix(b1.grad, b2.grad, t);
    o.rough = mix(b1.rough, b2.rough, t);
    o.k = mix(b1.k, b2.k, t);
    o.vary = m.vary;
    o.dark = m.dark;
    o.white = m.white;
    o.forest = w[11];
    o.fertile = clamp(w[9] * 0.5 + w[10] + w[11] * 0.8, 0.0, 1.0);
    var total = 0.0;
    for (var k = 0; k < 12; k = k + 1) {
        total += max(w[k], 0.0);
    }
    return o;
}

// A soil at a point: its colour recoloured to the ground (linear), relief slope in its tangent
// plane (x along the node's metres x, y along y), roughness and occlusion.
struct SoilLook {
    col: vec3<f32>,
    slope: vec2<f32>,
    rough: f32,
    ao: f32,
};

fn soil_slope(rg: vec2<f32>) -> vec2<f32> {
    return 1.0 - rg * 2.0;
}

// SE's `rgb2hsl` (hsl.glh), which is hue, saturation and value (the largest channel).
fn rgb2hsv(rgb: vec3<f32>) -> vec3<f32> {
    let k = vec4<f32>(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    let p = mix(vec4<f32>(rgb.bg, k.wz), vec4<f32>(rgb.gb, k.xy), step(rgb.b, rgb.g));
    let q = mix(vec4<f32>(p.xyw, rgb.r), vec4<f32>(rgb.r, p.yzx), step(p.x, rgb.r));
    let d = q.x - min(q.w, q.y);
    let e = 1.0e-10;
    return clamp(vec3<f32>(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn hsv2rgb(hsv: vec3<f32>) -> vec3<f32> {
    let k = vec4<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
    let p = abs(fract(hsv.xxx + k.xyz) * 6.0 - k.www);
    return hsv.z * mix(k.xxx, clamp(p - k.xxx, vec3<f32>(0.0), vec3<f32>(1.0)), hsv.y);
}

// SE compares and recolours soils on the stored (sRGB-encoded) colours: the exact sRGB curve, as
// the textures were decoded with it (a plain 2.2 power desaturates dark map colours enough to swap
// Earth's grassland for cracked dirt).
fn to_gamma(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

// The soil coordinates repeat every 4096 m (`SOIL_WRAP_M`), and every soil period divides it.
const SOIL_WRAP_M: f32 = 4096.0;

struct SoilTexel {
    col: vec3<f32>,
    slope: vec2<f32>,
    rhao: vec3<f32>,
};

// A soil layer in zone `z` (SE's soils: shifted up to 1.5 repeats; quarter turns, and flips from
// zone 4, only for a layer with the rotation flag). `uv` in repeats, `dx`, `dy` its derivatives.
fn soil_texel(l: i32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, z: f32, rot: bool) -> SoilTexel {
    let a = select(0.0, z * 1.5707964, rot);
    let flip = rot && z >= 4.0;
    let p = zone_xf(uv + sin(vec2<f32>(3.0, 7.0) * z) * 1.5, a, flip);
    let gx = zone_xf(dx, a, flip);
    let gy = zone_xf(dy, a, flip);
    var t: SoilTexel;
    t.col = to_gamma(textureSampleGrad(soil_tex, soil_smp, p, l, gx, gy).rgb);
    t.slope = zone_back(soil_slope(textureSampleGrad(soil_norm_tex, soil_smp, p, l, gx, gy).rg), a, flip);
    t.rhao = textureSampleGrad(soil_rhao_tex, soil_smp, p, l, gx, gy).rgb;
    return t;
}

// The port's close-up octave: SE's layers are 1024 texels a repeat, so a camera metres up sees a
// coarse one magnified (a 10 m soil, 1 cm a texel, spans 9 screen pixels a texel at 1.5 m): it
// blurred into blobs on the way down and the ground seemed to turn into another texture. As a
// layer is magnified past a texel a pixel, the same layer at an eighth of its repeat fades in,
// modulating brightness, relief and occlusion around its mean, so the ground keeps its look and
// stays sharp down to the camera's 1.5 m.
const SOIL_OCTAVE: f32 = 8.0;
const SOIL_OCTAVE_STRENGTH: f32 = 0.55;

// A soil layer with SE's zones, and the close-up octave where it is magnified.
fn soil_layer(l: i32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, period_m: f32, rot: bool) -> SoilTexel {
    let n = max(i32(round(SOIL_WRAP_M / period_m)), 1);
    var o = soil_zoned(l, uv, dx, dy, n, f32(l * 3), rot);
    let texels = max(length(dx), length(dy)) * f32(textureDimensions(soil_tex).x);
    let k = (1.0 - smoothstep(1.0 / SOIL_OCTAVE, 1.0, texels)) * SOIL_OCTAVE_STRENGTH;
    if k > 0.005 {
        let f = soil_zoned(l, uv * SOIL_OCTAVE, dx * SOIL_OCTAVE, dy * SOIL_OCTAVE, n * i32(SOIL_OCTAVE), f32(l * 3) + 1.5, rot);
        let mean = to_gamma(textureSampleLevel(soil_tex, soil_smp, vec2<f32>(0.5), l, 20.0).rgb);
        o.col *= mix(1.0, luma(f.col) / max(luma(mean), 0.02), k);
        o.slope += f.slope * k;
        o.rhao.b *= mix(1.0, f.rhao.b, k);
    }
    return o;
}

// A soil layer with SE's zones: the noise picking them repeats with the soil coordinates (`n`
// repeats across the 4096 m wrap), so neighbouring nodes stay seamless.
fn soil_zoned(l: i32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, n: i32, seed: f32, rot: bool) -> SoilTexel {
    let kz = 8.0 * clamp(vnoise_tiled(vec3<f32>(uv, seed), vec2<i32>(n, n)).x * 0.5 + 0.5, 0.0, 0.9999);
    let za = floor(kz);
    let fr = kz - za;
    // One zone where the blend has not begun or is done (as in `sample_layer`).
    let a = soil_texel(l, uv, dx, dy, select(za, za + 1.0, fr >= 0.9), rot);
    if fr < 0.1 || fr >= 0.9 {
        return a;
    }
    let b = soil_texel(l, uv, dx, dy, za + 1.0, rot);
    let t = smoothstep(0.2, 0.8, fr - 0.1 * dot(a.col - b.col, vec3<f32>(1.0)));
    var o: SoilTexel;
    o.col = mix(a.col, b.col, t);
    o.slope = mix(a.slope, b.slope, t);
    o.rhao = mix(a.rhao, b.rhao, t);
    return o;
}

// One soil, as SE's `DetailTextureMulti` (tg_detail_maps.glsl) bakes it: the detail layer modulated
// by the Modul layer (`BlendModulate`, texture_mix.glh: colour and roughness by the Modul's
// brightness, normals and occlusion mixed, those two scaled by the layers' scale ratio), roughness
// `Bias + Scale r`, then recoloured in HSV so the texture's mean takes the ground's colour `surf`
// (HSV, gamma). No parallax: SE never reads the height channel. `xy`, `dx`, `dy`: node-local
// metres and their screen derivatives; `q`: how far the detail layer can be trusted.
fn soil_look(k: i32, xy: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, q: f32, surf: vec3<f32>) -> SoilLook {
    let s = biomes.soil[k];
    let md = biomes.soil_mod[k];
    let b = biomes.soil_bias[k];
    // The port's own fades: a layer whose repeat spans only a few dozen pixels would still show
    // as a fine grid through the zones; it gives way to its mean.
    let fp = max(max(length(dx), length(dy)), 1e-6);
    let rm = smoothstep(32.0, 256.0, s.w / fp);
    let qd = q * smoothstep(12.0, 96.0, s.y / fp);
    let ratio = min(s.y / s.w, s.w / s.y);
    var det = hsv2rgb(surf);
    var det_avg = det;
    var det_slope = vec2<f32>(0.0);
    var det_rh = vec2<f32>(0.8, 1.0);
    if s.x >= 0.0 && q > 0.0 {
        let dl = i32(s.x);
        det_avg = to_gamma(textureSampleLevel(soil_tex, soil_smp, vec2<f32>(0.5), dl, 20.0).rgb);
        det = det_avg;
        if qd > 0.0 {
            let d = soil_layer(dl, xy / s.y, dx / s.y, dy / s.y, s.y, b.z > 0.5);
            det = mix(det_avg, d.col, qd);
            det_slope = d.slope * qd;
            det_rh = mix(vec2<f32>(0.8, 1.0), d.rhao.rb, qd);
        }
    }
    var lum = 1.0;
    var lum_avg = 1.0;
    var mod_slope = det_slope;
    var mod_ao = det_rh.y;
    if s.z >= 0.0 {
        let ml = i32(s.z);
        lum_avg = luma(to_gamma(textureSampleLevel(soil_tex, soil_smp, vec2<f32>(0.5), ml, 20.0).rgb));
        lum = lum_avg;
        mod_slope = vec2<f32>(0.0);
        mod_ao = 1.0;
        if rm > 0.0 {
            let m = soil_layer(ml, xy / s.w, dx / s.w, dy / s.w, s.w, b.w > 0.5);
            lum = mix(lum_avg, luma(m.col), rm);
            mod_slope = m.slope * rm;
            mod_ao = mix(1.0, m.rhao.b, rm);
        }
    }
    var o: SoilLook;
    // Colour: (detail x Modul brightness) taken to the ground's colour. SE moves each texel in HSV
    // by the ground minus the texture's mean; a grey texel's hue is arbitrary, so the saturation
    // that brings in turned rock textures' greys green, gold and red, and the ground changed colour
    // as the soils resolved on the way down (orange from 200 m, gold at 20 m). Here the ground's
    // colour carries the texture's brightness, and half its colour departures around its mean: the
    // mean stays the ground's at every distance.
    let c = to_linear(det * mix(1.0, lum, md.x));
    let c_avg = to_linear(det_avg * mix(1.0, lum_avg, md.x));
    let lc = luma(c);
    let la = max(luma(c_avg), 1e-3);
    let g = to_linear(hsv2rgb(surf));
    let tint = c / max(lc, 1e-3) - c_avg / la;
    o.col = max((g + tint * luma(g) * 0.5) * min(lc / la, 4.0), vec3<f32>(0.0));
    o.slope = mix(det_slope, mod_slope, md.y * ratio);
    o.rough = clamp(det_rh.x * mix(1.0, lum, md.z) * b.y + b.x, 0.05, 1.0);
    o.ao = mix(det_rh.y, mod_ao, md.w * ratio);
    return o;
}

// The soils blended, with `n` turned by their relief: colour (linear) and occlusion (rgb, a), the
// normal (xyz) and roughness (w).
struct SoilOut {
    col: vec4<f32>,
    n: vec4<f32>,
};

// SE's `MAT_MIX_SOFTNESS`: soils whose weights differ by less than this blend.
const SOIL_MIX_SOFTNESS: f32 = 0.05;

// SE's `ComputeMaterialWeight` (tg_detail_maps.glsl, COLOR_METRICS 1): four times the slope gap
// squared plus the HSV gaps to the soil's Color (hue looped as SE does, only one way round), weight
// d^-1/2. `g`: the ground's colour in HSV (gamma); `slope6`: SE's slope, 1 - cos^6 of the tilt.
// The soil's HSV and Slope come in `soil_color` (surface_tex.rs).
fn soil_weight(k: i32, g: vec3<f32>, slope6: f32) -> f32 {
    let sc = biomes.soil_color[k];
    let ds = slope6 - sc.w;
    var delta = g - sc.xyz;
    delta.x = min(delta.x, 1.0 - delta.x);
    let d = ds * ds * 4.0 + dot(abs(delta), vec3<f32>(1.0));
    return inverseSqrt(max(d, 1e-6));
}

// The soils at the fragment, as SE bakes them into its near tiles: every soil weighed against the
// ground's colour `ground` (linear) and slope (1 - cos), the heaviest winning with a soft band to
// the next (`BlendSmart2B`), recoloured to `surf` (linear).
// The soil coordinates (node-local metres) and the screen derivatives the soils need, taken in
// uniform control flow so the soils themselves can be skipped where they do not show.
struct SoilCoords {
    xy: vec2<f32>,
    dx: vec2<f32>,
    dy: vec2<f32>,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
};

fn soil_coords(in: VertexOut) -> SoilCoords {
    let planet = &patches[patch_slot];
    var c: SoilCoords;
    c.xy = planet.soil_tile.xy + in.uv * planet.soil_tile.z;
    c.dx = dpdx(c.xy);
    c.dy = dpdy(c.xy);
    c.dp1 = dpdx(in.world_pos);
    c.dp2 = dpdy(in.world_pos);
    return c;
}

fn soil_detail(sc: SoilCoords, n: vec3<f32>, slope: f32, ground: vec3<f32>, surf: vec3<f32>) -> SoilOut {
    let planet = &patches[patch_slot];
    let xy = sc.xy;
    let dx = sc.dx;
    let dy = sc.dy;
    // Tangent frame of the soil coordinates (cotangent frame from the screen derivatives).
    let dp1 = sc.dp1;
    let dp2 = sc.dp2;
    let dp2p = cross(dp2, n);
    let dp1p = cross(n, dp1);
    var tg = dp2p * dx.x + dp1p * dy.x;
    var bt = dp2p * dx.y + dp1p * dy.y;
    let inv = inverseSqrt(max(max(dot(tg, tg), dot(bt, bt)), 1e-30));
    tg *= inv;
    bt *= inv;
    let g = rgb2hsv(to_gamma(ground));
    let c = 1.0 - clamp(slope, 0.0, 1.0);
    let c2 = c * c;
    let slope6 = 1.0 - c2 * c2 * c2;
    var k1 = 0;
    var k2 = -1;
    var w1 = 0.0;
    var w2 = 0.0;
    for (var k = 0; k < i32(biomes.flags.w); k++) {
        let w = soil_weight(k, g, slope6);
        if w > w1 {
            k2 = k1;
            w2 = w1;
            k1 = k;
            w1 = w;
        } else if w > w2 {
            k2 = k;
            w2 = w;
        }
    }
    let b2 = max(w2 - w1 + SOIL_MIX_SOFTNESS, 0.0);
    let t = select(0.0, b2 / (SOIL_MIX_SOFTNESS + b2), k2 >= 0 && k2 != k1);
    // The soil metres come from the node's uv: on a big node right by the camera (a coarse one
    // before its children load) they step in f32 units of about edge / 2^23, which scrambles the
    // fine layer (sparkle). It fades out until a pixel spans a few such steps: from 1.5 steps, full
    // at 4 (the derivatives then wobble by a quarter, a third of a mip). It used to need 16, which
    // took the soils off every node coarser than ~500 m under a camera 1.5 m up: while the finer
    // nodes loaded (or lagged a fast camera) the ground at its feet showed as from hundreds of
    // metres up, and looked out of reach.
    let q = smoothstep(1.5, 4.0, max(length(dx), length(dy)) / max(planet.soil_tile.z * 1.2e-7, 1e-12));
    let sh = rgb2hsv(to_gamma(surf));
    var o = soil_look(k1, xy, dx, dy, q, sh);
    if t > 0.004 {
        let o2 = soil_look(k2, xy, dx, dy, q, sh);
        o.col = mix(o.col, o2.col, t);
        o.slope = mix(o.slope, o2.slope, t);
        o.rough = mix(o.rough, o2.rough, t);
        o.ao = mix(o.ao, o2.ao, t);
    }
    var out: SoilOut;
    out.col = vec4<f32>(o.col, o.ao);
    out.n = vec4<f32>(normalize(n + tg * o.slope.x + bt * o.slope.y), o.rough);
    return out;
}

// ---------------------------------------------------------------------------
// The detail displacement, in the vertex stage.

// A soil layer's colour (gamma) and height in zone `z` (`soil_texel`, read at mip `lod`).
fn soil_texel_h(l: i32, uv: vec2<f32>, lod: f32, z: f32, rot: bool) -> vec4<f32> {
    let a = select(0.0, z * 1.5707964, rot);
    let flip = rot && z >= 4.0;
    let p = zone_xf(uv + sin(vec2<f32>(3.0, 7.0) * z) * 1.5, a, flip);
    let col = to_gamma(textureSampleLevel(soil_tex, soil_smp, p, l, lod).rgb);
    return vec4<f32>(col, textureSampleLevel(soil_rhao_tex, soil_smp, p, l, lod).g);
}

// A soil layer's height with SE's zones (`soil_layer`).
fn soil_layer_h(l: i32, uv: vec2<f32>, lod: f32, period_m: f32, rot: bool) -> f32 {
    let n = max(i32(round(SOIL_WRAP_M / period_m)), 1);
    let kz = 8.0 * clamp(vnoise_tiled(vec3<f32>(uv, f32(l * 3)), vec2<i32>(n, n)).x * 0.5 + 0.5, 0.0, 0.9999);
    let za = floor(kz);
    let fr = kz - za;
    let a = soil_texel_h(l, uv, lod, select(za, za + 1.0, fr >= 0.9), rot);
    if fr < 0.1 || fr >= 0.9 {
        return a.w;
    }
    let b = soil_texel_h(l, uv, lod, za + 1.0, rot);
    let t = smoothstep(0.2, 0.8, fr - 0.1 * dot(a.rgb - b.rgb, vec3<f32>(1.0)));
    return mix(a.w, b.w, t);
}

// One soil's displacement (m) at node metres `xy`: SE's detail height (tg_detail_maps.glsl: the
// detail layer's height mixed towards the Modul's by ModHeight times the layers' scale ratio, then
// x ScaleHeight) around the textures' means. The layers are read at the mip of the vertex spacing
// (up to 1024 texels a period), `shift` mips coarser.
fn soil_disp(k: i32, xy: vec2<f32>, spacing: f32, shift: f32) -> f32 {
    if k < 0 || k >= i32(biomes.flags.w) {
        return 0.0;
    }
    let hs = biomes.soil_height[k];
    if hs.z <= 0.0 {
        return 0.0;
    }
    let s = biomes.soil[k];
    let b = biomes.soil_bias[k];
    var h = vec2<f32>(0.0);
    var hm = vec2<f32>(0.0);
    if s.x >= 0.0 {
        let l = i32(s.x);
        let lod = max(log2(max(spacing * f32(textureDimensions(soil_rhao_tex).x) / s.y, 1e-6)) + shift, 0.0);
        h = vec2<f32>(soil_layer_h(l, xy / s.y, lod, s.y, b.z > 0.5), textureSampleLevel(soil_rhao_tex, soil_smp, vec2<f32>(0.5), l, 20.0).g);
    }
    if s.z >= 0.0 {
        let l = i32(s.z);
        let lod = max(log2(max(spacing * f32(textureDimensions(soil_rhao_tex).x) / s.w, 1e-6)) + shift, 0.0);
        hm = vec2<f32>(soil_layer_h(l, xy / s.w, lod, s.w, b.w > 0.5), textureSampleLevel(soil_rhao_tex, soil_smp, vec2<f32>(0.5), l, 20.0).g);
        let a = select(1.0, biomes.soil_mod[k].w * min(s.y / s.w, s.w / s.y), s.x >= 0.0);
        h = mix(h, hm, a);
    }
    return (h.x - h.y) * hs.x * hs.z;
}

// The displacement (m) of the soils the fragment shows here (`soil_detail`'s choice by the
// ground's colour and slope).
fn soil_disp_v(xy: vec2<f32>, spacing: f32, shift: f32, ground: vec3<f32>, slope: f32) -> f32 {
    let g = rgb2hsv(to_gamma(ground));
    let c = 1.0 - clamp(slope, 0.0, 1.0);
    let c2 = c * c;
    let slope6 = 1.0 - c2 * c2 * c2;
    var k1 = 0;
    var k2 = -1;
    var w1 = 0.0;
    var w2 = 0.0;
    for (var k = 0; k < i32(biomes.flags.w); k++) {
        let w = soil_weight(k, g, slope6);
        if w > w1 {
            k2 = k1;
            w2 = w1;
            k1 = k;
            w1 = w;
        } else if w > w2 {
            k2 = k;
            w2 = w;
        }
    }
    let b2 = max(w2 - w1 + SOIL_MIX_SOFTNESS, 0.0);
    let t = select(0.0, b2 / (SOIL_MIX_SOFTNESS + b2), k2 >= 0 && k2 != k1);
    var d = soil_disp(k1, xy, spacing, shift);
    if t > 0.004 && k2 >= 0 {
        d = mix(d, soil_disp(k2, xy, spacing, shift), t);
    }
    // A stray NaN would drop the vertex and open a hole (tested on the bits: compilers may fold
    // `d == d` to true).
    return select(d, 0.0, (bitcast<u32>(d) & 0x7fffffffu) >= 0x7f800000u);
}

// The ground colour the soils are matched to (the fragment's `soil_ground`), from the colour map
// or, on procedural worlds, the biomes at their textures' means. `spacing`: the vertex spacing (m).
fn soil_ground_v(uv: vec2<f32>, dir: vec3<f32>, h: f32, slope: f32, spacing: f32) -> vec3<f32> {
    let planet = &patches[patch_slot];
    if planet.rect_color.w > 0.5 {
        let c = textureSampleLevel(color_tex, color_smp, tile_uv(planet.rect_color, uv), 0.0).rgb * planet.modulate.rgb;
        let steep = smoothstep(0.18, 0.45, slope);
        let rock = vec3<f32>(0.11, 0.10, 0.09) + c * 0.25;
        return mix(c, rock, steep * 0.85);
    }
    if planet.proc_params2.z < 0.5 {
        return planet.base_color.rgb;
    }
    if biomes.flags.x < 0.5 || planet.proc_params.x >= 5.5 {
        return proc_albedo(dir, h, slope, spacing);
    }
    let radius = planet.proc_params2.x;
    let fp = spacing / max(radius, 1.0);
    let seed = vec3<f32>(planet.proc_params2.y * 917.0, planet.proc_params2.y * 331.0, planet.proc_params2.y * 613.0);
    let se = se_generator();
    var w: array<f32, 12>;
    var m: TerraMix;
    m.rock_tint = vec3<f32>(1.0);
    m.vary = -1.0;
    m.dark = 1.0;
    m.white = 0.0;
    if se {
        let hv = biomes.climate[5].z + h / max(biomes.climate[4].z, 1.0);
        if airless_generator() {
            @if(SELENA_AT_VERTICES) {
                m = se_selena_terms(dir, hv, slope, fp, true, g_selena);
            }
            @if(!SELENA_AT_VERTICES) {
                m = se_selena_mix(dir, hv, slope, fp, true);
            }
        } else {
            m = se_terra_mix_v(dir, hv, slope, fp);
        }
        w = m.w;
    } else {
        let dn = designed_noise_at(dir, radius, planet.proc_params2.y);
        w = biome_weights(h, slope, abs(dir.y), dn.x, dn.y);
    }
    frost_substrate(&w);
    var k1 = 3;
    var k2 = 4;
    var w1 = -1.0;
    var w2 = -1.0;
    for (var k = 0; k < 12; k = k + 1) {
        let v = w[k];
        if v > w1 {
            k2 = k1;
            w2 = w1;
            k1 = k;
            w1 = v;
        } else if v > w2 {
            k2 = k;
            w2 = v;
        }
    }
    let t = clamp(max(w2, 0.0) / max(w1 + max(w2, 0.0), 1e-4), 0.0, 0.5);
    let c1 = biomes.color[k1].rgb * select(vec3<f32>(1.0), m.rock_tint, k1 == 5);
    let c2 = biomes.color[k2].rgb * select(vec3<f32>(1.0), m.rock_tint, k2 == 5);
    let albedo_patch = select(1.0, 1.0 + 0.22 * fbm3(dir * (radius / 250000.0) + seed.yzx, 4), !se);
    var b = mix(c1, c2, t) * albedo_patch;
    if biomes.color_vary.w > 0.5 && m.vary >= 0.0 {
        b *= mix(biomes.color_vary.xyz, vec3<f32>(1.0), m.vary);
    }
    if m.vary >= 0.0 {
        b = mix(b * m.dark, vec3<f32>(1.0), m.white);
    }
    return b;
}

// Map node uv to a texel-centred position inside the (ancestor) tile.
// SE's 256-texel tiles carry a 2-texel border shared with their neighbours (each repeats the
// other's 4 edge texels): the tile proper spans texels 2 to 254.
fn tile_uv(rect: vec4<f32>, uv: vec2<f32>) -> vec2<f32> {
    let t = rect.xy + uv * rect.z;
    return t * (252.0 / 256.0) + vec2<f32>(2.0 / 256.0);
}

// Shadow of the planet's own rings, SE's RingsShadow (rings_common.glh, planet.glsl:1059-1073): where
// the ray towards the star crosses the ring plane (the point's own spot when it does not, which lies
// inside the rings), the light the ring lets through on that slant path, `(1 - density) ^ (1 / cosPhi)`
// with the density `RingsParams.z x alpha` (ring.z: the ring's `PlanetShadow`), anti-aliased at the ring's
// edges by the derivatives and fading out at equinox. `p` is in planet radii from the centre.
fn ring_shadow(p: vec3<f32>, l: vec3<f32>) -> f32 {
    let planet = &patches[patch_slot];
    if planet.ring.w < 0.25 {
        return 1.0;
    }
    let nrm = normalize(planet.ring_normal.xyz);
    let ly = dot(l, nrm);
    let py = dot(p, nrm);
    let along = min(py / select(ly, 1e-12, abs(ly) < 1e-12), 0.0);
    let proj = p - l * along;
    let tex_u = (length(proj - nrm * dot(proj, nrm)) - planet.ring.x) / (planet.ring.y - planet.ring.x);
    let fw = fwidth(tex_u * 2.0);
    // Off the rings the smoothing is 0.
    if tex_u <= 0.0 || tex_u >= 1.0 {
        return 1.0;
    }
    let u = tex_u;
    let smoothing = clamp(min(u, 1.0 - u) / max(fw, 1e-12), 0.0, 1.0);
    var a = 0.6;
    if planet.ring.w > 0.75 {
        a = textureSampleLevel(ring_tex, ring_smp, vec2<f32>(u, 0.75), 0.0).a;
    }
    let density = clamp(planet.ring.z * a, 0.0, 1.0);
    let cos_phi = abs(ly);
    let opacity = (1.0 - pow(1.0 - density, 1.0 / max(cos_phi, 0.333))) * smoothing * smoothstep(0.001, 0.003, cos_phi);
    return 1.0 - opacity;
}

// ---------------------------------------------------------------------------
// Water. An ocean's surface is its own mesh at sea level (SE's ocean sphere), drawn from both
// sides with `water_fragment`; the ground mesh under it keeps the seabed.

// Value noise over (x, y, t) repeating every `period` cells in x and y: the value (-1..1) and its
// slopes along x and y (per cell).
fn vnoise_tiled(p: vec3<f32>, period: vec2<i32>) -> vec3<f32> {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let du = 6.0 * f * (1.0 - f);
    let b = vec3<i32>(i);
    // One signed remainder per axis. The next corner can only wrap to zero.
    let rem = b.xy % period;
    let lo = select(rem, rem + period, rem < vec2<i32>(0));
    let hi = select(lo + 1, vec2<i32>(0), lo + 1 == period);
    let x0 = lo.x;
    let y0 = lo.y;
    let x1 = hi.x;
    let y1 = hi.y;
    var v = vec2<f32>(0.0);
    var dx = vec2<f32>(0.0);
    var dy = vec2<f32>(0.0);
    for (var k = 0; k < 2; k++) {
        let z = b.z + k;
        let a = hash31(vec3<i32>(x0, y0, z));
        let bx = hash31(vec3<i32>(x1, y0, z)) - a;
        let by = hash31(vec3<i32>(x0, y1, z)) - a;
        let bxy = hash31(vec3<i32>(x1, y1, z)) - a - bx - by;
        v[k] = a + bx * u.x + by * u.y + bxy * u.x * u.y;
        dx[k] = (bx + bxy * u.y) * du.x;
        dy[k] = (by + bxy * u.x) * du.y;
    }
    return vec3<f32>(mix(v.x, v.y, u.z), mix(dx.x, dx.y, u.z), mix(dy.x, dy.y, u.z)) * 2.0 - vec3<f32>(1.0, 0.0, 0.0);
}

// Shared interpolants for the solid coast and the water. A cascade only
// contributes where its own spacing resolves the pixel or triangle. Every
// patch computes this coordinate from the same camera, including cube seams.
fn local_sea() -> bool {
    let planet = &patches[patch_slot];
    return sea_frame.key.x > 0.0 && abs(sea_frame.key.x - planet.proc_params2.x) < 0.5
        && abs(sea_frame.key.y - planet.proc_params2.y) < 0.00004;
}

// As in scatter and the worker that levels roads. A stable flood line
// keeps towns from appearing on exposed mud every time the tide retreats.
fn lot_cover(h: f32) -> f32 {
    var bank = 2.0;
    if local_sea() { bank = max(bank, sea_frame.potential[0].w); }
    return smoothstep(bank - 0.12, bank + 0.12, h);
}

fn water_xy(relative: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(dot(relative, sea_frame.east.xyz), dot(relative, sea_frame.north.xyz)) + sea_frame.adjust.xy;
}

fn metre_offset(in: VertexOut) -> vec3<f32> {
    let p = in.world_pos;
    return vec3<f32>(dot(in.axis_x, p), dot(in.axis_y, p), dot(in.axis_z, p)) / max(in.axis_len, vec3<f32>(1e-12));
}

fn band_at(p: vec2<f32>, layer: i32, span: f32) -> vec4<f32> {
    return sample_band(ocean_grid, cloud_map_smp, p, layer, span);
}

fn shoreline(p: vec2<f32>) -> vec4<f32> {
    return sample_shore(ocean_grid, cloud_map_smp, sea_frame.coast_map, p);
}

// Local and remote views use the same degree two field, evaluated on
// the actual sphere. A single tangent gradient diverges across a bay
// on a small, strongly forced moon.
fn harmonic(direction: vec3<f32>, diagonal: vec3<f32>, cross_terms: vec3<f32>) -> f32 {
    let d = normalize(direction);
    return dot(d * d, diagonal) + dot(d * d.yzx, cross_terms);
}

fn tidal_level(direction: vec3<f32>) -> f32 {
    return harmonic(direction, sea_frame.potential[0].xyz, sea_frame.potential[1].xyz) * sea_frame.tide.w;
}

// xyz = astronomical level, upper shelf and apparent contrast. Even
// inside a different body's wave domain the telescope resolves the
// water of each distant body from that body's own gravity and moons.
fn coast_chart(direction: vec3<f32>) -> vec3<f32> {
    if local_sea() {
        return vec3<f32>(tidal_level(direction), sea_frame.tide.zw);
    }
    let key = patches[patch_slot].proc_params2.xy;
    for (var i = 0; i < 24; i += 3) {
        let header = sea_frame.views[i];
        if header.x <= 0.0 { break; }
        if header.x == key.x && abs(header.y - key.y) < 0.00004 {
            let h = harmonic(direction, sea_frame.views[i+1].xyz, sea_frame.views[i+2].xyz);
            return vec3<f32>(h * header.w, header.zw);
        }
    }
    return vec3<f32>(0.0);
}

fn swell_field(p: vec2<f32>, bottom: f32, level: f32) -> vec4<f32> {
    return filtered_swell(p, bottom, level, 0.0);
}

fn filtered_swell(p: vec2<f32>, bottom: f32, level: f32, blur: f32) -> vec4<f32> {
    let chart = SeaWindow(sea_frame.spans, sea_frame.coast_map, sea_frame.adjust, sea_frame.scale,
        sea_frame.north.w, sea_frame.key.z, sea_frame.breaking.xy);
    return sample_sea_filtered(ocean_grid, cloud_map_smp, chart, p, bottom, level, blur);
}

fn water_crest(v: Vertex, local: vec3<f32>, transform: mat4x4<f32>) -> vec4<f32> {
    let planet = &patches[patch_slot];
    let step_m = planet.soil_tile.z / 32.0;
    let p = water_xy(local - camera_local(transform));
    let datum = tidal_level(v.body_dir);
    if step_m >= 24.0 || sea_frame.key.z <= 0.0 { return vec4<f32>(datum, 0.0, 0.0, 0.0); }
    let wave = swell_field(p, v.height, datum);
    let weight = 1.0 - smoothstep(2.8, 24.0, step_m);
    var z = mix(datum, wave.x, weight);
    let fraction = sea_frame.optical.y;
    if fraction > 0.01 && sea_frame.key.z > 0.0 && step_m < 10.0 {
        let anchor = sea_frame.origin.xyz + (local - camera_local(transform));
        let pan = floe(anchor, p, fraction, 0.08);
        // A plate follows long swell, but barely tilts with a capillary.
        // Let the strongest pack approach the same freeboard as the local
        // rigid body surface. Fade fine ridges as the mesh coarsens.
        let base = sea_frame.slab.x;
        let bias = clamp(datum - wave.x, -0.018, 0.044);
        let lifted = wave.x + bias * smoothstep(0.18, 0.75, fraction);
        // Draw the face of the slab that the eye can see. The collision
        // keel and the optical model share this hydrostatic draft. Near
        // the edge run the mesh back to the water line through a bevel.
        // A free camera can fly through solid ice. Keep the surface on
        // the far side of the near plane during that brief transition.
        let draft = sea_frame.slab.z;
        let below = -sea_frame.key.w;
        let lower = smoothstep(0.0, 0.23, below);
        let relief = clamp(pan.ridge, -0.33, 1.29);
        let roof = -min(max(0.0, below - 0.08), draft + 0.13 * relief);
        let h = max(v.height + 0.003, lifted + mix(base + relief * 0.072, roof, lower));
        let w = pan.coverage * sea_frame.key.z * (1.0 - smoothstep(1.5, 10.0, step_m));
        z = mix(z, h, w * smoothstep(0.015, 0.16, wave.x - v.height));
    }
    return vec4<f32>(z, wave.yzw * weight);
}

// Two decorrelated channels with cubic interpolation in a single read.
// Use only for fine material detail. The non-repeating planetary fields
// and the CPU-matched ice lattice below retain their larger domains.
fn local_cells(p: vec3<f32>) -> vec2<f32> {
    let a = fract(p);
    let u = a * a * (3.0 - 2.0 * a);
    let cell = vec3<i32>(floor(p)) & vec3<i32>(127);
    return textureSampleLevel(ocean_facets, cloud_map_smp, (vec3<f32>(cell) + u + 0.5) / 129.0, 0.0).rg;
}

fn foam_cell(p: vec3<f32>) -> f32 {
    return local_cells(p).x;
}

// Band limited colour noise on the planet, never on the eye or the patch.
fn planet_cell(p: vec3<f32>) -> f32 {
    let a = fract(p);
    let u = a * a * (3.0 - 2.0 * a);
    let i = vec3<i32>(floor(p));
    let m = vec3<i32>(1023);
    let lo = mix(mix(hash31(i & m), hash31((i + vec3<i32>(1,0,0)) & m), u.x),
        mix(hash31((i + vec3<i32>(0,1,0)) & m), hash31((i + vec3<i32>(1,1,0)) & m), u.x), u.y);
    let hi = mix(mix(hash31((i + vec3<i32>(0,0,1)) & m), hash31((i + vec3<i32>(1,0,1)) & m), u.x),
        mix(hash31((i + vec3<i32>(0,1,1)) & m), hash31((i + vec3<i32>(1,1,1)) & m), u.x), u.y);
    return mix(lo, hi, u.z);
}

fn surface_pattern(p: vec3<f32>, slope: vec2<f32>, fp: f32, orbital: vec2<f32>) -> vec3<f32> {
    // Cycle two short advection intervals: a changing local wind cannot
    // retroactively drag hours of foam sideways when a squall begins.
    let carry = sea_frame.flow.xy + 0.014 * sea_frame.flow.z * sea_frame.wind.xy
        + 0.26 * clamp(orbital, vec2<f32>(-2.8), vec2<f32>(2.8));
    let u = sea_frame.east.xyz;
    let n = sea_frame.north.xyz;
    let advect = u * carry.x + n * carry.y;
    let cycle = fract(sea_frame.wind.z / 4.0);
    let q = p - advect * (4.0 * cycle - 2.0) + (u * slope.x + n * slope.y) * 0.88;
    let alt = q + advect * select(-2.0, 2.0, cycle >= 0.5);
    let w = 1.0 - abs(cycle * 2.0 - 1.0);
    let cells = mix(local_cells(alt * 2.0), local_cells(q * 2.0), w);
    var pores = vec2<f32>(0.5);
    var flecks = vec2<f32>(0.5);
    let mid = 1.0 - smoothstep(0.035, 0.25, fp);
    let near = 1.0 - smoothstep(0.005, 0.045, fp);
    if mid > 0.0 {
        let shift = vec3<f32>(cells, cells.x - cells.y) * 1.74;
        pores = mix(local_cells(alt * 8.0 + shift), local_cells(q * 8.0 + shift), w);
        if near > 0.0 {
            let warp = vec3<f32>(pores.x, pores.y, cells.y) * 3.4;
            flecks = mix(local_cells(alt * 64.0 + warp), local_cells(q * 64.0 + warp), w);
        }
    }
    let grain = cells * 0.45 + mix(vec2<f32>(0.5), pores, mid) * 0.34
        + mix(vec2<f32>(0.5), flecks, near) * 0.21;
    // As the plume drains, surface films collect around irregular pools
    // of clear water. Filter the thin strands before they reach a pixel.
    let bend = (flecks.y - 0.5) * 0.195 * near;
    let islands = abs(cells.y - 0.5 + (pores.x - 0.5) * 0.51 * mid + bend);
    let small = abs(pores.y - 0.5 + (cells.x - 0.5) * 0.44 + bend);
    let lace = (1.0 - smoothstep(0.014, 0.066, islands)) * (1.0 - smoothstep(0.028, 0.14, fp));
    let web = (1.0 - smoothstep(0.013, 0.055, small)) * near;
    return vec3<f32>(grain.x, max(lace, web * 0.77), flecks.x - 0.5);
}

// A 3D Voronoi field cut by the sphere gives each drifting plate a
// stable outline without a cube seam or a special case at the poles.
// F2 - F1 resolves narrow leads. Old continuous ice has closed blue
// fissures and raised white edges where plates raft over one another.
struct Plate {
    coverage: f32,
    tint: vec3<f32>,
    relief: vec2<f32>,
    fracture: f32,
    ridge: f32,
}

// Tetrahedral interpolation keeps pressure seams angular while the
// drifting cellular field controls the larger leads. Return value and
// the analytic gradient of the active simplex. Works in both stages.
fn frost_field(p: vec3<f32>) -> vec4<f32> {
    let xyz = fract(p);
    let i = vec3<i32>(floor(p));
    let g = step(xyz.yzx, xyz);
    let h = 1.0 - g;
    let a = min(g, h.zxy);
    let b = max(g, h.zxy);
    let m = vec3<i32>(1023);
    let p0 = hash31(i & m);
    let p1 = hash31((i + vec3<i32>(a)) & m);
    let p2 = hash31((i + vec3<i32>(b)) & m);
    let p3 = hash31((i + vec3<i32>(1)) & m);
    let grad = a * (p1 - p0) + (b - a) * (p2 - p1) + (1.0 - b) * (p3 - p2);
    return vec4<f32>(p0 + dot(grad, xyz), grad);
}

// Signed distances to the broken lip and radial cracks. The shape
// is the one sampled by ice/fracture.rs. A small antialiased rubble
// fringe and stress marks outside the opening are optical details.
fn ice_front(xy: vec2<f32>) -> vec3<f32> {
    var front = vec3<f32>(10000.0, 10000.0, 10000.0);
    for (var i = 0u; i < 8u; i += 1u) {
        let h = sea_frame.leads[i];
        if h.z <= 0.0 { break; }
        let v = xy - h.xy;
        if dot(v, v) > 9.0 * h.z * h.z { continue; }
        let d = length(v);
        let angle = atan2(v.y, v.x + 1e-7) - h.w;
        let lip = 1.0 + 0.090 * cos(5.0 * angle) + 0.053 * sin(8.0 * angle);
        let dist = d - h.z * lip;
        // Bending produces radial fissures, then a circumferential one.
        let twist = 0.14 * sin(3.0 * angle + 1.8) + 0.060 * sin(1.9 * d);
        let spoke = abs(sin(4.0 * angle + twist)) * (0.25 * d);
        let ring = abs(dist - h.z * (0.48 + 0.094 * cos(6.0 * angle)));
        let falloff = 1.0 - smoothstep(0.45, 1.52, dist / h.z);
        front = min(front, vec3<f32>(dist, min(spoke, ring * 1.7) / max(falloff, 0.002),
            1.0 - falloff));
    }
    return front;
}

fn floe(anchor: vec3<f32>, xy: vec2<f32>, fraction: f32, fp: f32) -> Plate {
    let frozen = smoothstep(0.78, 0.985, fraction);
    let p = anchor - sea_frame.drift.xyz;
    let grain = planet_cell(p * 2.0);
    let grain2 = planet_cell(p * 8.0 + 2.5);
    let haze = planet_cell(p * 0.125);
    let extent = max(abs(xy.x), abs(xy.y));
    let fade = smoothstep(155.0, 217.0, extent);
    let far = max(fade, smoothstep(0.90, 3.9, fp));
    let blur_scale = smoothstep(21.0, 31.2, extent);
    let shift = (vec2<f32>(grain, grain2) - 0.5) * 0.36 + (haze - 0.5) * 0.55;
    let q = xy + shift;
    var tile = vec4<f32>(1.0, 0.5, 0.0, 0.0);
    if extent < 220.0 {
        tile = textureSampleLevel(ocean_grid, cloud_map_smp, q / 448.0 + 0.5, 10, 0.0);
        if extent < 31.5 {
            let inner = textureSampleLevel(ocean_grid, cloud_map_smp, q / 64.0 + 0.5, 9, 0.0);
            tile = mix(inner, tile, blur_scale);
        }
    }
    let rank = tile.y;
    let d = max(0.0, tile.x - 0.123 * blur_scale);
    let blur = clamp(fp * 0.64, 0.014, 1.2);
    let opening = (1.0 - frozen) * (0.18 + 1.57 * (1.0 - fraction));
    let lip = smoothstep(opening, opening + blur, d);
    // Under compression, overlaps push rubble out of the water. Melt
    // attacks the rims first. A low, thin shelf stays blue below the snow.
    let edge = 1.0 - smoothstep(opening, opening + 0.43 + blur, d);
    let pressure = (1.0 - smoothstep(0.06, 0.92 + blur, d)) * frozen;
    let broken = (1.0 - smoothstep(0.03, 0.099 + blur, d)) * (1.0 - smoothstep(0.07, 0.85, fp));
    let age = smoothstep(0.06, 1.02, fraction * 0.50 + haze * 0.42 + 0.50 * rank);
    let plate = smoothstep(rank * 0.75, rank * 0.75 + 0.16, fraction);
    let cover = mix(plate * lip, 1.0, frozen);
    let mineral = clamp(0.23 * sea_frame.optical.z + 0.28 * (1.0 - sea_frame.optical.w), 0.0, 1.0);
    let glass = vec3<f32>(0.023, 0.124, 0.179);
    let base = mix(vec3<f32>(0.096, 0.209, 0.262), vec3<f32>(0.715, 0.844, 0.889), age);
    var tint = mix(base, base.gbr * vec3<f32>(1.12, 1.02, 0.91), mineral);
    // Two distinct rotations of the crystallites. The columns have equal
    // length and integer entries, so 16384 m wraps to a whole number of
    // 1024-cell periods. Rotate their gradients back to the body frame.
    let broad = mat3x3<f32>(vec3<f32>(3, 6, -2), vec3<f32>(-2, 3, 6), vec3<f32>(6, -2, 3));
    let fine = mat3x3<f32>(vec3<f32>(11, 10, 2), vec3<f32>(2, -5, 14), vec3<f32>(10, -10, -5));
    let wrinkle = local_cells(p.zxy * 0.75 + vec3<f32>(3.0, 6.5, 5.7)) - 0.5;
    let warp = vec3<f32>(wrinkle, haze - 0.5);
    let slab = (broad * p) * 0.0625 + warp * 0.40;
    let plate_q = (fine * p) * 0.25 + warp.yzx * 2.1 + vec3<f32>(grain, grain2, grain) * 0.59;
    let pan = frost_field(slab + vec3<f32>(27.19, 47.2, 13.5));
    let chips = frost_field(plate_q + vec3<f32>(41.09, 72.1, 8.0));
    let angular = smoothstep(0.17, 0.88, pan.x + 0.23 * (chips.x - 0.5));
    // A narrow, clear centre surrounded by a wider rim of crushed ice.
    let fissure = abs(pan.x - 0.49 + 0.012 * (grain2 - 0.5));
    let width = 0.004 + fp * 0.28;
    let tension = smoothstep(0.20, 0.72, rank * 0.25 + 0.70 * haze + 0.31 * pressure);
    let hair = (1.0 - smoothstep(0.0, width, fissure)) * (0.004 / width);
    let crush = 1.0 - smoothstep(0.003, 0.026 + width, fissure);
    let crack = tension * (1.0 - smoothstep(0.12, 0.58, fp));
    let crystals = local_cells(plate_q.zxy * 5.5 + chips.x * 0.53);
    let face = 1.0 - smoothstep(0.015, 0.087, fp);
    let grain3 = 0.5 + face * (crystals.x - 0.5);
    let drift = smoothstep(0.22, 0.79, 0.17 * rank + 0.55 * haze + 0.29 * grain + 0.25 * angular);
    let blocks = clamp(0.55 * angular + 0.31 * grain + 0.87 * chips.x, 0.0, 1.57);
    let ramp = 0.54 * edge * (1.0 - frozen) + pressure;
    let ridge = ramp * (blocks * blocks * 0.92 + 0.12) - broken * 0.36 + crack * crush * 0.08;
    let blue = smoothstep(0.50, 0.73, 0.46 * (1.0 - haze) + 0.11 * grain + 0.30 * angular + 0.20 * rank);
    let melt = blue * (1.0 - frozen) * (1.0 - edge) * smoothstep(1.0, 2.8, d);
    tint *= mix(vec3<f32>(0.32, 0.49, 0.63), vec3<f32>(1.0), drift);
    tint *= 0.63 + 0.21 * grain + 0.24 * grain2 + 0.19 * angular + 0.10 * grain3;
    tint = mix(tint, glass * vec3<f32>(0.52, 1.12, 1.20), melt * 0.82);
    tint = mix(tint, glass, 0.82 * edge * (1.0 - frozen));
    tint *= 1.0 + 0.32 * crack * crush + 0.29 * ridge;
    let dark = max(broken, crack * hair);
    tint = mix(tint, vec3<f32>(0.012, 0.058, 0.092), 0.89 * dark);
    let bevel = (pressure * 0.22 + edge * 0.41) * (0.18 + blocks);
    // Snow covers the faces inside old plates. The hard, fractured facets
    // persist at a broken lip. Fine relief fades before it can shimmer.
    let ridges = clamp(crack * crush + ramp, 0.0, 1.0);
    let facets = (pan.yzw * broad) * ((0.033 + 0.089 * ridges) / 7.0)
        + (chips.yzw * fine) * ((0.017 + 0.46 * ramp + 0.057 * ridges) / 15.0)
            * (1.0 - smoothstep(0.03, 0.18, fp));
    let snow = (crystals - 0.5) * (0.098 * face) + wrinkle * 0.144;
    let tilt = tile.zw * bevel + (snow + vec2<f32>(grain - 0.5, grain2 - 0.5) * 0.076) * (1.0 - melt)
        + vec2<f32>(dot(facets, sea_frame.east.xyz), dot(facets, sea_frame.north.xyz)) * (1.0 - melt);
    if sea_frame.leads[0].z > 0.0 {
        let hit = ice_front(xy);
        let cut = hit.x + 0.25 * (grain2 - 0.5) + 0.12 * (angular - 0.5);
        let afloat = smoothstep(-0.09 - blur, 0.09 + blur, cut);
        let rim = 1.0 - smoothstep(0.06, 0.64 + blur, abs(cut));
        let stress = (1.0 - smoothstep(0.0, 0.043 + blur, hit.y)) * (1.0 - hit.z)
            * (1.0 - smoothstep(0.04, 0.45, fp));
        let fleck = rim * smoothstep(0.41, 0.86, 0.69 * grain + 0.51 * blocks);
        let rough = 0.91 * fleck + 0.52 * stress;
        let base_color = mix(tint, glass * vec3<f32>(0.54, 0.93, 1.05),
            clamp(0.55 * rim + 0.96 * stress, 0.0, 1.0));
        let frost = mix(base_color, vec3<f32>(0.82, 0.94, 0.99), 0.87 * fleck);
        let light = mix(1.0, 0.35, smoothstep(0.28, 0.98, far));
        let bevelled = tilt + rough * (chips.yz * 0.19 + crystals - 0.5);
        let profile = ridge * (1.0 - rim) + 1.4 * fleck - 0.32 * stress;
        return Plate(mix(cover, fraction, far) * afloat, frost, bevelled * (1.0 - far),
            max(dark, stress * light), profile);
    }
    return Plate(mix(cover, fraction, far), tint, tilt * (1.0 - far), dark, ridge);
}

// The same phase curve and thermal field as ocean::advance. A remote
// patch gets an area average over unresolved floes, never the observer's
// own ice fraction projected over an entire world.
fn distant_ice(in: VertexOut, up: vec3<f32>) -> f32 {
    let planet = &patches[patch_slot];
    let par = planet.liquid;
    if par.x < 1.0 { return 0.0; }
    let l = normalize(lit[planet.slot].sun_dir.xyz);
    let lat = dot(up, in.axis_y);
    let cosine = dot(up, l);
    var heat = (0.31 - lat * lat) * 0.131 + lat * dot(l, in.axis_y) * 0.042
        + (max(cosine, 0.0) - 0.32) * 0.007;
    if par.z < 0.0 { heat = (max(-0.5, cosine) - 0.20) * 0.16; }
    return smoothstep(0.0, 1.0, par.y - heat * abs(par.z));
}

fn polar_tint(col: vec3<f32>, ice: f32) -> vec3<f32> {
    return mix(col, vec3<f32>(0.50, 0.652, 0.701), ice * (0.66 + 0.34 * ice));
}

fn open_liquid_colour() -> vec3<f32> {
    let particle = sea_frame.scatter.xyz / max(sea_frame.extinction.xyz, vec3<f32>(0.0001));
    let clear = vec3<f32>(0.002, 0.013, 0.026) * sea_frame.optical.w;
    return clear + particle * vec3<f32>(0.10, 0.18, 0.23);
}

fn liquid_colour() -> vec3<f32> {
    return mix(open_liquid_colour(), vec3<f32>(0.30, 0.46, 0.51), sea_frame.optical.y * sea_frame.optical.y);
}

fn light_caustic(p: vec2<f32>, depth: f32, fp: f32) -> f32 {
    let source = p + sea_frame.beam.xy * depth;
    let flux = light_flux(ocean_grid, cloud_map_smp, sea_frame.photons, sea_frame.beam.z, source, depth);
    // Skylight is diffuse. Only the collimated fraction is focused.
    let direct = (1.0 - smoothstep(0.046, 0.22, fp)) * (1.0 - 0.57 * sea_frame.optical.z);
    return 1.0 + flux * direct * 0.73;
}

// SE's WaterVisibilityHeight (config variable, default 10 km; terrain.rs `water_reach_m`).
const WATER_VISIBILITY_KM: f32 = 10.0;
// SE's hdrWaterSurfaceBright (main-def.cfg 1): the underwater fog's light (SurfParams5.y).
const WATER_SURFACE_BRIGHT: f32 = 1.0;

// SE's WaterParams.z (FUN_1404acdd0), per km: the 3D water is whole up to 1/z from the camera and
// gone at 2/z, the ground pass's flat sea taking over. From sea level 1/100 km to 1/1 km at
// WaterVisibilityHeight and above; under water 1/(2R); Oceanic and Superoceanic worlds (volatiles
// 4, 5) 0, the 3D water everywhere.
fn water_fade_z(cam_alt_m: f32) -> f32 {
    let planet = &patches[patch_slot];
    let volq = planet.proc_params2.w;
    if volq > 3.5 && volq < 5.5 {
        return 0.0;
    }
    let h = cam_alt_m / 1000.0;
    if h <= 0.0 {
        return 500.0 / max(planet.planet.w, 1.0);
    }
    return 1.0 / (100.0 - 99.0 * min(h / WATER_VISIBILITY_KM, 1.0));
}

// SE's WaterParams.w (FUN_1404ae4a0), the Fresnel opacity's gain that makes the sea opaque towards
// the horizon: 1.5; Oceanic worlds 1.5 to 3.5 by the camera's height over WaterVisibilityHeight;
// Superoceanic 4.5.
fn water_horizon_opacity(cam_alt_m: f32) -> f32 {
    let planet = &patches[patch_slot];
    let volq = planet.proc_params2.w;
    if volq > 4.5 && volq < 5.5 {
        return 4.5;
    }
    if volq > 3.5 && volq < 4.5 {
        return 1.5 + 2.0 * clamp(cam_alt_m / 1000.0 / WATER_VISIBILITY_KM, 0.0, 1.0);
    }
    return 1.5;
}

// SE's CookTorranceBRDF (terrain_pbr.glh) for a dielectric (F0 0.04, metallic 0, ao 1): x the
// diffuse term's (1 - F) / pi, y the specular term, with SE's specular occlusion (1 - (1 - n.v)^2).
fn se_cook_torrance(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, nv: f32, nl: f32, rough: f32) -> vec2<f32> {
    let r2 = rough * rough;
    let r4 = r2 * r2;
    let r1 = rough + 1.0;
    let rk = r1 * r1 * 0.125;
    let h = normalize(l + v + vec3<f32>(1e-7));
    let vh = clamp(dot(v, h), 0.0, 1.0);
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let dd = nh * nh * (r4 - 1.0) + 1.0;
    let ndf = r4 / max(PI * dd * dd, 1e-10);
    let g = nv / (nv * (1.0 - rk) + rk) * (nl / (nl * (1.0 - rk) + rk));
    let f = 0.04 + 0.96 * pow(1.0 - vh, 5.0);
    let occ = (1.0 - nv) * (1.0 - nv);
    return vec2<f32>((1.0 - f) / PI, ndf * g * f / (4.0 * nv * nl + 0.001) * (1.0 - occ));
}

struct SeaLight {
    // Sum over the lights of their sea-level light on the normal times the diffuse term (before the
    // water's colour) and times the specular term (before SpecBrightWater).
    diff: vec3<f32>,
    spec: vec3<f32>,
};

// Project the directional slope density onto a reflecting facet. Along
// and across wind variances sum to the unresolved mean square slope.
// A small residual accounts for the finite solar disk and short capillary
// waves. Include geometric masking at grazing angles.
fn sun_glint(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, f0: f32, moments: vec4<f32>) -> f32 {
    let ndotl = dot(n, l);
    let ndotv = dot(n, v);
    // The mean shading normal may turn away from the eye before
    // the last reflecting facets leave the pixel. Taper that visible
    // tail over roughly one projected RMS slope. A hard test against
    // zero cuts dark slits in the sun path near the horizon.
    let spread = max(0.0001, 0.8 * sqrt(moments.w));
    if ndotl <= 0.0 || ndotv <= -spread { return 0.0; }
    let visibility = smoothstep(-spread, 0.0, ndotv);
    let h = normalize(l + v + vec3<f32>(1e-7));
    let nh = dot(n, h);
    if nh < 0.28 { return 0.0; }
    let along = moments.xyz - dot(n, moments.xyz) * n;
    let anisotropy = length(along);
    let axis = along / max(0.0001, anisotropy);
    let slope = h / nh - n;
    let x = dot(slope, axis);
    let y2 = max(0.0, dot(slope, slope) - x * x);
    let variance = 0.5 * moments.w * vec2<f32>(1.0 + anisotropy, 1.0 - anisotropy);
    let mahal = x * x / variance.x + y2 / variance.y;
    if mahal > 32.0 { return 0.0; }
    let nh2 = nh * nh;
    let density = exp(-0.5 * mahal) / (2.0 * PI * sqrt(variance.x * variance.y) * nh2 * nh2);
    let root = sqrt(clamp(f0, 0.0, 0.99));
    let f = surface_return((1.0 + root) / (1.0 - root), clamp(dot(v, h), 0.0, 1.0));
    let mu = vec2<f32>(ndotl, max(0.0, ndotv));
    let mask = mu + sqrt(mu * mu + moments.w * (vec2<f32>(1.0) - mu * mu));
    return visibility * density * f / max(0.0001, mask.x * mask.y);
}

// Return unresolved slope variance to the light lobe as a band leaves
// the finite tangent window, or as its waves shrink below a pixel.
fn slope_budget(p: vec2<f32>, fp: f32, drops: f32, turbulence: f32, facets: f32) -> f32 {
    let edge = max(abs(p.x), abs(p.y)) / sea_frame.spans;
    let windows = vec4<f32>(1.0) - smoothstep(vec4<f32>(0.34), vec4<f32>(0.49), edge);
    let filtered = smoothstep(vec4<f32>(3.6, 0.16, 0.048, 0.006), vec4<f32>(24.0, 0.94, 0.32, 0.04), vec4<f32>(fp));
    let visible = windows * (vec4<f32>(1.0) - filtered);
    let resolved = dot(sea_frame.variance.xy, visible.xy * visible.xy) + facets;
    let spectrum = dot(sea_frame.variance, vec4<f32>(1.0));
    let mobile = sea_frame.breaking.w;
    let agitation = min(sea_frame.breaking.z, 38.0);
    let reference = (0.003 + 0.00512 * agitation) * mobile * smoothstep(0.0, 2.0, agitation);
    let capillary = (0.00008 + 0.00010 * min(agitation, 18.0)) * mobile;
    let unrepresented = clamp(reference - spectrum, 0.0, 0.018) * (0.21 + 0.79 * filtered.z);
    let variance = spectrum - resolved + unrepresented + capillary;
    return clamp(variance + 0.0045 * drops * mobile + 0.024 * turbulence, 0.000065, 0.26);
}

struct Glints {
    normal: vec3<f32>,
    moments: vec4<f32>,
};

// Wind patches and current convergence modulate surface roughness. The
// largest scales are locked to the planet, so they also appear in the
// distant terrain pass, even when this is not the nearest ocean.
fn water_fronts(in: VertexOut, fp: f32) -> f32 {
    let planet = &patches[patch_slot];
    let radius = planet.planet.w;
    let seed = planet.proc_params2.y * 595.0;
    let scale = clamp(radius * 0.00085, 96.0, 24000.0);
    let q = normalize(in.body_dir) * (radius / scale) + seed;
    let a = planet_cell(q * 0.25);
    let b = planet_cell(q * 1.1 + vec3<f32>(1.3, -1.9, 0.67) * a);
    let c = planet_cell(q * 3.6 + vec3<f32>(b, a, 1.8 * b - a));
    let broad = (a - 0.5) * 0.30 + (b - 0.5) * 0.32 + (c - 0.5) * 0.21;
    var lanes = 0.0;
    if fp < 0.075 * scale {
        let warp = vec3<f32>(c + a, b - c * 0.74, a - 1.1 * b);
        let eddy = planet_cell(q * 9.0 + 2.9 * warp);
        let line = planet_cell(q * 25.0 + 5.0 * warp + vec3<f32>(eddy * 2.1, c * 2.5, -eddy));
        let finer = planet_cell(q * 72.0 + 13.0 * warp + (1.7 * line + 3.2 * eddy));
        let small = (finer - 0.5) * (1.0 - smoothstep(0.005, 0.016, fp / scale));
        let convergence = 1.0 - smoothstep(0.0, 0.085, abs(eddy + 0.13 * line + 0.16 * small - 0.54));
        let cell = (line - 0.5) * (1.0 - smoothstep(0.014, 0.043, fp / scale));
        lanes = ((eddy - 0.5) * 0.26 + cell * 0.33 + small * 0.39 - convergence * 0.13)
            * (1.0 - smoothstep(0.016, 0.075, fp / scale));
    }
    return clamp(broad + lanes, -0.72, 0.62) * (1.0 - smoothstep(0.08, 0.54, fp / scale));
}

fn aerial_light(in: VertexOut, normal: vec3<f32>, moments: vec4<f32>,
    ice: f32, detail: f32, live: bool) -> Glints {
    var out = Glints(normal, moments);
    if moments.w <= 0.0 || ice > 0.995 || in.cam_alt < 2.0 { return out; }
    let fp = g_footprint_m;
    let dry = 1.0 - ice;
    let air = smoothstep(25.0, 285.0, in.cam_alt) * dry;
    var mean = moments.w;
    var axis = moments.xyz;
    if live && (sea_frame.outer.w > 0.0 || sea_frame.outer.z > 0.0) {
        let r = water_xy(metre_offset(in));
        let u = sea_frame.outer;
        let a = max(abs(r.x), abs(r.y));
        let local = u.w * dry * (1.0 - smoothstep(8000.0, 68000.0, a));
        if local > 0.0 {
            let heading = sea_frame.axis_x.xyz * sea_frame.wind.x + sea_frame.axis_y.xyz * sea_frame.wind.y;
            let spread = 0.245 * smoothstep(0.5, 8.0, sea_frame.breaking.z);
            let replace = local * (1.0 - detail);
            mean = mix(mean, slope_budget(vec2<f32>(9000.0), fp, sea_frame.drift.w, 0.0, 0.0), replace);
            axis = mix(axis, heading * spread, replace);
        }
        let range = u.z * dry * (1.0 - smoothstep(0.014, 0.061, a * sea_frame.ice_origin.w));
        if range > 0.0 && a < u.x * 0.49 {
            // A metre of camera motion must not shift the phases. Follow
            // the same body locked sample origins as the compute pass.
            var t = smoothstep(vec2<f32>(0.34), vec2<f32>(0.49), vec2<f32>(a) / sea_frame.spans.xy);
            t.y = mix(t.y, 1.0, smoothstep(0.16, 0.94, fp));
            let need = mix(vec2<f32>(1.0), t, vec2<f32>(detail));
            let st = max(abs(r.x), abs(r.y)) / u.xy;
            let edge = 1.0 - smoothstep(vec2<f32>(0.34), vec2<f32>(0.49), st);
            let resolve = 1.0 - smoothstep(vec2<f32>(15.0, 1.1), vec2<f32>(75.0, 4.1), vec2<f32>(fp));
            let blend = need * range * edge * resolve;
            var gradient = vec2<f32>(0.0);
            if blend.x > 0.001 {
                let uv = (r - sea_frame.lattice.xy) / u.x + 0.5;
                gradient += textureSampleLevel(ocean_grid, cloud_map_smp, uv, 12, 0.0).xy * blend.x;
            }
            if blend.y > 0.001 {
                let uv = (r - sea_frame.lattice.zw) / u.y + 0.5;
                gradient += textureSampleLevel(ocean_grid, cloud_map_smp, uv, 12, 0.0).zw * blend.y;
            }
            // Short crests between the two windows are still larger than
            // a pixel on approach. Sample the planet in metres and filter
            // their variance smoothly. Weight towards the local wind.
            let mid = smoothstep(145.0, 460.0, a) * (1.0 - smoothstep(8.0, 42.0, fp));
            if mid > 0.001 {
                let point = normalize(in.body_dir) * patches[patch_slot].planet.w;
                let key = point / 93.0;
                let bend = vec3<f32>(planet_cell(key), planet_cell(key + 123.5), planet_cell(key - 328.2)) - 0.5;
                let q = point / 17.4 + 1.2 * bend;
                let ripples = vec2<f32>(planet_cell(q), planet_cell(q + 379.0)) - 0.5;
                let along = dot(sea_frame.wind.xy, ripples);
                let eased = mid * range * (1.0 - smoothstep(0.36, 0.49, a / u.x));
                gradient += (ripples + 0.35 * along * sea_frame.wind.xy)
                    * (0.27 * min(0.32, sea_frame.scale.y) * eased);
            }
            out.normal = normalize(normal - sea_frame.axis_x.xyz * gradient.x - sea_frame.axis_y.xyz * gradient.y);
            let transfer = dot(sea_frame.variance.xy * vec2<f32>(0.36, 0.50), blend * blend);
            mean = max(mean - transfer, mean * 0.48);
        }
    }
    if air > 0.001 {
        mean *= 1.0 + air * water_fronts(in, fp);
    }
    out.moments = vec4<f32>(axis, max(0.000065, mean));
    return out;
}

// SE's sea lighting (planet.glsl:1032-1213, water.glsl:475-599): every light's Cook-Torrance terms on
// the surface normal `n` (RoughnessWater) times its light at sea level on it, in the surface's units
// (x hdrPlanetSurfaceBright, SurfParams5.x).
fn sea_light(s: Surf, n: vec3<f32>, v: vec3<f32>, rough: f32, f0: f32, moments: vec4<f32>) -> SeaLight {
    let planet = &patches[patch_slot];
    var o: SeaLight;
    o.diff = vec3<f32>(0.0);
    o.spec = vec3<f32>(0.0);
    let nv = clamp(dot(n, v), 0.0, 1.0);
    for (var i = 0; i < 4; i++) {
        var l = normalize(lit[planet.slot].sun_dir.xyz);
        var sun = s.sun_at_ground;
        if i > 0 {
            if lit[planet.slot].light_dir[i - 1].w < 0.5 {
                break;
            }
            l = normalize(lit[planet.slot].light_dir[i - 1].xyz);
            sun = s.sun_x[i - 1];
        }
        let nl = clamp(dot(n, l), 0.0, 1.0);
        let e = sun * (planet.atm_flags.y * nl);
        if moments.w > 0.0 {
            o.diff += e * ((1.0 - f0) / PI);
            o.spec += e * sun_glint(n, v, l, f0, moments);
        } else {
            let ct = se_cook_torrance(n, v, l, nv, nl, rough);
            o.diff += e * ct.x;
            o.spec += e * (ct.y * f0 / 0.04);
        }
    }
    return o;
}

// SE's waterFogAccum (planet.glsl:959, 1157-1159, 1245) before the water's colour: AmbientColor plus
// each light's direct light on level ground and sky irradiance, at hdrWaterSurfaceBright.
fn water_fog_light(s: Surf) -> vec3<f32> {
    let planet = &patches[patch_slot];
    return (vec3<f32>(lit[planet.slot].levels.x) + s.e_direct / planet.atm_flags.y + (s.e_water - s.e_direct_free) / PI) * WATER_SURFACE_BRIGHT;
}

// SE's ambSeaAccum light (planet.glsl:1026, 1132-1144, 1213): AmbientColor plus each light's day
// ambient and sky irradiance (at hdrAtmoIllumBright 1), `amb_k` x AmbientColor (water.glsl tints
// the AmbientColor by the water's colour twice).
fn water_amb_light(s: Surf, amb_k: vec3<f32>) -> vec3<f32> {
    let planet = &patches[patch_slot];
    return lit[planet.slot].levels.x * amb_k + (s.e_level - s.e_direct_free - vec3<f32>(lit[planet.slot].levels.x * planet.atm_flags.y)) / PI;
}

// Optical path through the moving surface. The mask on a mapped world
// still owns lakes above the tidal shelf and distant coastlines.
fn fluid_floor(in: VertexOut) -> f32 {
    var level = 0.0;
    if local_sea() { level = tidal_level(in.body_dir); }
    return chart_floor(in, level);
}

fn chart_floor(in: VertexOut, level: f32) -> f32 {
    // Where the chart weight is zero, keep the full precision bed and
    // skip the perturbed normal lookup on a close water fragment.
    if (local_sea() || abs(level) > 0.0) && g_footprint_m <= 0.55 { return in.height; }
    let c = shore_code(in);
    let encoded = select(in.height, SHORE_CODE_M * atanh(clamp(c, -0.999, 0.999)), abs(c) < 0.95);
    // The map resolves smaller features on distant tiles. Within a few
    // metres the 8 bit shore code instead terraced the swash into strips.
    let planet = &patches[patch_slot];
    let coarse = smoothstep(8.0, 64.0, planet.soil_tile.z);
    // The authored 8 bit shoreline code resolves detail around *mean*
    // level. It cannot resolve a high tide on a nearly level plain (at
    // +10 m one code step is already 22 cm). Use the same full precision
    // bed as the hull and sea geometry before that quantisation dominates.
    var share = coarse;
    if planet.rect_water.w < 0.5 {
        share *= 1.0 - smoothstep(1.0, 5.0, abs(level));
    }
    // At a sub-metre footprint the resolved triangles carry more depth
    // precision than the 8 bit chart. Fade out the saturated part of that
    // chart before its inverse mapping becomes numerically steep.
    if local_sea() || abs(level) > 0.0 {
        share *= smoothstep(0.55, 3.5, g_footprint_m)
            * (1.0 - smoothstep(0.83, 0.95, abs(c)));
    }
    return mix(in.height, encoded, share);
}

// This limit protects *elevated* mapped lakes. There is no corresponding
// lower limit. Switching back to an atlas on the deep side of the shelf
// gave coastal water a second contour at 9 to 12 metres below sea level.
fn resolved_coast(h: f32) -> f32 {
    return shelf_share(h, sea_frame.tide.zw);
}

fn shelf_share(h: f32, shelf: vec2<f32>) -> f32 {
    return (1.0 - smoothstep(shelf.x - 3.0, shelf.x, h))
        * shelf.y * (1.0 - smoothstep(4.0, 45.0, g_footprint_m));
}

fn camera_port(h: f32, ray: vec3<f32>) -> vec2<f32> {
    if sea_frame.lens.w <= 0.0 { return vec2<f32>(h, 0.0); }
    let cosine = -(view.view_from_world * vec4<f32>(ray, 0.0)).z;
    return port_hit(h, sea_frame.lens, ray, cosine, sea_frame.adjust.xy, sea_frame.axis_x.xyz,
        sea_frame.axis_y.xyz, ocean_grid, cloud_map_smp, sea_frame.spans.zw);
}

// The curve gives surface saturation from preceding tides on this bank.
// No extra specular return. Water reflecting in a pool or leaving a slick
// belongs to the solver and its coverage must not include this stain.
fn residual_moisture(h: f32, fp: f32) -> f32 {
    let q = sea_frame.beach[0];
    let fringe = q.x;
    let blur = max(0.5 * fp, 0.65 * fringe);
    if q.z <= 0.0 || h >= q.w + fringe + blur { return 0.0; }
    let low = sea_frame.beach[1];
    let high = sea_frame.beach[2];
    let lo = vec4<f32>(0.0, low.xyz);
    let hi = vec4<f32>(low.w, high.xyz);
    let elevation = vec4<f32>(h - fringe);
    // Smooth the upper wetting limit. Interpolate the age between
    // consecutive heights, including the fixed head of a slack tide.
    let a = clamp((low + blur - elevation) / (low - lo + 2.0 * blur), vec4<f32>(0.0), vec4<f32>(1.0));
    let b = clamp((high + blur - elevation) / (high - hi + 2.0 * blur), vec4<f32>(0.0), vec4<f32>(1.0));
    return dot(a + b, vec4<f32>(0.125)) * q.z;
}

fn se_ground_water(in: VertexOut, s: Surf, col: vec3<f32>, up: vec3<f32>, v: vec3<f32>, e: f32) -> vec3<f32> {
    let planet = &patches[patch_slot];
    let a = lit[planet.slot].levels.w * lit[planet.slot].levels.w;
    let mapped = planet.rect_water.w > 0.5;
    let metres = length(in.world_pos) * planet.planet.w / max(in.centre.w, 1e-30);
    let d = metres * 0.001;
    let chart = coast_chart(in.body_dir);
    let floor_m = chart_floor(in, chart.x);
    let live = local_sea();
    var wm = clamp(s.water, 0.0, 1.0);
    var lake = max(0.0, wm - 0.18);
    let remote_ice = distant_ice(in, up);
    var sea = polar_tint(planet.ocean_sea.rgb, remote_ice);
    var absorption = planet.water_fog.rgb * 0.001;
    var level = chart.x;
    var c = col;
    var detail = 0.0;
    var caustic = 1.0;
    if chart.z > 0.0 {
        if live {
            detail = sea_frame.key.z * (1.0 - smoothstep(3000.0, 14000.0, metres));
            sea = mix(sea, liquid_colour(), detail);
            absorption = mix(absorption, sea_frame.extinction.xyz, detail);
        }
        let moving = detail > 0.0 && floor_m < chart.y + 2.0 && floor_m > -80.0 && s.tile_sea > 0.001;
        var p = vec2<f32>(0.0);
        if moving {
            p = water_xy(metre_offset(in));
            level = swell_field(p, floor_m, level).x;
        }
        // Filter one pixel of signed depth. A procedural sea has no
        // other coast. Only mapped bodies retain elevated charted lakes.
        // Resolve before lighting the wet sand and caustics as well.
        let edge = max(0.012, 0.68 * fwidth(level - floor_m));
        let resolved = select(chart.z, shelf_share(floor_m, chart.yz), mapped);
        wm = mix(wm, smoothstep(-edge, edge, level - floor_m) * s.tile_sea, resolved);
        lake *= 1.0 - resolved;
        if moving {
            let beach = 1.0 - smoothstep(sea_frame.tide.z - 3.0, sea_frame.tide.z, floor_m);
            let damp = (1.0 - smoothstep(0.0, 0.12 + 0.36 * sea_frame.north.w,
                floor_m - max(level, sea_frame.east.w))) * beach * detail * a * s.tile_sea;
            let wetness = max(shoreline(p).z * a * detail * s.tile_sea, damp);
            // Grain size and beach colour depend on the local minerals
            // and on how much weathering the breaker zone can sustain.
            // Keep cliffs, snow, towns and steep fragments of the parent rock.
            let steep = max(0.0, 1.0 - dot(normalize(in.world_normal.xyz), up));
            let shore_zone = 1.0 - smoothstep(0.8, 4.8 + min(1.8, sea_frame.north.w), abs(floor_m - sea_frame.east.w));
            let wear = shore_zone * (1.0 - smoothstep(0.013, 0.09, steep)) * detail * s.tile_sea * a
                * (1.0 - smoothstep(0.01, 0.16, in.world_normal.w)) * (1.0 - sea_frame.optical.y)
                * (1.0 - clamp(s.city, 0.0, 1.0)) * (1.0 - smoothstep(0.7, 5.0, g_footprint_m));
            if wear > 0.001 {
                let anchor = metre_offset(in) + sea_frame.origin.xyz;
                let strata = foam_cell(anchor * 0.125 + 12.7);
                let coarse = foam_cell(anchor * 2.0 + strata);
                var grains = 0.5;
                if g_footprint_m < 0.036 {
                    grains = mix(foam_cell(anchor * 128.0), 0.5, smoothstep(0.002, 0.036, g_footprint_m));
                }
                let silt = clamp(sea_frame.optical.z * 1.7 + 0.14 * (1.0 - strata), 0.0, 1.0);
                let sand = mix(vec3<f32>(0.65, 0.53, 0.365), vec3<f32>(0.17, 0.132, 0.085), silt);
                let mineral = c * vec3<f32>(1.13, 0.88, 0.77);
                let worn = mix(mineral, sand * s.e_level / PI, 0.68 * sea_frame.optical.w);
                let sediment = (0.86 + 0.13 * strata + 0.13 * coarse + 0.30 * (grains - 0.5)) * worn;
                let exposed = smoothstep(0.18, 0.58, 0.68 * strata + 0.32 * coarse + 0.12);
                c = mix(c, sediment, 0.93 * exposed * wear);
            }
            var stain = 0.0;
            if wm < 1.0 && sea_frame.beach[0].z > 0.0 && floor_m < chart.x + sea_frame.beach[0].w + 2.0 {
                let pores = residual_moisture(floor_m - chart.x, edge);
                let sediment = (1.0 - smoothstep(0.006, 0.09, steep))
                    * (1.0 - smoothstep(0.01, 0.16, in.world_normal.w)) * (1.0 - clamp(s.city, 0.0, 1.0));
                stain = pores * sediment * beach * detail * a * s.tile_sea
                    * (1.0 - smoothstep(0.8, 7.0, g_footprint_m));
            }
            c *= 1.0 - max(0.43 * wetness, stain) * (1.0 - wm);
            if wetness > 0.01 && wm < 0.98 {
                let sheet = sea_light(s, up, v, 0.38, 0.04, vec4<f32>(0.0));
                c += (sheet.spec * 0.24 + s.e_level * (0.013 * pow(1.0 - clamp(dot(v, up), 0.0, 1.0), 4.0)))
                    * wetness * (1.0 - wm);
            }
            if wm > 0.0 && g_footprint_m < 0.30 {
                let l = normalize(lit[planet.slot].sun_dir.xyz);
                let illum = s.cloud_trans * smoothstep(0.0, 0.6, dot(up, l)) * (1.0 - sea_frame.optical.y);
                caustic = mix(1.0, light_caustic(p, level - floor_m, g_footprint_m), illum * wm * detail);
            }
        }
    }
    // Expose the final terrain pass coverage independently of colour,
    // transmission or the substrate. Red = dry, blue = flooded.
    if sea_frame.caps.z > 1.5 { return vec3<f32>(1.0 - wm, 0.0, wm); }
    let depth = max(0.0, level - floor_m);
    var path = metres * clamp(depth / max(e + depth, 0.0001), 0.0, 1.0);
    if e < 0.0 {
        path = metres * clamp(-e / max(floor_m - level - e, 0.0001), 0.0, 1.0);
    }
    // The geodetic water atlas can also mark high altitude lakes and rivers.
    if mapped && floor_m > 0.0 { path += 70.0 * lake; }
    if live && sea_frame.axis_y.w > 0.5 && e < 0.0 {
        // The common camera pass handles the return path, as it does for
        // props. Here attenuate only the sunlight reaching the bottom.
        return c * exp(-depth * sea_frame.extinction.xyz * a) * caustic;
    }
    let att = exp(-min(vec3<f32>(80.0), (depth + path) * a * absorption));
    let fog = sea * water_fog_light(s);
    let fog_mix = select(wm, 1.0, e < 0.0 && !mapped);
    c = mix(c, c * (att * caustic) + fog * (vec3<f32>(1.0) - att), fog_mix);
    // Distant coverage and the resolved surface share the same fade.
    let af = wm * a * clamp(d * water_fade_z(in.cam_alt) - 1.0, 0.0, 1.0);
    if af > 0.0 {
        let index = select(1.334, planet.liquid.x, planet.liquid.x > 1.0);
        let normal_reflection = (index - 1.0) / (index + 1.0);
        let fr = normal_reflection * normal_reflection;
        let fres = clamp(fr + water_horizon_opacity(in.cam_alt) * (1.0 - fr) * pow(1.0 - min(1.0, abs(dot(v, up))), 4.0), 0.0, 1.0);
        let opacity = 1.0 - clamp(exp(-(depth + path) * a * planet.water_fog.a * 0.001), 0.0, 1.0);
        let op = clamp(opacity + fres, 0.0, 1.0) * af;
        let base_rough = select(planet.params.w, planet.liquid.w, planet.liquid.x > 1.0);
        let r = mix(base_rough, 0.60, remote_ice);
        let sigma2 = select(0.0, max(0.00012, 3.7 * r * r * r * r), planet.liquid.x > 1.0);
        let air = aerial_light(in, up, vec4<f32>(0.0, 0.0, 0.0, sigma2), remote_ice, 0.0, live);
        let sl = sea_light(s, air.normal, v, r, fr, air.moments);
        let flat = sea * (sl.diff + water_amb_light(s, vec3<f32>(1.0)));
        c = c * (1.0 - op) + flat * op + sl.spec * (planet.params.y * a * af * (1.0 - 0.91 * remote_ice));
    }
    return c;
}

// Cook-Torrance GGX for a dielectric (F0 0.04), times n.l.
fn ground_spec(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, a_in: f32) -> f32 {
    // Unlit side: nothing, and no 0/0 from the visibility term (a NaN blackens the whole pixel).
    let nl = dot(n, l);
    if nl <= 0.0 {
        return 0.0;
    }
    let a = max(a_in, 0.01);
    let nv = max(dot(n, v), 1e-3);
    let hv = normalize(v + l);
    let nh = max(dot(n, hv), 0.0);
    let a2 = max(a * a, 1e-4);
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let ndf = a2 / (PI * dd * dd);
    let fh = 0.04 + 0.96 * pow(1.0 - max(dot(hv, v), 0.0), 5.0);
    let kg = a * 0.5;
    let vis = 1.0 / ((nl * (1.0 - kg) + kg) * (nv * (1.0 - kg) + kg));
    return ndf * fh * vis * 0.25 * nl;
}

struct Surf {
    col: vec3<f32>,
    cloud_trans: f32,
    // Sun light at sea level (after the atmosphere) and the irradiance of a level surface there.
    sun_at_ground: vec3<f32>,
    e_level: vec3<f32>,
    // Star light above the atmosphere (after eclipses), in the tables' scale.
    e_sun: vec3<f32>,
    // Water cover from the water map (or from the height on bodies without one).
    water: f32,
    // How much of SE's sea a collision leaves drawn here (1 untouched; the 3D sea fades by it: `water_fragment`).
    tile_sea: f32,
    melt: f32,
    // Direct and sky light for water fog, including moonlight.
    e_water: vec3<f32>,
    // Of `e_water`, the stars' direct light (SE's sunLightHorShadow x NdotLSC), with a ship's shadow in it.
    e_direct: vec3<f32>,
    // Without a ship's shadow. Subtracted from e_level and e_water to isolate sky light.
    e_direct_free: vec3<f32>,
    // The further stars' light at the ground (as `sun_at_ground`), for the sea's glint.
    sun_x: array<vec3<f32>, 3>,
    // One twilight fade for night maps, settlements and street lights.
    night: f32,
    // A generated planet's civilization: its towns' density here.
    city: f32,
    // The street lamps' share of a town's night light here (1 off the towns and from afar).
    lamp: f32,
};

// SE's planetary sphere shadow (planet.glsl:1087-1095): a point `height` m up is lit until the star
// (at `mu` = cos of its zenith angle) sets below the point's own horizon, with a sharp edge, so
// peaks and crater rims catch the light past the terminator.
fn horizon_shadow(height: f32, mu: f32) -> f32 {
    let planet = &patches[patch_slot];
    return horizon_shadow_at(planet.planet.w, height, mu);
}

// The ground's colour lit at `pos_km` (no water, clouds or haze yet).
// The crowns' spacing the ground draws past the trees' range (m), and how much the forest floor
// darkens under the trees (the shade of their crowns).
const CANOPY_M: f32 = 14.0;
const FLOOR_DARK: f32 = 0.45;

// 1 inside the 3D street objects' range round the camera (the light record's `glow_atmo.w`: 0 where the
// scatter draws none; scatter.wesl `cull_street`), 0 past it: the ground then leaves the cars and lamp
// heads to them.
fn street_near(in: VertexOut) -> f32 {
    let planet = &patches[patch_slot];
    let r = lit[planet.slot].glow_atmo.w;
    if r <= 0.0 {
        return 0.0;
    }
    let d = length(in.world_pos) * planet.planet.w / max(in.centre.w, 1e-30);
    return 1.0 - smoothstep(0.85 * r, r, d);
}

// Irradiance and shadows are shared by the opaque terrain and transparent
// liquid. The latter does not need soil, civilization, lava or snow shading.
fn illuminate(in: VertexOut, ns: vec3<f32>, up: vec3<f32>, l: vec3<f32>,
    pos_km: vec3<f32>, albedo: vec3<f32>) -> Surf {
    let planet = &patches[patch_slot];
    let has_atm = lit[planet.slot].flags.x > 0.5;
    let p_rel = (in.world_pos - in.centre.xyz) / max(in.centre.w, 1e-30);
    let bdir = normalize(in.body_dir);
    let clouds = cloud_shadow(bdir, (length(p_rel) - 1.0) * planet.planet.w);
    // Narrow ring shadows shade the ground without switching on strips of
    // streetlights in daylight. Keep the same eclipse factor as point_light_at.
    let visible = eclipse_light(lit[planet.slot].eclipse[0], p_rel, l);
    let shadow = visible * ring_shadow(p_rel, l) * clouds;
    let sun = lit[planet.slot].sun_color.rgb * lit[planet.slot].sun_dir.w * shadow;
    let e_sun = sun * planet.atm_flags.y;

    // Sun light reaching the surface (reddened through the atmosphere) and sky light.
    let terminator = horizon_shadow(in.height, dot(up, l));
    var s: Surf;
    s.cloud_trans = clouds;
    s.e_sun = e_sun;
    s.sun_at_ground = sun * terminator;
    // A ship's shadow (ground_light.wesl `ship_shade_at`): the share of the star's direct light that reaches the pixel past the
    // ship, as the direct term's own visibility (`atm_received`'s `sun_vis`; the airless path's direct term times
    // it), so the sky light keeps its own value; and the same share of the direct light everything after reads (the Hapke
    // term, the water, the sheen, the glints). The water's sky calculation keeps all of it. Only while a
    // ship casts (one uniform branch): otherwise the old calls, untouched. The pixel's place from the camera in metres.
    let ship = cloud_sh.shade.live.x != 0u;
    var ship_vis = 1.0;
    if ship {
        ship_vis = ship_shade_at(cloud_sh.shade, ship_moments, cloud_map_smp, in.world_pos * (planet.planet.w / max(in.centre.w, 1e-30)));
    }
    if has_atm {
        let light = atm_surface_light(planet.atm, transmittance_tex, irradiance_tex, atm_smp, pos_km, l);
        s.col = albedo / PI * atm_received(light, ns, l, e_sun, ship_vis);
        s.sun_at_ground = sun * light.direct;
        s.e_level = atm_received(light, up, l, e_sun, 1.0);
    } else {
        // Same radiometric scale as the atmosphere path (albedo / pi * irradiance).
        s.col = albedo / PI * max(dot(ns, l), 0.0) * terminator * sun * planet.atm_flags.y;
        if ship {
            s.col *= ship_vis;
        }
        s.e_level = max(dot(up, l), 0.0) * terminator * e_sun;
    }
    let sun_free = s.sun_at_ground;
    if ship {
        s.sun_at_ground *= ship_vis;
    }
    s.e_water = s.e_level;
    s.night = city_night(dot(up, l), lit[planet.slot].sun_dir.w * visible.x);
    s.e_direct = s.sun_at_ground * (planet.atm_flags.y * max(dot(up, l), 0.0));
    s.e_direct_free = s.e_direct;
    if ship {
        s.e_direct_free = sun_free * (planet.atm_flags.y * max(dot(up, l), 0.0));
    }
    s.sun_x = array<vec3<f32>, 3>(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0));
    // SE's Hapke BRDF (terrain_pbr.glh) on the direct light: Lommel-Seeliger with the opposition
    // surge (SpotBright over SpotWidth, and the coherent-backscatter spot), mixed in by `Hapke`.
    if planet.modulate.w > 0.0 {
        let v = normalize(-in.world_pos);
        let nl = max(dot(ns, l), 0.0);
        let nv = max(dot(ns, v), 0.0);
        let vl = clamp(dot(v, l), -0.999, 1.0);
        let t = sqrt((1.0 - vl) / (1.0 + vl));
        let k = 1.0 + planet.hapke.x / (1.0 + t * planet.hapke.y) + planet.hapke.z / (1.0 + t * planet.hapke.w);
        let h = mix(1.0, k / (nl + nv + 0.001), planet.modulate.w);
        s.col += albedo / PI * s.sun_at_ground * planet.atm_flags.y * nl * (h - 1.0);
    }
    // SE's day ambient (`DayAmbient`) on the day side, at the ambient's share of the light.
    let day = e_sun * (PI * ATM_AMBIENT_SCALE * planet.atm_flags.w * max(dot(up, l), 0.0));
    s.col += albedo / PI * day;
    s.e_level += day;
    // The further stars: their direct light (with the Hapke term), sky light and day ambient,
    // shadowed by the rings and eclipses on their own paths (planet.glsl:1032-1131).
    for (var i = 0; i < 3; i++) {
        if lit[planet.slot].light_dir[i].w < 0.5 {
            break;
        }
        let lx = normalize(lit[planet.slot].light_dir[i].xyz);
        let visible_x = eclipse_light(lit[planet.slot].eclipse[i + 1], p_rel, lx);
        let sun_x = lit[planet.slot].light_color[i].rgb * (visible_x * ring_shadow(p_rel, lx));
        s.night = min(s.night, city_night(dot(up, lx), lit[planet.slot].light_color[i].w * visible_x.x));
        let e_x = sun_x * planet.atm_flags.y;
        let term_x = horizon_shadow(in.height, dot(up, lx));
        var ground_x = sun_x * term_x;
        var level_x: vec3<f32>;
        if has_atm {
            let light = atm_surface_light(planet.atm, transmittance_tex, irradiance_tex, atm_smp, pos_km, lx);
            s.col += albedo / PI * atm_received(light, ns, lx, e_x, 1.0);
            level_x = atm_received(light, up, lx, e_x, 1.0);
            ground_x = sun_x * light.direct;
        } else {
            s.col += albedo / PI * max(dot(ns, lx), 0.0) * term_x * e_x;
            level_x = max(dot(up, lx), 0.0) * term_x * e_x;
        }
        s.e_level += level_x;
        s.e_water += level_x;
        s.e_direct += ground_x * (planet.atm_flags.y * max(dot(up, lx), 0.0));
        s.e_direct_free += ground_x * (planet.atm_flags.y * max(dot(up, lx), 0.0));
        s.sun_x[i] = ground_x;
        if planet.modulate.w > 0.0 {
            let v = normalize(-in.world_pos);
            let nl = max(dot(ns, lx), 0.0);
            let nv = max(dot(ns, v), 0.0);
            let vl = clamp(dot(v, lx), -0.999, 1.0);
            let t = sqrt((1.0 - vl) / (1.0 + vl));
            let k = 1.0 + planet.hapke.x / (1.0 + t * planet.hapke.y) + planet.hapke.z / (1.0 + t * planet.hapke.w);
            s.col += albedo / PI * ground_x * planet.atm_flags.y * nl * (mix(1.0, k / (nl + nv + 0.001), planet.modulate.w) - 1.0);
        }
        let day_x = e_x * (PI * ATM_AMBIENT_SCALE * planet.atm_flags.w * max(dot(up, lx), 0.0));
        s.col += albedo / PI * day_x;
        s.e_level += day_x;
    }
    s.e_level += vec3<f32>(lit[planet.slot].levels.x * planet.atm_flags.y);
    return s;
}

fn water_mask(in: VertexOut, light: Surf, sg: SurfGround, mapped_water: f32) -> Surf {
    let planet = &patches[patch_slot];
    var s = light;
    s.water = 0.0;
    if planet.ocean_sea.w > 0.5 {
        // SE's `step(height, seaLevel)` on the height tile, per pixel and anti-aliased over one:
        // the mesh's interpolated height would put water on dry beaches in triangles.
        let c = shore_code(in);
        s.water = clamp(0.5 - c / max(fwidth(c), 1e-4), 0.0, 1.0);
        if planet.rect_water.w > 0.5 {
            s.water = mapped_water;
        }
    }
    // Throw: where the collision changed the ground, its tile decides where SE's sea is (shown where the simulation's
    // liquid is, hidden where it dried the place: a dry crater shows no sea, its own liquid drawn above), faded over the
    // texels between as the 3D sea is.
    s.tile_sea = sg.sea;
    s.melt = sg.melt;
    if sg.weight > 0.0 {
        s.water *= sg.sea;
    }
    return s;
}

fn lit_sea(in: VertexOut, up: vec3<f32>, l: vec3<f32>) -> Surf {
    let planet = &patches[patch_slot];
    var mapped_water = 0.0;
    if planet.rect_water.w > 0.5 {
        mapped_water = textureSample(water_tex, water_smp, tile_uv(planet.rect_water, in.uv)).r;
    }
    let light = illuminate(in, up, up, l, table_pos(up, 0.0), vec3<f32>(0.0));
    return water_mask(in, light, surf_ground(in, up), mapped_water);
}

fn lit_ground(in: VertexOut, n_se: vec3<f32>, up: vec3<f32>, l: vec3<f32>, pos_km: vec3<f32>) -> Surf {
    let planet = &patches[patch_slot];
    // Throw: what a collision did here (the same `n` everywhere it did nothing).
    let sg = surf_ground(in, n_se);
    let n = sg.n;
    let p_rel = (in.world_pos - in.centre.xyz) / max(in.centre.w, 1e-30);
    let bdir = normalize(in.body_dir);

    var albedo = planet.base_color.rgb;
    var emission = vec3<f32>(0.0);
    // The pixel's footprint on the unit sphere, for SE's terrain colour noise.
    let fp = max(length(fwidth(bdir)), 1e-9);
    g_sun_body = normalize(vec3<f32>(dot(in.axis_x, l), dot(in.axis_y, l), dot(in.axis_z, l)) + vec3<f32>(1e-12));
    let slope = 1.0 - clamp(dot(n, up), 0.0, 1.0);
    // Biome colour for procedural worlds, biome detail for textured ones.
    let textured = planet.rect_color.w > 0.5;
    let range_m = length(in.world_pos) * planet.planet.w / max(in.centre.w, 1e-30);
    var mapped_water = 0.0;
    if planet.rect_water.w > 0.5 {
        mapped_water = textureSample(water_tex, water_smp, tile_uv(planet.rect_water, in.uv)).r;
    }
    // A mapped bed has both the actual albedo and detailed soil. Deep
    // under the waves, remove the extra terrestrial biome multiplier
    // (including its rock relief). Blend back across the full tidal and
    // swash fringe, wet mask edge, soil range and ShowWater transition.
    // Generated beds need their procedural colour over the entire range.
    var mapped_bed = 0.0;
    if textured && biomes.flags.y > 0.5 && !special_surface()
        && planet.ocean_sea.w > 0.5 && local_sea() && in.height < -0.1 {
        let safety = 0.32 + 1.25 * sea_frame.north.w;
        let submergence = min(0.0, tidal_level(bdir)) - max(in.height, fluid_floor(in));
        // A coastal mask texel can be only half wet, even over several
        // metres of water. Use the resolved bed inside the same envelope
        // as se_ground_water. Keep uncertain coarse tiles at full detail.
        let resolved = sea_frame.key.z * resolved_coast(in.height);
        mapped_bed = smoothstep(safety, safety + 0.85, submergence)
            * max(resolved, smoothstep(0.93, 0.998, mapped_water))
            * smoothstep(0.95, 1.0, lit[planet.slot].levels.w)
            * (1.0 - smoothstep(850.0, 1600.0, range_m));
    }
    var biome = vec3<f32>(1.0);
    // The sample layers' relief turns the normal (body axes to world through the node frame).
    var nb = n;
    var sample_rough = 1.0;
    var sample_k = 0.0;
    var forest = 0.0;
    var fertile = 0.0;
    var native = 0.0;
    if biomes.flags.x > 0.5 && mapped_bed < 0.999 {
        let b = biome_albedo(bdir, in.height, slope, !textured, fp);
        biome = b.col;
        forest = b.forest;
        fertile = b.fertile;
        if planet.lava.x == 2.0 { native = b.lava; }
        // SE's ColorVary (tg_terra_color.glsl:82-158): the colour darkens towards it over
        // planet-wide patches, `mix(colorVary, 1, albedoVary)`, albedoVary = 1 - 0.5 Fbm of the
        // point distorted by 1.3 Fbm3D((point + Randomize) 0.07), cubed and smoothstepped.
        if biomes.color_vary.w > 0.5 && b.vary >= 0.0 {
            biome *= mix(biomes.color_vary.xyz, vec3<f32>(1.0), b.vary);
        }
        if b.vary >= 0.0 {
            biome = mix(biome * b.dark, vec3<f32>(1.0), b.white);
        }
        let g = in.axis_x * b.grad.x + in.axis_y * b.grad.y + in.axis_z * b.grad.z;
        nb = normalize(n - (g - n * dot(g, n)));
        sample_rough = b.rough;
        sample_k = b.k;
        if mapped_bed > 0.0 {
            biome = mix(biome, vec3<f32>(1.0), mapped_bed);
            nb = normalize(mix(nb, n, mapped_bed));
            sample_k *= 1.0 - mapped_bed;
        }
    }
    // SE's ice glint (AICE): SpecBrightIce times the colour map's alpha, the ice mask.
    var ice = 0.0;
    var map_rgb = vec3<f32>(0.0);
    if textured {
        // SE tints the colour map by the catalog's ModulateColor (Mars, Venus, Titan).
        let c = textureSample(color_tex, color_smp, tile_uv(planet.rect_color, in.uv));
        map_rgb = c.rgb;
        albedo = c.rgb * planet.modulate.rgb;
        ice = planet.ice.x * planet.ice.z * c.a;
        // Below the texture's resolution, steep faces shed their snow or soil: show rock.
        let steep = smoothstep(0.18, 0.45, slope);
        let rock = vec3<f32>(0.11, 0.10, 0.09) + albedo * 0.25;
        albedo = mix(albedo, rock, steep * 0.85);
    }
    // The soils are matched to the map's own colour: the biome textures' brightness below would
    // swap them in patches (stones over a sand sea).
    let soil_ground = albedo;
    if textured {
        // The colour map carries the hue; the biome textures add relief in brightness.
        albedo *= clamp(luma(biome), 0.0, 3.0);
    } else if planet.proc_params2.z > 0.5 {
        if special_surface() && biomes.giant[1].y > 0.5 {
            albedo = gas_giant_albedo(bdir, GiantParams(biomes.giant_palette, biomes.giant));
        } else if biomes.flags.x > 0.5 && planet.proc_params.x < 5.5 {
            albedo = biome;
        } else {
            albedo = proc_albedo(bdir, in.height, slope, g_footprint_m);
        }
    }
    // Thermal emission, by the unshadowed star (the heating is from its light at the surface).
    // SE's SelfEmissionBright scales it (SurfParams4.w), EnableSelfEmission off drops it.
    if (planet.thermal.x > 0.45 || planet.thermal.z > 0.04 || lit[planet.slot].heat.x > 0.0) && lit[planet.slot].levels.z > 0.0 {
        let glow = thermal_emission(bdir, in.height, dot(up, l), lit[planet.slot].sun_color.rgb * lit[planet.slot].sun_dir.w * planet.atm_flags.y);
        emission = glow.rgb * lit[planet.slot].levels.z;
        native = max(native, glow.w);
    }
    // The soils, chosen by the map's colour and recoloured to the ground's, take over within 2 km
    // (SE's `detailFade = clamp(2 - distance_km, 0, 1)`, planet.glsl).
    var ns = nb;
    var rough = sample_rough;
    var fade = 0.0;
    // Only the source of the mask changes. Trade the walking grid for the
    // same snow line on the planet, never for bare soil. A coarse parent can
    // be the first visible patch underfoot after a jump or a fast descent.
    let climate = biomes.climate[11];
    let broad = select(smoothstep(160.0, 840.0, range_m), 1.0, planet.soil_tile.z >= 2048.0);
    var amount = in.world_normal.w;
    if broad > 0.0 && climate.x > 0.0 && planet.water.w < 0.5 {
        let distant = settled_snow(climate, planet.proc_params.z, bdir, g_sun_body, in.height, slope, map_rgb, mapped_water);
        amount = mix(amount, distant, broad);
    }
    let cover = smoothstep(0.0, 0.8, amount) * (1.0 - sg.weight) * (1.0 - smoothstep(0.0, 0.012, native));
    if biomes.flags.y > 0.5 {
        let sc = soil_coords(in);
        fade = clamp(2.0 - range_m / 1000.0, 0.0, 1.0);
        // Only where they show: past 2 km they would cost the most and add nothing.
        if fade > 0.0 && cover < 0.998 {
            let so = soil_detail(sc, nb, slope, select(albedo, soil_ground, textured), albedo);
            albedo = mix(albedo, so.col.rgb, fade) * mix(1.0, so.col.a, fade);
            ns = normalize(mix(nb, so.n.xyz, fade));
            rough = mix(rough, so.n.w, fade);
        }
    }
    var glints = 0.0;
    if cover > 0.0 {
        let xy = planet.soil_tile.xy + in.uv * planet.soil_tile.z;
        // At distance the normal tile resolves hills and ridges much better
        // than the mesh. Keep their light and shade as the grains get smaller.
        let base = normalize(mix(in.world_normal.xyz, n, broad));
        let pack = snow_surface(xy, g_footprint_m, base, in.tangent_u,
            normalize(-in.world_pos), l, in.up.w);
        // Retain large scale variation in the planet's terrain without
        // allowing the exposed rock's colour to bleed through deep snow.
        let relief = mix(1.0, 0.83 + 0.20 * sqrt(clamp(luma(albedo), 0.0, 1.0)), broad);
        var diffuse = pack.diffuse * relief;
        // The colour map of an icy moon already shows the surface ice,
        // including dark fractures and impact ejecta. Give that ice the
        // same grains and footprints without painting over its markings.
        let mapped_ice = textured && (u32(climate.x) & 4u) != 0u;
        if mapped_ice {
            diffuse = mix(albedo, FRESH_SNOW, 0.02) * (pack.diffuse / FRESH_SNOW);
        } else if g_footprint_m < 160.0 {
            // Broad patches of wind packed snow remain visible after the
            // grains fall below a pixel. Work in body space so the texture
            // crosses tile boundaries and stays put during flight.
            let p = bdir * planet.proc_params2.x;
            let bed = vnoise(p / 320.0);
            var drift = 0.085 * bed * (1.0 - smoothstep(52.0, 160.0, g_footprint_m));
            if g_footprint_m < 18.0 {
                let streak = vnoise(p * vec3<f32>(0.012, 0.031, 0.019) + vec3<f32>(bed * 2.0));
                drift += 0.075 * streak * (1.0 - smoothstep(5.0, 18.0, g_footprint_m));
            }
            diffuse *= 1.0 + drift;
        }
        albedo = mix(albedo, diffuse, cover);
        ns = normalize(mix(ns, pack.normal, cover));
        rough = mix(rough, 0.69 - 0.22 * in.up.w, cover);
        glints = pack.glints * cover;
        // Keep the mapped ice glint where the grains are unresolved.
        if !mapped_ice {
            ice *= 1.0 - cover;
        }
    }
    // The vegetation (scatter.rs; light record flags z the kind, w the trees' range): the forest
    // floor darkens under the trees, and from where they end the ground draws the forest's crowns
    // until they are too small to see (vegetation.wesl). The forest's share is the trees' own: SE's
    // forest weight on its terra worlds, the colour map's forest class sharpened by the woods' noise.
    let veg = lit[planet.slot].flags.z;
    if veg > 1.5 && mapped_bed < 0.999 {
        let dist = length(in.world_pos) * planet.planet.w / max(in.centre.w, 1e-30);
        let far = lit[planet.slot].flags.w;
        // Over the last quarter of the trees' range they thin out and the canopy comes in (scatter.wesl).
        let canopy_k = (1.0 - smoothstep(0.25, 0.7, g_footprint_m / CANOPY_M)) * smoothstep(far * 0.75, far, dist);
        let near_k = 1.0 - smoothstep(far * 0.75, far, dist);
        if canopy_k > 0.0 || near_k > 0.0 {
            var f = forest;
            if veg > 2.5 {
                f = map_forest(veg_classes(lin_to_srgb255(map_rgb)).x, map_noise(bdir, planet.proc_params2.x), slope);
            }
            // (Throw: where a collision left no vegetation by US's tests the trees are gone, their floor and crowns too.)
            f *= sg.alive.x * (1.0 - mapped_bed);
            if f > 0.0 {
                var k = 1.0 - FLOOR_DARK * f * near_k;
                if canopy_k > 0.0 {
                    k *= mix(1.0, canopy_shade(bdir, planet.proc_params2.x, g_sun_body, CANOPY_M), f * canopy_k);
                }
                albedo *= k;
            }
        }
    }
    // A generated planet's civilization (settlement.wesl): its towns by day in their colour, the
    // fields' patchwork round them, where the land suits (low, flat, fertile, the coast as the
    // culture likes it); their lights by night (`finish`). Earth draws its own from its maps.
    var city = 0.0;
    // The street lamps' share of the town's night light (city.wesl CityGround::lamp), and the lamps'
    // heads and the cars' lights (lit by night: the star under the horizon).
    var lamp = 1.0;
    var city_emit = vec3<f32>(0.0);
    if planet.civ.x > 0.5 && !textured && planet.proc_params2.z > 0.5 {
        let sea = planet.ocean_sea.w > 0.5;
        let h = in.height;
        // The land's suitability without and with the pixel's own slope (the city's layout leaves
        // the slope out: bumpy ground would punch holes in its roads). Not the highlands: with a sea
        // up to a quarter of the ground's height range above it (more near the coast, as the culture
        // likes it), without one up to about half the range (the fertility, the coast and the
        // settlement field say where the towns cluster).
        let hr = (h - select(planet.city_land.x, 0.0, sea)) / max(planet.city_land.y, 100.0);
        var land = 1.0 - smoothstep(select(0.55, 0.25, sea), select(0.8, 0.5, sea), hr);
        if sea {
            land *= lot_cover(h) * smoothstep(2.0, 20.0, h) * (1.0 + planet.civ.w * (1.0 - smoothstep(0.0, 0.03, hr)));
        }
        let fert = select(1.0, mix(0.3, 1.0, fertile), biomes.flags.x > 0.5);
        land *= fert;
        let suit = land * (1.0 - smoothstep(0.04, 0.14, slope));
        // Follow the basin's actual outline. Its unbuilt shore is part of
        // settlement placement, including daytime lots, farms and roads.
        var keep = 1.0;
        if planet.city_land.w > 0.5 {
            let res = f32(textureDimensions(lights_tex).x);
            let uv = (in.uv * (res - 1.0) + 0.5) / res;
            let distance = textureSampleLevel(lights_tex, lights_smp, uv, 0.0).r;
            // Individual lots follow the same half-coverage rule as 3D streets.
            // From orbit a pixel covers many lots, so keep a soft falloff there.
            let lots = smoothstep(0.46, 0.54, distance);
            keep = mix(lots, smoothstep(0.05, 0.98, distance), smoothstep(8.0, 180.0, g_footprint_m));
        }
        if land > 0.0 && keep > 0.0 {
            // The suitability says where settlements stand, not how dense they are: from about 0.3
            // the land takes them at full density (a people on poor land still fill its best land;
            // as a factor, towns x a world's typical 0.1-0.3 left its night side dark).
            // (Throw: none where a collision left no settlement by US's tests.)
            let k = smoothstep(0.03, 0.3, suit) * sg.alive.y;
            let st = settlements(bdir, planet.proc_params2.x, u32(planet.civ.x + 0.5), u32(planet.civ.y * 10000.0), g_footprint_m);
            let urban = clamp(st.x * k, 0.0, 1.0) * keep;
            // (No farmland on a colony without air.)
            let airless = planet.city_land.z > 0.5;
            let farm = clamp(st.y * k, 0.0, 1.0) * fert * (1.0 - urban) * select(keep, 0.0, airless);
            albedo *= mix(vec3<f32>(1.0), st_fields(bdir, planet.proc_params2.x, u32(planet.civ.y * 10000.0), g_footprint_m), farm * 0.7);
            // The towns' streets, sidewalks and lots and the roads through the farmland (city.wesl);
            // villages too small for streets take the towns' colour.
            let kl = smoothstep(0.03, 0.3, land);
            // (`SE_CITY_TEST`: towns on all suitable land.)
            let cp = city_pos(planet.city_tile.xy, planet.soil_tile.xy + in.uv * planet.soil_tile.z);
            let metric = 0.5 * (planet.city_frame.x + planet.city_frame.y);
            // A colony without air: its towns under their domes alone (city.wesl `ct_dome_mask`).
            let domed = select(1.0, ct_dome_mask(cp, g_footprint_m / max(metric, 1e-3), u32(planet.civ.y * 10000.0) + 100u), airless);
            let town = clamp(max(st.x, planet.city_frame.w) * kl, 0.0, 1.0) * domed * sg.alive.y * keep;
            albedo = mix(albedo, planet.civ_urban.rgb, urban * domed * 0.85 * (1.0 - smoothstep(0.06, 0.2, town)));
            let rural = smoothstep(0.1, 0.3, st.y * kl) * sg.alive.y * keep;
            var cg: CityGround;
            if planet.civ.x < 1.5 {
                // A primitive people's villages: dirt paths, huts, hearth fires.
                cg = village_ground(cp, metric, g_footprint_m, town, rural, u32(planet.civ.y * 10000.0) + 100u, albedo, globals.time);
            } else {
                cg = city_ground(cp, metric, g_footprint_m, town, rural, u32(planet.civ.y * 10000.0) + 100u, planet.city_frame.z, albedo, planet.civ_urban.rgb * 0.6, planet.civ_light.rgb / max(max(planet.civ_light.r, planet.civ_light.g), max(planet.civ_light.b, 1e-3)), globals.time, street_near(in));
            }
            albedo = cg.col;
            // Level 3 and up: near the ground the towers' windows give much of a town's light, the
            // streets less of it (their cultures are 1.6-2.2 times as bright from orbit).
            lamp = cg.lamp * select(1.0, mix(0.45, 1.0, smoothstep(30.0, 400.0, g_footprint_m)), planet.civ.x > 2.5);
            city_emit = cg.emit;
            // Their lights: the towns, and the countryside round them (farms, hamlets, roads).
            city = urban * domed + RURAL_LIGHT * farm * farm * st_points(bdir, planet.proc_params2.x, u32(planet.civ.y * 10000.0), g_footprint_m);
        }
    }
    // A textured body's civilization (Earth): its towns' layout where its lights map says they are.
    if planet.civ.x > 0.5 && textured && planet.rect_lights.w > 0.5 {
        let lt = textureSample(lights_tex, lights_smp, tile_uv(planet.rect_lights, in.uv)).rgb;
        // Not on the water (its mask; the lights bleed over rivers and bays).
        var dry = 1.0;
        if planet.rect_water.w > 0.5 {
            dry = 1.0 - smoothstep(0.2, 0.6, mapped_water);
        }
        if planet.ocean_sea.w > 0.5 {
            dry *= lot_cover(in.height);
        }
        let lum = max(lt.r, max(lt.g, lt.b));
        // (Throw: none where a collision left no settlement by US's tests.)
        let town = smoothstep(0.04, 0.5, lum) * dry * sg.alive.y;
        let rural = smoothstep(0.004, 0.03, lum) * dry * sg.alive.y;
        if rural > 0.0 {
            let cp = city_pos(planet.city_tile.xy, planet.soil_tile.xy + in.uv * planet.soil_tile.z);
            let metric = 0.5 * (planet.city_frame.x + planet.city_frame.y);
            let cg = city_ground(cp, metric, g_footprint_m, town, rural, u32(planet.civ.y * 10000.0) + 100u, 0.35, albedo, vec3<f32>(0.14, 0.135, 0.13), vec3<f32>(1.0, 0.68, 0.32), globals.time, street_near(in));
            albedo = cg.col;
            // Level 3 and up: near the ground the towers' windows give much of a town's light, the
            // streets less of it (their cultures are 1.6-2.2 times as bright from orbit).
            lamp = cg.lamp * select(1.0, mix(0.45, 1.0, smoothstep(30.0, 400.0, g_footprint_m)), planet.civ.x > 2.5);
            city_emit = cg.emit;
        }
    }
    // SE's "rings winter" (planet.glsl RINGS, light 0): on the hemisphere the rings shade, the
    // surface colour fades by tan(the sun's elevation over the ring plane) x the strength.
    if planet.ring_normal.w > 0.0 {
        let cos_phi = min(abs(g_sun_body.y), 0.9999);
        let lt = smoothstep(0.0, 0.6, abs(bdir.y)) * step(g_sun_body.y * bdir.y, 0.0);
        let st = clamp(cos_phi / sqrt(1.0 - cos_phi * cos_phi) * planet.ring_normal.w, 0.0, 1.0);
        albedo *= 1.0 - lt * st;
    }
    // Throw: US's phases over SE's ground where the collision changed it (rendering-surface.md §5.9-§5.11): the
    // liquid, then ice and snow, then the glow, each by the weight. The city lights (Earth's glow map, a civilization's
    // towns, the streets' lamps) fade by US's settlement test (§5.12, in `sg.alive.y`), the vegetation above by §5.8's.
    if sg.weight > 0.0 {
        lamp *= sg.alive.y;
        city *= sg.alive.y;
        city_emit *= sg.alive.y;
        albedo = mix(albedo, albedo * sg.e1 + sg.m, sg.wet * sg.weight);
        albedo = mix(albedo, sg.cover.rgb, sg.cover.a * sg.weight);
        // The glow is in the star's surface radiance (times 1 / `surface.w`, draw_maps.wesl `glow_of`; the weight is in
        // it): made this light's units as SE's own thermal emission is (`thermal_emission`), and by its self-emission
        // setting.
        let star = luma(lit[planet.slot].sun_color.rgb * lit[planet.slot].sun_dir.w * planet.atm_flags.y) * planet.thermal2.x;
        emission += sg.glow * (star * planet.surface.w * lit[planet.slot].levels.z);
    }

    var s = illuminate(in, ns, up, l, pos_km, albedo);
    s.city = city;
    s.lamp = lamp;
    // SE's AmbientLighting (the AmbientColor its light sums start from), in the light's units.
    s.col += albedo / PI * lit[planet.slot].levels.x * planet.atm_flags.y + emission;
    s.col += city_emit * (s.night * lit[planet.slot].levels.z);
    // A ship's headlights (ground_light.wesl `ship_beam_at`), on the shading normal as the star's light; only while one is lit,
    // so the ground is untouched otherwise. The pixel's place from the camera in metres.
    if cloud_sh.beam.head.x > 0.5 {
        let p_m = in.world_pos * (planet.planet.w / max(in.centre.w, 1e-30));
        let x = ship_beam_texels(cloud_sh, p_m);
        let ies = vec4<f32>(beam_profile(x.x), beam_profile(x.y), beam_profile(x.z), beam_profile(x.w));
        s.col += albedo / PI * ship_beam_at(cloud_sh, p_m, ns, ies);
    }
    // The soils' sheen: GGX with their roughness (dielectric, F0 0.04), only where the
    // mesh's own surface faces the star.
    // Beyond the soils' 2 km, the sample layers' roughness where they show.
    let sheen = mix(sample_k, 1.0, fade);
    s.col += glints * s.sun_at_ground * planet.atm_flags.y;
    if sheen > 0.0 {
        let v = normalize(-in.world_pos);
        s.col += s.sun_at_ground * planet.atm_flags.y * ground_spec(ns, v, l, rough * rough) * smoothstep(0.0, 0.1, dot(n, l)) * sheen;
    }
    // The ice's Cook-Torrance glint (RoughnessIce) from every light, giving way to the soils' own
    // close by (SE's specTer goes to the detail textures' by detailFadeSpec). The rings' shadow uses
    // fwidth, so it is taken here in uniform control flow, not inside the per-pixel branch.
    var ring_x = array<f32, 3>(1.0, 1.0, 1.0);
    for (var i = 0; i < 3; i++) {
        if lit[planet.slot].light_dir[i].w < 0.5 {
            break;
        }
        ring_x[i] = ring_shadow(p_rel, normalize(lit[planet.slot].light_dir[i].xyz));
    }
    if ice * (1.0 - fade) > 0.0 {
        let v = normalize(-in.world_pos);
        let a = planet.ice.y * planet.ice.y;
        var glint = s.sun_at_ground * ground_spec(ns, v, l, a);
        for (var i = 0; i < 3; i++) {
            if lit[planet.slot].light_dir[i].w < 0.5 {
                break;
            }
            let lx = normalize(lit[planet.slot].light_dir[i].xyz);
            let sun_x = lit[planet.slot].light_color[i].rgb * eclipse_light(lit[planet.slot].eclipse[i + 1], p_rel, lx) * ring_x[i];
            glint += sun_x * horizon_shadow(in.height, dot(up, lx)) * ground_spec(ns, v, lx, a);
        }
        s.col += glint * planet.atm_flags.y * ice * (1.0 - fade) * smoothstep(0.0, 0.1, dot(n, l));
    }
    var result = water_mask(in, s, sg, mapped_water);
    result.melt = max(result.melt, native * (1.0 - result.water));
    return result;
}

// A civilization's lights at full density in the glow map's units: Earth's city cores (about 0.6
// in its lights tiles, times SE's 1.5 on the glow brightness).
const CIV_LIGHT: f32 = 0.9;
// The countryside's lights over farmland, as a share of a town's, times the farmland's share squared
// (brightest near the towns): from orbit Earth's populated land glows well beyond its towns, but
// unevenly (as the plain share, every land glowed alike).
const RURAL_LIGHT: f32 = 0.2;

// Emit light only on the ground, before haze and clouds. The sea has a
// separate material. Its lights slot can hold packed bed heights instead
// of a light map. Reading those bytes as RGB lights up the mesh at night.
@if(!SEA_SURFACE)
fn finish_ground(in: VertexOut, col_in: vec3<f32>, up: vec3<f32>, l: vec3<f32>, e_sun: vec3<f32>, night: f32, city: f32, lamp: f32, melt: f32) -> vec3<f32> {
    let planet = &patches[patch_slot];
    var col = col_in;

    // Generated towns use the self-emission setting even without a catalog map.
    if city > 0.0 && melt < 0.012 {
        col += planet.civ_light.rgb * (planet.civ.z * CIV_LIGHT * city * night * lamp * lit[planet.slot].levels.z);
    }

    // Mapped and terrain lava share one surface. A city-light map can
    // coexist with an impact, but never acts as a heat source.
    var heat = melt;
    var original = col;
    if planet.rect_lights.w > 0.5 {
        let map = textureSample(lights_tex, lights_smp, tile_uv(planet.rect_lights, in.uv)).rgb;
        var brightness = lit[planet.slot].levels.y;
        if planet.glow.w > 0.5 {
            // The map averages whole towns into dark land from orbit. Recover some
            // contrast as they shrink below a pixel. Measure at nadir to avoid a
            // bright rim or a change when the camera rolls. Leave close streets alone.
            let focal_px = max(0.5 * abs(view.clip_from_view[1][1]) * view.viewport.w, 1.0);
            let distant = smoothstep(2000.0, 23000.0, in.cam_alt / focal_px);
            brightness *= night * mix(1.0, 2.7, distant);
        }
        original += map * planet.glow.rgb * (brightness * lamp);
        if special_surface() && planet.lava.x == 1.0 {
            heat = max(heat, map.r);
        } else {
            col = original;
        }
    }
    // The diagnostic includes the entire original colour contribution,
    // even where its intensity is too faint to resolve individual plates.
    if planet.city_tile.w == 1 {
        let molten = special_surface() && (heat > 0.012 || (planet.lava.x == 2.0 && heat > 0.0));
        return select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), molten);
    }
    if special_surface() && heat > 0.012 {
        let xy = planet.soil_tile.xy + in.uv * planet.soil_tile.z;
        let facing = abs(dot(normalize(-in.world_pos), up));
        let power = lava_brightness();
        col = lava_lake(col, original, heat, xy, vec2<f32>(planet.city_tile.xy), cloud_sh.map_e1.w, g_footprint_m, power, facing);
    } else {
        col = original;
    }

    return finish_haze(in, col, l, e_sun, 1.0);
}

// Apply the same aerial perspective to the opaque ground and the sea's
// premultiplied return. Only the covered part of the view adds haze.
fn finish_haze(in: VertexOut, col_in: vec3<f32>, l: vec3<f32>, e_sun: vec3<f32>, coverage: f32) -> vec3<f32> {
    let planet = &patches[patch_slot];
    var col = col_in;
    if lit[planet.slot].flags.x > 0.5 {
        // In the tables' sphere: the body's axes with its ellipsoid undone, as the sky shell does,
        // so a flattened planet's ground lies on the tables' ground and not inside it near the
        // poles (which cut it to black and left only the haze).
        let cam_km = table_local(in, -in.centre.xyz);
        // Aerial perspective subtracts two inscatter lookups along the view ray; keep both
        // ends in the same (interpolated) geometry or the difference blows up.
        var view_km = table_local(in, in.world_pos - in.centre.xyz);
        // Between its corners a flat triangle sags inside the ground's sphere (0.4 km on a giant
        // seen from afar), which the haze took for under the ground: a darker cell per triangle.
        // Lift the point out to the ground's radius at its height (never down).
        let r_ground = planet.atm.radii.x * (1.0 + in.height / max(planet.planet.w, 1.0));
        view_km *= max(r_ground / max(length(view_km), 1e-6), 1.0);
        // The brightest star's, the further stars' and a glowing atmosphere's haze (shared with the
        // objects on the ground).
        var flags = planet.atm_flags;
        flags.z *= coverage;
        col = ground_haze(planet.atm, inscatter_tex, transmittance_tex, atm_smp, col, cam_km, view_km, in.axis_x, in.axis_y, in.axis_z, l, e_sun, lit[planet.slot], flags);
    }
    return col;
}

// Smooth surface point (km, table frame) at height `h` (m) over the fragment's up vector.
// Interpolated positions sag below the sphere between vertices (tens of km on a coarse
// giant-planet patch), which the tables would read as lower altitude and shade as a grid.
// A world offset from the planet's centre in the atmosphere tables' frame (km): along the body's
// axes, each divided by the node frame's scale on it (the sky shell's `cam_local`), so the body's
// ellipsoid becomes the tables' sphere.
fn table_local(in: VertexOut, v: vec3<f32>) -> vec3<f32> {
    let planet = &patches[patch_slot];
    let l = vec3<f32>(dot(v, in.axis_x) / in.axis_len.x, dot(v, in.axis_y) / in.axis_len.y, dot(v, in.axis_z) / in.axis_len.z);
    return l * (planet.atm.radii.x / max(planet.planet.w, 1e-30));
}

// A world direction along the body's axes (the sky shell's `to_shell`).
fn body_axes(in: VertexOut, d: vec3<f32>) -> vec3<f32> {
    return normalize(vec3<f32>(dot(d, in.axis_x), dot(d, in.axis_y), dot(d, in.axis_z)));
}

fn table_pos(up: vec3<f32>, h: f32) -> vec3<f32> {
    let planet = &patches[patch_slot];
    return up * planet.atm.radii.x * (1.0 + h / max(planet.planet.w, 1.0));
}

// The ground's shading normal from the node's normal map (texel centres span the node): the map
// holds the normal's departure from the smooth sphere's (body frame, square-root encoded, see
// terrain.rs `encode_normal_offset`), so a smooth disc shades from its exact direction. Normals
// stored whole quantised the sphere's own curvature into a grid near the terminator (04-014).
fn ground_normal(in: VertexOut, encoded: vec3<f32>) -> vec3<f32> {
    // Half the offset is stored (terrain.rs encode_offset), so slopes past 60 degrees fit.
    let e = encoded * 2.0 - 1.0;
    let nb = normalize(normalize(in.body_dir) + 2.0 * e * abs(e));
    return normalize(in.axis_x * nb.x + in.axis_y * nb.y + in.axis_z * nb.z);
}

// The normal map's alpha: `tanh(h / SHORE_CODE_M)` of the ground's height at the pixel (terrain.rs).
const SHORE_CODE_M: f32 = 8.0;
fn shore_code(in: VertexOut) -> f32 {
    @if(!SEA_SURFACE) let alpha = g_shore_alpha;
    @if(SEA_SURFACE) let alpha = textureSample(normal_tex, normal_smp, node_map_uv(in)).a;
    return alpha * 2.0 - 1.0;
}

// Where the fragment reads the node's normal map (texel centres span the node), moved by up to
// half a texel with a noise as SE's `PlanetUVShatter` (Fbm2 x HALF_TEXEL) does: it hides the
// texel grid where the map is magnified.
fn node_map_uv(in: VertexOut) -> vec2<f32> {
    let res = f32(textureDimensions(normal_tex).x);
    let q = vec3<f32>(in.uv * (res - 1.0) * 0.5, 0.0);
    let jitter = vec2<f32>(fbm3(q, 3), fbm3(q + vec3<f32>(19.1, 7.3, 3.7), 3)) * 0.5;
    let t = clamp(in.uv * (res - 1.0) + jitter, vec2<f32>(0.0), vec2<f32>(res - 1.0));
    return (t + 0.5) / res;
}

@if(!SEA_SURFACE)
@fragment
fn fragment(in: VertexOut) -> @location(0) vec4<f32> {
    let planet = &patches[patch_slot];
    // When the optical depth is large the separate surface fully hides
    // this bed. Preserve its depth for opaque visibility, the cloud pass
    // and refraction, without evaluating its rock, soil or vegetation.
    if in.height < -120.0 && planet.ocean_sea.w > 0.5 && local_sea() && !special_surface()
        && in.cam_alt > 0.0 && in.cam_alt < 800.0 && lit[planet.slot].levels.w > 0.99999 {
        let floor_path = length(in.world_pos) * planet.planet.w / max(in.centre.w, 1e-30);
        let a = min(planet.water_fog.rgb * 0.001, sea_frame.extinction.rgb);
        let full = -in.height * min(a.x, min(a.y, a.z)) > 8.0;
        if full && floor_path * 0.001 * water_fade_z(in.cam_alt) < 0.96 {
            var open = true;
            if planet.rect_water.w > 0.5 {
                open = textureSampleLevel(water_tex, water_smp, tile_uv(planet.rect_water, in.uv), 0.0).r >= 0.998;
            }
            if open {
                let radiance = liquid_colour() * sea_frame.irradiance.rgb * planet.atm_flags.y / PI;
                return vec4<f32>(radiance, 1.0);
            }
        }
    }
    if special_surface() && in.uv.x < -1.0 {
        let facing = abs(dot(normalize(in.world_normal.xyz), normalize(-in.world_pos)));
        return vec4<f32>(lava_globule(normalize(in.body_dir), facing, in.height, -2.0 - in.uv.x, in.uv.y, lava_brightness()), 1.0);
    }
    @if(SELENA_AT_VERTICES) {
        g_selena = in.selena;
    }
    @if(TERRA_AT_VERTICES) {
        g_terra = in.terra;
    }
    @if(TERRA_PARTIAL) {
        g_terra_avd = in.terra_avd;
        g_terra_k = in.terra_k;
    }
    let normal_sample = textureSample(normal_tex, normal_smp, node_map_uv(in));
    // The texture alpha is the height chart. Reuse this exact sample
    // for coverage, substrate selection and lighting.
    g_shore_alpha = normal_sample.a;
    let n = ground_normal(in, normal_sample.xyz);
    let up = normalize(in.up.xyz);
    let l = normalize(lit[planet.slot].sun_dir.xyz);
    let v = normalize(-in.world_pos);
    g_footprint_m = length(fwidth(in.world_pos)) * planet.planet.w / max(in.centre.w, 1e-30);
    // With the water hidden (SE's ShowWater filter, faded by `ice.w`) the seabed is dry ground.
    var camera_level = in.cam_alt;
    if planet.ocean_sea.w > 0.5 && local_sea() { camera_level = camera_port(in.cam_alt, -v).x; }
    let under = planet.ocean_sea.w > 0.5 && camera_level < 0.0 && lit[planet.slot].levels.w > 0.5;
    let s = lit_ground(in, n, up, l, table_pos(up, max(in.height, 0.0)));
    var col = s.col;
    // SE's AWATER path: the underwater fog over the ground and, past the 3D water, the flat sea.
    if planet.ocean_sea.w > 0.5 {
        col = se_ground_water(in, s, col, up, v, camera_level);
        if sea_frame.caps.z > 1.5 { return vec4<f32>(col, 1.0); }
    }
    // Under water the view is all water: no aerial perspective or night lights over it.
    if under {
        return vec4<f32>(col, 1.0);
    }
    return vec4<f32>(finish_ground(in, col, up, l, s.e_sun, s.night, s.city, s.lamp, s.melt), 1.0);
}

// Linear depth is stored in the alpha channel of the pre-water HDR copy.
// Reject a foreground sample or a ray exiting the viewport instead of
// dragging an unrelated silhouette across the shoreline.
fn screen_point(c: vec4<f32>) -> vec3<f32> {
    return vec3<f32>(c.xy / max(c.w, 0.0001) * vec2<f32>(0.5, -0.5) + 0.5, c.w);
}

fn projection(p: vec3<f32>) -> vec3<f32> {
    return screen_point(position_world_to_clip(p));
}

fn edge_weight(uv: vec2<f32>) -> f32 {
    let q = abs(uv - vec2<f32>(0.5));
    return 1.0 - smoothstep(0.418, 0.495, max(q.x, q.y));
}

fn opaque_at(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(ocean_scene, cloud_map_smp, uv, 0.0);
}

// A short screen ray for objects close to the water and the near bank.
// A missed reflection always has the physical sky as its fallback.
fn bank_reflection(p: vec3<f32>, dir: vec3<f32>, up: vec3<f32>) -> vec4<f32> {
    if dot(dir, up) < 0.025 { return vec4<f32>(0.0); }
    // March the linear part of the projective transform once per ray.
    let base = position_world_to_clip(p);
    let delta_clip = view.clip_from_world * vec4<f32>(dir, 0.0);
    var t = 0.08;
    var front = 0.0;
    var hit = vec4<f32>(0.0);
    for (var i = 0; i < 10; i++) {
        let q = screen_point(base + t * delta_clip);
        let valid = edge_weight(q.xy);
        if q.z <= 0.05 || valid <= 0.0 { break; }
        let test = opaque_at(q.xy);
        let delta = q.z - test.w;
        if delta > 0.0 {
            if front > 0.0 {
                var far_t = t;
                for (var j = 0; j < 3; j++) {
                    let mid = 0.5 * (front + far_t);
                    let u = screen_point(base + mid * delta_clip);
                    if u.z > opaque_at(u.xy).w { far_t = mid; } else { front = mid; }
                }
                let h = screen_point(base + far_t * delta_clip);
                let sample = opaque_at(h.xy);
                let distance = abs(h.z - sample.w);
                let confidence = valid * (1.0 - smoothstep(0.04, 0.18 + 0.06 * far_t, distance));
                hit = vec4<f32>(sample.rgb, confidence * (1.0 - smoothstep(16.0, 37.0, far_t)));
            }
            break;
        }
        front = t;
        t = 1.74 * t + 0.07;
    }
    return hit;
}

// Refract the incident ray, solve for the opaque depth, and damp at the
// edge of the screen. A shallow bottom replaces the straight-through sample.
// On a submerged object also account for its own distance below the surface.
fn through_water(pos: vec3<f32>, v: vec3<f32>, up: vec3<f32>, nw: vec3<f32>,
    depth: f32, ior: f32, water: vec3<f32>, start_h: f32) -> vec4<f32> {
    let q = projection(pos);
    let bg = opaque_at(q.xy);
    if bg.w <= q.z + 0.002 { return vec4<f32>(0.0); }
    let bend = refract(-v, nw, 1.0 / ior);
    let vertical = max(0.001, -dot(bend, up));
    let limit = max(0.0, min(14.0, min(depth / vertical, bg.w - q.z)));
    let ray = projection(pos + bend * limit);
    let shift = ray.xy - q.xy;
    var offset = shift * min(1.0, 0.075 / max(0.001, length(shift)));
    // The pre-water image holds bottom radiance on the wet half of
    // the lens, ready for the volume pass. Limit the refracted ray
    // to the part of the glass that saw an air to water path.
    if sea_frame.lens.w > 0.0 && sea_frame.axis_y.w > 0.5 {
        let uv = q.xy + offset;
        let clip = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 1.0, 1.0);
        let end = normalize((view.world_from_view * vec4<f32>((view.view_from_clip * clip).xyz, 0.0)).xyz);
        let end_h = camera_port(sea_frame.key.w, end).x;
        // Keep a small margin for the bilinear footprint and the
        // curvature of the capillary waves between the two endpoints.
        let margin = min(0.003, 0.025 * sea_frame.lens.w);
        let span = max(0.0001, start_h - end_h);
        let t = clamp((start_h - margin) / span, 0.0, 1.0);
        offset *= t * smoothstep(0.0, 2.0 * margin, start_h);
    }
    let uv = q.xy + offset;
    let opaque = opaque_at(uv);
    let dry = smoothstep(0.005, 0.05, opaque.a - q.z);
    let fade = edge_weight(uv) * dry * (1.0 - smoothstep(52.0, 110.0, opaque.w - q.z));
    let object = smoothstep(0.14, 0.74, depth - vertical * max(0.0, opaque.w - q.z));
    let att = exp(-sea_frame.extinction.xyz * max(0.0, opaque.w - q.z));
    let trans = mix(opaque.rgb, mix(water, opaque.rgb, att), object);
    // A steep crest can be projected in front of the horizon. The
    // unrefracted background then changes from distant bed to open sky.
    // Replace its missing return continuously, without a horizontal cut
    // through the crest. Keep nearby silhouettes in the opacity test.
    let far = smoothstep(14.0, 64.0, bg.w - q.z);
    let hidden = far * smoothstep(0.20, 0.83, depth);
    let w = max(fade, hidden);
    return vec4<f32>(mix(water, trans, fade / max(w, 0.001)), w);
}

// The sky reflected in the ocean has the same additional suns, planet
// shine and atmospheric emission as sky_look. Direct glints are handled
// separately in sea_light. These paths include diffuse light at dusk.
fn reflected_sky(in: VertexOut, up: vec3<f32>, dir: vec3<f32>, l: vec3<f32>, power: vec3<f32>) -> vec3<f32> {
    let planet = &patches[patch_slot];
    let eye = up * (planet.atm.radii.x + 0.01);
    var sky = atm_sky_radiance(planet.atm, inscatter_tex, transmittance_tex, atm_smp,
        eye, dir, l).radiance * power;
    let p_rel = (in.world_pos - in.centre.xyz) / max(in.centre.w, 1e-30);
    for (var i = 0; i < 3; i++) {
        if lit[planet.slot].light_dir[i].w < 0.5 { break; }
        let star = normalize(lit[planet.slot].light_dir[i].xyz);
        let visible = eclipse_light(lit[planet.slot].eclipse[i + 1], p_rel, star) * ring_shadow(p_rel, star);
        let incident = lit[planet.slot].light_color[i].rgb * (visible * planet.atm_flags.y);
        sky += atm_sky_radiance(planet.atm, inscatter_tex, transmittance_tex, atm_smp,
            eye, dir, star).radiance * incident;
    }
    let glow = lit[planet.slot].glow_atmo.rgb;
    if any(glow > vec3<f32>(0.0)) {
        sky += atm_sky_radiance(planet.atm, inscatter_tex, transmittance_tex, atm_smp,
            eye, dir, vec3<f32>(0.0)).radiance * (glow * planet.atm_flags.y);
    }
    return sky * planet.atm_flags.z;
}

// Direct sky radiance, filtered by the projected cloud map already used
// for ground light. Use an actual reflected direction, including on clear
// days. The Fresnel factor is applied exactly once, by the caller.
fn sky_on_sea(in: VertexOut, s: Surf, up: vec3<f32>, ray: vec3<f32>, l: vec3<f32>) -> vec3<f32> {
    let planet = &patches[patch_slot];
    if lit[planet.slot].flags.x < 0.5 {
        return vec3<f32>(lit[planet.slot].levels.x) * 0.25;
    }
    let mu = dot(up, ray);
    let dir = normalize(ray + up * max(0.0, 0.016 - mu));
    let irradiance = s.e_sun / max(0.28, s.cloud_trans);
    let sky = reflected_sky(in, up, dir, l, irradiance);
    if cloud_sh.key.z < 0.5 || cloud_sh.key.w <= 0.0
        || abs(cloud_sh.key.x - planet.proc_params2.x) > 0.5 || abs(cloud_sh.key.y - planet.proc_params2.y) > 1e-4 {
        return sky;
    }
    let day = max(dot(up, l), 0.0);
    let layer = cloud_sh.layer_a[0];
    let h = max(0.0, layer.x + min(600.0, 0.07 * (layer.y - layer.x)));
    let r = normalize(in.body_dir) * planet.planet.w - cloud_sh.map_c.xyz;
    let q = r + h * (body_axes(in, dir) / max(0.045, mu) - cloud_sh.sun.xyz / max(0.1, day));
    let uv = vec2<f32>(dot(q, cloud_sh.map_e1.xyz), dot(q, cloud_sh.map_e2.xyz)) / max(1.0, cloud_sh.map_c.w);
    let valid = (1.0 - smoothstep(0.68, 1.0, max(abs(uv.x), abs(uv.y)))) * smoothstep(0.08, 0.28, day);
    let trans = textureSampleLevel(cloud_map, cloud_map_smp, uv * 0.5 + 0.5, 1.6).r;
    let cloud = clamp((1.0 - mix(s.cloud_trans, trans, valid)) / 0.75, 0.0, 1.0);
    let deck = vec3<f32>(0.098, 0.107, 0.123) * day * mix(0.47, 1.0, smoothstep(0.24, 0.91, s.cloud_trans));
    return mix(sky, deck * irradiance, cloud * 0.94 * cloud_sh.key.w);
}

fn sea_axis(in: VertexOut, d: vec3<f32>) -> vec3<f32> {
    return normalize(in.axis_x * d.x + in.axis_y * d.y + in.axis_z * d.z);
}

// Resolve short waves by their phase change *along each screen axis*.
// The camera-centred windows cover only 1.6 m and 13 m. Outside them
// an observer can still see centimetre wavelets viewed across a crest.
// The remaining slope variance goes back into the reflection lobe.
const FIRST_RIPPLE: u32 = 160u;
const RIPPLE_COUNT: u32 = 64u;

fn travelling_facets(p: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, range: f32, anchor: vec3<f32>) -> vec4<f32> {
    let weight = 1.0 - smoothstep(90.0, 250.0, range);
    if weight <= 0.0 || sea_frame.variance.z + sea_frame.variance.w < 1e-10 {
        return vec4<f32>(0.0);
    }
    // Combine the pixel and the shutter in the tangent plane. Short
    // exposure preserves the sun path in fast flight. A narrow transverse
    // component keeps the sparse modes from forming parallel streaks.
    let delta = sea_frame.previous.xy * sea_frame.memory.w;
    let travel = vec2<f32>(dot(delta, sea_frame.previous.zw),
        dot(delta, vec2<f32>(-sea_frame.previous.w, sea_frame.previous.z)));
    let shutter = travel * (0.036 / (1.0 + 1.14 * length(travel)));
    let jitter = 0.88 * dot(shutter, shutter);
    let base = dx * dx + dy * dy + shutter * shutter + jitter;
    // Integrate a narrow cone of headings per sample. This adds a
    // transverse footprint instead of keeping a single long crest
    // sharp all the way to the horizon.
    let broad = 0.11 * 0.11;
    let diagonal = base + base.yx * broad;
    // The short crests refract in a slowly advected current field.
    // Bend the phase in metres, reducing the offset on capillary
    // waves to bound the phase change at the smallest wavelengths.
    // Both noise periods divide the floating origin's wrap distance.
    let q = anchor - sea_frame.drift.xyz;
    let phase = (local_cells(q * 0.5) - 0.5) * 0.9610 + (local_cells(q * 2.0) - 0.5) * 0.2247;
    let off = 2.0 * (1.0 - broad) * (dx.x * dx.y + dy.x * dy.y + shutter.x * shutter.y);
    // |det| / Frobenius norm bounds the narrow axis from below,
    // even on a slant. A phase span >= 3.42 rad in every direction
    // contributes zero. The last two bands start at 1.9 m and have
    // 32 modes per slightly more than three octaves, longest first.
    let area = dx.x * dy.y - dx.y * dy.x;
    let trace = max(1e-15, dot(dx, dx) + dot(dy, dy));
    let axis = sqrt(mix(area * area / trace, trace, broad) + jitter);
    let count = clamp(ceil(10.667 * log2(1.035 / max(1e-6, axis))), 0.0, f32(RIPPLE_COUNT));
    let end = FIRST_RIPPLE + u32(count);
    var sum = vec4<f32>(0.0);
    for (var i = FIRST_RIPPLE; i < end; i += 1u) {
        let m = sea_frame.modes[i];
        let span2 = dot(diagonal, m.xy * m.xy) + off * m.x * m.y;
        let a = weight * (1.0 - smoothstep(0.88, 3.42, sqrt(max(0.0, span2))));
        let component = wave_mode(m, p + phase / (1.0 + 0.008 * length(m.xy)));
        sum += vec4<f32>(component.yzw * a, 0.5 * dot(m.xy, m.xy) * m.w * m.w * a * a);
    }
    return sum;
}

// The shortest travelling wavelets lie below the geometry resolution.
// Three octaves overlap the two fine cascades and retain variance where
// those cascades end. Each samples a continuous three dimensional domain.
fn fine_slopes(p: vec3<f32>, heading: vec3<f32>, bend: vec2<f32>, fp: f32) -> vec2<f32> {
    let phase = fract(sea_frame.wind.z * 0.25);
    let axis = sea_frame.east.xyz * bend.x + sea_frame.north.xyz * bend.y;
    let q = p + axis * 0.14 - heading * ((phase - 0.5) * 1.92);
    let alt = q + heading * select(-0.96, 0.96, phase >= 0.5);
    let w = 1.0 - abs(phase * 2.0 - 1.0);
    var field = vec2<f32>(0.0);
    let band = vec3<f32>(2.0, 8.0, 32.0);
    for (var i = 0; i < 3; i++) {
        let k = band[i];
        if k * fp > 1.25 { break; }
        let first = local_cells(q * k);
        let second = local_cells(alt * k);
        let amp = (1.0 - smoothstep(0.22, 1.25, k * fp)) * (1.0 - f32(i) * 0.11);
        field += (mix(second, first, w) - vec2<f32>(0.5)) * amp;
    }
    return field;
}

// A splash ring is a short gravity-capillary packet, advected for a
// fraction of a second. Project the 3-D planet onto overlapping coordinate
// planes, then measure *true tangent metres* in each. There is no UV seam.
// In each 25 cm cell only droplets inside the four closest cells can reach
// this pixel. Changing the storm admits more droplets without moving old ones.
fn drop_plane(p: vec2<f32>, east: vec2<f32>, north: vec2<f32>, amount: f32, fp: f32) -> vec2<f32> {
    let det = east.x * north.y - east.y * north.x;
    if abs(det) < 0.39 { return vec2<f32>(0.0); }
    let q = p * 4.0;
    let base = vec2<i32>(floor(q - 0.5));
    let w = sea_frame.capillary;
    let period = sea_frame.wind.z * 2.0;
    var slope = vec2<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let id = base + vec2<i32>(i % 2, i / 2);
        let key = id & vec2<i32>(65535);
        let tick = period + hash31(vec3<i32>(key, 3449));
        let age = fract(tick) * 0.5;
        let rnd = vec3<i32>(key, i32(floor(tick)) & 8191);
        let rank = hash31(rnd);
        if rank >= amount || age * w.x > 0.152 { continue; }
        let seed = vec2<f32>(hash31(rnd + 57), hash31(rnd - 453)) - 0.5;
        let dv = (q - vec2<f32>(id) - 0.5 - 0.65 * seed) * 0.25;
        var x = vec2<f32>(dv.x * north.y - dv.y * north.x, dv.y * east.x - dv.x * east.y) / det;
        let drift = sea_frame.flow.xy * age;
        x -= drift * min(0.017 / max(0.001, length(drift)), 1.0);
        let r = length(x);
        if r >= 0.158 { continue; }
        let front = age * w.x;
        let depth = (r - front) / w.z;
        let band = 0.72 + 2.7 * age;
        let life = smoothstep(0.0, 0.035, age) * (1.0 - smoothstep(0.26, 0.50, age))
            * (1.0 - smoothstep(0.107, 0.151, max(r, front)));
        let amp = life * exp(-depth * depth / (band * band) - age * (w.y + 2.9));
        slope += (x / max(r, 0.0008)) * sin(depth * 5.45) * amp * (0.4 + hash31(rnd + 17));
    }
    return slope * (0.255 * w.w * (1.0 - smoothstep(0.24, 0.86, fp / w.z)));
}

fn drops(p: vec3<f32>, east: vec3<f32>, north: vec3<f32>, fp: f32, amount: f32) -> vec2<f32> {
    let weight = smoothstep(vec3<f32>(0.40), vec3<f32>(0.74), abs(cross(east, north)));
    var tilt = vec2<f32>(0.0);
    if weight.x > 0.0 { tilt += weight.x * drop_plane(p.yz, east.yz, north.yz, amount, fp); }
    if weight.y > 0.0 { tilt += weight.y * drop_plane(p.zx, east.zx, north.zx, amount, fp); }
    if weight.z > 0.0 { tilt += weight.z * drop_plane(p.xy, east.xy, north.xy, amount, fp); }
    return tilt / max(0.01, length(weight));
}

// Light returning from the liquid under total internal reflection.
// Prefer an actual object or shore on the reflected ray. Outside the
// screen, integrate scattered light and a local estimate of the bottom
// footprint. Both paths use the same solar bundles as the visible bed.
fn reflected_below(in: VertexOut, up: vec3<f32>, ray: vec3<f32>, depth: f32,
    water: vec3<f32>, bed_light: vec3<f32>, metres: f32) -> vec3<f32> {
    let down = clamp(-dot(ray, up), 0.0, 1.0);
    let sun = sea_frame.light.xyz;
    let mu = clamp(dot(sun, ray), 0.0, 1.0);
    var result = water * (0.82 - 0.43 * down + 0.56 * pow(mu, 4.0));
    if metres >= 70.0 || depth <= 0.0 { return result; }
    let length_m = depth / max(0.04, down);
    let k = sea_frame.extinction.xyz;
    let att = exp(-min(vec3<f32>(80.0), k * length_m));
    var reflected = result;
    if length_m < 40.0 {
        let travel = vec2<f32>(dot(ray, sea_frame.axis_x.xyz), dot(ray, sea_frame.axis_y.xyz)) * length_m;
        let at = water_xy(metre_offset(in)) + travel;
        let light = light_caustic(at, depth, g_footprint_m + length_m * 0.007);
        let silt = clamp(sea_frame.optical.z * 1.9, 0.0, 1.0);
        let sediment = mix(vec3<f32>(0.295, 0.250, 0.178), vec3<f32>(0.083, 0.070, 0.052), silt);
        let rock = mix(vec3<f32>(0.065, 0.073, 0.061), sediment,
            sea_frame.optical.w * (1.0 - smoothstep(0.6, 5.0, depth)));
        let lit = rock * bed_light * light * exp(-k * depth);
        reflected = mix(result, lit, att * (1.0 - smoothstep(20.0, 40.0, length_m)));
    }
    let range = 1.0 - smoothstep(24.0, 70.0, metres);
    if sea_frame.axis_x.w > 0.5 && metres < 22.0 && depth < 40.0 {
        let sample = bank_reflection(in.world_pos, ray, -up);
        let opaque = mix(result, sample.rgb, exp(-k * min(length_m, 9.0)));
        reflected = mix(reflected, opaque, sample.w * (1.0 - smoothstep(15.0, 22.0, metres)));
    }
    return mix(result, reflected, range);
}

// Visibility of the primary star from the resolved waves. Distances
// outside the footprint recover the statistical microfacet visibility.
fn lee_shadow(p: vec2<f32>) -> vec2<f32> {
    let r = length(p);
    let near = 1.0 - smoothstep(0.24, 0.45, r / sea_frame.memory.z);
    var beam = vec2<f32>(0.0);
    if near > 0.0 {
        beam = textureSampleLevel(ocean_grid, cloud_map_smp, p / sea_frame.memory.z + 0.5, 15, 0.0).xy * near;
    }
    if near < 1.0 {
        let far = (1.0 - smoothstep(0.24, 0.45, r / sea_frame.spans.x)) * (1.0 - near);
        if far > 0.0 {
            beam += textureSampleLevel(ocean_grid, cloud_map_smp, p / sea_frame.spans.x + 0.5, 15, 0.0).zw * far;
        }
    }
    return clamp(beam, vec2<f32>(0.0), vec2<f32>(1.0)) * sea_frame.horizon.w;
}

// The 912 m patch resolves individual whitecaps. Aerial views
// integrate their area within the pixel instead. Weight the strength of
// the long wave groups by the fraction of breaking strain still resolved.
fn offshore_caps(p: vec2<f32>, fp: f32, anchor: vec3<f32>) -> vec2<f32> {
    let u = sea_frame.caps;
    let r = length(p);
    let coarse = smoothstep(0.43, 2.15, fp);
    let blend = max(smoothstep(52.0, 101.0, r), coarse);
    let active_share = u.y * blend * (1.0 - smoothstep(0.025, 0.070, r * sea_frame.ice_origin.w));
    if active_share <= 0.0001 { return vec2<f32>(0.0); }
    let sw = sea_frame.outer;
    let limit = sea_frame.breaking.y;
    var caps = 0.0;
    let band = (1.0 - smoothstep(0.17, 0.48, r / sw.y)) * (1.0 - coarse);
    if band > 0.0 {
        let uv = (p - sea_frame.lattice.zw) / sw.y + 0.5;
        let signal = textureSampleLevel(ocean_grid, cloud_map_smp, uv, CAP_LAYER, 0.0).xy;
        let gate = smoothstep(0.0025, 0.014, signal.y);
        caps = gate * smoothstep(limit - 0.32, limit + 0.57, signal.x);
    }
    // The area estimate counts patches including translucent edges.
    // A fully opaque pixel returns more light than a typical patch.
    var coverage = 0.46 * u.x;
    if band < 1.0 && fp < 55.0 {
        if r < sw.x * 0.48 {
            let uv = (p - sea_frame.lattice.xy) / sw.x + 0.5;
            let wide = textureSampleLevel(ocean_grid, cloud_map_smp, uv, CAP_LAYER, 0.0).zw;
            let ratio = min(0.58, wide.y / max(0.020, sea_frame.breaking.x));
            let w = (1.0 - smoothstep(0.26, 0.48, r / sw.x)) * (1.0 - smoothstep(9.0, 39.0, fp));
            let bias = clamp(wide.x - 0.44, -1.3, 2.6);
            coverage *= 1.0 + w * bias * ratio;
        }
        // Group subpixel streaks into windrows. Carry them with the drift
        // until their spacing also falls below the pixel footprint. All
        // cell pitches divide the 16384 m anchor interval exactly.
        let q = anchor - sea_frame.drift.xyz;
        let mass = local_cells(q / 64.0) - 0.5;
        let a = mass.x * (1.0 - smoothstep(12.0, 55.0, fp));
        var b = 0.0;
        if fp < 19.0 {
            let wind = sea_frame.east.xyz * sea_frame.wind.x + sea_frame.north.xyz * sea_frame.wind.y;
            let uv = q / 16.0 + vec3<f32>(mass, mass.y - mass.x);
            let banks = local_cells(uv) - 0.5;
            b = banks.y * (1.0 - smoothstep(4.0, 19.0, fp));
            if fp < 5.5 {
                let v = uv * 4.0 + vec3<f32>(banks, banks.y);
                let t = (local_cells(v - wind * 0.42) + local_cells(v + wind * 0.42)).x - 1.0;
                b += t * 0.74 * (1.0 - smoothstep(1.2, 5.5, fp));
            }
        }
        coverage *= max(0.08, 1.0 + a * 0.91 + b * 1.77);
    }
    return active_share * vec2<f32>(caps * band, coverage * (1.0 - band));
}

@if(SEA_SURFACE)
@fragment
fn water_fragment(in: VertexOut) -> @location(0) vec4<f32> {
    let planet = &patches[patch_slot];
    if sea_frame.caps.z > 1.5 || planet.city_tile.w == 1 { discard; }
    let up = normalize(in.up.xyz);
    let l = normalize(lit[planet.slot].sun_dir.xyz);
    let v0 = normalize(-in.world_pos);
    let v = v0 - up * 2.0 * min(dot(v0, up), 0.0);
    g_footprint_m = length(fwidth(in.world_pos)) * planet.planet.w / max(in.centre.w, 1e-30);
    let chart_xy = water_xy(metre_offset(in));
    let facet_dx = dpdx(chart_xy);
    let facet_dy = dpdy(chart_xy);
    var s = lit_sea(in, up, l);
    let metres = length(in.world_pos) * planet.planet.w / max(in.centre.w, 1e-30);
    let d = metres * 0.001;
    let fade = clamp(2.0 - d * water_fade_z(in.cam_alt), 0.0, 1.0);
    let floor_m = fluid_floor(in);
    let live = local_sea();
    // Clip intersections inside the optical port. Use the same ray
    // classification for back faces, sediment and the volume integral.
    var port = vec2<f32>(in.cam_alt, 0.0);
    if live { port = camera_port(in.cam_alt, -v0); }
    let above = port.x >= 0.0;
    // The last triangle can land a few millimetres either side of
    // the port. Resolve the near crossing on the actual wave at the
    // glass, including capillary waves below the mesh resolution.
    let facing = dot(v0, sea_frame.lens.xyz);
    if port.y > 0.0 && abs(port.x) < 0.035 && metres < port.y + 0.114 && abs(facing) > 0.024 {
        if above != (facing > 0.0) { discard; }
    } else if metres < port.y { discard; }
    let z = in.world_normal.w;
    let depth = z - floor_m;
    let flange = any(in.uv < vec2<f32>(-1e-4)) || any(in.uv > vec2<f32>(1.0 + 1e-4));
    var wet = select(0.0, 1.0, s.water >= 0.5 * s.tile_sea);
    if live {
        // Use the same chart weight as the bed. A hard switch at a
        // particular viewing distance left a line across the reflection.
        let resolved = resolved_coast(floor_m);
        let contact = smoothstep(0.004, 0.045 + min(0.06, g_footprint_m * 0.14), depth);
        if planet.rect_water.w > 0.5 {
            wet = mix(wet, contact, resolved);
        } else {
            wet = mix(select(0.0, 1.0, depth > 0.001), contact, resolved);
        }
    }
    if wet < 0.001 || s.tile_sea < 0.004 || lit[planet.slot].levels.w <= 0.0 || fade == 0.0 { discard; }

    var nw = up;
    var coef = planet.water_fog.xyz * 0.001;
    let remote_ice = distant_ice(in, up);
    var col = polar_tint(planet.ocean_sea.rgb, remote_ice);
    var ior = select(1.334, planet.liquid.x, planet.liquid.x > 1.0);
    var rough = mix(select(planet.params.w, planet.liquid.w, planet.liquid.x > 1.0), 0.60, remote_ice);
    var op = lit[planet.slot].levels.w * lit[planet.slot].levels.w * fade * s.tile_sea * wet;
    // Flanges cover the gap between straight edges at different mesh
    // resolutions. Keep them over optically deep water. A transparent
    // overlap near shore would refract and tint the same pixel twice.
    if flange && above && (op < 0.999 || depth * min(coef.r, min(coef.g, coef.b)) < 4.4) { discard; }
    var film = 1.0;
    if live && above && sea_frame.axis_x.w > 0.5 && depth < 1.6 && metres < 72.0
        && sea_frame.optical.y < 0.65 && g_footprint_m < 0.21 {
        // The opaque sand and stones include fine displacement. The
        // logical bed need not coincide with the actual depth test.
        let q = projection(in.world_pos);
        let ds = (opaque_at(q.xy).w - q.z) * metres / max(0.00001, q.z);
        let h = max(0.0, ds) * max(0.25, dot(v, up));
        let trust = (1.0 - smoothstep(0.07, 0.21, g_footprint_m))
            * (1.0 - smoothstep(34.0, 72.0, metres)) * (1.0 - smoothstep(0.65, 1.6, depth));
        film = mix(1.0, smoothstep(0.001, 0.082, h), trust);
    }
    var white = 0.0;
    var ice = 0.0;
    let wide_variance = select(0.0, max(0.00012, 3.7 * rough * rough * rough * rough), planet.liquid.x > 1.0);
    var moments = vec4<f32>(0.0, 0.0, 0.0, wide_variance);
    var plate_tint = vec3<f32>(0.5);
    var fracture = 0.0;
    var basal = vec3<f32>(0.015, 0.037, 0.055);
    var crest = 0.0;
    var lip = 0.0;
    var grain = 0.5;
    var detail = 0.0;
    if live {
        let rel = metre_offset(in);
        let p = water_xy(rel);
        let anchor = rel + sea_frame.origin.xyz;
        let fp = g_footprint_m;
        detail = sea_frame.key.z * (1.0 - smoothstep(3000.0, 14000.0, metres));
        coef = mix(coef, sea_frame.extinction.xyz, detail);
        col = mix(col, liquid_colour(), detail);
        ior = mix(ior, sea_frame.optical.x, detail);
        let bubbling = sea_frame.extinction.w * detail;
        let offshore = offshore_caps(p, fp, anchor);
        if detail > 0.0 {
            let u = sea_frame.east.xyz;
            let n = sea_frame.north.xyz;
            // Transfer short facets to the filtered 912 m field when
            // the pixel grows. Otherwise the fine window reflects a
            // bright square around the observer.
            let blur = sea_frame.outer.z * smoothstep(0.16, 0.94, fp);
            let wave = filtered_swell(p, floor_m, tidal_level(in.body_dir), blur);
            if sea_frame.horizon.w > 0.0 {
                let shadow = lee_shadow(p) * detail;
                // Keep skylight, the other stars, reflected clouds and
                // the ambient part of the water return independent.
                let lost = s.sun_at_ground * shadow.x * (planet.atm_flags.y * max(dot(up, l), 0.0));
                s.sun_at_ground *= 1.0 - shadow.x;
                s.e_level = max(vec3<f32>(0.0), s.e_level - lost);
                s.e_direct = max(vec3<f32>(0.0), s.e_direct - 0.58 * lost);
                lip = shadow.y;
            }
            var slopes = wave.yz;
            let facets = travelling_facets(p, facet_dx, facet_dy, metres, anchor - normalize(cross(u,n)) * z);
            slopes += facets.xy;
            var wake = vec4<f32>(0.0);
            if sea_frame.memory.z > 0.0 {
                // The live analytic crest remains outside the transport
                // window. Fade its additional history once at display.
                let h = p / sea_frame.memory.z;
                let margin = smoothstep(0.17, 0.49, length(h));
                if margin < 1.0 {
                    wake = textureSampleLevel(ocean_grid, cloud_map_smp, h + 0.5, 7, 0.0)
                        * (1.0 - margin) * (1.0 - smoothstep(385.0, 720.0, abs(sea_frame.key.w)));
                }
            }
            // The coarse phase describes the surrounding pack. A lead
            // has exposed liquid, mobile capillary waves and a much
            // shorter fetch. Sample coverage only once for both faces.
            var pan: Plate;
            var mobility = sea_frame.breaking.w;
            if sea_frame.optical.y > 0.001 {
                pan = floe(anchor - normalize(cross(u, n)) * z, p, sea_frame.optical.y, fp);
                let free = 1.0 - pan.coverage;
                col = mix(col, open_liquid_colour(), detail * free);
                rough = mix(rough, planet.liquid.w, detail * free);
                // Recover 200 nu from the encoded damping 2 nu k² and wavelength.
                let viscous = 2.53303 * sea_frame.capillary.y * sea_frame.capillary.z * sea_frame.capillary.z;
                mobility = max(mobility, 0.68 * free * inverseSqrt(1.0 + viscous));
            }
            let reach = length(sea_frame.previous.xy) * sea_frame.memory.w;
            let motion_fp = max(fp, 0.026 * reach / (1.0 + reach * 1.14));
            let micro = (0.016 + 0.125 * (1.0 - exp(-0.145 * sea_frame.breaking.z)) + 0.19 * wake.y) * mobility;
            if motion_fp < 0.62 && micro > 0.0005 {
                let heading = u * sea_frame.wind.x + n * sea_frame.wind.y;
                let ripple = fine_slopes(anchor, heading, slopes, motion_fp);
                let aniso = ripple + sea_frame.wind.xy * (0.34 * dot(ripple, sea_frame.wind.xy));
                slopes += aniso * micro;
            }
            // Preserve the energy of the short waves across the edge of
            // the inner cascade. Only keep wavelengths the pixel can see.
            if fp < 2.05 && micro > 0.0005 {
                let far_w = smoothstep(34.0, 98.0, length(p));
                let k = 0.5;
                let q = anchor - sea_frame.drift.xyz + 0.7 * (u * slopes.x + n * slopes.y);
                let fine = local_cells(q * k) - 0.5;
                let roll = local_cells(q * 0.125) - 0.5;
                let residual = fine * (1.0 - smoothstep(0.4, 2.0, fp))
                    + roll * (1.0 - smoothstep(1.6, 8.0, fp)) * (0.16 + 0.95 * far_w);
                slopes += residual * (0.52 + 1.32 * far_w) * micro * (1.0 - smoothstep(0.62, 2.05, fp));
            }
            let hits = max(sea_frame.drift.w, 0.73 * bubbling);
            if hits > 0.005 && fp < 0.86 * sea_frame.capillary.z {
                // Remove wave elevation so impact locations don't skate on a slope.
                let ground_anchor = anchor - normalize(cross(u, n)) * z;
                slopes += drops(ground_anchor, u, n, fp, hits) * mobility;
            }
            // Small rain impacts merge into short random facets beyond
            // the radius where each circular packet can be resolved.
            if hits > 0.03 && fp < 0.16 {
                let t = sea_frame.wind.z * 3.14159265;
                let offset = vec3<f32>(sin(t), cos(t), sin(t * 0.75)) * 1.8;
                let q = anchor * 16.0 + offset;
                let mottling = local_cells(q) - 0.5;
                let energy = 0.18 * hits * mobility * (1.0 - smoothstep(0.016, 0.16, fp));
                slopes += mottling * energy;
            }
            let axis = sea_axis(in, u);
            let crosswind = sea_axis(in, n);
            nw = normalize(up - (axis * slopes.x + crosswind * slopes.y) * detail);
            let variance = slope_budget(p, fp, hits, wake.y, facets.w);
            let wind_axis = axis * sea_frame.wind.x + crosswind * sea_frame.wind.y;
            let spread = 0.245 * smoothstep(0.5, 8.0, sea_frame.breaking.z);
            moments = mix(moments, vec4<f32>(wind_axis * spread, variance), detail);
            crest = clamp((wave.x - sea_frame.east.w) / max(0.07, sea_frame.north.w) * 1.8, 0.0, 1.0);
            let short = smoothstep(0.25, 0.63, facets.z) * 0.45;
            let dissolve = 1.0 - smoothstep(0.43, 2.15, fp);
            let live_fold = max(offshore.x, max(0.65 * in.up.w, wave.w) * dissolve);
            // Compact new caps at the leading face. The wider, older bubble
            // patches move independently in the transport grid. Very short
            // breaking ripples add small bright flecks along both fronts.
            let foam = max(0.47 * bubbling, max(live_fold, short));
            let trail = max(wake.x, 0.09 * wake.y);
            let aerated = max(foam, trail);
            if aerated > 0.004 {
                let base = anchor - normalize(cross(u, n)) * z;
                let film_cell = surface_pattern(base, wave.yz, fp, wake.zw);
                grain = film_cell.x;
                let transport = u * wake.z + n * wake.w;
                let wind = u * sea_frame.wind.x + n * sea_frame.wind.y;
                let exposure = smoothstep(4.0, 19.0, sea_frame.breaking.z);
                let curl = u * wave.y + n * wave.z;
                let vortex = base * 0.5 + 0.34 * curl - transport * 0.074;
                let lobe = foam_cell(vortex + grain * 0.46);
                // Stretch and tear older windrows. A short anisotropic filter
                // in body coordinates leaves the patterns continuous through
                // a change of tangent axes or wrap of the metre anchor.
                let strip = base * 2.0 + curl * 0.82 + vec3<f32>(lobe * 1.6);
                let stretch = wind * 0.82 * exposure;
                let core = foam_cell(strip);
                let edge = (foam_cell(strip - stretch) + foam_cell(strip + stretch)) * 0.5;
                let strand = mix(core, edge, 0.57);
                let fine = mix(strand, 0.5, smoothstep(0.10, 0.61, fp));
                let banks = mix(lobe, 0.5, smoothstep(0.49, 2.0, fp));
                let thickness = grain * 0.40 + fine * 0.32 + banks * 0.28;
                // Concentrate foam in small ragged cells. Filter the
                // threshold rather than losing subpixel white coverage.
                let sigma = mix(0.145, 0.31, smoothstep(0.065, 1.4, fp));
                let flecks = smoothstep(0.59 - sigma, 0.59 + sigma,
                    thickness + 0.134 * foam + 0.038 * trail);
                let residual = trail * (0.085 + 0.66 * flecks);
                let cap = foam * (0.09 + 0.98 * flecks);
                white = detail * min(0.95, max(cap, residual) + 0.095 * min(cap, residual));
                let focus = 1.0 - smoothstep(0.015, 0.125, fp);
                let gas = max(foam, trail * 0.77);
                let broken = thickness + 0.105 * film_cell.z + 0.19 * film_cell.y;
                let clump = smoothstep(0.478, 0.655, broken + 0.137 * gas);
                let filaments = max(clump, film_cell.y * smoothstep(0.2, 0.67, grain + 0.25 * gas));
                let coverage = mix(0.043 * gas, 0.95, filaments) * smoothstep(0.005, 0.99, gas)
                    * (0.88 + 0.12 * smoothstep(0.05, 0.6, length(wave.yz)));
                white = mix(white, detail * coverage, focus * 0.83);
                grain = clamp((thickness - 0.5) * 1.75 + 0.5 + 0.17 * focus * film_cell.z, 0.0, 1.0);
                // Thin patches retreat first. Keep bright rims around
                // the last bubbles as a sheet drains back over the sand.
                let rim = 4.0 * film * (1.0 - film);
                film = clamp(film + rim * (broken - 0.53) * 1.7, 0.0, 1.0);
            }
            if sea_frame.optical.y > 0.001 {
                ice = detail * pan.coverage;
                fracture = pan.fracture;
                let bevel = clamp(length(pan.relief) * 1.35, 0.0, 0.74);
                plate_tint = pan.tint * (1.0 - 0.36 * bevel);
                if !above {
                    // Air pockets and snow strongly attenuate the direct
                    // light. Young bare plates remain blue and translucent.
                    // Interpolate optical thickness rather than albedo.
                    let stable = anchor - normalize(cross(u, n)) * z - sea_frame.drift.xyz;
                    // The congelation layer grows into the water. Scattering
                    // averages out the hard facets of the exposed snow.
                    let keel = local_cells(stable.yzx * 1.5 + vec3<f32>(21.5, 54.2, 28.3));
                    let floc = local_cells(stable * 4.0 + keel.x * 0.58);
                    let facets = local_cells(stable.zxy * 19.0 + 1.22 * floc.x);
                    let brine = local_cells(stable.yzx * 67.0 + 0.73 * facets.y);
                    let pores = 1.0 - smoothstep(0.002, 0.021, fp);
                    let grain_weight = 1.0 - smoothstep(0.013, 0.069, fp);
                    let channels = smoothstep(0.48, 0.82, 0.64 * facets.x + brine.x * 0.36);
                    let crystal = (facets.y - 0.5) * grain_weight + (brine.y - 0.5) * pores;
                    let clear = (0.16 * pores + 0.07 * grain_weight) * channels + 0.67 * fracture;
                    let cap = clamp(dot(pan.tint, vec3<f32>(0.2, 0.54, 0.26)), 0.0, 1.0);
                    let thickness = sea_frame.slab.y * max(0.15, 0.61 + 0.51 * keel.x + 0.37 * pan.ridge);
                    let snow = smoothstep(0.31, 0.85, cap) * (0.62 + 0.57 * floc.x);
                    let loss = vec3<f32>(2.87, 1.17, 0.92) * thickness + snow * 1.57;
                    let energy = (0.34 + 0.22 * floc.y + 0.155 * crystal) * exp(-loss * (1.0 - clear));
                    let slope = (keel - 0.5) * 0.35 + (floc - 0.5) * 0.34 + (facets - 0.5) * grain_weight * 0.19;
                    let normal = normalize(up + axis * slope.x + crosswind * slope.y);
                    let orientation = clamp(0.46 + 0.55 * dot(normal, l) - 0.19 * max(0.0, pan.ridge), 0.2, 1.0);
                    nw = normalize(mix(nw, normal, ice));
                    basal = energy * orientation * mix(vec3<f32>(1.0), vec3<f32>(0.52, 0.87, 1.0), sea_frame.optical.w);
                }
                let coat = up - (axis * pan.relief.x + crosswind * pan.relief.y);
                if above { nw = normalize(mix(nw, coat, ice)); }
                if above && fp < 0.062 && ice > 0.01 {
                    // Pressure ridges retain exposed plate edges. Across the
                    // flatter interior, resolve sintered grains and pockets
                    // of refrozen water only down to the projected footprint.
                    let snow = sea_frame.frost.xyz + rel - normalize(cross(u, n)) * z;
                    let banks = local_cells(snow * 8.0);
                    let kernels = local_cells(snow.zxy * 40.0 + banks.x * 1.27);
                    let cells = local_cells(snow.yzx * 104.0 + banks.y * 3.9 + kernels.x * 0.63);
                    let grains = local_cells(snow * 320.0 + kernels.y * 1.42);
                    let detail_w = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.008, 0.003, 0.0009),
                        vec3<f32>(0.062, 0.018, 0.006), vec3<f32>(fp));
                    let flake = (kernels - 0.5) * detail_w.x;
                    let bead = (cells - 0.5) * detail_w.y;
                    let dust = (grains - 0.5) * detail_w.z;
                    let frost = smoothstep(0.17, 0.82, 0.52 * banks.y + 0.52 * pan.tint.y + 0.18 * sea_frame.frost.w);
                    let pores = (1.0 - smoothstep(0.13, 0.29, cells.y + flake.x * 0.36)) * detail_w.y;
                    let crystal = smoothstep(0.67, 0.91, grains.y + 0.24 * bead.x) * detail_w.z;
                    let salt = (0.5 + frost) * (0.24 * flake.y + 0.32 * bead.y + 0.44 * dust.x);
                    let fleck = (0.49 - 0.24 * frost) * pores
                        + 0.46 * pan.fracture * (1.0 - frost) * detail_w.x;
                    plate_tint *= max(0.3, 1.0 + salt * 0.84 + 0.43 * crystal * frost + 0.081 * frost * detail_w.x);
                    plate_tint = mix(plate_tint, plate_tint * vec3<f32>(0.21, 0.59, 0.73), fleck);
                    let grains_n = flake * 0.21 + bead * 0.34 + dust * 0.43;
                    nw = normalize(nw + (axis * grains_n.x + crosswind * grains_n.y) * ice * (0.34 + 0.86 * frost));
                }
                rough = mix(rough, 0.32 + 0.28 * pan.tint.g, ice);
                moments = mix(moments, vec4<f32>(0.0, 0.0, 0.0, 3.7 * rough * rough * rough * rough), ice);
            }
        }
        white = mix(white, 1.0, clamp(offshore.y, 0.0, 0.64));
    }

    // SE_OCEAN_CAPS in the scripted wind sweep. Keep all classification
    // upstream intact, then expose three thresholds for image analysis.
    if live && sea_frame.caps.z > 0.5 {
        let mask = vec3<f32>(white);
        return vec4<f32>(select(vec3<f32>(0.0), vec3<f32>(1.0), mask > vec3<f32>(0.082, 0.20, 0.46)), 1.0);
    }
    op *= film;
    ice += (1.0 - detail) * remote_ice;
    if in.cam_alt > 2.0 {
        let air = aerial_light(in, nw, moments, ice, detail, live);
        nw = air.normal;
        moments = air.moments;
    }
    let f = (ior - 1.0) / (ior + 1.0);
    let f0 = f * f;
    let sunlit = s.e_level / PI;
    let side_light = clamp(1.0 + dot(l, nw - up) * 0.84, 0.58, 1.36);
    let froth = (0.31 + 0.71 * grain) * vec3<f32>(0.91, 0.97, 1.0) * sunlit * side_light;
    let cover = white * (1.0 - ice) + ice;
    let plate = plate_tint * sunlit * clamp(1.0 + 0.65 * dot(nw - up, l), 0.54, 1.36);
    if above {
        let nv = clamp(abs(dot(nw, v0)), 0.0, 1.0);
        let fres = visible_return(ior, nv, v0, up, moments);
        let facet = normalize(mix(nw, up, smoothstep(0.18, 4.0, g_footprint_m)));
        let reflected_ray = reflect(-v, facet);
        var reflected = sky_on_sea(in, s, up, reflected_ray, l);
        var transmission = vec4<f32>(0.0);
        if live && sea_frame.axis_x.w > 0.5 && metres < 92.0 && cover < 0.98 {
            let range_w = 1.0 - smoothstep(52.0, 92.0, metres);
            // The scene copy has already seen every possible depth tap.
            // In open water use the same distant limit without tracing
            // an empty screen. No CPU query or frame of history is needed.
            var near = true;
            @if(OCEAN_RANGE) { near = sea_nearby != 0u; }
            if near && metres < 41.0 && fres > 0.024 {
                let hit = bank_reflection(in.world_pos, reflected_ray, up);
                reflected = mix(reflected, hit.rgb, hit.w * (1.0 - smoothstep(25.0, 41.0, metres)));
            }
            let water = col * water_fog_light(s);
            var bg = vec4<f32>(water, smoothstep(0.20, 0.83, depth));
            if near { bg = through_water(in.world_pos, v, up, nw, depth, ior, water, port.x); }
            transmission = vec4<f32>(bg.rgb, bg.w * range_w * (1.0 - fres));
        }
        let a = sea_light(s, nw, v, rough, f0, moments);
        // The bed already carries the transmitted light. Add only the
        // light returned by the facets and forward scattering at the crests.
        let shine = a.spec * planet.params.y;
        let back = pow(max(0.0, dot(l, -v0)), 4.0);
        // Low-angle radiance can traverse a thin, open lip. Attenuate
        // each channel over a short oblique path through the crest.
        let chord = clamp(0.16 + 0.72 * sea_frame.north.w, 0.16, 4.3);
        let transmit = exp(-coef * chord) * (vec3<f32>(1.0) - exp(-sea_frame.scatter.xyz * (4.0 * chord)));
        let thin = transmit * s.sun_at_ground * (planet.atm_flags.y / PI * 0.48 * lip * back);
        let bloom = (col * sunlit * (0.14 + 1.38 * back) + thin) * crest * detail;
        // Past several attenuation lengths no ray reaches the bed. A
        // planet can have an ocean deeper than the horizon of the terrain
        // camera. Fill this part of the return here, so a culled sea bottom
        // cannot expose space or the sky. Retain the shorter object rays.
        let path = max(0.0, depth) / sqrt(max(0.1, 1.0 - (1.0 - nv * nv) / (ior * ior)));
        let tau = path * min(coef.r, min(coef.g, coef.b));
        let body = max(0.0, 1.0 - fres - transmission.w) * smoothstep(0.96, 4.2, tau);
        let returned = max(vec3<f32>(0.0), col * water_fog_light(s));
        let wet = shine + reflected * fres + bloom + transmission.rgb * transmission.w + returned * body;
        let alpha = op * mix(fres + transmission.w + body, 1.0, cover);
        let crust = plate + reflected * (0.14 + 0.35 * fracture) * fres + shine * 0.31;
        let result = mix(mix(wet, froth, white), crust, ice) * op;
        return vec4<f32>(finish_haze(in, result, l, s.e_sun, alpha), alpha);
    }
    // Snell's window. Outside the critical angle the interface returns the
    // submerged light, without a fictitious second sky behind the observer.
    let att = exp(-min(vec3<f32>(80.0), metres * coef));
    if flange && max(att.r, max(att.g, att.b)) > 0.05 { discard; }
    let below = col * water_fog_light(s);
    let ray = refract(-v0, -nw, ior);
    var through = below * 0.67;
    if live && sea_frame.axis_y.w > 0.5 && detail > 0.0 && ice < 0.99 {
        let bounce = reflect(-v0, nw);
        through = mix(through, reflected_below(in, up, bounce, depth, below, sunlit, metres), detail);
    }
    if dot(ray, ray) > 0.5 {
        let cos_t = clamp(dot(ray, nw), 0.0, 1.0);
        // Internal dielectric Fresnel rises steeply as the incident
        // angle approaches the critical cone. Use both polarisations.
        let cos_i = clamp(dot(-v0, nw), 0.0, 1.0);
        let rs = (ior * cos_i - cos_t) / max(0.0001, ior * cos_i + cos_t);
        let rp = (cos_i - ior * cos_t) / max(0.0001, cos_i + ior * cos_t);
        let fres = clamp(0.5 * (rs * rs + rp * rp), 0.0, 1.0);
        let glint = s.sun_at_ground * pow(clamp(dot(ray, l), 0.0, 1.0), 760.0);
        through = mix(sky_on_sea(in, s, up, ray, l) + glint, through, fres);
    }
    // Diffuse light through the slab dies quickly as thickness builds.
    // Thinner coloured ice and fissures leave narrow windows overhead.
    let underside = sunlit * mix(vec3<f32>(0.015, 0.037, 0.055), basal, detail)
        + through * (0.002 + fracture * 0.22);
    let interior = mix(mix(through, froth * 0.54, white), underside, ice);
    if live && sea_frame.axis_y.w > 0.5 { return vec4<f32>(interior * op, op); }
    return vec4<f32>(mix(below, interior, att) * op, op);
}
