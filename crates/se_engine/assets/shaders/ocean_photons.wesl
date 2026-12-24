// Snell refraction of bundles of sunlight. Two samples per linear texel
// on the source plane, four receiving depths. The tangent map follows the
// flat ray so that a low sun does not push the whole map out of the grid.
import super::ocean_common::{OceanFrame, LIGHT_DEPTHS};
import super::ocean_sampling::pressure_field;

@group(0) @binding(0) var<storage, read> frame: OceanFrame;
@group(0) @binding(1) var grids: texture_2d_array<f32>;
@group(0) @binding(2) var linear_clamp: sampler;
@group(0) @binding(3) var out_light: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var<storage, read_write> flux: array<atomic<u32>>;

fn tap(p: vec2<f32>, index: i32, span: f32) -> vec4<f32> {
    return textureSampleLevel(grids, linear_clamp, p / span + 0.5, index, 0.0);
}

// Finite ray footprint. Accumulate fixed point irradiance rather than
// picking a single ray when many wave facets focus on the same texel.
fn deposit(at: vec2<f32>, plane: u32, n: u32, energy: f32) {
    let base = floor(at);
    if min(base.x, base.y) < 0.0 || max(base.x, base.y) >= f32(n - 1u) { return; }
    let f = at - base;
    let b = (plane * n + u32(base.y)) * n + u32(base.x);
    let lo = energy * (1.0 - f.y);
    let hi = energy * f.y;
    atomicAdd(&flux[b], u32(lo * (1.0 - f.x) + 0.5));
    atomicAdd(&flux[b + 1u], u32(lo * f.x + 0.5));
    atomicAdd(&flux[b + n], u32(hi * (1.0 - f.x) + 0.5));
    atomicAdd(&flux[b + n + 1u], u32(hi * f.x + 0.5));
}

@compute @workgroup_size(8,8,1)
fn refract_light(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = u32(frame.photons.z);
    let uv = (vec2<f32>(id.xy) + 0.5) * 0.5;
    let density = frame.photons.z / frame.beam.z;
    let p = (uv - frame.photons.z * 0.5) / density + frame.photons.xy;
    let broad = tap(p, 0, frame.spans.x) + tap(p, 1, frame.spans.y);
    let ripples = tap(p, 2, frame.spans.z);
    var slope = broad.yz + ripples.yz;
    var transmission = 1.0;
    if frame.scale.w > 0.0 {
        let pulse = pressure_field(grids, linear_clamp, p, frame.adjust.zw, frame.spans.y, false);
        slope += pulse.yz;
        transmission -= 0.78 * clamp(pulse.w, 0.0, 1.0);
    }
    let light = vec3<f32>(dot(frame.axis_x.xyz, frame.light.xyz),
        dot(frame.axis_y.xyz, frame.light.xyz), frame.beam.w);
    let normal = normalize(vec3<f32>(-slope, 1.0));
    let eta = 1.0 / max(frame.optical.x, 1.001);
    let ray = refract(-light, normal, eta);
    let slope_ray = (ray.xy / max(0.24, -ray.z) + frame.beam.xy) * density;
    // Horizontal source texels have larger projected area on a sunward
    // slope. At a grazing angle self shadowing limits projected energy.
    let projected = 1.0 - dot(light.xy, slope) / max(0.21, light.z);
    let energy = 1024.0 * clamp(projected, 0.0, 2.25) * transmission;
    let pos = uv - 0.5;
    deposit(pos + slope_ray * LIGHT_DEPTHS.x, 0u, n, energy);
    deposit(pos + slope_ray * LIGHT_DEPTHS.y, 1u, n, energy);
    deposit(pos + slope_ray * LIGHT_DEPTHS.z, 2u, n, energy);
    deposit(pos + slope_ray * LIGHT_DEPTHS.w, 3u, n, energy);
}

@compute @workgroup_size(8,8,1)
fn resolve_light(@builtin(global_invocation_id) id: vec3<u32>) {
    let side = u32(frame.photons.z);
    let i = id.y * side + id.x;
    let stride = side * side;
    let energy = vec4<u32>(
        atomicExchange(&flux[i], 0u),
        atomicExchange(&flux[i + stride], 0u),
        atomicExchange(&flux[i + stride * 2u], 0u),
        atomicExchange(&flux[i + stride * 3u], 0u));
    // Zero means the neutral, unfocused field (including at first use).
    let contrast = vec4<f32>(energy) * (1.0 / 4096.0) - 1.0;
    textureStore(out_light, vec2<i32>(id.xy), min(contrast, vec4<f32>(9.0)));
}
