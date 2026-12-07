// `ImpactArea/ImpactArea` (SI §5.5; ImpactArea__v0.asm, line numbers below are the .asm's instruction lines): an impact
// heats its area, digs its crater and marks the rim, in place on the datamap. Quirk bits T2.2 (the crater's centre
// texel) and T2.3 (the atlas-index guard).
import super::grid::{tile_texel, inside, atlas_skip, d3d_sat, d3d_min, d3d_max, fxc_atan_poly, hav_angle, PI, TAU, HALF_PI, QUIRK_T2_2};
import super::records::{GpuImpact, IndexEntry};

// se_core `ImpactAreaConstants`.
struct ImpactAreaConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    inflation: f32,
    crater_depth: f32,
    pad5: f32,
    pad6: f32,
    quirks: u32,
    pad7: u32,
    pad8: u32,
    pad9: u32,
}

@group(0) @binding(0) var<uniform> c: ImpactAreaConstants;
@group(0) @binding(1) var<storage, read> index_buffer: array<IndexEntry>;
@group(0) @binding(2) var<storage, read> data_buffer: array<GpuImpact>;
@group(0) @binding(3) var datamap: texture_storage_2d<rgba32float, read_write>;

// SI §3.1's direction of a latitude and longitude: `(sin lon·cos lat, sin lat, cos lon·cos lat)`.
fn direction(lat: f32, lon: f32) -> vec3<f32> {
    let cl = cos(lat);
    return vec3<f32>(sin(lon) * cl, sin(lat), cos(lon) * cl);
}

// fxc's atan2(y, x) (asm 112-134); the centre texel's `atan2(0, 0)` is NaN on D3D (FR T2.2).
fn fxc_atan2(y: f32, x: f32) -> f32 {
    let a = d3d_min(abs(y), abs(x));
    let b = d3d_max(abs(y), abs(x));
    let t = a * (1.0 / b);
    let poly = fxc_atan_poly(t * t);
    let swap = select(0.0, (t * poly) * -2.0 + HALF_PI, abs(x) < abs(y));
    var r = t * poly + swap;
    r = r + select(0.0, -3.1415927, x < -x);
    let mn = d3d_min(y, x);
    let mx = d3d_max(y, x);
    return select(r, -r, mx >= -mx && mn < -mn);
}

// The 1D gradient noise of the crater's rim (asm 136-162), at `x`.
fn perlin1d(x: f32) -> f32 {
    let f = floor(x);
    let cell = vec2<f32>(f, f + 1.0);
    let fr = vec2<f32>(x - cell.x, x - cell.y);
    let both = vec4<f32>(cell, cell);
    var h = both - floor(both * 0.014084507) * 71.0;
    h = h + 26.0;
    h = h * h;
    h = h * vec4<f32>(27.252684, 27.252684, 40.31574, 40.31574);
    h = fract(h);
    h = h + -0.49999;
    let h2 = h * h;
    let inv_len = 1.0 / sqrt(h2.zw + h2.xy);
    let g = inv_len * (fr * h.xy);
    let gs = g * 1.4142135;
    let x3 = fr.x * fr.x * fr.x;
    let fade = fr.x * (fr.x * 6.0 + -15.0) + 10.0;
    let w1 = x3 * fade;
    let w0 = -x3 * fade + 1.0;
    return gs.x * w0 + gs.y * w1;
}

