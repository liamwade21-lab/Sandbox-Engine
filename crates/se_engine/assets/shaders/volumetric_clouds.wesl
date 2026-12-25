// Volumetric clouds (volumetric_clouds.rs).
//
// The active body's cover map, built once per body: a cube (SE's tile faces, y the pole) holding in
// each channel one cloud layer's cover in that layer's frame: `cover_gen` per face (SE's terra
// clouds, the port's procedural clouds, or a catalog cloud map), `cover_down` its mips.
//
// Then four full-screen passes per frame over the solids' corner of the main texture, after the main
// pass and before the solids' upscale:
//   depth_down: the scene's distance at the cloud resolution (each block's centre, for the
//               depth-aware upscale),
//   trace:      the ray-march through the layers up to the scene, lit by the star through the
//               atmosphere and the sky, then the haze between the camera and the clouds,
//   resolve:    blended with the reprojected previous result, clamped to the new neighbourhood,
//   composite:  upscaled by depth and blended over the scene,
//   weather_fx: falling rain or snow around the camera and lightning's light on the ground, at full
//               resolution over the scene.
// The trace also draws the weather in the air (rain and snow shafts under the clouds, fog, dust) and
// lightning glowing inside the clouds (weather_sim.wesl's fog and dust cube and flashes).
// Light is premultiplied: rgb the light the clouds add, a the transmittance of what lies behind.
// Positions in "sphere space" are the body frame divided by the ellipsoid's semi-axes (m from the
// centre), so a flattened planet's layers are spheres there.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;
import super::atmosphere_common::{AtmParams, ATM_AMBIENT_SCALE, atm_transmittance_sun, atm_irradiance, atm_path};
import super::eclipse::{EclipseLight, eclipse_light};
import super::cloud_cover::{se_terra_clouds, proc_clouds, weather_cover, weather_shaped, fbm_aa, climb_dist};
import super::weather_geometry::{StormFlash, weather_rand, weather_rand3, bolt_segment};
import super::gas_giant::{GiantParams, gas_giant_cloud};
import super::usim::surface::dent::{dent_coord, dent_state, dent_bilinear};

const PI: f32 = 3.14159265358979;
const FAR: f32 = 1.0e30;
const MAX_STEPS: i32 = 112;
// The near pass's steps (its rays are at most `CloudView::lod.z` long).
const NEAR_STEPS: f32 = 32.0;
const LIGHT_STEPS: i32 = 5;
const LAYERS: i32 = 4;
// volumetric_clouds/detail.rs `DETAIL_SIZE`, `DETAIL_LEVELS`.
const DETAIL_SIZE: f32 = 2048.0;
const DETAIL_LEVELS: i32 = 3;

struct CloudView {
    // Camera-relative world (universe axes, the camera at the origin) from clip.
    world_from_clip: mat4x4<f32>,
    // Camera-relative sphere metres to clip (particles and lightning).
    clip_from_sphere: mat4x4<f32>,
    // The previous frame's clip from this frame's camera-relative world, through the body's frame.
    prev_clip_from_world: mat4x4<f32>,
    // Sphere space from world (upper 3x3).
    sphere_from_world: mat4x4<f32>,
    // xyz: the camera in sphere space (m), w: the body's reference radius (m).
    cam: vec4<f32>,
    // x: |cam| (m), y: the camera's altitude in sphere space (m), z: lowest layer bottom, w: 1 to drop
    // the history.
    cam2: vec4<f32>,
    // Per layer: x bottom, y top (m above the radius), z opacity (0: no layer), w how cumuliform (0..1).
    layer_a: array<vec4<f32>, 4>,
    // Per layer: x, y cos and sin of the layer's turn about the pole, z extinction per m, w unused.
    layer_b: array<vec4<f32>, 4>,
    // Per layer: rgb albedo, w SE's DayAmbient.
    layer_c: array<vec4<f32>, 4>,
    // x 1 for opaque, 2 for opaque with a colour map. yzw subsurface brightness, power and Hapke.
    layer_look: array<vec4<f32>, 4>,
    // xyz: towards the star (world), w: 1 when lit.
    sun_dir: vec4<f32>,
    // rgb: the star's light above the atmosphere, in the tables' scale; w SE's AmbientLighting, in it.
    sun_light: vec4<f32>,
    eclipse: EclipseLight,
    // x: 1 when drawn, y: shape noise frequency (1/m), z: detail noise frequency (1/m), w: divisor.
    params: vec4<f32>,
    // x: atmosphere on, y: the haze's light relative to the sun's, z: the cover map's texel (m), w:
    // highest layer top.
    atm_flags: vec4<f32>,
    // The ground's shadow map: xyz its centre in sphere space (m), w its half-width (m); its axes.
    shadow_c: vec4<f32>,
    shadow_e1: vec4<f32>,
    shadow_e2: vec4<f32>,
    // xyz: the shape and the detail noise's drift with the wind (sphere space, m, wrapped to their
    // periods).
    noise_off: vec4<f32>,
    detail_off: vec4<f32>,
    // xyz: the clouds' drift since the last frame (world, m).
    motion: vec4<f32>,
    // The weather effects: x rain and snow, y lightning, z fog, w dust (1 on).
    fx: vec4<f32>,
    // x: the effects' clock (s), y: the body's mean temperature (K), z: lightning's brightness, w: 1
    // to show the weather map.
    fx2: vec4<f32>,
    // xyz: wind at the camera (sphere space, m/s), w: clip at sea level.
    wind: vec4<f32>,
    ocean: vec4<f32>,
    // Freezing and evaporation interval (K), atmospheric participation.
    condensate: vec4<f32>,
    // Thermal contrast, K/m, fall speed scale, hydrostatic boiling correction (/m).
    rain_air: vec4<f32>,
    // Camera position modulo surface and particle periods, reduced in f64.
    surface_phase: vec4<f32>,
    particle_phase: array<vec4<f32>, 6>,
    // A gas giant's decks: x 1 for a giant, y their density (fading in as the camera comes down), z
    // the scale height (m).
    giant: vec4<f32>,
    // The far cross-fade (volumetric_clouds.rs, 40 to 60 radii): x the clouds' share (the flat shells
    // draw the rest), y the weather in the air's; z, w the near pass's range and divisor.
    lod: vec4<f32>,
    // The further lights (other stars, the planets' and moons' shine), which light the night side: xyz
    // towards each (world), w 1 when used; rgb their light above the atmosphere, in the tables' scale.
    extra_dir: array<vec4<f32>, 3>,
    extra_light: array<vec4<f32>, 3>,
    // The body's rings (their shadow): x inner, y outer radius (radii), z opacity, w 0 none, 0.5
    // untextured, 1 textured; ring_frame xyz the body's semi-axes over its radius (sphere space to the
    // body frame, the rings in its equator), w SE's rings winter.
    ring: vec4<f32>,
    ring_frame: vec4<f32>,
    // A hot gas giant's own glow (as its flat bands', planet.wesl `thermal_emission`): x its temperature
    // (thousand K), y the star's heating at the subsolar point, z the glow's scale (0 none), w the star's
    // temperature (K); glow_atmo rgb a glowing atmosphere's light in its haze.
    glow: vec4<f32>,
    glow_atmo: vec4<f32>,
    // Throw's draw maps of a collision on this giant (`surf_state`): x 1 while bound, y, z their size, w what turns
    // their glow into this pass's light; `surf_turn` the body frame to the tile's, as rows (volumetric_clouds.rs).
    surf: vec4<f32>,
    surf_turn: array<vec4<f32>, 3>,
    // Holes punched through the clouds, capsules: xyz one end (sphere space, m), w the radius; xyz the other, w how open (0..1).
    holes: array<vec4<f32>, 16>,
    // The cloud bands, highest first: x bottom, y top (m above the radius), the layers' heights merged
    // where they overlap; unused ones y < x (`ray_piece`).
    bands: array<vec4<f32>, 4>,
    // Each layer's detail cover patches (volumetric_clouds/detail.rs, DETAIL_LEVELS a layer, finest
    // first): xyz the centre in the layer's frame, w the tangent of the half-width (0: none).
    detail: array<vec4<f32>, 12>,
    atm: AtmParams,
};

struct CloudSize {
    // xy: the solids' size (px), zw: the cloud buffers' used size.
    size: vec4<f32>,
    // x: divisor (the near pass 1 or 2, the rest 2 or 4), y: 1 to drop the history, z: frame number,
    // w: the part of the ray traced (0 all, 1 beyond the near pass's range, 2 within it).
    params: vec4<f32>,
    // The trace buffer: xy its used size, z this frame's phase (0..3), w 1 when it holds a quarter of
    // the cloud texels (one of each 2 x 2 block, taking turns), 0 when it holds them all.
    trace: vec4<f32>,
};

struct CoverLayer {
    // x kind (0 none, 1 catalog map, 2 SE's terra clouds, 3 the port's procedural clouds, 4 overcast),
    // y the mapped cover's channel, z coverage.
    kind: vec4<f32>,
    se: array<vec4<f32>, 3>,
    proc: vec4<f32>,
    proc2: vec4<f32>,
};

struct CoverGen {
    layers: array<CoverLayer, 4>,
    // xyz: the star in the layers' frame (tidally locked worlds' substellar storm), w: the body's seed
    // (0..1, the weather's cloud pattern).
    sun: vec4<f32>,
    // A gas giant's SE preset (gas_giant.wesl `GiantParams`).
    giant_palette: array<vec4<f32>, 8>,
    giant: array<vec4<f32>, 5>,
};

@group(0) @binding(0) var<uniform> cv: CloudView;
@group(0) @binding(11) var<uniform> cs: CloudSize;
@if(MSAA) @group(0) @binding(1) var scene_depth: texture_depth_multisampled_2d;
@if(NO_MSAA) @group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var low_depth: texture_2d<f32>;
@group(0) @binding(3) var shape_tex: texture_3d<f32>;
@group(0) @binding(4) var detail_tex: texture_3d<f32>;
@group(0) @binding(5) var repeat_smp: sampler;
@group(0) @binding(6) var trace_tex: texture_2d<f32>;
@group(0) @binding(7) var trace_dist_tex: texture_2d<f32>;
@group(0) @binding(8) var history_tex: texture_2d<f32>;
@group(0) @binding(9) var clamp_smp: sampler;
@group(0) @binding(10) var resolved_tex: texture_2d<f32>;
@group(0) @binding(12) var inscatter_tex: texture_3d<f32>;
@group(0) @binding(13) var transmittance_tex: texture_2d<f32>;
@group(0) @binding(14) var irradiance_tex: texture_2d<f32>;
@group(0) @binding(15) var cover_tex: texture_cube<f32>;
// The body's weather cube (weather_sim.wesl `sim_out`, in the body frame on SE's tile faces): R the
// cover multiplier / 2, G the cover offset x 0.5 + 0.5, B convection, A precipitation.
@group(0) @binding(16) var weather_tex: texture_cube<f32>;
// The fog and dust cube (weather_sim.wesl `sim_out`): R fog, G dust.
@group(0) @binding(17) var fx_tex: texture_cube<f32>;
// The lightning channel and light sources from weather_sim.wesl sim_flash.
@group(0) @binding(18) var<storage, read> flashes: array<StormFlash, 8>;
@group(0) @binding(33) var far_clouds: texture_2d<f32>;
@group(0) @binding(34) var far_distance: texture_2d<f32>;
@group(0) @binding(35) var near_clouds: texture_2d<f32>;
@group(0) @binding(36) var near_distance: texture_2d<f32>;
// The weather's own cloud's pattern (`weather_pattern`), on SE's tile faces in the body frame.
@group(0) @binding(27) var pattern_tex: texture_cube<f32>;
// The light volume (volumetric_clouds.rs `LightVolume`; blackrack's design, docs/ksp-clouds-notes.md
// section 3): a grid over the cloud layers round the spot under the camera, its texels along the ground
// a gnomonic map about its centre (finer near it, `light_warp`), up the layers' height (finer near their
// bottom, where the heaps are); R the star's optical depth from each point to the clouds' top, G the
// cloud's straight up (the sky light's). `light_gen` fills a slice of the one being built; the march
// reads the other (`light_at`).
struct LightFrame {
    // xyz the unit direction of its centre (sphere space), w its half-width (m).
    c: vec4<f32>,
    e1: vec4<f32>,
    e2: vec4<f32>,
    // x, y the heights of its bottom and top (m above the radius), z 1 when it holds light, w the radius.
    h: vec4<f32>,
    // The star's direction (sphere space) it was built for.
    sun: vec4<f32>,
};
struct LightGen {
    frame: LightFrame,
    // x the slice, y the texels a side, z the slices.
    slice: vec4<f32>,
};
@group(0) @binding(28) var light_tex: texture_3d<f32>;
@group(0) @binding(29) var<uniform> lv: LightFrame;
@group(0) @binding(30) var<uniform> lgen: LightGen;
// The body's rings' texture (its alpha their density), for their shadow (`ring_shadow`).
@group(0) @binding(31) var ring_tex: texture_2d<f32>;
// Throw's draw maps' `state` of a collision on this giant (x the dent, yzw the glow: throw/surface/draw.rs), read only
// while `cv.surf.x` is 1; a 1x1 stand-in on every other body.
@group(0) @binding(32) var surf_state: texture_2d<f32>;
// The detail cover patches, a layer each (R: the cover after SE's 5% cut).
@group(0) @binding(19) var detail_cover: texture_2d_array<f32>;
// The cover map's passes.
@group(0) @binding(20) var<uniform> cg: CoverGen;
@group(0) @binding(21) var mapped_tex: texture_2d_array<f32>;
// x: the face, y: its size (texels).
@group(0) @binding(23) var<uniform> cover_face: vec4<f32>;
@group(0) @binding(24) var cover_src: texture_2d<f32>;
// The detail cover's generator pass: xyz the patch's centre, w the tangent of its half-width; the
// layer (info.x) and the patch's texels a side (info.y).
struct DetailGen {
    frame: vec4<f32>,
    info: vec4<f32>,
};
@group(0) @binding(25) var<uniform> dg: DetailGen;
// The resolve's cover optical depth per cloud texel (`Resolved::tau`), for the composite.
@group(0) @binding(26) var tau_tex: texture_2d<f32>;

// ---------------------------------------------------------------------------------------------
// The cover map.

// SE's planet tile faces (se_core planet_tiles `uv_to_cube`, the cube-map convention): u right, v down.
fn face_dir(face: i32, u: f32, v: f32) -> vec3<f32> {
    let s = 2.0 * u - 1.0;
    let t = 2.0 * v - 1.0;
    switch face {
        case 0: { return vec3<f32>(1.0, -t, -s); }
        case 1: { return vec3<f32>(-1.0, -t, s); }
        case 2: { return vec3<f32>(s, 1.0, t); }
        case 3: { return vec3<f32>(s, -1.0, -t); }
        case 4: { return vec3<f32>(s, -t, 1.0); }
        default: { return vec3<f32>(-s, -t, -1.0); }
    }
}

// The generators' cover averaged over 2 x 2 points of the texel: their wisps are far finer than a
// texel, and the flat shells see them as a pixel-wide average, a partial cover.
const COVER_SUB: i32 = 2;

// The weather's own cloud's pattern: warped fBm from about a thousand km across down to the texels
// (Earth), stretched along the parallels, with a finer one over it (ragged edges), about 0.5 on
// average; `fw` the texel's angle.
fn weather_pattern(d: vec3<f32>, fw: f32) -> f32 {
    let freq = 6.0;
    let seed = vec3<f32>(71.0, 13.0, 37.0) * cg.sun.w + vec3<f32>(3.1, 7.7, 1.3);
    let ps = vec3<f32>(d.x, d.y * 1.7, d.z);
    let f = fw * freq;
    let warp = vec3<f32>(
        fbm_aa(ps * freq * 0.5 + seed, 4, f * 0.5),
        fbm_aa(ps * freq * 0.5 + seed + vec3<f32>(5.2), 4, f * 0.5),
        fbm_aa(ps * freq * 0.5 + seed + vec3<f32>(9.1), 4, f * 0.5)) - vec3<f32>(0.5);
    let coarse = fbm_aa(ps * freq + warp * 2.2 + seed, 10, f);
    let fine = fbm_aa(ps * freq * 6.0 + warp * 9.0 + seed.zxy, 7, f * 6.0);
    return coarse * 0.65 + fine * 0.35;
}

struct CoverOut {
    @location(0) cover: vec4<f32>,
    @location(1) pattern: vec4<f32>,
};

@fragment
fn cover_gen(in: FullscreenVertexOutput) -> CoverOut {
    var out: CoverOut;
    let face = i32(cover_face.x);
    let texel = 1.0 / cover_face.y;
    out.pattern = vec4<f32>(weather_pattern(normalize(face_dir(face, in.uv.x, in.uv.y)), 0.5 * PI * texel), 0.0, 0.0, 1.0);
    // A gas giant (its main deck, kind 5): SE's band colour (rgb, as its square root) and cloud height
    // (a, a third of it), one sample a texel (the generator is costly and its bands smooth); a catalog
    // giant's own colour map instead (volumetric_clouds.rs `compose_face`: rgb the same, a its height
    // from its brightness), as its flat surface draws it.
    if i32(cg.layers[0].kind.x + 0.5) == 5 && cg.layers[0].kind.y > 0.5 {
        out.cover = textureSampleLevel(mapped_tex, clamp_smp, in.uv, face, 0.0);
        return out;
    }
    if i32(cg.layers[0].kind.x + 0.5) == 5 {
        let gc = gas_giant_cloud(normalize(face_dir(face, in.uv.x, in.uv.y)), GiantParams(cg.giant_palette, cg.giant));
        out.cover = vec4<f32>(sqrt(gc.rgb), clamp(gc.a / 3.0, 0.0, 1.0));
        return out;
    }
    // An opaque colour map occupies the spare channels of a single layer. The ground
    // and all density queries still see its full opacity in red.
    if cg.layers[0].kind.x == 4.0 && cg.layers[0].kind.y > 0.5 {
        out.cover = vec4<f32>(1.0, textureSampleLevel(mapped_tex, clamp_smp, in.uv, face, 0.0).rgb);
        return out;
    }
    // A sub-sample's angular size.
    let fp = 0.5 * PI * texel / f32(COVER_SUB);
    out.cover = vec4<f32>(0.0);
    for (var i = 0; i < LAYERS; i++) {
        let l = cg.layers[i];
        let kind = i32(l.kind.x + 0.5);
        var c = 0.0;
        if kind == 1 {
            let m = textureSampleLevel(mapped_tex, clamp_smp, in.uv, face, 0.0);
            c = m[i32(l.kind.y + 0.5)];
        } else if kind == 2 || kind == 3 {
            for (var k = 0; k < COVER_SUB * COVER_SUB; k++) {
                let o = (vec2<f32>(f32(k % COVER_SUB), f32(k / COVER_SUB)) + 0.5) / f32(COVER_SUB) - 0.5;
                let uv = in.uv + o * texel;
                let d = normalize(face_dir(face, uv.x, uv.y));
                if kind == 2 {
                    c += se_terra_clouds(d, l.kind.z, fp, cg.sun.xyz, l.se);
                } else {
                    c += proc_clouds(d, fp, l.proc, l.proc2);
                }
            }
            c /= f32(COVER_SUB * COVER_SUB);
        } else if kind == 4 {
            c = 1.0;
        }
        // SE drops the faintest 5% and rescales the rest (`cloudsFade`, as the flat shells).
        out.cover[i] = clamp((c - 0.05) / 0.95, 0.0, 1.0);
    }
    return out;
}

