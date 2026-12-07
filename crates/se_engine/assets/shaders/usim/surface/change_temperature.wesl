// `ChangeTemperature/ChangeTemperature` (STF §5.2.4; ChangeTemperature__v0.asm): a user edit of the datamap's
// temperature, in place.
import super::grid::{tile_texel, inside, atlas_skip, d3d_ftoi, d3d_max, d3d_min};
import super::records::{PerObjectData, Float3};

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
@group(0) @binding(1) var<storage, read> sea_level_temperatures: array<Float3>;
@group(0) @binding(2) var<storage, read> data_buffer: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(4) var datamap: texture_storage_2d<rgba32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let rec = data_buffer[id.z];
    let a = trunc(rec.x);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let p = tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy);
    if !inside(p, textureDimensions(datamap)) {
        return;
    }
    var d = textureLoad(datamap, p);
    let index = d3d_ftoi(rec.x);
    let sc = d3d_ftoi(rec.z);
    // D3D reads 0 for an index outside the buffer.
    var er = 0.0;
    var sl = 0.0;
    var lr = 0.0;
    if index >= 0 {
        let o = per_object_data[index];
        er = o.elevation_range;
        sl = o.sea_level_elevation;
        lr = o.lapse_rate;
    }
    // (D3D's max and min drop a NaN: the guards are written out, here and below.)
    let h = d3d_max(d.y * er - sl, 0.0);
    let t_surface = d3d_max(-h * lr + d.x, 0.0);
    let off = lr * h;
    let t_ref = select(d.x, t_surface, sc == 1);
    let sc_on = select(0.0, 1.0, 0 < sc);
    let value = rec.y;
    let bounds = sea_level_temperatures[id.z];
    var cand: array<f32, 6>;
    cand[0] = t_ref;
    cand[1] = value * t_ref;
    cand[2] = value;
    cand[3] = select(d3d_max(value, t_ref), value, abs(t_ref - bounds.value_0) < 0.1);
    cand[4] = select(d3d_min(value, t_ref), value, abs(t_ref - bounds.value_1) < 0.1);
    cand[5] = d3d_max(value + t_ref, 0.0);
    // (D3D's min drops a NaN: a NaN mode is 5, as US's `min r1.w, r1.w, l(5.0)`, `ftoi`, `x0[r1.w]`.)
    let mode = clamp(d3d_ftoi(d3d_min(rec.w, 5.0)), 0, 5);
    d.x = off * sc_on + cand[mode];
    textureStore(datamap, p, d);
}
