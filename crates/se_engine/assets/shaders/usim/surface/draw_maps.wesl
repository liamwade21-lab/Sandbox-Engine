// The draw maps (architecture-throw.md B9; `throw/surface/draw.rs` says what they hold). OURS, not one of US's kernels:
// after a collision's jobs, its target's tile is turned into what the ground's shader (`planet.wesl`) reads, with US's
// per-pixel maths of `SRP/Planet` (rendering-surface.md §5.6, §5.9-§5.11) done once per texel. The tile is resampled
// (bilinear, wrapping in longitude) to the draw maps' size, the largest tile's, so it is copied texel for texel when it
// is that size. Texel (i, j) lies at u = i / w, v = j / h (`mapping.rs`).

import super::blackbody::ramp_uv;

struct DrawConstants {
    // xy the tile's first texel in the atlas, zw its size.
    tile: vec4<u32>,
    // xy the draw maps' size, z 1 when this pass takes the start copy, w the set's index (its place in `extent`).
    map: vec4<u32>,
    // x the elevation range now (m), y the sea level (m), z the lapse rate (K / m), w the elevation range when the start
    // was taken (m: the dent is in the start's metres, so a merge that rescales the range keeps it to the drawn scale).
    surface: vec4<f32>,
    // Water's `_PhaseTemps`.
    phase_temps: vec4<f32>,
    // xy the crater's weight ramp (m), zw the heat's (K).
    weight: vec4<f32>,
    // x the glow's storage scale (`draw::GLOW_STORE`: half floats keep a dim glow), y the temperature of the body's
    // star (K), z 0, w 1 (0 under the dev command `throw surface glow off`, to see the ground under it).
    glow: vec4<f32>,
    // The glow's knee (`tune::GLOW_KNEE_K`, `GLOW_STEP`, `GLOW_MAX`): x the temperature (K), y what each doubling of the
    // physical brightness above it adds (of the knee's brightness), z the most (times the knee's); w 0.
    knee: vec4<f32>,
    // US's snow colour (linear).
    snow: vec4<f32>,
    // US's habitability ranges (rendering-surface.md §5.8, §5.12, Realistic): the vegetation's temperature (K) and gas
    // pressure (Pa), a settlement's; each (x, y) the cold or thin side, (z, w) the hot or dense side.
    veg_t: vec4<f32>,
    veg_p: vec4<f32>,
    city_t: vec4<f32>,
    city_p: vec4<f32>,
    // xy: ground dug or filled by this much (m) starts to take what stands on it, by this much all of it (ours); z 1 when
    // `water` is the tile's water slot (0: water has no slot, and `water` is the datamap, not read); w the drawn dent's
    // smoothing radius (texels, `drawn_dent`).
    dug: vec4<f32>,
}

@group(0) @binding(0) var<uniform> k: DrawConstants;
@group(0) @binding(1) var datamap: texture_2d<f32>;
@group(0) @binding(2) var accumulated: texture_2d<f32>;
@group(0) @binding(3) var phase_colors: texture_2d_array<f32>;
@group(0) @binding(4) var ramp: texture_2d<f32>;
@group(0) @binding(5) var molten: texture_2d<f32>;
@group(0) @binding(6) var smp: sampler;
// x the start's sea-level temperature (K), y its crater depth (m), z the weight so far, w the texel's temperature now
// (K, §5.6: the CPU copy's).
@group(0) @binding(7) var start: texture_storage_2d<rgba32float, read_write>;
// x the displacement from the start (m, up), yzw the glow; the last row each pole's mean (x 0 south, 1 north).
@group(0) @binding(8) var state: texture_storage_2d<rgba16float, write>;
// 0: the liquid's transmittance (rgb), the wet mask (a); 1: the liquid's light (rgb), the weight (a); 2: ice and
// snow, colour (rgb) and cover (a); 3: what still stands, x the vegetation's share, y a settlement's, z how much of
// SE's sea is drawn (all of it 1: untouched, or wet by the simulation's liquid; 0 where the simulation dried it).
@group(0) @binding(9) var look: texture_storage_2d_array<rgba8unorm, write>;
// Per set (2 a set, at `map.w`): the largest dent up and down the tile has held since its start (m, f32 bits), for the
// ground's culling bounds (terrain.rs `pad_dented_bounds`, through the CPU copy). Cleared when the start is taken.
@group(0) @binding(10) var<storage, read_write> extent: array<atomic<u32>>;
// The tile's water slot's material map (x its liquid height / ER): SE's sea shows where the ground changed only where
// the simulation holds liquid WATER (a melt of rock is a liquid on the tile too: US's look draws it, our sea not).
@group(0) @binding(11) var water: texture_2d<f32>;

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