// A detail patch's axes around its centre c (as detail.rs `frame_axes`).
fn detail_e1(c: vec3<f32>) -> vec3<f32> {
    let a = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(c.y) > 0.99);
    return normalize(cross(a, c));
}

// A layer's detail patch from its generator: 2 x 2 points a texel, after SE's 5% cut.
@fragment
fn cover_patch(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let c = dg.frame.xyz;
    let e1 = detail_e1(c);
    let e2 = cross(c, e1);
    let l = cg.layers[i32(dg.info.x + 0.5)];
    let kind = i32(l.kind.x + 0.5);
    let texel = 2.0 / dg.info.y;
    let fp = dg.frame.w * texel * 0.5;
    var acc = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = (vec2<f32>(f32(k % 2), f32(k / 2)) - 0.5) * 0.5 * texel;
        let uv = in.uv * 2.0 - 1.0 + o;
        let d = normalize(c + (uv.x * e1 + uv.y * e2) * dg.frame.w);
        if kind == 2 {
            acc += se_terra_clouds(d, l.kind.z, fp, cg.sun.xyz, l.se);
        } else {
            acc += proc_clouds(d, fp, l.proc, l.proc2);
        }
    }
    return vec4<f32>(clamp((acc * 0.25 - 0.05) / 0.95, 0.0, 1.0), 0.0, 0.0, 1.0);
}

@fragment
fn cover_down(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.position.xy) * 2;
    let a = textureLoad(cover_src, p, 0) + textureLoad(cover_src, p + vec2<i32>(1, 0), 0);
    let b = textureLoad(cover_src, p + vec2<i32>(0, 1), 0) + textureLoad(cover_src, p + vec2<i32>(1, 1), 0);
    return (a + b) * 0.25;
}

// ---------------------------------------------------------------------------------------------
// The frame's passes.

fn divisor() -> i32 {
    return i32(cs.params.x);
}

// The solids' uv of a full-resolution pixel centre.
fn solid_uv(p: vec2<f32>) -> vec2<f32> {
    return p / cs.size.xy;
}

// The sample within a cloud texel's block, in the solids' uv.
fn cloud_uv(lp: vec2<i32>) -> vec2<f32> {
    // Match depth_down's actual depth sample. A half-pixel disagreement at 200,000 km
    // clipped entire decks against the ground on one side of the disc.
    let div = divisor();
    return (vec2<f32>(lp * div + div / 2) + 0.5) / cs.size.xy;
}

fn quarter() -> bool {
    return cs.trace.w > 0.5;
}

// This frame's texel of each 2 x 2 block: (0, 0), (1, 1), (1, 0), (0, 1) in turn.
fn phase_offset() -> vec2<i32> {
    let k = i32(cs.trace.z + 0.5);
    return vec2<i32>(select(0, 1, k == 1 || k == 2), select(0, 1, k == 1 || k == 3));
}

// The cloud texel a trace texel stands for.
fn traced_texel(tp: vec2<i32>) -> vec2<i32> {
    if !quarter() {
        return tp;
    }
    return min(tp * 2 + phase_offset(), vec2<i32>(cs.size.zw) - 1);
}

fn ray_dir(uv: vec2<f32>) -> vec3<f32> {
    let p = cv.world_from_clip * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 1.0, 1.0);
    return normalize(p.xyz / p.w);
}

// The distance (m) to the scene at a reversed-depth value (0: nothing drawn, infinitely far).
fn scene_dist(uv: vec2<f32>, d: f32) -> f32 {
    if d <= 0.0 {
        return FAR;
    }
    let p = cv.world_from_clip * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return length(p.xyz / p.w);
}

fn depth_at(p: vec2<i32>) -> f32 {
    return textureLoad(scene_depth, p, 0);
}

@fragment
fn depth_down(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let lp = vec2<i32>(in.position.xy);
    let div = divisor();
    let p = min(lp * div + vec2<i32>(div / 2), vec2<i32>(cs.size.xy) - 1);
    return vec4<f32>(scene_dist(solid_uv(vec2<f32>(p) + 0.5), depth_at(p)), 0.0, 0.0, 0.0);
}

// Interleaved gradient noise (Jimenez), moved on each frame: the ray's start jitter.
fn jitter(p: vec2<f32>) -> f32 {
    let q = p + 5.588238 * (cs.params.z % 64.0);
    return fract(52.9829189 * fract(dot(q, vec2<f32>(0.06711056, 0.00583715))));
}

// Where the ray o + t d (o in sphere space at radius |o| = cam2.x) enters and leaves the sphere of
// radius R + h; (1, -1) when it misses. The constant term comes from the altitude computed in double
// precision on the CPU, so it stays exact near the camera's own layer.
fn sphere_hits(h: f32, a: f32, b: f32, d: vec3<f32>) -> vec2<f32> {
    let big_r = cv.cam.w;
    if cv.cam2.x > 1.5 * big_r {
        // In orbit b*b and a*c are both as large as the distance squared. Subtracting
        // them in f32 can lose a whole 600 m layer on Venus. The perpendicular distance
        // to this line is common to ALL shells and remains planet sized even at 60 radii.
        let offset = cross(cv.cam.xyz, d);
        let radius = big_r + h;
        let delta = a * radius * radius - dot(offset, offset);
        if delta < 0.0 {
            return vec2<f32>(1.0, -1.0);
        }
        let half_chord = sqrt(delta);
        return (-b + vec2<f32>(-half_chord, half_chord)) / a;
    }
    let c = (cv.cam2.y - h) * (cv.cam2.x + big_r + h);
    let disc = b * b - a * c;
    if disc < 0.0 {
        return vec2<f32>(1.0, -1.0);
    }
    let q = -(b + select(-1.0, 1.0, b >= 0.0) * sqrt(disc));
    if abs(q) < 1e-20 {
        return vec2<f32>(1.0, -1.0);
    }
    let t1 = q / a;
    let t2 = c / q;
    return vec2<f32>(min(t1, t2), max(t1, t2));
}

fn remap(v: f32, lo: f32, hi: f32, nlo: f32, nhi: f32) -> f32 {
    return nlo + (v - lo) * (nhi - nlo) / max(hi - lo, 1e-6);
}

// The mip level of a volume of `n` texels repeating at `freq` (1/m) for a footprint of `fp` m.
fn lod_for(fp: f32, freq: f32, n: f32) -> f32 {
    return clamp(log2(max(fp * freq * n, 1e-6)), 0.0, log2(n));
}

// The weather at the sphere-space point x (the body frame): x the cover multiplier, y the cover
// offset, z convection, w precipitation.
fn weather_at(x: vec3<f32>) -> vec4<f32> {
    let w = textureSampleLevel(weather_tex, clamp_smp, x, 0.0);
    return vec4<f32>(w.r * 2.0, w.g * 2.0 - 1.0, w.b, w.a);
}

// Layer i's cover at the sphere-space point x (in the layer's frame, turned by its wind).
fn cover_at(i: i32, x: vec3<f32>, fp: f32) -> f32 {
    let cs2 = cv.layer_b[i].xy;
    let d = vec3<f32>(cs2.x * x.x - cs2.y * x.z, x.y, cs2.y * x.x + cs2.x * x.z);
    // Around the camera its detail patches (Earth: texels from 400 m to 1.6 km), the finest that holds
    // x first, each blending into the next towards its edge and as the footprint outgrows its texels,
    // the cover map last.
    var c = 0.0;
    var rest = 1.0;
    let dn = normalize(d);
    for (var k = 0; k < DETAIL_LEVELS; k++) {
        let n = i * DETAIL_LEVELS + k;
        let dp = cv.detail[n];
        if dp.w <= 0.0 {
            continue;
        }
        let kd = dot(dn, dp.xyz);
        if kd < 0.5 {
            continue;
        }
        let e1 = detail_e1(dp.xyz);
        let p = dn / kd - dp.xyz;
        let uv = vec2<f32>(dot(p, e1), dot(p, cross(dp.xyz, e1))) / dp.w;
        let texel_m = 2.0 * dp.w * cv.cam.w / DETAIL_SIZE;
        let w = smoothstep(1.0, 0.8, max(abs(uv.x), abs(uv.y))) * (1.0 - smoothstep(1.0, 2.0, fp / texel_m));
        if w > 0.0 {
            c += rest * w * textureSampleLevel(detail_cover, clamp_smp, uv * 0.5 + 0.5, n, 0.0).r;
            rest *= 1.0 - w;
            if rest <= 0.0 {
                return c;
            }
        }
    }
    let lod = clamp(log2(max(fp / cv.atm_flags.z, 1e-6)), 0.0, 11.0);
    return c + rest * textureSampleLevel(cover_tex, clamp_smp, d, lod)[i];
}

// Layer i's cover over the region round x (about 20 km on Earth: the cover map's mip 2) under the weather wx,
// which picks its cloud types: SE's maps fill each cumulus field's blobs with a cover near 1, which the
// local cover would take for an overcast.
fn regional_cover(i: i32, x: vec3<f32>, wx: vec4<f32>) -> f32 {
    // (A stratiform layer's clouds are all veils, whatever the cover.)
    if cv.layer_a[i].w <= 0.0 {
        return 0.0;
    }
    let cs2 = cv.layer_b[i].xy;
    let d = vec3<f32>(cs2.x * x.x - cs2.y * x.z, x.y, cs2.y * x.x + cs2.x * x.z);
    return weather_cover(textureSampleLevel(cover_tex, clamp_smp, d, 2.0)[i], wx.x, wx.y, cv.layer_a[i].z);
}

// The vertical profile of a layer at height fraction hf: cumuliform clouds round at the base and
// taper to the top, stratiform ones fill the layer with soft edges.
fn profile(hf: f32, cumulus: f32) -> f32 {
    let strat = smoothstep(0.0, 0.2, hf) * smoothstep(1.0, 0.7, hf);
    let cumu = smoothstep(0.0, 0.08, hf) * smoothstep(1.0, 0.35, hf);
    return mix(strat, cumu, cumulus);
}

// The cloud types (blackrack's, docs/ksp-clouds-notes.md section 1, and Guerrilla's Nubis): 0 fair-weather
// cumulus (separate heaps), 1 stratocumulus (heaps merged into a lumpy sheet with gaps), 2 an overcast deck
// (flat base, lumpy top), 3 towers (through the layer, with an anvil) and 4 veils (the stratiform share).
// The solid types (0-3) combine two broad, three-dimensional patterns. Each
// type has a depth above the layer's base, a mean density curve for distant
// light, and an erosion curve for the visible billows. Their tops blend to one
// surface so a small amount of convection cannot leave a second, taller cloud.
const TYPES: i32 = 5;

// Maximum vertical extent (m). Storms can grow well above the low clouds,
// but never break through the top of the layer.
fn type_depth(t: i32, deep: f32) -> f32 {
    switch t {
        case 0: { return min(1270.0, deep); }
        case 1: { return min(860.0, deep); }
        case 2: { return min(790.0, deep); }
        case 3: { return min(3400.0, deep); }
        default: { return deep; }
    }
}

// The share of the area type t's heaps cover under a cover of 1: fair-weather cumulus and towers keep gaps
// between them, a deck closes.
fn type_field(t: i32) -> f32 {
    switch t {
        case 0: { return 0.9; }
        case 1: { return 0.95; }
        case 3: { return 0.7; }
        default: { return 1.0; }
    }
}

// Height follows the width of the patch, even in rising air. Adding height
// independent of cover gave tiny isolated clouds the same height as large ones.
fn type_height(t: i32, f: f32, conv: f32) -> f32 {
    switch t {
        case 0: { return clamp(sqrt(f) * (0.52 + 0.24 * conv), 0.17, 1.0); }
        case 3: { return clamp(sqrt(f) * (0.62 + 0.64 * conv), 0.14, 1.0); }
        default: { return 1.0; }
    }
}

// The top of type t's cloud (a fraction of its height) over a point of a heap of strength s: with s even
// over a heap's area (1 - s grows with the square of the distance from its core), the root is a round
// dome with steep sides.
fn type_top(t: i32, s: f32) -> f32 {
    let q = max(s, 1e-6);
    switch t {
        case 0: { return sqrt(q); }
        case 1: { return 0.35 + 0.65 * pow(q, 0.6); }
        case 2: { return 0.7 + 0.3 * q; }
        default: { return sqrt(q); }
    }
}

// The towers' anvil: a sheet over the whole field near their top.
fn type_anvil(t: i32, hf: f32) -> f32 {
    if t != 3 {
        return 0.0;
    }
    return 0.6 * smoothstep(0.74, 0.82, hf) * (1.0 - smoothstep(0.9, 0.97, hf));
}

// Type t's mean density at the fraction hf of its height (`type_height`): the share of its heaps reaching
// above hf (the strength spread evenly over a heap: `type_top` inverted) over the flat base; a veil's soft
// profile.
fn type_density(t: i32, hf: f32) -> f32 {
    if hf <= 0.0 || hf >= 1.0 {
        return 0.0;
    }
    let base = smoothstep(0.0, 0.04, hf);
    switch t {
        case 0: { return base * (1.0 - hf * hf); }
        case 1: { return base * (1.0 - pow(max(hf - 0.35, 0.0) / 0.65, 1.0 / 0.6)); }
        case 2: { return base * (1.0 - max(hf - 0.7, 0.0) / 0.3); }
        case 3: { return base * max(1.0 - hf * hf, type_anvil(3, hf)); }
        default: { return smoothstep(0.0, 0.2, hf) * smoothstep(1.0, 0.7, hf); }
    }
}

fn type_erosion(t: i32, hf: f32) -> f32 {
    switch t {
        case 0: { return mix(0.35, 0.92, smoothstep(0.01, 0.19, hf)); }
        case 1: { return mix(0.21, 0.60, smoothstep(0.07, 0.52, hf)); }
        case 2: { return mix(0.06, 0.25, smoothstep(0.3, 1.0, hf)); }
        case 3: { return mix(0.26, 0.71, smoothstep(0.04, 0.40, hf)); }
        default: { return 0.15 * (1.0 - 0.5 * hf); }
    }
}

// Let strong updrafts form towers only in a broad cloud field. Weak
// convection alone used to turn fair weather cumulus into thin pillars.
fn type_weights(cumulus: f32, cover: f32, conv: f32) -> array<f32, 5> {
    let towers = cumulus * smoothstep(0.30, 0.93, conv) * smoothstep(0.12, 0.65, cover);
    let rest = cumulus - towers;
    let sc = smoothstep(0.45, 0.75, cover);
    let ov = smoothstep(0.8, 0.97, cover);
    return array<f32, 5>(rest * (1.0 - sc), rest * sc * (1.0 - ov), rest * ov, towers, 1.0 - cumulus);
}

// The types blended at a height above a layer's bottom.
struct Shape {
    // The mean density curve, the heaps' share of the area under a cover of 1, the erosion, the types'
    // mean depth (m), their heaps' mean height (m) and the height fraction in the depth.
    d: f32,
    f: f32,
    md: f32,
    e: f32,
    depth: f32,
    hf: f32,
};

// (The types' weights from the regional cover rc, their heaps' height from the local cover.)
fn layer_shape(a: vec4<f32>, rc: f32, cover: f32, conv: f32, h: f32) -> Shape {
    var s: Shape;
    s.d = 0.0;
    s.f = 0.0;
    s.md = 0.0;
    s.e = 0.0;
    s.depth = 0.0;
    var w = type_weights(a.w, rc, conv);
    let deep = a.y - a.x;
    for (var t = 0; t < TYPES; t++) {
        if w[t] <= 0.0 {
            continue;
        }
        let dt = type_depth(t, deep);
        let hf = (h - a.x) / dt;
        let hh = type_height(t, type_field(t) * cover, conv);
        s.d += w[t] * type_density(t, hf / hh);
        s.f += w[t] * type_field(t);
        s.md += w[t] * dt * hh;
        s.e += w[t] * type_erosion(t, clamp(hf, 0.0, 1.0));
        s.depth += w[t] * dt;
    }
    s.hf = clamp((h - a.x) / max(s.depth, 1.0), 0.0, 1.0);
    return s;
}

// The solid types' cloud (0..1) at height h over a point whose heap noise, spread evenly, is u, under a
// cover and convection conv, the heaps' strength moved by `lump` (a 3D noise: bulging sides and tops):
// inside below the types' top, a 350 m soft skin under its surface (the erosion's room: the billows), the
// base nearly flat. The types blend their tops and strengths by their weights w, so each point has one surface.
// (Blending their clouds instead, a 1 % share of towers stood faint 8 km ghosts over every heap.) The
// towers' anvil only where they are most of the mix.
fn heaps(a: vec4<f32>, w: array<f32, 5>, cover: f32, conv: f32, u: f32, h: f32, lump: f32) -> f32 {
    let deep = a.y - a.x;
    let z = h - a.x;
    var top = 0.0;
    var side = 0.0;
    var ws = 0.0;
    for (var t = 0; t < 4; t++) {
        if w[t] <= 0.0 {
            continue;
        }
        ws += w[t];
        let f = max(type_field(t) * cover, 1e-3);
        // Erosion removes a narrow band even near the base. Keep the projected footprint
        // stable when the lobes resolve and compensate for that lost edge.
        let s = clamp((u + f - 1.0) / f + 0.13 + lump * mix(0.5, 1.0, smoothstep(0.0, 350.0, z)), 0.0, 1.0);
        top += w[t] * type_top(t, s) * type_height(t, f, conv) * type_depth(t, deep) * smoothstep(0.0, 0.09, s);
        side += w[t] * s;
    }
    top /= max(ws, 1e-6);
    side /= max(ws, 1e-6);
    // The depth under the surface: below the top, and in from the side (the outer half of a heap's
    // strength). (Below the top alone, the erosion never reached the sides: smooth walls.)
    var m = clamp(min((top - z) / 350.0, 2.0 * side), 0.0, 1.0);
    if w[3] > 0.2 * ws {
        m = max(m, type_anvil(3, z / type_depth(3, deep)) * smoothstep(0.0, 0.05, side) * smoothstep(0.2, 0.5, w[3] / ws));
    }
    return m * smoothstep(0.0, 125.0, z - 70.0 * (1.0 - side) + 48.0 * lump);
}

// The highest the solid types' heaps reach (m above a layer's bottom) under the weights w, a cover and
// convection conv (`heaps`'s top at full strength; with an anvil, the towers' top).
fn heaps_ceiling(a: vec4<f32>, w: array<f32, 5>, cover: f32, conv: f32) -> f32 {
    let deep = a.y - a.x;
    var top = 0.0;
    var ws = 0.0;
    for (var t = 0; t < 4; t++) {
        if w[t] <= 0.0 {
            continue;
        }
        ws += w[t];
        top += w[t] * type_height(t, max(type_field(t) * cover, 1e-3), conv) * type_depth(t, deep);
    }
    return select(top / max(ws, 1e-6), type_depth(3, deep), w[3] > 0.2 * ws);
}

