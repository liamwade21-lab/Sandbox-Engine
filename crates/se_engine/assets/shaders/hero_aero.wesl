// The Viltrumite mod's air, drawn (viltrumite/aero.rs): the vapour cone round him near Mach 1, the rings a boom leaves, the contrail of
// two vortex strands, the streaks of the air going past the camera, the plasma of a fall from orbit.
//
// One pass after the clouds, premultiplied over the scene (what only glows writes alpha 0), into the solids' corner of the main texture.
// No vertex buffers: every draw is an instance (`AERO_*`) whose quad covers what's to be marched, or a ribbon, or the streaks. Vapour is
// marched through real densities in the air's own axes, lit by his own light record (hero_light.wesl): sun, sky, cloud shadow and night
// are in it. The scene's depth and the clouds' distance stop each march.

import bevy_render::view::View;
import super::hero_frame::HeroLight;
import super::hero_aero_common::{AeroRecords, AeroRing, AeroPoint, PI, RINGS, across, dither, hash11, hash31, limited, phase, sphere_span};

const AERO_CONE: u32 = 0;
const AERO_PLASMA: u32 = 1;
const AERO_TRAIL: u32 = 2;
const AERO_STREAKS: u32 = 3;
const AERO_RING: u32 = 4;

// Marching steps.
const CONE_STEPS: i32 = 34;
const RING_STEPS: i32 = 32;
const PLASMA_STEPS: i32 = 34;

// How far ahead of his middle the vapour begins (m): his shoulders, flying.
const CONE_FROM_M: f32 = 0.62;

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> air: AeroRecords;
@group(0) @binding(2) var<storage, read> hero_light: HeroLight;
@if(MSAA) @group(0) @binding(3) var scene_depth: texture_depth_multisampled_2d;
@if(NO_MSAA) @group(0) @binding(3) var scene_depth: texture_depth_2d;
@group(0) @binding(4) var far_clouds: texture_2d<f32>;
@group(0) @binding(5) var far_dist: texture_2d<f32>;
@group(0) @binding(6) var near_clouds: texture_2d<f32>;
@group(0) @binding(7) var near_dist: texture_2d<f32>;
@group(0) @binding(8) var noise_tex: texture_3d<f32>;
@group(0) @binding(9) var noise_smp: sampler;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    // From the camera (m).
    @location(0) rel: vec3<f32>,
    // A ribbon: x metres across from its middle, y metres along. A streak: -1..1 across, 0..1 along.
    @location(1) uv: vec2<f32>,
    // A ribbon: its unit side, w half a strand's width (m).
    @location(2) side: vec4<f32>,
    // A ribbon: x the strands' half spacing as seen, y how far the wobble moves them sideways and z up (m, as seen), w thickness.
    @location(3) look: vec4<f32>,
    // A ribbon: x its age (s), y along its life; a streak: x its light.
    @location(4) age: vec2<f32>,
    @location(5) @interpolate(flat) kind: u32,
}

fn to_clip(rel: vec3<f32>) -> vec4<f32> {
    var c = view.clip_from_world * vec4<f32>(rel, 1.0);
    c.z = 0.5 * c.w;
    return c;
}

fn corner(vi: u32) -> vec2<f32> {
    let c = vi % 6u;
    return vec2<f32>(select(0.0, 1.0, c == 1u || c == 4u || c == 5u), select(0.0, 1.0, c == 2u || c == 3u || c == 5u));
}

const NOWHERE: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 1.0);

// The quad round a ball as the camera sees it (all of the screen from inside).
fn round_ball(vi: u32, centre: vec3<f32>, radius: f32, kind: u32) -> VertexOut {
    let k = corner(vi) * 2.0 - 1.0;
    var o: VertexOut;
    o.kind = kind;
    let d = length(centre);
    if d < radius * 1.08 {
        o.clip = vec4<f32>(k, 0.5, 1.0);
        return o;
    }
    let e = across(centre / d);
    let half = radius * d / sqrt(d * d - radius * radius);
    o.clip = to_clip(centre + (e[0] * k.x + e[1] * k.y) * half);
    return o;
}

fn cone_ball() -> vec4<f32> {
    let back = air.cone.z;
    return vec4<f32>(air.him.xyz + air.along.xyz * (CONE_FROM_M - 0.5 * back), 0.5 * back + 3.1);
}