// §5.6: the texel's temperature (K), the lapse taken at half (the ground's height is the tile's: d.y, seeded from SE's).
fn temperature_of(d: vec4<f32>) -> f32 {
    let elev = d.y - d.z;
    return d.x - max(elev * k.surface.x - k.surface.y, 0.0) * (k.surface.z * 0.5);
}

// The dent from the start (m, up) in the start's metres (the elevation range then, `surface.w`).
fn dent_of(d: vec4<f32>, s0: vec4<f32>) -> f32 {
    return -(d.z * k.surface.w - s0.y);
}

// US's `ss(sat((x - a) / (b - a)))` of a range's two sides multiplied (rendering-surface.md §5.8, §5.12): 1 inside
// (y, z), 0 outside (x, w). Ported as US writes it, in bar and degrees Celsius.
fn habitable(x: f32, range: vec4<f32>) -> f32 {
    return ss(clamp((x - range.w) / (range.z - range.w), 0.0, 1.0)) * ss(clamp((x - range.x) / (range.y - range.x), 0.0, 1.0));
}

// What still stands at a texel (look layer 3): x the vegetation's share (§5.8: temperature and pressure, under the
// liquid none, as US lays the liquid over it), y a settlement's (§5.12, `_CityLightsMode` 0: temperature, pressure,
// no liquid), each faded in from 1 by the weight (untouched ground keeps SE's own), and both taken where the ground was
// dug or filled by more than `dug` (ours: US's vegetation is a colour on the ground, ours stands on SE's ground).
fn alive_of(t: f32, pressure_pa: f32, wm: f32, dent: f32, weight: f32) -> vec2<f32> {
    let p_bar = pressure_pa * 0.00001;
    let tc = t - 273.15;
    let veg = habitable(tc, k.veg_t - vec4<f32>(273.15)) * habitable(p_bar, k.veg_p * 0.00001) * (1.0 - wm);
    let city = min(habitable(tc, k.city_t - vec4<f32>(273.15)), 1.0) * min(habitable(p_bar, k.city_p * 0.00001), 1.0) * (1.0 - wm);
    let kept = 1.0 - smoothstep(k.dug.x, k.dug.y, abs(dent));
    return vec2<f32>(mix(1.0, veg, weight), mix(1.0, city, weight)) * kept;
}

