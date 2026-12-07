// `SteadyStateTemperature/SteadyStateTemperature` (STF §5.2.3; SteadyStateTemperature__v0.asm): the "stabilize
// temperature" solution written over the datamap's temperature, in place.
import super::grid::{tile_texel, inside, atlas_skip, fmod_a, d3d_ftoi, d3d_sat, fxc_acos, PI, TAU, HALF_PI, FOUR_PI, INV_PI, SIGMA, d3d_max, d3d_min};
import super::records::{GpuRadiationSource, PerObjectData, PerObjectTransform};

// se_core `SteadyStateConstants`.
struct SteadyStateConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    radiative_source_count: f32,
    pad5: f32,
    pad6: f32,
    pad7: f32,
    quirks: u32,
    pad8: u32,
    pad9: u32,
    pad10: u32,
}

@group(0) @binding(0) var<uniform> c: SteadyStateConstants;
@group(0) @binding(1) var<storage, read> data_buffer: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read> radiative_sources: array<GpuRadiationSource>;
@group(0) @binding(3) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(4) var<storage, read> per_object_transform: array<PerObjectTransform>;
@group(0) @binding(5) var target_map: texture_storage_2d<rgba32float, read_write>;

// As ComputeTemperature's (STF §5.2.2 `rotate`).
fn rotate_cell(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let cq = vec4<f32>(-q.x, -q.y, -q.z, q.w);
    let t = v * cq.w + (v.yzx * cq.zxy - v.zxy * cq.yzx);
    let m = -dot(v, cq.xyz);
    let r = t * q.w + m * q.xyz;
    let k = q.yzx * t.zxy - q.zxy * t.yzx;
    return r + k;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let rec = data_buffer[id.z];
    let a = trunc(rec.x);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let index = d3d_ftoi(rec.x);
    let not_locked = rec.y;
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    if !inside(p, textureDimensions(target_map)) {
        return;
    }
    let d = textureLoad(target_map, p);
    // D3D reads 0 for a record outside the buffer (an atlas index of −1: FR T2.3).
    var pod: PerObjectData;
    var pot: PerObjectTransform;
    if index >= 0 {
        pod = per_object_data[index];
        pot = per_object_transform[index];
    }
    let pf = vec2<f32>(f32(p.x), f32(p.y));
    let u = (1.0 / ts.x) * fmod_a(pf.x, ts.x);
    let v = (1.0 / ts.y) * fmod_a(pf.y, ts.y);
    let phi = u * TAU;
    let theta = v * PI;
    let st = sin(theta);
    let n_local = vec3<f32>(st * cos(phi), sin(phi) * st, cos(theta));
    let q = vec4<f32>(pot.rotation_0, pot.rotation_1, pot.rotation_2, pot.rotation_3);
    let pos = vec3<f32>(pot.position_0, pot.position_1, pot.position_2);
    let normal = rotate_cell(q, n_local);
    let pole = rotate_cell(q, vec3<f32>(0.0, 0.0, 1.0));
    var sum4 = 0.0;
    var best = 0;
    var best_flux = 0.0;
    var i = 0;
    loop {
        if f32(i) >= c.radiative_source_count {
            break;
        }
        let src = radiative_sources[i];
        let dd = vec3<f32>(src.position_0, src.position_1, src.position_2) - pos;
        let d2 = dot(dd, dd);
        if 0.0 >= d2 {
            i += 1;
            continue;
        }
        let flux = src.luminosity / (d2 * FOUR_PI);
        sum4 = flux * 0.25 + sum4;
        best_flux = select(flux, best_flux, i != 0);
        if best_flux < flux {
            best = i;
            best_flux = flux;
        }
        i += 1;
    }
    let albedo = 1.0 - d3d_sat(pod.albedo);
    let abs_star = albedo * sum4;
    let cmb = pod.non_directional_power / ((pod.radius * pod.radius) * FOUR_PI);
    let f = sum4 * albedo + cmb;
    let es = (1.0 - pod.emissivity_factor) * SIGMA;
    // (D3D's max and min drop a NaN: the guards are written out, here and below.)
    let teq = exp2(log2(d3d_max(f / es, 0.0)) * 0.25);
    let src = radiative_sources[best];
    let to = vec3<f32>(src.position_0, src.position_1, src.position_2) - pos;
    let l = inverseSqrt(dot(to, to)) * to;
    let decl = fxc_acos(d3d_min(d3d_max(dot(l, pole), -1.0), 1.0)) + -HALF_PI;
    let sin_d = sin(decl);
    let cos_d = cos(decl);
    let tan_d = sin_d / cos_d;
    let lat = v * PI + -HALF_PI;
    let sin_lat = sin(lat);
    let cos_lat = cos(lat);
    let tan_lat = sin_lat / cos_lat;
    let h0 = fxc_acos(d3d_min(d3d_max(-(tan_lat * tan_d), -1.0), 1.0));
    let avg = (sin_lat * h0) * sin_d + sin(h0) * (cos_d * cos_lat);
    let inst = d3d_sat(dot(l, normal));
    var fac = not_locked * (avg * INV_PI - inst) + inst;
    fac = select(0.0, 1.0, abs_star == 0.0) * (0.25 - fac) + fac;
    textureStore(target_map, p, vec4<f32>((fac * teq) * 4.0, d.y, d.z, d.w));
}
