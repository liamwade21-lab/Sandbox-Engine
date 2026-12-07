// `MaterialTransfer/MaterialTransfer` (SI §5.7; MaterialTransfer__v0.asm): each of the tile's deposits adds a
// hemispherical lens of liquid, `1.5·value·sqrt(1 − (θ/R)²)` within the great-circle angle `R = max(2/(G·TSx),
// radius)` of its centre, to every slot of the batch that has a value.
import super::grid::{tile_texel, inside, atlas_skip, d3d_ftoi, d3d_max, hav_angle, PI, TAU};
import super::records::{IndexEntry, GpuMaterialTransfer};

// se_core `MapOffsetConstants`.
struct MapOffsetConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    map_index_offset: f32, // `batchIndex`: 4·batch
    pad5: f32,
    pad6: f32,
    pad7: f32,
    quirks: u32,
    pad8: u32,
    pad9: u32,
    pad10: u32,
}

@group(0) @binding(0) var<uniform> c: MapOffsetConstants;
@group(0) @binding(1) var<storage, read> index_buffer: array<IndexEntry>;
@group(0) @binding(2) var<storage, read> data_buffer: array<GpuMaterialTransfer>;
@group(0) @binding(3) var map0: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(4) var map1: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(5) var map2: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(6) var map3: texture_storage_2d<rgba32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let e = index_buffer[id.z];
    let a = f32(e.atlas_index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    // The thread's place in its tile, (v, u) − 0.5 (asm 19-34).
    let fv = fract(f32(id.y) / ts.y) + -0.5;
    let fu = fract(f32(id.x) / ts.x) + -0.5;
    let cos_lat = cos(fv * PI);
    // `2/DX`: a uv distance compared with radians (SI §5.7, kept).
    let min_radius = (1.0 / (c.grid_size * ts.x)) * 2.0;
    for (var k = 0; k < e.count; k++) {
        let r = data_buffer[e.start + k];
        let lat_r = (r.position_1 + -0.5) * PI;
        let lon_r = (r.position_0 + -0.5) * TAU;
        let half_lat = sin((fv * PI - lat_r) * 0.5);
        let half_lon = sin((fu * TAU - lon_r) * 0.5);
        let h = (cos_lat * cos(lat_r)) * (half_lon * half_lon) + half_lat * half_lat;
        let ha = hav_angle(h);
        let th = ha + ha;
        for (var j = 0; j < 4; j++) {
            let idx = d3d_ftoi(f32(j) + c.map_index_offset);
            // (D3D's immediate-constant reads past the matrix give 0.)
            var value = 0.0;
            var radius = 0.0;
            if 0 <= idx && idx < 16 {
                value = r.mat_value[idx];
                radius = r.mat_radius[idx];
            }
            // (D3D's max drops a NaN radius: the guard is written out.)
            let reach = d3d_max(min_radius, radius);
            if 0.0 < value && th < reach {
                let q = th / reach;
                var m = load_slot(j, p);
                m.x = (value * 1.5) * sqrt(-q * q + 1.0) + m.x;
                store_slot(j, p, m);
            }
        }
    }
}

// A batch's map by slot: D3D reads 0 outside a texture and drops a write there (a slot past the last material is
// Unity's 4×4 black texture).
fn load_slot(s: i32, p: vec2<u32>) -> vec4<f32> {
    switch s {
        case 0: {
            if inside(p, textureDimensions(map0)) {
                return textureLoad(map0, p);
            }
        }
        case 1: {
            if inside(p, textureDimensions(map1)) {
                return textureLoad(map1, p);
            }
        }
        case 2: {
            if inside(p, textureDimensions(map2)) {
                return textureLoad(map2, p);
            }
        }
        case 3: {
            if inside(p, textureDimensions(map3)) {
                return textureLoad(map3, p);
            }
        }
        default: {}
    }
    return vec4<f32>(0.0);
}

fn store_slot(s: i32, p: vec2<u32>, v: vec4<f32>) {
    switch s {
        case 0: {
            if inside(p, textureDimensions(map0)) {
                textureStore(map0, p, v);
            }
        }
        case 1: {
            if inside(p, textureDimensions(map1)) {
                textureStore(map1, p, v);
            }
        }
        case 2: {
            if inside(p, textureDimensions(map2)) {
                textureStore(map2, p, v);
            }
        }
        case 3: {
            if inside(p, textureDimensions(map3)) {
                textureStore(map3, p, v);
            }
        }
        default: {}
    }
}
