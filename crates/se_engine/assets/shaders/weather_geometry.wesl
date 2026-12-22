// Positions in the planet's sphere frame, in metres. No screen-space or frame-dependent
// noise here: both endpoints shared by neighbouring segments must be identical.
fn weather_rand(seed: u32) -> f32 {
    var x = seed * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return f32(((x >> 22u) ^ x) >> 8u) * (1.0 / 16777216.0);
}

fn weather_rand3(seed: u32) -> vec3<f32> {
    return vec3<f32>(weather_rand(seed), weather_rand(seed + 1u), weather_rand(seed + 2u));
}

// Midpoint displacement on successively shorter sections. Each triangular basis
// vanishes at the ends of its interval, so a fork starts exactly on its parent.
fn channel(t: f32, seed: u32, octaves: u32) -> vec3<f32> {
    var p = vec3<f32>(0.0);
    var u = t;
    var amplitude = 0.167;
    for (var j = 0u; j < octaves; j++) {
        let wave = 1.0 - abs(2.0 * fract(u) - 1.0);
        let random = weather_rand3(seed + 1024u * j + 3u * u32(floor(u))) * 2.0 - 1.0;
        p += amplitude * wave * random;
        u *= 2.0;
        amplitude *= 0.619;
    }
    return p;
}

// Four vec4s match weather_sim.rs's flash buffer. The two points on the
// trunk are computed once per event, not by every illuminated voxel.
struct StormFlash {
    source: vec4<f32>, // position in sphere space, brightness
    event: vec4<f32>, // shape seed, age, event ID, local ground height
    bend: vec4<f32>,
    tip: vec4<f32>,
};

struct Bolt {
    // Offsets from the flash, in metres.
    start: vec3<f32>,
    end: vec3<f32>,
    power: f32,
    scale: f32,
};

// 128 segments on the trunk and 8 forks of 16 (volumetric_clouds.rs, BOLT_SEGMENTS).
// Some channels connect two regions in the deck. The remainder reach through the
// ground datum and are cut off by the true depth of the terrain in weather_fragment.
fn bolt_segment(index: u32, flash: vec3<f32>, event: vec4<f32>, radius: f32, base: f32, giant: bool) -> Bolt {
    let seed = u32(event.x * 16777216.0);
    let up = normalize(flash);
    let e1 = normalize(cross(up, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(up.y) > 0.9)));
    let e2 = cross(up, e1);
    let rot = 6.2831853 * weather_rand(seed + 2u);
    let horizontal = cos(rot) * e1 + sin(rot) * e2;
    let side = cross(up, horizontal);
    let height = length(flash) - radius;
    let across = giant || weather_rand(seed + 7u) < 0.46;
    let scale = select(1.0, 9.0, giant);
    let span = mix(3400.0, 10200.0, weather_rand(seed + 3u)) * scale;
    let drop = max(height - event.w + 350.0, 500.0);
    let extent = select(min(drop * 0.63, span * 0.35), span, across);
    // Preserve the body's curvature on small worlds. Aim intracloud bolts across
    // the base instead of projecting every stroke vertically onto the terrain.
    let target_h = select(height - drop, mix(base, height, select(0.06, 0.32, giant)), across);
    let delta = normalize(up + horizontal * (extent / max(radius + height, 1.0))) * (radius + target_h) - flash;
    // Cloud crawlers dip out through the base, then turn back up into the
    // neighbouring tower. Others stay inside and illuminate the deck from within.
    let open = clamp(base - event.w, 0.0, 1700.0);
    let dip = (height - base) * 0.40 + open * mix(-0.1, 0.53, weather_rand(seed + 5u));
    let sag = select(0.0, select(dip, 0.12 * span, giant), across);
    let basis = mat3x3<f32>(horizontal, side, up * select(0.60, 0.22, across)) * length(delta);

    var out: Bolt;
    out.scale = scale;
    let leader = smoothstep(0.0, 0.028, event.y);
    if index < 128u {
        let t = f32(index) / 128.0;
        let u = t + 1.0 / 128.0;
        out.start = t * delta + basis * channel(t, seed, 7u) - up * (sag * 4.0 * t * (1.0 - t));
        out.end = u * delta + basis * channel(u, seed, 7u) - up * (sag * 4.0 * u * (1.0 - u));
        out.power = select(0.0, mix(1.0, 0.78, t), t < leader);
    } else {
        let fork = (index - 128u) / 16u;
        let branch = seed + 10000u + 9000u * fork;
        let t = floor((0.14 + (f32(fork) + weather_rand(branch)) * 0.103) * 128.0) / 128.0;
        let root = t * delta + basis * channel(t, seed, 7u) - up * (sag * 4.0 * t * (1.0 - t));
        let u = f32(index % 16u) / 16.0;
        let v = u + 1.0 / 16.0;
        let angle = 6.2831853 * weather_rand(branch + 1u);
        let size = mix(0.075, 0.33, weather_rand(branch + 2u)) * (1.0 - 0.39 * t);
        let limb = size * (0.55 * delta + length(delta) * (cos(angle) * side + sin(angle) * horizontal));
        out.start = root + u * limb + size * basis * channel(u, branch, 4u);
        out.end = root + v * limb + size * basis * channel(v, branch, 4u);
        out.power = select(0.0, 0.46 * (1.0 - u) * mix(1.0, 0.28, smoothstep(0.065, 0.13, event.y)), t + 0.12 * u < leader);
    }
    return out;
}
