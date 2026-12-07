// `ReduceTemperature/SelectChannel` (STF §5.3; SelectChannel__v0.asm): the temperature readback's first pass, a channel
// of the datamap (lapse-corrected to the surface with `useLapse`): (max, min, area mean, sum).
import super::grid::{tile_origin, inside, d3d_ftou, d3d_min, d3d_max, local_row, band_area, PI, TAU, FLT_MAX};
import super::records::{PerObjectData};

// se_core `SelectChannelConstants`.
struct SelectChannelConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    channel: u32,
    scansize: u32,
    use_area: u32,
    use_lapse: u32,
    quirks: u32,
    pad5: u32,
    pad6: u32,
    pad7: u32,
}

@group(0) @binding(0) var<uniform> c: SelectChannelConstants;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(3) var target_map: texture_storage_2d<rgba32float, read_write>;

fn load_source(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(source)) {
        return textureLoad(source, p, 0);
    }
    return vec4<f32>(0.0);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let s = f32(c.scansize);
    let use_area = f32(c.use_area);
    let use_lapse = f32(c.use_lapse);
    let o = tile_origin(f32(id.z), c.grid_size);
    let tts = vec2<f32>(c.tile_size_0, c.tile_size_1) / s;
    let t = vec2<u32>(d3d_ftou(tts.x * o.x + f32(id.x)), d3d_ftou(tts.y * o.y + f32(id.y)));
    let count = c.scansize * c.scansize;
    let base = vec2<f32>(f32(t.x * c.scansize), f32(t.y * c.scansize));
    let inv_s = 1.0 / s;
    let pod = per_object_data[id.z];
    let er = pod.elevation_range;
    let sl = pod.sea_level_elevation;
    let lr = pod.lapse_rate;
    let d_lon = TAU / f32(d3d_ftou(c.tile_size_0));
    let d_lat = PI / f32(d3d_ftou(c.tile_size_1));
    var one_hot = vec4<f32>(0.0);
    one_hot[min(c.channel, 3u)] = 1.0;
    var mx = -FLT_MAX;
    var mn = FLT_MAX;
    var sum = 0.0;
    var sum_w = 0.0;
    var sum_area = 0.0;
    for (var k = 0u; k < count; k++) {
        let sx = k % c.scansize;
        let sy = floor(f32(i32(k)) * inv_s);
        let at = vec2<f32>(f32(sx), sy) + base;
        let v = load_source(vec2<u32>(d3d_ftou(at.x), d3d_ftou(at.y)));
        var value = dot(v, one_hot);
        let w = use_area * (band_area(local_row(at.y, c.tile_size_1), d_lat, d_lon) + -1.0) + 1.0;
        // (D3D's max drops a NaN: the guards are written out.)
        let h = d3d_max(v.y * er - sl, 0.0);
        let lapsed = d3d_max(-h * lr + value, 0.0);
        value = use_lapse * (lapsed - value) + value;
        mx = d3d_max(value, mx);
        mn = d3d_min(value, mn);
        sum_w = value * w + sum_w;
        sum = value + sum;
        sum_area = w + sum_area;
    }
    let mean = select(sum_w / f32(i32(count)), sum_w / select(1.0, sum_area, 0.0 < sum_area), 0u < c.use_area);
    if inside(t, textureDimensions(target_map)) {
        textureStore(target_map, t, vec4<f32>(mx, mn, mean, sum));
    }
}
