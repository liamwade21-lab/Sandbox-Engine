// `ReduceSeaLevelCurve/ReduceSeaLevelCurve` and `ComputeSumReduction` (STF §5.6.2; their __v0.asm): the volume to fill
// the tile to levels 0.3, 0.4, 0.6, 0.8 (first pass), then plain sums.
import super::grid::{tile_origin, inside, d3d_ftou, local_row, band_area, PI, TAU, d3d_max4};

// se_core `SeaLevelCurveConstants`.
struct SeaLevelCurveConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    scansize: u32,
    pad5: u32,
    pad6: u32,
    pad7: u32,
    quirks: u32,
    pad8: u32,
    pad9: u32,
    pad10: u32,
}

@group(0) @binding(0) var<uniform> c: SeaLevelCurveConstants;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var target_map: texture_storage_2d<rgba32float, read_write>;

fn load_source(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(source)) {
        return textureLoad(source, p, 0);
    }
    return vec4<f32>(0.0);
}

fn target_texel(id: vec3<u32>, s: f32) -> vec2<u32> {
    let o = tile_origin(f32(id.z), c.grid_size);
    let tts = vec2<f32>(c.tile_size_0, c.tile_size_1) / s;
    return vec2<u32>(d3d_ftou(tts.x * o.x + f32(id.x)), d3d_ftou(tts.y * o.y + f32(id.y)));
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let s = f32(c.scansize);
    let t = target_texel(id, s);
    let count = c.scansize * c.scansize;
    let base = vec2<f32>(f32(t.x * c.scansize), f32(t.y * c.scansize));
    let inv_s = 1.0 / s;
    let d_lon = TAU / f32(d3d_ftou(c.tile_size_0));
    let d_lat = PI / f32(d3d_ftou(c.tile_size_1));
    var acc = vec4<f32>(0.0);
    for (var k = 0u; k < count; k++) {
        let sx = k % c.scansize;
        let sy = floor(f32(i32(k)) * inv_s);
        let at = vec2<f32>(f32(sx), sy) + base;
        let y = load_source(vec2<u32>(d3d_ftou(at.x), d3d_ftou(at.y))).y;
        let positive = select(0.0, 1.0, 0.0 < y);
        let area = band_area(local_row(at.y, c.tile_size_1), d_lat, d_lon);
        // (D3D's max drops a NaN: the guard is written out.)
        let fill = d3d_max4(-positive * y + vec4<f32>(0.3, 0.4, 0.6, 0.8), vec4<f32>(0.0));
        acc = fill * area + acc;
    }
    if inside(t, textureDimensions(target_map)) {
        textureStore(target_map, t, acc);
    }
}

@compute @workgroup_size(8, 8, 1)
fn compute_sum_reduction(@builtin(global_invocation_id) id: vec3<u32>) {
    let s = f32(c.scansize);
    let t = target_texel(id, s);
    let count = c.scansize * c.scansize;
    let base = vec2<f32>(f32(t.x * c.scansize), f32(t.y * c.scansize));
    let inv_s = 1.0 / s;
    var acc = vec4<f32>(0.0);
    for (var k = 0u; k < count; k++) {
        let sx = k % c.scansize;
        let sy = floor(f32(i32(k)) * inv_s);
        let at = vec2<f32>(f32(sx), sy) + base;
        acc = acc + load_source(vec2<u32>(d3d_ftou(at.x), d3d_ftou(at.y)));
    }
    if inside(t, textureDimensions(target_map)) {
        textureStore(target_map, t, acc);
    }
}