// SE's own blackbody brightness (planet.wesl `thermal_emission`, SE's planet.glsl THERM): the luminance of ground at
// `t` against the surface of its star at `ts` (Planck's law at 610, 550 and 465 nm, as SE weighs it).
fn planck_luminance(t: f32, ts: f32) -> f32 {
    if t < 1.0 {
        return 0.0;
    }
    let c = vec3<f32>(23587.0, 26160.0, 30942.0);
    let ratio = exp(c * (1.0 / ts - 1.0 / t)) * (1.0 - exp(-c / ts)) / (1.0 - exp(-c / t));
    return dot(ratio, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The glow of ground at `tp` (ours, architecture-throw.md B9, P8d; the ONE function that turns a temperature into
// emitted light: the ground and the gas giants' decks read what it writes): US's colour (its ramp,
// rendering-surface.md §5.11) at SE's brightness for ground that hot, so a hit planet and SE's lava worlds agree, up to
// the knee (`k.knee`); above it each doubling of that brightness adds only `k.knee.y` of the knee's, up to `k.knee.z`
// times it (hotter is still brighter and whiter, and a floor of thousands of K never whites the view out; US's own
// filter gets no brighter above 866 K at all). In the star's surface radiance times `k.glow.x` (planet.wesl turns it
// into its light's units as `thermal_emission` does).
fn glow_of(c: vec3<f32>, tp: f32) -> vec3<f32> {
    let y = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    if y < 1e-6 {
        return vec3<f32>(0.0);
    }
    var l = planck_luminance(tp, k.glow.y);
    let lk = planck_luminance(k.knee.x, k.glow.y);
    if l > lk && lk > 0.0 {
        l = lk * min(1.0 + k.knee.y * log2(l / lk), k.knee.z);
    }
    return min(c / y * l * k.glow.x, vec3<f32>(60000.0));
}

// The dent of draw texel (i, j) (wrapping round, the rows clamped): the tile now against the start.
fn dent_at_texel(i: i32, j: i32) -> f32 {
    let w = i32(k.map.x);
    let ii = ((i % w) + w) % w;
    let jj = clamp(j, 0, i32(k.map.y) - 1);
    return dent_of(sample_tile(datamap, spot(u32(ii), u32(jj))), textureLoad(start, vec2<i32>(ii, jj)));
}

// The dent the ground is drawn with at draw texel (i, j) (`raw` its own; `touched`: the collision changed it). OURS,
// not US's (architecture-throw.md B9, P8d), presentation only: the median of the (2r + 1)² texels round it, r =
// `k.dug.w` (`draw::SMOOTH_TEXELS`, at most 2). US's ImpactArea pulls a crater's depth to a later impact's own at that
// impact's centre (`Z = m + exp(-100 (dh + m)²)(1 - s1)(-dh - m)`, FR on T2.2), so ejecta falling into a deep crater
// leave single texels up to a kilometre proud of its floor; the median takes them out and keeps the rim's edge. Every
// reader (the ground, the scatter, the CPU copy) reads this; the simulation's tile is never changed.
fn drawn_dent(i: u32, j: u32, raw: f32, touched: bool) -> f32 {
    let r = min(i32(k.dug.w), 2);
    if !touched || r < 1 {
        return raw;
    }
    var v: array<f32, 25>;
    var n = 0;
    for (var dy = -r; dy <= r; dy++) {
        for (var dx = -r; dx <= r; dx++) {
            let x = dent_at_texel(i32(i) + dx, i32(j) + dy);
            var m = n;
            while m > 0 && v[m - 1] > x {
                v[m] = v[m - 1];
                m--;
            }
            v[m] = x;
            n++;
        }
    }
    return v[n / 2];
}

// The state texel (displacement `disp`, glow) of draw texel (i, j); the glow is times the texel's `weight` (0 where
// the collision changed nothing: the decks read it so, and the ground's pixel weight is already in it).
fn state_of(d: vec4<f32>, disp: f32, weight: f32, noise: vec4<f32>) -> vec4<f32> {
    let elev = d.y - d.z;
    let t = temperature_of(d);
    // §5.11 with EnhanceSurfaceDetail's noise (`_NoiseScalars.w` 1) and HDRP Planet's variance 0.15.
    let nbb = clamp(elev + noise.r, 0.0, 1.0);
    let tp = t * mix(0.85, 1.15, nbb);
    let c = textureSampleLevel(ramp, smp, ramp_uv(tp), 0.0).rgb;
    return vec4<f32>(disp, glow_of(c, tp) * (k.glow.w * weight));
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
    let t = temperature_of(d);
    var s0 = textureLoad(start, at);
    var weight = 0.0;
    if k.map.z == 1u {
        s0 = vec4<f32>(d.x, d.z * k.surface.w, 0.0, t);
    } else {
        let dz = abs(dent_of(d, s0));
        let heat = d.x - s0.x;
        weight = max(s0.z, max(smoothstep(k.weight.x, k.weight.y, dz), smoothstep(k.weight.z, k.weight.w, heat)));
        s0.z = weight;
        s0.w = t;
        // (Only where the ground moved: a handful of atomics a crater's texel, none elsewhere.)
        if dz > k.weight.x {
            let dn = dent_of(d, s0);
            atomicMax(&extent[k.map.w * 2u + select(1u, 0u, dn > 0.0)], bitcast<u32>(abs(dn)));
        }
    }
    textureStore(start, at, s0);
    let noise = noise_at(id.x, id.y);
    let dent = drawn_dent(id.x, id.y, dent_of(d, s0), weight > 0.0);
    textureStore(state, at, state_of(d, dent, weight, noise));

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
    // (Where the collision changed the ground the simulation's liquid water says where SE's sea is: wet, drawn; dry or
    // molten rock, not.)
    var sea = wm;
    if k.dug.z > 0.5 {
        sea = select(0.0, 1.0, sample_tile(water, s).x > 0.0);
    }
    textureStore(look, at, 3, vec4<f32>(alive_of(t, acc.y, wm, dent, weight), mix(1.0, sea, weight), 0.0));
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
            let d = sample_tile(datamap, spot(i, j));
            let s0 = textureLoad(start, vec2<i32>(i32(i), i32(j)));
            sum += state_of(d, drawn_dent(i, j, dent_of(d, s0), s0.z > 0.0), s0.z, noise_at(i, j));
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
