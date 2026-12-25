// The Viltrumite mod's glowing trail, dust and craters (viltrumite/fx.rs, spec F9). (The vapour, the fronts, the contrail and the plasma
// are hero_aero.wesl's.) The trail is an additive pass after the clouds and before the solids' upscale, drawn into the solids' corner of
// the main texture, with no depth attachment and no vertex buffers: every vertex comes from `fx`, one storage buffer written in place.
// `clip.z = 0.5 w`: nothing is cut by the near plane, which he pulls in as it is; what's behind the camera still is.
//
// They read the scene's depth for a soft edge against the ground and against him, and the clouds' own buffers: a point beyond the
// clouds' distance on its ray is dimmed by their transmittance. (Drawn in the main pass, every cloud on the ray would dim them, even
// clouds behind them.) Fallback textures stand in where the clouds didn't draw: distance and transmittance 1, which dims nothing.
//
// Impacts (step 8, viltrumite/impact.rs): the dust is a draw of its own here (`dust_vertex`, `dust_fragment`), blended over the scene,
// sprites from the smoke flipbook; the craters a pass of their own before the clouds (`decal_vertex`, `decal_fragment`), which multiplies
// what the main pass drew, so they take the ground's own light, night and cloud shadow, and follow whatever ground the depth says.

import bevy_render::view::View;
import super::hero_frame::HeroLight;
import super::pits::{REACH, pit_shape};

const PI: f32 = 3.14159265358979;

// A trail segment seen within about 9 degrees of end-on is dimmed (the sine of that angle): from a chase camera 20 degrees off his line
// none of it is, looking back along the trail its many ribbons don't pile up at the point it runs to.
const END_ON: f32 = 0.15;

struct FxPoint {
    // xyz from the camera, w half its width (m), negative where no segment goes from here to the next point.
    at: vec4<f32>,
    // rgb its light, a how far along its life (0 new).
    light: vec4<f32>,
}

// A crater (viltrumite/fx.rs `FxCraterGpu`).
struct FxCrater {
    // xyz its middle on the ground as drawn now, from the camera, w its radius (m).
    at: vec4<f32>,
    // xyz the ground's normal there, w its seed (0..1).
    up: vec4<f32>,
    // x how far in (0..1), y the pit's depth now (m; the ground really lies in it), z the heat left in it (0..1), w how far out it
    // reaches (radii).
    look: vec4<f32>,
    // xyz the sea's up there, w how high its middle stands over the sea (m; 1e9 on a body with none).
    sea: vec4<f32>,
}

// A burst of dust (viltrumite/fx.rs `FxDustGpu`).
struct FxDust {
    // xyz where it rose from, from the camera, w its age (s).
    at: vec4<f32>,
    // xyz up there, w its size (m).
    up: vec4<f32>,
    // rgb its colour (albedo), w its seed.
    look: vec4<f32>,
    // x its life (s), y gravity (m/s2), z the air's hold on it (s; 0 in vacuum), w its style: 0 a plume, 1 a ring along the ground,
    // 2 spray.
    motion: vec4<f32>,
    // xyz the way what struck was going along the ground, as a share of the throw (0 straight down), w the air's drift past (m/s).
    way: vec4<f32>,
}

struct FxRecords {
    // xyz his middle from the camera, w the clock (s, wrapped).
    him: vec4<f32>,
    // xyz the way he's going through the air, w his speed through it (m/s).
    along: vec4<f32>,
    // The far cloud buffers: x the resolved texels' size in pixels, y the trace's; the near pass's: z, w.
    cloud_px: vec4<f32>,
    // xyz towards the star (his own light's).
    sun: vec4<f32>,
    // His body as capsules round his bones, which the craters leave alone: x how many of `parts` (0: he isn't drawn).
    body: vec4<f32>,
    // The craters' burnt ground: x at the middle, y at the edge; z how high over the sea a point must stand to be ground (m).
    decal: vec4<f32>,
    // The capsules (viltrumite/impact.rs `BodyParts`): two points from the camera each (m), the first's w its radius.
    parts: array<vec4<f32>, 48>,
    trail: array<FxPoint, 256>,
    craters: array<FxCrater, 32>,
    dust: array<FxDust, 64>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> fx: FxRecords;
@group(0) @binding(2) var<storage, read> hero_light: HeroLight;
@if(MSAA) @group(0) @binding(3) var scene_depth: texture_depth_multisampled_2d;
@if(NO_MSAA) @group(0) @binding(3) var scene_depth: texture_depth_2d;
@group(0) @binding(4) var far_clouds: texture_2d<f32>;
@group(0) @binding(5) var far_dist: texture_2d<f32>;
@group(0) @binding(6) var near_clouds: texture_2d<f32>;
@group(0) @binding(7) var near_dist: texture_2d<f32>;
@group(0) @binding(8) var sprite: texture_2d<f32>;
@group(0) @binding(9) var sprite_smp: sampler;
// The tiling 3D noise (noise3.rs).
@group(0) @binding(13) var noise_tex: texture_3d<f32>;
@group(0) @binding(14) var noise_smp: sampler;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    // From the camera (m).
    @location(0) rel: vec3<f32>,
    // Across and along, each draw's own.
    @location(1) uv: vec2<f32>,
    @location(2) light: vec3<f32>,
}

fn to_clip(rel: vec3<f32>) -> vec4<f32> {
    var c = view.clip_from_world * vec4<f32>(rel, 1.0);
    c.z = 0.5 * c.w;
    return c;
}