// The share of layer a's cloud (its types' density curves' integral, Simpson's rule) above height h, and
// the heaps' share of the area (`Shape::f`).
fn shape_above(a: vec4<f32>, rc: f32, cover: f32, conv: f32, h: f32) -> vec2<f32> {
    var w = type_weights(a.w, rc, conv);
    let deep = a.y - a.x;
    var above = 0.0;
    var total = 0.0;
    var f = 0.0;
    for (var t = 0; t < TYPES; t++) {
        if w[t] <= 0.0 {
            continue;
        }
        let dt = type_depth(t, deep) * type_height(t, type_field(t) * cover, conv);
        let hf = clamp((h - a.x) / dt, 0.0, 1.0);
        let m = 0.5 * (hf + 1.0);
        above += w[t] * dt * (1.0 - hf) * (type_density(t, hf) + 4.0 * type_density(t, m)) / 6.0;
        total += w[t] * dt;
        f += w[t] * type_field(t);
    }
    return vec2<f32>(above / max(0.6 * total, 1.0), f);
}

// Scale the two cloud patterns by 15/32 and 11/32 and turn the second.
// Columns of this matrix are perpendicular with length 11. Integer entries
// keep both patterns continuous when wind drift wraps at 32 tiles on any axis.
const HEAP_TURN: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(9.0, 2.0, -6.0), vec3<f32>(2.0, 9.0, 6.0), vec3<f32>(6.0, -6.0, 7.0)
);

// The shape volume's value at a texel (Perlin-Worley lifted by Worley fBm, about 0.64-0.97).
fn shape_value(s: vec4<f32>) -> f32 {
    let fbm = s.g * 0.625 + s.b * 0.25 + s.a * 0.125;
    return clamp(remap(s.r, fbm - 1.0, 1.0, 0.0, 1.0), 0.0, 1.0);
}

// The shape value spread evenly over 0..1 (its distribution, se_core cloud_noise.rs
// `print_shape_quantiles`: nearly normal about 0.833, deviation 0.041, the same to mip 3), so a share c of
// the area lies above 1 - c. (As it was, it lay within 0.77-0.89: any cover over a fifth filled the whole
// area.)
fn spread(v: f32) -> f32 {
    return 1.0 / (1.0 + exp(-41.5 * (v - 0.833)));
}

// A footprint grows roughly exponentially on approach. Keep the broad shapes until
// a texel spans most of a heap. The finer lobes and the erosion fade earlier, at
// their own scales. A short linear fade here once drew a moving wall of grey.
fn far_share(fp: f32, cumulus: f32) -> f32 {
    let size = max(fp * cv.params.y, 1e-6);
    let solid = smoothstep(-4.35, -1.18, log2(size));
    return mix(smoothstep(0.1, 0.5, size), solid, cumulus);
}

// A cloud field narrower than an orbital pixel is a mean column. Distribute its optical
// depth over a normalised profile instead of hoping a jittered kilometre step hits a low
// heap. Do this only from above the atmosphere, never down a horizon from inside a cloud.
fn column_share(fp: f32) -> f32 {
    return smoothstep(700.0, 4200.0, fp) * smoothstep(50000.0, 350000.0, cv.cam2.y - cv.atm_flags.w);
}

// Broken clouds leave gaps where an area average of the weather map alone
// would put a continuous grey film. The same area is represented by heaps nearby,
// by a mean column when unresolved, and by the original shell at planetary scale.
fn mean_column(a: vec4<f32>, cover: f32, h: f32) -> f32 {
    let layer = max(a.y - a.x, 1.0);
    let depth = select(layer, type_depth(3, layer), a.w >= 1.0);
    let filled = mix(0.49, 1.0, smoothstep(0.4, 0.94, cover));
    let distant = smoothstep(0.06, 0.90, cv.cam2.y / cv.cam.w);
    let area = cover * mix(1.0, filled, a.w * (1.0 - distant));
    let u = clamp((h - a.x) / depth, 0.0, 1.0);
    return -log(1.0 - 0.999 * area) * (6.0 * u * (1.0 - u)) / depth;
}

// Layer i's density at the sphere-space point x seen with a footprint of fp m. The cover is the
// flat shells' opacity, so the clouds keep it as their mean opacity seen from above. A cumuliform layer's
// clouds are solid heaps over a share of the area (`heaps`), dense inside with soft edges.
// A stratiform layer's are veils over the whole area,
// textured by the shape noise, their optical depth the cover's. Beyond the noise's resolution only the
// mean is left (the flat shells' look from afar). `erode` false leaves the detail noise out (the light
// march's farther samples).
fn layer_density(i: i32, x: vec3<f32>, h: f32, fp: f32, wx: vec4<f32>, erode: bool) -> f32 {
    let a = cv.layer_a[i];
    if h <= a.x || h >= a.y || a.z <= 0.0 {
        return 0.0;
    }
    // SE's cover, shaped by the weather (belts, storms, the day's convection).
    let cover = layer_cover_at(i, x, fp, wx);
    if cover <= 0.01 {
        return 0.0;
    }
    let orbit = column_share(fp);
    let column_mean = mean_column(a, cover, h) / cv.layer_b[i].z;
    if orbit >= 1.0 {
        return column_mean;
    }
    let rc = regional_cover(i, x, wx);
    let sh = layer_shape(a, rc, cover, wx.z, h);
    if sh.d <= 0.0 {
        return column_mean * orbit;
    }
    let solid = a.w;
    let column = 0.6 * max(sh.depth, 1.0) * cv.layer_b[i].z;
    // Averaged over the whole area (seen from afar): the cover's opacity over the heaps' share of it
    // (after the erosion, which takes about a sixth of it).
    let occupied = mix(0.52, 0.96, smoothstep(0.45, 0.92, rc));
    let avg = -log(1.0 - 0.995 * cover * sh.f * mix(1.0, occupied, a.w)) / (0.6 * max(sh.md, 1.0) * cv.layer_b[i].z) * sh.d;
    // Frequency in multiples of 1/32 keeps wind wrap continuous (weather_sim.rs, drift_phase).
    let freq = cv.params.y * (round(mix(32.0, 15.0, solid)) / 32.0);
    let far = far_share(fp, solid);
    var near = avg;
    if far < 1.0 {
        // Keep some vertical coherence without extruding the footprint up
        // the entire layer. The second pattern below varies freely with height.
        let xb = x - x * ((h - a.x) * (0.32 * solid) / (cv.cam.w + h));
        // A mip bigger than the heap's core averages its noise below the threshold
        // before the optical average can take over. Filter the edge independently.
        let shape_fp = mix(fp, min(fp, 260.0), solid);
        let n1 = shape_value(textureSampleLevel(shape_tex, repeat_smp, fract((xb - cv.noise_off.xyz) * freq), lod_for(shape_fp, freq, 128.0)));
        var ms = 0.0;
        var lump = 0.0;
        // (Left out of the march for a body whose clouds are all veils, `HEAPS` not set: compiled in,
        // its registers slowed every veil sample by about a third.)
        @if(HEAPS) {
        if solid > 0.0 {
            // The larger of two uniform samples, squared, is uniform again.
            let turned = HEAP_TURN * (x - cv.noise_off.xyz) * (cv.params.y / 32.0);
            let n1b = shape_value(textureSampleLevel(shape_tex, repeat_smp, fract(turned), lod_for(shape_fp, cv.params.y * (11.0 / 32.0), 128.0)));
            let ub = max(spread(n1), spread(n1b));
            // Fine lobes from the same 3D sample. Fade them before their
            // cells fall below the sample footprint.
            let freq2 = 2.75 * cv.params.y;
            let lw = 1.0 - far_share(fp * 2.75, 1.0);
            if lw > 0.0 {
                let n2 = textureSampleLevel(shape_tex, repeat_smp, fract((x - cv.noise_off.xyz) * freq2), lod_for(fp, freq2, 128.0));
                lump = lw * (0.71 * (spread(shape_value(n2)) - 0.5) + 0.87 * (n2.b - 0.47) + 0.50 * (n2.a - 0.47));
            }
            ms = heaps(a, type_weights(a.w, rc, wx.z), cover, wx.z, ub * ub, h, lump);
        }
        }
        // Veils: the noise times their curve.
        var mv = 0.0;
        if solid < 1.0 {
            mv = n1 * type_density(4, (h - a.x) / (a.y - a.x));
        }
        // The erosion only where its cells are larger than the footprint (else averaged out, faded so its
        // end makes no line): wispy at a solid cloud's base, billowy (the noise inverted) above it, its
        // tile 450 m for solid clouds (cells of 225, 112 and 56 m: cauliflower; at 900 m smooth lobes)
        // and 900 m for veils.
        let dfreq = cv.params.z * (round(mix(32.0, 64.0, solid)) / 32.0);
        let ew = 1.0 - smoothstep(0.1, 0.4, fp * dfreq);
        if erode && max(ms, mv) > 0.0 && ew > 0.0 {
            let e = textureSampleLevel(detail_tex, repeat_smp, fract((x - cv.detail_off.xyz) * dfreq), lod_for(fp, dfreq, 32.0));
            let veil = e.r * 0.625 + e.g * 0.25 + e.b * 0.125;
            let efbm = clamp(0.48 + 2.2 * (e.r * 0.58 + e.g * 0.26 + e.b * 0.16 - 0.46), 0.08, 0.92);
            ms = remap(ms, mix(0.5, mix(efbm, 1.0 - efbm, clamp(sh.hf * 10.0, 0.0, 1.0)), ew) * sh.e, 1.0, 0.0, 1.0);
            mv = remap(mv, mix(0.5, veil, ew) * sh.e, 1.0, 0.0, 1.0);
        } else if max(ms, mv) > 0.0 {
            // (Its mean where it is averaged out, else the clouds grew fatter there: a white band.)
            ms = remap(ms, 0.5 * sh.e, 1.0, 0.0, 1.0);
            mv = remap(mv, 0.5 * sh.e, 1.0, 0.0, 1.0);
        }
        // A near-overcast veil closes smoothly in its lower part (its last holes would be pinpricks).
        let close = smoothstep(0.75, 0.95, cover) * (1.0 - wx.z) * (1.0 - smoothstep(0.25, 0.6, sh.hf));
        // A soft transition at the rim, denser inside. Broaden that rim
        // where the ray steps would otherwise skip past it.
        let sharp = clamp(210.0 / (2.0 * fp), 1.75, 2.25);
        near = (solid * 28.0 * clamp(ms * sharp, 0.0, 1.0) / 0.9
            + (1.0 - solid) * -log(1.0 - min(cover, 0.995)) * mix(clamp(mv * 2.0, 0.0, 1.0), 1.0, close) / 0.8) / column;
    }
    var filtered = mix(near, avg, far);
    if solid > 0.0 && far > 0.0 && far < 1.0 {
        // A pixel averages the light through holes and through a cloud, not
        // the densities. Even 5% of a dense core in the old mix blocked most
        // of the light. Integrate over the representative thickness here, then
        // turn the filtered transmission back into extinction for the march.
        let depth = max(0.4 * sh.md * cv.layer_b[i].z, 1e-5);
        let through = mix(exp(-near * depth), exp(-avg * depth), far);
        let optical = -log(max(through, 1e-8)) / depth;
        filtered = mix(filtered, optical, solid);
    }
    return mix(filtered, column_mean, orbit);
}

struct Sample {
    // The densest layer's index and the summed density (0..) and extinction (1/m).
    layer: i32,
    sigma: f32,
    // The cloud's albedo there.
    albedo: vec3<f32>,
    // The weather there (`weather_at`, the weather's own cloud textured), for the light march.
    wx: vec4<f32>,
};

// A gas giant's decks at x (layers: 0 the main deck, 1 the haze, 2 the deep deck): the main deck in
// SE's band colours, its top following SE's cloud height (zones above belts) and billowing, opaque
// below; the haze a thin veil; the deep deck dark and opaque. For a giant the sample's `wx.x` holds
// the decks' optical depth straight up from x (the main deck's from its own top there).
fn giant_sample(x: vec3<f32>, h: f32, fp: f32) -> Sample {
    var s: Sample;
    s.layer = 0;
    s.sigma = 0.0;
    s.albedo = vec3<f32>(1.0);
    s.wx = vec4<f32>(0.0);
    let fade = cv.giant.y;
    let a0 = cv.layer_a[0];
    var main = 0.0;
    var above = 0.0;
    var depth = 0.0;
    if h < a0.y {
        let lod = clamp(log2(max(fp / cv.atm_flags.z, 1e-6)), 0.0, 11.0);
        let gc = textureSampleLevel(cover_tex, clamp_smp, x, lod);
        var top = a0.x + (a0.y - a0.x) * (0.45 + 0.55 * gc.a);
        let far = smoothstep(0.3, 1.5, fp * cv.params.y);
        if far < 1.0 && h > a0.x {
            let n = textureSampleLevel(shape_tex, repeat_smp, fract((x - cv.noise_off.xyz) * cv.params.y), lod_for(fp, cv.params.y, 128.0));
            let fbm = n.g * 0.625 + n.b * 0.25 + n.a * 0.125;
            top -= (a0.y - a0.x) * 0.12 * (1.0 - far) * (1.0 - fbm) * a0.w;
        }
        // (Above the deck's own top here, not its mean: a belt's tops lie below the mean, and were
        // shaded as if under 10 km of cloud, five times too dark and reddened.)
        above = cv.layer_b[0].z * max(top - 0.04 * (top - a0.x) - max(h, a0.x), 0.0);
        depth = max(top - h, 0.0);
        if h > a0.x {
            let hf = (h - a0.x) / max(top - a0.x, 1.0);
            main = cv.layer_b[0].z * smoothstep(1.0, 0.92, hf) * smoothstep(0.0, 0.05, hf);
            s.albedo = gc.rgb * gc.rgb;
            // SE's rings winter (planet.wesl, as the flat bands): the hemisphere the rings shade fades by
            // the tangent of the star's height over the ring plane.
            if cv.ring_frame.w > 0.0 {
                let ly = normalize((cv.sphere_from_world * vec4<f32>(cv.sun_dir.xyz, 0.0)).xyz * cv.ring_frame.xyz).y;
                let py = normalize(x * cv.ring_frame.xyz).y;
                let cos_phi = min(abs(ly), 0.9999);
                let lt = smoothstep(0.0, 0.6, abs(py)) * step(ly * py, 0.0);
                s.albedo *= 1.0 - lt * clamp(cos_phi / sqrt(1.0 - cos_phi * cos_phi) * cv.ring_frame.w, 0.0, 1.0);
            }
        }
    }
    let a1 = cv.layer_a[1];
    var haze = 0.0;
    if h < a1.y && h > a1.x {
        haze = cv.layer_b[1].z * a1.z * profile((h - a1.x) / (a1.y - a1.x), 0.0);
    }
    let a2 = cv.layer_a[2];
    var deep = 0.0;
    if h < a2.y && h > a2.x {
        deep = cv.layer_b[2].z * smoothstep(1.0, 0.85, (h - a2.x) / (a2.y - a2.x));
    }
    s.sigma = (main + haze + deep) * fade;
    if s.sigma > 0.0 {
        s.albedo = (s.albedo * main + cv.layer_c[1].rgb * haze + cv.layer_c[2].rgb * deep) * fade / s.sigma;
        s.layer = select(select(2, 1, haze > deep), 0, main >= max(haze, deep));
    }
    above += cv.layer_b[1].z * a1.z * max(a1.y - max(h, a1.x), 0.0) + cv.layer_b[2].z * max(a2.y - max(h, a2.x), 0.0);
    s.wx.x = above * fade;
    // (wx.y: how deep x lies below the main deck's top here, m, for the glow.)
    s.wx.y = depth;
    return s;
}

// A hot gas giant's own glow at a point `depth` m below its main deck's top, the star `mu` above the
// horizon (planet.wesl `thermal_emission`, SE's tg_gasgiant_glow: its flat bands glow all over at its
// temperature, heated by the star): at the tops as the bands, hotter deeper down (a tenth more for each
// scale height, up to 1.6 times). Without it a torrid giant's decks were a dark navy where its bands
// glow purple, and black inside.
fn deck_glow(depth: f32, mu: f32) -> vec3<f32> {
    if cv.glow.z <= 0.0 {
        return vec3<f32>(0.0);
    }
    let t = cv.glow.x * min(1.0 + 0.1 * depth / max(cv.giant.z, 1.0), 1.6);
    let tk = sqrt(sqrt(cv.glow.y * max(mu, 0.0) + t * t * t * t)) * 1000.0;
    // Below 450 K nothing visible glows.
    if tk < 450.0 {
        return vec3<f32>(0.0);
    }
    let ts = cv.glow.w;
    let c = vec3<f32>(23587.0, 26160.0, 30942.0);
    let ratio = exp(c * (1.0 / ts - 1.0 / tk)) * (1.0 - exp(-c / ts)) / (1.0 - exp(-c / tk));
    return dot(cv.sun_light.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)) * cv.glow.z * ratio;
}

// Throw: a collision's heat on a giant's deck at sphere-space point `x` (architecture-throw.md B9): the glow its tile's
// draw maps hold there (draw_maps.wesl `glow_of`, the ONE function that turns a temperature into light, with its
// knee; already 0 wherever the tile is as it started), in this pass's light as `deck_glow` scales the giant's own.
fn deck_tile_glow(x: vec3<f32>) -> vec3<f32> {
    if cv.surf.x < 0.5 {
        return vec3<f32>(0.0);
    }
    let sz = cv.surf.yz;
    let c = dent_coord(cv.surf_turn[0].xyz, cv.surf_turn[1].xyz, cv.surf_turn[2].xyz, sz, normalize(x));
    let i = vec2<i32>(floor(c));
    let k = dent_bilinear(c);
    let g = dent_state(surf_state, sz, i.x, i.y).yzw * k.x + dent_state(surf_state, sz, i.x + 1, i.y).yzw * k.y + dent_state(surf_state, sz, i.x, i.y + 1).yzw * k.z + dent_state(surf_state, sz, i.x + 1, i.y + 1).yzw * k.w;
    return g * (dot(cv.sun_light.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)) * cv.surf.w);
}

// The weather's own cloud (storms, anvils, fronts: the weather cube's coarse cells) shaped by its
// pattern (`weather_pattern`, read at the footprint; cloud_cover.wesl `weather_shaped`): cloud masses
// with ragged edges and clear gaps at every scale, from orbit too. (The shape noise's Worley cells once
// made a honeycomb veil from orbit, and the coarse cells alone soft round blobs.)
fn weather_textured(x: vec3<f32>, fp: f32) -> vec4<f32> {
    var wx = weather_at(x);
    if wx.y > 0.0 {
        let m = textureSampleLevel(pattern_tex, clamp_smp, x, clamp(log2(max(fp / cv.atm_flags.z, 1e-6)), 0.0, 11.0)).r;
        wx.y = weather_shaped(wx.y, m);
    }
    return wx;
}

