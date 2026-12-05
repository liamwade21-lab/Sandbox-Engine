// `CombineMaterials/CombineMaterials` (SI §5.8; CombineMaterials__v0.asm): `target = Σ map`, the first batch
// (`_MapIndexOffset == 0`) writing, later ones adding.
import super::grid::{tile_texel, inside, atlas_skip};

// se_core `MapOffsetConstants`.
struct MapOffsetConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    map_index_offset: f32,
    pad5: f32,
    pad6: f32,
    pad7: f32,
    quirks: u32,
    pad8: u32,
    pad9: u32,
    pad10: u32,
}

@group(0) @binding(0) var<uniform> c: MapOffsetConstants;
@group(0) @binding(1) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(2) var map0: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(3) var map1: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(4) var map2: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(5) var map3: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(6) var target_map: texture_storage_2d<rgba32float, read_write>;

// D3D reads 0 outside a texture (a batch slot past the last material is Unity's 4×4 black texture).
fn load0(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(map0)) {
        return textureLoad(map0, p);
    }
    return vec4<f32>(0.0);
}

fn load1(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(map1)) {
        return textureLoad(map1, p);
    }
    return vec4<f32>(0.0);
}

fn load2(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(map2)) {
        return textureLoad(map2, p);
    }
    return vec4<f32>(0.0);
}

fn load3(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(map3)) {
        return textureLoad(map3, p);
    }
    return vec4<f32>(0.0);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let a = f32(index_buffer[id.z]);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let p = tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy);
    if !inside(p, textureDimensions(target_map)) {
        return;
    }
    var acc = select(textureLoad(target_map, p), vec4<f32>(0.0), c.map_index_offset == 0.0);
    acc = load0(p) + acc;
    acc = acc + load1(p);
    acc = acc + load2(p);
    acc = acc + load3(p);
    textureStore(target_map, p, acc);
}
