// The Viltrumite mod's bent and smeared scene (viltrumite/aero.rs): two full-screen passes over the solids' corner, each reading a copy
// of it, each run only while it has something to do.
//
// `blur`, before the air's own effects: what he flies past is smeared along the way it crosses the view while the shutter is open, worked
// out for each pixel from its depth (near ground streaks, the horizon and the sky hold still). He is kept sharp and out of the smear.
// `bend`, after them: light turned aside by the squeezed air of each shock front, most where the ray grazes it, as a real one shows; the
// jolt of a front going past the lens; the shimmer of hot gas.

import bevy_render::view::View;
import super::hero_aero_common::{AeroFront, AeroRecords, FRONTS, FRONT_CAP, FRONT_CONE, FRONT_SPHERE, PI, dither};

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> air: AeroRecords;
@if(MSAA) @group(0) @binding(3) var scene_depth: texture_depth_multisampled_2d;
@if(NO_MSAA) @group(0) @binding(3) var scene_depth: texture_depth_2d;
@group(0) @binding(4) var far_clouds: texture_2d<f32>;
@group(0) @binding(5) var far_dist: texture_2d<f32>;
@group(0) @binding(8) var noise_tex: texture_3d<f32>;
@group(0) @binding(9) var noise_smp: sampler;
@group(0) @binding(10) var scene: texture_2d<f32>;
@group(0) @binding(11) var scene_smp: sampler;

const BLUR_SAMPLES: i32 = 20;

@vertex
fn vertex(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i32(vi & 1u) * 4 - 1), f32(i32(vi >> 1u) * 4 - 1), 0.5, 1.0);
}

// The unit ray through a pixel, and in w how far along it one metre of depth is.
fn ray_of(pixel: vec2<f32>) -> vec4<f32> {
    let vp = view.main_pass_viewport;
    let ndc = vec2<f32>((pixel.x - vp.x) / vp.z * 2.0 - 1.0, 1.0 - (pixel.y - vp.y) / vp.w * 2.0);
    let v = vec3<f32>(ndc.x / view.clip_from_view[0][0], ndc.y / view.clip_from_view[1][1], -1.0);
    let l = length(v);
    return vec4<f32>((view.world_from_view * vec4<f32>(v / l, 0.0)).xyz, l);
}

fn depth_at(pixel: vec2<f32>) -> f32 {
    let d = textureLoad(scene_depth, vec2<i32>(pixel), 0);
    return select(1e9, view.clip_from_view[3][2] / max(d, 1e-12), d > 0.0);
}

// The scene's copy at a pixel of the solids' corner.
fn scene_at(pixel: vec2<f32>) -> vec3<f32> {
    let vp = view.main_pass_viewport;
    let p = clamp(pixel, vp.xy + 0.5, vp.xy + vp.zw - 0.5);
    return textureSampleLevel(scene, scene_smp, p / vec2<f32>(textureDimensions(scene)), 0.0).rgb;
}

// Is this point on him? Capsules round his bones as he's posed now, a little wide.
fn in_him(p: vec3<f32>, wide: f32) -> bool {
    let n = min(u32(air.body.x), 24u);
    if n == 0u || length(p - air.him.xyz) > 3.0 {
        return false;
    }
    for (var i = 0u; i < n; i++) {
        let a = air.parts[2u * i];
        let ab = air.parts[2u * i + 1u].xyz - a.xyz;
        let t = clamp(dot(p - a.xyz, ab) / max(dot(ab, ab), 1e-8), 0.0, 1.0);
        if length(p - a.xyz - ab * t) < a.w + wide {
            return true;
        }
    }
    return false;
}

// Is this point of the scene his: him, or his cape (which no capsule covers)? Anything that near him is, but the ground he stands on.
// What's his is never bent or smeared, and nothing else ever takes its colour from there: either one drew parts of him twice.
fn his(p: vec3<f32>) -> bool {
    let off = p - air.him.xyz;
    if air.body.x < 1.0 || dot(off, off) > 2.1 * 2.1 {
        return false;
    }
    return dot(off, air.up.xyz) > -0.8 || in_him(p, 0.08);
}

// The same for whatever the scene shows at a pixel, and just beside it (the copy is read between pixels).
fn shows_him(pixel: vec2<f32>) -> bool {
    let vp = view.main_pass_viewport;
    let him_px = pixel_of(air.him.xyz);
    let ahead = dot(air.him.xyz, -view.world_from_view[2].xyz);
    if ahead <= 0.0 || distance(pixel, him_px) > 2.4 * view.clip_from_view[1][1] * 0.5 * vp.w / max(ahead, 0.5) {
        return false;
    }
    for (var i = 0; i < 5; i++) {
        let step = select(vec2<f32>(f32(i & 1) * 3.0 - 1.5, f32(i >> 1) * 3.0 - 1.5), vec2<f32>(0.0), i == 4);
        let q = clamp(pixel + step, vp.xy, vp.xy + vp.zw - 1.0);
        let ray = ray_of(q);
        if his(ray.xyz * (depth_at(q) * ray.w)) {
            return true;
        }
    }
    return false;
}