// A quad's corner of the six vertices of `vi`: x, y each 0 or 1.
fn corner(vi: u32) -> vec2<f32> {
    let c = vi % 6u;
    return vec2<f32>(select(0.0, 1.0, c == 1u || c == 4u || c == 5u), select(0.0, 1.0, c == 2u || c == 3u || c == 5u));
}

// Two axes across `a`.
fn across(a: vec3<f32>) -> array<vec3<f32>, 2> {
    let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(a.y) > 0.9);
    let e1 = normalize(cross(a, helper));
    return array<vec3<f32>, 2>(e1, cross(a, e1));
}

@vertex
fn vertex(@builtin(vertex_index) vi: u32) -> VertexOut {
    let seg = vi / 6u;
    let k = corner(vi);
    let i = seg + u32(k.y);
    let p = fx.trail[i];
    // The ribbon faces the camera, along the path at this point.
    let before = fx.trail[seg].at.xyz;
    let after = fx.trail[seg + 1u].at.xyz;
    let side = normalize(cross(after - before + vec3<f32>(1e-3, 0.0, 0.0), p.at.xyz));
    let rel = p.at.xyz + side * abs(p.at.w) * (k.x * 2.0 - 1.0);
    // Seen end-on, the ribbons of a straight trail all cover the point it runs to, and their light adds up there, far past F9's 6: each
    // fades as it turns end-on (full from END_ON's sine of the angle between it and the eye's ray on).
    let end_on = length(cross(normalize(after - before + vec3<f32>(1e-3, 0.0, 0.0)), normalize(p.at.xyz)));
    var o: VertexOut;
    // (No segment here: a zero-area triangle.)
    o.clip = select(to_clip(rel), vec4<f32>(0.0, 0.0, 0.0, 1.0), fx.trail[seg].at.w < 0.0);
    o.rel = rel;
    o.uv = vec2<f32>(k.x * 2.0 - 1.0, p.light.a);
    o.light = p.light.rgb * smoothstep(0.0, END_ON, end_on);
    return o;
}

