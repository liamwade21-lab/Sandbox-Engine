// Pits punched in the ground (terrain/pits.rs, which has the same shape for walking on): the ground's vertices and the plants' follow
// them. No bindings here: planet.wesl and scatter.wesl each bind the one table.

const PITS: u32 = 16;
const REACH: f32 = 1.75;
const LIP: f32 = 0.24;

struct Pit {
    // xyz its middle on the ground as it was, from the camera (m, render axes), w its radius.
    at: vec4<f32>,
    // xyz the ground's up there, w its depth (m).
    up: vec4<f32>,
    // The same in the body's axes.
    at_body: vec4<f32>,
    up_body: vec4<f32>,
}

// A blow through the air, for what stands on the ground: a front growing from a point that bends the trees as it passes.
struct Gust {
    // xyz where from, from the camera (m, render axes), w how far the front has got (m).
    at: vec4<f32>,
    // xyz the way it was thrown (a clap), w the cosine of how far round that it reaches (under -1: all round).
    way: vec4<f32>,
    // x how far it throws a treetop near it (share of the tree's height), y how fast it goes (m/s), z where it has halved (m), w unused.
    look: vec4<f32>,
}

struct PitTable {
    // x how many pits, y how many gusts.
    head: vec4<f32>,
    pits: array<Pit, 16>,
    gusts: array<Gust, 8>,
}

// Where a gust has the top of something standing at `p` (from the camera): the way it's thrown, as a share of its height. Struck as the
// front arrives, it whips over, back past upright, and settles. `stiff` tells one from another (0..1).
fn gust_push(g: Gust, p: vec3<f32>, up: vec3<f32>, stiff: f32) -> vec3<f32> {
    let off = p - g.at.xyz;
    let d = length(off);
    let since = (g.at.w - d) / g.look.y;
    if since <= 0.0 || since > 4.0 {
        return vec3<f32>(0.0);
    }
    let dir = off / max(d, 0.1);
    var share = 1.0 / (1.0 + d / g.look.z);
    if g.way.w > -1.0 {
        share *= smoothstep(g.way.w - 0.2, g.way.w + 0.2, dot(dir, g.way.xyz));
    }
    let flat = dir - up * dot(dir, up);
    let swing = (1.0 - exp(-since * 22.0)) * exp(-since * mix(1.4, 2.4, stiff)) * cos(since * mix(4.2, 7.5, stiff));
    return flat / max(length(flat), 0.15) * g.look.x * share * swing;
}

// How far the ground stands from where it was, as a share of the depth, `x` radii from the middle (terrain/pits.rs `shape`).
fn pit_shape(x: f32) -> f32 {
    if x >= REACH {
        return 0.0;
    }
    let deep = 1.0 - min(x * x, 1.0);
    let width = select(0.34, 0.20, x < 1.02);
    let u = (x - 1.02) / width;
    let edge = clamp((REACH - x) / 0.35, 0.0, 1.0);
    return LIP * exp(-u * u) * edge * edge * (3.0 - 2.0 * edge) - deep * deep;
}

// One pit's share at `p` from the camera: its middle, up, radius and depth given.
fn pit_one(p: vec3<f32>, at: vec4<f32>, up: vec4<f32>) -> f32 {
    let q = p - at.xyz;
    let h = dot(q, up.xyz);
    // (Only the ground it was dug in: not a cliff's top over it.)
    if abs(h) > 4.0 * at.w + 12.0 {
        return 0.0;
    }
    return pit_shape(length(q - up.xyz * h) / at.w) * up.w;
}
