// `MaterialOutFlow/MaterialOutFlow` (STF §5.4.1; MaterialOutFlow__v0.asm): each cell's outgoing liquid and gas flux to
// S, E, N, W (x y z w), driven by the drop of the column top (liquid) or of the total gas pressure (gas), the influence
// difference and the tidal/centrifugal pull, decayed per frame (0.9 / 0.97) and limited by what the cell holds. FR
// T2.9's limiters sit beside US's behind their quirk bits.
import super::grid::{tile_texel, inside, atlas_skip, d3d_max, d3d_min, d3d_max4, band_area, cell_angles, neighbour, local_y, fmod_a,
    PI, TAU, HALF_PI, QUIRK_T2_9_FLOW_LIMITER_LIQUID, QUIRK_T2_9_FLOW_LIMITER_GAS};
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
@group(0) @binding(1) var datamap: texture_2d<f32>;
@group(0) @binding(2) var totalmaterialmap: texture_2d<f32>;
@group(0) @binding(3) var influencemap: texture_2d<f32>;
@group(0) @binding(4) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(5) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(6) var liquidflowmap: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(7) var gasflowmap: texture_storage_2d<rgba32float, read_write>;

// D3D reads 0 outside a texture.
fn load_rgba(t: texture_2d<f32>, p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(t)) {
        return textureLoad(t, p, 0);
    }
    return vec4<f32>(0.0);
}

// The column top `(datamap.y + tot.x) + tot.z` at a texel.
fn column(p: vec2<u32>) -> f32 {
    let t = load_rgba(totalmaterialmap, p);
    return t.z + (load_rgba(datamap, p).y + t.x);
}

fn cross3(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(a.y * b.z - b.y * a.z, a.z * b.x - b.z * a.x, a.x * b.y - b.x * a.y);
}

// The pull's pipes `(max(−aN, 0), max(aE, 0), max(aN, 0), max(−aE, 0))` (D3D's max drops a NaN: written out).
fn pipes(acc: vec3<f32>, e_n: vec3<f32>, sin_ph: f32, cos_ph: f32) -> vec4<f32> {
    let a_n = dot(acc, e_n);
    let a_e = acc.x * -cos_ph + acc.z * -sin_ph;
    return vec4<f32>(d3d_max(-a_n, 0.0), d3d_max(a_e, 0.0), d3d_max(a_n, 0.0), d3d_max(-a_e, 0.0));
}