fn hash12(p: vec2<f32>) -> f32 {
    var q = fract(vec3<f32>(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

// Value noise, x wrapping at `wrap`.
fn noise2(p: vec2<f32>, wrap: f32) -> f32 {
    let i = floor(p);
    let f = p - i;
    let w = f * f * (3.0 - 2.0 * f);
    let x0 = i.x % wrap;
    let x1 = (i.x + 1.0) % wrap;
    let lo = mix(hash12(vec2<f32>(x0, i.y)), hash12(vec2<f32>(x1, i.y)), w.x);
    let hi = mix(hash12(vec2<f32>(x0, i.y + 1.0)), hash12(vec2<f32>(x1, i.y + 1.0)), w.x);
    return mix(lo, hi, w.y);
}

// A colour's brightest channel held to `most`, keeping the colour.
fn limited(c: vec3<f32>, most: f32) -> vec3<f32> {
    return c * min(most / max(max(c.r, max(c.g, c.b)), 1e-6), 1.0);
}

// How much of the point's light gets past the scene: a soft edge against what's in front of it. Reversed depth, infinite far plane.
fn soft_depth(pix: vec2<i32>, w: f32, soft_m: f32) -> f32 {
    let d = textureLoad(scene_depth, pix, 0);
    if d <= 0.0 {
        return 1.0;
    }
    return clamp((view.clip_from_view[3][2] / d - w) / soft_m, 0.0, 1.0);
}

fn dim_by(clouds: texture_2d<f32>, dist: texture_2d<f32>, px: vec2<f32>, pos: vec2<f32>, d: f32) -> f32 {
    let last_d = vec2<i32>(textureDimensions(dist)) - 1;
    let cloud_d = textureLoad(dist, min(vec2<i32>(pos / px.y), last_d), 0).r;
    let last_c = vec2<i32>(textureDimensions(clouds)) - 1;
    let tr = textureLoad(clouds, min(vec2<i32>(pos / px.x), last_c), 0).a;
    return mix(1.0, clamp(tr, 0.0, 1.0), smoothstep(0.9 * cloud_d, 1.1 * cloud_d, d));
}

// What the clouds leave of a point this far along its ray: the near pass's, then the far pass's.
fn cloud_dim(pos: vec2<f32>, d: f32) -> f32 {
    return dim_by(far_clouds, far_dist, fx.cloud_px.xy, pos, d) * dim_by(near_clouds, near_dist, fx.cloud_px.zw, pos, d);
}

fn trail_light(in: VertexOut) -> vec3<f32> {
    let u = in.uv.x;
    let lit = in.light * exp(-u * u * 3.0);
    return limited(lit, 6.0) * smoothstep(1.5, 10.0, 1.0 / in.clip.w);
}

@fragment
fn fragment(in: VertexOut) -> @location(0) vec4<f32> {
    let k = soft_depth(vec2<i32>(in.clip.xy), 1.0 / in.clip.w, 2.0) * cloud_dim(in.clip.xy, length(in.rel));
    return vec4<f32>(trail_light(in) * k, 0.0);
}

// ---- The craters ----------------------------------------------------------------------------------------------------------------------

// The earth under a ground of this colour: what grows on it (greener than it is red or blue) is only skin, brown soil lies under it; bare
// ground, rock, sand or dust is itself all the way down.
fn soil_under(c: vec3<f32>) -> vec3<f32> {
    let sum = max(c.r + c.g + c.b, 1e-6);
    let grown = smoothstep(0.345, 0.405, c.g / sum);
    return mix(c, vec3<f32>(1.16, 0.94, 0.72) * sum / 3.0 * 0.95, grown);
}

struct DecalOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) index: u32,
}

// How far a crater's box reaches either side of its ground (m): what's much higher (trees, a cliff behind) is left alone.
fn decal_tall(c: FxCrater) -> f32 {
    return 1.5 + 0.25 * c.at.w + c.look.y;
}

// The rectangle a crater's box covers on the screen (the whole screen when the camera is in it or beside it), each pixel once.
@vertex
fn decal_vertex(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> DecalOut {
    let c = fx.craters[ii];
    let n = normalize(c.up.xyz);
    let e = across(n);
    let reach = c.at.w * c.look.w;
    let tall = decal_tall(c);
    var lo = vec2<f32>(1e9);
    var hi = vec2<f32>(-1e9);
    var behind = 0u;
    for (var j = 0u; j < 8u; j++) {
        let k = vec3<f32>(select(-1.0, 1.0, (j & 1u) != 0u), select(-1.0, 1.0, (j & 2u) != 0u), select(-1.0, 1.0, (j & 4u) != 0u));
        let q = view.clip_from_world * vec4<f32>(c.at.xyz + (e[0] * k.x + e[1] * k.y) * reach + n * k.z * tall, 1.0);
        if q.w <= 1e-3 {
            behind += 1u;
        } else {
            lo = min(lo, q.xy / q.w);
            hi = max(hi, q.xy / q.w);
        }
    }
    if behind == 8u {
        lo = vec2<f32>(2.0);
        hi = vec2<f32>(2.0);
    } else if behind > 0u {
        lo = vec2<f32>(-1.0);
        hi = vec2<f32>(1.0);
    }
    lo = clamp(lo, vec2<f32>(-1.0), vec2<f32>(1.0));
    hi = clamp(hi, vec2<f32>(-1.0), vec2<f32>(1.0));
    var o: DecalOut;
    o.clip = vec4<f32>(mix(lo, hi, corner(vi)), 0.5, 1.0);
    o.index = ii;
    return o;
}

// Is this point on him? (He's drawn over the ground: the craters leave him alone.) Capsules round his bones, as he's posed this frame:
// the ground punch's fist, an arm on the ground, his back flying low over a crater.
fn in_him(p: vec3<f32>) -> bool {
    let n = min(u32(fx.body.x), 24u);
    if n == 0u || length(p - fx.him.xyz) > 3.0 {
        return false;
    }
    for (var i = 0u; i < n; i++) {
        let a = fx.parts[2u * i];
        let ab = fx.parts[2u * i + 1u].xyz - a.xyz;
        let t = clamp(dot(p - a.xyz, ab) / max(dot(ab, ab), 1e-8), 0.0, 1.0);
        if length(p - a.xyz - ab * t) < a.w {
            return true;
        }
    }
    return false;
}

// The light on a surface facing `n` on ground facing `up`, in his light: `lit_surface`'s terms without the albedo.
fn light_on(n: vec3<f32>, up: vec3<f32>) -> vec3<f32> {
    return hero_light.sun.rgb * max(dot(n, fx.sun.xyz), 0.0) + hero_light.sky.rgb * (0.5 + 0.5 * dot(n, up)) + hero_light.flat_e.rgb;
}

// A crater as a pixel sees it.
struct CraterHit {
    // From its middle (m): x, y along the ground's two axes; z over the ground as it was.
    at: vec3<f32>,
    // How much of it there is here (0: none).
    share: f32,
}

fn crater_hit(clip: vec4<f32>, c: FxCrater) -> CraterHit {
    var o: CraterHit;
    o.share = 0.0;
    let d = textureLoad(scene_depth, vec2<i32>(clip.xy), 0);
    // The point the pixel sees, from the camera. (Through `main_pass_viewport`: under the render scale the pixels fill a corner.)
    let vp = view.main_pass_viewport;
    let ndc = vec2<f32>((clip.x - vp.x) / vp.z * 2.0 - 1.0, 1.0 - (clip.y - vp.y) / vp.w * 2.0);
    let wp = view.world_from_clip * vec4<f32>(ndc, max(d, 1e-12), 1.0);
    let p = wp.xyz / wp.w;
    // Which way what it sees faces, from its neighbours (before any return: derivatives need every pixel of the quad).
    let face = cross(dpdx(p), dpdy(p));
    if d <= 0.0 || in_him(p) {
        return o;
    }
    let n = normalize(c.up.xyz);
    // Only what lies like the ground: a wall, a car's side or a rock's face standing up is left alone.
    let lying = smoothstep(0.4, 0.7, abs(dot(face, n)) / max(length(face), 1e-12));
    let rel = p - c.at.xyz;
    // Not the sea: its flat surface would pass for ground, and the crater's burn and rays would lie on the water.
    if c.sea.w + dot(rel, c.sea.xyz) < fx.decal.z {
        return o;
    }
    let h = dot(rel, n);
    let e = across(n);
    o.at = vec3<f32>(dot(rel, e[0]), dot(rel, e[1]), h);
    // On the ground as it lies now, in the pit or beside it.
    let r = length(o.at.xy) / c.at.w;
    let off = h - pit_shape(r) * c.look.y;
    if r < c.look.w {
        o.share = clamp(c.look.x, 0.0, 1.0) * lying * (1.0 - smoothstep(0.6 + 0.04 * c.at.w, 1.5 + 0.25 * c.at.w, abs(off)));
    }
    return o;
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
    var q = fract(vec3<f32>(p.xyx) * vec3<f32>(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.xx + q.yz) * q.zy);
}

// Broken ground: how far (in cells) from the nearest crack between plates of about one cell, and the plate's own number.
fn plates(p: vec2<f32>) -> vec2<f32> {
    let i = floor(p);
    let f = p - i;
    var near = 9.0;
    var to = vec2<f32>(0.0);
    var cell = vec2<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let g = vec2<f32>(f32(x), f32(y));
            let q = g + hash22(i + g) - f;
            let d = dot(q, q);
            if d < near {
                near = d;
                to = q;
                cell = g;
            }
        }
    }
    var edge = 9.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let g = cell + vec2<f32>(f32(x), f32(y));
            let q = g + hash22(i + g) - f;
            let across_k = q - to;
            if dot(across_k, across_k) > 1e-5 {
                edge = min(edge, dot(0.5 * (to + q), normalize(across_k)));
            }
        }
    }
    return vec2<f32>(edge, hash12(i + cell));
}

