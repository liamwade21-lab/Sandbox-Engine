// `ReduceElevation/ReduceElevation` and `SecondPass` (SI §5.9; ReduceElevation__v0.asm, SecondPass__v0.asm): each
// target texel reduces a `scansize`² block of its tile in the source: (max, min, mean, Σ e·dΩ) elevation.
import super::grid::{tile_origin, inside, d3d_ftou, d3d_min, d3d_max, local_row, band_area, PI, TAU, FLT_MAX};

// se_core `ReduceConstants`.
struct ReduceConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    scansize: u32,
    use_area: u32,
    pad5: u32,
    pad6: u32,
    quirks: u32,
    pad7: u32,
    pad8: u32,
    pad9: u32,
}

@group(0) @binding(0) var<uniform> c: ReduceConstants;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var target_map: texture_storage_2d<rgba32float, read_write>;

fn load_source(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(source)) {
        return textureLoad(source, p, 0);
    }
    return vec4<f32>(0.0);
}

// The target texel this thread writes: `ftou((TS / s)·(col, row) + id)`.
fn target_texel(id: vec3<u32>, s: f32) -> vec2<u32> {
    let o = tile_origin(f32(id.z), c.grid_size);
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1) / s;
    return vec2<u32>(d3d_ftou(ts.x * o.x + f32(id.x)), d3d_ftou(ts.y * o.y + f32(id.y)));
}

// The first pass: elevations at or below 0 count as 0 (and as no area) (SI §5.9).
@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let s = f32(c.scansize);
    let use_area = f32(c.use_area);
    let t = target_texel(id, s);
    let count = c.scansize * c.scansize;
    let base = vec2<f32>(f32(t.x * c.scansize), f32(t.y * c.scansize));
    let inv_s = 1.0 / s;
    let d_lon = TAU / f32(d3d_ftou(c.tile_size_0));
    let d_lat = PI / f32(d3d_ftou(c.tile_size_1));
    var mn = FLT_MAX;
    var mx = -FLT_MAX;
    var sum_e = 0.0;
    var sum_area = 0.0;
    var sum_y = 0.0;
    for (var k = 0u; k < count; k++) {
        let sx = k % c.scansize;
        let sy = floor(f32(i32(k)) * inv_s);
        let at = vec2<f32>(f32(sx), sy) + base;
        let y = load_source(vec2<u32>(d3d_ftou(at.x), d3d_ftou(at.y))).y;
        let positive = select(0.0, 1.0, 0.0 < y);
        let e = y * positive;
        let w = use_area * (band_area(local_row(at.y, c.tile_size_1), d_lat, d_lon) + -1.0) + 1.0;
        mx = d3d_max(mx, e);
        mn = d3d_min(mn, e);
        sum_e = e * w + sum_e;
        sum_y = y * w + sum_y;
        sum_area = w * positive + sum_area;
    }
    let low = select(0.0, 1.0, 0.0 < mn) * (mn + -100.0) + 100.0;
    let mean = select(sum_e / f32(i32(count)), sum_e / select(1.0, sum_area, 0.0 < sum_area), 0u < c.use_area);
    if inside(t, textureDimensions(target_map)) {
        textureStore(target_map, t, vec4<f32>(mx, low, mean, sum_y));
    }
}

// The later passes: max of x, min of y, area-weighted mean of z, sum of w.
@compute @workgroup_size(8, 8, 1)
fn second_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let s = f32(c.scansize);
    let t = target_texel(id, s);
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
