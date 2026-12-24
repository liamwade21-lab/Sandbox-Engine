// One frame in the tangent plane of the active liquid body. ocean/gpu.rs.
// The four scales are finite windows on the same continuous spherical field.
struct OceanFrame {
    key: vec4<f32>,
    east: vec4<f32>,
    north: vec4<f32>,
    flow: vec4<f32>,
    wind: vec4<f32>,
    capillary: vec4<f32>,
    breaking: vec4<f32>,
    scale: vec4<f32>,
    optical: vec4<f32>,
    extinction: vec4<f32>,
    scatter: vec4<f32>,
    spans: vec4<f32>,
    adjust: vec4<f32>,
    origin: vec4<f32>,
    coast_map: vec4<f32>,
    previous: vec4<f32>,
    drift: vec4<f32>,
    ice_origin: vec4<f32>,
    frost: vec4<f32>,
    slab: vec4<f32>,
    memory: vec4<f32>,
    up: vec4<f32>,
    lens: vec4<f32>,
    axis_x: vec4<f32>,
    axis_y: vec4<f32>,
    light: vec4<f32>,
    irradiance: vec4<f32>,
    tide: vec4<f32>,
    potential: array<vec4<f32>, 2>,  // tide tensor. w = upper shore (m), local mesh detail
    currents: array<vec4<f32>, 81>,
    outer: vec4<f32>,
    lattice: vec4<f32>,
    bound: array<vec4<f32>, 32>,
    curve: array<vec4<f32>, 40>,
    variance: vec4<f32>,
    photons: vec4<f32>,
    beam: vec4<f32>,
    caps: vec4<f32>,
    spume: vec4<f32>,
    horizon: vec4<f32>,
    orbital: array<vec4<f32>, 160>,
    modes: array<vec4<f32>, 224>,
    rings: array<vec4<f32>, 48>,
    jets: array<vec4<f32>, 48>,
    froth: array<vec4<f32>, 48>,
    leads: array<vec4<f32>, 8>,
    rocking: array<vec4<f32>, 8>,
    views: array<vec4<f32>, 24>,   // key and tide tensor for each distant ocean
    beach: array<vec4<f32>, 3>,    // wetting parameters and eight high water estimates
};

// Shared ray test for the ground, transparent interface and volume.
// Signed clearance on a shallow dome, and distance to the glass.
// Resolve the tiny short waves at the individual waterline samples
// relative to the same centre. Larger waves already tilt the whole port.
fn port_hit(h: f32, port: vec4<f32>, ray: vec3<f32>, cosine: f32, uv: vec2<f32>,
    axis_x: vec3<f32>, axis_y: vec3<f32>, grids: texture_2d_array<f32>, smp: sampler,
    spans: vec2<f32>) -> vec2<f32> {
    if port.w < 0.0001 { return vec2<f32>(h, 0.0); }
    let distance = port.w / max(0.51, 0.16 + 0.84 * cosine);
    var level = h + distance * dot(ray, port.xyz);
    if abs(level) < 0.042 {
        let end = uv + distance * vec2<f32>(dot(ray, axis_x), dot(ray, axis_y));
        let a = textureSampleLevel(grids, smp, uv / spans.x + 0.5, 2, 0.0).x;
        let b = textureSampleLevel(grids, smp, end / spans.x + 0.5, 2, 0.0).x;
        let c = textureSampleLevel(grids, smp, uv / spans.y + 0.5, 3, 0.0).x;
        let d = textureSampleLevel(grids, smp, end / spans.y + 0.5, 3, 0.0).x;
        let dz = clamp((b - a) * 0.52 + (d - c) * 0.82, -0.014, 0.014);
        level -= dz * (1.0 - smoothstep(0.014, 0.042, abs(level)));
    }
    return vec2<f32>(level, distance);
}

// Layer 16 is filled by the otherwise idle seventh workgroup plane.
const WAKE_TRACK: i32 = 16;
const CAP_LAYER: i32 = 17;
const SPUME_LAYER: i32 = 18;
const TRACK_METRES: f32 = 84.0;

