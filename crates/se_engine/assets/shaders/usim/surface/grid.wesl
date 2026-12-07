// What every surface kernel repeats (architecture-throw.md B5; SI = the decompile's docs/systems/surface-impacts.md,
// STF = surface-thermal-fluids.md). The kernels are ported from the D3D disassembly (`<kernel>__v0.asm`, the code US
// runs and the code the decompile's f32 oracles emulate), op for op; the constants are the exact values of the
// shaders' own binaries (the naga translations and the .dxbc), not the six digits the disassembly prints.
//
// The game composes a kernel by appending this file to it and dropping its `import` line (throw/surface/kernels.rs),
// so nothing here may clash with a kernel's names.

const PI: f32 = 3.1415927;
const TAU: f32 = 6.2831855;
const HALF_PI: f32 = 1.5707964;
const FOUR_PI: f32 = 12.566371;
const INV_PI: f32 = 0.31830987;
const SIGMA: f32 = 0.000000056704;
const FLT_MAX: f32 = 3.4028235e38;

// The kernel fixes' bits (se_core `surface::jobs` QUIRK_*), the word after US's cbuffer: 0 is US.
const QUIRK_T2_2: u32 = 1u;
const QUIRK_T2_3: u32 = 2u;
const QUIRK_T2_7_JOINT_PHASE_CAP: u32 = 4u;
const QUIRK_T2_7_BOILING_POINT: u32 = 8u;
const QUIRK_T2_9_FLOW_LIMITER_LIQUID: u32 = 16u;
const QUIRK_T2_9_FLOW_LIMITER_GAS: u32 = 32u;

// A NaN by its bits (WGSL lets a compiler assume no NaN reaches `x != x`).
fn is_nan(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u;
}

// D3D: saturate of a NaN is 0.
fn d3d_sat(x: f32) -> f32 {
    return select(clamp(x, 0.0, 1.0), 0.0, is_nan(x));
}

// D3D: min and max ignore a NaN operand.
fn d3d_min(a: f32, b: f32) -> f32 {
    if is_nan(a) {
        return b;
    }
    if is_nan(b) {
        return a;
    }
    return min(a, b);
}

fn d3d_max(a: f32, b: f32) -> f32 {
    if is_nan(a) {
        return b;
    }
    if is_nan(b) {
        return a;
    }
    return max(a, b);
}

fn d3d_max4(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(d3d_max(a.x, b.x), d3d_max(a.y, b.y), d3d_max(a.z, b.z), d3d_max(a.w, b.w));
}

// D3D: `ftou` of a NaN or a negative is 0, of 2^32 or more 0xffffffff.
fn d3d_ftou(x: f32) -> u32 {
    if is_nan(x) || x <= 0.0 {
        return 0u;
    }
    if x >= 4294967296.0 {
        return 0xffffffffu;
    }
    return u32(x);
}

// D3D: `ftoi` of a NaN is 0, out of range clamps.
fn d3d_ftoi(x: f32) -> i32 {
    if is_nan(x) {
        return 0;
    }
    if x >= 2147483648.0 {
        return 2147483647;
    }
    if x <= -2147483648.0 {
        return -2147483647 - 1;
    }
    return i32(x);
}

// fxc's fmod as the tile maths writes it (`mul; ge; movc; div 1/s; mul; frc; mul`): the sign follows `a·b`.
fn fmod_a(a: f32, b: f32) -> f32 {
    let s = select(-b, b, a * b >= -(a * b));
    return fract((1.0 / s) * a) * s;
}

// fxc's other fmod (`div; ge; frc |x|; movc; mul`), the reductions' and the temperature kernels' row maths.
fn fmod_b(a: f32, b: f32) -> f32 {
    let x = a / b;
    let f = fract(abs(x));
    return select(-f, f, x >= -x) * b;
}

// SI §3.1: tile `a`'s first texel, `(ftou(fmod(a, G)), ftou(floor(a / G)))` back in floats.
fn tile_origin(a: f32, g: f32) -> vec2<f32> {
    let col = fmod_a(a, g);
    let row = floor(a / g);
    return vec2<f32>(f32(d3d_ftou(col)), f32(d3d_ftou(row)));
}

// SI §3.1: the texel thread `id` covers in tile `a`: `ftou(origin·TS + id)`.
fn tile_texel(a: f32, g: f32, ts: vec2<f32>, id: vec2<u32>) -> vec2<u32> {
    let o = tile_origin(a, g);
    return vec2<u32>(d3d_ftou(o.x * ts.x + f32(id.x)), d3d_ftou(o.y * ts.y + f32(id.y)));
}

