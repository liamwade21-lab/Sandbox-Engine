// `GeneratePhaseColors/ComputePhaseColorBorders` (render only; ComputePhaseColorBorders__v0.asm): the solid layer
// copied; the liquid (gas) layer copied where the cell holds more than 0.001 of liquid (gas), elsewhere the 3×3
// average of its neighbours' colours weighted by their liquid (gas), so colours bleed past a coastline. Written to
// phasecolorsTemp (the job swaps the two arrays).
import super::grid::{tile_texel, inside, atlas_skip, d3d_max};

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
@group(0) @binding(1) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(2) var accumulated_phase: texture_2d<f32>;
@group(0) @binding(3) var source_array: texture_2d_array<f32>;
@group(0) @binding(4) var target_map: texture_storage_2d_array<rgba8unorm, write>;

// D3D reads 0 outside a texture (the neighbours are plain offsets: no wrap at a tile's edge).
fn load_phase(p: vec2<i32>) -> vec4<f32> {
    if all(p >= vec2<i32>(0)) && inside(vec2<u32>(p), textureDimensions(accumulated_phase)) {
        return textureLoad(accumulated_phase, p, 0);
    }
    return vec4<f32>(0.0);
}

fn load_layer(p: vec2<i32>, layer: u32) -> vec4<f32> {
    if all(p >= vec2<i32>(0)) && inside(vec2<u32>(p), textureDimensions(source_array)) {
        return textureLoad(source_array, p, layer, 0);
    }
    return vec4<f32>(0.0);
}

fn store_layer(p: vec2<i32>, layer: u32, v: vec4<f32>) {
    if all(p >= vec2<i32>(0)) && inside(vec2<u32>(p), textureDimensions(target_map)) {
        textureStore(target_map, p, layer, v);
    }
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let a = f32(index_buffer[id.z]);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let p = vec2<i32>(tile_texel(a, c.grid_size, vec2<f32>(c.tile_size_0, c.tile_size_1), id.xy));
    var phase = load_phase(p);
    store_layer(p, 0u, load_layer(p, 0u));
    if 0.001 < phase.x {
        store_layer(p, 1u, load_layer(p, 1u));
    } else {
        var sum = vec4<f32>(0.0);
        var weight = 0.0;
        for (var dy = -1; dy <= 1; dy++) {
            for (var dx = -1; dx <= 1; dx++) {
                let q = p + vec2<i32>(dx, dy);
                // quirk kept (ComputePhaseColorBorders__v0.asm 41-55): the shader reuses its cell value for the
                // neighbours, so the gas test below reads the last neighbour's (+1, +1), not the cell's own.
                phase = load_phase(q);
                sum = load_layer(q, 1u) * phase.x + sum;
                weight = weight + phase.x;
            }
        }
        // (D3D's max drops a NaN: written out.)
        store_layer(p, 1u, sum / d3d_max(weight, c.epsilon_0));
    }
    if 0.001 < phase.y {
        store_layer(p, 2u, load_layer(p, 2u));
    } else {
        var sum = vec4<f32>(0.0);
        var weight = 0.0;
        for (var dy = -1; dy <= 1; dy++) {
            for (var dx = -1; dx <= 1; dx++) {
                let q = p + vec2<i32>(dx, dy);
                let w = load_phase(q).y;
                sum = load_layer(q, 2u) * w + sum;
                weight = w + weight;
            }
        }
        store_layer(p, 2u, sum / d3d_max(weight, c.epsilon_0));
    }
}
