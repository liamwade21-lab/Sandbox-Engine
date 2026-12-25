// The Viltrumite mod's broken ground (viltrumite/debris.rs `DebrisMaterial`): the slabs an impact heaves up round its crater and the chunks
// it throws. A mesh is a whole burst; each stone's flight is worked out here from the burst's age and the stone's own hash: thrown, a few
// hops, at rest on the ground's heights round it. Lit as the ground is, from his own light of this frame.

import bevy_pbr::render::mesh_functions::get_tag;
import bevy_pbr::render::view_transformations::position_world_to_clip;
import super::ground_light::{PointLight, lit_surface};
import super::hero_frame::{HeroFrame, HeroLight};
import super::pits::pit_shape;

const SLABS: u32 = 56;
const PIECES: u32 = 190;
const SPOKES: u32 = 8;
const PI: f32 = 3.14159265358979;

struct DebrisBurst {
    // xyz the crater's middle on the ground as it was, from the camera (m), w its age (s).
    at: vec4<f32>,
    // xyz the ground's normal there, w the crater's radius (m; 0: nothing here).
    up: vec4<f32>,
    // x its seed, y gravity (m/s2), z the pit's depth (m), w how many pieces.
    look: vec4<f32>,
    // xyz the way what struck was going along the ground (a share of the throw), w how hot (0..1).
    way: vec4<f32>,
    // rgb the earth's own colour (albedo), w how much of it is earth and not rock (0..1).
    tint: vec4<f32>,
    // x where the ground's colour round it is in `tints` (under 0: nowhere), y the seed it's keyed by.
    skin: vec4<f32>,
    // The ground's height over the plane at `at`: 1.6 radii out, then 4, a spoke each eighth of the way round.
    ground: array<vec4<f32>, 4>,
}

struct DebrisTable {
    // xyz his middle from the camera, w 1 while he's there.
    him: vec4<f32>,
    bursts: array<DebrisBurst, 12>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<storage, read> frame: HeroFrame;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<storage, read> hero_light: HeroLight;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var diff_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var diff_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var norm_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var norm_smp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var<storage, read> table: DebrisTable;
// The lit ground's colour round each crater, as last seen (hero_fx.wesl `dust_tint`).
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var<storage, read> tints: array<vec4<f32>, 96>;

struct Vertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tangent: vec3<f32>,
    // x its face's shade, y how hot, z how near the ground it lies (its underside in shadow).
    @location(3) look: vec3<f32>,
    @location(4) tint: vec3<f32>,
    @location(5) @interpolate(flat) earth: f32,
    // rgb the albedo of what grows or lies on this ground, a how much of it this face carries.
    @location(6) skin: vec4<f32>,
    // How high over the ground's face there (m), for the shade at its foot.
    @location(7) high: f32,
};

