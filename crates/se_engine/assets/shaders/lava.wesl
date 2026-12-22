// All molten surfaces. Coordinates are metres in the same face-local frame as terrain detail.
// Waves wrap at 4096 m. Use the tile index as well for currents that span many tiles.
const TAU_LAVA: f32 = 6.28318530718;

fn lava_swell(xy: vec2<f32>, seconds: f32, spacing: f32) -> f32 {
    let p = vec3<f32>(xy, seconds) * (TAU_LAVA / 4096.0);
    let deep = 0.118 * sin(dot(p, vec3<f32>(32.0, 57.0, -111.0)))
        + 0.074 * sin(dot(p, vec3<f32>(71.0, -24.0, 135.0)));
    let ripple = 0.038 * sin(dot(p, vec3<f32>(315.0, 430.0, 257.0)))
        + 0.019 * sin(dot(p, vec3<f32>(-1130.0, 673.0, -601.0)));
    return deep * (1.0 - smoothstep(7.0, 24.0, spacing)) + ripple * (1.0 - smoothstep(0.45, 2.4, spacing));
}

fn lava_hash(cell: vec2<f32>, period: f32) -> vec2<f32> {
    let p = cell - period * floor(cell / period);
    var h = fract(p.xyx * vec3<f32>(0.1031, 0.11369, 0.13787) + vec3<f32>(0.71, 0.47, 0.27));
    h += dot(h, h.yzx + vec3<f32>(19.19));
    return fract((h.xx + h.yz) * h.zy);
}

fn lava_noise(p: vec2<f32>, period: f32) -> vec2<f32> {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let x = vec2<f32>(1.0, 0.0);
    let y = vec2<f32>(0.0, 1.0);
    return mix(mix(lava_hash(i, period), lava_hash(i + x, period), w.x),
        mix(lava_hash(i + y, period), lava_hash(i + x + y, period), w.x), w.y);
}

// Drifting plates of cooler crust. A warped cellular edge exposes the hotter
// melt below. Independent currents push and shear the plates at different speeds.
fn basin_coord(xy: vec2<f32>, tile: vec2<f32>, scale: f32) -> vec2<f32> {
    let off = tile * (4096.0 / scale);
    return xy / scale + (off - 512.0 * floor(off / 512.0));
}

fn lava_plates(xy: vec2<f32>, tile: vec2<f32>, seconds: f32, scale: f32, footprint: f32) -> vec3<f32> {
    let n = 512.0;
    let age = seconds * (TAU_LAVA / 4096.0);
    let cycles = round(100.0 * pow(scale, -0.6));
    let drift = vec2<f32>(sin(age * cycles), cos(age * (cycles + 1.0)));
    let p = basin_coord(xy, tile, scale) + drift * 0.46;
    let flow = lava_noise(p * 0.5 - drift * 0.16, n * 0.5);
    let q = p + (flow - 0.5) * 1.74;
    // Remove features as they fall below a pixel. In particular the
    // smallest swirls must not alias into sparks during an orbital pass.
    let pixel = footprint / scale;
    let curl = mix(lava_noise(q * 2.0 - drift.yx * 0.36, n * 2.0), vec2<f32>(0.5), smoothstep(0.11, 0.36, pixel));
    let small = mix(lava_noise(q * 8.0 + 1.9 * curl, n * 8.0), vec2<f32>(0.5), smoothstep(0.026, 0.11, pixel));
    let uv = q + 0.51 * (curl - 0.5) + 0.15 * (small - 0.5);
    let cell = floor(uv);
    let f = fract(uv);
    var d1 = 8.0;
    var d2 = 8.0;
    var plate = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let off = vec2<f32>(f32(x), f32(y));
            let jitter = lava_hash(cell + off, n);
            let delta = off + 0.10 + 0.8 * jitter - f;
            let dd = dot(delta, delta);
            if dd < d1 {
                d2 = d1;
                d1 = dd;
                plate = jitter.x;
            } else {
                d2 = min(d2, dd);
            }
        }
    }
    let rim = sqrt(d2) - sqrt(d1);
    let aa = max(0.012, 0.62 * footprint / scale);
    let width = 0.005 + 0.072 * curl.x * curl.x;
    let crack = 1.0 - smoothstep(width - aa, width + aa, rim);
    let heat = 0.53 * flow.x + 0.27 * curl.y + 0.20 * small.x + (plate - 0.5) * 0.20;
    return vec3<f32>(crack, heat, small.y);
}

