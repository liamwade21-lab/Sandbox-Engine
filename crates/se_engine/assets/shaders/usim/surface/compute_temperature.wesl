// `SurfaceTemperature/ComputeTemperature` (STF §5.2.2; ComputeTemperature__v0.asm): each cell's energy balance for the
// frame (lateral heat flow, insolation, radiation, volume heating) from the datamap into tempSurface (the roles swap
// after the job).
import super::grid::{tile_origin, inside, atlas_skip, fmod_a, d3d_ftou, d3d_sat, fxc_acos, band_area, PI, TAU, HALF_PI, FOUR_PI, INV_PI, SIGMA, d3d_max, d3d_min};
import super::records::{GpuRadiationSource, PerObjectData, PerObjectTransform};

// se_core `ComputeTemperatureConstants`.
struct ComputeTemperatureConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    delta: f32,
    radiative_source_count: f32,
    heat_flow_capacity: f32,
    pad4: f32,
    pad5: f32,
    quirks: u32,
    pad6: u32,
    pad7: u32,
    pad8: u32,
}

@group(0) @binding(0) var<uniform> c: ComputeTemperatureConstants;
@group(0) @binding(1) var<storage, read> radiative_sources: array<GpuRadiationSource>;
@group(0) @binding(2) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(3) var<storage, read> per_object_transform: array<PerObjectTransform>;
@group(0) @binding(4) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(5) var source: texture_2d<f32>;
@group(0) @binding(6) var target_map: texture_storage_2d<rgba32float, read_write>;

fn load_source(p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(source)) {
        return textureLoad(source, p, 0);
    }
    return vec4<f32>(0.0);
}

// STF §5.2.2 `rotate(q, v)` in the asm's order (85-99): `t = c.w·v + v × c.xyz` with `c = (−q.xyz, q.w)`, then
// `q.w·t − (v·c.xyz)·q.xyz + q.xyz × t`.
fn rotate_cell(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let cq = vec4<f32>(-q.x, -q.y, -q.z, q.w);
    let t = v * cq.w + (v.yzx * cq.zxy - v.zxy * cq.yzx);
    let m = -dot(v, cq.xyz);
    let r = t * q.w + m * q.xyz;
    let k = q.yzx * t.zxy - q.zxy * t.yzx;
    return r + k;
}

// A neighbour's local column (asm 102-110, 119-126, 139-146): past the right edge wraps to 0, left of it to the last
// column; on a row beyond a pole the column is mirrored.
fn edge_column(x: f32, pole: bool, tsx: f32) -> f32 {
    let wrapped = select(x, 0.0, x >= tsx);
    let w = select(wrapped, tsx + -1.0, wrapped < 0.0);
    return select(w, ((w * -2.0 + tsx) + -1.0) + w, pole);
}

