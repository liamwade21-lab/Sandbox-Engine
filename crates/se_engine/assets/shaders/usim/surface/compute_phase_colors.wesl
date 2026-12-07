// `GeneratePhaseColors/ComputePhaseColors` (render only; ComputePhaseColors__v0.asm): the batch's slots' colours by
// phase into the three layers of the phase-colour array (0 solid, 1 liquid, 2 gas), each slot weighted by its share
// of the cell's phase total; the first batch starts from 0, later ones add to `sourceArray`. Written to
// phasecolorsTemp (the job swaps the two arrays). RGBA8: the format clamps to 0..1 as Unity's ARGB32 does.
import super::grid::{tile_texel, inside, atlas_skip, d3d_ftoi, d3d_ftou, d3d_max, d3d_sat};
import super::records::{MaterialIndices, MaterialColors};

// se_core `PhaseColorsConstants`.
struct PhaseColorsConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    map_count: f32,
    map_start_index: f32,
    batch_number: f32,
    pad5: f32,
    epsilon_0: f32,
    epsilon_1: f32,
    epsilon_2: f32,
    epsilon_3: f32,
    quirks: u32,
    pad6: u32,
    pad7: u32,
    pad8: u32,
}

@group(0) @binding(0) var<uniform> c: PhaseColorsConstants;
@group(0) @binding(1) var<storage, read> material_indices: array<MaterialIndices>;
@group(0) @binding(2) var<storage, read> material_colors: array<MaterialColors>;
@group(0) @binding(3) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(4) var accumulated_phase: texture_2d<f32>;
@group(0) @binding(5) var source0: texture_2d<f32>;
@group(0) @binding(6) var source1: texture_2d<f32>;
@group(0) @binding(7) var source2: texture_2d<f32>;
@group(0) @binding(8) var source3: texture_2d<f32>;
@group(0) @binding(9) var source_array: texture_2d_array<f32>;
@group(0) @binding(10) var target_map: texture_storage_2d_array<rgba8unorm, write>;

// D3D reads 0 outside a texture.
fn load_rgba(t: texture_2d<f32>, p: vec2<u32>) -> vec4<f32> {
    if inside(p, textureDimensions(t)) {
        return textureLoad(t, p, 0);
    }
    return vec4<f32>(0.0);
}

fn load_layer(p: vec2<u32>, layer: u32) -> vec4<f32> {
    if inside(p, textureDimensions(source_array)) {
        return textureLoad(source_array, p, layer, 0);
    }
    return vec4<f32>(0.0);
}

fn load_source(k: i32, p: vec2<u32>) -> vec3<f32> {
    switch k {
        case 0: {
            return load_rgba(source0, p).xyz;
        }
        case 1: {
            return load_rgba(source1, p).xyz;
        }
        case 2: {
            return load_rgba(source2, p).xyz;
        }
        case 3: {
            return load_rgba(source3, p).xyz;
        }
        default: {}
    }
    return vec3<f32>(0.0);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = index_buffer[id.z];
    let a = f32(index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let p = tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy);
    let acc = load_rgba(accumulated_phase, p);
    // (D3D's max drops a NaN: written out.)
    let inv = 1.0 / vec3<f32>(d3d_max(acc.x, c.epsilon_0), d3d_max(acc.y, c.epsilon_1), d3d_max(acc.z, c.epsilon_2));
    let first = c.batch_number == 0.0;
    var solid = select(load_layer(p, 0u), vec4<f32>(0.0), first);
    var liquid = select(load_layer(p, 1u), vec4<f32>(0.0), first);
    var gas = select(load_layer(p, 2u), vec4<f32>(0.0), first);
    var mi = MaterialIndices();
    if index >= 0 {
        mi = material_indices[index];
    }
    for (var i = 0; f32(i) < c.map_count; i++) {
        let idx = d3d_ftoi(f32(i) + c.map_start_index);
        var mat_f = 0.0;
        if 0 <= idx && idx < 16 {
            mat_f = mi.value[idx];
        }
        let col = material_colors[d3d_ftou(mat_f)];
        let x = load_source(i, p);
        let f = vec3<f32>(d3d_sat(inv.x * x.x), d3d_sat(inv.y * x.y), d3d_sat(inv.z * x.z));
        liquid = vec4<f32>(vec3<f32>(col.liquid_0, col.liquid_1, col.liquid_2) * f.x + liquid.xyz, liquid.w);
        liquid.w = d3d_sat(col.liquid_alpha * 0.039215688) * f.x + liquid.w;
        gas = vec4<f32>(vec3<f32>(col.gas_0, col.gas_1, col.gas_2) * f.y + gas.xyz, col.gas_alpha * f.y + gas.w);
        solid = vec4<f32>(col.solid_0, col.solid_1, col.solid_2, col.solid_3) * f.z + solid;
    }
    if inside(p, textureDimensions(target_map)) {
        textureStore(target_map, p, 0u, solid);
        textureStore(target_map, p, 1u, liquid);
        textureStore(target_map, p, 2u, gas);
    }
}
