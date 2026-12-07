// `MaterialDiffusion/MaterialDiffusion` (STF §5.4.3; MaterialDiffusion__v0.asm): one slot's liquid and gas mixed with
// its four neighbours by their share of the cell totals (composition only; the totals stay), written to tempSurface
// (the job swaps the two maps).
import super::grid::{tile_texel, inside, atlas_skip, band_area, cell_angles, neighbour};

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
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var totalmaterialmap: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(4) var target_map: texture_storage_2d<rgba32float, read_write>;

// D3D reads 0 outside a texture.
fn load_source(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(source)) {
        return textureLoad(source, p, 0);
    }
    return vec4<f32>(0.0);
}

fn load_total(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(totalmaterialmap)) {
        return textureLoad(totalmaterialmap, p, 0);
    }
    return vec4<f32>(0.0);
}

// One phase's change at the cell: `Σ_n 0.25·(ok_n ? pair_n/tot2_n (0 when tot2_n is 0) − fP : 0)·MP / Ω_P`, in the
// asm's order (E + S, then N, then W).
fn exchange(own: vec4<f32>, om: vec4<f32>, tot: vec4<f32>, own_m: f32, tot_p: f32, om_p: f32) -> f32 {
    let pair = own * om + vec4<f32>(own_m);
    let tot2 = tot * om + vec4<f32>(tot_p);
    let ok = (om * tot) * tot_p != vec4<f32>(0.0);
    let f_pair = select(vec4<f32>(0.0), pair / tot2, tot2 != vec4<f32>(0.0));
    let f_p = select(0.0, own_m / tot_p, tot_p != 0.0);
    let t = select(vec4<f32>(0.0), f_pair - vec4<f32>(f_p), ok) * tot_p;
    var d = t.y * 0.25 + t.x * 0.25;
    d = t.z * 0.25 + d;
    d = t.w * 0.25 + d;
    return d / om_p;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let a = f32(index_buffer[id.z]);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    let ns = neighbour(p, ts, 0.0, -1.0);
    let ne = neighbour(p, ts, 1.0, 0.0);
    let nn = neighbour(p, ts, 0.0, 1.0);
    let nw = neighbour(p, ts, -1.0, 0.0);
    let s_s = load_source(ns);
    let s_e = load_source(ne);
    let s_n = load_source(nn);
    let s_w = load_source(nw);
    let t_s = load_total(ns);
    let t_e = load_total(ne);
    let t_n = load_total(nn);
    let t_w = load_total(nw);
    // Each neighbour's solid angle by its absolute row (E and W share the cell's).
    let ang = cell_angles(ts);
    let om_s = band_area(f32(ns.y), ang.y, ang.x);
    let om_n = band_area(f32(nn.y), ang.y, ang.x);
    let om_p = band_area(f32(ne.y), ang.y, ang.x);
    let om = vec4<f32>(om_s, om_p, om_n, om_p);
    var m = load_source(p);
    let tot_p = load_total(p);
    let liquid = exchange(vec4<f32>(s_s.x, s_e.x, s_n.x, s_w.x), om, vec4<f32>(t_s.x, t_e.x, t_n.x, t_w.x), om_p * m.x, om_p * tot_p.x, om_p);
    let gas = exchange(vec4<f32>(s_s.y, s_e.y, s_n.y, s_w.y), om, vec4<f32>(t_s.y, t_e.y, t_n.y, t_w.y), om_p * m.y, om_p * tot_p.y, om_p);
    m.x = liquid + m.x;
    m.y = gas + m.y;
    if inside(p, textureDimensions(target_map)) {
        textureStore(target_map, p, m);
    }
}
