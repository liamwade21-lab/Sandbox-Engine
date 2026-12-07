// `ChangeMaterialVolume/ChangeMaterialVolume` (SI §5.8; ChangeMaterialVolume__v0.asm): each of the tile's records
// `GPUVolumeChange { mode, (atlas, map index), value }` on its slot: mode 0 sets x y z to the value (w kept), mode 1
// scales each by a value ≥ 0 or sets it to |value| for a negative one (w kept only while value.x ≠ 0), mode 2 turns
// the gas into `SurfaceGravity·y / (cell area·R²)`.
import super::grid::{tile_texel, inside, atlas_skip, d3d_ftoi, band_area, cell_angles};
import super::records::{IndexEntry, GpuVolumeChange, PerObjectData};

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
    map_index_offset: f32,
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
@group(0) @binding(2) var<storage, read> data_buffer: array<GpuVolumeChange>;
@group(0) @binding(3) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(4) var map0: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(5) var map1: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(6) var map2: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(7) var map3: texture_storage_2d<rgba32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let e = index_buffer[id.z];
    let a = f32(e.atlas_index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    // D3D reads 0 for a record outside the buffer.
    var radius = 0.0;
    var gravity = 0.0;
    if e.atlas_index >= 0 {
        radius = per_object_data[e.atlas_index].radius;
        gravity = per_object_data[e.atlas_index].surface_gravity;
    }
    // The cell's solid angle by its global row, times R².
    let ang = cell_angles(ts);
    let area_r2 = band_area(f32(p.y), ang.y, ang.x) * (radius * radius);
    for (var k = 0; k < e.count; k++) {
        let r = data_buffer[e.start + k];
        let s = d3d_ftoi(r.index_1 - c.map_index_offset);
        if s < 0 || 3 < s {
            continue;
        }
        let m = load_slot(s, p);
        let value = vec3<f32>(r.value_0, r.value_1, r.value_2);
        let scaled = vec4<f32>(select(-value, value * m.xyz, value >= vec3<f32>(0.0)), m.w * select(0.0, 1.0, r.value_0 != 0.0));
        let gas = vec4<f32>(m.x, select(m.y, (gravity * m.y) / area_r2, r.mode == 2.0), m.z, m.w);
        let changed = select(gas, scaled, r.mode == 1.0);
        store_slot(s, p, select(changed, vec4<f32>(value, m.w), r.mode == 0.0));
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