fn pixel_of(rel: vec3<f32>) -> vec2<f32> {
    let q = view.clip_from_world * vec4<f32>(rel, 1.0);
    let vp = view.main_pass_viewport;
    let ndc = q.xy / max(q.w, 1e-4);
    return vec2<f32>(vp.x + (ndc.x * 0.5 + 0.5) * vp.z, vp.y + (0.5 - ndc.y * 0.5) * vp.w);
}

@fragment
fn blur(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = at.xy;
    let sharp = textureLoad(scene, vec2<i32>(pixel), 0);
    let ray = ray_of(pixel);
    var w = depth_at(pixel);
    if w > 1e8 {
        // Cloud in the way of the sky moves past too.
        let last_d = vec2<i32>(textureDimensions(far_dist)) - 1;
        let last_c = vec2<i32>(textureDimensions(far_clouds)) - 1;
        let through = textureLoad(far_clouds, min(vec2<i32>(pixel / air.cloud_px.x), last_c), 0).a;
        let cloud_d = textureLoad(far_dist, min(vec2<i32>(pixel / air.cloud_px.y), last_d), 0).r;
        if through > 0.75 || cloud_d < 5.0 {
            return sharp;
        }
        w = cloud_d / ray.w;
    }
    let p = ray.xyz * (w * ray.w);
    if his(p) {
        return sharp;
    }
    let ahead = -view.world_from_view[2].xyz;
    // (What would pass behind the camera within the shutter: only as far as it's still well in front.)
    let going = dot(air.blur.xyz, ahead);
    let shift = air.blur.xyz * min(1.0, 0.72 * w / max(abs(going), 1e-6));
    var slide = pixel_of(p - shift * 0.5) - pixel_of(p + shift * 0.5);
    let most = air.blur.w * view.main_pass_viewport.w;
    let long = length(slide);
    if long < 0.6 {
        return sharp;
    }
    slide *= min(long, most) / long;
    let him_w = dot(air.him.xyz, ahead);
    let him_px = pixel_of(air.him.xyz);
    // His reach on the screen (px): inside it a sample may be him, and isn't taken.
    let him_r = 2.2 * view.clip_from_view[1][1] * 0.5 * view.main_pass_viewport.w / max(him_w, 0.5);
    let start = dither(pixel, 0.0) - 0.5;
    var sum = sharp.rgb * 0.6;
    var count = 0.6;
    for (var i = 0; i < BLUR_SAMPLES; i++) {
        let k = (f32(i) + 0.5 + start) / f32(BLUR_SAMPLES) - 0.5;
        let q = pixel + slide * k;
        var take = 1.0;
        if him_w > 0.0 && distance(q, him_px) < him_r {
            // (Whatever is smeared, the ground under his feet too: his boots were drawn again in it.)
            // (One look a sample: `shows_him`'s five cost half a millisecond here, and a pixel's edge is lost in the smear.)
            let vp = view.main_pass_viewport;
            let at_q = clamp(q, vp.xy, vp.xy + vp.zw - 1.0);
            let ray_q = ray_of(at_q);
            take = select(1.0, 0.0, his(ray_q.xyz * (depth_at(at_q) * ray_q.w)));
        }
        sum += scene_at(q) * take;
        count += take;
    }
    return vec4<f32>(sum / count, sharp.a);
}

// How much a shell `thick` m through turns a ray that crosses it at `slant` (the cosine to its normal) where it curves with radius `r`:
// the way through is longest at a graze.
fn graze(slant: f32, r: f32, thick: f32) -> f32 {
    return 1.0 / sqrt(1.0 + slant * slant * max(r, 0.5) / (2.0 * thick));
}

struct Bent {
    // The turn in the view's plane, world axes (radians), and how much brighter.
    turn: vec3<f32>,
    bright: f32,
}

fn bent_by(normal: vec3<f32>, d: vec3<f32>, amount: f32, bright: f32) -> Bent {
    let flat = normal - d * dot(normal, d);
    let l = length(flat);
    return Bent(flat / max(l, 1e-3) * amount * smoothstep(0.0, 0.2, l), amount * amount * bright);
}

fn sphere_bend(f: AeroFront, d: vec3<f32>, far: f32) -> Bent {
    let along = dot(f.at.xyz, d);
    let miss = f.at.xyz - d * along;
    let b = length(miss);
    let r = f.at.w;
    let thick = f.look.y;
    var none = Bent(vec3<f32>(0.0), 0.0);
    if b > r + thick {
        return none;
    }
    let half = sqrt(max(r * r - b * b, 0.0));
    let slant = half / r;
    let k = graze(slant, r, thick) * (1.0 - smoothstep(r, r + thick, b)) * f.look.x;
    var sum = none;
    for (var i = 0; i < 2; i++) {
        let t = along + (f32(i) * 2.0 - 1.0) * half;
        // (Seen up to what stands in the way, softly; gone just in front of the lens.)
        let seen = smoothstep(0.3, 2.0, t) * (1.0 - smoothstep(0.97 * far, 1.03 * far, t));
        if seen <= 0.0 {
            continue;
        }
        let n = (d * t - f.at.xyz) / r;
        var share = seen * 0.5;
        if u32(f.axis.w) == FRONT_CAP {
            share *= smoothstep(f.look.z - 0.12, f.look.z + 0.12, dot(n, f.axis.xyz));
        }
        let one = bent_by(n, d, k * share, f.look.w);
        sum.turn += one.turn;
        sum.bright += one.bright;
    }
    return sum;
}

