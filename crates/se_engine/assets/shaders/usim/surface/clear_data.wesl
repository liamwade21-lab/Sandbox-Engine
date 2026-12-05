// `ClearData/ClearData` (SI §5.2; ClearData__v0.asm): float4(0) over each listed tile of map0..map3.
import super::grid::{tile_texel, inside, atlas_skip};

// se_core `GridConstants` (32-byte cbuffer, then the quirks word).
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
@group(0) @binding(1) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(2) var map0: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(3) var map1: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(4) var map2: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(5) var map3: texture_storage_2d<rgba32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let a = f32(index_buffer[id.z]);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let p = tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy);
    let zero = vec4<f32>(0.0);
    if inside(p, textureDimensions(map0)) {
        textureStore(map0, p, zero);
    }
    if inside(p, textureDimensions(map1)) {
        textureStore(map1, p, zero);
    }
    if inside(p, textureDimensions(map2)) {
        textureStore(map2, p, zero);
    }
    if inside(p, textureDimensions(map3)) {
        textureStore(map3, p, zero);
    }
}
