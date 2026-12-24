// Sunlit grains above a soft blue scattering layer. The mesh already
// contains the banks, footprint walls and tread. These are the details
// smaller than a triangle, filtered by the ground footprint of the pixel.

struct Powder {
    diffuse: vec3<f32>,
    normal: vec3<f32>,
    glints: f32,
};

// Same deposits as terrain/snow.rs Climate::cover. Distant patches use
// the maps already sampled for this pixel instead of loading full resolution
// land and water tiles for their four corners. Nothing here depends on the eye.
fn settled_snow(climate: vec4<f32>, mean: f32, dir: vec3<f32>, sun: vec3<f32>,
                height: f32, slope: f32, rgb: vec3<f32>, water: f32) -> f32 {
    let flags = u32(climate.x);
    let ocean = (flags & 32u) != 0u;
    if flags == 0u || water >= 0.55 || slope >= 0.46 || (ocean && height <= 0.0) {
        return 0.0;
    }
    let lat = select(abs(dir.y), 1.0 - dot(dir, sun), (flags & 16u) != 0u);
    let b = min(lat, 1.0);
    let shore = select(1.0, smoothstep(0.05, 0.7, height), ocean);
    let bank = (1.0 - smoothstep(0.10, 0.55, water)) * shore * (1.0 - smoothstep(0.12, 0.46, slope));
    // Little or no water inventory. climate.yzw now describes the local
    // condensate. A white patch in a map alone is not a source of powder.
    if (flags & 128u) != 0u {
        if climate.y <= 0.0 { return 0.0; }
        let change = 40.0 * (0.35 - b * b) - 50.0 * max(0.0, b - 0.7);
        let t = mean + climate.z * change - climate.w * max(0.0, height);
        return (1.0 - smoothstep(climate.y * 0.975, climate.y, t)) * bank;
    }
    let temp = mean + 40.0 * (0.35 - b * b) - 50.0 * max(0.0, b - 0.7) - 0.0065 * max(0.0, height);
    let thaw = select(0.0, 15.0 * b * smoothstep(255.0, 280.0, mean), (flags & 64u) != 0u && (flags & 16u) == 0u);
    var amount = select(0.0, 1.0 - smoothstep(261.0, 268.0, temp + thaw), (flags & 2u) != 0u);
    if (flags & 8u) != 0u {
        let frost = 1.0 - smoothstep(261.0, 268.0, temp);
        amount = max(amount, smoothstep(0.978, 0.997, b) * frost);
    }
    if climate.w > 0.0 {
        let cap = smoothstep(-0.004, 0.012, lat - climate.y);
        let peak = smoothstep(0.0, 100.0, height - climate.z);
        amount = max(amount, max(cap, peak) * climate.w);
    }
    let ice = min(rgb.r, min(rgb.g, rgb.b));
    let white = smoothstep(0.22, 0.55, ice) * (1.0 - smoothstep(0.10, 0.25, max(rgb.r, max(rgb.g, rgb.b)) - ice));
    if (flags & 4u) != 0u {
        amount = max(amount, (0.79 + 0.21 * white) * (1.0 - smoothstep(263.0, 279.0, temp)));
    }
    if mean < 320.0 {
        amount = max(amount, white * (1.0 - smoothstep(277.0, 291.0, temp)));
    }
    return amount * bank;
}

fn ice_hash(ij: vec2<f32>) -> f32 {
    let i = bitcast<vec2<u32>>(vec2<i32>(ij));
    var h = (i.x * 1597334677u) ^ (i.y * 3812015801u);
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    return f32((h ^ (h >> 16u)) >> 8u) * (1.0 / 16777216.0);
}

