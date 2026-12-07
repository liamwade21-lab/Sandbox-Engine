// The draw maps (architecture-throw.md B9; `throw/surface/draw.rs` says what they hold). OURS, not one of US's kernels:
// after a collision's jobs, its target's tile is turned into what the ground's shader (`planet.wesl`) reads, with US's
// per-pixel maths of `SRP/Planet` (rendering-surface.md §5.6, §5.9-§5.11) done once per texel. The tile is resampled
// (bilinear, wrapping in longitude) to the draw maps' size, the largest tile's, so it is copied texel for texel when it
// is that size. Texel (i, j) lies at u = i / w, v = j / h (`mapping.rs`).

import super::blackbody::{ramp_uv, blackbody_emission, bloom_prefilter};

struct DrawConstants {
    // xy the tile's first texel in the atlas, zw its size.
    tile: vec4<u32>,
    // xy the draw maps' size, z 1 when this pass takes the start copy.
    map: vec4<u32>,
    // x the elevation range now (m), y the sea level (m), z the lapse rate (K / m).
    surface: vec4<f32>,
    // Water's `_PhaseTemps`.
    phase_temps: vec4<f32>,
    // xy the crater's weight ramp (m), zw the heat's (K).
    weight: vec4<f32>,
    // x the solids' bloom share, y US's bloom threshold, z its knee, w the glow's scale (1; 0 under the dev command
    // `throw surface glow off`, to see the ground under it).
    glow: vec4<f32>,
    // US's snow colour (linear).
    snow: vec4<f32>,
}

@group(0) @binding(0) var<uniform> k: DrawConstants;
@group(0) @binding(1) var datamap: texture_2d<f32>;
@group(0) @binding(2) var accumulated: texture_2d<f32>;
@group(0) @binding(3) var phase_colors: texture_2d_array<f32>;
@group(0) @binding(4) var ramp: texture_2d<f32>;
@group(0) @binding(5) var molten: texture_2d<f32>;
@group(0) @binding(6) var smp: sampler;
// x the start's sea-level temperature (K), y its crater depth (m), z the weight so far.
@group(0) @binding(7) var start: texture_storage_2d<rgba32float, read_write>;
// x the displacement from the start (m, up), yzw the glow; the last row each pole's mean (x 0 south, 1 north).
@group(0) @binding(8) var state: texture_storage_2d<rgba16float, write>;
// 0: the liquid's transmittance (rgb), the wet mask (a); 1: the liquid's light (rgb), the weight (a); 2: ice and
// snow, colour (rgb) and cover (a).
@group(0) @binding(9) var look: texture_storage_2d_array<rgba8unorm, write>;

// One atlas texel of the tile (x wrapping, y clamped).
fn tile_texel(tex: texture_2d<f32>, x: i32, y: i32) -> vec4<f32> {
    let w = i32(k.tile.z);
    let h = i32(k.tile.w);
    let xx = ((x % w) + w) % w;
    let yy = clamp(y, 0, h - 1);
    return textureLoad(tex, vec2<i32>(i32(k.tile.x) + xx, i32(k.tile.y) + yy), 0);
}

fn tile_layer(x: i32, y: i32, layer: i32) -> vec4<f32> {
    let w = i32(k.tile.z);
    let h = i32(k.tile.w);
    let xx = ((x % w) + w) % w;
    let yy = clamp(y, 0, h - 1);
    return textureLoad(phase_colors, vec2<i32>(i32(k.tile.x) + xx, i32(k.tile.y) + yy), layer, 0);
}

// Where draw texel (i, j) falls in the tile: its first texel and the bilinear weights (0 when the sizes agree, so the
// copy is exact).
struct Spot {
    p: vec2<i32>,
    f: vec2<f32>,
}

fn spot(i: u32, j: u32) -> Spot {
    let c = vec2<f32>(f32(i) * f32(k.tile.z) / f32(k.map.x), f32(j) * f32(k.tile.w) / f32(k.map.y));
    let p = floor(c);
    return Spot(vec2<i32>(p), c - p);
}

