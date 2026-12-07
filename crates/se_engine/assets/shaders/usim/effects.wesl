// What a collision with a star leaves on screen besides the bodies (the decompile's `docs/systems/rendering-impacts.md`,
// "RI"; port guide §9.2 rows 11, 12, 14): the shockwave ring on a hit star (`Shader Graphs/Shockwave`, RI §5.3), the glow
// marks where fragments land (`SRP/SurfaceGlowParticles`, RI §5.4) and a supernova's blobs (`SRP/NovaGalaxyParticle`,
// `_NOVA_PARTICLE_TYPE_NOVA`, RI §5.9). Drawn by `throw/draw/effects.rs` in one pass of its own after the main pass and
// the clouds, over the solids' corner of the HDR scene (`LoadOp::Load`), each kind instanced from its pooled buffer
// (`throw/marks.rs`, `throw/nova.rs` fill them; the records are under the two-file test). No depth attachment: US's
// ZTest LEqual is done here against the scene's depth (this engine's depth is reversed: nearer is larger), no depth is
// written (US's ZWrite Off).

import super::blackbody::{ramp_uv, brightness_filter, fxc_atan};

struct EffectFrameGpu {
    // Render space to clip (US's `unity_MatrixVP`).
    clip_from_world: mat4x4<f32>,
    // xyz the camera in render space (US's `_WorldSpaceCameraPos`); w: URP's `_Time.x`, real seconds / 20 (the nova's
    // `cb0[132].x`, RI §5.9: taken as `_Time`, the decompile's likelier reading).
    camera: vec4<f32>,
}

// One shockwave ring (`Shockwave`, RI §3.3): the struck body's centre (camera-relative render space) and the shell's
// radius (1.01 of the drawn radius); the shell's turn (x, y, z, w; the mesh's Unity +Z, our -Z, towards the impact);
// the impact's direction (render space) and `_Position` (the extents); x `_Intensity`, y `_Offset`, z `_Temperature`.
struct RingInstance {
    position: vec3<f32>,
    scale: f32,
    rotation: vec4<f32>,
    normal: vec3<f32>,
    extent: f32,
    look: vec4<f32>,
}

// One glow mark (`ParentedParticleRenderer.Particle`, RI §3.4): its centre on the ground (camera-relative render space)
// and half its side; the ground's up there (render space); its colour times the envelope, as the vertex colour (sRGB).
struct MarkInstance {
    centre: vec3<f32>,
    half_side: f32,
    normal: vec3<f32>,
    pad: f32,
    color: vec4<f32>,
}

// One supernova blob (RI §5.9): its place (camera-relative render space) and `startSize` (render units: the mesh's
// vertices are at +-1); its particle colour (x speed x age, read by no shader; y `DoubleData.z`; z `GradientIndex`;
// w its turn about its z axis, radians); its nova's `_WorldPosition` (the blobs' centroid) and `_Radius`; `_RealRadius`
// (m), `_Age`, `_LuminositySun`, `_EmissionkWSqM`.
struct NovaBlob {
    position: vec3<f32>,
    size: f32,
    color: vec4<f32>,
    centre: vec3<f32>,
    radius: f32,
    nova: vec4<f32>,
}

@group(0) @binding(0) var<uniform> eframe: EffectFrameGpu;
@group(0) @binding(1) var<storage, read> rings: array<RingInstance>;
@group(0) @binding(2) var<storage, read> marks: array<MarkInstance>;
@group(0) @binding(3) var<storage, read> blobs: array<NovaBlob>;
// `LDR_Blackbody_Temperature_Ramp` (sRGB), column 0, linear clamp: the ring's colour.
@group(0) @binding(4) var ramp_map: texture_2d<f32>;
// `molten_01` (sRGB), trilinear repeat: the ring's front.
@group(0) @binding(5) var molten_map: texture_2d<f32>;
// `cloudnoise_3layer_02` (sRGB), trilinear repeat, and `crab_nebula_lookup` (sRGB), clamp: the blobs.
@group(0) @binding(6) var nova_noise: texture_2d<f32>;
@group(0) @binding(7) var nova_colors: texture_2d<f32>;
@group(0) @binding(8) var clamp_sampler: sampler;
@group(0) @binding(9) var repeat_sampler: sampler;
@if(MSAA) @group(1) @binding(0) var scene_depth: texture_depth_multisampled_2d;
@if(NO_MSAA) @group(1) @binding(0) var scene_depth: texture_depth_2d;