// The cracks round a crater: plates that are small in the bowl and long and radial outside it. x how deep in a crack (0..1), y the
// plate's number.
fn cracks(at: vec2<f32>, radius: f32, seed: f32) -> vec2<f32> {
    let r = length(at) / radius;
    if r < 0.4 {
        return vec2<f32>(0.0, 0.5);
    }
    // Wander, so no line is straight.
    let n = textureSampleLevel(noise_tex, noise_smp, vec3<f32>(at / radius * 0.45, seed), 0.0);
    let jag = textureSampleLevel(noise_tex, noise_smp, vec3<f32>(at / radius * 2.3, seed + 0.3), 0.0);
    let bent = at / radius + (n.rb - 0.5) * 0.16 + (jag.rb - 0.5) * 0.075;
    let rr = length(bent);
    let turn = atan2(bent.y, bent.x) / (2.0 * PI);
    // Rings and rays: whole rays round it, or a seam shows.
    let rays = 19.0;
    let q = vec2<f32>(turn * rays, 3.6 * log2(max(rr, 0.12)) + seed * 7.0);
    let i = plates(vec2<f32>(q.x + select(0.0, rays, q.x < 0.0), q.y));
    // How far from the crack in radii (a cell is as wide as its share of the way round), and how wide it gapes: most at the lip.
    let far = i.x * 2.0 * PI * rr / rays;
    let wide = 0.019 * (1.0 - smoothstep(0.9, 2.4, r)) * (0.25 + 1.5 * n.g * n.g) * smoothstep(0.45, 0.95, r);
    // (And hairlines across the plates.)
    var thin = 0.0;
    if r < 1.7 && jag.g > 0.35 {
        let hair_q = vec2<f32>(turn * 53.0, 9.7 * log2(max(rr, 0.12)) + seed * 3.0);
        let hair = plates(vec2<f32>(hair_q.x + select(0.0, 53.0, hair_q.x < 0.0), hair_q.y));
        thin = 0.55 * (1.0 - smoothstep(0.0, 0.0075, hair.x * 2.0 * PI * rr / 53.0)) * smoothstep(0.35, 0.65, jag.g) * (1.0 - smoothstep(1.0, 1.7, r));
    }
    let k = max(1.0 - smoothstep(wide * 0.45, wide + 0.004, far), thin) * smoothstep(0.4, 0.8, r) * (1.0 - smoothstep(1.6, 2.4, r + 0.9 * (n.r - 0.5)));
    return vec2<f32>(k, i.y);
}

