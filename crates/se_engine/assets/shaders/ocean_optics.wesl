// Opaque scene copy with linear depth, and single scattering in the liquid
// along the actual opaque or transparent depth of each eye ray.
import bevy_render::view::View;
import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;
import super::ocean_common::{OceanFrame, light_flux, port_hit, SPUME_LAYER};

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> sea: OceanFrame;
@if(MSAA) @group(0) @binding(2) var scene_depth: texture_depth_multisampled_2d;
@if(NO_MSAA) @group(0) @binding(2) var scene_depth: texture_depth_2d;
@group(0) @binding(3) var scene: texture_2d<f32>;
@group(0) @binding(4) var linear_smp: sampler;
@group(0) @binding(5) var field: texture_2d_array<f32>;
@if(OCEAN_RANGE) @group(0) @binding(6) var<storage, read_write> nearby: atomic<u32>;

fn pixel(uv: vec2<f32>) -> vec2<f32> {
    let vp = view.main_pass_viewport;
    return vp.xy + clamp(uv * vp.zw, vec2<f32>(0.5), vp.zw - 0.5);
}

fn z_at(p: vec2<f32>) -> f32 {
    let z = textureLoad(scene_depth, vec2<i32>(p), 0);
    return min(60000.0, view.clip_from_view[3][2] / max(1e-12, z));
}

@fragment
fn background(input: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let p = pixel(input.uv);
    let c = textureSampleLevel(scene, linear_smp, p / vec2<f32>(textureDimensions(scene)), 0.0);
    let metres = z_at(p);
    @if(OCEAN_RANGE) {
        // A reflected ray can reach at most 41 + 37 metres. A refracted
        // sample can matter out to 92 + 110 metres. Depth is positive,
        // so a bilinear average cannot be less than all four inputs.
        if metres < 208.0 { atomicStore(&nearby, 1u); }
    }
    return vec4<f32>(c.rgb, metres);
}

fn tangent(v: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(dot(v, sea.axis_x.xyz), dot(v, sea.axis_y.xyz));
}

fn band(p: vec2<f32>, index: i32, span: f32) -> vec4<f32> {
    let st = p / span;
    let a = max(abs(st.x), abs(st.y));
    if a > 0.495 { return vec4<f32>(0.0); }
    return textureSampleLevel(field, linear_smp, st + 0.5, index, 0.0) * (1.0 - smoothstep(0.36, 0.495, a));
}

// All points along the underwater ray receive light from the same
// refracted bundle map as the wet bed. Integrate its excess flux.
fn shafts(eye_depth: f32, path: f32, ray: vec3<f32>, sun: vec3<f32>, p: vec2<f32>) -> f32 {
    if sea.photons.w <= 0.0 || sea.light.w < 0.02 || sea.key.z <= 0.0 { return 0.0; }
    let xy = sea.adjust.xy + sea.beam.xy * eye_depth;
    let h = dot(ray, sea.up.xyz);
    let step_uv = tangent(ray) - sea.beam.xy * h;
    // Fixed stratification: close points need detail, while the attenuation
    // and the footprint soften distant shafts. No frame-varying random grain.
    let extent = min(48.0, path);
    var sum = 0.0;
    for (var i = 0; i < 7; i++) {
        let q = (f32(i) + 0.5) / 7.0;
        let d = q * q * extent;
        sum += light_flux(field, linear_smp, sea.photons, sea.beam.z, xy + step_uv * d, eye_depth - h * d);
    }
    let forward = pow(clamp(dot(sun, ray), 0.0, 1.0), 5.0);
    return sum * (0.048 + 0.042 * forward) * smoothstep(0.3, 5.0, path)
        * (1.0 - sea.optical.y * 0.94) * (1.0 - sea.wind.w * 0.78);
}

// The integral of exp(-tau) along a segment with linearly varying optical
// depth. Factor out the smaller exponent to keep long view paths finite.
fn attenuation(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    let delta = max(abs(b - a), vec3<f32>(0.001));
    return exp(-min(a, b)) * (vec3<f32>(1.0) - exp(-delta)) / delta;
}

// Project the viewing segment along the refracted sun back to the
// aperture. The lit part is a chord. Clip it at the top of the ice
// AND at the submerged keel so a low sun cannot shine through the wall.
// Use an equivalent disk for scattering. The interface has the detailed
// irregular edge. Closed pack never pays for these intersections.
fn chord(offset: vec2<f32>, velocity: vec2<f32>, inverse_speed2: f32, radius: f32) -> vec2<f32> {
    let centre = -dot(offset, velocity) * inverse_speed2;
    let near = offset + centre * velocity;
    let span = sqrt(max(0.0, (radius * radius - dot(near, near)) * inverse_speed2));
    return vec2<f32>(centre - span, centre + span);
}

