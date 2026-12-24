// Surface air entrainment. Store foam, residual turbulent energy, and two
// components of orbital transport, all in the previous body tangent frame.
// The shoreline solver separately moves foam in shallow flow on its 1 m cells.
import super::ocean_common::{OceanFrame, principal, SPUME_LAYER};
import super::ocean_sampling::{pressure_field, sample_shore, cubic_shore};

@group(0) @binding(0) var<storage, read> frame: OceanFrame;
@group(0) @binding(1) var grids: texture_2d_array<f32>;
@group(0) @binding(2) var linear_clamp: sampler;
@group(0) @binding(3) var trail: texture_storage_2d<rgba16float, write>;

fn layer_at(p: vec2<f32>, index: i32, span: f32) -> vec4<f32> {
    let uv = p / span;
    let r = max(abs(uv.x), abs(uv.y));
    if r >= 0.49 { return vec4<f32>(0.0); }
    return textureSampleLevel(grids, linear_clamp, uv + 0.5, index, 0.0) * (1.0 - smoothstep(0.34, 0.49, r));
}

// A semi-Lagrangian step with the old velocity as a midpoint predictor.
// Reproject both the point and the two velocity components at polar turns.
fn source(p: vec2<f32>) -> vec4<f32> {
    let a = frame.previous;
    let q = a.xy + vec2<f32>(a.z * p.x - a.w * p.y, a.w * p.x + a.z * p.y);
    // Never apply the display skirt per simulation tick. Multiplying
    // those weights over many frames cuts a square hole in an old wake
    // and changes its size with frame rate. Only reject off-grid taps.
    let uv = q / frame.memory.z;
    let edge = max(abs(uv.x), abs(uv.y));
    if edge >= 0.499 { return vec4<f32>(0.0); }
    let old = textureSampleLevel(grids, linear_clamp, uv + 0.5, 7, 0.0)
        * (1.0 - smoothstep(0.493, 0.499, edge));
    return vec4<f32>(old.xy, a.z * old.z + a.w * old.w, a.z * old.w - a.w * old.z);
}

fn surface_flow(p: vec2<f32>) -> vec2<f32> {
    let uv = clamp(8.0 * (p / frame.memory.z + 0.5), vec2<f32>(0.0), vec2<f32>(8.0));
    let cell = min(vec2<u32>(uv), vec2<u32>(7u));
    let f = uv - vec2<f32>(cell);
    let i = cell.x + cell.y * 9u;
    let a = mix(frame.currents[i].xy, frame.currents[i + 1u].xy, f.x);
    let b = mix(frame.currents[i + 9u].xy, frame.currents[i + 10u].xy, f.x);
    return frame.flow.xy + mix(a, b, f.y);
}

@compute @workgroup_size(8,8,1)
fn advect(@builtin(global_invocation_id) id: vec3<u32>) {
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(textureDimensions(trail)) - 0.5;
    let p = uv * frame.memory.z;
    let dt = frame.memory.x;
    let dt_life = dt / max(0.1, frame.memory.y);
    let wave = layer_at(p, 0, frame.spans.x) + layer_at(p, 1, frame.spans.y);
    let strain = layer_at(p, 13, frame.spans.x) + layer_at(p, 14, frame.spans.y);
    let fold = smoothstep(frame.breaking.y - 0.32, frame.breaking.y + 0.57, principal(wave.a, strain.xy) / max(0.02, frame.breaking.x))
        * smoothstep(0.075, 0.45, frame.north.w);
    var disturbance = vec4<f32>(0.0);
    if frame.scale.w > 0.0 {
        disturbance = pressure_field(grids, linear_clamp, p, frame.adjust.zw, frame.spans.y, false);
    }
    let drift = surface_flow(p) + 0.014 * frame.wind.xy * frame.flow.z;
    // Per-mode orbital velocity, including cross swell, rather than
    // assuming every crest propagates in the direction of the local wind.
    let orbital = clamp(strain.zw, vec2<f32>(-8.0), vec2<f32>(8.0));
    let push = clamp(disturbance.yz, vec2<f32>(-1.5), vec2<f32>(1.5)) * 0.45;
    var velocity = orbital - 0.12 * wave.yz - push;
    // Over a moving waterline the finite volume solver carries both
    // the foam and the full current. Remove offshore drift here or it
    // would be counted twice when integrating the history.
    let t = frame.coast_map;
    var coast = vec2<f32>(0.0);
    var entrained = 0.0;
    var connected = 0.0;
    if dot(t.zw, t.zw) > 1e-10 {
        let side = inverseSqrt(dot(t.zw, t.zw));
        let uv = side * (t.xy + vec2<f32>(t.z * p.x - t.w * p.y, t.w * p.x + t.z * p.y));
        if min(uv.x, uv.y) >= 0.5 && max(uv.x, uv.y) < side - 0.5 {
            let shore = cubic_shore(grids, linear_clamp, uv, side, vec2<f32>(0.0));
            let motion = cubic_shore(grids, linear_clamp, uv, side, vec2<f32>(side, 0.0));
            coast = shore.yw;
            connected = motion.z;
            entrained = motion.w;
            velocity = mix(velocity, motion.xy - drift - push, coast.y);
        }
    }
    var old = vec4<f32>(0.0);
    if frame.memory.w > 0.5 {
        let v = source(p - dt * (drift + velocity) * 0.5).zw;
        old = source(p - dt * (drift + (v + velocity) * 0.5));
    }
    // Generate only over the compressing faces and aerated wake. Slowly
    // releasing gas keeps foam and roughness after a crest has fallen.
    let turbulent = clamp(disturbance.w * 1.30 + abs(disturbance.x) * 0.19, 0.0, 1.0);
    let height = wave.x / max(0.04, frame.north.w);
    let face = dot(wave.yz, frame.wind.xy);
    let spill = fold * (0.13 + 0.87 * smoothstep(-0.16, 0.39, height - 0.85 * face));
    let spilling = mix(spill, max(entrained, connected * spill), coast.y);
    let energy = max(old.y * exp(-0.55 * dt_life), max(turbulent, 0.34 * spilling));
    let seed = clamp(max(spilling, turbulent) + 0.058 * energy, 0.0, 1.0);
    let strain_rate = clamp(principal(wave.a, strain.xy) * sqrt(frame.scale.z * 6.283 / max(1.0, frame.scale.x)), -0.28, 0.22);
    let survives = min(1.0, old.x * exp(dt * strain_rate - dt_life * (1.18 - 0.42 * energy)));
    let advected = mix(survives, max(seed, survives), 1.0 - exp(-dt * (2.4 + 7.2 * turbulent)));
    // Preserve a local impact and its turbulent trail over the transported
    // beach foam, but never paint a spectral breaker through an island.
    let carry = max(connected, smoothstep(0.13, 0.47, energy));
    let foam = mix(advected, max(coast.x, advected * carry), coast.y);
    let outflow = mix(old.zw, velocity, 1.0 - exp(-dt * 5.3));
    textureStore(trail, vec2<i32>(id.xy), vec4<f32>(foam, energy, outflow));
}

