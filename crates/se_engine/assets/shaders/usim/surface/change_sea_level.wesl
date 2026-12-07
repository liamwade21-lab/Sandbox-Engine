// `ChangeSeaLevel/ChangeSeaLevel` (STF §5.6.1; ChangeSeaLevel__v0.asm): each of the tile's records
// `(atlas index, map index, level, fill)` sets that slot's liquid to `max(level − elevation, 0)·|fill|`; a negative
// fill (a newly claimed slot) also clears its gas, solid and snow.
import super::grid::{tile_texel, inside, atlas_skip, d3d_ftoi, d3d_max};
import super::records::{IndexEntry};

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
@group(0) @binding(1) var<storage, read> index_buffer: array<IndexEntry>;
@group(0) @binding(2) var<storage, read> data_buffer: array<vec4<f32>>;
@group(0) @binding(3) var datamap: texture_2d<f32>;
@group(0) @binding(4) var map0: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(5) var map1: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(6) var map2: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(7) var map3: texture_storage_2d<rgba32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let e = index_buffer[id.z];
    let a = f32(e.atlas_index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let p = tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy);
    var elevation = 0.0;
    if inside(p, textureDimensions(datamap)) {
        elevation = textureLoad(datamap, p, 0).y;
    }
    for (var k = 0; k < e.count; k++) {
        let r = data_buffer[e.start + k];
        let s = d3d_ftoi(r.y - c.map_index_offset);
        if s < 0 || 3 < s {
            continue;
        }
        let m = load_slot(s, p);
        // (D3D's max drops a NaN: the guard is written out.)
        let liquid = d3d_max(r.z - elevation, 0.0) * abs(r.w);
        let rest = select(m.yzw, vec3<f32>(0.0), r.w < 0.0);
        store_slot(s, p, vec4<f32>(liquid, rest));
    }
}

// A batch's map by slot: D3D reads 0 outside a texture and drops a write there (a slot past the last material is
// Unity's 4×4 black texture).
fn load_slot(s: i32, p: vec2<u32>) -> vec4<f32> {
    switch s {
        case 0: {
            if inside(p, textureDimensions(map0)) {
                return textureLoad(map0, p);
            }
        }
        case 1: {
            if inside(p, textureDimensions(map1)) {
                return textureLoad(map1, p);
            }
        }
        case 2: {
            if inside(p, textureDimensions(map2)) {
                return textureLoad(map2, p);
            }
        }
        case 3: {
            if inside(p, textureDimensions(map3)) {
                return textureLoad(map3, p);
            }
        }
        default: {}
    }
    return vec4<f32>(0.0);
}

fn store_slot(s: i32, p: vec2<u32>, v: vec4<f32>) {
    switch s {
        case 0: {
            if inside(p, textureDimensions(map0)) {
                textureStore(map0, p, v);
            }
        }
        case 1: {
            if inside(p, textureDimensions(map1)) {
                textureStore(map1, p, v);
            }
        }
        case 2: {
            if inside(p, textureDimensions(map2)) {
                textureStore(map2, p, v);
            }
        }
        case 3: {
            if inside(p, textureDimensions(map3)) {
                textureStore(map3, p, v);
            }
        }
        default: {}
    }
}
