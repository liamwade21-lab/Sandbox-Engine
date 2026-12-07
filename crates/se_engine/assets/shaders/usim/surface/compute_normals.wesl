// `GenerateNormals/ComputeNormals` (render only; ComputeNormals__v0.asm): the normal map from the elevation (xy, its
// E-W and S-N slopes over 0.2), blended toward the crater displacement's slopes (over 0.05, when the per-object
// visibility bit 0 is on) by `min(20·|z|, 1)`, and the water surface's slopes in zw, flattened to 0.5 next to dry
// land. RGBA8 as Unity's ARGB32.
import super::grid::{tile_texel, inside, atlas_skip, d3d_min, neighbour};
import super::records::{PerObjectData};

// se_core `GridConstants`.
struct GridConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    quirks: u32,
    pad5: u32,
    pad6: u32,
    pad7: u32,
}

@group(0) @binding(0) var<uniform> c: GridConstants;
@group(0) @binding(1) var data_map: texture_2d<f32>;
@group(0) @binding(2) var water_map: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(4) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(5) var target_map: texture_storage_2d<rgba8unorm, write>;

// D3D reads 0 outside a texture.
fn load_rgba(t: texture_2d<f32>, p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(t)) {
        return textureLoad(t, p, 0);
    }
    return vec4<f32>(0.0);
}

// `normalize(v).xy·0.5 + 0.5` (dp3, rsq).
fn packed(v: vec3<f32>) -> vec2<f32> {
    return (inverseSqrt(dot(v, v)) * v.xy) * 0.5 + 0.5;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = index_buffer[id.z];
    let a = f32(index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    // D3D reads 0 for a record outside the buffer.
    var visible = 0.0;
    if index >= 0 {
        visible = f32(per_object_data[index].visibility_flags & 1);
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    let nw = neighbour(p, ts, -1.0, 0.0);
    let ne = neighbour(p, ts, 1.0, 0.0);
    let ns = neighbour(p, ts, 0.0, -1.0);
    let nn = neighbour(p, ts, 0.0, 1.0);
    let d_w = load_rgba(data_map, nw);
    let d_e = load_rgba(data_map, ne);
    let d_s = load_rgba(data_map, ns);
    let d_n = load_rgba(data_map, nn);
    let water = vec4<f32>(load_rgba(water_map, nw).x, load_rgba(water_map, ne).x, load_rgba(water_map, ns).x, load_rgba(water_map, nn).x);
    let dry = select(vec4<f32>(0.0), vec4<f32>(1.0), water < vec4<f32>(0.0001));
    let elevation = vec4<f32>(d_w.y, d_e.y, d_s.y, d_n.y);
    let crater = vec2<f32>(-d_w.z * visible - visible * -d_e.z, -d_s.z * visible - visible * -d_n.z);
    let surface = elevation + water;
    var wn = packed(vec3<f32>(surface.x - surface.y, surface.z - surface.w, 0.2));
    wn = dry.x * (0.5 - wn) + wn;
    wn = dry.y * (0.5 - wn) + wn;
    wn = dry.z * (0.5 - wn) + wn;
    wn = dry.w * (0.5 - wn) + wn;
    let crater_n = packed(vec3<f32>(crater, 0.05));
    let ground_n = packed(vec3<f32>(elevation.x - elevation.y, elevation.z - elevation.w, 0.2));
    // (D3D's min drops a NaN: written out.)
    let blend = d3d_min(abs(load_rgba(data_map, p).z) * 20.0, 1.0);
    if inside(p, textureDimensions(target_map)) {
        textureStore(target_map, p, vec4<f32>(blend * (crater_n - ground_n) + ground_n, wn));
    }
}