fn ice_light(eye: f32, path: f32, ray: vec3<f32>, incoming: vec3<f32>, mu: f32, ext: vec3<f32>) -> vec3<f32> {
    let elevation = dot(sea.up.xyz, sea.light.xyz);
    if sea.leads[0].z <= 0.0 || elevation <= 0.005 || path < 0.01 { return vec3<f32>(0.0); }
    let h = dot(sea.up.xyz, ray);
    let slope = tangent(incoming) / mu;
    let top = tangent(sea.light.xyz) * (sea.slab.x / elevation);
    let base = slope * min(sea.slab.z, eye);
    let origin = sea.adjust.xy + slope * eye;
    let motion = tangent(ray) - slope * h;
    let inverse = 1.0 / max(1e-10, dot(motion, motion));
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < 8u; i += 1u) {
        let hole = sea.leads[i];
        if hole.z <= 0.0 { break; }
        let delta = origin - hole.xy;
        let roof = chord(delta + top, motion, inverse, hole.z);
        let keel = chord(delta - base, motion, inverse, hole.z);
        let lo = max(0.0, max(roof.x, keel.x));
        let hi = min(path, min(roof.y, keel.y));
        if hi <= lo { continue; }
        let a = lo + max(0.0, eye - lo * h) / mu;
        let b = hi + max(0.0, eye - hi * h) / mu;
        sum += ext * (hi - lo) * attenuation(a * ext, b * ext);
    }
    return sum * smoothstep(0.005, 0.10, elevation);
}

// Integrate the windborne layer only up to the visible surface, including
// hulls and the near side of the wave. Its centre and thickness vary with
// horizontal position. A segment's vertical extent broadens the Gaussian
// for steep rays so the view from aloft cannot slice between samples.
fn sea_mist(colour: vec4<f32>, dir: vec3<f32>, altitude: f32, path: f32) -> vec4<f32> {
    if sea.spume.y <= 0.0 || path <= 0.04 { return colour; }
    let t = tangent(dir);
    let radial = length(t);
    let span = sea.memory.z;
    let end = min(path, min(150.0, span * 0.48 / max(0.01, radial)));
    let height = sea.spume.z;
    let top = clamp(1.5 * sea.north.w + 7.0, 7.0, 72.0);
    if height > top && altitude >= 0.0 { return colour; }
    let lo = max(0.0, (height - top) / max(0.001, -altitude));
    if lo >= end { return colour; }
    let reach = end - lo;
    let mean = 0.399;
    var optical = 0.0;
    let steps = 22u;
    for (var i = 0u; i < steps; i++) {
        let q = (f32(i) + 0.5) / f32(steps);
        let r = lo + reach * q * (0.42 + 0.58 * q);
        let ds = reach * (0.42 + 1.16 * q) / f32(steps);
        let p = (sea.adjust.xy + r * t) / span;
        let column = textureSampleLevel(field, linear_smp, p + 0.5, SPUME_LAYER, 0.0);
        if column.x > 0.000018 {
            let z = column.y / column.x;
            let dh = altitude * ds;
            let a = max(0.018, column.z / column.x - z * z) + dh * dh / 12.0;
            let dz = height + r * altitude - z;
            let weight = 1.0 - smoothstep(0.25, 0.475, length(p));
            optical += ds * column.x * weight * mean * inverseSqrt(a) * exp(-0.5 * dz * dz / a);
        }
    }
    // Broadband scattering with a forward lobe about the main light.
    let mu = max(0.0, dot(sea.light.xyz, dir));
    let phase = 0.255 + 0.41 * pow(mu, 5.0) + 0.66 * pow(mu, 22.0);
    let scatter = sea.irradiance.rgb * phase * vec3<f32>(0.95, 0.98, 1.0) + vec3<f32>(0.0004, 0.0006, 0.001);
    let weight = sea.up.w * (1.0 - smoothstep(56.0, 91.0, sea.key.w));
    return vec4<f32>(mix(colour.rgb, scatter, (1.0 - exp(-optical * 4.8)) * weight), colour.a);
}

