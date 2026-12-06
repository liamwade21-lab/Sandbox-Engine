// Universe Sandbox's glow from temperature (RF §5.4; the decompile's `data/t16/shader_solid_gas.md` §3.1-3.2): the
// blackbody ramp's lookup and the brightness filter's curve, as `SRP/Particles` (`p0_ps_dx_e2.asm` l.157-210) and
// `SRP/Transparent Particles` (l.83-145) do them. The same texture and curve serve the planet's surface glow and the
// stars (port guide §9.2 rows 5, 9, 10): no bindings here, the callers sample the ramp
// (`LDR_Blackbody_Temperature_Ramp`, column 0, linear clamp).

// `_EyeBlowoutMultiplier` = 1 - the view's brightness filter: SpaceGoggles' 0.5 ("Enhanced"; RF §5.4, port guide §9.4).
const EYE_BLOWOUT: f32 = 0.5;

// Where the ramp is read for an effective temperature: u = 0, v = T / 31000 (`0.00003225806`).
fn ramp_uv(t_eff: f32) -> vec2<f32> {
    return vec2<f32>(0.0, t_eff * 0.00003225806);
}

// The ramp's colour, or the custom blackbody colour where its alpha says so (`lerp(ramp, custom.rgb, custom.a)`).
fn blackbody_color(ramp: vec3<f32>, custom: vec4<f32>) -> vec3<f32> {
    return mix(ramp, custom.rgb, custom.a);
}

// The intensity: the record's `customBlackbodyIntensity` when >= 0 (always, for what C# writes: -0.0 counts), else the
// dead fallback `clamp((Teff / 364)^4, 1e-24, 65504)` (asm l.164-171).
fn blackbody_intensity(custom_intensity: f32, t_eff: f32) -> f32 {
    let x = t_eff * 0.0027472528;
    let x2 = x * x;
    let fallback = min(max(x2 * x2, 0.0), 65504.0);
    return select(fallback, custom_intensity, custom_intensity >= 0.0);
}

// fxc's polynomial `atan`, kept as written (asm l.172-188; port guide §9.1).
fn fxc_atan(x: f32) -> f32 {
    let a = min(abs(x), 1.0) * (1.0 / max(abs(x), 1.0));
    let a2 = a * a;
    let p = (((0.020835 * a2 - 0.085133) * a2 + 0.180141) * a2 - 0.330299) * a2 + 0.999866;
    var r = a * p;
    if 1.0 < abs(x) {
        r = r + (r * -2.0 + 1.570796);
    }
    if min(x, 1.0) < -min(x, 1.0) {
        r = -r;
    }
    return r;
}

// The brightness filter's curve on the intensity (asm l.172-209): Enhanced gives I below 1 and ln(1 + min(I, 32))
// from 1 (at most 3.4965).
fn brightness_filter(i: f32) -> f32 {
    let a = fxc_atan(i) * 0.785398;
    let c = min(max(i, 0.0), 32.0);
    let lg = select(c, log2(c + 1.0) * 0.693147, i >= 1.0);
    let e = saturate(EYE_BLOWOUT);
    let w = min(e + e, 1.0);
    let j = mix(a, lg, w);
    let k = max(e * 2.0 - 1.0, 0.0);
    let k5 = k * k * k * k * k;
    return mix(j, i, k5);
}

// The emission: the filtered intensity times the colour (asm l.210).
fn blackbody_emission(ramp: vec3<f32>, custom: vec4<f32>, custom_intensity: f32, t_eff: f32) -> vec3<f32> {
    return brightness_filter(blackbody_intensity(custom_intensity, t_eff)) * blackbody_color(ramp, custom);
}

// US's bloom prefilter (URP's Gaussian bloom, pass 0; the decompile's `rendering-stars/post-processing.md` §2): the
// light of `c` above the threshold `t` with the soft knee `knee`, by its brightest channel, its colour kept. The solids
// add a share of it to their emission (`tune::SOLID_GLOW_EXTRA`), standing in for US's bloom over this engine's.
fn bloom_prefilter(c: vec3<f32>, t: f32, knee: f32) -> vec3<f32> {
    let b = max(c.r, max(c.g, c.b));
    let s = clamp(b - t + knee, 0.0, 2.0 * knee);
    let soft = s * s / (4.0 * knee + 1e-4);
    return max(c * (max(b - t, soft) / max(b, 1e-4)), vec3<f32>(0.0));
}

// "Colour by data" (`_ColorBodyByData`, shader_solid_gas.md §3.3; asm l.211-257): off in US's default Realistic body
// colours, so 0 here; kept so the maths is whole.
const COLOR_BODY_BY_DATA: f32 = 0.0;

// Shader Graph's RGB to HSV hue and saturation of a saturated colour (asm l.211-245).
fn hue_saturation(c: vec3<f32>) -> vec2<f32> {
    let k = vec4<f32>(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    let p = mix(vec4<f32>(c.b, c.g, k.w, k.z), vec4<f32>(c.g, c.b, k.x, k.y), step(c.b, c.g));
    let q = mix(vec4<f32>(p.x, p.y, p.w, c.r), vec4<f32>(c.r, p.y, p.z, p.x), step(p.x, c.r));
    let d = q.x - min(q.w, q.y);
    return vec2<f32>(q.z + (q.w - q.y) / (6.0 * d + 1e-10), d / (q.x + 1e-10));
}

// The data colour: hue from `base`, saturation and value from `x`'s saturation (§3.3).
fn data_color(base: vec3<f32>, x: vec3<f32>) -> vec3<f32> {
    let h = hue_saturation(saturate(base)).x;
    let sx = hue_saturation(saturate(x)).y;
    let s = 0.75 + 0.25 * sx;
    let v = 0.5 + 0.5 * sx;
    let hue = saturate(abs(fract(abs(h) + vec3<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0);
    return v * (s * (hue - 1.0) + 1.0);
}

// In data mode the emission becomes the body colour at least 0.3 bright (asm l.254-257).
fn data_emission(emission: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    let lum = max(dot(emission, vec3<f32>(0.212673, 0.715152, 0.072175)), 0.3);
    return mix(emission, saturate(c) * lum, COLOR_BODY_BY_DATA);
}