// A thin red skin, exposed orange liquid and freshly opened white-hot seams.
// The caller scales radiance with the same emission control as the other worlds.
fn lava_fire(h: f32) -> vec3<f32> {
    let t = clamp(h, 0.0, 1.0);
    let t2 = t * t;
    let t4 = t2 * t2;
    return vec3<f32>(1.58 * t2 + 0.62 * t4, 0.066 * t4 + 0.66 * t4 * t2, 0.004 * t4 + 0.092 * t4 * t4);
}

fn lava_lake(rock: vec3<f32>, original: vec3<f32>, heat: f32, xy: vec2<f32>, tile: vec2<f32>, seconds: f32,
           fp: f32, brightness: f32, facing: f32) -> vec3<f32> {
    let resolve = 1.0 - smoothstep(85.0, 870.0, fp);
    if resolve <= 0.0 || heat < 0.012 {
        return original;
    }
    // Blend adjacent physical scales, never rescale the noise with the camera.
    let level = clamp(log2(max(0.0001, fp) * 16.0) / 3.0 + 0.22, -1.0, 4.0);
    let k = min(3.0, floor(level));
    let span = exp2(3.0 * k);
    let a = lava_plates(xy, tile, seconds, span, fp);
    let b = lava_plates(xy, tile, seconds, span * 8.0, fp);
    let w = smoothstep(0.0, 1.0, level - k);
    let field = mix(a, b, w);
    let cracks = max(a.x * (1.0 - w * w), b.x * (2.0 - w) * w);
    let bulk = mix(lava_noise(basin_coord(xy, tile, 1024.0), 512.0), vec2<f32>(0.5), smoothstep(180.0, 750.0, fp));
    let shore_noise = mix(lava_noise(basin_coord(xy, tile, 128.0) + 2.0 * bulk, 512.0), vec2<f32>(0.5), smoothstep(25.0, 95.0, fp));
    let band = (bulk.x - 0.5) * 0.084 + (shore_noise.x - 0.5) * 0.045;
    let pool = smoothstep(0.067, 0.137, heat + band);
    let edge = smoothstep(0.016, 0.124, heat + 0.58 * band);
    let hot = smoothstep(0.08, 0.92, heat);
    let churning = field.y + (bulk.y - 0.5) * 0.23 + (shore_noise.y - 0.5) * 0.15 + 0.077 * hot;
    let opening = smoothstep(0.555, 0.704, churning);
    let melt = max(opening, cracks);
    let t = mix(0.015 + 0.108 * field.y, 0.55 + 0.31 * churning, melt);
    let embers = lava_fire(t + 0.22 * cracks * (0.25 + 0.75 * field.z) + 0.078 * (field.z - 0.5));
    let crust = (rock * 0.047 + vec3<f32>(0.0018, 0.0013, 0.001)) * (0.4 + field.z) * (1.0 - melt);
    let rim = (1.0 - facing) * (1.0 - facing);
    let liquid = crust + (embers * (0.22 + 0.24 * hot) + vec3<f32>(0.013, 0.001, 0.00018) * rim) * brightness;
    let shore = rock + vec3<f32>(0.038, 0.0035, 0.00024) * edge * brightness;
    return mix(original, mix(shore, liquid, pool), resolve);
}

