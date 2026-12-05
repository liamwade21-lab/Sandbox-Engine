// `StartingTemperature/StartingTemperature` (STF §5.2.1; StartingTemperature__v0.asm): `0.86·T` at the poles to
// `1.0383·T` at the equator, y and z kept, w reset to 0.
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
@group(0) @binding(1) var<storage, read> data_buffer: array<vec2<f32>>;
@group(0) @binding(2) var target_map: texture_storage_2d<rgba32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let rec = data_buffer[id.z];
    let a = trunc(rec.x);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let t = rec.y;
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    // The row from the thread id: `frac(id.y / TSy)·TSy` (asm 20-22).
    let lj = fract(f32(id.y) / ts.y) * ts.y;
    if !inside(p, textureDimensions(target_map)) {
        return;
    }
    let d = textureLoad(target_map, p);
    let s = sin((3.1415927 / ts.y) * lj);
    let x = (abs(s) * (t * 0.13999999)) * 1.2732395 + t * 0.86;
    textureStore(target_map, p, vec4<f32>(x, d.y, d.z, 0.0));
}
