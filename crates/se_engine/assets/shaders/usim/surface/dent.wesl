// The dent a collision left in a body's ground (architecture-throw.md B9; throw/surface/draw.rs says what the draw maps
// hold): the draw maps' `state` texture read as the ground's vertices read it. ONE place for it: the ground
// (planet.wesl), what stands on it (scatter.wesl `drawn_vertex`) and the GPU test of the CPU copy
// (throw/surface/walk.rs, which samples the same arithmetic in Rust) all import these functions. Imports nothing.
//
// `t0`, `t1`, `t2` are the rows of the turn from the body frame to the tile's (`mapping.rs`); `size` the maps' tile
// size (w, h) in texels; `state` the draw map (x the dent from the start in metres, up; the last row h each pole's mean,
// x 0 the south, 1 the north).

const DENT_PI: f32 = 3.14159265359;

// The draw maps' texel coordinates of a body-frame direction (the tile mapping, throw/surface/mapping.rs `tile_uv`): x in
// [0, w), y in [0, h], texel (i, j) at (i, j), row 0 the south pole.
fn dent_coord(t0: vec3<f32>, t1: vec3<f32>, t2: vec3<f32>, size: vec2<f32>, b: vec3<f32>) -> vec2<f32> {
    let p = vec3<f32>(dot(t0, b), dot(t1, b), dot(t2, b));
    let u = 0.5 + atan2(-p.x, p.z) / (2.0 * DENT_PI);
    let v = 0.5 + asin(clamp(p.y, -1.0, 1.0)) / DENT_PI;
    return vec2<f32>(fract(u) * size.x, v * size.y);
}

// A state texel by its (column, row), wrapping round the body; past a pole the far side's, half a turn round; on
// either pole its mean (one value for every vertex that meets there).
fn dent_state(state: texture_2d<f32>, size: vec2<f32>, x: i32, j: i32) -> vec4<f32> {
    let w = i32(size.x);
    let h = i32(size.y);
    var xx = x;
    var jj = j;
    if jj < 0 {
        jj = -jj;
        xx += w / 2;
    }
    if jj > h {
        jj = 2 * h - jj;
        xx += w / 2;
    }
    if jj == 0 {
        return textureLoad(state, vec2<i32>(0, h), 0);
    }
    if jj == h {
        return textureLoad(state, vec2<i32>(1, h), 0);
    }
    return textureLoad(state, vec2<i32>(((xx % w) + w) % w, jj), 0);
}

// Catmull-Rom's weights at `t` (an interpolating cubic: the dent passes through every texel, and on a pole it is the
// pole's one value) and their slopes.
fn dent_cr(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return 0.5 * vec4<f32>(-t3 + 2.0 * t2 - t, 3.0 * t3 - 5.0 * t2 + 2.0, -3.0 * t3 + 4.0 * t2 + t, t3 - t2);
}

fn dent_cr_slope(t: f32) -> vec4<f32> {
    let t2 = t * t;
    return 0.5 * vec4<f32>(-3.0 * t2 + 4.0 * t - 1.0, 9.0 * t2 - 10.0 * t, -9.0 * t2 + 8.0 * t + 1.0, 3.0 * t2 - 2.0 * t);
}

// The dent (m) at texel coordinate `c`, bicubic (Catmull-Rom: smooth across texels, a texel being 20 to 40 km on
// Earth), and its slope per texel along x (east) and y (north). Everything that places the ground's vertices uses this.
fn dent_displacement(state: texture_2d<f32>, size: vec2<f32>, c: vec2<f32>) -> vec3<f32> {
    let f = floor(c);
    let t = c - f;
    let i = vec2<i32>(f);
    let wx = dent_cr(t.x);
    let sx = dent_cr_slope(t.x);
    let wy = dent_cr(t.y);
    let sy = dent_cr_slope(t.y);
    var out = vec3<f32>(0.0);
    for (var r = 0; r < 4; r++) {
        let row = vec4<f32>(dent_state(state, size, i.x - 1, i.y - 1 + r).x, dent_state(state, size, i.x, i.y - 1 + r).x, dent_state(state, size, i.x + 1, i.y - 1 + r).x, dent_state(state, size, i.x + 2, i.y - 1 + r).x);
        let v = dot(row, wx);
        out += vec3<f32>(v * wy[r], dot(row, sx) * wy[r], v * sy[r]);
    }
    return out;
}

// A texel of the draw maps' `look` array by its (column, row), wrapping round the body, the rows clamped.
fn dent_look(look: texture_2d_array<f32>, size: vec2<f32>, x: i32, j: i32, layer: i32) -> vec4<f32> {
    let w = i32(size.x);
    let h = i32(size.y);
    return textureLoad(look, vec2<i32>(((x % w) + w) % w, clamp(j, 0, h - 1)), layer, 0);
}

// The bilinear weights of the four texels round texel coordinate `c` (from its floor: (i, j), (i+1, j), (i, j+1),
// (i+1, j+1)).
fn dent_bilinear(c: vec2<f32>) -> vec4<f32> {
    let ft = c - floor(c);
    return vec4<f32>((1.0 - ft.x) * (1.0 - ft.y), ft.x * (1.0 - ft.y), (1.0 - ft.x) * ft.y, ft.x * ft.y);
}

// What still stands at texel coordinate `c` by US's own tests (the draw maps' `look` layer 3, bilinear): x the
// vegetation's share (rendering-surface.md §5.8), y a settlement's (§5.12), z how much of SE's sea is drawn (the
// simulation's liquid where the ground changed), w exposed melt. Untouched ground returns (1, 1, 1, 0).
fn dent_alive(look: texture_2d_array<f32>, size: vec2<f32>, c: vec2<f32>) -> vec4<f32> {
    let i = vec2<i32>(floor(c));
    let k = dent_bilinear(c);
    let a = dent_look(look, size, i.x, i.y, 3) * k.x + dent_look(look, size, i.x + 1, i.y, 3) * k.y + dent_look(look, size, i.x, i.y + 1, 3) * k.z + dent_look(look, size, i.x + 1, i.y + 1, 3) * k.w;
    return a;
}
