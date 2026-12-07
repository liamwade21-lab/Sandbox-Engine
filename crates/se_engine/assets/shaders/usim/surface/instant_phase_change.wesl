// `InstantPhaseChange/InstantPhaseChange` (STF §5.5.2; InstantPhaseChange__v0.asm): a one-shot request per record
// `(atlas index, map index, phase)` turning a slot's material all to gas (1), liquid (2), solid (3), or to its
// equilibrium at the cell's temperature (4, Clausius-Clapeyron); per unit area. Other phase values write the texel
// back unchanged.
import super::grid::{tile_texel, inside, atlas_skip, d3d_ftoi, d3d_ftou, d3d_max, d3d_min};
import super::records::{IndexEntry, Float3, PerObjectData, MaterialParams, MaterialIndices};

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
@group(0) @binding(1) var datamap: texture_2d<f32>;
@group(0) @binding(2) var<storage, read> index_buffer: array<IndexEntry>;
@group(0) @binding(3) var<storage, read> data_buffer: array<Float3>;
@group(0) @binding(4) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(5) var<storage, read> material_indices: array<MaterialIndices>;
@group(0) @binding(6) var<storage, read> material_data: array<MaterialParams>;
@group(0) @binding(7) var map0: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(8) var map1: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(9) var map2: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(10) var map3: texture_storage_2d<rgba32float, read_write>;

fn flag(b: bool) -> f32 {
    return select(0.0, 1.0, b);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let e = index_buffer[id.z];
    let a = f32(e.atlas_index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let p = tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy);
    var t = 0.0;
    var e_n = 0.0;
    if inside(p, textureDimensions(datamap)) {
        let d = textureLoad(datamap, p, 0);
        t = d.x;
        e_n = d.y;
    }
    // D3D reads 0 for a record outside the buffer.
    var o = PerObjectData();
    var mi = MaterialIndices();
    if e.atlas_index >= 0 {
        o = per_object_data[e.atlas_index];
        mi = material_indices[e.atlas_index];
    }
    let er = o.elevation_range;
    let g = o.surface_gravity;
    let inv_t = 1.0 / t;
    for (var k = 0; k < e.count; k++) {
        let r = data_buffer[e.start + k];
        let s = d3d_ftoi(r.value_1 - c.map_index_offset);
        if s < 0 || 3 < s {
            continue;
        }
        let idx = d3d_ftoi(r.value_1);
        var mat_f = 0.0;
        if 0 <= idx && idx < 16 {
            mat_f = mi.value[idx];
        }
        let mp = material_data[d3d_ftou(mat_f)];
        let rl = mp.liquid_density;
        let rs = mp.solid_density;
        var m = load_slot(s, p);
        let phase = r.value_2;
        if phase == 1.0 {
            m = vec4<f32>(0.0, (er * (m.x * rl + m.z * rs)) * g + m.y, 0.0, 0.0);
        } else if phase == 2.0 {
            m = vec4<f32>((rs * m.z) / rl + m.x + m.y / (g * (er * rl)), 0.0, 0.0, 0.0);
        } else if phase == 3.0 {
            m = vec4<f32>(0.0, 0.0, (rl * m.x) / rs + m.z + m.y / (g * (er * rs)), 0.0);
        } else if phase == 4.0 {
            let tm = mp.normal_melting_point;
            let p_sat = exp2(((mp.heat_of_vaporization / mp.specific_gas_constant) * (1.0 / mp.reference_temp - inv_t)) * 1.442695)
                * mp.reference_pressure;
            let p_all = (er * (rs * m.z + rl * m.x)) * g + m.y;
            let l_all = ((rs * m.z) / rl + m.x) + m.y / (g * (er * rl));
            let s_all = ((rl * m.x) / rs + m.z) + m.y / (g * (er * rs));
            // (D3D's max and min drop a NaN: written out.)
            let gl = d3d_min(l_all, p_sat / (g * (er * rl)));
            let liquid_side = vec3<f32>(l_all - gl, g * (er * (rl * gl)), 0.0);
            let q = d3d_max(-((tm - t) / (tm * 0.1)) * s_all + s_all, 0.0);
            let rem = s_all - q;
            let gs = d3d_min(rem, p_sat / (g * (er * rs)));
            let solid_side = vec3<f32>((rs * q) / rl, g * (er * (rs * gs)), rem - gs);
            let below = select(solid_side, liquid_side, tm < t);
            let phased = select(below, vec3<f32>(0.0, p_all, 0.0), mp.normal_boiling_point < t);
            let h = d3d_max((e_n * er + er * (phased.z + phased.x)) - o.sea_level_elevation, 0.0);
            let t_loc = -o.lapse_rate * h + t;
            m = vec4<f32>(phased, flag(t_loc < tm) * flag(mp.snow_gas_threshold < phased.y));
        }
        store_slot(s, p, m);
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
