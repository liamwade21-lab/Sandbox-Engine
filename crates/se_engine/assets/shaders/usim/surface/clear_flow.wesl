// `ClearFlow/ClearFlow` and `ClearFlow/ScaleFlow` (STF §5.4.4; ClearFlow__v0.asm, ScaleFlow__v0.asm): a tile's flow
// maps cleared (`ClearFlow`: liquid where `d.y > 0`, gas where `d.z > 0`) or scaled (`ScaleFlow`: liquid by `d.y`, gas
// by `d.z`), record `float4(atlas index, liquid, gas, unused)` per dispatch z.
import super::grid::{tile_texel, inside, atlas_skip};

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
@group(0) @binding(1) var<storage, read> data_buffer: array<vec4<f32>>;
@group(0) @binding(2) var liquid_flow_map: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(3) var gas_flow_map: texture_storage_2d<rgba32float, read_write>;

// The record's tile texel (`round_z` of the atlas index, then the grid maths), or `false` with the T2.3 bit and an
// atlas index outside the grid.
fn record_texel(d: vec4<f32>, id: vec3<u32>, p: ptr<function, vec2<u32>>) -> bool {
    let a = trunc(d.x);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return false;
    }
    *p = tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy);
    return true;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let d = data_buffer[id.z];
    var p = vec2<u32>(0u);
    if !record_texel(d, id, &p) {
        return;
    }
    if 0.0 < d.y && inside(p, textureDimensions(liquid_flow_map)) {
        textureStore(liquid_flow_map, p, vec4<f32>(0.0));
    }
    if 0.0 < d.z && inside(p, textureDimensions(gas_flow_map)) {
        textureStore(gas_flow_map, p, vec4<f32>(0.0));
    }
}

@compute @workgroup_size(8, 8, 1)
fn scale_flow(@builtin(global_invocation_id) id: vec3<u32>) {
    let d = data_buffer[id.z];
    var p = vec2<u32>(0u);
    if !record_texel(d, id, &p) {
        return;
    }
    if inside(p, textureDimensions(liquid_flow_map)) {
        textureStore(liquid_flow_map, p, textureLoad(liquid_flow_map, p) * d.y);
    }
    if inside(p, textureDimensions(gas_flow_map)) {
        textureStore(gas_flow_map, p, textureLoad(gas_flow_map, p) * d.z);
    }
}