// What a crater multiplies the scene by here: fresh dark earth in the bowl, the plates it broke and the cracks between them, the earth
// thrown out over the ground beyond in rays; and the pit's own walls as the ratio of their light to the level ground's (so the ground's
// own light, night and cloud shadow stay in it), the near wall's shadow with them.
@fragment
fn decal_fragment(in: DecalOut) -> @location(0) vec4<f32> {
    let none = vec4<f32>(1.0);
    let c = fx.craters[in.index];
    let hit = crater_hit(in.clip, c);
    if hit.share <= 0.0 {
        return none;
    }
    let radius = c.at.w;
    let flat = hit.at.xy;
    let r = length(flat) / radius;
    let seed = c.up.w;
    let reach = c.look.w;
    // (Beyond the cracks and the thrown-out earth nothing's changed.)
    if r > max(reach, 2.85) {
        return none;
    }
    let n = normalize(c.up.xyz);
    let e = across(n);
    let grain = textureSampleLevel(noise_tex, noise_smp, vec3<f32>(flat * 0.21, seed), 0.0);
    let fine = textureSampleLevel(noise_tex, noise_smp, vec3<f32>(flat * 0.83, seed + 0.4), 0.0);
    let broad = textureSampleLevel(noise_tex, noise_smp, vec3<f32>(flat / radius * 0.33, seed + 0.7), 0.0);
    let k = cracks(flat, radius, seed);
    // Fresh earth, darker and damp, clods in it.
    let inner = mix(fx.decal.x, fx.decal.y, smoothstep(0.1, 1.05, r)) * (0.72 + 0.5 * grain.g) * (0.86 + 0.28 * fine.b);
    // Thrown out: rays by the way round, each breaking up into clumps as it goes.
    let around = (atan2(flat.y, flat.x) + PI) / (2.0 * PI);
    let ray = 0.65 * noise2(vec2<f32>(around * 19.0, seed * 97.0), 19.0) + 0.35 * noise2(vec2<f32>(around * 47.0, seed * 53.0), 47.0);
    let ends = mix(1.25, reach, smoothstep(0.25, 0.85, ray));
    let thrown = (1.0 - smoothstep(0.9, 1.0, r / ends)) * smoothstep(0.15, 0.6, grain.g + 0.55 * (1.0 - r / ends));
    let outer = mix(1.0, 0.66 + 0.2 * fine.g, thrown);
    var albedo = mix(inner, outer, smoothstep(0.96, 1.16, r + 0.22 * (broad.r - 0.5)));
    // The colour of what's under the skin of it, in the bowl and where it was thrown.
    var hue = vec3<f32>(1.0);
    let tint = dust_tints[64u + in.index];
    if tint.w == seed && max(tint.r, max(tint.g, tint.b)) > 1e-6 {
        hue = clamp(soil_under(tint.rgb) / max(tint.rgb, vec3<f32>(1e-6)), vec3<f32>(0.3), vec3<f32>(3.0));
    }
    let bared = max(1.0 - smoothstep(0.98, 1.2, r + 0.22 * (broad.r - 0.5)), 0.85 * thrown);
    // Each plate a little its own shade, the cracks nearly black.
    albedo *= mix(1.0, 0.86 + 0.28 * k.y, smoothstep(0.5, 0.9, r) * (1.0 - smoothstep(1.3, 2.1, r)));
    albedo *= 1.0 - 0.82 * k.x;
    // The walls, by the pit's real slope, roughened by clods; the plates tilt.
    let step_r = 0.03;
    let slope = (pit_shape(r + step_r) - pit_shape(max(r - step_r, 0.0))) / (step_r + min(r, step_r)) * c.look.y / radius;
    let out_dir = (e[0] * flat.x + e[1] * flat.y) / max(length(flat), 1e-4);
    let rough = 0.55 * (1.0 - smoothstep(0.9, 1.8, r));
    let tilt = (k.y - 0.5) * 0.5 * smoothstep(0.55, 0.9, r) * (1.0 - smoothstep(1.2, 1.9, r));
    let wall = normalize(n - out_dir * (slope + tilt) + (e[0] * (grain.b - 0.5) + e[1] * (fine.r - 0.5)) * rough);
    // Does the pit's own rim stand between here and the star?
    var open = 1.0;
    let up_sun = dot(fx.sun.xyz, n);
    let along = vec2<f32>(dot(fx.sun.xyz, e[0]), dot(fx.sun.xyz, e[1]));
    if up_sun > 0.02 && length(along) > 0.01 && c.look.y > 0.05 {
        let here = pit_shape(r) * c.look.y;
        let climb = up_sun / length(along);
        let way = normalize(along);
        for (var i = 1; i <= 7; i++) {
            let s = f32(i) * radius * 0.26;
            let over = pit_shape(length(flat + way * s) / radius) * c.look.y - here - climb * s;
            open = min(open, 1.0 - smoothstep(-0.05 * radius, 0.05 * radius, over));
        }
    }
    let lit = hero_light.sun.rgb * max(dot(wall, fx.sun.xyz), 0.0) * open + hero_light.sky.rgb * (0.5 + 0.5 * dot(wall, n)) * (1.0 - 0.45 * smoothstep(1.0, 0.0, r)) + hero_light.flat_e.rgb;
    let ratio = clamp(lit / max(light_on(n, n), vec3<f32>(1e-6)), vec3<f32>(0.12), vec3<f32>(2.0));
    return vec4<f32>(mix(vec3<f32>(1.0), albedo * ratio * mix(vec3<f32>(1.0), hue, bared), hit.share), 1.0);
}

// What still glows: struck hard enough, the rock melts. Brightest in the cracks and the bowl's floor, skinning over as it cools.
@fragment
fn glow_fragment(in: DecalOut) -> @location(0) vec4<f32> {
    let c = fx.craters[in.index];
    let hit = crater_hit(in.clip, c);
    let heat = c.look.z;
    if hit.share <= 0.0 || heat <= 0.0 {
        return vec4<f32>(0.0);
    }
    let radius = c.at.w;
    let r = length(hit.at.xy) / radius;
    let k = cracks(hit.at.xy, radius, c.up.w);
    let n = textureSampleLevel(noise_tex, noise_smp, vec3<f32>(hit.at.xy / radius * 0.9, c.up.w + 0.02 * fx.him.w), 0.0);
    let floor_k = 1.0 - smoothstep(0.25, 0.95, r);
    let skin = smoothstep(1.05 - heat, 1.45 - heat, n.g + 0.35 * n.b);
    let hot = max(k.x * smoothstep(0.0, 0.5, heat) * (1.0 - smoothstep(0.9, 2.2, r / (0.6 + heat))), floor_k * skin) * heat;
    // Red, then orange, then nearly white.
    let colour = vec3<f32>(1.0, 0.16 + 0.42 * hot, 0.02 + 0.22 * hot * hot);
    return vec4<f32>(colour * hot * hot * 9.0 * hit.share * cloud_dim(in.clip.xy, 1.0), 0.0);
}

// ---- The dust -------------------------------------------------------------------------------------------------------------------------

// The lit ground on a ring round where a burst rose (`dust_tint`), and the seed of the burst it's for (another seed: not yet seen).
@group(0) @binding(10) var<storage, read> dust_tints: array<vec4<f32>, 96>;
// The same for the compute pass, and the scene it reads.
@group(0) @binding(11) var scene_colour: texture_2d<f32>;
@group(0) @binding(12) var<storage, read_write> dust_tint_out: array<vec4<f32>, 96>;

