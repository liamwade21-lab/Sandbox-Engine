// `ReOrder/Reorder` (SI §5.2; Reorder__v0.asm): tile `dataBuffer[new]` of the old grid resampled into tile
// `new = indexBuffer[z]` of the new one; bilinear with longitude wrap and pole reflection when `_Displacement > 0`
// (the datamap), nearest otherwise.
import super::grid::{tile_texel, inside, atlas_skip, fmod_a, d3d_ftou, d3d_ftoi};

// se_core `ReorderConstants`.
struct ReorderConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    small_grid_size: f32,
    displacement: f32,
    pad5: f32,
    pad6: f32,
    quirks: u32,
    pad7: u32,
    pad8: u32,
    pad9: u32,
}

@group(0) @binding(0) var<uniform> c: ReorderConstants;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var<storage, read> data_buffer: array<i32>;
@group(0) @binding(3) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(4) var target_map: texture_storage_2d<rgba32float, read_write>;

fn load_source(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(source)) {
        return textureLoad(source, p, 0);
    }
    return vec4<f32>(0.0);
}

// A neighbour's local column (asm 46-65, 85-95): past the right edge wraps to 0, left of it to the last column, and
// on a row beyond a pole the column is mirrored (`oTSx − 1 − x`).
fn edge_column(x: f32, pole: bool, ots_x: f32) -> f32 {
    let wrapped = select(x, 0.0, x >= ots_x);
    let w = select(wrapped, ots_x - 1.0, wrapped < 0.0);
    return select(w, ((w * -2.0 + ots_x) + -1.0) + w, pole);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let new_index = index_buffer[id.z];
    let old_index = data_buffer[new_index];
    if atlas_skip(f32(new_index), c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let fid = vec2<f32>(id.xy);
    let l = vec2<f32>(fmod_a(fid.x, ts.x), fmod_a(fid.y, ts.y));
    // The old tile: its size, and its column (an integer remainder with the index's sign) and row (asm 21-36).
    let ratio = c.grid_size / c.small_grid_size;
    let ots = vec2<f32>(ratio * ts.x, ratio * ts.y);
    let inv_small = 1.0 / c.small_grid_size;
    let small = abs(d3d_ftoi(c.small_grid_size));
    let rem = i32(u32(abs(old_index)) % u32(max(small, 1)));
    let old_col = select(rem, -rem, old_index < 0);
    let old_row = floor(inv_small * f32(old_index));
    let s = vec2<f32>(f32(old_col) * ots.x + ratio * l.x, old_row * ots.y + ratio * l.y);
    var value: vec4<f32>;
    if 0.0 < c.displacement {
        let f0 = floor(s);
        let i0 = vec2<i32>(d3d_ftoi(f0.x), d3d_ftoi(f0.y));
        let fr = s - f0;
        let one_fy = 1.0 - fr.y;
        let one_fx = 1.0 - fr.x;
        let s00 = load_source(vec2<u32>(i0));
        let w10 = fr.x * one_fy;
        let w01 = fr.y * one_fx;
        // The source texel's tile and its local place there (asm 37-45).
        let x0 = f32(u32(i0.x));
        let y0 = f32(u32(i0.y));
        let tile = floor(vec2<f32>(x0 / ots.x, y0 / ots.y));
        let ly0 = fmod_a(y0, ots.y);
        let lx0 = fmod_a(x0, ots.x);
        let pole0 = ly0 < 0.0 || ly0 >= ots.y;
        let ly1 = ly0 + 1.0;
        let pole1 = ly1 < 0.0 || ly1 >= ots.y;
        let x10 = edge_column(lx0 + 1.0, pole0, ots.x);
        let s10 = load_source(vec2<u32>(d3d_ftou(tile.x * ots.x + x10), d3d_ftou(tile.y * ots.y + ly0)));
        var acc = one_fy * one_fx * s00 + w10 * s10;
        let y1 = ly1 - select(0.0, 1.0, pole1);
        let x01 = edge_column(lx0, pole1, ots.x);
        let s01 = load_source(vec2<u32>(d3d_ftou(tile.x * ots.x + x01), d3d_ftou(tile.y * ots.y + y1)));
        acc = w01 * s01 + acc;
        let x11 = edge_column(lx0 + 1.0, pole1, ots.x);
        let s11 = load_source(vec2<u32>(d3d_ftou(tile.x * ots.x + x11), d3d_ftou(tile.y * ots.y + y1)));
        value = (fr.y * fr.x) * s11 + acc;
    } else {
        let f0 = floor(s);
        value = load_source(vec2<u32>(d3d_ftou(f0.x), d3d_ftou(f0.y)));
    }
    // The new tile's texel: its column is not truncated before the `mad` (asm 128-137).
    let g = c.grid_size;
    let a = f32(new_index);
    let col = fmod_a(a, g);
    let row = floor(a / g);
    let p = vec2<u32>(d3d_ftou(ts.x * col + l.x), d3d_ftou(ts.y * row + l.y));
    if inside(p, textureDimensions(target_map)) {
        textureStore(target_map, p, value);
    }
}