// Air into a dielectric. Work with eta * cos(theta_t) and average
// the two reflected powers. This includes the minimum in the
// parallel polarisation near the Brewster angle for each liquid.
fn surface_return(eta: f32, mu: f32) -> f32 {
    let eta2 = eta * eta;
    let t = sqrt(max(0.0, eta2 - 1.0 + mu * mu));
    let a = vec2<f32>(mu, eta2 * mu);
    let r = (a - t) / max(vec2<f32>(0.0001), a + t);
    return 0.5 * dot(r, r);
}

// Effective incidence for sky reflection. Fit to the Fresnel integral
// over the visible Gaussian slopes (docs/ocean-rendering.md). Project
// the unresolved variance along the eye azimuth. The projected area
// weight favours facets turned towards us at grazing angles.
fn visible_return(eta: f32, mu: f32, v: vec3<f32>, up: vec3<f32>, moment: vec4<f32>) -> f32 {
    let view = v - up * dot(v, up);
    let spread = length(moment.xyz);
    let along = dot(view, moment.xyz);
    let d = 2.0 * along * along / max(1e-7, dot(view, view) * spread) - spread;
    let s = sqrt(clamp(moment.w, 0.0, 0.26) * (1.0 + d));
    let p = mu / max(1.0e-6, mu + s);
    let r = eta - 1.34;
    let k = 0.77064 + s * (-1.23856 + 0.58591 * s)
        + mu * (-1.68728 - 2.74856 * mu + 3.17868 * s)
        + 1.08859 * p * (1.0 - p) + 0.0352 * d + r * (0.19399 - 0.27748 * r);
    let argument = mu * mu + s * s * (1.0 - mu * mu) * k;
    return surface_return(eta, sqrt(clamp(argument, 0.0, 1.0)));
}

// (height, slope x, slope y, local compression)
fn wave_mode(m: vec4<f32>, xy: vec2<f32>) -> vec4<f32> {
    let phase = m.z + dot(xy, m.xy);
    let s = sin(phase);
    let c = cos(phase);
    let ak = m.w * length(m.xy);
    let q = min(ak * 0.65, 0.09);
    return vec4<f32>(m.w * (c + q * (2.0 * c * c - 1.0)), -m.xy * (m.w * s * (1.0 + 4.0 * q * c)), ak * c);
}

// Largest eigenvalue of the summed horizontal compression tensor.
// See Spectrum::at. Both bands are added before the nonlinear operation.
fn principal(trace: f32, deviator: vec2<f32>) -> f32 {
    return 0.5 * (trace + length(deviator));
}

// Pressure from one mobile contact or impact. The leading rim carries
// displaced water away from the collapsing cavity. The foam outlives it.
fn wave_packet(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, xy: vec2<f32>) -> vec4<f32> {
    let delta = xy - a.xy;
    var offset = delta;
    var gradient = vec2<f32>(0.0);
    var lobe = 1.0;
    if b.z < 0.0 {
        let along = dot(delta, b.xy);
        let ramp = min(c.y * 0.92, -0.47 * b.z);
        if along < b.z - ramp || along > ramp { return vec4<f32>(0.0); }
        offset -= b.xy * along;
        let d = min(-along, along - b.z);
        let u = clamp(0.5 + d * (0.5 / ramp), 0.0, 1.0);
        lobe = u * u * (3.0 - 2.0 * u);
        gradient = b.xy * (3.0 * u * (1.0 - u) / ramp) * select(1.0, -1.0, -along < along - b.z);
    }
    let r = length(offset);
    if r > a.w + 4.0 * a.z { return vec4<f32>(0.0); }
    // See Pulse::at. Regularise both the direction at the origin and
    // the radial derivative on the centre line of a swept wake.
    let sigma2 = (0.65 * c.y) * (0.65 * c.y);
    let dir = offset / max(1e-7, r);
    if b.z > 0.0 {
        let t = min(r * r / sigma2, 1.0);
        let inv = inverseSqrt(r * r + 0.5 * sigma2 * (1.0 - t) * (1.0 - t));
        let axis = offset * inv;
        let front = max(0.0, dot(axis, b.xy));
        lobe = 1.0 - b.z * front * front;
        gradient = (-2.0 * b.z * front * inv) * (b.xy - t * front * axis);
    }
    let inner = min(r / (0.32 * c.y), 1.0);
    let x = (r * inner * (2.0 - inner) - a.w) / a.z;
    let rim = exp(-x * x);
    let hole = exp(-r * r / sigma2);
    let annulus = 1.0 - 2.0 * x * x + c.w;
    let h = rim * annulus - c.z * hole;
    let grad = -2.0 * x * (annulus + 2.0) * rim;
    let strength = b.w * lobe;
    let slope = strength * (grad * inner * (4.0 - 3.0 * inner) / a.z + 2.0 * c.z * r * hole / sigma2);
    let churn = select(0.16 * abs(c.z), 0.67, b.z < 0.0);
    let foam = clamp(lobe * c.x * (rim + churn * hole), 0.0, 1.0);
    return vec4<f32>(strength * h, dir * slope + gradient * (b.w * h), foam);
}

