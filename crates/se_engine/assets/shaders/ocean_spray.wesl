// One instance per batch of spray. Each particle is a closed
// form trajectory from the original impact, with no simulation texture or
// frame history. The vertices use metres relative to the current camera.
import bevy_render::view::View;

const PARTICLES: u32 = 192;
const TAU: f32 = 6.28318530718;

struct Emitter {
    origin: vec4<f32>,
    up: vec4<f32>,
    along: vec4<f32>,
    launch: vec4<f32>,
    kind: vec4<f32>,
}

struct SprayFrame {
    sun: vec4<f32>,
    light: vec4<f32>,
    wind: vec4<f32>,
    liquid: vec4<f32>,
    extinction: vec4<f32>,
    cells: vec4<f32>,
    axis_x: vec4<f32>,
    axis_y: vec4<f32>,
    axis_z: vec4<f32>,
    surface: vec4<f32>,
    emitters: array<Emitter, 208>,
    batches: array<vec4<f32>, 304>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> spray: SprayFrame;
@if(MSAA) @group(0) @binding(2) var scene_depth: texture_depth_multisampled_2d;
@if(NO_MSAA) @group(0) @binding(2) var scene_depth: texture_depth_2d;

struct Particle {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(3) @interpolate(flat) stretch: f32,
    @location(2) grain: vec4<f32>, // style, phase, age, soft depth
}

fn hash(x: u32) -> u32 {
    var n = (x ^ (x >> 16u)) * 0x7feb352du;
    n = (n ^ (n >> 15u)) * 0x846ca68bu;
    return n ^ (n >> 16u);
}

fn random_pair(n: u32) -> vec2<f32> {
    let h = hash(n);
    return vec2<f32>(f32(h & 65535u), f32(h >> 16u)) / 65536.0;
}

fn corner(vi: u32) -> vec2<f32> {
    let k = vi % 6u;
    return vec2<f32>(select(-1.0, 1.0, k == 1u || k == 2u || k == 4u),
                     select(-1.0, 1.0, k == 2u || k == 4u || k == 5u));
}

// For acceleration a and drag k, displacement v * phi + (a + wind*k) * chi.
// The small-argument branch tends continuously to the vacuum parabola.
fn flight(k: f32, t: f32) -> vec2<f32> {
    let x = k * t;
    if x < 0.04 {
        return vec2<f32>(t * (1.0 - x * (0.5 - x / 6.0)), t * t * (0.5 - x * (1.0 / 6.0 - x / 24.0)));
    }
    let phi = (1.0 - exp(-x)) / k;
    return vec2<f32>(phi, (t - phi) / k);
}

// A large splash is a connected crown first, then ligaments and droplets.
// The drops follow the same seeded ejecta lanes as the dissolving sheets.
// See Deegan et al., https://public.websites.umich.edu/~rddeegan/PDF/CrownSplash.pdf
struct Parcel {
    offset: vec3<f32>,
    velocity: vec3<f32>,
    drag: f32,
}

fn advance(p: Parcel, t: f32, up: vec3<f32>) -> Parcel {
    let f = flight(p.drag, t);
    let accel = spray.wind.xyz * p.drag - up * spray.wind.w;
    let r = p.offset + p.velocity * f.x + accel * f.y;
    let v = p.velocity * (1.0 - p.drag * f.x) + accel * f.x;
    return Parcel(r, v, p.drag);
}

fn tangent(e: Emitter, theta: f32) -> vec3<f32> {
    return e.along.xyz * cos(theta) + cross(e.up.xyz, e.along.xyz) * sin(theta);
}

// The same 24 directions are used by the lower curtain, the finer tendrils
// growing from it, and the clusters of faster droplets escaping the lip.
fn rim(e: Emitter, seed: u32, lane: u32, turn: f32) -> Parcel {
    let r = random_pair(seed + 23u * lane + 751u);
    let s = random_pair(seed + 23u * lane + 752u);
    // A varying angular stretch collects a few neighbouring fingers
    // into larger lobes. No two opposite sectors are constrained to line up.
    let u = (f32(lane) + 0.90 * (r.x - 0.5)) * (TAU / 24.0) + turn;
    let angle = u + 0.14 * sin(3.0 * u + turn) + 0.058 * sin(5.0 * u - turn);
    let radial = tangent(e, angle);
    let oblique = e.along.w * dot(radial, e.along.xyz);
    let fold = 0.5 + 0.25 * sin(angle * 3.0 + turn) + 0.25 * sin(angle * 7.0 - turn);
    let lift = (0.34 + 0.51 * fold + 0.39 * r.y) * (1.0 + 0.34 * oblique);
    let outwards = 0.34 + 0.47 * s.x + 0.24 * (1.0 - fold);
    let v = e.up.xyz * lift + radial * outwards + e.along.xyz * (0.42 * e.along.w);
    let start = e.up.w * (radial * (0.72 + 0.16 * s.y) + e.up.xyz * 0.14);
    return Parcel(start, v * e.launch.x, spray.liquid.x * (0.11 + 0.16 * s.y));
}

// The collapse jet has a common core. Its outer veins separate near the
// tip and feed secondary arcs rather than detaching as intact blobs.
fn jet(e: Emitter, seed: u32, lane: u32, turn: f32) -> Parcel {
    let h = random_pair(seed + 353u + 7u * lane);
    let radial = tangent(e, turn + f32(lane) * 2.39996);
    let spread = select(0.065 + 0.17 * h.y, 0.016 + 0.062 * h.y, lane < 6u);
    let rise = (1.19 - 0.36 * h.x) * (0.67 + 0.33 * e.kind.z);
    let bend = e.along.xyz * (0.10 * e.along.w) + tangent(e, turn) * 0.047;
    let v = e.up.xyz * rise + radial * spread + bend;
    return Parcel(radial * (e.up.w * 0.033), v * e.launch.x, spray.liquid.x * (0.10 + 0.07 * h.y));
}

// Suspend illuminated mineral grains and floc in advecting body cells.
// Each cell retains its seed across camera travel. For spontaneous boiling
// use a larger cell, test its intersection with the sea and lift a parcel
// of condensed vapour instead of showing 'steam' in the liquid or vacuum.
fn suspension(vi: u32, block: u32) -> Particle {
    var out: Particle;
    out.clip = vec4<f32>(2.0, 2.0, 0.5, 1.0);
    let id = block * PARTICLES + vi / 6u;
    let ijk = vec3<i32>(i32(id % 24u), i32((id / 24u) % 24u), i32(id / 576u)) - 12;
    let mist = spray.axis_z.w > 0.0;
    let dx = select(0.5, 4.0, mist);
    let q = spray.cells.xyz / dx;
    let key = vec3<u32>(vec3<i32>(floor(q)) + ijk) & vec3<u32>(select(2047u, 255u, mist));
    let seed = hash((key.x * 741457u) ^ (key.y * 1597334677u) ^ (key.z * 3812015801u));
    let a = random_pair(seed);
    let b = random_pair(seed + 331u);
    let c = random_pair(seed + 794u);
    let centre = (vec3<f32>(ijk) + vec3<f32>(a.xy, b.x) - fract(q)) * dx;
    let up = spray.surface.xyz;
    var pos = spray.axis_x.xyz * centre.x + spray.axis_y.xyz * centre.y + spray.axis_z.xyz * centre.z;
    let elevation = dot(up, pos) + spray.surface.w;
    let t = spray.axis_x.w;
    let j = TAU * (c.x + t * (floor(b.y * 5.0) + 2.0) / 32.0);
    var radius = 0.0;
    var opacity = 0.0;
    var rgb = spray.light.xyz;
    var style = 0.0;
    if mist {
        if abs(elevation) > dx * 0.5 || length(centre) > 42.0 { return out; }
        let age = fract(0.25 * t + c.x);
        let life = smoothstep(0.0, 0.21, age) * (1.0 - smoothstep(0.48, 1.0, age));
        let lift = clamp(sqrt(spray.wind.w / 9.81), 0.24, 2.0) * (1.1 + 2.7 * b.y);
        pos += up * (0.18 - elevation + age * lift)
            + spray.wind.xyz * (0.29 * age * age) + spray.axis_x.xyz * (0.45 * sin(j));
        radius = (0.54 + 1.45 * age) * (0.87 + c.y);
        opacity = spray.axis_z.w * (0.13 + 0.27 * c.y) * life * (1.0 - smoothstep(26.0, 42.0, length(centre)));
        rgb *= 0.65 + 0.46 * max(dot(normalize(pos), spray.sun.xyz), 0.0);
        style = 2.0;
    } else {
        let concentration = spray.axis_y.w;
        if c.y > 0.17 + 0.79 * concentration { return out; }
        // Irregular orbital stirring at several frequencies. Each phase
        // finishes an integer number of turns on the 4096 second clock.
        pos += 0.036 * (spray.axis_z.xyz * sin(j) + spray.axis_x.xyz * cos(0.75 * j) + up * sin(0.5 * j));
        let dist = length(pos);
        if dist < 0.13 || dist > 5.35 || dot(up, pos) + spray.liquid.z > 0.34 { return out; }
        let path = dist + max(0.0, -spray.liquid.z - dot(up, pos));
        let light = max(0.0, dot(pos, spray.sun.xyz) / dist);
        rgb *= vec3<f32>(0.45, 0.69, 0.72) * (0.25 + 0.74 * b.y + 2.0 * pow(light, 5.0));
        rgb *= exp(-spray.extinction.xyz * path);
        radius = (0.00093 + 0.0041 * b.y * b.y) * (0.85 + 0.49 * concentration);
        opacity = sqrt(concentration) * (0.18 + 0.47 * b.y) * (1.0 - smoothstep(3.6, 5.35, dist))
            * smoothstep(0.13, 0.66, dist);
    }
    let clip = view.clip_from_world * vec4<f32>(pos, 1.0);
    if clip.w <= 0.039 || opacity < 0.001 { return out; }
    let pixel_r = 2.0 * clip.w / max(1.0, view.main_pass_viewport.w * view.clip_from_view[1][1]);
    let resolved = max(radius, 0.86 * pixel_r);
    opacity *= (radius * radius) / (resolved * resolved);
    let xy = corner(vi);
    let delta = xy * resolved * vec2<f32>(view.clip_from_view[0][0], view.clip_from_view[1][1]);
    out.clip = vec4<f32>(clip.xy + delta, clip.w * 0.5, clip.w);
    out.uv = xy;
    out.stretch = 1.0;
    out.colour = vec4<f32>(rgb, opacity);
    out.grain = vec4<f32>(style, c.x * 72.0, j, max(0.015, radius * 0.8));
    return out;
}

// At a steep, converging front the finite-volume surface supplies a
// crest line, its speed across the beach and the measured height to fall.
// Integrate a continuous strip in the moving crest frame. The free end
// accelerates under gravity and releases spray where the lip lands.
fn breaker_tip(vi: u32, e: Emitter) -> Particle {
    var o: Particle;
    o.clip = vec4<f32>(2.0, 2.0, 0.5, 1.0);
    let above = smoothstep(-0.25, 0.04, spray.liquid.z);
    let load = e.launch.y * spray.light.w * above;
    if load < 0.002 { return o; }
    let uv = corner(vi);
    let id = vi / 6u;
    let time = e.origin.w;
    let phase = e.launch.w;
    let up = e.up.xyz;
    let axis = e.along.xyz;
    let side = cross(up, axis);
    let h = e.kind.z;
    let g = spray.wind.w;
    let reach = e.kind.w;
    let span = e.launch.z;
    let backlight = max(0.0, dot(normalize(e.origin.xyz + axis * 0.01), spray.sun.xyz));
    let lighting = spray.light.xyz * (0.82 + 0.54 * backlight * backlight * spray.sun.w);
    if id < 96u {
        let q = (vec2<f32>(f32(id % 12u), f32(id / 12u)) + 0.5 * (uv + 1.0)) / vec2<f32>(12.0, 8.0);
        let s = q.x * 2.0 - 1.0;
        // Neighbouring strips see the same continuous lobe field, even
        // after a camera shift. Vary the lip at both metre and cm scales.
        let a = phase + s * e.up.w;
        let jet = sin(a * 1.274 - time * 1.39) + 0.63 * sin(a * 3.545 + time * 1.15);
        let lobes = sin(a * 8.21 + time * 3.97) + 0.52 * sin(a * 13.57 - time * 5.22)
            + 0.27 * sin(a * 19.71 + time * 8.0);
        let t = q.y * span;
        let fan = 0.088 * sin(a * 4.31 + time * 3.62) + 0.072 * cos(a * 2.8 - time * 1.1);
        let arc = e.origin.xyz + side * (s * e.up.w + (e.along.w * 0.34 + fan * reach) * t)
            + axis * (t * reach * (0.94 + 0.081 * lobes + 0.12 * jet) - 0.09 * h)
            + up * ((e.launch.x * (0.94 + 0.25 * lobes + 0.19 * jet) - 0.5 * g * t) * t - 0.046 * h);
        let clip = view.clip_from_world * vec4<f32>(arc, 1.0);
        o.clip = vec4<f32>(clip.xy, 0.5 * clip.w, clip.w);
        let fog = exp(-spray.extinction.w * length(arc));
        // The airier pivot reflects more sky. Do not draw a solid edge
        // where the sheet folds almost parallel to the sight line.
        let fall = up * (e.launch.x * (0.94 + 0.25 * lobes + 0.19 * jet) - g * t);
        let tangent = axis * (reach * (0.94 + 0.081 * lobes + 0.12 * jet)) + fall;
        let sheet_n = normalize(cross(side, tangent));
        let face = abs(dot(sheet_n, normalize(arc + up * 1e-5)));
        let chalk = max(q.y, 0.92 * (1.0 - smoothstep(0.04, 0.37, face)));
        let tint = mix(vec3<f32>(0.25, 0.81, 0.87), vec3<f32>(1.05, 1.06, 1.04), chalk);
        o.uv = vec2<f32>(s, q.y);
        o.colour = vec4<f32>(tint * lighting, load * fog * (0.90 + 0.18 * jet) * (0.54 + 0.46 * sqrt(face)));
        o.grain = vec4<f32>(4.0, phase * 3.8, time * 2.46 + 0.28 * jet, clamp(0.13 * h, 0.025, 0.19));
        o.stretch = e.up.w;
        return o;
    }
    let key = id * 7u + 38641u;
    let rnd = random_pair(key);
    let toss = random_pair(key + 1u);
    let far = random_pair(key + 2u);
    let mist = id > 169u;
    let foot = id >= 141u;
    let duration = 1.0 / (1.25 + 1.87 * toss.y);
    let life = fract(rnd.y + time / duration + phase * 0.275);
    let age = life * min(duration, 0.88 * span);
    let s = (2.0 * fract(rnd.x + 0.37 * sin(phase * 1.83 + 23.1 * toss.x)) - 1.0) * e.up.w;
    // The trailing droplets follow a ballistic path. Lighter fog
    // leaves that path faster as the local wind takes over.
    let fraction = select(0.12 + 0.33 * far.x, 0.78 + 0.17 * far.x, foot);
    let base = fraction * span;
    let y = (e.launch.x - 0.5 * g * base) * base;
    let start = side * (s + 0.34 * base * e.along.w) + axis * (base * reach) + up * y;
    let v = (up * (0.39 + 0.64 * toss.y) + axis * (0.07 + toss.x * 0.84)
        + side * (far.y - 0.5) * 0.62) * sqrt(g * h);
    let drop = advance(Parcel(start, v, spray.liquid.x * select(0.69, 2.8, mist)), age, up);
    let pos = e.origin.xyz + drop.offset;
    let clip = view.clip_from_world * vec4<f32>(pos, 1.0);
    if clip.w < 0.10 { return o; }
    let size = select(0.002 + 0.023 * far.y * far.y, 0.077 + 0.22 * far.y, mist) * sqrt(h);
    let radius = min(size * (0.59 + life), 0.102 * clip.w);
    let delta = uv * radius * vec2<f32>(view.clip_from_view[0][0], view.clip_from_view[1][1]);
    let opacity = load * smoothstep(0.0, 0.12, life) * (1.0 - smoothstep(0.35, 1.0, life))
        * select(0.87, 0.48, mist) * smoothstep(0.10, 0.46, clip.w);
    o.clip = vec4<f32>(clip.xy + delta, 0.5 * clip.w, clip.w);
    o.uv = uv;
    o.colour = vec4<f32>(lighting * (1.26 + 0.76 * toss.x), opacity);
    o.grain = vec4<f32>(select(0.0, 2.0, mist), rnd.y * 67.0, life, max(0.015, radius));
    o.stretch = 1.0;
    return o;
}

@vertex
fn vertex(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> Particle {
    let events = u32(spray.cells.w);
    if ii >= events { return suspension(vi, ii - events); }
    let batch = spray.batches[ii];
    let e = spray.emitters[u32(batch.x)];
    if e.kind.y > 1.5 { return breaker_tip(vi, e); }
    let group_id = u32(batch.y);
    let id = vi / 6u;
    let coarse = group_id == 0u;
    let crest = e.kind.y > 0.5;
    let wake = e.kind.x > 0.5;
    let crown = !crest && ((coarse && id < 48u) || group_id == 1u);
    let core = !crest && ((coarse && id >= 48u && id < 96u) || (group_id == 2u && id < 96u));
    let trail = e.kind.y < -0.5;
    let bubble = trail || (!crest && coarse && id >= PARTICLES - 32u);
    let mist = (crest && id < 44u) || (coarse && id >= 96u && id < 120u)
        || (group_id == 2u && id >= 96u) || (group_id > 2u && id < 6u);
    let submerged = 1.0 - smoothstep(-0.19, 0.11, spray.liquid.z);

    var o: Particle;
    o.clip = vec4<f32>(2.0, 2.0, 0.5, 1.0);
    if (bubble && submerged < 0.001) || (!bubble && submerged > 0.999)
        || (core && !trail && !wake && e.kind.z < 0.025) {
        return o;
    }
    let age = e.origin.w;
    let w = e.up.w;
    let v = e.launch.x;
    let g = spray.wind.w;
    let t0 = min(w / max(e.kind.w, 0.04), 0.32 * e.launch.z);
    let seed = hash(u32(e.launch.w) + 4711u);
    let key = seed + 3u * (id + group_id * PARTICLES);
    let a = random_pair(key);
    let b = random_pair(key + 1u);
    let d = random_pair(key + 2u);
    let up = e.up.xyz;
    let axis = e.along.xyz;
    let skew = e.along.w;
    let turn = TAU * random_pair(seed ^ 9173u).x;
    let radial = tangent(e, a.x * TAU + turn);
    let wave_time = age / max(t0, 0.001);
    let life = age / e.launch.z;
    var opacity = batch.z * e.launch.y * spray.light.w * (1.0 - smoothstep(0.62, 1.0, life));
    var rel = vec3<f32>(0.0);
    var streak = vec3<f32>(0.0);
    var radius = 0.0;
    var style = 0.0;
    var tint = 1.0;

    if trail {
        // A bubble starts when the moving front reaches it. Integrate the
        // same form drag and viscous loss as the CPU. Keep this expression
        // well conditioned in low viscosity liquids.
        let k = -e.kind.x;
        let tail = -e.kind.y - 1.0;
        let f = (f32(id) + a.x) / f32(PARTICLES);
        let x = f * e.along.w;
        let loss = exp(k * x);
        let phi = (loss - 1.0) / (k * v);
        let z = min(0.99999, k * tail * phi);
        var travel = phi * (1.0 + 0.5 * z);
        if z > 0.005 { travel = -log(1.0 - z) / (k * tail); }
        let t = age - travel;
        let span = e.launch.z * (0.38 + 0.62 * b.y);
        if t <= 0.0 || t >= span { return o; }
        let force = clamp((v + tail) / (v * loss) - tail / v, 0.0, 1.0);
        let spread = sqrt(force);
        let duration = t / span;
        let temp = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(axis.y) > 0.87);
        let u = normalize(cross(axis, temp));
        let n = cross(axis, u);
        let angle = TAU * a.y + 10.0 * f + 1.9 * sin(11.0 * t + turn);
        let sway = u * cos(angle) + n * sin(angle);
        let profile = w * (0.29 + 1.48 * spread) * (1.0 - exp(-87.0 * t));
        let rise = spray.liquid.y * (0.32 + 1.15 * d.y) * t;
        let off = sway * (profile * sqrt(b.x) * (1.0 + 3.5 * duration)) + up * rise;
        rel = axis * x + off;
        let depth = mix(e.kind.z, e.kind.w, f) - dot(off, up);
        radius = clamp(w * (0.070 + 0.27 * d.x * d.x) * (0.51 + 0.49 * spread), 0.0006, 0.013);
        radius *= 0.85 + 0.15 * sin(t * (35.0 + 20.0 * d.x) + angle);
        opacity *= submerged * smoothstep(0.0, 0.005, t) * (1.0 - smoothstep(0.27, 1.0, duration))
            * smoothstep(0.0, 2.0 * radius, depth) * (0.38 + 0.54 * spread);
        style = 3.0;
    } else if bubble {
        let t = age - 0.48 * t0 * d.y;
        if t <= 0.0 { return o; }
        let plunge = min(w * (0.18 + b.y * 1.28), v * 0.76 * t);
        let rise = spray.liquid.y * t * (0.35 + a.y);
        let depth = plunge - rise;
        let wobble = min(0.12, w * 0.13) * sin(t * (4.0 + 5.0 * d.x) + turn);
        rel = radial * (w * sqrt(b.x) * (0.17 + 0.43 * min(wave_time, 1.0)) + wobble)
            - up * depth + axis * (skew * plunge * 0.45);
        radius = clamp(0.005 + w * 0.013, 0.005, 0.096) * (0.32 + d.x * d.x);
        opacity *= submerged * smoothstep(0.0, radius * 2.5, depth) * (0.32 + b.y * 0.4);
        if wake { rel -= axis * (batch.w * d.x); }
        style = 3.0;
    } else if wake {
        // Subdivide the actual distance travelled since the previous
        // packet. Water farther back has had longer to rise and spread.
        let sign_side = select(-1.0, 1.0, (id & 1u) != 0u);
        let lateral = cross(up, axis) * sign_side;
        let rail = id < 32u;
        let spray_mist = id >= 32u && id < 72u;
        let station = f32((id / 2u) % 8u);
        let along = select(a.x, (station + 0.33 + 0.34 * a.x) / 8.0, rail);
        let t = age + along * e.kind.z;
        let f = t / t0;
        let back = axis * (batch.w * along + (a.y - 0.5) * max(0.0, 0.26 * w - batch.w));
        let froude = batch.w / max(0.001, e.kind.z * sqrt(g * w));
        let fast = smoothstep(3.0, 55.0, froude);
        let band = 0.91 * w + e.kind.w * t;
        // Fast close passes strip water from both moving shoulders. Each
        // shoulder has its own swell of ejecta rather than a symmetric rail.
        let curl = random_pair(seed + (id & 1u) * 27u + 103u);
        let cross_sea = sign_side * skew;
        let eddy = 0.69 + 0.43 * curl.y + 0.22 * sin(8.0 * along + TAU * curl.x);
        let drive = (1.0 + 0.94 * fast) * v * eddy * (1.0 + 0.54 * cross_sea);
        opacity *= (0.76 + 0.46 * cross_sea + 0.24 * curl.y);
        let rim_y = w * (0.14 + 0.24 * fast) * exp(-0.8 * f);
        if rail {
            let upper = id >= 16u;
            let base = lateral * (band * (0.50 + 0.65 * b.y + 0.15 * cross_sea)) - back + up * rim_y;
            let lateral_kick = (0.49 + 0.57 * b.x + 0.37 * fast) * drive;
            let lift = (0.64 + 0.83 * d.x) * drive;
            let begin = lateral * w * (0.62 + 0.28 * b.y) - back + up * rim_y;
            let initial = lateral * lateral_kick + up * lift - axis * (0.33 * a.y * drive);
            let arc = advance(Parcel(begin, initial, 0.29 * spray.liquid.x), t, up);
            let q = select(0.16 + 0.25 * a.y, 0.48 + 0.52 * b.y, upper);
            rel = mix(base, arc.offset, q);
            streak = (arc.offset - base) * 0.36 - axis * (batch.w * 0.078);
            radius = w * (0.18 + 0.13 * d.y + 0.09 * min(f, 1.0)) * select(1.0, 0.78, upper);
            opacity *= (0.36 + 0.22 * b.y) * smoothstep(-radius, radius, dot(arc.offset, up))
                * (1.0 - smoothstep(0.48, 1.28 + 0.34 * a.y, f));
            tint = select(0.80, 1.14, upper) + 0.23 * d.y;
            style = 1.0;
        } else {
            let offset = lateral * w * (0.19 + 0.93 * b.x) + up * rim_y - back;
            let launch = (lateral * (0.48 + a.y + 0.41 * fast) + up * (0.61 + 0.93 * d.y) - axis * (b.y * 0.45)) * drive;
            let k = spray.liquid.x * select(0.24 + b.y, 1.2 + 4.3 * b.y, spray_mist);
            let parcel = advance(Parcel(offset, launch, k), t, up);
            rel = parcel.offset;
            if spray_mist {
                radius = w * (0.19 + 0.19 * a.y + 0.27 * min(f, 1.0));
                opacity *= (0.22 + 0.16 * fast) * smoothstep(0.0, 0.3, spray.liquid.x);
                style = 2.0;
            } else {
                radius = min(0.055, 0.003 + w * (0.004 + 0.014 * d.x * d.x));
                streak = parcel.velocity * min(0.0055, t * 0.23);
                tint = 0.96 + 0.39 * b.y;
            }
            opacity *= smoothstep(-radius, radius, dot(rel, up));
        }
        opacity *= (1.0 - submerged) * smoothstep(0.0, 0.055, f);
    } else if crown || core {
        let pieces = select(8u, 2u, coarse && crown);
        let local = select(id, id - 48u, coarse && core);
        let lane = local / pieces;
        let q = (0.5 + f32(local % pieces)) / f32(pieces);
        let tau = random_pair(seed + lane * 71u + 491u);
        var foot = vec3<f32>(0.0);
        var tip = vec3<f32>(0.0);
        var bow = vec3<f32>(0.0);
        if crown {
            let decay = 1.0 - smoothstep(0.53 + 0.40 * tau.x, 1.32 + 0.82 * tau.y, wave_time);
            if decay <= 0.0 { return o; }
            let lane_start = rim(e, seed, lane, turn);
            let normal = normalize(lane_start.offset - up * dot(lane_start.offset, up));
            // Stay just inside the front of the actual displaced annulus.
            let front = 0.91 * w + age * e.kind.w;
            foot = normal * (front - w * (0.12 + 0.08 * tau.x));
            tip = advance(lane_start, age, up).offset;
            let lip = dot(tip, up);
            if lip <= 0.0 { return o; }
            bow = (up * (0.17 * lip) - normal * (0.14 * w)) * min(1.0, wave_time * 2.0);
            radius = w * select(0.073 - 0.045 * q, 0.26 - 0.13 * q, coarse);
            radius *= 0.82 + 0.45 * tau.y;
            opacity *= decay * select(0.69, 0.37, coarse)
                * smoothstep(0.0, 0.11, wave_time);
            tint = 0.70 + 0.49 * q + 0.31 * dot(normal, spray.sun.xyz);
        } else {
            let t = age - t0 * (0.88 + 0.38 * tau.x);
            if t <= 0.0 { return o; }
            // The apex separates before the base pinches off. Keep the
            // lower core connected as gravity turns the top back down.
            let decay = 1.0 - smoothstep(2.63 + 0.48 * tau.y, 4.02 + 0.58 * tau.x, wave_time + 0.66 * q);
            if decay <= 0.0 { return o; }
            let stem = jet(e, seed, lane + select(6u, 0u, coarse), turn);
            tip = advance(stem, t, up).offset;
            let height = dot(tip, up);
            if height <= 0.0 { return o; }
            foot = stem.offset - up * (0.08 * w);
            bow = -0.18 * (tip - up * height) + tangent(e, turn + tau.x) * (0.067 * min(height, w));
            // A thick, joined root narrows to a handful of white threads.
            let taper = 1.0 - q;
            radius = w * (0.058 + 0.095 * taper + 0.195 * taper * taper)
                * select(0.63, 1.0, coarse) * (0.80 + 0.38 * tau.y);
            let breakup = 1.0 - 0.46 * smoothstep(0.51, 1.0, q) * (0.46 + a.x);
            opacity *= decay * e.kind.z * select(0.44, 0.64, coarse) * smoothstep(0.0, 0.29 * w, height) * breakup;
            tint = 0.59 + 0.64 * q + 0.20 * tau.x;
        }
        // Position and tangent on the same quadratic. Adjacent segments
        // overlap, including when a lobe is seen from directly overhead.
        rel = mix(foot, tip, q) + 4.0 * bow * q * (1.0 - q);
        streak = (tip - foot + 4.0 * bow * (1.0 - 2.0 * q)) * (0.84 / f32(pieces));
        if core {
            // Radial convergence tapers the returning water into a jet.
            // Scatter its base over the collapsing cavity and break up the
            // tip first, leaving the thinner drops to complete their arcs.
            let root = normalize(foot - up * dot(foot, up)) * w * (0.47 + 0.29 * tau.x) * exp(-9.0 * q);
            rel += root + radial * (0.37 * radius * q);
            streak -= root * (6.0 / f32(pieces));
        }
        opacity *= 1.0 - submerged;
        style = 1.0;
    } else {
        let lane = u32(a.x * 24.0);
        let secondary = !crest && b.x < 0.34 * e.kind.z;
        let low = b.x > 0.87;
        let f = a.y * a.y;
        var start = rim(e, seed, lane, turn);
        var delay = t0 * 0.31 * d.x * d.x;
        if secondary {
            start = jet(e, seed, lane % 18u, turn);
            delay = t0 * (0.87 + 1.32 * d.x);
            if b.y < 0.21 {
                // Return spray where the jet plunges back into the sea.
                delay = t0 * (2.64 + 1.41 * d.x);
                start.offset = radial * (w * (0.26 + 0.34 * a.y));
                start.velocity = v * (radial * (0.18 + 0.31 * a.y) + up * (0.13 + 0.40 * d.y));
            }
        }
        if crest {
            // Lay a short, broken lip across the wind. Neighbouring
            // droplets leave together. Fine drops subsequently accelerate
            // downwind while heavier drops arc back into the sea.
            let lobe = random_pair(seed + 719u * lane);
            let crosswind = cross(up, axis);
            let u = (f32(lane) + 0.32 * b.x + 0.68 * lobe.x) / 24.0 - 0.5;
            let dip = 1.0 - 2.3 * u * u;
            let puff = (lobe.y - 0.5) * 0.66;
            delay = t0 * (0.07 + 0.33 * lobe.x + 0.14 * d.y);
            start.offset = w * (crosswind * (u * 3.1) + up * (0.032 + 0.085 * dip) + axis * (0.35 * puff + 0.08 * d.x));
            start.velocity = v * (axis * (0.47 + 0.48 * a.y) + radial * 0.19
                + up * ((0.61 + 0.47 * d.x + 0.32 * skew + puff) * dip));
            opacity *= (0.60 + 1.02 * skew) * dip;
        }
        if mist {
            // A cloud is torn from the moving crest or jet, not emitted
            // from one static point at the centre of the splash.
            let tear = t0 * (0.035 + b.y * select(0.89, 0.62, crest));
            delay += tear;
            let t = age - delay;
            if t <= 0.0 { return o; }
            var spraylet = advance(start, tear, up);
            spraylet.velocity = 0.46 * spraylet.velocity + v * radial * (d.y - 0.5) * 0.37;
            spraylet.drag = (1.7 + 5.8 * d.x) * spray.liquid.x;
            let fxy = flight(spraylet.drag, t);
            rel = spraylet.offset + spraylet.velocity * fxy.x
                + (spraylet.drag * spray.wind.xyz - up * (g * 0.43)) * fxy.y;
            let billow = t / t0;
            radius = w * (0.13 + 0.28 * d.y + 0.28 * min(1.4, billow));
            opacity *= (1.0 - submerged) * smoothstep(0.0, 0.24, spray.liquid.x)
                * smoothstep(0.0, 0.16, billow) * (1.0 - smoothstep(0.38, 1.46 + d.y, billow))
                * smoothstep(-radius * 0.43, radius * 0.26, dot(rel, up)) * select(0.104, 0.079, coarse);
            if crest {
                // Shear stretches the fine droplets into thin streamers,
                // almost parallel to the wind as they leave the launch arc.
                let gust = (1.0 - exp(-spraylet.drag * t)) * spray.wind.xyz;
                let eddy = (cross(up, axis) * (d.x - 0.5) + up * (b.x - 0.5))
                    * (0.24 * length(gust));
                streak = (gust + eddy + spraylet.velocity * 0.47) * min(0.024 + 0.041 * a.y, t * 0.39);
                rel += eddy * min(0.18, 0.31 * t);
                radius *= 0.22 + 0.125 * skew + 0.093 * d.y;
                opacity *= 1.51 + 2.56 * skew;
                tint = 1.54 + 0.68 * d.y;
            }
            style = select(2.0, 2.25, crest);
        } else {
            if age <= delay { return o; }
            let spread = random_pair(key ^ 35533u);
            if !crest {
                start.offset += (radial * (spread.x - 0.5) + up * (spread.y - 0.5)) * w * select(0.27, 0.12, secondary);
            }
            if low && !crest {
                // The low skirt sheds fast spray. Its leading edge is
                // dispersed by the throwing lobe and local air drag.
                let flare = 0.72 + 0.31 * sin(5.0 * a.x * TAU + turn);
                let scatter = tangent(e, 5.2 * spread.y);
                start.velocity = v * (radial * (0.63 + 0.93 * d.y * flare) + up * (0.17 + 0.55 * a.y)
                    + axis * (skew * 0.58) + scatter * 0.20);
            } else {
                // Small differential launch angles keep each finger grouped
                // before drag sorts the cloud by droplet size.
                let jitter = tangent(e, TAU * d.y);
                start.velocity *= 0.68 + 0.58 * b.y;
                start.velocity += v * (jitter * (0.06 + 0.28 * f) + up * (0.24 * spread.y - 0.08));
            }
            let t = age - delay;
            start.drag = spray.liquid.x * (0.12 + 1.06 * f + 0.19 * spread.x);
            var drop = advance(start, t, up);
            let h = dot(drop.offset, up);
            let vy = dot(drop.velocity, up);
            radius = min(0.053, 0.0022 + w * (0.0018 + 0.007 * spread.x * spread.x));
            radius *= select(1.05, 1.55, coarse);
            if h < 0.0 && vy < -0.1 {
                // A short, local second splash from a returning drop.
                // Backtrack the last few centimetres to the impact point.
                let since = h / vy;
                let bounce = min(0.23 * abs(vy), 0.22 * v) * (0.42 + 0.58 * d.x);
                let duration = min(2.0 * bounce / g, 0.61 * t0);
                if since >= duration { return o; }
                let foot = drop.offset - since * drop.velocity;
                drop.velocity = (up + 0.64 * tangent(e, 17.0 * a.y)) * bounce;
                drop.offset = foot + since * (drop.velocity - up * (0.5 * g * since));
                drop.velocity -= up * (g * since);
                opacity *= 0.68 * (1.0 - smoothstep(0.32 * duration, duration, since));
                radius *= 1.26;
            }
            rel = drop.offset;
            streak = drop.velocity * min(0.0032 + 0.0031 * spread.y, t * 0.23);
            tint = 0.70 + 0.48 * d.y;
            opacity *= (1.0 - submerged) * smoothstep(0.0, min(0.04, t0 * 0.11), t)
                * select(0.75, 0.86, coarse) * smoothstep(-radius, radius, dot(rel, up));
        }
    }
    let pos = e.origin.xyz + rel;
    let clip = view.clip_from_world * vec4<f32>(pos, 1.0);
    if clip.w <= 0.04 || opacity < 0.001 { return o; }
    let right = view.world_from_view[0].xyz;
    let top = view.world_from_view[1].xyz;
    let along_ray = dot(streak, -view.world_from_view[2].xyz);
    let projected = streak - pos * (along_ray / clip.w);
    let xy = vec2<f32>(dot(projected, right), dot(projected, top));
    let span = length(xy);
    let dir = select(vec2<f32>(0.0, 1.0), xy / max(span, 1e-6), span > 1e-5);
    let px = 2.0 * clip.w / max(1.0, view.main_pass_viewport.w * view.clip_from_view[1][1]);
    let half_width = max(radius, px * 0.70);
    let extent = min(half_width + span, min(0.19 * clip.w, 12.0 * half_width));
    // Dissolve both subpixel emitters and particles passing through the lens.
    opacity *= sqrt(min(1.0, radius / half_width)) * smoothstep(0.04, 0.23, clip.w)
        * (1.0 - smoothstep(0.046, 0.125, radius / clip.w));
    if opacity < 0.001 { return o; }
    let uv = corner(vi);
    let delta = vec2<f32>(dir.y, -dir.x) * (uv.x * half_width) + dir * (uv.y * extent);
    let screen = clip.xy + delta * vec2<f32>(view.clip_from_view[0][0], view.clip_from_view[1][1]);
    let z = clip.w + uv.y * clamp(along_ray, -0.44 * clip.w, 0.44 * clip.w);
    o.clip = vec4<f32>(screen * (z / clip.w), 0.5 * z, z);
    o.stretch = extent / half_width;
    let range = length(pos);
    let toward_sun = max(0.0, dot(pos, spray.sun.xyz) / max(range, 0.01));
    let phase = pow(toward_sun, 9.0) * spray.sun.w;
    let scatter = 0.74 + 0.25 * d.y + phase * select(0.85, 2.16, style == 2.0);
    var rgb = spray.light.xyz * tint * scatter;
    if style == 0.0 {
        // An isolated drop transmits cool skylight as well as its
        // specular glint. Keep the air-side reflection below bloom.
        rgb *= vec3<f32>(0.72, 0.96, 1.11);
        if crest {
            // A sun glint rides on the cool sky return of the bead.
            let shine = pow(a.y, 11.0);
            rgb *= vec3<f32>(1.1, 1.35, 1.4) * (1.28 + 3.1 * shine);
        }
    } else if style < 2.5 {
        let high = smoothstep(0.0, 1.22, dot(rel, up) / w);
        let cool = vec3<f32>(0.49, 0.72, 0.88);
        let sunlit = vec3<f32>(1.12, 1.15, 1.18);
        rgb *= mix(cool, sunlit, 0.12 + 0.88 * high);
        if crest { rgb *= vec3<f32>(0.79, 0.96, 1.08); }
    }
    if bubble {
        let path = range + 0.62 * max(0.0, -spray.liquid.z);
        rgb *= exp(-spray.extinction.xyz * path) * (0.6 + 1.4 * (spray.liquid.w - 1.0));
    } else {
        opacity *= exp(-spray.extinction.w * range);
    }
    o.uv = uv;
    o.colour = vec4<f32>(rgb, opacity);
    o.grain = vec4<f32>(style, d.x * 73.0, wave_time, max(0.012, half_width * 0.78));
    return o;
}

// Value noise is evaluated only on the larger mist and sheet fragments.
// The noise rides with each sheet and advects up its vertical coordinate.
fn grain(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let h = fract(vec4<f32>(i.xyyx) * vec4<f32>(0.1031, 0.11369, 0.11369, 0.1031)
        + vec4<f32>(0.0, 0.0, 0.11369, 0.1031));
    let n = fract((h.xwxw * 31.43 + h.yyzz * 53.71) * (h.xwxw + h.yyzz + 0.65));
    let u = fract(p);
    let t = u * u * (3.0 - 2.0 * u);
    return mix(mix(n.x, n.y, t.x), mix(n.z, n.w, t.x), t.y);
}

@fragment
fn fragment(i: Particle) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let r2 = dot(uv, uv);
    if r2 >= 1.0 && i.grain.x < 3.5 { discard; }
    let depth = textureLoad(scene_depth, vec2<i32>(i.clip.xy), 0);
    let gap = view.clip_from_view[3][2] / max(depth, 1e-10) - 1.0 / i.clip.w;
    if gap <= 0.0 { discard; }
    var alpha = i.colour.a * clamp(gap / i.grain.w, 0.0, 1.0);
    var rgb = i.colour.rgb;
    let style = i.grain.x;
    if style > 3.5 {
        let locus = vec2<f32>(uv.x * 3.8 * i.stretch + i.grain.y, 3.7 * uv.y - i.grain.z);
        let p = locus + 0.56 * vec2<f32>(grain(locus * 2.37), grain(locus * 1.79 + 5.6));
        let trail = vec2<f32>(1.4, 0.81) * p;
        let film = 0.45 * grain(trail) + 0.31 * grain(trail * 3.6 + 15.8) + 0.17 * grain(p * 12.0)
            + 0.07 * grain(p * 35.5 + i.grain.z);
        let channel = smoothstep(0.39, 0.68, film + 0.053 * uv.y);
        let crest = smoothstep(0.0, 0.23, uv.y) * (1.0 - smoothstep(0.32, 0.63, uv.y));
        let foot = smoothstep(0.62, 0.92, uv.y + 0.21 * (film - 0.5));
        let fringe = abs(uv.x) + (film - 0.51) * 0.18 * smoothstep(0.45, 0.8, abs(uv.x));
        alpha *= smoothstep(0.006, 0.21, uv.y) * (1.0 - smoothstep(0.37, 1.0, fringe))
            * (0.061 + 0.46 * channel + 0.093 * crest + 0.22 * foot)
            * (1.0 - smoothstep(0.82, 1.0, uv.y));
        rgb *= 0.50 + 0.95 * film;
    } else if style > 2.5 {
        // A bright internal reflection near the critical angle, a small
        // upper highlight, and a transmitted centre.
        let arc = smoothstep(0.22, 0.76, r2) * (1.0 - smoothstep(0.78, 1.0, r2));
        let glint = max(0.0, 1.0 - 9.0 * dot(uv - vec2<f32>(-0.29, 0.51), uv - vec2<f32>(-0.29, 0.51)));
        alpha *= 0.08 * (1.0 - r2) + 0.75 * arc + glint;
        rgb *= 0.81 + 0.41 * uv.y + 1.48 * glint;
    } else if style > 0.5 {
        let p = uv * vec2<f32>(2.46, 1.57 * i.stretch) + vec2<f32>(i.grain.y, -i.grain.z * 1.83);
        let air = 0.54 * grain(p) + 0.30 * grain(2.64 * p + 7.71) + 0.16 * grain(6.5 * p);
        // Give the downwind edge an intermittent tail. The coordinate
        // follows the projected drag velocity in this sprite.
        if style > 2.15 {
            let thread = vec2<f32>(p.x * 2.53 + 2.7 * air, p.y * 0.54 + 1.51 * air);
            let ragged = grain(thread);
            let rim = smoothstep(0.07, 0.83, 0.57 * ragged + 0.43 * air);
            alpha *= (0.13 + 1.67 * rim) * (1.0 - uv.y * 0.22);
        }
        let edge = 1.0 - r2;
        let density = smoothstep(0.0, 0.43, edge + (air - 0.5) * 0.72);
        if style > 1.5 {
            alpha *= density * edge * edge * (0.21 + 1.24 * air);
        } else {
            let strand = smoothstep(0.06, 0.8, air + 0.17 * edge);
            alpha *= density * edge * strand * 1.37;
        }
        rgb *= 0.65 + 0.63 * air;
    } else {
        alpha *= 1.0 - smoothstep(0.08, 1.0, r2);
        rgb *= 0.76 + 0.64 * max(0.0, 1.0 - r2 * 6.0);
    }
    alpha = min(0.94, alpha);
    return vec4<f32>(rgb * alpha, alpha);
}