// DiffMapAlpha None stores colour, not cloud holes. The spare three channels contain
// square-root linear RGB, in exactly the rotating frame used by the flat tiles.
fn cloud_albedo(i: i32, x: vec3<f32>, fp: f32) -> vec3<f32> {
    let tint = cv.layer_c[i].rgb;
    if cv.layer_look[i].x < 1.5 {
        return tint;
    }
    let turn = cv.layer_b[i].xy;
    let d = vec3<f32>(turn.x * x.x - turn.y * x.z, x.y, turn.y * x.x + turn.x * x.z);
    let lod = clamp(log2(max(fp / cv.atm_flags.z, 1e-6)), 0.0, 11.0);
    let rgb = textureSampleLevel(cover_tex, clamp_smp, d, lod).gba;
    return tint * rgb * rgb;
}

fn layer_cover_at(i: i32, x: vec3<f32>, fp: f32, wx: vec4<f32>) -> f32 {
    if cv.layer_look[i].x > 0.5 {
        return cv.layer_a[i].z;
    }
    return weather_cover(cover_at(i, x, fp), wx.x, wx.y, cv.layer_a[i].z);
}

// The clouds at x under the weather wx (`weather_textured` there or nearby).
fn sample_with(x: vec3<f32>, fp: f32, wx: vec4<f32>, erode: bool) -> Sample {
    var s: Sample;
    s.layer = 0;
    s.sigma = 0.0;
    s.wx = wx;
    let h = length(x) - cv.cam.w;
    if cv.giant.x > 0.5 {
        return giant_sample(x, h, fp);
    }
    var best = 0.0;
    for (var i = 0; i < LAYERS; i++) {
        let d = layer_density(i, x, h, fp, wx, erode);
        let sg = d * cv.layer_b[i].z;
        s.sigma += sg;
        if sg > best {
            best = sg;
            s.layer = i;
        }
    }
    if s.sigma > 0.0 && cv.holes[0].w > 0.0 {
        s.sigma *= still_there(x);
    }
    s.albedo = cloud_albedo(s.layer, x, fp);
    return s;
}

// What a fast flight left of the cloud at x: nothing inside its holes, their edges frayed.
fn still_there(x: vec3<f32>) -> f32 {
    var k = 1.0;
    let fray = 0.10 * sin(x.x * 0.043) * sin(x.y * 0.051 + 1.0) * sin(x.z * 0.047 + 2.0);
    for (var i = 0; i < 8; i++) {
        let a = cv.holes[2 * i];
        if a.w <= 0.0 {
            break;
        }
        let b = cv.holes[2 * i + 1];
        let ab = b.xyz - a.xyz;
        let t = clamp(dot(x - a.xyz, ab) / max(dot(ab, ab), 1.0), 0.0, 1.0);
        let d = length(x - a.xyz - ab * t) / a.w + fray;
        k *= 1.0 - b.w * (1.0 - smoothstep(0.62, 1.0, d));
    }
    return k;
}

fn sample_at(x: vec3<f32>, fp: f32) -> Sample {
    if cv.giant.x > 0.5 {
        return giant_sample(x, length(x) - cv.cam.w, fp);
    }
    return sample_with(x, fp, weather_textured(x, fp), true);
}

// Whether any layer could hold cloud at x: its cover there (averaged over the footprint fp) under the
// weather, the weather's own cloud solid and its clearing at half, without the noise. The march's long
// steps through clear air test it.
fn maybe_cloud(x: vec3<f32>, fp: f32) -> bool {
    if cv.giant.x > 0.5 {
        return true;
    }
    let h = length(x) - cv.cam.w;
    var wx = vec4<f32>(0.0);
    var read = false;
    for (var i = 0; i < LAYERS; i++) {
        let a = cv.layer_a[i];
        if h <= a.x || h >= a.y || a.z <= 0.0 {
            continue;
        }
        if !read {
            wx = weather_at(x);
            wx.y = select(0.5 * wx.y, 1.0, wx.y > 0.002);
            read = true;
        }
        let c = layer_cover_at(i, x, fp, wx);
        if c <= 0.01 {
            continue;
        }
        // A cumuliform layer's heaps reach no higher than their types' tops (`type_height`): above
        // them the air is clear. (Marched finely up to the layer's top, 9 km on Earth over heaps a
        // kilometre tall, a cumulus field cost twice as much.)
        @if(HEAPS) {
        if a.w > 0.99 && column_share(fp) <= 0.0 && h - a.x > heaps_ceiling(a, type_weights(a.w, regional_cover(i, x, wx), wx.z), c, wx.z) + 150.0 {
            continue;
        }
        }
        return true;
    }
    return false;
}

// The optical depth from x towards the star through the clouds' mean above it, without a march: each
// layer's cover there as the area's mean cloud (as `layer_density`'s `avg`; a low star's ray crosses
// the gaps between clouds too), over the part of its profile above x, along the star's slant. Beyond
// the light march, and alone far away, where its self-shadows are smaller than a pixel.
fn light_column(x: vec3<f32>, fp: f32, mu: f32, wx: vec4<f32>) -> f32 {
    let h = length(x) - cv.cam.w;
    let slant = 1.0 / max(mu, 0.08);
    var od = 0.0;
    for (var i = 0; i < LAYERS; i++) {
        let a = cv.layer_a[i];
        if h >= a.y || a.z <= 0.0 {
            continue;
        }
        let cover = layer_cover_at(i, x, fp, wx);
        if cover <= 0.01 {
            continue;
        }
        let sa = shape_above(a, regional_cover(i, x, wx), cover, wx.z, h);
        od += -log(1.0 - 0.995 * cover * sa.y) * sa.x;
    }
    return od * slant;
}

// The light volume's distance along the ground (a fraction of its half-width) at a texel coordinate
// u (-1..1): texels a quarter as long at its centre as at its edge (`light_unwarp` the inverse).
fn light_warp(u: f32) -> f32 {
    return sign(u) * (0.25 * abs(u) + 0.75 * u * u);
}

fn light_unwarp(a: f32) -> f32 {
    return sign(a) * (sqrt(0.0625 + 3.0 * abs(a)) - 0.25) / 1.5;
}

// The sphere-space point of the light volume f at texture coordinates q (0..1).
fn light_point(f: LightFrame, q: vec3<f32>) -> vec3<f32> {
    let a = light_warp(q.x * 2.0 - 1.0) * f.c.w;
    let b = light_warp(q.y * 2.0 - 1.0) * f.c.w;
    let dir = normalize(f.c.xyz * f.h.w + f.e1.xyz * a + f.e2.xyz * b);
    return dir * (f.h.w + f.h.x + (f.h.y - f.h.x) * q.z * q.z);
}

// The light volume at x: R the star's optical depth on from x to the clouds' top, G the cloud's above
// x, B how much of it to take (1 inside it, fading to 0 at its edges, 0 where it holds none).
fn light_at(x: vec3<f32>) -> vec3<f32> {
    if lv.h.z < 0.5 {
        return vec3<f32>(0.0);
    }
    let r = length(x);
    let dir = x / r;
    let k = dot(dir, lv.c.xyz);
    if k < 0.9 {
        return vec3<f32>(0.0);
    }
    let g = (dir / k - lv.c.xyz) * (lv.h.w / lv.c.w);
    let q = vec2<f32>(light_unwarp(dot(g, lv.e1.xyz)), light_unwarp(dot(g, lv.e2.xyz)));
    let w = 1.0 - smoothstep(0.85, 0.97, max(abs(q.x), abs(q.y)));
    if w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let z = sqrt(clamp((r - lv.h.w - lv.h.x) / max(lv.h.y - lv.h.x, 1.0), 0.0, 1.0));
    let s = textureSampleLevel(light_tex, clamp_smp, vec3<f32>(q * 0.5 + 0.5, z), 0.0).rg;
    return vec3<f32>(s, w);
}

// A texel of the light volume being built: the star's optical depth from its point to the clouds' top
// along the star's ray over the round body (24 steps, their length growing with the square of their
// number; past 60 km the cloud above's mean, `light_column`), and the cloud's straight up (10 steps),
// the noise blurred to the texel (the detail noise left out).
@fragment
fn light_gen(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let f = lgen.frame;
    let q = vec3<f32>(in.position.xy / lgen.slice.y, (lgen.slice.x + 0.5) / lgen.slice.z);
    let x = light_point(f, q);
    let r = length(x);
    let up = x / r;
    let h = r - f.h.w;
    let l = f.sun.xyz;
    let mu = dot(up, l);
    let u = max(abs(q.x * 2.0 - 1.0), abs(q.y * 2.0 - 1.0));
    let texel = f.c.w * (0.25 + 1.5 * u) * 2.0 / lgen.slice.y;
    let dh = max(f.h.y - h, 0.0);
    let total = climb_dist(r, max(mu, 0.0), dh);
    let span = min(total, 60000.0);
    var od = 0.0;
    for (var k = 0; k < 24; k++) {
        let s0 = span * f32(k * k) / 576.0;
        let s1 = span * f32((k + 1) * (k + 1)) / 576.0;
        let xs = x + l * (0.5 * (s0 + s1));
        let fp = max(s1 - s0, texel);
        od += sample_with(xs, fp, weather_textured(xs, fp), false).sigma * (s1 - s0);
    }
    if total > span {
        let xe = x + l * span;
        od += light_column(xe, max(texel, 3000.0), max(dot(normalize(xe), l), 0.0), weather_textured(xe, 3000.0));
    }
    var col = 0.0;
    for (var k = 0; k < 10; k++) {
        let s0 = dh * f32(k * k) / 100.0;
        let s1 = dh * f32((k + 1) * (k + 1)) / 100.0;
        let xs = x + up * (0.5 * (s0 + s1));
        let fp = max(s1 - s0, texel);
        col += sample_with(xs, fp, weather_textured(xs, fp), false).sigma * (s1 - s0);
    }
    return vec4<f32>(od, col, 0.0, 1.0);
}

// Pointwise illumination of the volume. The surface, the cloud deck and
// the far end of the ray can be on different sides of one shadow.
fn star_visibility(x: vec3<f32>, l: vec3<f32>) -> f32 {
    if cv.eclipse.info.y < 0.5 { return 1.0; }
    let point = x * cv.ring_frame.xyz / cv.cam.w;
    return eclipse_light(cv.eclipse, point, normalize(l * cv.ring_frame.xyz)).x;
}

// The light the body's rings let through to x (sphere space) from the direction l (sphere space), as
// planet.wesl `ring_shadow` gives the ground (SE's ring shadow: the density along the ray's crossing of
// the ring plane, thicker for a low light). Saturn's flat bands carry the rings' shadow; without it its
// decks were evenly lit.
fn ring_shadow(x: vec3<f32>, l: vec3<f32>) -> f32 {
    if cv.ring.w < 0.25 {
        return 1.0;
    }
    // (In the body frame: in sphere space a flattened giant's ring plane and light were distorted.)
    let p = x * cv.ring_frame.xyz / cv.cam.w;
    let lb = normalize(l * cv.ring_frame.xyz);
    let ly = lb.y;
    let along = min(p.y / select(ly, 1e-12, abs(ly) < 1e-12), 0.0);
    let proj = p - lb * along;
    let u = (length(proj.xz) - cv.ring.x) / (cv.ring.y - cv.ring.x);
    if u <= 0.0 || u >= 1.0 {
        return 1.0;
    }
    var a = 0.6;
    if cv.ring.w > 0.75 {
        a = textureSampleLevel(ring_tex, clamp_smp, vec2<f32>(u, 0.75), 0.0).a;
    }
    let density = clamp(cv.ring.z * a, 0.0, 1.0);
    let cos_phi = abs(ly);
    return 1.0 - (1.0 - pow(1.0 - density, 1.0 / max(cos_phi, 0.333))) * smoothstep(0.001, 0.003, cos_phi);
}

fn hg(cos_t: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * cos_t, 1e-4), 1.5));
}

// ---------------------------------------------------------------------------------------------
// The weather in the air.

const FLASH_COLOR: vec3<f32> = vec3<f32>(0.75, 0.82, 1.0);
// The ground's albedo under the clouds, for the light it sends up to their bases: a mean land's.
const GROUND_ALBEDO: vec3<f32> = vec3<f32>(0.10, 0.11, 0.08);
const DUST_ALBEDO: vec3<f32> = vec3<f32>(0.68, 0.5, 0.34);

// A bright local pool inside the storm and a much fainter halo in its anvil.
// Keep the broad scatter for distant storm tops and for the deep decks of giants.
fn channel_distance_sq(x: vec3<f32>, start: vec3<f32>, end: vec3<f32>) -> f32 {
    let line = end - start;
    let delta = x - start;
    let t = clamp(dot(delta, line) / max(1.0, dot(line, line)), 0.0, 1.0);
    let gap = delta - t * line;
    return dot(gap, gap);
}

fn lightning_at(x: vec3<f32>) -> vec3<f32> {
    if cv.fx.y < 0.5 {
        return vec3<f32>(0.0);
    }
    var e = 0.0;
    for (var k = 0; k < 8; k++) {
        let f = flashes[k].source;
        if f.w > 0.0 {
            let r = length(x - f.xyz);
            let halo = mix(0.034, 0.20, smoothstep(15000.0, 140000.0, cv.cam2.y));
            var storm = 0.68 * exp(-r / 1550.0) + halo * exp(-r / 16000.0);
            // Illuminate the cloud where the channel actually breaks through it.
            // The source alone is often buried kilometres inside opaque cloud.
            if r < 22000.0 && cv.giant.x < 0.5 {
                let bend = flashes[k].bend.xyz;
                let a = channel_distance_sq(x, f.xyz, bend);
                let b = channel_distance_sq(x, bend, flashes[k].tip.xyz);
                storm += 0.72 * exp(-sqrt(min(a, b)) / 640.0) * smoothstep(0.008, 0.030, flashes[k].event.y);
            }
            e += f.w * select(storm, exp(-r / 6000.0) + 2.0 * exp(-r / 50000.0), cv.giant.x > 0.5);
        }
    }
    return FLASH_COLOR * (e * cv.fx2.z);
}

// Mean air temperature with seasonal contrast and a gravity-dependent lapse rate.
fn air_temp(x: vec3<f32>, l_s: vec3<f32>) -> f32 {
    let r = length(x);
    let b = asin(clamp(x.y / r, -1.0, 1.0)) - 0.5 * asin(clamp(l_s.y, -1.0, 1.0));
    let c = cos(b);
    let change = 40.0 * (c * c - 0.65) - 15.0 * max(abs(sin(b)) - 0.7, 0.0) / 0.3;
    return cv.fx2.y + cv.rain_air.x * change - cv.rain_air.y * (r - cv.cam.w);
}

// The lowest cloud layer (the one rain falls from), -1 if none.
fn rain_layer() -> i32 {
    var best = -1;
    var h = 1e30;
    for (var i = 0; i < LAYERS; i++) {
        let a = cv.layer_a[i];
        if a.z > 0.0 && a.x < h {
            h = a.x;
            best = i;
        }
    }
    return best;
}

// The star's light at radius r (sphere space) with the star at height mu (cosine), as a part: gone
// below the horizon of that height, fading in over about 3 degrees above it. The atmosphere's own
// edge is a sun disc wide (about 30 km), which from orbit drew the clouds' shadow line as a hard
// line, and their tops stayed bright orange right up to it.
fn twilight(r: f32, mu: f32) -> f32 {
    let rr = clamp(cv.cam.w / r, 0.0, 1.0);
    let mu_h = -sqrt(1.0 - rr * rr);
    return smoothstep(mu_h, mu_h + 0.06, mu);
}

struct AirLight {
    sun: vec3<f32>,
    sky: vec3<f32>,
    // The star's height there (cosine).
    mu: f32,
};

// The light on the air at x (sphere space) under a cloud cover `shade` (0..1): the star's beam
// through the atmosphere, dimmed under the cover, and the sky's (as a white surface's radiance).
fn air_light(x: vec3<f32>, l_s: vec3<f32>, shade: f32) -> AirLight {
    let r = length(x);
    let mu = dot(x / r, l_s);
    let visibility = star_visibility(x, l_s);
    var e_sun = cv.sun_light.rgb * cv.sun_dir.w * twilight(r, mu) * visibility;
    var sky = vec3<f32>(0.0);
    if cv.atm_flags.x > 0.5 {
        let rk = r * cv.atm.radii.x / cv.cam.w;
        e_sun *= atm_transmittance_sun(cv.atm, transmittance_tex, clamp_smp, rk, mu);
        sky = atm_irradiance(cv.atm, irradiance_tex, clamp_smp, rk, mu) * cv.atm.look.w;
    } else {
        let rr = clamp(cv.cam.w / r, 0.0, 1.0);
        e_sun *= clamp((mu + sqrt(1.0 - rr * rr)) * 200.0, 0.0, 1.0);
    }
    var out: AirLight;
    out.sun = e_sun * (1.0 - 0.85 * shade);
    out.sky = cv.sun_light.rgb * cv.sun_dir.w * visibility * ATM_AMBIENT_SCALE * sky * (1.0 - 0.5 * shade) / PI;
    out.mu = mu;
    return out;
}

// The light the air's drops, fog or dust send towards the eye per unit of extinction (times their
// albedo): the beam once scattered (phase g, part of it evenly), the light scattered many times in a
// thick layer (as a white surface lit by the star), and the sky's.
fn air_scatter(al: AirLight, cos_t: f32, g: f32) -> vec3<f32> {
    return al.sun * (mix(hg(cos_t, g), 0.25 / PI, 0.4) + 0.5 * max(al.mu, 0.0) / PI) + al.sky;
}

// Rain or snow at x (h its height) under layer li: falling from its base where the weather rains
// and the cloud is thick enough, in shafts slanted by the wind. x: extinction (1/m), y: 1 for snow,
// z: the cover overhead.
fn precip_at(x: vec3<f32>, h: f32, li: i32, l_s: vec3<f32>) -> vec3<f32> {
    let base = cv.layer_a[li].x;
    if h >= base || cv.condensate.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let temperature = air_temp(x, l_s);
    // A hot lower atmosphere evaporates the falling drops (virga). In particular
    // the high deck on Venus cannot send terrestrial rain down to its surface.
    let pressure_scale = 1.0 / (1.0 + min(0.5, cv.rain_air.w * max(h, 0.0)));
    let interval = cv.condensate.yz * pressure_scale;
    let survival = cv.condensate.w * (1.0 - smoothstep(interval.x, interval.y, temperature));
    if survival <= 0.0 {
        return vec3<f32>(0.0);
    }
    let snow = temperature < cv.condensate.x;
    let fall = select(7.0, 1.5, snow) * cv.rain_air.z;
    // Where it left the cloud base, drifting with the wind on the way down.
    let xb = normalize(x - cv.wind.xyz * ((base - h) / fall)) * (cv.cam.w + base);
    let wb = weather_textured(xb, 2000.0);
    if wb.w < 0.02 {
        return vec3<f32>(0.0);
    }
    let cover = layer_cover_at(li, xb, 2000.0, wb);
    let n = textureSampleLevel(shape_tex, repeat_smp, fract((xb - cv.noise_off.xyz) * (cv.params.y * (19.0 / 32.0))), 2.0).g;
    // A deck's steady rain falls everywhere under it, showers in shafts.
    let shaft = mix(1.0, smoothstep(0.3, 0.65, n), clamp(wb.z * 1.5, 0.0, 1.0)) * smoothstep(0.45, 0.85, cover);
    let sigma = wb.w * smoothstep(0.02, 0.06, wb.w) * survival * 2.5e-3 * shaft * (1.0 - smoothstep(base - 300.0, base, h)) * select(1.0, 1.6, snow);
    return vec3<f32>(sigma, select(0.0, 1.0, snow), cover);
}