// A point's pixel in the solid's corner of the target, and whether the scene there is the point itself (nothing nearer in front).
fn seen_pixel(p: vec3<f32>) -> vec3<i32> {
    let q = view.clip_from_world * vec4<f32>(p, 1.0);
    if q.w <= 0.1 {
        return vec3<i32>(0, 0, 0);
    }
    let ndc = q.xy / q.w;
    if any(abs(ndc) >= vec2<f32>(0.995)) {
        return vec3<i32>(0, 0, 0);
    }
    let vp = view.main_pass_viewport;
    let pix = vec2<i32>(vec2<f32>(vp.x + (ndc.x * 0.5 + 0.5) * vp.z, vp.y + (0.5 - ndc.y * 0.5) * vp.w));
    let d = textureLoad(scene_depth, pix, 0);
    if d <= 0.0 {
        return vec3<i32>(0, 0, 0);
    }
    let scene_w = view.clip_from_view[3][2] / d;
    return vec3<i32>(pix, select(0, 1, abs(scene_w - q.w) < 0.12 * q.w + 1.5));
}

// Each burst's colour: the lit ground on a ring round where it rose, from the scene as the main pass drew it (before the craters, the
// clouds and the dust). A new burst takes it at once, then it follows slowly; off the screen it keeps what it had.
@compute @workgroup_size(96)
fn dust_tint(@builtin(local_invocation_index) i: u32) {
    // (The bursts, then the craters: the same for the ground beyond their thrown-out earth.)
    var middle: vec4<f32>;
    var up: vec4<f32>;
    var seed: f32;
    var ring: f32;
    if i < 64u {
        middle = fx.dust[i].at;
        up = fx.dust[i].up;
        seed = fx.dust[i].look.w;
        ring = max(up.w, 2.0) * 1.4;
    } else {
        middle = fx.craters[i - 64u].at;
        up = vec4<f32>(fx.craters[i - 64u].up.xyz, middle.w);
        seed = fx.craters[i - 64u].up.w;
        ring = middle.w * 2.9;
    }
    let had = dust_tint_out[i];
    if up.w <= 0.0 {
        return;
    }
    let n = normalize(up.xyz);
    let e = across(n);
    var sum = vec3<f32>(0.0);
    var count = 0.0;
    for (var k = 0u; k < 12u; k++) {
        let a = f32(k) / 12.0 * 2.0 * PI;
        let p = middle.xyz + (e[0] * cos(a) + e[1] * sin(a)) * ring;
        let s = seen_pixel(p);
        // (Not where he stands over it, or his cape dyes the dust.)
        let his = length(cross(normalize(p), fx.him.xyz)) < 1.7 && dot(p, fx.him.xyz) > 0.0;
        if s.z == 1 && !his {
            sum += textureLoad(scene_colour, s.xy, 0).rgb;
            count += 1.0;
        }
    }
    if count < 1.0 {
        return;
    }
    let now = sum / count;
    dust_tint_out[i] = vec4<f32>(select(now, mix(had.rgb, now, 0.15), had.w == seed), seed);
}

struct DustOut {
    @builtin(position) clip: vec4<f32>,
    // From the camera (m).
    @location(0) rel: vec3<f32>,
    // In the flipbook.
    @location(1) uv: vec2<f32>,
    // rgb its light, a how much of it there is.
    @location(2) colour: vec4<f32>,
    // The puff's radius (m), how far along its life, its own number, 1 for a drop or a splinter (the sprite's own shape).
    @location(3) @interpolate(flat) puff: vec4<f32>,
    // Across the puff, -1..1: right and up in the view.
    @location(4) ball: vec2<f32>,
    // xyz up there, w how high in the cloud it is (0..1).
    @location(5) up: vec4<f32>,
    // Across the quad, -1..1, whichever way it's turned and drawn out.
    @location(6) edge: vec2<f32>,
}

