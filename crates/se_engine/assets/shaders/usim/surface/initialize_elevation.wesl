// `InitializeElevation/InitializeElevation` (SI §5.3; InitializeElevation__v0.asm): `datamap.y = h − datamap.z` from two
// heightmaps' alpha (a linear repeat sampler, `samplerLinearRepeatSampler`).
// The channel: US's height maps are Alpha8 textures and the kernel samples `.a`; the game's copies are R8 (one
// channel, `assets.rs`), so the value is in `.r` here and `.a` would read 1. Unity's grey stand-in (RGBA8, 0.5 in every
// channel) reads the same in either. Do not "repair" this back to `.a`.
import super::grid::{tile_texel, inside, atlas_skip};
import super::records::{HeightSampleData};

// se_core `InitializeElevationConstants`.
struct InitializeElevationConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    base_index: i32,
    pad5: f32,
    pad6: f32,
    pad7: f32,
    quirks: u32,
    pad8: u32,
    pad9: u32,
    pad10: u32,
}

@group(0) @binding(0) var<uniform> c: InitializeElevationConstants;
@group(0) @binding(1) var heightmap1: texture_2d<f32>;
@group(0) @binding(2) var heightmap2: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> data_buffer: array<HeightSampleData>;
@group(0) @binding(4) var target_map: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(5) var height_sampler: sampler;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let d = data_buffer[i32(id.z) + c.base_index];
    let a = f32(d.atlas_index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    let uv = fract(vec2<f32>(f32(id.x) / ts.x, f32(id.y) / ts.y));
    if !inside(p, textureDimensions(target_map)) {
        return;
    }
    let data = textureLoad(target_map, p);
    let k = uv * -2.0 + 1.0;
    let uv1 = vec2<f32>(d.flip_0 * k.x + uv.x + d.offset_0, d.flip_1 * k.y + uv.y);
    let uv2 = vec2<f32>(d.flip_2 * k.x + uv.x + d.offset_1, d.flip_3 * k.y + uv.y);
    let h2 = textureSampleLevel(heightmap2, height_sampler, uv2, 0.0).r;
    let r2 = 1.0 - h2;
    let v2 = select(0.0, 1.0, 0.0 < d.mix_1) * (h2 - r2) + r2;
    let w2 = abs(d.mix_1) * v2;
    let h1 = textureSampleLevel(heightmap1, height_sampler, uv1, 0.0).r;
    let r1 = 1.0 - h1;
    let v1 = select(0.0, 1.0, 0.0 < d.mix_0) * (h1 - r1) + r1;
    let h = v1 * abs(d.mix_0) + w2;
    textureStore(target_map, p, vec4<f32>(data.x, h - data.z, data.z, data.w));
}