// The nova material's values (`HDRP NovaParticle`, RI §5.9, `data/t15/materials.json`): `_Nove_Center_Brightness`,
// `_Nova_Rim_Brightness`, `_Nova_Fade_Point`, `_Fresnel_Fade_Fully_Out`, `_Fresnel_Fade_Fully_In`; `_Opacity` 1 (desktop).
const NOVA_CENTRE: f32 = 1.0;
const NOVA_RIM: f32 = 1.0;
const NOVA_FADE_POINT: f32 = 0.3;
const FRESNEL_OUT: f32 = 0.15;
const FRESNEL_IN: f32 = 0.85;
const NOVA_OPACITY: f32 = 1.0;
// `_EyeBlowoutMultiplier`: SpaceGoggles' 0.5 (as `blackbody.wesl`'s `EYE_BLOWOUT`).
const EYE_BLOWOUT: f32 = 0.5;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @builtin(instance_index) instance: u32,
}

// A quaternion turning a vector.
fn turn(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn smooth01(x: f32) -> f32 {
    let s = saturate(x);
    return s * s * (3.0 - 2.0 * s);
}

// US's ZTest LEqual against the scene (reversed depth: the fragment is hidden where the scene is nearer).
fn behind_scene(clip: vec4<f32>) -> bool {
    let pix = clamp(vec2<i32>(clip.xy), vec2<i32>(0), vec2<i32>(textureDimensions(scene_depth)) - 1);
    return clip.z < textureLoad(scene_depth, pix, 0);
}

// ---- The shockwave ring (RI §5.3; `Shader_Graphs_Shockwave/p0_vk_e1.vert.wgsl`, `.frag.wgsl`) ---------------------

struct RingOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) @interpolate(flat) instance: u32,
}

// The shell at 1.01 of the body's drawn radius; the normal is the undeformed mesh's (`_Deformation` is the identity
// here: the port draws a star round).
@vertex
fn ring_vertex(v: Vertex) -> RingOut {
    let r = rings[v.instance];
    let w = r.position + turn(r.rotation, v.position * r.scale);
    var out: RingOut;
    out.clip = eframe.clip_from_world * vec4<f32>(w, 1.0);
    out.uv = v.uv;
    out.normal = turn(r.rotation, v.normal);
    out.instance = v.instance;
    return out;
}

@fragment
fn ring_fragment(in: RingOut) -> @location(0) vec4<f32> {
    if behind_scene(in.clip) {
        discard;
    }
    let r = rings[in.instance];
    let t = r.look.z;
    // (T / 364)^4 through the brightness filter (e = 0.5: ln(1 + min(x, 32)) from 1), times the ramp's column 0.
    let x4 = t * 0.0027472528;
    let x = max(x4 * x4 * x4 * x4, 1e-24);
    let rgb = brightness_filter(min(x, 65504.0)) * textureSample(ramp_map, clamp_sampler, ramp_uv(t)).rgb;
    // (1 - cos) / 2 of the angle from the impact, the front wobbled by the molten noise.
    let g = (1.0 - dot(normalize(in.normal), r.normal)) * 0.5;
    let nz = textureSample(molten_map, repeat_sampler, vec2<f32>(in.uv.x * r.look.y, in.uv.y)).rg;
    let w = g - 0.1 * nz.r * nz.r * nz.r * sqrt(r.extent) - r.extent;
    let ring = select(0.0, exp2(log2(1.0 - min(abs(w), 1.0)) * 130.0), w < 0.0);
    // Blend SrcAlpha One with alpha 1: added as it is.
    return vec4<f32>(rgb * ring * nz.g * r.look.x, 1.0);
}

// ---- The glow marks (RI §5.4; `SRP_SurfaceGlowParticles` Unlit, `p0_ps_dx_e1.asm`) ---------------------------------

struct MarkOut {
    @builtin(position) clip: vec4<f32>,
    // The corner, -1..1 each way.
    @location(0) corner: vec2<f32>,
    @location(1) @interpolate(flat) instance: u32,
}

// A quad flat on the ground (render alignment Local: it lies in the ground's plane, `rotation3D` from the impact's
// direction), counter-clockwise seen from above (Cull Back), from the vertex index (no vertex buffer).
@vertex
fn mark_vertex(@builtin(vertex_index) vid: u32, @builtin(instance_index) instance: u32) -> MarkOut {
    let corners = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
    let m = marks[instance];
    let c = corners[vid];
    let n = m.normal;
    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9);
    let t = normalize(cross(up, n));
    let b = cross(n, t);
    let w = m.centre + (t * c.x + b * c.y) * m.half_side;
    var out: MarkOut;
    out.clip = eframe.clip_from_world * vec4<f32>(w, 1.0);
    out.corner = c;
    out.instance = instance;
    return out;
}

