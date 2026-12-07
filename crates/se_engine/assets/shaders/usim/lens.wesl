// Universe Sandbox's black-hole lens (`Shader Graphs/MultiBlackHole`, pass 0; the decompile's
// `docs/systems/rendering-stars/compact-objects.md` §5.1, every instruction of `p0_ps_dx_e0.asm` accounted for; port guide
// §9.2 row 15): a full-screen pass over the HDR scene that pulls the picture in round each thrown black hole out to 4 of
// its radii and paints its horizon black. Ours: it runs after SE's bloom, before the exposure's tone mapping (US: before
// its post-processing; this engine's bloom has no threshold and spread the bright scene into a small hole's disc), a ray
// that misses a sphere is guarded (US relies on D3D's NaN rules), the normal is turned as a direction (US's `w = 1` on a
// camera at the origin is the same). US's three slips (compact-objects §5.1, lines 266-277) are each fixed behind a
// switch (`lframe.fix`, from `tune::LENS_*`; off, US's own): a camera within 4 radii sees the hole, the scene nearer than
// the hole is left alone, the pull is toward the hole's place on the screen. `throw/lens.rs` fills the holes, farthest
// first.

// US's `BlackHoleStruct` (48 bytes): `position.xyz` camera-relative render space, `position.w` the render-space
// radius (`TransformedRadius`: at least 2 px), `color.rgb` the horizon's colour (black), `data_a` read by no shader.
struct Hole {
    position: vec4<f32>,
    color: vec4<f32>,
    data_a: vec4<f32>,
}

struct LensFrameGpu {
    // Clip to render space (US's `unity_MatrixInvVP`), render space to clip (`unity_MatrixVP`) and render space to view
    // (`unity_MatrixV`).
    world_from_clip: mat4x4<f32>,
    clip_from_world: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    // xyz the camera in render space (`_WorldSpaceCameraPos`); w the number of holes (`_BlackHoleBufferLength`).
    camera: vec4<f32>,
    // The fixes, 1 on, 0 US's own: x the hole seen from within 4 radii (`tune::LENS_FROM_WITHIN`), y the scene nearer
    // than the hole left alone (`LENS_DEPTH`), z the pull toward the hole (`LENS_PULL_AT_HOLE`); w unused.
    fix: vec4<f32>,
    // xy the scene depth's drawn size (the solids' corner, px); zw unused.
    depth: vec4<f32>,
}

@group(0) @binding(0) var<uniform> lframe: LensFrameGpu;
@group(0) @binding(1) var<storage, read> holes: array<Hole>;
// The scene as it was (`_BlitTexture`, the copy: point fetches only).
@group(0) @binding(2) var scene: texture_2d<f32>;
@if(MSAA) @group(1) @binding(0) var scene_depth: texture_depth_multisampled_2d;
@if(NO_MSAA) @group(1) @binding(0) var scene_depth: texture_depth_2d;

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

fn fetch(uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(scene));
    return textureLoad(scene, clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - 1), 0);
}

// The scene's depth under a full-screen uv (its value as drawn in the solids' corner; reversed: nearer is larger).
fn scene_raw(uv: vec2<f32>) -> f32 {
    let size = vec2<i32>(lframe.depth.xy);
    return textureLoad(scene_depth, clamp(vec2<i32>(uv * lframe.depth.xy), vec2<i32>(0), size - 1), 0);
}

// A sphere's root along the ray: the near one (US's), or with `from_within` the far one when the near lies behind the
// camera (the camera inside the sphere) and the ray heads toward the centre (`b <= 0`: the far root's entry angle is the
// near one's mirrored, so the pull is the same; a ray heading away is left alone); `x` the root, `y` 1 when it is hit.
fn sphere_hit(b: f32, c2: f32, r: f32, from_within: bool) -> vec2<f32> {
    let disc = b * b - (c2 - r * r);
    let sq = sqrt(max(disc, 0.0));
    let near = -sq - b;
    let t = select(near, sq - b, from_within && near < 0.0 && b <= 0.0);
    return vec2<f32>(t, select(0.0, 1.0, disc >= 0.0 && t >= 0.0));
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
    let from_within = lframe.fix.x > 0.5;
    let raw_here = scene_raw(in.uv);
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
        // The horizon sphere's and the lens sphere's (4 R) roots, guarded where the ray misses.
        var hit_h = sphere_hit(b, c2, r, from_within).y;
        let lens = sphere_hit(b, c2, r * 4.0, from_within);
        var hit_l = lens.y;
        // Where the hole is on the screen and how deep (US ignores both, lines 266-277).
        let hc = lframe.clip_from_world * vec4<f32>(p, 1.0);
        let ahead = hc.w > 0.0;
        if lframe.fix.y > 0.5 && ahead && raw_here > hc.z / hc.w {
            hit_h = 0.0;
            hit_l = 0.0;
        }
        let centre = select(vec2<f32>(0.5), vec2<f32>(hc.x / hc.w * 0.5 + 0.5, 0.5 - hc.y / hc.w * 0.5), lframe.fix.z > 0.5 && ahead);
        if hit_l > 0.0 {
            let hp = cam + lens.x * d;
            let nrm = normalize(clamp(normalize(hp - p), vec3<f32>(-1.0), vec3<f32>(1.0)));
            let vh = normalize((lframe.view_from_world * vec4<f32>(hp, 1.0)).xyz);
            let nv = (lframe.view_from_world * vec4<f32>(nrm, 0.0)).xyz;
            let cx = vh.y * nv.z - vh.z * nv.y;
            let cy = vh.z * nv.x - vh.x * nv.z;
            let s = min(sqrt(cx * cx + cy * cy), 1.0);
            // (US: round the screen's centre, `0.5 -+ 0.5 c` and its mirror `1 - tgt`.)
            let tgt = saturate(vec2<f32>(centre.x - 0.5 * cy, centre.y + 0.5 * cx));
            let s2 = 1.0 - s * s;
            let w2 = s2 * s2;
            let w4 = w2 * w2;
            let w8 = w4 * w4;
            let w16 = w8 * w8;
            let w32 = w16 * w16;
            let a = mix(acc, 2.0 * centre - tgt, hit_l * w8);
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