fn plasma_ball() -> vec4<f32> {
    let size = air.plasma_tail.w;
    return vec4<f32>(air.him.xyz - air.along.xyz * 5.0 * size, 7.2 * size);
}

fn trail_vertex(vi: u32) -> VertexOut {
    let seg = vi / 6u;
    let k = corner(vi);
    let i = seg + u32(k.y);
    let p = air.trail[i];
    var o: VertexOut;
    o.kind = AERO_TRAIL;
    let along = air.trail[seg + 1u].at.xyz - air.trail[seg].at.xyz;
    if air.trail[seg].at.w < 0.0 || dot(along, along) < 1e-6 {
        o.clip = NOWHERE;
        return o;
    }
    // The ribbon faces the camera; the joint between two segments takes the way of both, or it opens on a bend.
    let before = air.trail[max(i, 1u) - 1u].at.xyz;
    let after = air.trail[min(i + 1u, 511u)].at.xyz;
    let joined = select(after - before, along, i == 0u || air.trail[i].at.w < 0.0 || dot(after - before, along) <= 0.0);
    let way = normalize(joined);
    let side = normalize(cross(way, p.at.xyz) + vec3<f32>(1e-6, 0.0, 0.0));
    let half = abs(p.at.w);
    let wobble = p.side.w * wobble_share(p.look.y);
    let seen = vec3<f32>(p.side.w * dot(p.side.xyz, side), wobble * dot(p.side.xyz, side), wobble * dot(air.up.xyz, side));
    let reach = abs(seen.x) + abs(seen.y) + abs(seen.z) + 2.3 * half;
    let across_m = (k.x * 2.0 - 1.0) * reach;
    // A pair sinks as it ages.
    let rel = p.at.xyz + side * across_m - air.up.xyz * (0.35 * p.look.y * smoothstep(0.0, 4.0, p.look.y));
    // End-on the ribbon has no width to show, and the whole trail lies on a point.
    let end_on = length(cross(way, normalize(p.at.xyz)));
    o.clip = to_clip(rel);
    o.rel = rel;
    o.uv = vec2<f32>(across_m, p.look.z + select(0.0, 4096.0, k.y > 0.5 && p.look.z < air.trail[seg].look.z - 2048.0) - select(0.0, 4096.0, k.y > 0.5 && p.look.z > air.trail[seg].look.z + 2048.0));
    o.side = vec4<f32>(side, half);
    o.look = vec4<f32>(seen, p.look.x * smoothstep(0.012, 0.09, end_on));
    o.age = vec2<f32>(p.look.y, p.look.w);
    return o;
}

// How far the vortex pair's own instability has bent the strands towards each other by this age (s), of their half spacing (Crow).
fn wobble_share(age: f32) -> f32 {
    return air.air.z * min(0.05 * (exp(age * 0.85) - 1.0), 1.15);
}

fn streak_vertex(vi: u32) -> VertexOut {
    let i = f32(vi / 6u);
    let k = corner(vi);
    let h = hash31(i * 7.13 + 3.7);
    let g = hash11(i * 3.31 + 11.0);
    let box = air.streak_look.x;
    let a = air.along.xyz;
    let mid = (fract(h + air.streaks.xyz) - 0.5) * box;
    let long = air.streak_look.y * mix(0.45, 1.35, g);
    let end = mid + a * (k.y - 0.5) * long;
    let side = normalize(cross(a, mid) + vec3<f32>(1e-6, 0.0, 0.0));
    let d = max(length(end), 0.05);
    // Never thinner than a pixel or so: thinner, it's as much fainter.
    let least = d * 1.5 / (view.main_pass_viewport.w * view.clip_from_view[1][1] * 0.5);
    let thick = air.streak_look.z * mix(0.5, 1.6, hash11(i * 1.77));
    let half = max(thick, least);
    let rel = end + side * half * (k.x * 2.0 - 1.0);
    var o: VertexOut;
    o.kind = AERO_STREAKS;
    o.clip = to_clip(rel);
    o.rel = rel;
    o.uv = vec2<f32>(k.x * 2.0 - 1.0, k.y);
    // Clear of him and the line he flies along, of the lens, and gone before the box's walls show.
    let off = mid - air.him.xyz;
    let clear = length(off - a * dot(off, a));
    let from_lens = length(mid - a * clamp(dot(mid, a), -0.5 * long, 0.5 * long));
    o.age = vec2<f32>(smoothstep(1.0, 3.6, clear) * smoothstep(0.5, 1.8, from_lens) * (1.0 - smoothstep(0.3, 0.48, length(mid) / box)) * min(thick / least, 1.0) * mix(0.3, 1.0, g * g), 0.0);
    return o;
}