@fragment
fn mark_fragment(in: MarkOut) -> @location(0) vec4<f32> {
    if behind_scene(in.clip) {
        discard;
    }
    let c = marks[in.instance].color.rgb;
    // The vertex colour decoded per channel (the renderer does not convert it), the falloff to the inscribed circle.
    let lin = select(pow((c + 0.055) * 0.947867, vec3<f32>(2.4)), c * 0.077399, c <= vec3<f32>(0.04045));
    let f0 = max(1.0 - length(in.corner), 0.0);
    let f = f0 * f0 * f0 * f0;
    // US writes (lin 3f, 3f) blended SrcAlpha One: lin 9 f^2 added. Written so here, added One One.
    return vec4<f32>(lin * (9.0 * f * f), 1.0);
}

// ---- The supernova's blobs (RI §5.9; `SRP_NovaGalaxyParticle` ForwardLit, `p0_vs_dx_e2.asm`, `p0_ps_dx_e2.asm`) ------

struct NovaOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world: vec3<f32>,
    // The fresnel factor (the vertex stage's `o9.w`).
    @location(2) fres: f32,
    @location(3) @interpolate(flat) instance: u32,
}

// US's `Cube` (three crossed diamond quads), turned about its z axis by the particle's rotation and scaled by its size.
@vertex
fn nova_vertex(v: Vertex) -> NovaOut {
    let b = blobs[v.instance];
    let a = b.color.w;
    let rz = vec4<f32>(0.0, 0.0, sin(a * 0.5), cos(a * 0.5));
    let w = b.position + turn(rz, v.position) * b.size;
    let n = turn(rz, v.normal);
    var out: NovaOut;
    out.clip = eframe.clip_from_world * vec4<f32>(w, 1.0);
    out.uv = v.uv;
    out.world = w;
    out.fres = smooth01((abs(dot(n, normalize(eframe.camera.xyz - w))) - FRESNEL_OUT) / (FRESNEL_IN - FRESNEL_OUT));
    out.instance = v.instance;
    return out;
}

@fragment
fn nova_fragment(in: NovaOut) -> @location(0) vec4<f32> {
    if behind_scene(in.clip) {
        discard;
    }
    let b = blobs[in.instance];
    let cg = b.color.y;
    let cb = b.color.z;
    // A soft disc on each quad.
    let a = saturate((length(in.uv - 0.5) - 0.5) * -4.0);
    let edge = a * a * (3.0 - 2.0 * a);
    let d = length(in.world - b.centre);
    let s = smooth01(d / b.radius);
    let q = in.uv * 2.0 - 1.0;
    let n = textureSample(nova_noise, repeat_sampler, q * 0.1 + s * q * 0.4 + cg);
    let k = s * ((max(cos(10.0 * n.r - 20.0 * eframe.camera.w), 0.0) * (n.g - n.r) + n.r) * 0.5 + 1.0);
    let cu = n.r * 0.125 + 0.875;
    let m = saturate(k * (n.g - n.b) + n.b);
    let col = textureSample(nova_colors, clamp_sampler, vec2<f32>(cb * cu, k * cu)) * edge * (m * m * (3.0 - 2.0 * m));
    let rgb0 = col.rgb * (3.0 - 2.0 * k);
    let alpha = col.a * saturate(3.0 * k + 2.0) * (in.fres * in.fres) * saturate(NOVA_OPACITY);
    let rgb = saturate(rgb0 * 1.5);
    let g = saturate((log(b.nova.z / b.nova.x) / log(10.0) + 10.0) / 6.0);
    if alpha * g - 0.001 < 0.0 {
        discard;
    }
    // The brightness, tone-compressed (the blowout curve with US's atan polynomial).
    let x = abs(b.nova.w / g);
    let at = fxc_atan(x) * 1.273241;
    let a2 = at * at;
    let p = a2 + (x - a2) / max(x, 1.0);
    let m2 = min(max(x, 1.0), 2.0);
    let qq = select(1.273277 * m2, m2, x >= 1.0);
    let e = saturate(EYE_BLOWOUT);
    let k5 = max(2.0 * e - 1.0, 0.0);
    let bb0 = qq + min(2.0 * e, 1.0) * (p - qq);
    let bright = max(bb0 + k5 * k5 * k5 * k5 * k5 * (b.nova.w / g - bb0), 0.0);
    let z = smooth01((d / b.radius - NOVA_FADE_POINT) / (1.0 - NOVA_FADE_POINT));
    return vec4<f32>(min(bright * mix(NOVA_CENTRE, NOVA_RIM, z) * rgb, vec3<f32>(65504.0)), alpha * g);
}
