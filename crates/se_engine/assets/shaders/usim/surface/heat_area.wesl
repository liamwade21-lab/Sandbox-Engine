// `HeatArea/HeatArea` (SI §5.6; HeatArea__v0.asm only, the decompile's WGSL translation failed; line numbers below are
// the .asm's instruction lines): ejection heat, in place on the datamap, with the displacement branches `_Displace`
// selects. Quirk bit T2.3.
import super::grid::{tile_texel, inside, atlas_skip, d3d_sat, d3d_max, is_nan, hav_angle, fxc_acos};
import super::records::{GpuHeat, IndexEntry};

// se_core `HeatAreaConstants`.
struct HeatAreaConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    displace: f32,
    inflation: f32,
    pad5: f32,
    pad6: f32,
    quirks: u32,
    pad7: u32,
    pad8: u32,
    pad9: u32,
}

@group(0) @binding(0) var<uniform> c: HeatAreaConstants;
@group(0) @binding(1) var<storage, read> index_buffer: array<IndexEntry>;
@group(0) @binding(2) var<storage, read> data_buffer: array<GpuHeat>;
@group(0) @binding(3) var datamap: texture_storage_2d<rgba32float, read_write>;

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
    // (23-60) the texel's own angular size.
    let min_radius = (6.2831855 / ts.x) + (6.2831855 / ts.x);
    let cell = vec2<f32>(v + -0.5, u + -0.5);
    let lat = cell.x * 3.1415927;
    let lon = cell.y * 6.2831855;
    let next = vec2<f32>(1.0 / ts.y + v, 1.0 / ts.x + u) + -0.5;
    let lat_next = next.x * 3.1415927;
    let cos_lat = cos(lat);
    let hs = sin((next * vec2<f32>(3.1415927, 6.2831855) - vec2<f32>(lat, lon)) * 0.5);
    let h = (cos(lat_next) * cos_lat) * (hs.y * hs.y) + hs.x * hs.x;
    let half_p = hav_angle(h);
    let pix = half_p + half_p;
    let pix2 = pix * pix;
    let four_half = half_p * 4.0;
    let pix_area = pix2 * 3.1415927;
    let pix_half2 = pix2 * 0.5;
    // (61-65) `_Displace`: above 1 the old displacement mode, above 2 its sign flipped, above 0 the bowl and rim.
    let mode_old = 1.0 < c.displace;
    let step_sign = select(1.0, -1.0, 2.0 < c.displace) * 0.01;
    let mode_bowl = 0.0 < c.displace;
    var z = data.z;
    var t = data.x;
    var y = data.y;
    for (var k = 0; k < entry.count; k++) {
        let r = data_buffer[entry.start + k];
        // (D3D's max drops a NaN: the guards are written out, here and below.)
        let rr = d3d_max(min_radius, r.radius);
        let reach = rr * c.inflation;
        let hp = vec2<f32>((r.position_1 + -0.5) * 3.1415927, (r.position_0 + -0.5) * 6.2831855);
        let ds = sin((cell * vec2<f32>(3.1415927, 6.2831855) - hp) * 0.5);
        let hh = (cos_lat * cos(hp.x)) * (ds.y * ds.y) + ds.x * ds.x;
        let half_t = hav_angle(hh);
        let th = half_t + half_t;
        let outer = rr * c.inflation + pix;
        if outer < th {
            continue;
        }
        // (110-164) how much of the texel's circle the source's circle covers.
        let big = r.radius * c.inflation;
        var overlap = 0.0;
        if !(r.radius * c.inflation + pix < abs(th)) {
            let big2 = big * big;
            let contained = abs(r.radius * c.inflation - pix) >= abs(th);
            let source_covers = contained && big >= pix;
            let texel_covers = contained && big < pix;
            let th2 = abs(th) * abs(th);
            var ca = big * big + th2;
            ca = -pix * pix + ca;
            ca = ca / (abs(th) * big + abs(th) * big);
            let alpha = fxc_acos(ca);
            var cb = pix * pix + th2;
            cb = -big * big + cb;
            cb = cb / (four_half * abs(th));
            let beta = fxc_acos(cb);
            let lens_p = beta * pix2 - pix_half2 * sin(beta + beta);
            let lens_s = alpha * big2 - sin(alpha + alpha) * (big2 * 0.5);
            let lens = lens_p + lens_s;
            overlap = select(select(lens, big2 * 3.1415927, texel_covers), pix_area, source_covers);
        }
        if mode_old {
            // (165-172)
            let near = th < half_p * 2.0 + rr;
            let f = 1.0 - th / rr;
            let ny = -f * step_sign + y;
            let nz = f * step_sign + z;
            if near {
                z = nz;
                y = ny;
            }
        } else {
            // (174-212)
            let qd = th / reach;
            let q = d3d_max(-(qd * qd) * (qd * qd) + 1.0, 0.0);
            let base = q * r.value;
            // (181-184) `eq r8.w, r8.y, r8.y`: a share that is not a number is left out.
            let share = overlap / pix_area;
            let heat = select(base, base * share, !is_nan(share));
            let t_bowl = heat * q + t;
            let inner = th < outer;
            var sb = d3d_sat(th * (1.0 / rr));
            sb = (sb * sb) * (sb * -2.0 + 3.0);
            let bowl = sqrt(-sb * sb + 1.0);
            var sr = d3d_sat((half_t * 2.0 - rr) * (1.0 / (rr * c.inflation - rr)));
            sr = (sr * sr) * (sr * -2.0 + 3.0);
            let rim = 1.0 - 1.0 / inverseSqrt(sr);
            let rim_h = r.rim_height * rim;
            let depth_h = r.depth * bowl;
            let ny = -depth_h * r.hardness + (rim_h * r.hardness + y);
            let nz = depth_h * r.hardness + (-rim_h * r.hardness + z);
            let ny2 = select(y, ny, inner);
            let nz2 = select(z, nz, inner);
            t = select(t + heat, t_bowl, mode_bowl);
            if mode_bowl {
                z = nz2;
                y = ny2;
            }
        }
    }
    textureStore(datamap, p, vec4<f32>(t, d3d_sat(y), min(d3d_max(z, -1.0), 1.0), data.w));
}