@fragment
fn submerge(input: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let uv = input.uv;
    let p = pixel(uv);
    let z = z_at(p);
    let clip = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 1.0, 1.0);
    let dir = normalize((view.view_from_clip * clip).xyz);
    let ray = normalize((view.world_from_view * vec4<f32>(dir, 0.0)).xyz);
    let distance_m = min(z / max(0.001, -dir.z), 5000.0);
    let h = dot(sea.up.xyz, ray);
    let port = port_hit(sea.key.w, sea.lens, ray, -dir.z, sea.adjust.xy, sea.axis_x.xyz,
        sea.axis_y.xyz, field, linear_smp, sea.spans.zw);
    let clearance = port.x;
    let eye = max(0.0, -clearance);
    let size = vec2<f32>(textureDimensions(scene));
    // A curved meniscus carries a narrow bright glint and slightly
    // compresses the scene. Scale the width with the capillary length.
    let capillary = clamp(sea.capillary.z / 6.2831853, 0.0015, 0.0048);
    let rim = (1.0 - smoothstep(0.0, 1.9 * capillary, abs(clearance))) * smoothstep(0.01, 0.08, sea.lens.w);
    if clearance > 0.0 && rim < 0.001 {
        return sea_mist(textureSampleLevel(scene, linear_smp, p / size, 0.0), ray, h, distance_m);
    }
    let ext = max(sea.extinction.xyz, vec3<f32>(0.00001));
    let mobility = sea.breaking.w;
    let strength = smoothstep(0.0, 0.28, eye) * (1.0 - smoothstep(8.0, 36.0, eye));
    let phase = band(sea.adjust.xy + tangent(ray) * 3.8, 2, sea.spans.z);
    let warped = pixel(uv + phase.yz * (0.019 * strength * mobility * smoothstep(0.1, 2.5, distance_m)));
    let scene_uv = mix(p, warped, 1.0 - smoothstep(0.0, 0.12, abs(z - z_at(warped)) / max(0.1, z)));
    let slope = (view.view_from_world * vec4<f32>(sea.lens.xyz, 0.0)).xy * vec2<f32>(1.0, -1.0);
    let bend = slope * view.main_pass_viewport.w * 0.011 * rim * clamp(clearance / capillary, -1.0, 1.0);
    let colour = textureSampleLevel(scene, linear_smp, (scene_uv + bend) / size, 0.0);
    let incoming = -refract(-sea.light.xyz, sea.up.xyz, 1.0 / max(1.01, sea.optical.x));
    let mu = max(0.25, dot(sea.up.xyz, incoming));
    let limit = 10.0 / min(ext.r, min(ext.g, ext.b));
    let path = min(max(0.0, distance_m - port.y), limit);
    let tau = ext * path;
    let down = ext * eye / mu;
    let far = ext * (path + max(0.0, eye - h * path) / mu);
    let energy = tau * attenuation(down, far);
    let albedo = sea.scatter.xyz / ext;
    let tint = vec3<f32>(0.002, 0.009, 0.017) * sea.optical.w + albedo * vec3<f32>(0.095, 0.17, 0.235);
    let forward = pow(clamp(dot(incoming, ray), 0.0, 1.0), 6.0);
    let beams = shafts(eye, path, ray, incoming, p);
    let sun = sea.irradiance.rgb * (0.76 + 0.48 * h + 1.12 * forward) * (1.0 + beams);
    let sky = sea.optical.y * 0.76;
    let opening = min(energy, ice_light(eye, path, ray, incoming, mu, ext));
    let direct = (energy * (1.0 - sky) + opening * sky) * sun * tint;
    // Multiple scattering is approximated by a broader diffuse field.
    let diffuse = (vec3<f32>(0.001, 0.002, 0.004) + sea.irradiance.xyz) * tint
        * exp(-down * 0.43) * (0.28 + 0.14 * h);
    let transmission = exp(-tau);
    let radiance = colour.rgb * transmission + direct + diffuse * (vec3<f32>(1.0) - transmission);
    let volume = mix(colour.rgb, radiance, 1.0 - smoothstep(-0.30 * capillary, 0.30 * capillary, clearance));
    let gloss = (0.023 + 0.12 * forward) * (1.0 - smoothstep(0.0, 0.40, abs(clearance / capillary - 0.74)));
    let meniscus = volume * (1.0 - 0.49 * rim) + sea.irradiance.rgb * (gloss * rim);
    return vec4<f32>(mix(colour.rgb, meniscus, sea.up.w), colour.a);
}
