// `ReplaceMaterial/ReplaceMaterial` (SI §5.8; ReplaceMaterial__v0.asm): for each of the tile's records whose
// `(value_1, value_2)` is `_MapIndexPair`, `map1 += map0` and `map0 = 0`.
import super::grid::{tile_texel, inside, atlas_skip};
import super::records::{IndexEntry, Float3};

// se_core `ReplaceMaterialConstants`.
struct ReplaceMaterialConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    map_index_pair_0: f32,
    map_index_pair_1: f32,
    pad5: f32,
    pad6: f32,
    quirks: u32,
    pad7: u32,
    pad8: u32,
    pad9: u32,
}

@group(0) @binding(0) var<uniform> c: ReplaceMaterialConstants;
@group(0) @binding(1) var<storage, read> index_buffer: array<IndexEntry>;
@group(0) @binding(2) var<storage, read> data_buffer: array<Float3>;
@group(0) @binding(3) var map0: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(4) var map1: texture_storage_2d<rgba32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let e = index_buffer[id.z];
    let a = f32(e.atlas_index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let p = tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy);
    if !inside(p, textureDimensions(map0)) || !inside(p, textureDimensions(map1)) {
        return;
    }
    for (var k = 0; k < e.count; k++) {
        let r = data_buffer[e.start + k];
        let d = vec2<f32>(r.value_1, r.value_2) - vec2<f32>(c.map_index_pair_0, c.map_index_pair_1);
        if dot(d, d) != 0.0 {
            continue;
        }
        let from_map = textureLoad(map0, p);
        let to_map = textureLoad(map1, p);
        textureStore(map0, p, vec4<f32>(0.0));
        textureStore(map1, p, from_map + to_map);
    }
}