// The 2D gradient noise of the central peak (asm 178-209), at `pt`.
fn perlin2d(pt: vec2<f32>) -> f32 {
    let f = floor(pt);
    let cell = vec4<f32>(f, f + 1.0);
    let fr = vec4<f32>(pt.x, pt.y, pt.x, pt.y) - cell;
    var h = cell - floor(cell * 0.014084507) * 71.0;
    h = h + vec4<f32>(26.0, 161.0, 26.0, 161.0);
    h = h * h;
    let hh = h.yyww * h.xzxz;
    let gx = fract(hh * 0.0010513747) + -0.49999;
    let gy = fract(hh * 0.0015553312) + -0.49999;
    let inv_len = 1.0 / sqrt(gx * gx + gy * gy);
    var g = fr.yyww * gy;
    g = gx * fr.xzxz + g;
    g = g * inv_len;
    g = g * 1.4142135;
    let f3 = fr.xy * fr.xy * fr.xy;
    let fade = fr.xy * (fr.xy * 6.0 + -15.0) + 10.0;
    let s = fade * f3;
    let one = -f3 * fade + 1.0;
    let w = vec4<f32>(one.y, one.y, s.y, s.y) * vec4<f32>(one.x, s.x, one.x, s.x);
    return dot(g, w);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let entry = index_buffer[id.z];
    let a = f32(entry.atlas_index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    if !inside(p, textureDimensions(datamap)) {
        return;
    }
    let data = textureLoad(datamap, p);
    let v = fract(f32(id.y) / ts.y);
    let u = fract(f32(id.x) / ts.x);
    let lat = (v + -0.5) * 3.1415927;
    let lon = (u + -0.5) * 6.2831855;
    let cos_lat = cos(lat);
    let pt = direction(lat, lon);
    let pixel = 6.2831855 / ts.x;
    let inv_dx = 1.0 / (c.grid_size * ts.x);
    let edge = pixel * 4.0;
    var t_now = data.x;
    var y = data.y;
    var z = data.z;
    var w = data.w;
    for (var k = 0; k < entry.count; k++) {
        let r = data_buffer[entry.start + k];
        let sec_lon = (r.secondary_position_0 + -0.5) * 6.2831855;
        let sec_lat = (r.secondary_position_1 + -0.5) * 3.1415927;
        let main_lon = (r.main_position_0 + -0.5) * 6.2831855;
        let main_lat = (r.main_position_1 + -0.5) * 3.1415927;
        let cos_sec = cos(sec_lat);
        let sp = direction(sec_lat, sec_lon);
        let mp = direction(main_lat, main_lon);
        // (56-66) the distance to the impact's segment and to its main point.
        let ms = mp - sp;
        let ps = pt - sp;
        let ts_seg = d3d_sat(dot(ms, ps) / dot(ms, ms));
        let seg = ts_seg * ms + sp;
        let to_main = mp - pt;
        let to_seg = seg - pt;
        let d_main = sqrt(dot(to_main, to_main));
        let d_seg = sqrt(dot(to_seg, to_seg));
        // (67-97) the heat inside the inflated area.
        let r_seg = ts_seg * (r.main_radius - r.secondary_radius) + r.secondary_radius;
        let main_inflated = r.main_radius * c.inflation;
        let seg_inflated = r_seg * c.inflation;
        let d = d3d_min(-r_seg * c.inflation + d_seg, -r.main_radius * c.inflation + d_main);
        let q = d3d_min(d_main / main_inflated, d_seg / seg_inflated);
        let q2 = q * q;
        var heat = r.temperature_change * d3d_sat(-q2 * q2 + 1.0);
        if 0.0 < pixel * 4.0 + d {
            let e = d / edge;
            heat = heat * (1.0 - exp2((e * e) * -1.442695));
        }
        if 0.0 < r.kinetic {
            let kk = r.kinetic / t_now;
            // (D3D's min drops a NaN: the guard is written out.)
            heat = d3d_min(kk * kk, 1.0) * heat;
        }
        let t1 = select(t_now, heat + t_now, d < 0.0);
        // (98-233) the crater.
        if d_seg < r.crater_radius * c.inflation {
            let d_lat = (r.main_position_1 + -0.5) * 3.1415927 - lat;
            let x = (u + -0.5) * 6.2831855 - main_lon;
            let sgn = f32(i32(0.0 < x) - i32(x < 0.0));
            let wrap = select(0.0, 1.0, 3.1415927 < abs(x));
            let lon_w = -(sgn * wrap) * 6.2831855 + lon;
            let d_lon = (r.main_position_0 + -0.5) * 6.2831855 - lon_w;
            var ang0 = fxc_atan2(d_lat, d_lon);
            // FR T2.2: `atan2(0, 0) = 0` at the crater's centre texel (US: NaN, no bowl).
            if (c.quirks & QUIRK_T2_2) != 0u && d_lat == 0.0 && d_lon == 0.0 {
                ang0 = 0.0;
            }
            let ang = ang0 + 3.1415927;
            let n1 = perlin1d(ang * 3.1830988) * 0.05;
            let rho = d_seg / r.crater_radius;
            let rho_max = d_seg / r.max_crater_radius;
            let sa = d3d_sat((rho + -0.6) * 2.5000002);
            let sb = d3d_sat((rho_max + -0.2) * -5.0);
            let ka = sa * -2.0 + 3.0;
            let kb = sb * -2.0 + 3.0;
            let s1 = (sa * sa) * ka;
            let s2 = (sb * sb) * kb;
            let rho2 = (n1 * s1 + 1.0) * rho;
            let kk = d3d_sat(r.max_crater_radius * 0.63661975);
            let kd = kk * c.crater_depth;
            var m8 = 1.0 - kk;
            m8 = m8 * m8;
            m8 = m8 * m8;
            m8 = m8 * m8;
            let depth = m8 * kd;
            let n2 = perlin2d(vec2<f32>((r.main_position_1 + -0.5) * 31.415928, (r.main_position_0 + -0.5) * 62.831856));
            let cs = d3d_sat(depth * 5.0);
            let ss = (cs * cs) * (cs * -2.0 + 3.0);
            let peak = ss * (n2 * n2);
            let r2 = rho2 * rho2;
            let bowl = select(0.0, r2 * r2 + -1.0, rho2 < 1.0);
            let shape = peak * s2 + bowl;
            let dh = shape * depth;
            y = dh * r.crater_fraction + y;
            let m = d3d_max(z, -dh);
            let e = depth * shape + m;
            let ex = exp2((e * e) * -144.2695);
            let keep = (-ka * (sa * sa) + 1.0) * ex;
            z = keep * (-depth * shape - m) + m;
            w = d3d_max(w, (abs(depth) * s1) * 0.1);
        }
        // (235-269) the ring's floor temperature.
        let hs = sin(vec2<f32>((v + -0.5) * 3.1415927 - sec_lat, (u + -0.5) * 6.2831855 - sec_lon) * 0.5);
        let h = (cos_lat * cos_sec) * (hs.y * hs.y) + hs.x * hs.x;
        let half_angle = hav_angle(h);
        let th = half_angle + half_angle;
        let ring = r.intersection_ring;
        let band = r.max_intersection_ring * 0.1;
        let in_ring = th < r.max_intersection_ring * 0.1 + ring && inv_dx < ring;
        let rr = d3d_sat(-((half_angle * 2.0 - ring) / band) + 1.0);
        t_now = select(t1, d3d_max(rr * r.ring_temperature, t1), in_ring);
    }
    let out_z = min(d3d_max(z, -1.0), 1.0);
    textureStore(datamap, p, vec4<f32>(t_now, d3d_sat(y), out_z, d3d_sat(w)));
}