// Clip each medium independently to the visible part of this pass. Sharing the dust
// layer's 8 km interval left rain only one sample, or none at all. Never take a
// second copy of the near air when the far pass begins.
fn below(h: f32, a: f32, b: f32, d: vec3<f32>, bounds: vec2<f32>, cap: f32) -> vec2<f32> {
    let s = sphere_hits(h, a, b, d);
    let start = max(s.x, 0.0);
    return vec2<f32>(max(start, bounds.x), min(min(s.y, bounds.y), start + cap));
}

struct Media {
    light: vec3<f32>,
    trans: f32,
    dist: f32,
};

// Integrate an exponential vertical profile over a line segment. Constant-density
// air below the datum still has a finite integral. Subtracting two clamped heights
// and dividing by the raw height difference used to cut holes through fog banks.
fn scale_height(h0: f32, h1: f32, height: f32) -> f32 {
    let lo = min(h0, h1);
    let hi = max(h0, h1);
    if hi <= 0.0 {
        return 1.0;
    }
    if hi - lo < 0.01 * height {
        return exp(-max(0.0, (lo + hi) * 0.5) / height);
    }
    return (max(-lo, 0.0) + height * (exp(-max(lo, 0.0) / height) - exp(-hi / height))) / (hi - lo);
}

// Sum optical depths over the real path to the scene. Fog and dust are smooth
// fields in the weather cube. Integrating their vertical falloff removes the
// horizon bands that jittered point samples left, particularly near the ground.
fn media(o: vec3<f32>, d: vec3<f32>, a: f32, b: f32, bounds: vec2<f32>, surface_t: f32, cos_t: f32, l_s: vec3<f32>) -> Media {
    var m = Media(vec3<f32>(0.0), 1.0, 0.0);
    if bounds.y <= bounds.x || cv.giant.x > 0.5 {
        return m;
    }
    let datum = cv.surface_phase.w;
    var weight = 0.0;
    var moment = 0.0;
    var source = vec3<f32>(0.0);
    let li = rain_layer();
    if cv.fx.x > 0.5 && li >= 0 {
        let seg = below(cv.layer_a[li].x, a, b, d, bounds, 52000.0);
        if seg.y > seg.x {
            let dt = (seg.y - seg.x) / 8.0;
            for (var i = 0; i < 8; i++) {
                let t = seg.x + (f32(i) + 0.5) * dt;
                let x = o + d * t;
                let pr = precip_at(x, length(x) - cv.cam.w, li, l_s);
                if pr.x <= 1e-8 {
                    continue;
                }
                let snow = pr.y > 0.5;
                let tau = pr.x * dt * select(0.52, 0.65, snow);
                let al = air_light(x, l_s, pr.z);
                source += tau * select(0.74, 0.95, snow) * air_scatter(al, cos_t, select(0.48, 0.32, snow));
                weight += tau;
                moment += tau * t;
            }
        }
    }
    // The wide dust column and the shallow, cool fog layer. Sample the middle of
    // each segment and use the same lighting on either side of the layer boundary.
    for (var j = 0; j < 2; j++) {
        let fog = j == 1;
        if select(cv.fx.w, cv.fx.z, fog) < 0.5 {
            continue;
        }
        let height = select(2100.0, 115.0, fog);
        // The relief midpoint can sit kilometres above a valley. Filling that
        // whole column at sea-level fog density made individual weather cells
        // visible as opaque blue blocks from orbit. Follow the visible ground
        // down into basins, stopping at the tangent on a ray across the limb.
        // Use the unsplit ray so the two passes agree on the same vertical profile.
        var base = datum;
        if fog && datum > 0.0 {
            let closest = clamp(-b / a, 0.0, surface_t);
            base = min(datum, length(o + d * closest) - cv.cam.w);
        }
        let seg = below(base + height * 6.0, a, b, d, bounds, select(70000.0, 38000.0, fog));
        if seg.y <= seg.x {
            continue;
        }
        let dt = (seg.y - seg.x) / 5.0;
        var h0 = length(o + d * seg.x) - cv.cam.w - base;
        var tau = 0.0;
        var centre = 0.0;
        for (var i = 0; i < 5; i++) {
            let t = seg.x + (f32(i) + 0.5) * dt;
            let x = o + d * t;
            let h1 = length(o + d * (t + dt * 0.5)) - cv.cam.w - base;
            let wx = textureSampleLevel(fx_tex, clamp_smp, x, 0.0);
            let strength = select(wx.g, wx.r, fog);
            // Suppress the faint tail of a weather cell, not the entire horizon.
            let bank = smoothstep(0.008, select(0.115, 0.063, fog), strength);
            var density = strength * bank * select(0.00070, 0.0034, fog);
            // A weather cell can be 80 km wide. Break a uniform sheet of fog into
            // slowly drifting banks. Integrate only detail wider than the sample
            // spacing, fading to its mean for long rays and orbital views.
            if fog && density > 1e-7 {
                let fp = max(0.48 * dt, t * 0.001);
                let freq = cv.params.y;
                let local = 1.0 - smoothstep(250.0, 1300.0, fp);
                var billow = 0.5;
                if local > 0.0 {
                    let tex = textureSampleLevel(shape_tex, repeat_smp, fract((x - cv.noise_off.xyz) * freq), max(1.5, lod_for(fp, freq, 128.0)));
                    billow = mix(billow, spread(shape_value(tex)), local);
                }
                density *= mix(0.30, 1.20, billow);
            }
            let step_od = density * dt * scale_height(h0, h1, height);
            tau += step_od;
            centre += step_od * t;
            h0 = h1;
        }
        if tau > 1e-5 {
            let x = o + d * (centre / tau);
            let al = air_light(x, l_s, 0.0);
            let tint = select(DUST_ALBEDO, vec3<f32>(0.80, 0.88, 0.98), fog);
            source += tau * tint * air_scatter(al, cos_t, select(0.50, 0.36, fog));
            weight += tau;
            moment += centre;
        }
    }
    if weight <= 1e-5 {
        return m;
    }
    m.dist = moment / weight;
    m.trans = exp(-min(weight, 40.0));
    var radiance = source / weight + lightning_at(o + d * m.dist) * 0.065;
    // SpaceEngine's aerial perspective is already in the scene behind us. Restore
    // only the light between the observer and the part the weather obscures.
    if cv.atm_flags.x > 0.5 && m.dist > 40.0 {
        let to_km = cv.atm.radii.x / cv.cam.w;
        let air = atm_path(cv.atm, inscatter_tex, transmittance_tex, clamp_smp,
            o * to_km, normalize(d), l_s, length(d) * m.dist * to_km);
        radiance = radiance * air.transmittance + cv.sun_light.rgb * cv.sun_dir.w * cv.atm_flags.y * star_visibility(o + d * m.dist, l_s) * air.inscatter;
    }
    m.light = (1.0 - m.trans) * radiance;
    return m;
}

// The further lights' light scattered at x (sphere space, at radius r, `up` there) seen along the
// sphere-space ray direction d: SE's other stars and the planets' and moons' shine, which the ground
// takes too (what lights the night side; without them its clouds were black over a moonlit ground).
// No march of their own: the cloud above (the light volume's column vx.y, else the area's mean,
// `light_column`) along each light's slant dims the direct beam, a first bounce and the diffuse light
// as the star's (`trace`); the sky they light as the star's sky light. Left out where the star's light
// e_sun is over 50 times theirs (they would add under 2 %).
fn night_light(x: vec3<f32>, r: f32, up: vec3<f32>, d: vec3<f32>, fp: f32, vx: vec3<f32>, open: f32, dense: f32, e_sun: vec3<f32>, smp: Sample) -> vec3<f32> {
    if cv.extra_dir[0].w < 0.5 {
        return vec3<f32>(0.0);
    }
    var total = 0.0;
    for (var k = 0; k < 3; k++) {
        total += max(cv.extra_light[k].r, max(cv.extra_light[k].g, cv.extra_light[k].b)) * cv.extra_dir[k].w;
    }
    let share = 1.0 - smoothstep(10.0, 50.0, max(e_sun.r, max(e_sun.g, e_sun.b)) / max(total, 1e-12));
    if share <= 0.0 {
        return vec3<f32>(0.0);
    }
    var col = 0.0;
    if cv.giant.x > 0.5 {
        col = smp.wx.x;
    } else if vx.z < 1.0 {
        col = light_column(x, fp, 1.0, smp.wx);
    }
    col = mix(col, vx.y, vx.z);
    let v = normalize(d);
    let rk = r * cv.atm.radii.x / cv.cam.w;
    var e = vec3<f32>(0.0);
    for (var k = 0; k < 3; k++) {
        if cv.extra_dir[k].w < 0.5 {
            break;
        }
        let l = normalize((cv.sphere_from_world * vec4<f32>(cv.extra_dir[k].xyz, 0.0)).xyz);
        let mu = dot(up, l);
        let tw = twilight(r, mu);
        var e_l = cv.extra_light[k].rgb * tw;
        var sky = vec3<f32>(0.0);
        if cv.atm_flags.x > 0.5 {
            e_l *= atm_transmittance_sun(cv.atm, transmittance_tex, clamp_smp, rk, mu);
            sky = atm_irradiance(cv.atm, irradiance_tex, clamp_smp, rk, mu) * cv.atm.look.w;
        }
        // (The ray's direction and the light's in sphere space: their angle is the same to within
        // the body's flattening.)
        let cos_t = dot(v, l);
        let od = col / max(mu, 0.08);
        let direct = mix(hg(cos_t, 0.8), hg(cos_t, -0.25), 0.35) * exp(-od);
        let bounce = 0.5 * mix(hg(cos_t, 0.4), hg(cos_t, -0.125), 0.35) * exp(-0.5 * od);
        let flux = clamp(mu * 1.2 + 0.15 * tw, 0.0, 1.0);
        e += e_l * (direct + dense * (bounce + 0.5 * flux / (PI * (1.0 + 0.11 * od))))
            + cv.extra_light[k].rgb * ATM_AMBIENT_SCALE * (max(mu, 0.0) * cv.layer_c[smp.layer].w + sky) * open / PI * 2.0;
    }
    return e * share;
}

// The number of steps of q t (t the distance from the camera), within lo..hi, over the distances s.x
// to s.y (none when s.y <= s.x).
fn steps_over(s: vec2<f32>, q: f32, lo: f32, hi: f32) -> f32 {
    if s.y <= s.x {
        return 0.0;
    }
    let c1 = lo / q;
    let c2 = max(hi / q, c1);
    var n = max(min(s.y, c1) - s.x, 0.0) / lo;
    let la = max(s.x, c1);
    let lb = min(s.y, c2);
    if lb > la {
        n += log(lb / la) / q;
    }
    return n + max(s.y - max(s.x, c2), 0.0) / hi;
}

// The far trace's steps: q t (within lo..hi), q such that `steps` of them cover the ray's pieces
// inside the cloud bands (`ray_piece`; bisected on ln q). Short next to the camera, long far away,
// where the clouds are small. (Even steps, the path over MAX_STEPS, were kilometres long next to the
// camera on a ray skimming a layer from inside it, 150-300 km of it: their footprint averaged the
// heaps there into the layer's mean, a flat band over the far heaps' tops, as tall as the view was
// zoomed.)
fn step_rate(pcs: array<vec2<f32>, 8>, lo: f32, hi: f32, steps: f32) -> f32 {
    var a = -20.0;
    var b = 1.0;
    for (var k = 0; k < 12; k++) {
        let m = 0.5 * (a + b);
        let q = exp(m);
        var n = 0.0;
        for (var j = 0; j < 8; j++) {
            n += steps_over(pcs[j], q, lo, hi);
        }
        if n > steps {
            a = m;
        } else {
            b = m;
        }
    }
    return exp(b);
}

// The march's step at the distance tw in a piece `piece` long: q tw within lo..cap, no shorter than
// `foot` tw (a part of the pixel's footprint), and in the far trace (`per_piece`) at most an eighth of
// the piece. (Without that last limit a thin layer seen from thousands of km got steps of 2 km for its
// 4 km, each step at nearly the same heights in it: as the camera's height changed the steps' heights
// moved, and whole cloud features in the layer came and went as the user zoomed, the user's
// 2026-11-04 video.)
fn solid_deck() -> bool {
    return cv.giant.x < 0.5 && cv.layer_look[0].x > 0.5 && cv.layer_a[1].z <= 0.0;
}

fn march_dt(tw: f32, q: f32, lo: f32, cap: f32, foot: f32, piece: f32, per_piece: bool) -> f32 {
    // A partly crossed opaque sheet can have less than one ordinary step left.
    // Integrate whole midpoint intervals, down to its very last few metres.
    if solid_deck() && piece < 1200.0 {
        return piece / max(8.0, ceil(piece / lo));
    }
    let dt = min(piece, max(clamp(q * tw, lo, cap), foot * tw));
    return select(dt, min(dt, max(piece * 0.125, lo)), per_piece);
}

// The ray's k-th piece inside the cloud bands (`CloudView::bands`, highest first), in order along it:
// for k < 4 on the way down through band k (in through its top, out through its bottom, or all of it
// where the ray turns inside the band), for k >= 4 on the way back up through band 7 - k; clipped to
// lo..hi (empty: y <= x). The gaps between the bands are left out of the march.
fn ray_piece(k: i32, a: f32, b: f32, d: vec3<f32>, lo: f32, hi: f32) -> vec2<f32> {
    let band = cv.bands[select(7 - k, k, k < 4)];
    if band.y <= band.x {
        return vec2<f32>(1.0, -1.0);
    }
    let only_heaps = cv.giant.x < 0.5 && cv.layer_a[0].w >= 1.0 && cv.layer_a[1].z <= 0.0;
    let top = sphere_hits(select(band.y, band.x + type_depth(3, band.y - band.x), only_heaps), a, b, d);
    if top.x > top.y {
        return vec2<f32>(1.0, -1.0);
    }
    let bot = sphere_hits(band.x, a, b, d);
    let through = bot.x <= bot.y;
    var p = vec2<f32>(top.x, select(top.y, bot.x, through));
    if k >= 4 {
        p = select(vec2<f32>(1.0, -1.0), vec2<f32>(bot.y, top.y), through);
    }
    return vec2<f32>(max(p.x, lo), min(p.y, hi));
}

struct Trace {
    @location(0) light: vec4<f32>,
    @location(1) dist: vec4<f32>,
};