fn cone_bend(f: AeroFront, d: vec3<f32>, far: f32) -> Bent {
    var sum = Bent(vec3<f32>(0.0), 0.0);
    let a = f.axis.xyz;
    let c = f.look.z;
    let sn = sqrt(max(1.0 - c * c, 0.0));
    let m = dot(d, a);
    let e = -dot(f.at.xyz, a);
    let qa = m * m - c * c;
    let qb = m * e + c * c * dot(d, f.at.xyz);
    let qc = e * e - c * c * dot(f.at.xyz, f.at.xyz);
    let disc = qb * qb - qa * qc;
    if disc <= 0.0 || abs(qa) < 1e-6 {
        return sum;
    }
    for (var i = 0; i < 2; i++) {
        let t = (-qb + (f32(i) * 2.0 - 1.0) * sqrt(disc)) / qa;
        let v = d * t - f.at.xyz;
        let s = -dot(v, a);
        if t <= 0.3 || s <= 0.0 || s >= f.at.w || t > far {
            continue;
        }
        let out = v + a * s;
        let r = length(out);
        let n = out / max(r, 1e-3) * c + a * sn;
        // It frays as it spreads.
        let ripple = 0.6 + 0.8 * textureSampleLevel(noise_tex, noise_smp, v * 0.055 + a * (air.him.w * 1.7), 0.0).r;
        // (Nothing at the very edge, or the scene inside the cone was cut out along two straight lines.)
        let slant = abs(dot(n, d));
        let edge = smoothstep(0.0, 1.1 * sqrt(2.0 * f.look.y / max(r / max(c, 0.05), 0.5)), slant);
        let k = f.look.x * ripple * edge * graze(slant, r / max(c, 0.05), f.look.y) * (1.0 - s / f.at.w) * smoothstep(0.0, 1.0, s) * smoothstep(0.3, 2.5, t);
        let one = bent_by(n, d, k, f.look.w);
        sum.turn += one.turn;
        sum.bright += one.bright;
    }
    return sum;
}

@fragment
fn bend(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = at.xy;
    let sharp = textureLoad(scene, vec2<i32>(pixel), 0);
    let ray = ray_of(pixel);
    let d = ray.xyz;
    let far = depth_at(pixel) * ray.w;
    let vp = view.main_pass_viewport;
    var turn = vec3<f32>(0.0);
    var bright = 0.0;
    for (var i = 0u; i < FRONTS; i++) {
        let f = air.fronts[i];
        let kind = u32(f.axis.w);
        if kind == 0u {
            continue;
        }
        var b: Bent;
        if kind == FRONT_CONE {
            b = cone_bend(f, d, far);
        } else {
            b = sphere_bend(f, d, far);
        }
        turn += b.turn;
        bright += b.bright;
    }
    // Radians to pixels, right and down.
    let scale = view.clip_from_view[1][1] * 0.5 * vp.w;
    var slide = vec2<f32>(dot(turn, view.world_from_view[0].xyz), -dot(turn, view.world_from_view[1].xyz)) * scale;
    let mid = (pixel - vp.xy) / vp.zw * 2.0 - 1.0;
    let jolt = air.jolt.x;
    if jolt > 0.0 {
        // The front goes over the lens: the view springs outward and back, most at the edges.
        slide += mid * dot(mid, mid) * jolt * 0.045 * vp.w;
    }
    if air.jolt.w > 0.0 && far > 2.0 {
        // Hot gas round him and behind.
        let off = d * dot(air.him.xyz, d) - air.him.xyz;
        let near = exp(-dot(off, off) / 5.0);
        if near > 0.01 {
            let q = d * 3.1 + vec3<f32>(0.0, -2.3 * air.him.w, 0.7 * air.him.w);
            let n = textureSampleLevel(noise_tex, noise_smp, q, 0.0);
            slide += (n.rb - 0.5) * near * air.jolt.w * 0.016 * vp.w;
        }
    }
    if his(d * far) {
        return sharp;
    }
    if dot(slide, slide) < 0.02 && bright < 1e-3 {
        return sharp;
    }
    let part = 0.018 * (1.0 + air.jolt.y);
    // What lies there may be him: then half as far, else where it is.
    for (var k = 0; k < 3; k++) {
        if !shows_him(pixel - slide) && !shows_him(pixel - slide * (1.0 + part)) && !shows_him(pixel - slide * (1.0 - part)) {
            break;
        }
        slide *= select(0.45, 0.0, k == 2);
    }
    var c = vec3<f32>(scene_at(pixel - slide * (1.0 - part)).r, scene_at(pixel - slide).g, scene_at(pixel - slide * (1.0 + part)).b);
    c *= 1.0 + min(bright, 0.8);
    return vec4<f32>(c, sharp.a);
}
