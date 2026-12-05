// `ReduceTemperature/ComputeReduction` (STF §5.3; ComputeReduction__v0.asm): the temperature readback's later passes:
// max of x, min of y, area-weighted mean of z, sum of w.
import super::grid::{tile_origin, inside, d3d_ftou, d3d_min, d3d_max, local_row, band_area, PI, TAU, FLT_MAX};

// se_core `ComputeReductionConstants` (its own cbuffer: no `channel`, no `useLapse`).
struct ComputeReductionConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    pad5: u32,
    scansize: u32,
    use_area: u32,
    pad6: u32,
    quirks: u32,
    pad7: u32,
    pad8: u32,
    pad9: u32,
}

@group(0) @binding(0) var<uniform> c: ComputeReductionConstants;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var target_map: texture_storage_2d<rgba32float, read_write>;

fn load_source(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(source)) {
        return textureLoad(source, p, 0);
    }
    return vec4<f32>(0.0);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let s = f32(c.scansize);
    let o = tile_origin(f32(id.z), c.grid_size);
    let tts = vec2<f32>(c.tile_size_0, c.tile_size_1) / s;
    let t = vec2<u32>(d3d_ftou(tts.x * o.x + f32(id.x)), d3d_ftou(tts.y * o.y + f32(id.y)));
    let count = c.scansize * c.scansize;
    let base = vec2<f32>(f32(t.x * c.scansize), f32(t.y * c.scansize));
    let inv_s = 1.0 / s;
    let d_lon = TAU / f32(d3d_ftou(c.tile_size_0));
    let d_lat = PI / f32(d3d_ftou(c.tile_size_1));
    let use_area = select(0.0, 1.0, c.use_area != 0u);
    var mx = -FLT_MAX;
    var mn = FLT_MAX;
    var sum_w = 0.0;
    var sum_z = 0.0;
    var sum_area = 0.0;
    for (var k = 0u; k < count; k++) {
        let sx = k % c.scansize;
        let sy = floor(f32(i32(k)) * inv_s);
        let at = vec2<f32>(f32(sx), sy) + base;
        let v = load_source(vec2<u32>(d3d_ftou(at.x), d3d_ftou(at.y)));
        let w = use_area * (band_area(local_row(at.y, c.tile_size_1), d_lat, d_lon) + -1.0) + 1.0;
        mx = d3d_max(mx, v.x);
        mn = d3d_min(mn, v.y);
        sum_z = v.z * w + sum_z;
        sum_w = sum_w + v.w;
        sum_area = w + sum_area;
    }
    let mean = select(sum_z / f32(i32(count)), sum_z / select(1.0, sum_area, 0.0 < sum_area), c.use_area != 0u);
    if inside(t, textureDimensions(target_map)) {
        textureStore(target_map, t, vec4<f32>(mx, mn, mean, sum_w));
    }
}