@fragment
fn trace(in: FullscreenVertexOutput) -> Trace {
    var out: Trace;
    let lp = traced_texel(vec2<i32>(in.position.xy));
    let uv = cloud_uv(lp);
    let dir = ray_dir(uv);
    var limit = textureLoad(low_depth, lp, 0).r;
    out.light = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    // (The resolve reprojects a clear texel by the scene behind it: capped at 10,000 km, the ground of a
    // planet seen from farther moved wrongly as the camera orbited, and last frame's clouds beside it
    // were kept there.)
    out.dist = vec4<f32>(min(limit, 1.0e20), 0.0, 0.0, 0.0);
    if cv.params.x < 0.5 {
        return out;
    }
    let o = cv.cam.xyz;
    let d = (cv.sphere_from_world * vec4<f32>(dir, 0.0)).xyz;
    let a = dot(d, d);
    let b = dot(o, d);
    // A gas giant's flat surface (SE's bands at its radius) lies inside its decks: they replace it. Not what
    // stands in front of it (a ship, the Viltrumite mod's hero; the decks once drew over them), and from under
    // the radius the surface isn't drawn at all.
    if cv.giant.x > 0.5 && limit < FAR && cv.cam2.y > 0.0 && length(o + d * limit) < cv.cam.w * 1.002 {
        // Where this ray meets the surface, or comes nearest to it.
        let s = sphere_hits(0.0, a, b, d);
        let t = select(-b / a, s.x, s.x <= s.y);
        if t > 0.0 && limit >= 0.5 * t {
            limit = FAR;
        }
    }
    let bottom_h = cv.cam2.z;
    let top_h = cv.atm_flags.w;
    // Water is transparent and leaves the bed in the opaque depth texture.
    // Integrating another 500 m of fog there obscured the sea even from orbit.
    // Keep the open-air portion of the camera port lit when its centre
    // dips into a crest. Underwater pixels are clipped by surface depth
    // and their own optical path. A wholly submerged view skips the sky.
    let at_edge = cv.ocean.z > 0.5 && abs(cv.ocean.y) < 0.33;
    let surface_floor = select(cv.ocean.x, min(cv.ocean.x, cv.cam2.y - 0.33), at_edge);
    let floor_h = select(min(bottom_h, 0.0) - 500.0, surface_floor, cv.wind.w > 0.5);
    let ground = sphere_hits(floor_h, a, b, d);
    var t_max = limit;
    if ground.x <= ground.y && ground.y > 0.0 {
        // Beneath a giant's bottom deck there is no solid ground. An upward
        // ray still crosses that deck. Clipping such rays to zero exposed the
        // sky again in the gap before the camera's depth limit.
        if cv.giant.x < 0.5 || cv.cam2.y >= floor_h || b <= 0.0 {
            t_max = min(t_max, max(ground.x, 0.0));
        }
    }
    // The part of the ray (`CloudSize::params` w): all of it, beyond the near pass's range, within it.
    let mode = cs.params.w;
    let r_near = cv.lod.z;
    let surface_t = t_max;
    if mode > 1.5 {
        t_max = min(t_max, r_near);
    }
    let l_world = normalize(cv.sun_dir.xyz);
    let l_s = normalize((cv.sphere_from_world * vec4<f32>(l_world, 0.0)).xyz);
    let cos_t = dot(dir, l_world);
    // The phase of the star's light and of its three octaves of bounces (`trace`'s light), the same
    // along the ray: forward and back lobes, flatter for each octave.
    let phase = vec4<f32>(
        mix(hg(cos_t, 0.8), hg(cos_t, -0.25), 0.35),
        mix(hg(cos_t, 0.4), hg(cos_t, -0.125), 0.35),
        mix(hg(cos_t, 0.2), hg(cos_t, -0.0625), 0.35),
        mix(hg(cos_t, 0.1), hg(cos_t, -0.03125), 0.35),
    );
    // Trace weather and clouds over the same intervals, even on a ray with no cloud.
    let t_lo = select(0.0, r_near, mode > 0.5 && mode < 1.5);
    let m = media(o, d, a, b, vec2<f32>(t_lo, t_max), surface_t, cos_t, l_s);
    if m.trans < 0.995 {
        out.dist.x = m.dist;
    }
    out.light = vec4<f32>(m.light * cv.lod.y, mix(1.0, m.trans, cv.lod.y));
    // An atmosphere without cloud layers (its fog and dust only), or beyond the far cross-fade (the
    // flat shells draw the clouds).
    if top_h <= 0.0 || cv.lod.x <= 0.0 {
        out.light = giant_dark(out.light, out.dist.x);
        return out;
    }
    let top = sphere_hits(top_h, a, b, d);
    if top.y <= 0.0 || top.x > top.y {
        out.light = giant_dark(out.light, out.dist.x);
        return out;
    }
    // The ray's pieces inside the cloud bands (`ray_piece`): the march goes through them alone, its
    // steps spread over them (the gaps between the layers left out).
    var pcs: array<vec2<f32>, 8>;
    var total = 0.0;
    var first = vec2<f32>(-1.0);
    for (var k = 0; k < 8; k++) {
        let p = ray_piece(k, a, b, d, t_lo, t_max);
        pcs[k] = p;
        if p.y > p.x {
            total += p.y - p.x;
            if first.x < 0.0 {
                first = p;
            }
        }
    }
    if total <= 0.0 {
        out.light = giant_dark(out.light, out.dist.x);
        return out;
    }
    // The far trace's steps grow with the distance from the camera (`step_rate`), no shorter than 50 m
    // or a 500th of the distance, at least 24 over the path (fair-weather cumulus fill only the layer's
    // lowest kilometre or so: fewer steps over it thinned them) unless a pixel's footprint is longer,
    // and at least 8 over each piece (`march_dt`); the near pass's are even, 1/NEAR_STEPS of its 4 km.
    // The reference (volumetric_clouds.rs `reference_on`) takes twice as many. (With the path the cloud pieces alone, all of MAX_STEPS
    // went into a few km of cloud seen from hundreds of km: three times the cost for nothing seen.)
    let fine_n = select(1.0, 2.0, cs.params.y > 1.5);
    let n_steps = select(f32(MAX_STEPS), NEAR_STEPS, mode > 1.5) * fine_n;
    let d_min = 50.0 / fine_n;
    let dt0 = max(total / n_steps, d_min);
    let dt_cap = max(dt0, total / (24.0 * fine_n));
    var q = 0.0;
    if mode < 1.5 {
        // At 100 km, 0.004 steps straight over many fair-weather clouds.
        q = select(0.004, 0.00135, cv.giant.x < 0.5 && cv.layer_a[0].w > 0.5) / fine_n;
        // No bisection when the minimum rate already fits the step budget.
        // This is the common case looking down from outside the atmosphere.
        if total > d_min * n_steps {
            var count = 0.0;
            for (var k = 0; k < 8; k++) {
                count += steps_over(pcs[k], q, d_min, dt_cap);
            }
            if count > n_steps {
                q = step_rate(pcs, d_min, dt_cap, n_steps);
            }
        }
    }
    let has_atm = cv.atm_flags.x > 0.5;
    let to_km = cv.atm.radii.x / cv.cam.w;
    // A cloud pixel's angular size: the footprint of a sample is its distance times this.
    let px_angle = length(ray_dir(cloud_uv(lp + vec2<i32>(1, 0))) - dir);
    var light = vec3<f32>(0.0);
    var trans = 1.0;
    var t_sum = 0.0;
    var w_sum = 0.0;
    // The last lit sample's light per unit of extinction, reused for the next sample when that one is
    // optically thin (a veil's light changes little over a step; a veil that fills every ray made the
    // light most of the march's cost).
    var last_k = vec3<f32>(0.0);
    var reuse_ok = false;
    let jit = select(jitter(in.position.xy), 0.5, solid_deck());
    let lo = select(dt0, d_min, mode < 1.5);
    let foot = select(0.4, 0.18, cv.giant.x < 0.5 && cv.layer_a[0].w > 0.5) / fine_n * px_angle;
    let far = mode < 1.5;
    // Each piece from a start jittered over its whole first step (over less of it, the steps sat at
    // the same distances into the piece on every frame).
    let t_first = jit * march_dt(first.x, q, lo, dt_cap, foot, first.y - first.x, far);
    var t = t_first;
    // The piece the march is in (`ray_piece` pk) and the path before it.
    var pk = 0;
    var pc = pcs[0];
    var t_off = 0.0;
    // Through clear air long steps (four fine ones, at least 24 over the path) that only ask whether a
    // cloud could be there (`maybe_cloud`); on a hit back one long step and on in fine ones, until a
    // few fine samples in a row past the hit find nothing. (Never back over what the fine steps
    // sampled: in a deck's empty upper part that re-marched it over and over, and the deck below was
    // never reached.)
    var coarse = true;
    var fine_until = 0.0;
    var fine_end = t_first;
    var empty = 0;
    var fine = 0;
    let max_fine = i32(fine_n) * MAX_STEPS;
    for (var i = 0; i < max_fine + 48 * i32(fine_n); i++) {
        if t >= total || trans < 0.005 || fine >= max_fine {
            break;
        }
        // On into the next piece past this one's end (over the gap to it), from its own jittered start
        // (carried on over the gap, the steps' phase lined up across neighbouring rays).
        var moved = false;
        while t >= t_off + max(pc.y - pc.x, 0.0) && pk < 7 {
            t_off += max(pc.y - pc.x, 0.0);
            pk += 1;
            pc = pcs[pk];
            moved = true;
        }
        if moved {
            t = t_off + jit * march_dt(pc.x, q, lo, dt_cap, foot, pc.y - pc.x, far);
            fine_end = t;
        }
        let tw = pc.x + (t - t_off);
        let x = o + d * tw;
        let dt = march_dt(tw, q, lo, dt_cap, foot, pc.y - pc.x, far);
        let fp = max(tw * px_angle, dt * 0.25);
        if coarse {
            let long = max(min(4.0 * dt, dt_cap), dt);
            // Never skip the tail of a band. It can hold the entire cloud base,
            // particularly when looking down through clear air above small heaps.
            if tw + long >= pc.y || maybe_cloud(x, max(fp, long)) {
                coarse = false;
                empty = 0;
                fine_until = t + long;
                t = max(max(t - long, fine_end), t_off);
            } else {
                t += long;
            }
            continue;
        }
        fine += 1;
        let smp = sample_at(x, fp);
        if smp.sigma <= 1e-7 {
            empty += 1;
            coarse = empty >= 3 && t > fine_until;
            reuse_ok = false;
        } else {
            empty = 0;
            let reuse = reuse_ok && smp.sigma * dt < 0.05;
            reuse_ok = !reuse;
            if !reuse {
            let li = smp.layer;
            let r = length(x);
            let up = x / r;
            let mu = dot(up, l_s);
            // The light towards the star. Near the camera three steps of 40, 80 and 180 m (the first two
            // with the detail noise: the billows' own shadows), then the light volume (`light_at`: the long
            // self-shadows) where it reaches, elsewhere (and at its edges, blended) a march on, steps
            // doubling to 3.1 km without the detail noise, then the cloud above's mean (`light_column`).
            // From 20 to 40 km on the light volume at the point alone, beyond it the mean (the steps'
            // self-shadows are smaller than a pixel there). (Taking the steps through the whole light
            // volume, 60 km round, doubled the march's cost under a veil that fills every ray.) None
            // where the star has set (the night side's clouds take the further lights alone).
            let lw = select(smoothstep(20000.0, 40000.0, tw), 0.0, cv.giant.x > 0.5);
            var vx = vec3<f32>(0.0);
            if lv.h.z > 0.5 {
                vx = light_at(x);
            }
            let tw_l = twilight(r, mu) * cv.sun_dir.w;
            var od = 0.0;
            if lw < 1.0 && tw_l > 0.0 {
                var lx = x;
                for (var k = 0; k < 3; k++) {
                    let ls = select(select(180.0, 80.0, k == 1), 40.0, k == 0);
                    lx += l_s * ls;
                    od += sample_with(lx - l_s * (0.5 * ls), max(fp, ls), smp.wx, k < 2).sigma * ls;
                }
                var vs = vec3<f32>(0.0);
                if vx.z > 0.0 {
                    vs = light_at(lx);
                }
                var od_m = od;
                if vs.z < 1.0 {
                    var ls = 400.0;
                    for (var k = 2; k < LIGHT_STEPS; k++) {
                        lx += l_s * ls;
                        od_m += sample_with(lx, max(fp, ls), smp.wx, false).sigma * ls;
                        ls *= 2.0;
                    }
                    if cv.giant.x < 0.5 {
                        od_m += light_column(lx, max(fp, 3100.0), dot(normalize(lx), l_s), smp.wx);
                    }
                }
                od = mix(od_m, od + vs.x, vs.z);
            }
            if lw > 0.0 && tw_l > 0.0 {
                var od_f = vx.x;
                if vx.z < 1.0 {
                    od_f = mix(light_column(x, fp, mu, smp.wx), vx.x, vx.z);
                }
                od = mix(od, od_f, lw);
            }
            // The star's light at this point: through the atmosphere (zero below the horizon) and the
            // rings (their shadow dims the sky's light here too, as on the ground).
            let rs = ring_shadow(x, l_s) * star_visibility(x, l_s);
            var e_sun = cv.sun_light.rgb * tw_l * rs;
            var sky = vec3<f32>(0.0);
            if has_atm {
                let rk = r * to_km;
                e_sun *= atm_transmittance_sun(cv.atm, transmittance_tex, clamp_smp, rk, mu);
                sky = atm_irradiance(cv.atm, irradiance_tex, clamp_smp, rk, mu) * cv.atm.look.w;
            } else {
                let rr = clamp(cv.cam.w / r, 0.0, 1.0);
                e_sun *= clamp((mu + sqrt(1.0 - rr * rr)) * 200.0, 0.0, 1.0);
            }
            // The star's light scattered here: the direct beam (forward and back lobes), three octaves of
            // ever weaker extinction, scattering and phase for the first bounces (Wrenninge's, as
            // blackrack's four: a soft glow deep inside), and the diffuse light deep in the cloud, as a
            // thick conservative slab transmits it (two-stream: 1 / (1 + 3/4 (1 - g) tau), g 0.85),
            // radiating evenly: a cloud top about as bright as a white Lambert surface, the base of a
            // cumulus dimmer according to the depth above it. The slab takes the
            // star's light as a horizontal surface does (by the sun's height), towers' sides some of it
            // at any height. The bounces grow with the local density (blackrack's: dense cores glow, thin
            // edges stay dim).
            // In a gas giant the cloud above (deeper than the light march) dims the light, absorbing
            // the blue most: deep down it is dim and red, then dark.
            var absorb = vec3<f32>(1.0);
            var od_d = od;
            if cv.giant.x > 0.5 {
                let col = smp.wx.x;
                od = max(od, col / max(mu, 0.08));
                // The deck's top is as bright as SE's flat bands: diffuse light dims only with the
                // cloud above it.
                od_d = col;
                absorb = exp(-col * vec3<f32>(0.012, 0.018, 0.03));
            }
            let direct = phase.x * exp(-od);
            let bounce = 0.5 * phase.y * exp(-0.5 * od) + 0.25 * phase.z * exp(-0.25 * od) + 0.125 * phase.w * exp(-0.125 * od);
            let flux = clamp(mu * 1.2 + 0.15 * tw_l, 0.0, 1.0);
            // (A giant's decks are thin per metre and tens of km deep: all of them as dense; their tops a
            // white surface's light, as SE's flat bands.)
            let dense = select(mix(0.5, 1.0, 1.0 - exp(-40.0 * smp.sigma)), 1.0, cv.giant.x > 0.5);
            let ms = direct + dense * (bounce + select(0.5, 0.8, cv.giant.x > 0.5) * flux / (PI * (1.0 + 0.11 * od_d)) * absorb);
            // Sky light from above, more of it near the tops; SE's day ambient as the flat shells.
            let la = cv.layer_a[li];
            let hf = clamp((r - cv.cam.w - la.x) / max(la.y - la.x, 1.0), 0.0, 1.0);
            let e_top = cv.sun_light.rgb * cv.sun_dir.w * rs;
            // The sky's light through the cloud above (the light volume's, as a thick slab passes diffuse
            // light: 1 / (1 + 0.11 tau)); beyond it, more of it near the layer's top.
            let open = mix(0.35 + 0.65 * hf, 1.0 / (1.0 + 0.11 * vx.y), vx.z);
            let ambient = e_top * ATM_AMBIENT_SCALE * (max(mu, 0.0) * cv.layer_c[li].w + sky) * open / PI * 2.0 * absorb;
            // The ground's light on the lower parts (those with cloud above them see it): the star's on
            // a mean land's colour below.
            let ground = e_sun * (max(mu, 0.0) * (1.0 - open) * 0.8 / PI) * GROUND_ALBEDO * absorb;
            let albedo = smp.albedo;
            var scattered = albedo * (e_sun * ms + ambient + ground);
            // Let skylight cool the shadowed side of a cumulus. Only shade details
            // whose optical path to the sun we resolved, never the distant mean.
            if la.w > 0.0 && cv.giant.x < 0.5 {
                let fill = mix(vec3<f32>(0.57, 0.65, 0.77), vec3<f32>(1.12, 1.10, 1.08), exp(-0.41 * od_d));
                scattered *= mix(vec3<f32>(1.0), fill, la.w * (1.0 - far_share(fp, 1.0)));
            }
            // The mean column reflects as the same catalog cloud seen farther out. An
            // opaque, highly scattering deck keeps this light at its top on approach,
            // while its underside and interior retain the volume's own self-shadow.
            let look = cv.layer_look[li];
            let above = -dot(normalize(d), up);
            let deck = select(0.0, smoothstep(-0.25, 0.25, above) * smoothstep(0.0, 0.45, hf), look.x > 0.5);
            let reflector = max(deck, column_share(fp));
            if reflector > 0.0 && cv.giant.x < 0.5 {
                let nl = max(mu, 0.0);
                let hapke = mix(1.0, 1.0 / (nl + abs(above) + 0.001), look.w);
                let cov = layer_cover_at(li, x, fp, smp.wx);
                var reflected = albedo * (e_sun * (nl * hapke / PI)
                    + e_top * ATM_AMBIENT_SCALE * cov * (nl * cv.layer_c[li].w + sky));
                if look.y > 0.0 {
                    let forward = exp2(-sqrt(max(0.0, 0.5 - 0.5 * cos_t)) * look.z - look.z);
                    reflected += e_sun * (look.y / PI * mix(0.5 * mix(nl, 1.0, cov), 1.0, forward));
                }
                scattered = mix(scattered, reflected, reflector);
            }
            last_k = scattered + albedo * ((night_light(x, r, up, d, fp, vx, open, dense, e_sun, smp) + cv.sun_light.w / PI) * absorb + lightning_at(x));
            if cv.giant.x > 0.5 {
                // (A collision's heat where its tile changed: the hotter of the two; without one, the giant's alone, as
                // it always was.)
                if cv.surf.x > 0.5 {
                    last_k += max(deck_glow(smp.wx.y, mu), deck_tile_glow(x));
                } else {
                    last_k += deck_glow(smp.wx.y, mu);
                }
            }
            }
            let src = last_k * smp.sigma;
            let step_t = exp(-smp.sigma * dt);
            light += trans * (src - src * step_t) / max(smp.sigma, 1e-9);
            t_sum += tw * trans * (1.0 - step_t);
            w_sum += trans * (1.0 - step_t);
            trans *= step_t;
        }
        t += dt;
        fine_end = t;
    }
    // The early exit above leaves up to 0.5% of the background. In HDR that
    // residual is enough for a sun to saturate the flare probe even through
    // thousands of metres of opaque cloud. Finish extinction continuously.
    trans *= smoothstep(0.005, 0.025, trans);
    var dist = min(0.5 * (first.x + first.y), limit);
    if w_sum > 1e-4 {
        dist = t_sum / w_sum;
    }
    // The haze between the camera and the clouds: their light dimmed by it, and the air's own light
    // in front of them (the sky behind already holds it, so only for the part the clouds hide).
    // Over a gas giant's decks too, as over SE's flat bands (without it the decks were dull and
    // darker than the bands), down to its radius, the tables' ground, and only from above it.
    if has_atm && trans < 0.999 && (cv.giant.x < 0.5 || cv.cam2.y > 0.0) {
        let cam_km = o * to_km;
        let v = normalize(d);
        var hd = dist;
        if cv.giant.x > 0.5 {
            let g = sphere_hits(0.0, a, b, d);
            if g.x <= g.y && g.x > 0.0 {
                hd = min(hd, g.x);
            }
        }
        let ps = atm_path(cv.atm, inscatter_tex, transmittance_tex, clamp_smp, cam_km, v, l_s, length(d) * hd * to_km);
        // (In the rings' shadow at the clouds, dimmed, as the ground's haze.)
        let e_haze = cv.sun_light.rgb * cv.sun_dir.w * cv.atm_flags.y * ring_shadow(o + d * dist, l_s) * star_visibility(o + d * dist, l_s);
        light = light * ps.transmittance + (1.0 - trans) * e_haze * ps.inscatter;
        // The further lights' haze too (the ground's and the sky's hold it: the night side's clouds
        // hid the moonlit air in front of them).
        for (var k = 0; k < 3; k++) {
            if cv.extra_dir[k].w < 0.5 {
                break;
            }
            let lk = normalize((cv.sphere_from_world * vec4<f32>(cv.extra_dir[k].xyz, 0.0)).xyz);
            let pk = atm_path(cv.atm, inscatter_tex, transmittance_tex, clamp_smp, cam_km, v, lk, length(d) * hd * to_km);
            light += (1.0 - trans) * cv.extra_light[k].rgb * cv.atm_flags.y * pk.inscatter;
        }
        // A glowing atmosphere's own light (planet.wesl: its inscatter as if lit from the planet's
        // centre, times GlowColorAtmo), as over the ground.
        let ga = cv.glow_atmo.rgb;
        if ga.r + ga.g + ga.b > 0.0 {
            let pg = atm_path(cv.atm, inscatter_tex, transmittance_tex, clamp_smp, cam_km, v, vec3<f32>(0.0), length(d) * hd * to_km);
            light += (1.0 - trans) * ga * cv.atm_flags.y * pg.inscatter;
        }
    }
    // Sort by the actual optical centres, not the camera crossing the cloud base.
    // The latter changed every ray's order on the same frame.
    let front = smoothstep(-150.0, 150.0, dist - m.dist);
    let air_w = (1.0 - m.trans) * mix(trans, 1.0, front);
    let cloud_w = (1.0 - trans) * mix(1.0, m.trans, front);
    out.light = vec4<f32>(mix(light + trans * m.light, m.light + m.trans * light, front), m.trans * trans);
    // Occlude weather with the *whole* column, then fade the completed volume over
    // the shells. Fading cloud and air separately exposed rain through opaque Venus.
    out.light = mix(vec4<f32>(0.0, 0.0, 0.0, 1.0), out.light, cv.lod.x);
    out.light = giant_dark(out.light, dist);
    if air_w + cloud_w > 0.005 {
        out.dist.x = (air_w * m.dist + cloud_w * dist) / (air_w + cloud_w);
    }
    return out;
}

