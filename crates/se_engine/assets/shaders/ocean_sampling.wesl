// Single local sampling path for water vertices, immersed terrain and
// the optional GPU to CPU comparison. Texture coordinates are metres in
// the active tangent frame. The shadow and the wave field use the same datum.
import super::ocean_common::{breaker, principal, WAKE_TRACK, TRACK_METRES};

struct SeaWindow {
    spans: vec4<f32>,
    coast_map: vec4<f32>,
    adjust: vec4<f32>,
    scale: vec4<f32>,
    hs: f32,
    detail: f32,
    breaking: vec2<f32>,
}

// A grid texel carries both elevation and its two physical derivatives.
// Reconstruct a Hermite curve along x, then y. Interpolate the transverse
// derivatives across each row, which reproduces a bilinear saddle exactly.
fn hermite(a: f32, b: f32, da: f32, db: f32, x: f32, scale: f32) -> vec2<f32> {
    let q = x * (1.0 - x);
    let h = mix(a, b, x * x * (3.0 - 2.0 * x)) + q * scale * mix(da, -db, x);
    let slope = mix(da, db, x) + q * (6.0 * (b - a) / scale - 3.0 * (da + db));
    return vec2<f32>(h, slope);
}

fn curved(field: texture_2d_array<f32>, xy: vec2<f32>, layer: i32, span: f32) -> vec4<f32> {
    let size = f32(textureDimensions(field).x);
    let scale = span / size;
    let cell = xy / scale + (size * 0.5 - 0.5);
    let f = fract(cell);
    let p = vec2<i32>(floor(cell));
    let a = textureLoad(field, p, layer, 0);
    let b = textureLoad(field, p + vec2<i32>(1, 0), layer, 0);
    let c = textureLoad(field, p + vec2<i32>(0, 1), layer, 0);
    let d = textureLoad(field, p + vec2<i32>(1, 1), layer, 0);
    let ab = hermite(a.x, b.x, a.y, b.y, f.x, scale);
    let cd = hermite(c.x, d.x, c.y, d.y, f.x, scale);
    let u = mix(a.zw, b.zw, f.x);
    let v = mix(c.zw, d.zw, f.x);
    let y = hermite(ab.x, cd.x, u.x, v.x, f.y, scale);
    let dx = mix(ab.y, cd.y, f.y * f.y * (3.0 - 2.0 * f.y))
        + f.y * (1.0 - f.y) * mix(b.z - a.z, c.z - d.z, f.y);
    return vec4<f32>(y.x, dx, y.y, mix(u.y, v.y, f.y));
}

// Light and foam integrate whole cells. Surface position also uses the
// endpoint derivatives so it moves continuously through each cell.
// The caller clips every lookup inside 0.49 of the window.
fn read_level(field: texture_2d_array<f32>, smp: sampler, p: vec2<f32>, layer: i32, span: f32,
    exact: bool) -> vec4<f32> {
    if exact { return curved(field, p, layer, span); }
    return textureSampleLevel(field, smp, p / span + 0.5, layer, 0.0);
}

fn sample_band(field: texture_2d_array<f32>, smp: sampler, p: vec2<f32>, layer: i32, span: f32) -> vec4<f32> {
    let radius = max(abs(p.x), abs(p.y)) / span;
    if radius >= 0.49 { return vec4<f32>(0.0); }
    return read_level(field, smp, p, layer, span, layer < 2) * (1.0 - smoothstep(0.34, 0.49, radius));
}

// Four windows, all evaluating the same packet. The smallest resolves the
// finger of water at a footstep. The next still resolves the shoulders
// of a swept wake from a chase camera. Sample two levels only in overlap.
fn pressure_field(field: texture_2d_array<f32>, smp: sampler, p: vec2<f32>,
    limits: vec2<f32>, bay: f32, exact: bool) -> vec4<f32> {
    let r = max(abs(p.x), abs(p.y));
    if r < 0.49 * limits.x {
        let a = read_level(field, smp, p, 4, limits.x, exact);
        let t = smoothstep(0.36, 0.49, r / limits.x);
        if t == 0.0 { return a; }
        return mix(a, read_level(field, smp, p, WAKE_TRACK, TRACK_METRES, exact), t);
    }
    if r < 0.49 * TRACK_METRES {
        let a = read_level(field, smp, p, WAKE_TRACK, TRACK_METRES, exact);
        let t = smoothstep(0.40, 0.49, r / TRACK_METRES);
        if t == 0.0 { return a; }
        return mix(a, read_level(field, smp, p, 8, bay, exact), t);
    }
    if r < 0.49 * bay {
        let a = read_level(field, smp, p, 8, bay, exact);
        let t = smoothstep(0.36, 0.49, r / bay);
        if t == 0.0 { return a; }
        return mix(a, read_level(field, smp, p, 5, limits.y, exact), t);
    }
    if r >= 0.49 * limits.y { return vec4<f32>(0.0); }
    let weight = 1.0 - smoothstep(0.34, 0.49, r / limits.y);
    return read_level(field, smp, p, 5, limits.y, exact) * weight;
}