fn sum4(v: vec4<f32>) -> f32 {
    return v.w + (v.z + (v.y + v.x));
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
    if !inside(p, textureDimensions(liquidflowmap)) || !inside(p, textureDimensions(gasflowmap)) {
        return;
    }
    let ns = neighbour(p, ts, 0.0, -1.0);
    let ne = neighbour(p, ts, 1.0, 0.0);
    let nn = neighbour(p, ts, 0.0, 1.0);
    let nw = neighbour(p, ts, -1.0, 0.0);
    let h = vec4<f32>(column(ns), column(ne), column(nn), column(nw));
    let gas = vec4<f32>(load_rgba(totalmaterialmap, ns).y, load_rgba(totalmaterialmap, ne).y, load_rgba(totalmaterialmap, nn).y, load_rgba(totalmaterialmap, nw).y);
    let inf = vec4<f32>(load_rgba(influencemap, ns).x, load_rgba(influencemap, ne).x, load_rgba(influencemap, nn).x, load_rgba(influencemap, nw).x);
    let tot_p = load_rgba(totalmaterialmap, p);
    let d_inf = vec4<f32>(load_rgba(influencemap, p).x) - inf;
    let dh = vec4<f32>(tot_p.z + (load_rgba(datamap, p).y + tot_p.x)) - h;
    // D3D reads 0 for a record outside the buffer.
    var o = PerObjectData();
    if index >= 0 {
        o = per_object_data[index];
    }
    // The cell's E-W width at its row centre (m), and its place by the row's lower edge (STF §5.4: mixed, kept).
    let ly = local_y(p, ts);
    let lx = fmod_a(f32(p.x), ts.x);
    let v = ly * c.inverse_tile_size_1;
    let kx = c.inverse_tile_size_0 * TAU;
    let dx = o.radius * (abs(sin(v * PI + c.inverse_tile_size_1 * HALF_PI)) * kx);
    let dx2 = dx * dx;
    let k3 = dx2 * 0.001;
    let k6 = dx2 * 0.0000010000001;
    let g = o.surface_gravity;
    var fl = dh * (k3 * g) + k6 * (d_inf * 1000000.0);
    let th = v * PI;
    let ph = kx * lx;
    let sin_ph = sin(ph);
    let cos_ph = cos(ph);
    let sin_th = sin(th);
    let cos_th = cos(th);
    let r = o.radius * vec3<f32>(sin_th * -sin_ph, cos_th, sin_th * cos_ph);
    let e_n = vec3<f32>(cos_th * -sin_ph, -sin_th, cos_th * cos_ph);
    let flags = o.simulation_flags;
    let b1 = f32((flags >> 1u) & 1);
    let b2 = f32((flags >> 2u) & 1);
    let b3 = f32((flags >> 3u) & 1);
    let b4 = f32((flags >> 4u) & 1);
    let spin = vec3<f32>(o.spin_vector_0, o.spin_vector_1, o.spin_vector_2);
    let w_l = spin * b1;
    let w_g = spin * b2;
    // TidalTensor·r by rows (the matrix is column-major), each row scaled by its switch first.
    let row0 = vec3<f32>(o.tidal_tensor_0, o.tidal_tensor_3, o.tidal_tensor_6);
    let row1 = vec3<f32>(o.tidal_tensor_1, o.tidal_tensor_4, o.tidal_tensor_7);
    let row2 = vec3<f32>(o.tidal_tensor_2, o.tidal_tensor_5, o.tidal_tensor_8);
    let tide_l = vec3<f32>(dot(b3 * row0, r), dot(b3 * row1, r), dot(b3 * row2, r));
    let tide_g = vec3<f32>(dot(b4 * row0, r), dot(b4 * row1, r), dot(b4 * row2, r));
    let acc_l = tide_l - cross3(w_l, cross3(w_l, r));
    fl = pipes(acc_l, e_n, sin_ph, cos_ph) * k3 + fl;
    // (D3D's min drops a NaN `sqrt(9.80665/g)`: written out.)
    let dt_l = d3d_min(sqrt(9.80665 / g), c.delta);
    fl = fl * dt_l;
    let lf = d3d_max4(textureLoad(liquidflowmap, p) * 0.9 + fl, vec4<f32>(0.0));
    let sum_l = sum4(lf);
    let out_l = dt_l * sum_l;
    let ang = cell_angles(ts);
    let area = band_area(f32(ne.y), ang.y, ang.x) * (o.radius * o.radius);
    let held_l = area * tot_p.x;
    let held_g = area * tot_p.y;
    var s_l = select(0.0, d3d_min(held_l / out_l, 1.0), 0.0 < out_l);
    if (c.quirks & QUIRK_T2_9_FLOW_LIMITER_LIQUID) != 0u {
        // FR T2.9 (liquid): `sL = (0 < ΣLf) ? min(A·liq / (max(dtL, 1)·ΣLf), 1) : 0` (a NaN dropped as D3D's
        // min and max drop it, as US's own limiter above).
        s_l = select(0.0, d3d_min(held_l / (d3d_max(dt_l, 1.0) * sum_l), 1.0), 0.0 < sum_l);
    }
    textureStore(liquidflowmap, p, lf * s_l);
    // Gas.
    let d_gas = vec4<f32>(tot_p.y) - gas;
    let acc_g = tide_g - cross3(w_g, cross3(w_g, r));
    let fg = pipes(acc_g, e_n, sin_ph, cos_ph) * k3 + (d_gas * k3 + (k3 * d_inf) * 10000000.0);
    let dt_g = d3d_min(c.delta, 1.0);
    let gf = d3d_max4(textureLoad(gasflowmap, p) * 0.97 + fg * dt_g, vec4<f32>(0.0));
    let sum_g = sum4(gf);
    let out_g = dt_g * sum_g;
    var s_g = select(0.0, d3d_min((held_g / g) / out_g, 1.0), 0.0 < out_g);
    if (c.quirks & QUIRK_T2_9_FLOW_LIMITER_GAS) != 0u {
        // FR T2.9 (gas): `sG = (0 < ΣGf) ? min((A·gas/g)·(1 − f) / ΣGf, 1) : 0`, f MaterialInFlow's wind fraction
        // (computed as it does: `material_in_flow.wesl` `wind_fraction`).
        let f = wind_fraction(o, dx);
        s_g = select(0.0, d3d_min(((held_g / g) * (1.0 - f)) / sum_g, 1.0), 0.0 < sum_g);
    }
    textureStore(gasflowmap, p, gf * s_g);
}

// MaterialInFlow's wind fraction (its `.asm` 147-160): `min(max(|wind/dx|·Δ, 0), 0.9)·bW`, 0 where dx ≤ 0.
fn wind_fraction(o: PerObjectData, dx: f32) -> f32 {
    let bw = f32((o.material_flags >> 3u) & 1);
    let w = select(0.0, abs(o.geostrophic_wind_speed / dx), 0.0 < dx);
    return d3d_min(d3d_max(w * c.delta, 0.0), 0.9) * bw;
}
