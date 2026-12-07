// `RamPressure/RamPressure` (STF §5.2.5; RamPressure__v0.asm): each of the tile's records heats the cells facing its
// motion: `T += lit·ΔT·max(n·motion, 0)`, lit where `distanceToAtmosphere − (n·direction)·radius > 0`.
import super::grid::{tile_texel, inside, atlas_skip, d3d_max, PI, TAU};
import super::records::{IndexEntry, GpuRamPressure};

// se_core `GridConstants`.
struct GridConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    pad4: f32,
    quirks: u32,
    pad5: u32,
    pad6: u32,
    pad7: u32,
}

@group(0) @binding(0) var<uniform> c: GridConstants;
@group(0) @binding(1) var<storage, read> index_buffer: array<IndexEntry>;
@group(0) @binding(2) var<storage, read> data_buffer: array<GpuRamPressure>;
@group(0) @binding(3) var datamap: texture_storage_2d<rgba32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let e = index_buffer[id.z];
    let a = f32(e.atlas_index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    if !inside(p, textureDimensions(datamap)) {
        return;
    }
    var d = textureLoad(datamap, p);
    // The cell's outward normal from the thread's place in its tile (asm 12-33).
    let lat = (fract(f32(id.y) / ts.y) + -0.5) * PI;
    let lon = (fract(f32(id.x) / ts.x) + -0.5) * TAU;
    let n = vec3<f32>(sin(lon) * -cos(lat), sin(lat), cos(lon) * cos(lat));
    var t = d.x;
    for (var k = 0; k < e.count; k++) {
        let r = data_buffer[e.start + k];
        let along = n.x * r.direction_0 + n.y * r.direction_1 + n.z * r.direction_2;
        let lit = select(0.0, 1.0, 0.0 < -along * r.radius + r.distance_to_atmosphere);
        let heat = lit * r.temperature_change;
        let facing = (n.y * r.motion_1 + n.z * r.motion_2) + n.x * r.motion_0;
        // (D3D's max drops a NaN: the guard is written out.)
        t = heat * d3d_max(facing, 0.0) + t;
    }
    d.x = t;
    textureStore(datamap, p, d);
}