// One puff of a burst: thrown from where it rose by its style, the air holding it back (it surges, grows, rises a little and thins out) or
// none (it flies as thrown and falls back), its own frame of the flipbook. Stateless: all of it from the burst's age and the puff's hash.
//
// A blast into the ground is three things: the curtain (earth thrown up and out at about 45 degrees, fast, gone first), the surge (dust
// rolling out along the ground) and the column (what hangs over it after).
@vertex
fn dust_vertex(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> DustOut {
    let b = fx.dust[ii];
    let q = f32(vi / 6u);
    let seed = b.look.w * 61.0 + q * 1.37;
    let h1 = hash12(vec2<f32>(seed, 1.0));
    let h2 = hash12(vec2<f32>(seed, 2.0));
    let h3 = hash12(vec2<f32>(seed, 3.0));
    let h4 = hash12(vec2<f32>(seed, 4.0));
    let h5 = hash12(vec2<f32>(seed, 5.0));
    let h6 = hash12(vec2<f32>(seed, 6.0));
    let n = normalize(b.up.xyz);
    let e = across(n);
    // (Under 0: the front that tears it up hasn't got there yet.)
    let age = max(b.at.w, 0.0);
    let size = b.up.w;
    let life = max(b.motion.x, 0.1);
    let g = b.motion.y;
    var hold = b.motion.z;
    let style = u32(b.motion.w + 0.5);
    let az = h2 * 2.0 * PI;
    let flat = e[0] * cos(az) + e[1] * sin(az);
    // The surge by default.
    var el = mix(0.02, 0.14, h1);
    // (Further in some ways than others: no blast is a disc.)
    var speed = size * mix(1.3, 3.0, h3) * (0.55 + 0.85 * hash12(vec2<f32>(floor(h2 * 17.0), b.look.w * 57.0)));
    var puff = size * mix(0.2, 0.4, h4);
    var own_life = life * mix(0.5, 1.0, h5);
    var thick = 0.62;
    var grow = 1.35;
    var stretch = 0.0;
    var start = 0.35 * size;
    var drop = false;
    if style == 0u && h6 < 0.34 {
        // The curtain: in rays, not evenly.
        let rays = 0.55 + 0.9 * hash12(vec2<f32>(floor(h2 * 13.0), b.look.w * 91.0));
        el = mix(0.62, 1.0, h1);
        speed = size * mix(1.7, 4.4, h3 * h3) * rays;
        puff = size * mix(0.09, 0.2, h4);
        own_life = life * mix(0.22, 0.5, h5);
        hold *= 1.25;
        thick = 1.25;
        grow = 2.2;
        stretch = 1.0;
        start = 0.6 * size;
    } else if style == 0u && h6 > 0.68 {
        el = mix(1.0, 1.5, h1);
        speed = size * mix(0.5, 2.2, h3);
        puff = size * mix(0.24, 0.42, h4);
        thick = 0.46;
        grow = 1.7;
        start = 0.25 * size;
    } else if style == 1u {
        el = mix(0.02, 0.12, h1);
        speed = size * mix(1.0, 1.9, h3);
        puff = size * mix(0.16, 0.3, h4);
        thick = 0.42;
    } else if style == 2u {
        if h6 < 0.55 {
            drop = true;
            el = mix(1.0, 1.52, h1);
            speed = size * mix(1.0, 2.6, h3);
            puff = size * mix(0.07, 0.15, h4);
        } else {
            el = mix(0.2, 1.2, h1);
            speed = size * mix(0.4, 1.2, h3);
            puff = size * mix(0.25, 0.5, h4);
        }
        start = 0.0;
    }
    var origin = flat * start;
    var throw_dir = n * sin(el) + flat * cos(el) + b.way.xyz * (0.35 + 0.9 * h3);
    if style == 3u {
        // Glass: from all over the face, out and down.
        drop = true;
        speed = mix(3.0, 13.0, h3 * h3);
        puff = mix(0.025, 0.085, h4 * h4);
        origin = n * (h1 * size) + cross(n, b.way.xyz) * ((h2 - 0.5) * 0.7 * size);
        throw_dir = b.way.xyz + (vec3<f32>(h5, h6, h1) - 0.5) * 0.8;
    }
    let dir = normalize(throw_dir + n * 1e-4);
    var off: vec3<f32>;
    var vel: vec3<f32>;
    var a: f32;
    var frame: f32;
    let k = min(age / own_life, 1.0);
    if hold > 0.0 && !drop {
        // In air: held back, then hanging and drifting.
        let gone = 1.0 - exp(-age / hold);
        off = flat * start + dir * speed * hold * gone + n * (size * 0.16 * (1.0 - exp(-age / 3.0)) - 0.2 * f32(stretch > 0.0) * age * age);
        vel = dir * speed * exp(-age / hold);
        off += normalize(e[0] + e[1] * 0.4) * b.way.w * age * smoothstep(0.0, 3.0, age);
        puff *= 0.4 + grow * sqrt(k);
        a = smoothstep(0.0, 0.05, age) * pow(max(1.0 - k, 0.0), 1.9) * thick;
        frame = mix(5.0, 47.9, k);
        off -= n * min(dot(off, n) - 0.12 * puff, 0.0);
    } else {
        // As thrown, falling back; gone where it lands.
        vel = dir * speed - n * g * age;
        off = origin + dir * speed * age - n * 0.5 * g * age * age;
        let height = dot(off, n);
        off -= n * min(height, 0.0);
        a = smoothstep(0.0, 0.05, age) * (1.0 - smoothstep(0.75, 1.0, age / life)) * (1.0 - smoothstep(0.0, puff * 0.5 + 0.1, -height));
        frame = 14.0 + floor(h4 * 10.0);
    }
    // The quad, facing the camera, turned by its hash; the curtain's drawn out along the way it flies.
    let corner_k = corner(vi) * 2.0 - 1.0;
    let right = view.world_from_view[0].xyz;
    let up_v = view.world_from_view[1].xyz;
    let fly = vec2<f32>(dot(vel, right), dot(vel, up_v));
    let pull = stretch * clamp(length(fly) * 0.045 / max(puff, 0.05), 0.0, 2.4);
    let spin = select(h5 * 2.0 * PI + age * (h3 - 0.5) * 0.5, atan2(fly.y, fly.x), pull > 0.05);
    let shape = corner_k * vec2<f32>(1.0 + pull, 1.0);
    let kr = vec2<f32>(shape.x * cos(spin) - shape.y * sin(spin), shape.x * sin(spin) + shape.y * cos(spin));
    let rel = b.at.xyz + off + (right * kr.x + up_v * kr.y) * puff;
    let f = floor(frame);
    let cell = vec2<f32>(f % 7.0, floor(f / 7.0));
    var o: DustOut;
    o.clip = to_clip(rel);
    o.rel = rel;
    o.uv = (cell + corner_k * vec2<f32>(0.5, -0.5) + 0.5) / 7.0;
    o.ball = kr;
    o.edge = corner_k;
    o.up = vec4<f32>(n, clamp(dot(off, n) / max(1.4 * size, 0.5), 0.0, 1.0));
    // The colour of the lit ground it rose from, a little lighter (fine dust scatters more), once the scene has been read there; else, and
    // for spray, its own colour in his light, through the haze to him.
    let lit = hero_light.sun.rgb * (0.55 + 0.35 * max(dot(n, fx.sun.xyz), 0.0)) + hero_light.sky.rgb + hero_light.flat_e.rgb;
    var c = b.look.rgb / PI * lit * hero_light.haze_t.rgb + hero_light.haze_a.rgb;
    let tint = dust_tints[ii];
    if style == 3u {
        // Each piece turns as it falls and flashes when it faces right.
        let flash = pow(abs(sin(age * mix(6.0, 21.0, h5) + h6 * 6.283)), 14.0);
        c = hero_light.sky.rgb / PI * 1.3 + hero_light.sun.rgb / PI * 7.0 * flash;
    } else if style != 2u && tint.w == b.look.w {
        // Fine and dry, it's paler than the ground it rose from; the curtain is the earth itself.
        let soil = soil_under(tint.rgb);
        let grey = dot(soil, vec3<f32>(0.2126, 0.7152, 0.0722));
// (Under grass it's washed out by what grew there; bare ground's dust keeps the ground's own colour: Mars's is red.)
        let grown = smoothstep(0.345, 0.405, tint.g / max(tint.r + tint.g + tint.b, 1e-6));
        c = mix(soil, vec3<f32>(grey), mix(0.03, 0.27, grown)) * mix(mix(1.45, 2.1, grown), 1.05, stretch * (1.0 - k));
    }
    o.colour = vec4<f32>(c * mix(0.82, 1.12, h3), a);
    o.puff = vec4<f32>(puff, k, h4, f32(drop));
    return o;
}

@fragment
fn dust_fragment(in: DustOut) -> @location(0) vec4<f32> {
    let tex = textureSample(sprite, sprite_smp, in.uv);
    let w = 1.0 / in.clip.w;
    let soft = max(in.puff.x * 0.6, 0.3);
    // A ball of dust worn by the noise: thick where it's deep, torn at its edge, more holes as it ages. Never the sprite's own outline,
    // and gone before the quad's.
    let own = vec3<f32>(in.puff.z * 7.0, in.puff.z * 3.0, 0.05 * fx.him.w);
    let n = textureSampleLevel(noise_tex, noise_smp, vec3<f32>(in.ball, 0.0) * 0.27 + own, 0.0);
    let fine = textureSampleLevel(noise_tex, noise_smp, vec3<f32>(in.ball + (n.rb - 0.5) * 0.5, 0.5) * 0.8 + own * 1.7, 0.0);
    let finest = textureSampleLevel(noise_tex, noise_smp, vec3<f32>(in.ball + (fine.rb - 0.5) * 0.25, 0.2) * 2.3 + own * 2.9, 0.0);
    let inside = 1.0 - length(in.edge);
    let torn = 0.5 * n.r + 0.32 * fine.r + 0.18 * finest.r;
    let deep = inside * 1.15 + (torn - 0.5) * 1.7 - 0.12 - 0.3 * in.puff.y;
    let body = smoothstep(0.0, 0.62, deep) * smoothstep(0.0, 0.3, inside);
    var a = clamp(select(body * 1.15, tex.a * 1.9, in.puff.w > 0.5) * in.colour.a, 0.0, 0.88);
    a *= soft_depth(vec2<i32>(in.clip.xy), w, soft) * cloud_dim(in.clip.xy, length(in.rel)) * smoothstep(0.3, 2.2, w);
    // (Thinner between the camera and him: what he does is what's looked at.)
    let him = max(length(fx.him.xyz), 1.0);
    let before = 1.0 - smoothstep(0.55 * him, 1.3 * him, w);
    let past = length(cross(normalize(in.rel), fx.him.xyz));
    a *= 1.0 - smoothstep(60.0, 30.0, him) * before * mix(0.5, 0.94, 1.0 - smoothstep(0.5, 3.2, past));
    // Lit as the ball it is: its face towards the star bright, its underside dark, by the ratio to the level ground's light.
    let xy = clamp(in.ball + (n.rb - 0.5) * 1.3 + (fine.rb - 0.5) * 0.5, vec2<f32>(-1.0), vec2<f32>(1.0));
    let z = sqrt(max(1.0 - 0.5 * dot(xy, xy), 0.05));
    let face = normalize(view.world_from_view[0].xyz * xy.x + view.world_from_view[1].xyz * xy.y + view.world_from_view[2].xyz * z);
    let level = max(light_on(in.up.xyz, in.up.xyz), vec3<f32>(1e-6));
    let sun = hero_light.sun.rgb * (0.5 + 0.5 * dot(face, fx.sun.xyz)) * mix(0.88, 1.18, in.up.w);
    let through = pow(max(dot(normalize(in.rel), fx.sun.xyz), 0.0), 5.0) * (1.0 - a);
    let sky = hero_light.sky.rgb * (0.5 + 0.5 * dot(face, in.up.xyz)) * mix(0.85, 1.05, in.up.w);
    let ratio = clamp((sun + hero_light.sun.rgb * through + sky + hero_light.flat_e.rgb) / level, vec3<f32>(0.2), vec3<f32>(1.8));
    return vec4<f32>(in.colour.rgb * ratio * a, a);
}