fn bilerp(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, f: vec2<f32>) -> vec4<f32> {
    if f.x == 0.0 && f.y == 0.0 {
        return a;
    }
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

fn sample_tile(tex: texture_2d<f32>, s: Spot) -> vec4<f32> {
    return bilerp(tile_texel(tex, s.p.x, s.p.y), tile_texel(tex, s.p.x + 1, s.p.y), tile_texel(tex, s.p.x, s.p.y + 1), tile_texel(tex, s.p.x + 1, s.p.y + 1), s.f);
}

fn sample_layer(s: Spot, layer: i32) -> vec4<f32> {
    return bilerp(tile_layer(s.p.x, s.p.y, layer), tile_layer(s.p.x + 1, s.p.y, layer), tile_layer(s.p.x, s.p.y + 1, layer), tile_layer(s.p.x + 1, s.p.y + 1, layer), s.f);
}

// `ss` of rendering-surface.md.
fn ss(t: f32) -> f32 {
    return t * t * (3.0 - 2.0 * t);
}

// US's hand-written sRGB decode (rendering-surface.md §5.9).
fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let hi = exp2(2.4 * log2(max(abs((c + 0.055) * 0.94786733), vec3<f32>(0.0))));
    return select(hi, c * 0.07739938, c <= vec3<f32>(0.04045));
}

// The state texel (displacement, glow) of draw texel (i, j).
fn state_of(d: vec4<f32>, s0: vec4<f32>, noise: vec4<f32>) -> vec4<f32> {
    let er = k.surface.x;
    let disp = -(d.z * er - s0.y);
    // §5.6: the texel's temperature, the lapse taken at half (the ground's height is the tile's: d.y, seeded from SE's).
    let elev = d.y - d.z;
    let t = d.x - max(elev * er - k.surface.y, 0.0) * (k.surface.z * 0.5);
    // §5.11 with EnhanceSurfaceDetail's noise (`_NoiseScalars.w` 1) and HDRP Planet's variance 0.15.
    let nbb = clamp(elev + noise.r, 0.0, 1.0);
    let tp = t * mix(0.85, 1.15, nbb);
    let c = textureSampleLevel(ramp, smp, ramp_uv(tp), 0.0).rgb;
    var e = blackbody_emission(c, vec4<f32>(0.0), -1.0, tp);
    // The solids' share of US's bloom (`fragments.wesl`'s, `tune::SOLID_GLOW_EXTRA`).
    e += k.glow.x * bloom_prefilter(e, k.glow.y, k.glow.z);
    return vec4<f32>(disp, e * k.glow.w);
}

// The molten noise at draw texel (i, j), read at the texel's own size (US reads it per pixel at the mesh's uv).
fn noise_at(i: u32, j: u32) -> vec4<f32> {
    let uv = vec2<f32>(f32(i) / f32(k.map.x), f32(j) / f32(k.map.y));
    let lod = max(log2(f32(textureDimensions(molten).x) / f32(k.map.x)), 0.0);
    return textureSampleLevel(molten, smp, uv, lod);
}

