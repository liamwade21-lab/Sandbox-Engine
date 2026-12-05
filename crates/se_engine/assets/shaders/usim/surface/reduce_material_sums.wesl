// `ReduceMaterialSums/ReduceMaterialSums` (SI §5.9; ReduceMaterialSums__v0.asm): four material maps at a time, every
// pass: Σ of x, y, z (area-weighted with `useArea`, the first pass), w = 0.
import super::grid::{tile_origin, inside, d3d_ftou, local_row, band_area, PI, TAU};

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
@group(0) @binding(2) var source1: texture_2d<f32>;
@group(0) @binding(3) var source2: texture_2d<f32>;
@group(0) @binding(4) var source3: texture_2d<f32>;
@group(0) @binding(5) var target_map: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(6) var target1: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(7) var target2: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(8) var target3: texture_storage_2d<rgba32float, read_write>;

fn load_in(t: texture_2d<f32>, p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(t)) {
        return textureLoad(t, p, 0);
    }
    return vec4<f32>(0.0);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let s = f32(c.scansize);
    let use_area = f32(c.use_area);
    let o = tile_origin(f32(id.z), c.grid_size);
    let tts = vec2<f32>(c.tile_size_0, c.tile_size_1) / s;
    let t = vec2<u32>(d3d_ftou(tts.x * o.x + f32(id.x)), d3d_ftou(tts.y * o.y + f32(id.y)));
    let count = c.scansize * c.scansize;
    let base = vec2<f32>(f32(t.x * c.scansize), f32(t.y * c.scansize));
    let inv_s = 1.0 / s;
    let d_lon = TAU / f32(d3d_ftou(c.tile_size_0));
    let d_lat = PI / f32(d3d_ftou(c.tile_size_1));
    var a0 = vec3<f32>(0.0);
    var a1 = vec3<f32>(0.0);
    var a2 = vec3<f32>(0.0);
    var a3 = vec3<f32>(0.0);
    for (var k = 0u; k < count; k++) {
        let sx = k % c.scansize;
        let sy = floor(f32(i32(k)) * inv_s);
        let at = vec2<f32>(f32(sx), sy) + base;
        let w = use_area * (band_area(local_row(at.y, c.tile_size_1), d_lat, d_lon) + -1.0) + 1.0;
        let q = vec2<u32>(d3d_ftou(at.x), d3d_ftou(at.y));
        a0 = load_in(source, q).xyz * w + a0;
        a1 = load_in(source1, q).xyz * w + a1;
        a2 = load_in(source2, q).xyz * w + a2;
        a3 = load_in(source3, q).xyz * w + a3;
    }
    if inside(t, textureDimensions(target_map)) {
        textureStore(target_map, t, vec4<f32>(a0, 0.0));
    }
    if inside(t, textureDimensions(target1)) {
        textureStore(target1, t, vec4<f32>(a1, 0.0));
    }
    if inside(t, textureDimensions(target2)) {
        textureStore(target2, t, vec4<f32>(a2, 0.0));
    }
    if inside(t, textureDimensions(target3)) {
        textureStore(target3, t, vec4<f32>(a3, 0.0));
    }
}