// Optical thickness, height, height squared and upward speed. Store
// the last three weighted by thickness. Bilinear backtracing then mixes
// two clouds without averaging a thin plume with the empty air below it.
@compute @workgroup_size(8,8,1)
fn spindrift(@builtin(global_invocation_id) id: vec3<u32>) {
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(textureDimensions(trail)) - 0.5;
    let p = uv * frame.memory.z;
    let dt = frame.memory.x;
    let hs = max(0.05, frame.north.w);
    let wave = layer_at(p, 0, frame.spans.x) + layer_at(p, 1, frame.spans.y);
    let strain = layer_at(p, 13, frame.spans.x) + layer_at(p, 14, frame.spans.y);
    let crumple = principal(wave.w, strain.xy) / max(0.02, frame.breaking.x);
    let fold = smoothstep(frame.breaking.y - 0.32, frame.breaking.y + 0.57, crumple);
    let face = dot(wave.yz, frame.wind.xy);
    let peaks = smoothstep(-0.05, 0.24, wave.x / hs) * smoothstep(-0.15, 0.24, -face);
    let bed = sample_shore(grids, linear_clamp, frame.coast_map, p);
    var z = mix(wave.x, bed.x, bed.w);
    let gas = layer_at(p, 7, frame.memory.z);
    let spillage = fold * (0.32 + 0.68 * peaks) + 0.14 * gas.x * smoothstep(-0.20, 0.11, -face);
    var spill = mix(spillage, bed.y * 0.49, bed.w);
    if frame.scale.w > 0.0 {
        let wake = pressure_field(grids, linear_clamp, p, frame.adjust.zw, frame.spans.y, false);
        z += wake.x;
        spill = max(spill, smoothstep(-0.07, 0.28, wake.x) * wake.w);
    }
    // A separate wind streamline. The orbital velocity influences freshly
    // ejected drops without tying them to the slower foam moving below.
    let wind = frame.wind.xy * min(124.0, frame.flow.z);
    let transport = surface_flow(p) + 0.19 * clamp(strain.zw, vec2<f32>(-6.0), vec2<f32>(6.0))
        + wind * (0.59 + 0.07 * clamp(wave.x / hs, -1.0, 1.0));
    let a = frame.previous;
    let q = p - dt * transport;
    let past = (a.xy + vec2<f32>(a.z * q.x - a.w * q.y, a.w * q.x + a.z * q.y)) / frame.memory.z;
    var cloud = vec4<f32>(0.0);
    if frame.spume.w > 0.5 && max(abs(past.x), abs(past.y)) < 0.497 {
        cloud = textureSampleLevel(grids, linear_clamp, past + 0.5, SPUME_LAYER, 0.0);
    }
    let g = max(0.03, frame.scale.z);
    let scale = clamp(hs, 0.05, 30.0);
    let mix_time = clamp(0.31 + 0.49 * sqrt(scale / g), 0.27, 1.65);
    let turbulence = min(3.2, 0.045 * frame.flow.z);
    let spread = 0.027 + 0.18 * turbulence * turbulence;
    let width = 0.13 + 0.03 * scale;
    var cargo = vec4<f32>(0.0);
    if cloud.x > 0.00002 {
        let old = cloud.yzw / cloud.x;
        let drag = exp(-dt / mix_time);
        let settle = frame.spume.y;
        let vz = (old.z + settle) * drag - settle;
        let dz = (old.z + settle) * mix_time * (1.0 - drag) - settle * dt;
        let mid = clamp(old.x + dz, -128.0, 128.0);
        // Turbulent dispersion grows the vertical variance. Rainout
        // speeds up sharply where the next crest overtakes the plume.
        let var_z = clamp(old.y - old.x * old.x + 2.0 * dt * spread, width * width, 64.0);
        let loss = 0.52 + 0.29 * settle + 6.3 * smoothstep(-0.3, 1.2, (z - mid) * inverseSqrt(var_z));
        let mass = cloud.x * exp(-loss * dt);
        cargo = vec4<f32>(1.0, mid, var_z + mid * mid, vz) * mass;
    }
    let loft = min(12.0, 0.13 * sqrt(g * scale) + turbulence);
    let level = clamp(z + width * 0.81, -128.0, 128.0);
    let born = dt * spill * frame.spume.x;
    cargo += born * vec4<f32>(1.0, level, level * level + width * width, loft);
    textureStore(trail, vec2<i32>(id.xy), cargo / max(1.0, cargo.x));
}

