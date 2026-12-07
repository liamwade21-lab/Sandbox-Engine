// `MaterialInFlow/MaterialInFlow` (STF §5.4.2; MaterialInFlow__v0.asm): one slot's liquid and gas moved by the cells'
// fluxes (each neighbour's flux toward this cell times that neighbour's share of the slot, less this cell's outflow
// times its own share) and the gas by the geostrophic wind. US runs the batch's four slots in place, reading neighbours
// another thread may already have written (a race); the core's contract asks for the values before the dispatch, so
// the game runs one slot per dispatch from its map (`map`, read only) into tempSurface (`target`) and swaps the two
// (throw/surface/kernels.rs `expand`). Solid and snow never flow.
import super::grid::{tile_texel, inside, atlas_skip, d3d_max, d3d_min, d3d_max4, d3d_sat, band_area, cell_angles, neighbour,
    local_y, PI, TAU, HALF_PI};
import super::records::{PerObjectData};

// se_core `FlowConstants`.
struct FlowConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    inverse_tile_size_0: f32,
    inverse_tile_size_1: f32,
    pad1: f32,
    delta: f32,
    quirks: u32,
    pad2: u32,
    pad3: u32,
    pad4: u32,
}

@group(0) @binding(0) var<uniform> c: FlowConstants;
@group(0) @binding(1) var liquidflowmap: texture_2d<f32>;
@group(0) @binding(2) var gasflowmap: texture_2d<f32>;
@group(0) @binding(3) var totalmaterialmap: texture_2d<f32>;
@group(0) @binding(4) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(5) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(6) var map: texture_2d<f32>;
@group(0) @binding(7) var target_map: texture_storage_2d<rgba32float, read_write>;

// D3D reads 0 outside a texture.
fn load_rgba(t: texture_2d<f32>, p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(t)) {
        return textureLoad(t, p, 0);
    }
    return vec4<f32>(0.0);
}

// A slot's share of a cell's total (`div_sat`: 0/0 and a NaN are 0).
fn share(m: vec2<f32>, tot: vec4<f32>) -> vec2<f32> {
    return vec2<f32>(d3d_sat(m.x / tot.x), d3d_sat(m.y / tot.y));
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = index_buffer[id.z];
    let a = f32(index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    let ns = neighbour(p, ts, 0.0, -1.0);
    let ne = neighbour(p, ts, 1.0, 0.0);
    let nn = neighbour(p, ts, 0.0, 1.0);
    let nw = neighbour(p, ts, -1.0, 0.0);
    let ang = cell_angles(ts);
    let om_p = band_area(f32(ne.y), ang.y, ang.x);
    let l = load_rgba(liquidflowmap, p);
    // (D3D's max drops a NaN: written out, here and below.)
    let g_out = d3d_max4(load_rgba(gasflowmap, p), vec4<f32>(0.0));
    let t_s = load_rgba(totalmaterialmap, ns);
    let t_e = load_rgba(totalmaterialmap, ne);
    let t_n = load_rgba(totalmaterialmap, nn);
    let t_w = load_rgba(totalmaterialmap, nw);
    let t_p = load_rgba(totalmaterialmap, p);
    // Flux toward this cell: S's north pipe (its south one across the pole), E's west, N's south (its north across the
    // pole), W's east. quirk kept (STF §5.4.2): the pole test compares the neighbour's absolute row with the thread's
    // local row, right only for tiles in atlas row 0.
    let pole_s = ns.y == id.y;
    let pole_n = nn.y == id.y;
    let lf_s = load_rgba(liquidflowmap, ns);
    let lf_n = load_rgba(liquidflowmap, nn);
    let in_l_s = select(lf_s.z, lf_s.x, pole_s);
    let in_l_e = load_rgba(liquidflowmap, ne).w;
    let in_l_n = select(lf_n.x, lf_n.z, pole_n);
    let in_l_w = load_rgba(liquidflowmap, nw).y;
    let gf_s = d3d_max4(load_rgba(gasflowmap, ns), vec4<f32>(0.0));
    let gf_n = d3d_max4(load_rgba(gasflowmap, nn), vec4<f32>(0.0));
    let in_g_s = select(gf_s.z, gf_s.x, pole_s);
    let in_g_e = d3d_max(load_rgba(gasflowmap, ne).w, 0.0);
    let in_g_n = select(gf_n.x, gf_n.z, pole_n);
    let in_g_w = d3d_max(load_rgba(gasflowmap, nw).y, 0.0);
    // D3D reads 0 for a record outside the buffer.
    var o = PerObjectData();
    if index >= 0 {
        o = per_object_data[index];
    }
    let area = om_p * (o.radius * o.radius);
    let area_g = area / o.surface_gravity;
    let flags = o.material_flags;
    let b_l = f32((flags >> 2u) & 1);
    let b_w = f32((flags >> 3u) & 1);
    let b_g = f32((flags >> 1u) & 1);
    let v = local_y(p, ts) * c.inverse_tile_size_1;
    let dx = o.radius * (abs(sin(v * PI + c.inverse_tile_size_1 * HALF_PI)) * (c.inverse_tile_size_0 * TAU));
    let sum_l = l.w + (l.z + (l.y + l.x));
    let lat = v * PI + -HALF_PI;
    let band = lat < 1.0471976 && -1.0471976 < lat;
    let from_w = band != (o.geostrophic_wind_speed < 0.0);
    let wind = select(0.0, abs(o.geostrophic_wind_speed / dx), 0.0 < dx);
    let w = d3d_min(d3d_max(wind * c.delta, 0.0), 0.9) * b_w;
    let sum_g = g_out.w + (g_out.z + (g_out.y + g_out.x));
    var m = load_rgba(map, p);
    let own_gas = area_g * m.y;
    let m_s = load_rgba(map, ns);
    let m_e = load_rgba(map, ne);
    let m_n = load_rgba(map, nn);
    let m_w = load_rgba(map, nw);
    let f_s = share(m_s.xy, t_s);
    let f_e = share(m_e.xy, t_e);
    let f_n = share(m_n.xy, t_n);
    let f_w = share(m_w.xy, t_w);
    let f_p = share(m.xy, t_p);
    var dl = in_l_e * f_e.x;
    dl = in_l_s * f_s.x + dl;
    dl = in_l_n * f_n.x + dl;
    dl = in_l_w * f_w.x + dl;
    dl = -sum_l * f_p.x + dl;
    m.x = d3d_max(m.x + (b_l * dl) / area, 0.0);
    let up = select(area_g * m_e.y, area_g * m_w.y, from_w);
    let lost = sum_g * f_p.y + w * own_gas;
    var gained = in_g_e * f_e.y;
    gained = in_g_s * f_s.y + gained;
    gained = in_g_n * f_n.y + gained;
    gained = in_g_w * f_w.y + gained;
    gained = w * up + gained;
    // (`g = 0`: `Ag` is infinite and the sum NaN, which D3D's max turns into 0.)
    m.y = d3d_max(b_g * (gained - lost) + own_gas, 0.0) / area_g;
    if inside(p, textureDimensions(target_map)) {
        textureStore(target_map, p, m);
    }
}