// Shore solver in ocean/coast.rs. Its moving metre cells carry the
// free surface, foam fraction, beach wetness, and the overlap weight.
fn sample_shore(field: texture_2d_array<f32>, smp: sampler, t: vec4<f32>, p: vec2<f32>) -> vec4<f32> {
    if dot(t.zw, t.zw) < 1e-10 { return vec4<f32>(0.0); }
    let side = inverseSqrt(dot(t.zw, t.zw));
    let cell = side * (t.xy + vec2<f32>(t.z * p.x - t.w * p.y, t.w * p.x + t.z * p.y));
    if min(cell.x, cell.y) < 0.5 || max(cell.x, cell.y) >= side - 0.5 { return vec4<f32>(0.0); }
    return cubic_shore(field, smp, cell, side, vec2<f32>(0.0));
}

fn cubic_shore(field: texture_2d_array<f32>, smp: sampler, coord: vec2<f32>, side: f32, offset: vec2<f32>) -> vec4<f32> {
    let cell = coord + offset;
    // Positive cubic B-spline. Pair adjacent weights so four bilinear
    // samples reconstruct the sixteen cell contributions. The same
    // partition of unity is used at the hull and camera in coast.rs.
    let size = vec2<f32>(textureDimensions(field));
    if min(coord.x, coord.y) < 1.5 || max(coord.x, coord.y) >= side - 1.5 {
        return textureSampleLevel(field, smp, cell / size, 6, 0.0);
    }
    let uv = cell - 0.5;
    let t1 = fract(uv);
    let t0 = 1.0 - t1;
    let a = t0 * t0 * t0 / 6.0;
    let b = t1 * t1 * t1 / 6.0;
    let lo = a + (4.0 - 6.0 * t1 * t1 + 18.0 * b) / 6.0;
    let hi = 1.0 - lo;
    let l = (floor(uv) + 0.5 - a / lo) / size;
    let h = (floor(uv) + 1.5 + b / hi) / size;
    let aa = textureSampleLevel(field, smp, l, 6, 0.0);
    let ab = textureSampleLevel(field, smp, vec2<f32>(h.x, l.y), 6, 0.0);
    let ba = textureSampleLevel(field, smp, vec2<f32>(l.x, h.y), 6, 0.0);
    let bb = textureSampleLevel(field, smp, h, 6, 0.0);
    return mix(mix(aa, ab, hi.x), mix(ba, bb, hi.x), hi.y);
}

fn sample_sea(field: texture_2d_array<f32>, smp: sampler, chart: SeaWindow,
    p: vec2<f32>, bottom: f32, level: f32) -> vec4<f32> {
    return sample_sea_filtered(field, smp, chart, p, bottom, level, 0.0);
}

// Filter only the gradients of the shorter geometric waves. Buoyancy,
// shoaling, pressure and the coast solution keep their full resolution.
fn sample_sea_filtered(field: texture_2d_array<f32>, smp: sampler, chart: SeaWindow,
    p: vec2<f32>, bottom: f32, level: f32, blur: f32) -> vec4<f32> {
    let shore = sample_shore(field, smp, chart.coast_map, p);
    var coastal = vec3<f32>(0.0);
    if shore.w > 0.0 {
        let t = chart.coast_map;
        let side = inverseSqrt(dot(t.zw, t.zw));
        let cell = side * (t.xy + vec2<f32>(t.z * p.x - t.w * p.y, t.w * p.x + t.z * p.y));
        coastal = cubic_shore(field, smp, cell, side, vec2<f32>(0.0, side)).xyz;
    }
    var f = vec4<f32>(0.0);
    if shore.w < 1.0 || coastal.z > 0.0 {
        let chop = sample_band(field, smp, p, 1, chart.spans.y);
        f = sample_band(field, smp, p, 0, chart.spans.x) + vec4<f32>(chop.x, chop.yz * (1.0 - blur), chop.w);
        let moment = sample_band(field, smp, p, 13, chart.spans.x).xy + sample_band(field, smp, p, 14, chart.spans.y).xy;
        let compression = principal(f.w, moment);
        let factor = breaker(level - bottom, chart.hs, chart.scale.x, f.x, compression, chart.breaking);
        f = vec4<f32>(f.xyz * factor.x, factor.y);
    }
    if shore.w > 0.0 {
        // Keep incoming breaker foam on connected, wet cells even
        // after the local flow fully replaces height and slope.
        let froth = max(shore.y, coastal.z * f.w);
        f = mix(f, vec4<f32>(shore.x, coastal.xy, froth), shore.w);
    }
    if chart.scale.w > 0.0 {
        let pulse = pressure_field(field, smp, p, chart.adjust.zw, chart.spans.y, true);
        f = vec4<f32>(f.xyz + pulse.xyz, f.w + (1.0 - f.w) * pulse.w);
    }
    return vec4<f32>(level, 0.0, 0.0, 0.0) + f * chart.detail;
}
