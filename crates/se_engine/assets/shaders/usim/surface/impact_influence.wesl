// `ImpactArea/ImpactInfluence` (SI §5.5; ImpactInfluence__v0.asm): an impact's pressure influence added to the influence
// map. Quirk bit T2.3.
import super::grid::{tile_texel, inside, atlas_skip, hav_angle, d3d_max};
import super::records::{GpuImpact, IndexEntry};

// se_core `GridConstants48` (its own 48-byte cbuffer).
struct GridConstants48 {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    pad5: f32,
    pad6: f32,
    pad7: f32,
    pad8: f32,
    quirks: u32,
    pad9: u32,
    pad10: u32,
    pad11: u32,
}

@group(0) @binding(0) var<uniform> c: GridConstants48;
@group(0) @binding(1) var<storage, read> index_buffer: array<IndexEntry>;
@group(0) @binding(2) var<storage, read> data_buffer: array<GpuImpact>;
@group(0) @binding(3) var influence_map: texture_storage_2d<r32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let entry = index_buffer[id.z];
    let a = f32(entry.atlas_index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    if !inside(p, textureDimensions(influence_map)) {
        return;
    }
    let v = fract(f32(id.y) / ts.y);
    let u = fract(f32(id.x) / ts.x);
    let inv_dx = 1.0 / (c.grid_size * ts.x);
    // (25-54) half the angle across one texel's diagonal.
    let lat = (v + -0.5) * 3.1415927;
    let lon = (u + -0.5) * 6.2831855;
    let next = vec2<f32>(inv_dx + v, inv_dx + u) + -0.5;
    let lat_next = next.x * 3.1415927;
    let hs = sin((next * vec2<f32>(3.1415927, 6.2831855) - vec2<f32>(lat, lon)) * 0.5);
    let cos_lat = cos(lat);
    let h = (cos(lat_next) * cos_lat) * (hs.y * hs.y) + hs.x * hs.x;
    let pixel_half = hav_angle(h);
    let two_dx = inv_dx + inv_dx;
    var acc = 0.0;
    for (var k = 0; k < entry.count; k++) {
        let r = data_buffer[entry.start + k];
        // (D3D's max drops a NaN: the guard is written out.)
        let reach = d3d_max(two_dx, r.main_radius);
        let main_lat = (r.main_position_1 + -0.5) * 3.1415927;
        let main_lon = (r.main_position_0 + -0.5) * 6.2831855;
        let ms = sin((vec2<f32>(v + -0.5, u + -0.5) * vec2<f32>(3.1415927, 6.2831855) - vec2<f32>(main_lat, main_lon)) * 0.5);
        let hm = (cos_lat * cos(main_lat)) * (ms.y * ms.y) + ms.x * ms.x;
        let half_m = hav_angle(hm);
        let th = half_m + half_m;
        let rr = pixel_half * 2.0 + reach;
        let q = th / rr;
        let q2 = q * q;
        let add = (-q2 * q2 + 1.0) * r.pressure_factor + acc;
        acc = select(acc, add, th < rr);
    }
    let old = textureLoad(influence_map, p).x;
    textureStore(influence_map, p, vec4<f32>(acc + old, 0.0, 0.0, 0.0));
}
