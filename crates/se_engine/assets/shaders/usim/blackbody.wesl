// Universe Sandbox's glow from temperature (RF §5.4; the decompile's `data/t16/shader_solid_gas.md` §3.1-3.2): the
// blackbody ramp's lookup and the brightness filter's curve, as `SRP/Particles` (`p0_ps_dx_e2.asm` l.157-210) and
// `SRP/Transparent Particles` (l.83-145) do them; and the hit ground's brightness rule with its knee (`knee_glow`), which
// the solid fragments use. The same texture and curve serve the planet's surface glow and the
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

// SE's own blackbody brightness (planet.wesl `thermal_emission`, SE's planet.glsl THERM): the luminance of a surface at
// `t` against the surface of its star at `ts` (Planck's law at 610, 550 and 465 nm, as SE weighs it). (The surface
// kernels' composer, `surface/kernels.rs` `compose`, pastes this whole file into `draw_maps.wesl`: no name here may be
// one of that file's, which has its own `planck_luminance`.)
fn star_relative_luminance(t: f32, ts: f32) -> f32 {
    if t < 1.0 {
        return 0.0;
    }
    let c = vec3<f32>(23587.0, 26160.0, 30942.0);
    let ratio = exp(c * (1.0 / ts - 1.0 / t)) * (1.0 - exp(-c / ts)) / (1.0 - exp(-c / t));
    return dot(ratio, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Whether `x` is a finite number (not a NaN or an infinity: its exponent's bits are not all set).
fn glow_finite(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7f800000u) != 0x7f800000u;
}

// The glow of a surface at `tp` whose ramp colour is `c`, in its star's surface radiance (architecture-throw.md B9, "The
// glow's brightness" and "The knee far from the star"): US's colour at SE's brightness for a surface that hot, up to the
// knee (`knee`: x its temperature, `tune::GLOW_KNEE_K`), above it each doubling of that brightness adding only `knee.y`
// (`GLOW_STEP`) of the knee's, up to `knee.z` (`GLOW_MAX`) times it. `knee.w` (0: none) caps the knee's own brightness,
// in the same units: the hit ground's `GLOW_KNEE_LOCAL` times its sunlit ground, so far from the star a fresh patch looks
// as at Earth; the fragments leave it 0. The ONE copy of the rule: the solid fragments call it, and so does the hit
// ground (`surface/draw_maps.wesl` `glow_of`, with its own storage scale), whose output the gas giants' decks read.
// A temperature that is not a finite number gives no glow.
fn knee_glow(c: vec3<f32>, tp: f32, ts: f32, knee: vec4<f32>) -> vec3<f32> {
    let y = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    if y < 1e-6 || !glow_finite(tp) {
        return vec3<f32>(0.0);
    }
    var l = star_relative_luminance(tp, ts);
    var lk = star_relative_luminance(knee.x, ts);
    if knee.w > 0.0 {
        lk = min(lk, knee.w);
    }
    if l > lk && lk > 0.0 {
        l = lk * min(1.0 + knee.y * log2(l / lk), knee.z);
    }
    return c / y * l;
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