@compute @workgroup_size(8, 8, 1)
fn fill(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= k.map.x || id.y >= k.map.y {
        return;
    }
    let s = spot(id.x, id.y);
    let d = sample_tile(datamap, s);
    let acc = sample_tile(accumulated, s);
    let er = k.surface.x;
    let at = vec2<i32>(id.xy);
    var s0 = textureLoad(start, at);
    var weight = 0.0;
    if k.map.z == 1u {
        s0 = vec4<f32>(d.x, d.z * er, 0.0, 0.0);
    } else {
        let dz = abs(d.z * er - s0.y);
        let heat = d.x - s0.x;
        weight = max(s0.z, max(smoothstep(k.weight.x, k.weight.y, dz), smoothstep(k.weight.z, k.weight.w, heat)));
        s0.z = weight;
    }
    textureStore(start, at, s0);
    let noise = noise_at(id.x, id.y);
    textureStore(state, at, state_of(d, s0, noise));

    // §5.9, liquid (`_CustomWater` 0: its colour and back-scatter distance are the phase colours'; low-res
    // coastlines: the tile's own heights are the ground's here).
    let pc1 = sample_layer(s, 1);
    let depth = pc1.a * 25.5;
    let lin = max(srgb_to_linear(pc1.rgb), vec3<f32>(0.000001));
    let tm = min(exp2(log2(lin) / max(depth, 1e-6)), vec3<f32>(1.0));
    let deep = exp2(depth * log2(lin));
    let wm = select(0.0, 1.0, acc.x > 0.0);
    let dw = max(acc.x * er, 0.0) * wm;
    let e1 = exp(-dw * (vec3<f32>(1.0) - tm));
    let fr = clamp(dw / max(depth, 1e-6), 0.0, 1.0);
    let e2 = exp(-min(depth, dw) * (vec3<f32>(1.0) - tm));
    let m = pow(mix(e2, deep, fr), vec3<f32>(0.7)) * fr;
    // §5.10, ice (the solid phase's colour, `_UseIce` 1) then snow (US's colour, water's phase temperatures), composed
    // into one layer: lerp(lerp(a, ic, ia), sc, sa) = lerp(a, c, cover).
    let pc0 = sample_layer(s, 0);
    let elev = d.y - d.z;
    let t = d.x - max(elev * er - k.surface.y, 0.0) * (k.surface.z * 0.5);
    let ia = clamp(clamp(noise.b * 0.0039000001 + 0.0001, 0.0, 1.0) * acc.z * er, 0.0, 1.0);
    let ic = (0.5 * (noise.b - 1.0) + 1.0) * pc0.rgb;
    let pt = k.phase_temps;
    // (A body without air has `_PhaseTemps` 0: US's 0 / 0 saturates to 1, any snow shows.)
    var sf = 1.0;
    if pt.x != pt.y {
        sf = ss(clamp((t - pt.y) / (pt.x - pt.y), 0.0, 1.0));
    }
    let sa = min(sf * clamp(acc.w, 0.0, 1.0), 1.0);
    let sc = (0.5 * (noise.b - 1.0) + 1.0) * k.snow.rgb;
    let cover = 1.0 - (1.0 - ia) * (1.0 - sa);
    let cc = select(vec3<f32>(0.0), (ic * ia * (1.0 - sa) + sc * sa) / max(cover, 1e-6), cover > 0.0);
    textureStore(look, at, 0, vec4<f32>(e1, wm));
    textureStore(look, at, 1, vec4<f32>(m, weight));
    textureStore(look, at, 2, vec4<f32>(cc, cover));
}

var<workgroup> pole_sum: array<vec4<f32>, 256>;

// Each pole's mean of the state map (displacement, glow): the south pole's row 0, the north's last tile row (one row
// short of the pole; the ground interpolates from it to the mean), into the state map's last row.
@compute @workgroup_size(256, 1, 1)
fn poles(@builtin(local_invocation_index) li: u32) {
    let w = k.map.x;
    let h = k.map.y;
    for (var pole = 0u; pole < 2u; pole++) {
        let j = select(0u, h - 1u, pole == 1u);
        var sum = vec4<f32>(0.0);
        for (var i = li; i < w; i += 256u) {
            let s = spot(i, j);
            let d = sample_tile(datamap, s);
            sum += state_of(d, textureLoad(start, vec2<i32>(i32(i), i32(j))), noise_at(i, j));
        }
        pole_sum[li] = sum;
        workgroupBarrier();
        for (var n = 128u; n > 0u; n >>= 1u) {
            if li < n {
                pole_sum[li] += pole_sum[li + n];
            }
            workgroupBarrier();
        }
        if li == 0u {
            textureStore(state, vec2<i32>(i32(pole), i32(h)), pole_sum[0] / f32(w));
        }
        workgroupBarrier();
    }
}