// The value and its two partial derivatives. A rotated second octave
// breaks up the wind streaks without making them swim as the eye moves.
fn ice_field(p: vec2<f32>) -> vec3<f32> {
    let i = floor(p);
    let f = fract(p);
    let t = f * f * (3.0 - 2.0 * f);
    let dt = 6.0 * f * (1.0 - f);
    let a = ice_hash(i);
    let b = ice_hash(i + vec2<f32>(1.0, 0.0));
    let c = ice_hash(i + vec2<f32>(0.0, 1.0));
    let d = ice_hash(i + vec2<f32>(1.0));
    let ab = mix(a, b, t.x);
    let cd = mix(c, d, t.x);
    return vec3<f32>(mix(ab, cd, t.y) - 0.5, dt * vec2<f32>(mix(b - a, d - c, t.y), cd - ab));
}

const FRESH_SNOW: vec3<f32> = vec3<f32>(0.835, 0.900, 0.965) * 0.925;

fn snow_surface(xy: vec2<f32>, footprint: f32, base: vec3<f32>, east: vec3<f32>,
                view: vec3<f32>, light: vec3<f32>, pressure: f32) -> Powder {
    if footprint >= 2.4 {
        return Powder(FRESH_SNOW, base, 0.0);
    }
    let dune = ice_field(xy * vec2<f32>(0.18, 0.51));
    let drift = 1.0 - smoothstep(0.45, 2.4, footprint);
    let reflectance = FRESH_SNOW * (1.0 + (0.145 / 0.925) * dune.x * drift);
    if footprint >= 0.4 {
        return Powder(reflectance, base, 0.0);
    }
    let u = normalize(east - base * dot(east, base));
    let v = cross(u, base);
    let rot = mat2x2<f32>(vec2<f32>(0.8, 0.6), vec2<f32>(-0.6, 0.8));
    // Low wind ridges break into clumps and then into individual grains.
    // Filter each scale separately before it becomes smaller than a pixel.
    let swell = ice_field(rot * (xy * 1.9));
    let band = ice_field(xy * vec2<f32>(2.6, 10.0) + swell.x * vec2<f32>(1.2, 2.4));
    let lumps = ice_field(rot * (xy * 24.0) + band.x * 1.25);
    let medium = 1.0 - smoothstep(0.014, 0.05, footprint);
    let close = 1.0 - smoothstep(0.004, 0.018, footprint);
    let very_close = 1.0 - smoothstep(0.0017, 0.006, footprint);
    let flakes = ice_field(xy * 89.0 + lumps.yz * 0.62);
    let crystals = ice_field(rot * (xy * 279.0) + flakes.yz * 0.6);
    let loose = 1.0 - 0.57 * pressure;
    let slope = band.yz * vec2<f32>(0.037, 0.092) * (1.0 - smoothstep(0.05, 0.15, footprint))
        + transpose(rot) * (lumps.yz * (0.088 * medium) + crystals.yz * (0.212 * very_close))
        + flakes.yz * (0.153 * close);
    let n = normalize(base - (u * slope.x + v * slope.y) * loose);
    let shade = 1.0 + 0.12 * swell.x * (1.0 - smoothstep(0.09, 0.4, footprint)) + loose * (0.154 * band.x * medium
        + 0.133 * lumps.x * medium + 0.206 * flakes.x * close + 0.287 * crystals.x * very_close);
    // Occlusion in the compressed bottom of a print and blue light arriving
    // through the surrounding snow, even on a fully overcast day.
    let well = smoothstep(0.0, 1.0, pressure);
    let shadow = max(0.0, dot(base - n, light)) * loose;
    let albedo = mix(reflectance, vec3<f32>(0.30, 0.435, 0.575), well)
        * (vec3<f32>(1.0) - vec3<f32>(0.34, 0.18, 0.085) * shadow);
    let h = normalize(view + light + vec3<f32>(1e-8));
    let flake = normalize(base + 0.48 * (u * crystals.y + v * crystals.z));
    let point = smoothstep(0.996, 1.0, dot(h, flake)) * smoothstep(0.10, 0.33, crystals.x);
    let glint = point * 0.57 * very_close * loose * smoothstep(0.01, 0.32, dot(n, light));
    return Powder(albedo * shade, n, glint);
}
