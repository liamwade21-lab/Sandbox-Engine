// The Viltrumite mod's air (viltrumite/aero.rs): the records its two passes share, and what both work with. No bindings here.
//
// hero_aero.wesl draws the vapour, the contrails, the streaks and the plasma over the scene; hero_refract.wesl then bends the scene
// through the shock fronts and blurs it by his motion. Everything is from the camera (m), in the render frame's axes.

const PI: f32 = 3.14159265358979;

const FRONTS: u32 = 12;
const RINGS: u32 = 6;
const TRAIL_POINTS: u32 = 512;

// What a front is: viltrumite/aero.rs `FrontKind`.
const FRONT_SPHERE: u32 = 1;
const FRONT_CONE: u32 = 2;
const FRONT_CAP: u32 = 3;

// A shock front: a thin shell of squeezed air the light bends through.
struct AeroFront {
    // xyz a sphere's middle or a cone's tip, w the sphere's radius (m; a cone: how far back it reaches).
    at: vec4<f32>,
    // xyz a cone's or a cap's axis (a cone opens against it), w its kind (0: none).
    axis: vec4<f32>,
    // x how strongly it bends, y the shell's thickness (m), z the cosine of the cone's half-angle, or of how wide a cap is, w how bright.
    look: vec4<f32>,
}

// A ring of vapour left in the air: a torus that swells, rolls and tears.
struct AeroRing {
    // xyz its middle, w its radius (m).
    at: vec4<f32>,
    // xyz its plane's normal, w the tube's radius (m).
    normal: vec4<f32>,
    // x how thick (per m), y how far along its life (0..1), z its seed, w how much of the disc inside it is filled.
    look: vec4<f32>,
}

// A point of the trail he leaves.
struct AeroPoint {
    // xyz where, w half a strand's width (m), negative where nothing runs from here to the next (older) point.
    at: vec4<f32>,
    // xyz his right as he passed, w half the strands' spacing (m).
    side: vec4<f32>,
    // x how thick the vapour (0..1), y its age (s), z metres along the trail (wrapped at 4096), w how far along its life (0..1).
    look: vec4<f32>,
}

struct AeroRecords {
    // xyz his middle, w the clock (s, wrapped at 1000).
    him: vec4<f32>,
    // xyz the way he goes through the air, w his speed (m/s).
    along: vec4<f32>,
    // xyz up, w his height over the ground (m; 1e9 far from any).
    up: vec4<f32>,
    // xyz towards the star, w the frame's number (wrapped).
    sun: vec4<f32>,
    // The cloud buffers' texel sizes, as hero_fx.wesl's.
    cloud_px: vec4<f32>,
    // The vapour cone: x how thick (0: none), y its half-angle (radians), z how far back it reaches (m), w Mach.
    cone: vec4<f32>,
    // The plasma: rgb its light at the nose, w its strength (0: none).
    plasma: vec4<f32>,
    // rgb its wake's light, w its size (1 at first).
    plasma_tail: vec4<f32>,
    // The streaks: xyz how far the air has gone past, in boxes (0..1), w how strong (0: none).
    streaks: vec4<f32>,
    // x the box's side (m), y a streak's length (m), z its half-width (m), w how many.
    streak_look: vec4<f32>,
    // The motion blur: xyz how far the camera moves while the shutter is open (m), w the longest a blur may be (share of the height).
    blur: vec4<f32>,
    // A front going past the camera: x the jolt (0..1), y how far the colours part; z how fresh the last boom is (1 at it, to 0); w heat
    // shimmer.
    jolt: vec4<f32>,
    // x how much the air shows (0..1), y its moisture (0..1), z the trail strands' wobble (0..1), w its waves' number (radians/m: whole
    // ones in the 4096 m the trail's metres wrap at).
    air: vec4<f32>,
    // His body as capsules round his bones (as FxRecords'): x how many of `parts`.
    body: vec4<f32>,
    parts: array<vec4<f32>, 48>,
    fronts: array<AeroFront, 12>,
    rings: array<AeroRing, 6>,
    trail: array<AeroPoint, 512>,
}

// Two axes across `a`.
fn across(a: vec3<f32>) -> array<vec3<f32>, 2> {
    let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(a.y) > 0.9);
    let e1 = normalize(cross(a, helper));
    return array<vec3<f32>, 2>(e1, cross(a, e1));
}

// An even, unclumped number 0..1 for a pixel (interleaved gradient noise): where a march starts.
fn dither(pixel: vec2<f32>, frame: f32) -> f32 {
    let p = pixel + 5.588238 * (frame % 64.0);
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

fn hash11(x: f32) -> f32 {
    var p = fract(x * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

fn hash31(x: f32) -> vec3<f32> {
    var p = fract(vec3<f32>(x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yzx + 33.33);
    return fract((p.xxy + p.yzz) * p.zyx);
}

// How much of a ray's light droplets send on: mostly ahead (a bright edge towards the star), some back.
fn phase(cos_angle: f32) -> f32 {
    let ahead = 0.62;
    let back = -0.22;
    let a = (1.0 - ahead * ahead) / pow(max(1.0 + ahead * ahead - 2.0 * ahead * cos_angle, 1e-3), 1.5);
    let b = (1.0 - back * back) / pow(max(1.0 + back * back - 2.0 * back * cos_angle, 1e-3), 1.5);
    return mix(b, a, 0.55);
}

// A colour's brightest channel held to `most`, keeping the colour.
fn limited(c: vec3<f32>, most: f32) -> vec3<f32> {
    return c * min(most / max(max(c.r, max(c.g, c.b)), 1e-6), 1.0);
}

// Where a ray (from the camera along the unit `d`) goes into and out of a sphere: x > y when it misses.
fn sphere_span(centre: vec3<f32>, radius: f32, d: vec3<f32>) -> vec2<f32> {
    let b = dot(centre, d);
    let h = b * b - dot(centre, centre) + radius * radius;
    if h <= 0.0 {
        return vec2<f32>(1.0, 0.0);
    }
    let s = sqrt(h);
    return vec2<f32>(b - s, b + s);
}