fn hash(a: f32, b: f32) -> f32 {
    var q = fract(vec3<f32>(a, b, a) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn across(a: vec3<f32>) -> array<vec3<f32>, 2> {
    let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(a.y) > 0.9);
    let e1 = normalize(cross(a, helper));
    return array<vec3<f32>, 2>(e1, cross(a, e1));
}

fn turned(v: vec3<f32>, axis: vec3<f32>, angle: f32) -> vec3<f32> {
    let c = cos(angle);
    return v * c + cross(axis, v) * sin(angle) + axis * dot(axis, v) * (1.0 - c);
}

// The ground's height over the plane at a place `flat` m from the middle, the pit's shape in it.
fn ground_at(tag: u32, flat: vec2<f32>, radius: f32, depth: f32) -> f32 {
    let d = length(flat) / radius;
    let turn = (atan2(flat.y, flat.x) / (2.0 * PI) + 1.0) * f32(SPOKES);
    let a = u32(floor(turn)) % SPOKES;
    let b = (a + 1u) % SPOKES;
    let k = fract(turn);
    let near = mix(table.bursts[tag].ground[a / 4u][a % 4u], table.bursts[tag].ground[b / 4u][b % 4u], k);
    let far = mix(table.bursts[tag].ground[2u + a / 4u][a % 4u], table.bursts[tag].ground[2u + b / 4u][b % 4u], k);
    let land = select(mix(near, far, clamp((d - 1.6) / 2.4, 0.0, 1.6)), near * d / 1.6, d < 1.6);
    return land + pit_shape(d) * depth;
}

@vertex
fn vertex(v: Vertex) -> VertexOut {
    let tag = min(get_tag(v.instance_index), 11u);
    let at = table.bursts[tag].at;
    let up4 = table.bursts[tag].up;
    let look = table.bursts[tag].look;
    let way = table.bursts[tag].way;
    let piece = u32(v.uv.x + 0.5);
    let id = v.uv.x + look.x * 997.0;
    let radius = up4.w;
    var o: VertexOut;
    if radius <= 0.0 || f32(piece) >= look.w {
        o.clip = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        return o;
    }
    let n = up4.xyz;
    let e = across(n);
    let h1 = hash(id, 1.0);
    let h2 = hash(id, 2.0);
    let h3 = hash(id, 3.0);
    let h4 = hash(id, 4.0);
    let h5 = hash(id, 5.0);
    let h6 = hash(id, 6.0);
    let age = at.w;
    let depth = look.z;
    var flat: vec2<f32>;
    var height: f32;
    var size: vec3<f32>;
    var axis = normalize(vec3<f32>(h4, h5, h6) - 0.5 + vec3<f32>(1e-3, 0.0, 0.0));
    var angle = h1 * 6.0;
    var hot = way.w;
    var lies = 1.0;
    var yaw_c = vec2<f32>(1.0, 0.0);
    // The stone's own frame starts as the ground's.
    var p = v.position;
    var nn = v.normal;
    if piece < SLABS {
        // A plate of the ground round the lip: broken off, heaved up by its inner edge and dropped there, its turf still on it. The
        // big ones stand on the lip; the small ones lie further out.
        let az = (f32(piece) + 0.9 * h1) / f32(SLABS) * 2.0 * PI * 3.0;
        let big = min(radius * mix(0.045, 0.24, h3 * h3 * h3), 0.7 + 0.085 * radius);
        let out = mix(0.93, 1.45, h2 * h2) - 0.25 * big / radius;
        flat = vec2<f32>(cos(az), sin(az)) * radius * out;
        // (Never one between the camera and him: it lies down as the view comes round.)
        let here = at.xyz + e[0] * flat.x + e[1] * flat.y;
        let along = clamp(dot(here, table.him.xyz) / max(dot(table.him.xyz, table.him.xyz), 1.0), 0.0, 0.92);
        let lies_down = table.him.w * (1.0 - smoothstep(0.6 * big + 0.4, 1.3 * big + 1.4, length(here - table.him.xyz * along)));
        size = vec3<f32>(big * mix(0.7, 1.2, h4), max(big * mix(0.16, 0.34, h5), 0.03), big * mix(0.8, 1.5, h6));
        let rise = 1.0 - exp(-age * 26.0);
        let steep = smoothstep(1.4, 0.95, out);
        height = ground_at(tag, flat, radius, depth) + size.y * mix(-1.2, 0.1, rise * (1.0 - lies_down)) + big * 0.18 * steep * rise * (1.0 - lies_down);
        axis = normalize(vec3<f32>(-sin(az), 0.0, cos(az)) + 0.5 * vec3<f32>(h4 - 0.5, 0.0, h5 - 0.5));
        angle = -mix(0.06, 0.62, h2 * 0.4 + 0.6 * h6) * mix(0.35, 1.0, steep) * (1.0 - lies_down) * rise * (1.0 + 0.3 * exp(-age * 7.0) * sin(age * 34.0));
        // (Turned to face the bowl, then a little any way.)
        let yaw = -az + (h4 - 0.5) * 0.9;
        yaw_c = vec2<f32>(cos(yaw), sin(yaw));
        hot *= 0.6;
    } else {
        // A chunk: thrown at about 45 degrees, the small ones faster and further.
        let small = pow(h3, 0.45);
        let az = h1 * 2.0 * PI;
        let el = mix(0.55, 1.25, h2);
        let throw_ms = sqrt(look.y * radius) * mix(0.9, 2.7, h4) * mix(0.7, 1.15, small) + 1.5;
        let big = max(radius * mix(0.075, 0.010, small), 0.035) * mix(0.7, 1.4, h5);
        // (Out of the ground, not lying on it in the frame of the blow.)
        size = vec3<f32>(big * mix(0.7, 1.2, h6), big * mix(0.6, 1.0, h1), big) * smoothstep(0.0, 0.05, age);
        flat = vec2<f32>(cos(az), sin(az)) * radius * 0.75 * sqrt(h6);
        var vf = vec2<f32>(cos(az), sin(az)) * cos(el) * throw_ms + vec2<f32>(dot(way.xyz, e[0]), dot(way.xyz, e[1])) * throw_ms * mix(0.4, 1.3, h5);
        var vu = sin(el) * throw_ms;
        var t = age;
        let g = max(look.y, 0.05);
        // From the pit's floor up; each hop lands on the ground there.
        height = ground_at(tag, flat, radius, 0.0);
        var spin_t = 0.0;
        lies = 0.0;
        for (var hop = 0; hop < 4; hop++) {
            // Where this hop comes down: on the level, then set right by the ground there.
            let guess = flat + vf * (2.0 * vu / g);
            let there = ground_at(tag, guess, radius, depth);
            let drop = vu * vu - 2.0 * g * (there - height);
            let flight = (vu + sqrt(max(drop, 0.0))) / g;
            if t < flight || hop == 3 {
                let s = min(t, flight);
                height = select(height + vu * s - 0.5 * g * s * s, there, t >= flight);
                flat += vf * s;
                spin_t += s;
                lies = select(0.0, 1.0, t >= flight);
                break;
            }
            t -= flight;
            spin_t += flight;
            flat = guess;
            height = there;
            vu = sqrt(max(drop, 0.0)) * mix(0.18, 0.4, h2);
            vf *= mix(0.3, 0.6, h5);
            if vu < 0.35 {
                lies = 1.0;
                break;
            }
        }
        // (Half in the ground where it lies: no plane is as level as that.)
        height += big * mix(0.55, 0.18, lies);
        angle += spin_t * mix(4.0, 17.0, h6) * mix(1.0, 0.45, 1.0 - small);
        hot *= exp(-age * mix(0.3, 1.1, small));
    }
    p = p * size;
    nn = normalize(v.normal / max(size, vec3<f32>(1e-4)));
    p = turned(vec3<f32>(p.x * yaw_c.x + p.z * yaw_c.y, p.y, p.z * yaw_c.x - p.x * yaw_c.y), axis, angle);
    nn = turned(vec3<f32>(nn.x * yaw_c.x + nn.z * yaw_c.y, nn.y, nn.z * yaw_c.x - nn.x * yaw_c.y), axis, angle);
    let basis = mat3x3<f32>(e[0], n, e[1]);
    let world = at.xyz + basis * (vec3<f32>(flat.x, height, flat.y) + p);
    o.clip = position_world_to_clip(world);
    o.world_normal = basis * nn;
    // The texture laid on the way each face looks.
    let a = abs(v.normal);
    let q = v.position * size;
    var uv = q.xz;
    var tangent = vec3<f32>(1.0, 0.0, 0.0);
    if a.x > a.y && a.x > a.z {
        uv = q.zy;
        tangent = vec3<f32>(0.0, 0.0, 1.0);
    } else if a.z > a.y {
        uv = q.xy;
    }
    o.uv = uv * mix(0.35, 0.8, h4) / max(0.35 * max(size.x, size.z), 0.25) * 0.5 + h5;
    o.tangent = basis * turned(vec3<f32>(tangent.x * yaw_c.x + tangent.z * yaw_c.y, tangent.y, tangent.z * yaw_c.x - tangent.x * yaw_c.y), axis, angle);
    o.look = vec3<f32>(v.uv.y, hot, lies);
    var soil = table.bursts[tag].tint.rgb;
    var on_top = vec4<f32>(0.0);
    let key = table.bursts[tag].skin;
    if key.x >= 0.0 {
        let seen = tints[min(u32(key.x), 95u)];
        // The ground's own albedo: what was seen of it over the light on it (none by night: then the earth's own colour stands in).
        let e_level = hero_light.sun.rgb * max(dot(n, normalize(frame.light.sun_dir.xyz)), 0.0) + hero_light.sky.rgb + hero_light.flat_e.rgb;
        if seen.w == key.y && dot(e_level, vec3<f32>(1.0)) > 1e-4 {
            let ground = clamp((seen.rgb - hero_light.haze_a.rgb) / max(hero_light.haze_t.rgb, vec3<f32>(0.05)) * PI / max(e_level, vec3<f32>(1e-5)), vec3<f32>(0.015), vec3<f32>(0.9));
            soil = soil_under(ground);
            on_top = vec4<f32>(ground, 1.0);
        }
    }
    // Turf on the plates' tops, and on one side of some of the chunks.
    on_top.w *= smoothstep(0.75, 0.93, v.normal.y) * select(step(0.62, h2), 1.0, piece < SLABS);
    o.skin = on_top;
    o.tint = soil * mix(0.8, 1.2, h2);
    o.earth = clamp(table.bursts[tag].tint.w * mix(0.4, 1.4, h4) + select(0.0, 0.35, piece < SLABS), 0.0, 1.0);
    o.high = height + p.y - ground_at(tag, flat + p.xz, radius, depth);
    return o;
}

// (hero_fx.wesl `soil_under`.)
fn soil_under(c: vec3<f32>) -> vec3<f32> {
    let sum = max(c.r + c.g + c.b, 1e-6);
    let grown = smoothstep(0.345, 0.405, c.g / sum);
    return mix(c, vec3<f32>(1.14, 0.94, 0.74) * sum / 3.0 * 0.82, grown);
}

@fragment
fn fragment(in: VertexOut) -> @location(0) vec4<f32> {
    let n0 = normalize(in.world_normal);
    let t = normalize(in.tangent - n0 * dot(in.tangent, n0) + vec3<f32>(1e-5, 0.0, 0.0));
    let b = cross(n0, t);
    let bump = textureSample(norm_tex, norm_smp, in.uv).xyz * 2.0 - 1.0;
    let n = normalize(t * bump.x * 0.8 + b * bump.y * 0.8 + n0 * max(bump.z, 0.3));
    let stone = textureSample(diff_tex, diff_smp, in.uv).rgb;
    let lum = dot(stone, vec3<f32>(0.33));
    // Bedrock (its own grey turned towards the ground's colour), with the earth it came out of on it: more on what looked up, and what
    // grew there still on its top.
    let up = normalize(frame.up.xyz);
    let soil_lum = max(dot(in.tint, vec3<f32>(0.33)), 0.01);
    let bed = mix(vec3<f32>(lum), stone, 0.35) * 1.75 * mix(vec3<f32>(1.0), in.tint / soil_lum, 0.55);
    let earthy = clamp(in.earth + 0.35 * dot(n0, up) + 1.6 * (0.16 - lum), 0.0, 1.0);
    let grain = 0.45 + 2.6 * lum;
    var rock = mix(bed, in.tint * grain, earthy);
    rock = mix(rock, in.skin.rgb * (0.7 + 1.4 * lum), clamp(in.skin.a * 1.6 - 1.4 * lum, 0.0, 1.0));
    // In the shade at its foot where it lies, and its underside with it.
    let foot = mix(1.0, mix(0.35, 1.0, smoothstep(-0.05, 0.22, in.high)), in.look.z);
    let albedo = rock * mix(0.85, 1.12, in.look.x);
    let pl = PointLight(hero_light.sun.rgb, vec4<f32>(hero_light.sky.rgb * foot, hero_light.sky.w), hero_light.flat_e.rgb * foot, hero_light.haze_t.rgb, hero_light.haze_a.rgb);
    let l = normalize(frame.light.sun_dir.xyz);
    var c = lit_surface(pl, l, albedo, n, up, 0.0, 0.0);
    // The lit ground round it throws its light back up into its shaded side.
    let back = (hero_light.sun.rgb * max(dot(l, up), 0.0) + hero_light.sky.rgb) * in.tint;
    c += albedo / PI * back * (0.5 - 0.42 * dot(n, up)) * foot * hero_light.haze_t.rgb;
    let heat = in.look.y * smoothstep(0.75, 0.2, lum + 0.3 * in.look.x);
    c += vec3<f32>(1.0, 0.16 + 0.42 * heat, 0.02 + 0.2 * heat * heat) * heat * heat * 7.0;
    return vec4<f32>(c, 1.0);
}
