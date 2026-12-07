// Universe Sandbox's black-hole lens (`Shader Graphs/MultiBlackHole`, pass 0; the decompile's
// `docs/systems/rendering-stars/compact-objects.md` §5.1, every instruction of `p0_ps_dx_e0.asm` accounted for; port guide
// §9.2 row 15): a full-screen pass over the finished HDR scene (before bloom, as US's `BeforeRenderingPostProcessing`)
// that pulls the picture in round each thrown black hole out to 4 of its radii and paints its horizon black. US's own
// quirks are kept: the pull points are absolute screen coordinates (the image inside a ring is a copy of what is near the
// screen centre), depth is ignored, a camera within 4 radii of a hole sees no lens and no horizon of it. Ours, as the port
// guide says: a ray that misses a sphere is guarded (US relies on D3D's NaN rules), and the normal is turned as a
// direction (US's `w = 1` on a camera at the origin is the same). `throw/lens.rs` fills the holes, farthest first.

// US's `BlackHoleStruct` (48 bytes): `position.xyz` camera-relative render space, `position.w` the render-space
// radius (`TransformedRadius`: at least 2 px), `color.rgb` the horizon's colour (black), `data_a` read by no shader.
struct Hole {
    position: vec4<f32>,
    color: vec4<f32>,
    data_a: vec4<f32>,
}

struct LensFrameGpu {
    // Clip to render space (US's `unity_MatrixInvVP`) and render space to view (`unity_MatrixV`).
    world_from_clip: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    // xyz the camera in render space (`_WorldSpaceCameraPos`); w the number of holes (`_BlackHoleBufferLength`).
    camera: vec4<f32>,
}

@group(0) @binding(0) var<uniform> lframe: LensFrameGpu;
@group(0) @binding(1) var<storage, read> holes: array<Hole>;
// The scene as it was (`_BlitTexture`, the copy: point fetches only).
@group(0) @binding(2) var scene: texture_2d<f32>;

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

fn fetch(uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(scene));
    return textureLoad(scene, clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - 1), 0);
}

@fragment
fn fragment(in: FullscreenOut) -> @location(0) vec4<f32> {
    // The pixel's ray (the vertex stage's view vector, through the inverse view-projection: here from the near plane,
    // this engine's far plane being at infinity; uv's y runs down the screen, as US's `_FlipY < 0.5`).
    let ndc = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);
    let near = lframe.world_from_clip * vec4<f32>(ndc, 1.0, 1.0);
    let cam = lframe.camera.xyz;
    let d = normalize(near.xyz / near.w - cam);
    let orig = fetch(in.uv);
    var hcol = vec3<f32>(0.0);
    var acc = in.uv;
    var mask = 0.0;
    var hz = 0.0;
    let n = u32(lframe.camera.w);
    for (var i = 0u; i < n; i++) {
        let h = holes[i];
        let p = h.position.xyz;
        let r = h.position.w;
        let oc = cam - p;
        let b = dot(oc, d);
        let c2 = dot(oc, oc);
        // The horizon sphere's and the lens sphere's (4 R) near roots, guarded where the ray misses.
        let disc_h = b * b - (c2 - r * r);
        let hit_h = select(0.0, 1.0, disc_h >= 0.0 && -sqrt(max(disc_h, 0.0)) - b >= 0.0);
        let r4 = r * 4.0;
        let disc_l = b * b - (c2 - r4 * r4);
        let t_l = -sqrt(max(disc_l, 0.0)) - b;
        let hit_l = select(0.0, 1.0, disc_l >= 0.0 && t_l >= 0.0);
        if hit_l > 0.0 {
            let hp = cam + t_l * d;
            let nrm = normalize(clamp(normalize(hp - p), vec3<f32>(-1.0), vec3<f32>(1.0)));
            let vh = normalize((lframe.view_from_world * vec4<f32>(hp, 1.0)).xyz);
            let nv = (lframe.view_from_world * vec4<f32>(nrm, 0.0)).xyz;
            let cx = vh.y * nv.z - vh.z * nv.y;
            let cy = vh.z * nv.x - vh.x * nv.z;
            let s = min(sqrt(cx * cx + cy * cy), 1.0);
            let tgt = saturate(vec2<f32>(0.5 - 0.5 * cy, 0.5 + 0.5 * cx));
            let s2 = 1.0 - s * s;
            let w2 = s2 * s2;
            let w4 = w2 * w2;
            let w8 = w4 * w4;
            let w16 = w8 * w8;
            let w32 = w16 * w16;
            let a = mix(acc, vec2<f32>(1.0) - tgt, hit_l * w8);
            let bb = mix(a, tgt, hit_l * w32);
            acc = mix(bb, in.uv, hit_h * hit_l);
        }
        mask = min(mask + hit_l, 1.0);
        hz = min(hz + hit_h, 1.0);
        hcol = mix(hcol, h.color.rgb, hit_h);
    }
    let src = fetch(acc);
    let res = mix(src, vec4<f32>(hcol, 1.0), hz);
    return mix(orig, res, mask);
}