// Below a gas giant's deep deck the light is gone: the view fades to dark over two scale heights. Not what's right by the camera: the
// dark is the distance the view has, and it would hide the Viltrumite mod's hero 6 m away (his own light goes as the depth, viltrumite/light.rs `deck_light`).
fn giant_dark(l: vec4<f32>, dist: f32) -> vec4<f32> {
    if cv.giant.x < 0.5 {
        return l;
    }
    let dark = (1.0 - smoothstep(cv.cam2.z - 2.0 * cv.giant.z, cv.cam2.z, cv.cam2.y)) * cv.giant.y * smoothstep(250.0, 400.0, dist);
    // (A hot giant's into the glow of its depths.)
    return vec4<f32>(mix(l.rgb, deck_glow(1.0e9, 0.0), dark), l.a * (1.0 - dark));
}

// The ground's shadow map: the light the clouds let through to a point on the reference sphere from
// the star, through every layer: the direct beam, plus a quarter of the daylight passed on diffusely,
// so the ground under a thick cloud keeps a quarter of it, as the cover's shadow farther out gives
// (planet.wesl `cloud_shadow` reads it). (A two-stream share, as in `trace`, let three times more
// through than the cover's shadow: the shadows faded as the camera came down to the ground.)
@fragment
fn shadow_gen(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let w = cv.shadow_c.w;
    let p = cv.shadow_c.xyz + (cv.shadow_e1.xyz * (in.uv.x * 2.0 - 1.0) + cv.shadow_e2.xyz * (in.uv.y * 2.0 - 1.0)) * w;
    let g = normalize(p) * cv.cam.w;
    let l_s = normalize((cv.sphere_from_world * vec4<f32>(normalize(cv.sun_dir.xyz), 0.0)).xyz);
    // (Past the terminator as for a grazing sun: the ground there still takes some of its light.)
    let mu = max(dot(normalize(g), l_s), 0.0);
    if cv.params.x < 0.5 || cv.atm_flags.w <= 0.0 || cv.giant.x > 0.5 {
        return vec4<f32>(1.0, 0.0, 0.0, 0.0);
    }
    // From the lowest bottom to the highest top along the sun's ray over the round body, in 24 steps, the
    // noise blurred to a step. (Taken over flat ground and cut at 40 km, a low sun's ray passed above the
    // clouds: a square of sunlit ground under them around the camera.)
    let t0 = climb_dist(cv.cam.w, mu, max(cv.cam2.z, 0.0));
    let t1 = climb_dist(cv.cam.w, mu, cv.atm_flags.w);
    let dt = (t1 - t0) / 24.0;
    let fp = max(2.0 * w / 512.0, dt);
    var od = 0.0;
    for (var k = 0; k < 24; k++) {
        let x = g + l_s * (t0 + (f32(k) + 0.5) * dt);
        od += sample_at(x, fp).sigma * dt;
    }
    return vec4<f32>(0.25 + 0.75 * exp(-od), 0.0, 0.0, 0.0);
}

// The cloud texels from this frame's trace and the reprojected history. When the trace holds a quarter
// of them, a block's other three texels come from the history (clamped to the fresh texels around),
// or where it has none (the view turned, something came out from behind a mountain) from the fresh
// texels around, interpolated.
struct Resolved {
    @location(0) light: vec4<f32>,
    // The cover's optical depth along the texel's ray (`cover_tau`), for the composite.
    @location(1) tau: vec4<f32>,
};

@fragment
fn resolve(in: FullscreenVertexOutput) -> Resolved {
    var out: Resolved;
    let lp = vec2<i32>(in.position.xy);
    out.light = resolve_light(lp);
    out.tau = vec4<f32>(0.0);
    // (The near pass's clouds keep their noise: the composite doesn't sharpen them.)
    if cs.params.w < 1.5 && out.light.a < 0.999 {
        let dir = ray_dir(cloud_uv(lp));
        let px = length(ray_dir(cloud_uv(lp + vec2<i32>(1, 0))) - dir);
        out.tau.x = cover_tau(dir, px, px, textureLoad(low_depth, lp, 0).r).x;
    }
    return out;
}

fn resolve_light(lp: vec2<i32>) -> vec4<f32> {
    let last = vec2<i32>(cs.trace.xy) - 1;
    var tp = lp;
    var fresh = true;
    var cur: vec4<f32>;
    if quarter() {
        let ph = phase_offset();
        tp = min(lp / 2, last);
        fresh = all(lp == tp * 2 + ph);
        if fresh {
            cur = textureLoad(trace_tex, tp, 0);
        } else {
            let f = clamp(vec2<f32>(lp - ph) * 0.5, vec2<f32>(0.0), vec2<f32>(last));
            cur = textureSampleLevel(trace_tex, clamp_smp, (f + 0.5) / vec2<f32>(textureDimensions(trace_tex)), 0.0);
        }
    } else {
        cur = textureLoad(trace_tex, lp, 0);
    }
    if cs.params.y > 0.5 || cv.cam2.w > 0.5 {
        return cur;
    }
    let dir = ray_dir(cloud_uv(lp));
    // A ray that misses the clouds' shell and the air's weather under it (the dust's 8 km) is clear,
    // whatever the history or the neighbours say (they once hung the clouds' ghosts in space by a
    // planet's edge).
    if cv.giant.x < 0.5 {
        let ds = (cv.sphere_from_world * vec4<f32>(dir, 0.0)).xyz;
        let s = sphere_hits(max(cv.atm_flags.w, 8000.0) + 500.0, dot(ds, ds), dot(cv.cam.xyz, ds), ds);
        if s.x > s.y || s.y <= 0.0 {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
    }
    // The fresh neighbours' range, of those whose scene lies within 10 % of this texel's distance
    // (blackrack's: across a mountain's edge the sky's clouds once bled into its slope's), all of them
    // if none does. (Clear ones stay in it: the range widens to clear beside clear neighbours.)
    let own = min(textureLoad(low_depth, lp, 0).r, FAR * 0.5);
    let ph = select(vec2<i32>(0), phase_offset(), quarter());
    let scale = select(1, 2, quarter());
    var lo = vec4<f32>(1e30);
    var hi = vec4<f32>(-1e30);
    var lo_all = vec4<f32>(1e30);
    var hi_all = vec4<f32>(-1e30);
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let q = clamp(tp + vec2<i32>(i, j), vec2<i32>(0), last);
            let n = textureLoad(trace_tex, q, 0);
            lo_all = min(lo_all, n);
            hi_all = max(hi_all, n);
            let nd = min(textureLoad(low_depth, min(q * scale + ph, vec2<i32>(cs.size.zw) - 1), 0).r, FAR * 0.5);
            if abs(nd - own) <= 0.1 * max(min(nd, own), 1.0) {
                lo = min(lo, n);
                hi = max(hi, n);
            }
        }
    }
    if lo.a > hi.a {
        lo = lo_all;
        hi = hi_all;
    }
    let dist = textureLoad(trace_dist_tex, tp, 0).r;
    // Near clouds drift with the wind, so last frame they were upwind of here; far ones (the cover's
    // average, `layer_density`'s `far`) stay put.
    let fp = dist * length(ray_dir(cloud_uv(lp + vec2<i32>(1, 0))) - dir);
    let p = dir * dist - cv.motion.xyz * (1.0 - far_share(fp, cv.layer_a[0].w));
    let prev = cv.prev_clip_from_world * vec4<f32>(p, 1.0);
    if prev.w <= 0.0 {
        return cur;
    }
    let prev_uv = vec2<f32>(prev.x / prev.w * 0.5 + 0.5, 0.5 - prev.y / prev.w * 0.5);
    if any(prev_uv < vec2<f32>(0.0)) || any(prev_uv > vec2<f32>(1.0)) {
        return cur;
    }
    // The previous frame's cloud texel under that point (the buffer covers a whole number of blocks).
    let shift = select(0.0, 0.5, divisor() > 1);
    let huv = (prev_uv * cs.size.xy - shift) / (f32(divisor()) * vec2<f32>(textureDimensions(history_tex)));
    if textureSampleLevel(history_tex, clamp_smp, huv, 0.0).a < 0.0 {
        return cur;
    }
    let hist = clamp(history_at(huv), lo, hi);
    if !fresh {
        return hist;
    }
    // (A quarter's texel is fresh every fourth frame: its history counts for a little less.)
    return mix(cur, hist, select(0.9, 0.85, quarter()));
}

// The history at uv through a 5-tap Catmull-Rom filter (Jimenez's; as blackrack's): sharper than the
// bilinear one, which blurred moving clouds a little more each frame.
fn history_at(uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(history_tex));
    let sp = uv * size;
    let t1 = floor(sp - 0.5) + 0.5;
    let f = sp - t1;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let t0 = (t1 - 1.0) / size;
    let t3 = (t1 + 2.0) / size;
    let t12 = (t1 + w2 / w12) / size;
    let c = textureSampleLevel(history_tex, clamp_smp, vec2<f32>(t12.x, t0.y), 0.0) * (w12.x * w0.y)
        + textureSampleLevel(history_tex, clamp_smp, vec2<f32>(t0.x, t12.y), 0.0) * (w0.x * w12.y)
        + textureSampleLevel(history_tex, clamp_smp, t12, 0.0) * (w12.x * w12.y)
        + textureSampleLevel(history_tex, clamp_smp, vec2<f32>(t3.x, t12.y), 0.0) * (w3.x * w12.y)
        + textureSampleLevel(history_tex, clamp_smp, vec2<f32>(t12.x, t3.y), 0.0) * (w12.x * w3.y);
    return c / (w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y);
}

// The cover's optical depth along a ray (world direction dir): each layer's cover where the ray crosses
// its clouds' mean height, as the far clouds' mean (`layer_density`'s `avg`) gives it through the
// layer, read with the footprint of a pixel of angle px. x the optical depth, y how far the clouds
// there are from their noise (`layer_density`'s `far`, for pixels of angle far_px) and steep enough
// a crossing: the composite's guide.
fn cover_tau(dir: vec3<f32>, px: f32, far_px: f32, limit: f32) -> vec2<f32> {
    // This is a correction for a remote deck seen from above. Looking down
    // through ground fog from inside a shell, the positive exit can lie on
    // the opposite side of the planet. It must never sharpen the local air.
    let above = smoothstep(0.0, 5000.0, cv.cam2.y - cv.atm_flags.w);
    if above <= 0.0 || cv.giant.x > 0.5 || cv.lod.x <= 0.0 {
        return vec2<f32>(0.0);
    }
    let d = (cv.sphere_from_world * vec4<f32>(dir, 0.0)).xyz;
    let a = dot(d, d);
    let b = dot(cv.cam.xyz, d);
    var tau = 0.0;
    var guide = 1.0;
    var hit = false;
    for (var i = 0; i < LAYERS; i++) {
        let la = cv.layer_a[i];
        if la.z <= 0.0 {
            continue;
        }
        let s = sphere_hits(mix(la.x, la.y, 0.25 + 0.25 * (1.0 - la.w)), a, b, d);
        if s.x > s.y || s.x <= 0.0 || s.x >= limit {
            continue;
        }
        let t = s.x;
        let x = cv.cam.xyz + d * t;
        let wx = weather_textured(x, t * px);
        tau += -log(1.0 - 0.995 * layer_cover_at(i, x, t * px, wx));
        let steep = abs(dot(normalize(x), normalize(d)));
        guide = min(guide, far_share(t * far_px, la.w) * smoothstep(0.15, 0.35, steep));
        hit = true;
    }
    return vec2<f32>(tau, select(0.0, above * guide, hit));
}

@fragment
fn composite(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.position.xy);
    let uv = solid_uv(in.position.xy);
    let dist = scene_dist(uv, depth_at(p));
    let div = f32(divisor());
    let c = (in.position.xy - select(0.0, 0.5, div > 1.0)) / div - 0.5;
    let base = vec2<i32>(floor(c));
    let f = c - floor(c);
    let last = vec2<i32>(cs.size.zw) - 1;
    var acc = vec4<f32>(0.0);
    var wsum = 0.0;
    var qs: array<vec2<i32>, 4>;
    var ws: array<f32, 4>;
    var rs: array<vec4<f32>, 4>;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let q = clamp(base + o, vec2<i32>(0), last);
        let bw = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let ld = textureLoad(low_depth, q, 0).r;
        let rel = abs(min(ld, FAR * 0.5) - min(dist, FAR * 0.5)) / max(min(dist, ld), 1.0);
        let w = (bw + 1e-3) / (1e-3 + rel);
        let r = textureLoad(resolved_tex, q, 0);
        acc += w * r;
        wsum += w;
        qs[k] = q;
        ws[k] = w;
        rs[k] = r;
    }
    // No compatible neighbour (a thin silhouette or a hole in the terrain). Zero RGBA
    // would mean opaque black, not an empty ray.
    if wsum < 1e-8 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    var c4 = acc / wsum;
    // Far away the clouds are their cover's mean, so their opacity follows the cover where each pixel's
    // ray crosses the layers, finer than the cloud texels: the texels' optical depth per unit of the
    // cover's (`cover_tau`) and light per unit of opacity, carried to this pixel's own cover (edges and
    // wisps as sharp as the cover is).
    if cs.params.w < 1.5 && c4.a < 0.999 {
        let dir = ray_dir(uv);
        let px = length(ray_dir(solid_uv(in.position.xy + vec2<f32>(1.0, 0.0))) - dir);
        let g = cover_tau(dir, px, px * div, dist);
        if g.y > 0.0 {
            var kd = 0.0;
            var s = vec3<f32>(0.0);
            var kw = 0.0;
            for (var k = 0; k < 4; k++) {
                let tq = textureLoad(tau_tex, qs[k], 0).r;
                let tr = clamp(rs[k].a, 0.0, 1.0);
                if tq > 0.02 && tr < 0.995 {
                    kd += ws[k] * -log(max(tr, 1e-4)) / tq;
                    s += ws[k] * rs[k].rgb / (1.0 - tr);
                    kw += ws[k];
                }
            }
            if kw > 0.0 {
                let tr = exp(-kd / kw * g.x);
                c4 = mix(c4, vec4<f32>(s / kw * (1.0 - tr), tr), g.y * min(2.0 * kw / wsum, 1.0));
            }
        }
    }
    return vec4<f32>(c4.rgb, clamp(c4.a, 0.0, 1.0));
}

// Incoming rain or snow. The same cloud, temperature and slanted shaft determine the
// airborne particles, surface impacts and the media seen through the distance.
fn local_precip() -> vec2<f32> {
    let li = rain_layer();
    if cv.fx.x < 0.5 || li < 0 || cv.giant.x > 0.5 || cv.cam2.y >= cv.cam2.z {
        return vec2<f32>(0.0);
    }
    let sun = normalize((cv.sphere_from_world * vec4<f32>(cv.sun_dir.xyz, 0.0)).xyz);
    let pr = precip_at(cv.cam.xyz, cv.cam2.y, li, sun);
    let amount = sqrt(max(0.0, pr.x / (2.5e-3 * select(1.0, 1.6, pr.y > 0.5))));
    return vec2<f32>(min(amount, 1.0) * cv.lod.y, pr.y);
}

// Read the conditions at the ear, including evaporation, snow and wind drift.
// This tiny compute pass only runs when the game's weather mixer requests it.
struct WeatherSample {
    local: vec4<f32>,
    bolts: array<StormFlash, 8>,
};
@group(0) @binding(37) var<storage, read_write> listener_sample: WeatherSample;

@compute @workgroup_size(1)
fn weather_listener() {
    let air = textureSampleLevel(fx_tex, clamp_smp, cv.cam.xyz, 0.0);
    listener_sample.local = vec4<f32>(local_precip(), air.rg * cv.fx.zw * cv.lod.y);
    for (var i = 0u; i < 8u; i++) {
        listener_sample.bolts[i] = flashes[i];
    }
}

fn weather_light(sun: vec3<f32>) -> vec3<f32> {
    let al = air_light(cv.cam.xyz, sun, 1.0);
    return al.sun * 0.22 + al.sky + (cv.sun_light.rgb * cv.sun_dir.w * star_visibility(cv.cam.xyz, sun) * max(al.mu, 0.0) * 0.026
        + vec3<f32>(cv.sun_light.w)) / PI + lightning_at(cv.cam.xyz) * 0.08;
}

// The surface is reconstructed from actual opaque depth, including uneven terrain
// and props. Use the same 64 metre period as surface_phase. Each patch receives
// a new hit at a jittered point. Short glints break off the crown, followed by
// the much dimmer, widening disturbance of the water film.
fn splash_at(pos: vec2<f32>, footprint: f32, amount: f32, water: bool) -> vec2<f32> {
    let q = pos * 5.0;
    let cell = vec2<u32>(floor(fract(q / 320.0) * 320.0));
    let seed = (cell.x + 320u * cell.y) * 19001u;
    let random = weather_rand3(seed);
    let cycle = cv.fx2.x * (1.4 + random.y * 1.65) + random.x;
    let age = fract(cycle) / (0.39 + 0.24 * random.y);
    if age >= 1.0 {
        return vec2<f32>(0.0);
    }
    let hit = weather_rand3(seed + u32(floor(cycle)) * 7u + 23u);
    if hit.z > amount * 0.92 {
        return vec2<f32>(0.0);
    }
    let p = (fract(q) - (0.235 + hit.xy * 0.53)) * 0.20;
    let angle = atan2(p.y, p.x + 1e-8);
    let theta = angle + hit.x * 6.2831853;
    let d = length(p);
    let width = max(0.0013, footprint);
    let size = mix(0.55, 1.0, random.z);
    let radius = size * (0.003 + 0.036 * sqrt(age));
    // The water wave expands symmetrically. On rough land a drop breaks
    // into an uneven crown and leaves a small dark patch.
    let ripple = radius * (1.0 + select(1.0, 0.13, water) * (0.045 * sin(theta * 3.0) + 0.055 * cos(theta * 5.0)));
    if d > ripple + 0.013 + width {
        return vec2<f32>(0.0);
    }
    let fade = (1.0 - age) * min(1.0, 0.003 / width);
    let shock = 1.0 - smoothstep(0.06, 0.43, age);
    let crest = 1.0 - smoothstep(0.0, width * 1.8, abs(d - ripple));
    let trough = 1.0 - smoothstep(0.0, width * 2.4, abs(d - ripple + 0.0035));
    let lobes = max(0.0, 0.7 * sin(6.0 * theta) + 0.46 * cos(9.0 * theta + random.x * 6.28));
    let crown = 1.0 - smoothstep(0.0, width + 0.001, abs(d - ripple - 0.009 * lobes * shock));
    let bead = 1.0 - smoothstep(0.0005, size * 0.005 + width, length(p + vec2<f32>(0.001, -0.0015)));
    let glint = pow(max(0.0, sin(angle + 0.6 * hit.y) + 0.18 * sin(4.0 * theta)), 3.0);
    let splash = shock * (1.65 * lobes * lobes * crown + 1.9 * bead);
    if water {
        let echo = smoothstep(0.09, 0.36, age) * (1.0 - smoothstep(0.0, 1.55 * width, abs(d - 0.62 * radius)));
        let reflected = (crest + 0.36 * echo) * (0.055 + 0.33 * glint);
        return vec2<f32>(fade * (reflected + splash), fade * 0.14 * trough);
    }
    let rim = crest * (0.032 + 0.42 * glint) + splash;
    let damp = 1.0 - smoothstep(0.0, radius + 0.008, d);
    return vec2<f32>(fade * rim, fade * (trough * (0.06 + 0.17 * glint) + 0.38 * damp));
}

