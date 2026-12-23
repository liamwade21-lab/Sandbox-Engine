// Sunlit grains above a soft blue scattering layer. The mesh already
// contains the banks, footprint walls and tread. These are the details
// smaller than a triangle, filtered by the ground footprint of the pixel.

struct Powder {
    diffuse: vec3<f32>,
    normal: vec3<f32>,
    glints: f32,
};

// Blend by the distance to the pixel, not by the discrete level of a
// quadtree patch. Leave a guard band for the lowest terrain quality.
fn powder_fade(metres: f32, split: f32) -> f32 {
    let far = 720.0 * clamp(split, 0.25, 2.2);
    return 1.0 - smoothstep(0.03, 1.0, metres / far);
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

fn snow_surface(xy: vec2<f32>, footprint: f32, base: vec3<f32>, east: vec3<f32>,
                view: vec3<f32>, light: vec3<f32>, pressure: f32) -> Powder {
    let dune = ice_field(xy * vec2<f32>(0.18, 0.51));
    let drift = 1.0 - smoothstep(0.45, 2.4, footprint);
    let reflectance = vec3<f32>(0.835, 0.900, 0.965) * (0.925 + 0.145 * dune.x * drift);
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