// FR T2.3: a record whose atlas index is outside `0 <= a < G²` is skipped with the fix's bit on (US writes tile 0, or
// outside the atlas).
fn atlas_skip(a: f32, g: f32, quirks: u32) -> bool {
    return (quirks & QUIRK_T2_3) != 0u && (a < 0.0 || a >= g * g);
}

// fxc's atan polynomial in t² (`mad` chain: 0.0208351, −0.085133, 0.180141, −0.3302995, 0.999866).
fn fxc_atan_poly(t2: f32) -> f32 {
    var p = t2 * 0.0208351 + -0.085133;
    p = t2 * p + 0.180141;
    p = t2 * p + -0.3302995;
    return t2 * p + 0.999866;
}

// fxc's acos (`sqrt(1 − |x|)` times a cubic; the far half by `π − 2·...`), as SurfaceTemperature and HeatArea have it.
fn fxc_acos(x: f32) -> f32 {
    let ax = abs(x);
    let s = sqrt(-ax + 1.0);
    var p = ax * -0.0187293 + 0.074261;
    p = p * ax + -0.2121144;
    p = p * ax + 1.5707288;
    let far = select(0.0, (s * p) * -2.0 + PI, x < -x);
    return p * s + far;
}

// The haversine half angle `atan2(√h, √(1 − h))` by fxc's atan (ImpactArea.asm 241-257, ImpactInfluence 38-54, HeatArea
// 40-56): the great-circle angle is twice it.
fn hav_angle(h: f32) -> f32 {
    let s = sqrt(h);
    let c = sqrt(-h + 1.0);
    let a = d3d_min(c, s);
    let b = d3d_max(c, s);
    let t = (1.0 / b) * a;
    let t2 = t * t;
    let p = fxc_atan_poly(t2);
    let swap = select(0.0, (p * t) * -2.0 + HALF_PI, c < s);
    return t * p + swap;
}

// The solid angle of a band row (`|sin(j·dLat + π/2) + sin(−((j·dLat + dLat) + π/2))|·dLon`, STF §5.2.2 `area`, the
// reductions' weight): j a row of the tile, dLat = π/TSy, dLon = 2π/TSx.
fn band_area(j: f32, dlat: f32, dlon: f32) -> f32 {
    let a = sin(j * dlat + HALF_PI);
    let b = sin(-((j * dlat + dlat) + HALF_PI));
    return dlon * abs(b + a);
}

// The reductions' local row of a source row (`fmod`, then `ftou`, then back), as each reduction kernel computes it.
fn local_row(y: f32, tsy: f32) -> f32 {
    return f32(d3d_ftou(fmod_b(y, tsy)));
}

// D3D drops an out-of-range texture write and reads 0 out of range; a Vulkan device clamps or writes elsewhere.
fn inside(p: vec2<u32>, dims: vec2<u32>) -> bool {
    return p.x < dims.x && p.y < dims.y;
}

// STF §5.4's neighbour addressing (MaterialOutFlow/InFlow/Diffusion `.asm` 28-58, ComputeNormals 32-89): the texel
// (dx, dy) away from global texel `p` inside its own tile. The column wraps in longitude; a row past a pole is the same
// row again with the column mirrored (`x → TSx − 1 − x`, not +180°). The asm works in floats on whole numbers, so every
// step here is exact as it is there.
fn neighbour(p: vec2<u32>, ts: vec2<f32>, dx: f32, dy: f32) -> vec2<u32> {
    let pf = vec2<f32>(p);
    let tile = floor(pf / ts);
    var x = fmod_a(pf.x, ts.x) + dx;
    let y = fmod_a(pf.y, ts.y) + dy;
    x = select(x, 0.0, x >= ts.x);
    x = select(x, ts.x - 1.0, x < 0.0);
    let pole = y >= ts.y || y < 0.0;
    x = select(x, (ts.x - 1.0) - x, pole);
    // S (dy −1) steps back up to row 0, N (dy +1) back down to the last row.
    let yy = select(y, y - dy, pole);
    return vec2<u32>(d3d_ftou(tile.x * ts.x + x), d3d_ftou(tile.y * ts.y + yy));
}

// The tile's (dLon, dLat) as the fluid, phase and volume kernels compute them: `(2π, π) / float(uint(TS))`.
fn cell_angles(ts: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(TAU / f32(d3d_ftou(ts.x)), PI / f32(d3d_ftou(ts.y)));
}

// A texel's local row inside its tile (`fmod` of the global row, the asm's `frc` path).
fn local_y(p: vec2<u32>, ts: vec2<f32>) -> f32 {
    return fmod_a(f32(p.y), ts.y);
}
