// A comparison dispatch samples the same function as water_crest and
// water_fragment. Only enabled when SE_OCEAN_VERIFY is set.
import super::ocean_common::{OceanFrame, SPUME_LAYER, visible_return};
import super::ocean_sampling::{SeaWindow, sample_sea};

@group(0) @binding(0) var<storage, read> sea_frame: OceanFrame;
@group(0) @binding(1) var grid: texture_2d_array<f32>;
@group(0) @binding(2) var smp: sampler;
@group(0) @binding(3) var<storage, read_write> points: array<vec4<f32>>;

@compute @workgroup_size(32)
fn compare(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = points[id.x];
    let chart = SeaWindow(sea_frame.spans, sea_frame.coast_map, sea_frame.adjust, sea_frame.scale,
        sea_frame.north.w, sea_frame.key.z, sea_frame.breaking.xy);
    points[id.x] = sample_sea(grid, smp, chart, p.xy, p.z, p.w) - vec4<f32>(p.w, 0.0, 0.0, 0.0);
    var suspended = vec4<f32>(0.0);
    if sea_frame.spume.y > 0.0 {
        suspended = textureSampleLevel(grid, smp, p.xy / sea_frame.memory.z + 0.5, SPUME_LAYER, 0.0);
    }
    points[id.x + 32u] = suspended;

    // Compare smooth and rough surfaces at the horizon and overhead.
    // The host integrates the visible distribution independently. A
    // previous executable can still use the original 64 point buffer.
    if arrayLength(&points) >= 96u {
        let cosine = f32(id.x % 8u) / 7.0;
        let mu = cosine * cosine;
        let rms = 0.02 + 0.14 * f32(id.x / 8u);
        let bias = 0.245 * (f32(id.x % 3u) - 1.0);
        let axis = vec3<f32>(max(0.0, bias), max(0.0, -bias), 0.0);
        let view = vec3<f32>(sqrt(max(0.0, 1.0 - mu * mu)), 0.0, mu);
        let reflected = visible_return(sea_frame.optical.x, mu, view, vec3<f32>(0.0, 0.0, 1.0),
            vec4<f32>(axis, rms * rms));
        points[id.x + 64u] = vec4<f32>(mu, rms, bias, reflected);
    }
}