// The group velocity correction and depth limited breaker in spectrum.rs.
fn breaker(depth: f32, hs: f32, wavelength: f32, h: f32, crest: f32, stats: vec2<f32>) -> vec2<f32> {
    let kd = clamp(6.2831855 * max(depth, 0.01) / max(wavelength, 0.1), 0.01, 12.0);
    let flux = (1.0 + 2.0 * kd / sinh(2.0 * kd)) * sqrt(tanh(kd));
    let amplify = inverseSqrt(max(flux, 0.28));
    let limit = 0.73 * max(depth, 0.0);
    let collapse = smoothstep(0.50, 1.22, hs * amplify / max(limit, 0.08));
    let swash = min(0.12 + hs * 0.21, 1.3);
    let gain = min(amplify, (limit + swash) / max(hs, 0.01)) * smoothstep(-swash, 0.05, depth);
    let spill = smoothstep(-0.12, 0.88, h / max(hs, 0.02) * 2.8 + crest * 1.8);
    let shore = collapse * (0.08 + 0.84 * spill) * smoothstep(-swash, 0.015, depth);
    let cap = smoothstep(stats.y - 0.32, stats.y + 0.57, crest / max(stats.x, 0.02));
    let foam = min(1.0, shore + cap) * smoothstep(0.025, 0.28, hs);
    return vec2<f32>(gain, foam);
}

// Receiver depths in metres down from the liquid surface. Each channel
// stores excess flux over a flat surface, along the refracted solar ray.
const LIGHT_DEPTHS: vec4<f32> = vec4<f32>(0.85, 2.1, 4.8, 11.0);

fn light_flux(field: texture_2d_array<f32>, smp: sampler, map: vec4<f32>, span: f32,
    xy: vec2<f32>, depth: f32) -> f32 {
    if map.w <= 0.0 || depth <= 0.0 || depth >= 26.0 { return 0.0; }
    let uv = (xy - map.xy) / max(0.1, span);
    let edge = max(abs(uv.x), abs(uv.y));
    if edge >= 0.475 { return 0.0; }
    let st = (uv + 0.5) * map.z / vec2<f32>(textureDimensions(field));
    let energy = textureSampleLevel(field, smp, st, 11, 0.0);
    let t = clamp((depth - LIGHT_DEPTHS.xyz) / (LIGHT_DEPTHS.yzw - LIGHT_DEPTHS.xyz),
        vec3<f32>(0.0), vec3<f32>(1.0));
    let levels = mix(energy.xyz, energy.yzw, t);
    let flux = select(select(levels.z, levels.y, depth < LIGHT_DEPTHS.z), levels.x, depth < LIGHT_DEPTHS.y);
    let weight = (1.0 - smoothstep(0.32, 0.475, edge)) * smoothstep(0.0, LIGHT_DEPTHS.x, depth)
        * (1.0 - smoothstep(6.0, 26.0, depth));
    return flux * map.w * weight;
}