// At a low sun angle neighbouring waves can hide the star completely.
// A statistical microfacet mask cannot see across a trough. Trace along
// the projected light direction on two nested grids instead of ray marching
// at display resolution. Cache blocked direct light and the open back face
// of thin crests. The latter controls the forward transmission at the lip.
fn obstruction(p: vec2<f32>, near: bool) -> f32 {
    var h = layer_at(p, 0, frame.spans.x).x;
    if near {
        h += layer_at(p, 1, frame.spans.y).x;
        let t = frame.coast_map;
        if dot(t.zw, t.zw) > 1e-10 {
            let side = inverseSqrt(dot(t.zw, t.zw));
            let uv = side * (t.xy + vec2<f32>(t.z * p.x - t.w * p.y, t.w * p.x + t.z * p.y));
            if min(uv.x, uv.y) >= 0.5 && max(uv.x, uv.y) < side - 0.5 {
                let q = cubic_shore(grids, linear_clamp, uv, side, vec2<f32>(0.0));
                h = mix(h, q.x, q.w);
            }
        }
    }
    if frame.scale.w > 0.0 {
        if near {
            h += pressure_field(grids, linear_clamp, p, frame.adjust.zw, frame.spans.y, false).x;
        } else {
            h += layer_at(p, 5, frame.adjust.w).x;
        }
    }
    return h;
}

fn trace_wave(p: vec2<f32>, near: bool) -> vec2<f32> {
    let z = obstruction(p, near);
    let dir = frame.horizon.xy;
    // Account for the planet curving away and for the gradient of the
    // instantaneous equilibrium tide on small, strongly forced bodies.
    let solar = frame.horizon.z - dot(dir, frame.tide.xy);
    let pitch = select(frame.spans.x, frame.memory.z, near) / f32(textureDimensions(trail).x);
    var d = max(0.38, pitch * 1.14);
    var blocked = 0.0;
    var open = 0.0;
    let limit = min(select(530.0, 247.0, near), (2.6 * frame.north.w + 1.35) / max(0.012, solar));
    for (var i = 0u; i < 16u; i++) {
        let dh = obstruction(p + dir * d, near) - z;
        // Smooth the solar disk and unresolved heights between taps.
        let height = dh - d * (solar + 0.5 * d / max(30.0, frame.key.x));
        let blur = 0.007 + 0.0049 * d + min(0.14, 0.075 * pitch * frame.scale.y);
        blocked = max(blocked, smoothstep(-blur, blur, height));
        // Local fall toward the source. A high point on the shaded face
        // of a wave with more water behind it transmits much less light.
        open = max(open, smoothstep(0.035, 0.31, -dh / d) * (1.0 - smoothstep(3.0, 26.0, d)));
        d *= 1.56;
        if (d > limit && frame.scale.w == 0.0) || d > 620.0 || blocked > 0.999 { break; }
    }
    return vec2<f32>(blocked, open * (1.0 - blocked));
}

@compute @workgroup_size(8,8,1)
fn horizon(@builtin(global_invocation_id) id: vec3<u32>) {
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(textureDimensions(trail)) - 0.5;
    let fine = trace_wave(uv * frame.memory.z, true);
    let broad = trace_wave(uv * frame.spans.x, false);
    textureStore(trail, vec2<i32>(id.xy), vec4<f32>(fine, broad));
}