// An expanding cap and four ballistic fragments under the local gravity.
// Return the offset in the vent frame (metres) and the temperature parameter.
fn lava_eruption(unit: vec3<f32>, id: f32, seed: f32, pitch: f32, vent: vec4<f32>,
               seconds: f32, distance: f32, gravity: f32) -> vec4<f32> {
    let radius = vent.x;
    // Pressure launches the drops. Give them time to land even on tiny moons.
    // Keep an integral number of cycles in the shared 4096-second clock.
    let g = max(0.001, gravity);
    let speed0 = sqrt(2.0 * radius * min(sqrt(g * 1.796), 3.0 * g));
    let fastest = 1.90 * speed0;
    let flight = (fastest + sqrt(fastest * fastest + 1.7 * g * radius)) / g;
    let period0 = 3.9 + 4.6 * sqrt(radius) + 1.3 * vent.y;
    let cycles = max(1.0, min(round(4096.0 / period0), floor(4096.0 / (1.8 * flight))));
    let period = 4096.0 / cycles;
    let phase = fract(seconds * cycles / 4096.0 + vent.y);
    let visibility = 1.0 - smoothstep(4.6, 8.0, distance / pitch);
    let r = radius * visibility;
    if r <= 0.001 {
        return vec4<f32>(0.0);
    }
    let wave = lava_swell(vent.zw, seconds, 0.0);
    if id < 0.5 {
        let rise = smoothstep(0.035, 0.425, phase);
        let collapse = 1.0 - smoothstep(0.43, 0.48, phase);
        let inflation = rise * collapse;
        let h = r * mix(-1.10, -0.055, inflation);
        let scale = r * vec3<f32>(1.14, 0.88, 1.08) * (0.67 + 0.33 * rise) * (1.0 + 0.035 * sin(7.1 * unit.z + 4.1 * unit.x + 11.0 * phase));
        return vec4<f32>(scale * unit + vec3<f32>(0.0, h + wave, 0.0), 0.55 + 0.22 * rise);
    }
    let age = (phase - 0.422 - 0.015 * seed) * period;
    let launch = speed0 * (0.94 + seed * 0.96);
    let height = radius * 0.60 + age * (launch - 0.5 * g * age);
    if age < 0.0 || height < -0.25 * radius {
        return vec4<f32>(0.0);
    }
    let angle = TAU_LAVA * (vent.y + 0.25 * id + 0.17 * seed);
    let drift = (0.25 * radius + age * launch * (0.24 + 0.34 * seed)) * visibility;
    let offset = vec3<f32>(cos(angle) * drift, height * visibility + wave, sin(angle) * drift);
    let size = r * (0.046 + 0.084 * seed) * (1.0 + 0.15 * unit.y);
    let speed = launch - g * age;
    let stretch = min(1.1, abs(speed) * 0.48);
    let tilt = unit.y * clamp(speed * 0.34, -0.51, 0.51);
    let drop = vec3<f32>(unit.x + tilt * cos(angle), unit.y * (1.0 + stretch), unit.z + tilt * sin(angle));
    return vec4<f32>(offset + size * drop, max(0.44, 1.02 - 0.55 * age / max(flight, 0.01)));
}

fn lava_globule(local: vec3<f32>, facing: f32, temperature: f32, fragment_id: f32, seed: f32, brightness: f32) -> vec3<f32> {
    let cap = fragment_id < 0.5;
    // A distinct skin per vent. As the dome inflates its cooler patches
    // draw apart and a brighter film shows through the fine cracks.
    let skin_uv = local.xz * (2.7 + seed) + local.y * 1.5 + vec2<f32>(27.0, 19.0) * seed;
    let crust = lava_noise(skin_uv + vec2<f32>(0.0, 1.3 * temperature), 32.0).x;
    let rim = 1.0 - clamp(facing, 0.0, 1.0);
    let heat = temperature + 0.21 * rim - select(0.095 * local.y, 0.48 * smoothstep(0.28, 0.76, crust) + 0.098 * local.y, cap);
    return lava_fire(heat) * (0.76 + 0.24 * rim) * brightness + vec3<f32>(0.004, 0.001, 0.0004);
}