// The same depth boundary for the particles, splashes and their neighbours.
// The stable near root retains centimetres when the observer is close to water.
fn weather_depth(scene: f32, ray: vec3<f32>) -> f32 {
    if cv.wind.w > 0.5 {
        let sea = sphere_hits(cv.ocean.x, dot(ray, ray), dot(cv.cam.xyz, ray), ray);
        if sea.y >= sea.x && sea.x > 0.0 {
            return min(sea.x, scene);
        }
    }
    return scene;
}

fn sphere_step(pix: vec2<i32>, ds: vec3<f32>) -> vec3<f32> {
    let uv = solid_uv(vec2<f32>(pix) + 0.5);
    let v = (cv.sphere_from_world * vec4<f32>(ray_dir(uv), 0.0)).xyz;
    return v * min(weather_depth(scene_dist(uv, depth_at(pix)), v), 100.0) - ds;
}

// Ground illumination and rain impacts, after the cloud composite.
@fragment
fn weather_fx(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    var light = vec3<f32>(0.0);
    var trans = 1.0;
    if cv.params.x < 0.5 {
        return vec4<f32>(light, trans);
    }
    let pix = vec2<i32>(in.position.xy);
    let uv = solid_uv(in.position.xy);
    // The weather map (tuning): red rain, green convection, blue fog, orange dust, cyan the flashes, a
    // white dot at the camera; equirectangular, north up.
    if cv.fx2.w > 0.5 {
        let mw = 0.3 * cs.size.x;
        let m0 = vec2<f32>(0.35 * cs.size.x, 0.02 * cs.size.y);
        let mp = (in.position.xy - m0) / vec2<f32>(mw, mw * 0.5);
        if all(mp >= vec2<f32>(0.0)) && all(mp <= vec2<f32>(1.0)) {
            let lon = mp.x * 2.0 * PI - PI;
            let lat = 0.5 * PI - mp.y * PI;
            let md = vec3<f32>(cos(lat) * cos(lon), sin(lat), -cos(lat) * sin(lon));
            let w = textureSampleLevel(weather_tex, clamp_smp, md, 0.0);
            let c = normalize(cv.cam.xyz);
            let cl = vec2<f32>((atan2(-c.z, c.x) + PI) / (2.0 * PI), (0.5 * PI - asin(clamp(c.y, -1.0, 1.0))) / PI);
            let dot_at = length((mp - cl) * vec2<f32>(mw, mw * 0.5)) < 4.0;
            let fxw = textureSampleLevel(fx_tex, clamp_smp, md, 0.0);
            var col = select(vec3<f32>(w.a + 0.8 * fxw.g, w.b + 0.45 * fxw.g, 0.15 + fxw.r), vec3<f32>(1.0), dot_at);
            // A gas giant: its decks' band colour instead.
            if cv.giant.x > 0.5 && !dot_at {
                col = textureSampleLevel(cover_tex, clamp_smp, md, 0.0).rgb;
            }
            // The flashes of the moment, cyan.
            for (var k = 0; k < 8; k++) {
                let f = flashes[k].source;
                if f.w > 0.0 {
                    let fd = normalize(f.xyz);
                    let fl = vec2<f32>((atan2(-fd.z, fd.x) + PI) / (2.0 * PI), (0.5 * PI - asin(clamp(fd.y, -1.0, 1.0))) / PI);
                    if length((mp - fl) * vec2<f32>(mw, mw * 0.5)) < 5.0 {
                        col = vec3<f32>(0.0, 1.0, 1.0);
                    }
                }
            }
            return vec4<f32>(col * cv.sun_light.rgb * 0.3, 0.0);
        }
    }
    let dir = ray_dir(uv);
    let o = cv.cam.xyz;
    let ds = (cv.sphere_from_world * vec4<f32>(dir, 0.0)).xyz;
    let scene = scene_dist(uv, depth_at(pix));
    let dist = weather_depth(scene, ds);
    let l_s = normalize((cv.sphere_from_world * vec4<f32>(normalize(cv.sun_dir.xyz), 0.0)).xyz);
    if cv.fx.y > 0.5 && dist < 1.0e7 {
        let xs = o + ds * dist;
        var e = 0.0;
        for (var k = 0; k < 8; k++) {
            let f = flashes[k].source;
            if f.w > 0.0 {
                let tip = flashes[k].tip.xyz;
                let q2 = channel_distance_sq(xs, flashes[k].bend.xyz, tip);
                // Keep the distant flash from bleaching the observer's whole foreground.
                e += f.w * (0.82 / (1.0 + q2 / 810000.0) + 0.28 / (1.0 + q2 / 36000.0));
            }
        }
        // As on a surface of albedo 0.15.
        light += FLASH_COLOR * (e * cv.fx2.z * 0.15 / PI);
    }
    let precipitation = local_precip();
    if precipitation.x < 0.01 || precipitation.y > 0.5 || dist > 24.0 || dist < 0.1 {
        return vec4<f32>(light, trans);
    }
    let up = normalize(o);
    let point = ds * dist;
    let du = sphere_step(pix + vec2<i32>(1, 0), point);
    let dv = sphere_step(pix + vec2<i32>(0, 1), point);
    let normal = cross(du, dv);
    let slope = dot(normal * sign(-dot(normal, ds)), up) / max(length(normal), 1e-12);
    let footprint = max(length(du), length(dv));
    // Reject silhouettes, walls and undersides. Keep fine foliage from turning into
    // large splashes at discontinuities in depth.
    let wet = smoothstep(0.40, 0.82, slope) * (1.0 - smoothstep(0.013, 0.045, footprint))
        * (1.0 - smoothstep(11.0, 24.0, dist));
    if wet <= 0.0 {
        return vec4<f32>(light, trans);
    }
    let local = point + cv.surface_phase.xyz;
    let n = abs(up);
    var plane = local.xz;
    if n.x > max(n.y, n.z) {
        plane = local.zy;
    } else if n.z > n.y {
        plane = local.xy;
    }
    let water = cv.wind.w > 0.5 && cv.ocean.w < 0.96
        && (dist + 0.01 < scene || abs(cv.cam2.y - cv.ocean.x + dot(point, up)) < 0.04);
    let hit = splash_at(plane, footprint * 0.7, precipitation.x, water);
    let grazing = pow(1.0 - clamp(-dot(normalize(ds), up), 0.0, 1.0), 4.0);
    let sky = weather_light(l_s);
    let film = select(wet * precipitation.x, 0.0, water);
    light += sky * (wet * hit.x * select(1.08, 1.65, water) + film * grazing * 0.20);
    trans *= 1.0 - wet * hit.y - film * (0.16 + grazing * 0.06);
    return vec4<f32>(light, trans);
}

// Same strip pipeline for particles and stroke segments. Geometry is projected in the
// planet frame so the perspective, camera roll and view straight down all work.
struct WeatherVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    // x: kind (rain, snow, lightning), y: distance, z: half-length / radius, w: seed.
    @location(2) info: vec4<f32>,
};

fn no_weather() -> WeatherVertex {
    var out: WeatherVertex;
    out.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    return out;
}

fn quad(vertex: u32, start: vec3<f32>, end: vec3<f32>, radius: f32, kind: f32, color: vec4<f32>, seed: f32) -> WeatherVertex {
    let a = cv.clip_from_sphere * vec4<f32>(start, 1.0);
    let b = cv.clip_from_sphere * vec4<f32>(end, 1.0);
    if min(a.w, b.w) < 0.035 {
        return no_weather();
    }
    let line = (b.xy / b.w - a.xy / a.w) * (0.5 * cs.size.xy);
    let len = length(line);
    var along = line / max(len, 1e-5);
    if len < 1e-4 {
        along = vec2<f32>(sin(seed * 6.2831853), cos(seed * 6.2831853));
    }
    let side = vec2<f32>(-along.y, along.x);
    let corner = vec2<f32>(f32(vertex & 1u), f32(vertex >> 1u)) * 2.0 - 1.0;
    let clip = select(a, b, corner.y > 0.0);
    let pad = (side * corner.x + along * corner.y) * radius * 2.0 / cs.size.xy;
    var out: WeatherVertex;
    out.position = vec4<f32>(clip.xy + pad * clip.w, clip.zw);
    let aspect = 0.5 * len / radius;
    out.uv = corner * vec2<f32>(1.0, aspect + 1.0);
    out.color = color;
    out.info = vec4<f32>(kind, select(length(start), length(end), corner.y > 0.0), aspect, seed);
    return out;
}

@vertex
fn weather_vertex(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> WeatherVertex {
    let clip = cv.clip_from_sphere;
    let pixels = 0.5 * cs.size.y * length(vec3<f32>(clip[0].y, clip[1].y, clip[2].y));
    if instance < 2048u {
        let slot = instance / 256u;
        let strike = flashes[slot].source;
        if strike.w < 0.003 || cv.fx.y < 0.5 {
            return no_weather();
        }
        let origin = strike.xyz - cv.cam.xyz;
        let dist = length(origin);
        let event = flashes[slot].event;
        let giant = cv.giant.x > 0.5;
        // At orbital scales the storm's light in the volume is resolved, not a
        // one-pixel bolt. The transition uses angular size, also when zooming in.
        let projected = pixels * select(3500.0, 32000.0, giant) / max(dist, 1.0);
        if projected < 2.0 {
            return no_weather();
        }
        let bolt = bolt_segment(instance % 256u, strike.xyz, event, cv.cam.w, cv.cam2.z, giant);
        if bolt.power <= 0.0 {
            return no_weather();
        }
        let foot = pixels * bolt.scale / max(dist, 1.0);
        let width = clamp(0.65 + foot * 3.5, 0.62, 2.8) * mix(0.57, 1.0, bolt.power);
        let energy = cv.fx2.z * strike.w * bolt.power * cv.lod.y * smoothstep(2.0, 14.0, projected);
        return quad(vertex, origin + bolt.start, origin + bolt.end, width * 6.0,
            2.0, vec4<f32>(FLASH_COLOR * energy, 0.0), event.x);
    }

    let pr = local_precip();
    if pr.x < 0.01 {
        return no_weather();
    }
    let id = instance - 2048u;
    let seed = id * 97u + 1u;
    let h = weather_rand3(seed + 7u);
    let snow = pr.y > 0.5;
    let probability = pow(pr.x, select(0.83, 0.60, snow));
    if h.x >= probability {
        return no_weather();
    }
    let group = id / 8192u;
    let phase = cv.particle_phase[group + select(0u, 3u, snow)];
    // The three snow fields span 32, 16 and 8 metres. The smallest keeps
    // flakes between the eye and the snow underfoot. All divide the CPU
    // period. Leave room for flutter before wrapping at a box boundary.
    let close_snow = snow && group == 2u;
    let period = select(select(32.0, 16.0, group == 1u), 8.0, close_snow);
    let range = period * select(0.466, 0.438, close_snow);
    var point = (fract(weather_rand3(seed) - phase.xyz / period + 0.5) - 0.5) * period;
    let up = normalize(cv.cam.xyz);
    let clock = cv.fx2.x;
    let twist = h.y * 6.2831853 + clock * (1.2 + 1.7 * h.z);
    if snow {
        let swirl = vec3<f32>(sin(twist), cos(twist * 0.83), sin(twist * 0.77));
        point += (swirl - up * dot(swirl, up)) * (0.08 + 0.16 * h.x);
    }
    let dist = length(point);
    let centre = clip * vec4<f32>(point, 1.0);
    if dist > range || dist < 0.24 || centre.w <= 0.09 || any(abs(centre.xy) > vec2<f32>(centre.w + 0.5)) {
        return no_weather();
    }
    let wind = cv.wind.xyz - up * dot(cv.wind.xyz, up);
    let speed = wind * min(1.0, 22.0 / max(0.01, length(wind)));
    let windage = select(select(0.5, 0.65, group == 1u), select(0.80, 0.78, snow), group == 0u);
    let velocity = windage * speed - up * phase.w;
    let sun = normalize((cv.sphere_from_world * vec4<f32>(cv.sun_dir.xyz, 0.0)).xyz);
    let al = weather_light(sun);
    let light = al * (0.8 + 0.65 * h.z);
    let px = pixels / centre.w;
    let fade = smoothstep(0.24, 0.85, dist) * (1.0 - smoothstep(0.64 * range, range, dist))
        * smoothstep(0.0, 0.075, probability - h.x);
    if snow {
        // A tumbling flake alternates between its shaded edge and its broad,
        // scattering face. Some catch the sky above the darker snowpack.
        // Scale the incident light, so they still go dark at night.
        let face = 0.5 + 0.5 * cos(2.0 * twist + 6.2831853 * h.z);
        let glint = smoothstep(0.62, 0.98, face);
        let backlit = max(0.0, dot(point / dist, sun));
        let scatter = 0.68 + 0.54 * h.z + 1.32 * face + 2.55 * glint;
        let flake = al * scatter * (1.0 + 0.58 * pow(backlit, 6.0));
        let size = mix(0.0026, 0.0092, h.y * h.y) * (0.72 + 0.28 * face) * select(1.0, 0.67, close_snow);
        let width = clamp(size * px, 1.9, 12.0);
        let alpha = 0.96 * fade * min(1.0, 2.5 * size * px);
        let tail = velocity * min(0.014, size * 1.4 / max(length(velocity), 0.1));
        return quad(vertex, point - tail, point, width, 1.0, vec4<f32>(flake, alpha), fract(twist / 6.2831853));
    }
    let size = mix(0.00055, 0.00152, h.y);
    let width = clamp(size * px, 0.94, 2.5);
    let alpha = fade * (0.215 + 0.285 * h.z) * min(1.0, size * px * 4.3);
    let travel = velocity * (0.007 + 0.009 * h.y);
    return quad(vertex, point - travel * 0.5, point + travel * 0.5, width, 0.0, vec4<f32>(light * 1.7, alpha), h.y);
}

// The cloud is translucent only along the part of the ray in front of this bolt.
// The depth and resolved buffers have different resolutions. The latter carries
// transmittance, the former the distance of the trace used for reprojection.
fn strike_visibility(col: texture_2d<f32>, depth: texture_2d<f32>, pos: vec2<f32>, div: f32, dist: f32) -> f32 {
    let p = pos / div;
    let q = vec2<i32>(p / select(1.0, 2.0, quarter()));
    let cloud_d = textureLoad(depth, min(q, vec2<i32>(textureDimensions(depth)) - 1), 0).r;
    let tr = textureSampleLevel(col, clamp_smp, p / vec2<f32>(textureDimensions(col)), 0.0).a;
    let thickness = max(90.0, 0.08 * cloud_d);
    return mix(1.0, clamp(tr, 0.0, 1.0), smoothstep(cloud_d - thickness, cloud_d + thickness, dist));
}

@fragment
fn weather_fragment(in: WeatherVertex) -> @location(0) vec4<f32> {
    let p = in.position.xy;
    let dist = in.info.y;
    let ray = (cv.sphere_from_world * vec4<f32>(ray_dir(solid_uv(p)), 0.0)).xyz;
    let ground = weather_depth(scene_dist(solid_uv(p), depth_at(vec2<i32>(p))), ray);
    if dist >= ground {
        discard;
    }
    let axial = max(0.0, abs(in.uv.y) - in.info.z);
    let r = length(vec2<f32>(in.uv.x, axial));
    if r >= 1.0 {
        discard;
    }
    if in.info.x > 1.5 {
        var vis = strike_visibility(far_clouds, far_distance, p, cs.params.x, dist);
        if cv.lod.z > 0.0 {
            vis *= strike_visibility(near_clouds, near_distance, p, cv.lod.w, dist);
        }
        // The history contains everything down to the terrain. For a channel
        // under the deck that would include kilometres of rain BEHIND the bolt.
        // Evaluate extinction only up to the visible point, fading into the
        // resolved volume as the channel enters the base.
        if cv.giant.x < 0.5 && cv.cam2.y < cv.cam2.z && dist < 65000.0 {
            let h = length(cv.cam.xyz + ray * dist) - cv.cam.w;
            let exposed = (1.0 - smoothstep(-80.0, 340.0, h - cv.cam2.z))
                * (1.0 - smoothstep(40000.0, 65000.0, dist));
            if exposed > 0.0 {
                let sun = normalize((cv.sphere_from_world * vec4<f32>(cv.sun_dir.xyz, 0.0)).xyz);
                let li = rain_layer();
                var extinction = 0.000037;
                for (var j = 0; j < 3; j++) {
                    let point = cv.cam.xyz + ray * (dist * (f32(j) + 0.5) / 3.0);
                    let alt = length(point) - cv.cam.w;
                    if cv.fx.x > 0.5 && li >= 0 {
                        extinction += precip_at(point, alt, li, sun).x * (0.17 / 3.0);
                    }
                    let air = textureSampleLevel(fx_tex, clamp_smp, point, 0.0);
                    let above = max(alt - cv.surface_phase.w, 0.0);
                    extinction += (cv.fx.z * air.r * 0.0028 * exp(-above / 115.0)
                        + cv.fx.w * air.g * 0.0005 * exp(-above / 2100.0)) / 3.0;
                }
                vis = mix(vis, exp(-dist * extinction), exposed);
            }
        }
        let bloom = 0.65 * exp(-r * 4.6);
        let core = 9.4 * exp(-r * r * 108.0);
        // Short joint caps hide cracks without stacking bright dots at each bend.
        let falloff = 1.0 - smoothstep(0.02, 0.31, axial);
        let col = in.color.rgb * vis * falloff * (core * vec3<f32>(1.20, 1.13, 1.0) + bloom * vec3<f32>(0.73, 0.69, 1.0));
        return vec4<f32>(col, 1.0);
    }
    var alpha = in.color.a * (1.0 - smoothstep(0.1, 1.0, r));
    if in.info.x > 0.5 {
        let a = atan2(in.uv.y, in.uv.x) + in.info.w * 6.2831853;
        let edge = 0.85 + 0.11 * cos(6.0 * a) + 0.04 * sin(3.0 * a);
        alpha = in.color.a * (1.0 - smoothstep(0.32, edge, r));
    } else {
        let along = 0.5 + 0.5 * in.uv.y / (1.0 + in.info.z);
        alpha *= smoothstep(0.0, 0.6, along) * (1.0 - smoothstep(0.86, 1.0, along));
    }
    alpha *= smoothstep(0.0, 0.035, ground - dist);
    return vec4<f32>(in.color.rgb * alpha, 1.0 - alpha);
}