// The 0.2 cap on a row's explicit step (asm 194-208).
fn capped(s: f32, v: f32) -> f32 {
    return select(v, (0.2 / s) * v, 0.2 < s);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = index_buffer[id.z];
    let af = f32(index);
    if atlas_skip(af, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let o = tile_origin(af, c.grid_size);
    let p = vec2<u32>(d3d_ftou(o.x * ts.x + f32(id.x)), d3d_ftou(o.y * ts.y + f32(id.y)));
    if !inside(p, textureDimensions(target_map)) {
        return;
    }
    let pf = vec2<f32>(f32(p.x), f32(p.y));
    let li = fmod_a(pf.x, ts.x);
    let lj = fmod_a(pf.y, ts.y);
    // (a) geometry
    let dlon = (1.0 / ts.x) * TAU;
    let dlat_h = (1.0 / ts.y) * PI;
    let half_h = (1.0 / ts.y) * HALF_PI;
    let phi = dlon * li;
    let theta = dlat_h * lj;
    let tile_row = floor(pf.y / ts.y);
    let tile_col = floor(pf.x / ts.x);
    let pole_s = (lj + -1.0 >= ts.y) || (lj + -1.0 < 0.0);
    let pole_n = (lj + 1.0 >= ts.y) || (lj + 1.0 < 0.0);
    let s_row = lj + -1.0 + select(0.0, 1.0, pole_s);
    let n_row = lj + 1.0 - select(0.0, 1.0, pole_n);
    let ls = fmod_a(f32(d3d_ftou(tile_row * ts.y + s_row)), ts.y);
    let ln = fmod_a(f32(d3d_ftou(tile_row * ts.y + n_row)), ts.y);
    let pod = per_object_data[index];
    let pot = per_object_transform[index];
    let flow_on = (pod.heating_flags & 2) != 0;
    let heat_on = (pod.heating_flags & 1) != 0;
    let radius = pod.radius;
    let dy = dlat_h * radius;
    let dx_c = radius * (dlon * abs(sin(lj * dlat_h + half_h)));
    let dx_s = radius * (dlon * abs(sin(ls * dlat_h + half_h)));
    let dx_n = radius * (abs(sin(ln * dlat_h + half_h)) * dlon);
    let st = sin(theta);
    let n_local = vec3<f32>(st * cos(phi), sin(phi) * st, cos(theta));
    let q = vec4<f32>(pot.rotation_0, pot.rotation_1, pot.rotation_2, pot.rotation_3);
    let pos = vec3<f32>(pot.position_0, pot.position_1, pot.position_2);
    let normal = rotate_cell(q, n_local);
    let centre = load_source(p);
    let tc = centre.x;
    // (b) neighbours in the same tile.
    let xs = edge_column(li, pole_s, ts.x);
    let p_s = vec2<u32>(d3d_ftou(tile_col * ts.x + xs), d3d_ftou(tile_row * ts.y + s_row));
    let pole_c = lj >= ts.y || lj < 0.0;
    let xe = edge_column(li + 1.0, pole_c, ts.x);
    let p_e = vec2<u32>(d3d_ftou(tile_col * ts.x + xe), d3d_ftou(tile_row * ts.y + lj));
    let xn = edge_column(li, pole_n, ts.x);
    let p_n = vec2<u32>(d3d_ftou(tile_col * ts.x + xn), d3d_ftou(tile_row * ts.y + n_row));
    let xw = edge_column(li + -1.0, pole_c, ts.x);
    let p_w = vec2<u32>(d3d_ftou(tile_col * ts.x + xw), d3d_ftou(tile_row * ts.y + lj));
    let t_s = load_source(p_s).x;
    let t_e = load_source(p_e).x;
    let t_n = load_source(p_n).x;
    let t_w = load_source(p_w).x;
    let d_lon = TAU / f32(d3d_ftou(ts.x));
    let d_lat = PI / f32(d3d_ftou(ts.y));
    let a_s = band_area(f32(p_s.y), d_lat, d_lon);
    let a_c = band_area(f32(p_e.y), d_lat, d_lon);
    let a_n = band_area(f32(p_n.y), d_lat, d_lon);
    // (c) lateral heat flow
    let k = c.delta / c.heat_flow_capacity;
    let inv_dx_c = 1.0 / (dx_c * dx_c);
    let inv_dy = 1.0 / (dy * dy);
    let cx_c = k * inv_dx_c;
    let cy0 = k * inv_dy;
    let inv_dx_s = 1.0 / (dx_s * dx_s);
    let inv_dx_n = 1.0 / (dx_n * dx_n);
    let s_c = k * inv_dx_c + cy0;
    let cx = capped(s_c, cx_c);
    let cy = capped(s_c, cy0);
    let cy_s = capped(k * inv_dx_s + cy0, cy0);
    let cy_n = capped(k * inv_dx_n + cy0, cy0);
    let in_s = select(0.0, a_s * (cy_s * (t_s - tc)), tc < t_s);
    let in_e = select(0.0, a_c * ((t_e - tc) * cx), tc < t_e);
    let in_n = select(0.0, a_n * (cy_n * (t_n - tc)), tc < t_n);
    let in_w = select(0.0, a_c * ((t_w - tc) * cx), tc < t_w);
    // (D3D's max and min drop a NaN: the guards are written out, here and below.)
    let heat_in = d3d_max(in_w + (in_n + (in_e + in_s)), 0.0) / a_c;
    let o_s = select(0.0, (tc - t_s) * cy, t_s < tc);
    let o_e = select(0.0, (tc - t_e) * cx, t_e < tc);
    let o_n = select(0.0, (tc - t_n) * cy, t_n < tc);
    let o_w = select(0.0, (tc - t_w) * cx, t_w < tc);
    let heat_out = d3d_min(d3d_max(o_w + (o_n + (o_e + o_s)), 0.0), tc);
    // (NaN heat_in fails the test: 0.)
    let dt_flow = select(0.0, heat_in - heat_out, heat_in < 887000.0);
    let t = d3d_max(dt_flow * select(0.0, 1.0, flow_on) + tc, 0.0);
    // (d) insolation
    let pole = rotate_cell(q, vec3<f32>(0.0, 0.0, 1.0));
    let lat = lj * dlat_h + -HALF_PI;
    let sin_lat = sin(lat);
    let cos_lat = cos(lat);
    let tan_lat = sin_lat / cos_lat;
    var acc = 0.0;
    var s = 0;
    loop {
        if f32(s) >= c.radiative_source_count {
            break;
        }
        let src = radiative_sources[s];
        s += 1;
        let d = vec3<f32>(src.position_0, src.position_1, src.position_2) - pos;
        let d2 = dot(d, d);
        if 0.0 >= d2 {
            continue;
        }
        if d2 < 999999995904.0 {
            continue;
        }
        let l = inverseSqrt(d2) * d;
        let decl = fxc_acos(d3d_min(d3d_max(dot(l, pole), -1.0), 1.0)) + -HALF_PI;
        let sin_d = sin(decl);
        let cos_d = cos(decl);
        let tan_d = sin_d / cos_d;
        let h0 = fxc_acos(d3d_min(d3d_max(-tan_lat * tan_d, -1.0), 1.0));
        let avg = (sin_lat * h0) * sin_d + sin(h0) * (cos_lat * cos_d);
        let inst = d3d_sat(dot(l, normal));
        let fac = pod.rotation_average * (avg * INV_PI - inst) + inst;
        let flux = src.luminosity / (d2 * FOUR_PI);
        acc = flux * fac + acc;
    }
    // (e) energy balance
    let albedo = 1.0 - d3d_sat(pod.albedo);
    let cmb = pod.non_directional_power / ((radius * radius) * FOUR_PI);
    let f = acc * albedo + cmb;
    let shc = pod.surface_heat_capacity;
    let inst_c = select(0.0, 1.0, shc < 1.0);
    let cs = inst_c * (100000000.0 - shc) + shc;
    let es = (1.0 - pod.emissivity_factor) * SIGMA;
    let a_cs = es / cs;
    let f_cs = f / cs;
    let t2 = t * t;
    let t4 = t2 * t2;
    let num = -a_cs * t4 + f_cs;
    let a4 = a_cs * 4.0;
    let t3 = t * t2;
    let den = (t3 * a4) * c.delta + 1.0;
    let mcp = pod.mass * pod.specific_heat_capacity;
    let rate = num / den + select(0.0, pod.volume_power / mcp, 0.0 < mcp);
    var dt = select(rate * c.delta, t * -0.99, rate * c.delta + t < t * 0.01);
    let teq = exp2(log2(d3d_max(f / es, 0.0)) * 0.25);
    let tn = t + dt;
    let over = (teq < t && tn < teq) || (t < teq && teq < tn);
    let gap = teq - t;
    dt = select(0.0, 1.0, over) * (gap * 0.8 - dt) + dt;
    dt = inst_c * (gap - dt) + dt;
    let t_out = d3d_min(dt * select(0.0, 1.0, heat_on) + t, 100000000.0);
    textureStore(target_map, p, vec4<f32>(t_out, centre.y, centre.z, centre.w));
}