@vertex
fn vertex(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VertexOut {
    if ii == AERO_CONE {
        let b = cone_ball();
        return round_ball(vi, b.xyz, b.w, ii);
    }
    if ii == AERO_PLASMA {
        let b = plasma_ball();
        return round_ball(vi, b.xyz, b.w, ii);
    }
    if ii == AERO_TRAIL {
        return trail_vertex(vi);
    }
    if ii == AERO_STREAKS {
        return streak_vertex(vi);
    }
    let r = air.rings[ii - AERO_RING];
    return round_ball(vi, r.at.xyz, r.at.w + 1.7 * r.normal.w, ii);
}

fn noise_at(p: vec3<f32>) -> vec4<f32> {
    return textureSampleLevel(noise_tex, noise_smp, p, 0.0);
}

// The unit ray through a pixel (through `main_pass_viewport`: under the render scale the pixels fill a corner).
fn ray_of(pixel: vec2<f32>) -> vec3<f32> {
    let vp = view.main_pass_viewport;
    let ndc = vec2<f32>((pixel.x - vp.x) / vp.z * 2.0 - 1.0, 1.0 - (pixel.y - vp.y) / vp.w * 2.0);
    let v = vec3<f32>(ndc.x / view.clip_from_view[0][0], ndc.y / view.clip_from_view[1][1], -1.0);
    return normalize((view.world_from_view * vec4<f32>(v, 0.0)).xyz);
}

// How far along its ray the scene stands (m; 1e9: nothing).
fn scene_along(pixel: vec2<f32>, d: vec3<f32>) -> f32 {
    let depth = textureLoad(scene_depth, vec2<i32>(pixel), 0);
    if depth <= 0.0 {
        return 1e9;
    }
    return view.clip_from_view[3][2] / depth / max(dot(d, -view.world_from_view[2].xyz), 1e-3);
}

fn dim_by(clouds: texture_2d<f32>, dist: texture_2d<f32>, px: vec2<f32>, pos: vec2<f32>, d: f32) -> f32 {
    let last_d = vec2<i32>(textureDimensions(dist)) - 1;
    let cloud_d = textureLoad(dist, min(vec2<i32>(pos / px.y), last_d), 0).r;
    let last_c = vec2<i32>(textureDimensions(clouds)) - 1;
    let tr = textureLoad(clouds, min(vec2<i32>(pos / px.x), last_c), 0).a;
    return mix(1.0, clamp(tr, 0.0, 1.0), smoothstep(0.9 * cloud_d, 1.1 * cloud_d, d));
}

fn cloud_dim(pos: vec2<f32>, d: f32) -> f32 {
    return dim_by(far_clouds, far_dist, air.cloud_px.xy, pos, d) * dim_by(near_clouds, near_dist, air.cloud_px.zw, pos, d);
}

// The light vapour sends to the eye along `d`: `shade` how much of the star's light gets to it, `open` how much of the sky.
fn vapour_light(d: vec3<f32>, shade: f32, open: f32) -> vec3<f32> {
    let sun = hero_light.sun.rgb * (0.7 + 0.75 * phase(dot(d, air.sun.xyz)));
    return (sun * shade + (hero_light.sky.rgb + hero_light.flat_e.rgb) * open * 0.85) / PI;
}

// Vapour between the lens and him thins out round the line of sight, so he's never lost in his own cloud: how much of it stays, `t` m
// along the ray `d`.
fn clear_of_him(d: vec3<f32>, t: f32) -> f32 {
    let along = dot(air.him.xyz, d);
    let off = length(air.him.xyz - d * along);
    return mix(mix(0.05, 1.0, smoothstep(0.45, 1.9, off)), 1.0, smoothstep(along + 0.2, along + 1.4, t));
}

// ---- The vapour cone ------------------------------------------------------------------------------------------------------------------

// The air thins and cools as it goes round him and its water comes out as a bell of cloud with a sharp outer face, closed behind by a
// flat shock where the pressure jumps back. `q` from his middle.
fn cone_density(q: vec3<f32>, fine: bool) -> f32 {
    let x = dot(q, air.along.xyz);
    let s = CONE_FROM_M - x;
    let back = air.cone.z;
    if s < 0.0 || s > back + 0.4 {
        return 0.0;
    }
    let out = q - air.along.xyz * x;
    let r = length(out);
    let slope = tan(min(air.cone.y, 1.42));
    let wide = 2.75;
    // Nothing to be had this far from either bell's face, whatever the noise there (most of the march).
    var some = false;
    for (var k = 0; k < 2; k++) {
        let sk = s - f32(k) * 1.15;
        let most = wide * select(1.0, 0.5, k == 1);
        let bell = 0.24 + most * (1.0 - exp(-max(sk, 0.0) * slope / most));
        some = some || (sk > 0.0 && r < 1.19 * bell && r > 0.81 * bell - 5.0 * (0.05 + 0.13 * sk));
    }
    if !some {
        return 0.0;
    }
    let t = air.him.w;
    // The gas streams back faster than the eye follows: slower here, or it would only flicker.
    let dir = out / max(r, 0.05);
    let n = noise_at(dir * 0.42 + air.along.xyz * (0.16 * s - 1.9 * t));
    // Fine threads drawn out along the flow.
    let threads = noise_at(dir * 1.55 + air.along.xyz * (0.11 * s - 1.3 * t));
    var d = 0.0;
    // Two bells: from his shoulders, and a smaller one from his hips.
    for (var k = 0; k < 2; k++) {
        let onset = f32(k) * 1.15;
        let most = wide * select(1.0, 0.5, k == 1);
        let sk = s - onset;
        if sk <= 0.0 {
            continue;
        }
        let bell = 0.24 + most * (1.0 - exp(-sk * slope / most));
        let inside = bell * (1.0 + 0.26 * (n.r - 0.5) + 0.10 * (threads.r - 0.5)) - r;
        let thick = 0.05 + 0.13 * sk;
        let face = smoothstep(0.0, 0.03 + 0.05 * sk, inside) * exp(-max(inside, 0.0) / thick);
        d = max(d, face * smoothstep(0.0, 0.3, sk) * select(1.0, 0.7, k == 1));
    }
    // The closing shock behind.
    d *= 1.0 - smoothstep(back * 0.62, back, s + (n.g - 0.5) * 0.7 + (threads.g - 0.5) * 0.6);
    if d <= 0.002 {
        return 0.0;
    }
    var torn = 0.12 + 1.9 * smoothstep(0.32, 0.78, 0.5 * n.r + 0.5 * threads.b);
    // In steady flight it comes and goes in arcs, where the air he meets is damper.
    let damp = noise_at(dir * 0.2 + vec3<f32>(0.0, 0.0, 0.33 * t)).r;
    torn *= mix(smoothstep(0.5, 0.72, damp), 1.0, clamp(air.jolt.z * 1.6 + 0.5 * f32(air.cone.w < 1.0), 0.0, 1.0));
    if fine {
        let f = noise_at(q * 0.7 + air.along.xyz * (-3.1 * t));
        torn *= 0.3 + 1.4 * smoothstep(0.15, 0.75, f.g);
    }
    return d * torn;
}

fn march_cone(pixel: vec2<f32>, d: vec3<f32>, far: f32) -> vec4<f32> {
    let b = cone_ball();
    let span = sphere_span(b.xyz, b.w, d);
    let t0 = max(span.x, 0.25);
    let t1 = min(span.y, far);
    if t1 <= t0 {
        return vec4<f32>(0.0);
    }
    let step = (t1 - t0) / f32(CONE_STEPS);
    let thick = 7.0 * air.cone.x;
    var t = t0 + step * dither(pixel, 0.0);
    var through = 1.0;
    var lit = vec3<f32>(0.0);
    for (var i = 0; i < CONE_STEPS; i++) {
        let q = d * t - air.him.xyz;
        let rho = cone_density(q, true);
        if rho > 0.0 {
            // What stands between here and the star.
            let toward = cone_density(q + air.sun.xyz * 0.22, false) + cone_density(q + air.sun.xyz * 0.7, false);
            let shade = 0.16 + 0.84 * exp(-thick * 0.32 * toward);
            let light = vapour_light(d, shade, 0.7 + 0.3 * dot(normalize(q), air.up.xyz));
            // It comes in over the first metres from the lens.
            let took = 1.0 - exp(-rho * thick * step * smoothstep(0.8, 3.0, t) * clear_of_him(d, t));
            lit += through * took * light;
            through *= 1.0 - took;
            if through < 0.02 {
                break;
            }
        }
        t += step;
    }
    return vec4<f32>(limited(lit, 4.0), 1.0 - through);
}

// ---- The rings ------------------------------------------------------------------------------------------------------------------------

fn ring_density(q: vec3<f32>, r: AeroRing) -> f32 {
    let n = r.normal.xyz;
    let h = dot(q, n);
    let flat = q - n * h;
    let off = length(flat) - r.at.w;
    let tube = r.normal.w;
    let age = r.look.y;
    let seed = r.look.z;
    // A smoke ring rolls about its own tube: the noise turns with it.
    let roll = 2.6 * age + 0.9 * length(vec2<f32>(h, off)) / tube;
    let turned = vec2<f32>(h * cos(roll) - off * sin(roll), h * sin(roll) + off * cos(roll));
    let dir = flat / max(length(flat), 1e-3);
    let scale = 0.42 / max(tube, 0.4);
    let p = (dir * r.at.w * 0.55 + n * turned.x + dir * turned.y) * scale + vec3<f32>(seed, seed * 1.7, seed * 2.3);
    let big = noise_at(p * 0.5);
    let small = noise_at(p * 1.35 + vec3<f32>(0.0, 0.31 * age, 0.0));
    // It tears more as it ages.
    let torn = 0.75 * (big.g - 0.45) + 0.55 * (small.g - 0.5) + 0.4 * (small.b - 0.5);
    let core = length(vec2<f32>(h * 1.25, off)) / tube;
    let tube_d = smoothstep(1.0, 0.35, core - torn * (0.7 + 0.8 * age));
    // The sheet inside: what's left of the disc of cloud the boom made.
    let sheet = r.look.w * smoothstep(0.0, -1.0, off / max(0.25 * r.at.w, 0.1)) * exp(-pow(h / (0.35 * tube + 0.1), 2.0)) * smoothstep(0.42, 0.85, big.r * 0.6 + small.g * 0.5);
    return max(tube_d * (0.45 + 0.9 * small.r), sheet);
}

fn march_ring(pixel: vec2<f32>, d: vec3<f32>, far: f32, index: u32) -> vec4<f32> {
    let r = air.rings[index];
    let tube = r.normal.w * 1.5;
    let span = sphere_span(r.at.xyz, r.at.w + tube, d);
    // Only between the planes the ring lies in.
    let slope = dot(d, r.normal.xyz);
    let mid = dot(r.at.xyz, r.normal.xyz);
    var a = -1e9;
    var b = 1e9;
    if abs(slope) > 1e-4 {
        let u = (mid - tube) / slope;
        let v = (mid + tube) / slope;
        a = min(u, v);
        b = max(u, v);
    } else if abs(mid) > tube {
        return vec4<f32>(0.0);
    }
    let t0 = max(max(span.x, a), 0.3);
    let t1 = min(min(span.y, b), far);
    if t1 <= t0 {
        return vec4<f32>(0.0);
    }
    let step = (t1 - t0) / f32(RING_STEPS);
    let thick = r.look.x;
    var t = t0 + step * dither(pixel, 0.0);
    var through = 1.0;
    var lit = vec3<f32>(0.0);
    for (var i = 0; i < RING_STEPS; i++) {
        let q = d * t - r.at.xyz;
        let rho = ring_density(q, r);
        if rho > 0.003 {
            let toward = ring_density(q + air.sun.xyz * r.normal.w * 0.35, r) + 0.8 * ring_density(q + air.sun.xyz * r.normal.w * 0.9, r);
            let shade = 0.12 + 0.88 * exp(-(0.4 + thick * 0.5 * r.normal.w) * toward);
            let light = vapour_light(d, shade, 0.55 + 0.35 * dot(normalize(q), air.up.xyz));
            let took = 1.0 - exp(-rho * thick * step * smoothstep(0.5, 3.0, t) * clear_of_him(d, t));
            lit += through * took * light;
            through *= 1.0 - took;
            if through < 0.02 {
                break;
            }
        }
        t += step;
    }
    return vec4<f32>(limited(lit, 4.0), 1.0 - through);
}

// ---- The contrail ---------------------------------------------------------------------------------------------------------------------

// Noise with lumps the size of the strand whatever that is now: between the two powers of two about it, so nothing slides as it swells.
fn lumps(along: f32, over: f32, size: f32, seed: f32) -> vec4<f32> {
    let l = log2(max(size, 0.02));
    let k = floor(l);
    let a = exp2(-k) * 0.055;
    let p = vec3<f32>(along * 0.5, over, seed * 37.0);
    return mix(noise_at(p * a + seed), noise_at(p * a * 0.5 + seed), l - k);
}

fn trail_colour(in: VertexOut) -> vec4<f32> {
    let half = in.side.w;
    let age = in.age.x;
    let s = in.uv.y;
    let wave = air.air.w;
    let link = smoothstep(0.55, 1.1, wobble_share(age));
    let d = normalize(in.rel);
    var through = 1.0;
    var lit = vec3<f32>(0.0);
    for (var k = 0; k < 2; k++) {
        let hand = f32(k) * 2.0 - 1.0;
        let swing = sin(s * wave + 0.7 * sin(s * wave * 0.37));
        let mid = hand * (in.look.x + in.look.y * swing) + in.look.z * swing;
        let n = lumps(s, in.uv.x + hand * 9.0, half, 0.21 + 0.4 * f32(k));
        // Ragged edges that open with age.
        let worn = 0.25 + 0.55 * smoothstep(0.0, 0.7, in.age.y);
        let u = (in.uv.x - mid) / (half * (0.7 + 0.8 * n.r));
        let body = exp(-2.2 * u * u);
        var rho = body * mix(0.6 + 0.7 * n.b, 1.25 * smoothstep(0.22, 0.72, n.g * 0.75 + n.b * 0.35), worn) * 1.35;
        // Where the strands meet they part into rings.
        rho *= mix(1.0, 0.15 + 0.85 * smoothstep(-0.55, 0.35, -swing), link);
        let took = 1.0 - exp(-rho * in.look.w * 2.2);
        // Lit as a round strand: the side towards the star, broken up by its own lumps.
        let bulge = clamp(u * 0.75, -0.95, 0.95);
        let normal = in.side.xyz * bulge - d * sqrt(1.0 - bulge * bulge);
        let facing = clamp(dot(normal, air.sun.xyz) * 0.5 + 0.5 + 0.7 * (n.g - 0.5), 0.0, 1.0);
        let light = vapour_light(d, 0.1 + 0.95 * facing * facing, 0.62 + 0.38 * dot(normal, air.up.xyz));
        lit += through * took * light;
        through *= 1.0 - took;
    }
    let w = 1.0 / in.clip.w;
    let near = smoothstep(1.6, 6.5, w) * clear_of_him(d, length(in.rel));
    return vec4<f32>(limited(lit, 4.0) * near, (1.0 - through) * near);
}

// ---- The plasma -----------------------------------------------------------------------------------------------------------------------

// Gas behind the bow shock, glowing: a thin bright cap ahead of him, a sheath round him that opens into a torn wake.
fn march_plasma(pixel: vec2<f32>, d: vec3<f32>, far: f32) -> vec4<f32> {
    let b = plasma_ball();
    let span = sphere_span(b.xyz, b.w, d);
    // None of it round the lens: what trails back past the camera only hid the view (the user, 2026-12-25).
    let lens = length(air.him.xyz);
    let t0 = max(span.x, 0.22 * lens);
    let t1 = min(span.y, far);
    if t1 <= t0 {
        return vec4<f32>(0.0);
    }
    let size = air.plasma_tail.w;
    let clock = air.him.w;
    let step = (t1 - t0) / f32(PLASMA_STEPS);
    var t = t0 + step * dither(pixel, 0.0);
    var lit = vec3<f32>(0.0);
    // Gas this hot isn't clear: it hides what's behind it, or against a day's sky its fire only washed out to white.
    var through = 1.0;
    for (var i = 0; i < PLASMA_STEPS; i++) {
        let q = d * t - air.him.xyz;
        let x = dot(q, air.along.xyz);
        let s = 1.38 * size - x;
        if s > 0.0 {
            let out = q - air.along.xyz * x;
            let r = length(out);
            let dir = out / max(r, 0.04);
            // The shock stands off him: a round nose, then slowly widening.
            let shock = size * (0.98 * sqrt(1.0 - exp(-s * 1.7 / size)) + 0.055 * s);
            let n = noise_at(dir * 0.33 + air.along.xyz * (0.075 * s / size - 1.3 * clock));
            let fine = noise_at(q * 0.31 / size + air.along.xyz * (-2.6 * clock));
            let torn = smoothstep(0.0, 3.5 * size, s);
            // (No thinner than the march can see, and as much fainter: at his nose it fell between the steps and showed as specks.)
            let gone = exp(-s * 1.7 / size);
            let steep = 0.83 * gone / sqrt(max(1.0 - gone, 0.02));
            let thin = size * (0.07 + 0.075 * s) * sqrt(1.0 + steep * steep);
            let thick = max(thin, 0.75 * step);
            let off = (r - shock * (1.0 - 0.3 * torn * (n.r - 0.35))) / thick;
            let sheet = exp(-off * off) * (thin / thick) * mix(1.0, 2.2 * smoothstep(0.4, 0.85, 0.6 * n.g + 0.55 * fine.b), torn);
            // Tongues of it trail far behind, thinner than the sheath, clear of the middle (he must be seen).
            let tongue = 0.55 * torn * smoothstep(0.62, 0.95, n.r * 0.65 + fine.g * 0.5) * smoothstep(shock * 1.05, shock * 0.45, r) * smoothstep(0.25 * size, 0.7 * size, r);
            let fall = exp(-s / (3.6 * size));
            let hot = exp(-s / (1.1 * size));
            // Fire's own streaks: drawn out along the flow, faster the further back.
            let streak = noise_at(dir * 0.9 + air.along.xyz * (0.03 * s / size - 2.2 * clock)).g;
            let lick = mix(1.0, 0.25 + 1.9 * smoothstep(0.35, 0.75, streak), torn);
            // (Thinner in front of him, coming on slowly past him: a sharp edge there showed the march's grain.)
            let along = dot(air.him.xyz, d);
            let before = mix(mix(0.05, 1.0, smoothstep(0.55, 2.1, length(air.him.xyz - d * along))), 1.0, smoothstep(along - 0.4, along + 3.4, t));
            let glow = (sheet * (0.35 + 0.65 * hot) + 1.4 * tongue) * fall * lick * before * smoothstep(0.22 * lens, 0.68 * lens, t);
            let took = 1.0 - exp(-glow * step * 1.25);
            // White-hot at the shock before him, then yellow, orange, red as it cools.
            let heart = clamp(hot * (0.55 + 0.75 * sheet), 0.0, 1.0);
            lit += through * took * mix(air.plasma_tail.rgb, air.plasma.rgb, heart * heart) * (0.7 + 0.8 * sheet);
            through *= 1.0 - 0.85 * took;
        }
        t += step;
    }
    return vec4<f32>(limited(lit * 2.4, 14.0), 1.0 - through);
}

// ---- The streaks ----------------------------------------------------------------------------------------------------------------------

// Dust and droplets hanging in the air, drawn out by the shutter as they go past: in the world, so they part round the view.
fn streak_colour(in: VertexOut) -> vec4<f32> {
    let across_k = 1.0 - in.uv.x * in.uv.x;
    let along_k = sin(PI * in.uv.y);
    let a = air.streaks.w * in.age.x * across_k * along_k * along_k;
    let light = vapour_light(normalize(in.rel), 0.8, 0.9);
    return vec4<f32>(limited(light, 3.0) * a, a * 0.55);
}

@fragment
fn fragment(in: VertexOut) -> @location(0) vec4<f32> {
    let pixel = in.clip.xy;
    if in.kind == AERO_TRAIL || in.kind == AERO_STREAKS {
        let rel_d = length(in.rel);
        let far = scene_along(pixel, in.rel / rel_d);
        var c: vec4<f32>;
        var soft = 0.4;
        if in.kind == AERO_TRAIL {
            c = trail_colour(in);
            soft = 1.0 + in.side.w;
        } else {
            c = streak_colour(in);
        }
        return c * clamp((far - rel_d) / soft, 0.0, 1.0) * cloud_dim(pixel, rel_d);
    }
    let d = ray_of(pixel);
    let far = scene_along(pixel, d);
    var c: vec4<f32>;
    var middle: f32;
    if in.kind == AERO_CONE {
        c = march_cone(pixel, d, far);
        middle = length(air.him.xyz);
    } else if in.kind == AERO_PLASMA {
        c = march_plasma(pixel, d, far);
        middle = length(air.him.xyz);
    } else {
        let index = in.kind - AERO_RING;
        c = march_ring(pixel, d, far, index);
        middle = length(air.rings[index].at.xyz);
    }
    return c * cloud_dim(pixel, middle);
}
