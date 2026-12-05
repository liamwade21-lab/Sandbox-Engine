// `CopyFromArray/CopyFromArray` (seeding.md §4.1; CopyFromArray__v0.asm): texture k (`dataBuffer[z] = int2(atlas, k)`)
// copied over the tile, all four channels. The port's sources are seeds exactly the tile's size, so texel (i, j) is
// copied straight (seeding.md §4.1 "Port"): US's linear sampling at the texel corner would blur it by half a texel.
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
@group(0) @binding(1) var texture0: texture_2d<f32>;
@group(0) @binding(2) var texture1: texture_2d<f32>;
@group(0) @binding(3) var texture2: texture_2d<f32>;
@group(0) @binding(4) var texture3: texture_2d<f32>;
@group(0) @binding(5) var texture4: texture_2d<f32>;
@group(0) @binding(6) var<storage, read> data_buffer: array<vec2<i32>>;
@group(0) @binding(7) var target_map: texture_storage_2d<rgba32float, read_write>;

fn load_seed(k: i32, p: vec2<u32>) -> vec4<f32> {
    switch k {
        case 0: {
            if inside(p, textureDimensions(texture0)) {
                return textureLoad(texture0, p, 0);
            }
        }
        case 1: {
            if inside(p, textureDimensions(texture1)) {
                return textureLoad(texture1, p, 0);
            }
        }
        case 2: {
            if inside(p, textureDimensions(texture2)) {
                return textureLoad(texture2, p, 0);
            }
        }
        case 3: {
            if inside(p, textureDimensions(texture3)) {
                return textureLoad(texture3, p, 0);
            }
        }
        case 4: {
            if inside(p, textureDimensions(texture4)) {
                return textureLoad(texture4, p, 0);
            }
        }
        default: {}
    }
    return vec4<f32>(0.0);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let rec = data_buffer[id.z];
    let a = f32(rec.x);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let p = tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy);
    if inside(p, textureDimensions(target_map)) {
        textureStore(target_map, p, load_seed(rec.y, id.xy));
    }
}
