// A thrown body as Universe Sandbox draws a fresh rock: `SRP/Planet`, pass ForwardLit, VS e0 and PS e23 (`CUSTOM_COLOR_ON`)
// (port guide §9.2 row 8; the decompile's `docs/systems/rendering-surface.md` §5.2, §5.5-§5.7, §5.14, §5.18 and
// `rendering-surface/planet-shader.md` §2, §4.2, §9). US's quad-sphere instanced from `throw/draw.rs`'s pooled buffer,
// one draw per level, opaque in the main pass (Bevy's alpha-mask phase: US's queue AlphaTest).
//
// Without its surface tile (P6): the tile's layers are left out, as they are on untouched ground (no crater: `d.z` 0, so
// the height maps' normal and height stand; no liquid, ice, snow or vegetation: a fresh rock has none), and so is the
// heat glow it reads from the tile (the marked hook below). Left out, inactive in play: data colouring, the tool
// outline, the hologram and the cutaway (planet-shader.md §9), US's additional lights (its star point lights, none in a
// world yet) and the eclipse ("blob") shadows. The deformation matrix is the core's tidal shape (`stretched`): with none
// (the identity frame, axes 1) every step of it is exact and the rock is drawn as before, bit for bit.
//
// Frames: the meshes were converted to the game's right-handed render space once, when loaded (`fragments.rs`
// `convert_mesh`), so US's maths runs here unchanged; the records are camera-relative.

// One body (`throw/draw.rs` `RockInstance`; a test reads both files).
struct RockInstance {
    // Camera-relative render-space place.
    position: vec3<f32>,
    // US's `TransformedRadius`: its radius, or 4 px's worth (render units).
    scale: f32,
    // Body to render space (x, y, z, w).
    rotation: vec4<f32>,
    // `_HighColor`, `_MidColor`, `_LowColor` (linear); w `_Contrast`, `_Roughness`, 0.
    high: vec4<f32>,
    mid: vec4<f32>,
    low: vec4<f32>,
    // `_HeightMapMix` (x, y) and `_HeightMapOffsets`' longitudes (z for map A, w for map B).
    mix_offsets: vec4<f32>,
    // `_HeightMapFlips`: (H A, V A, H B, V B).
    flips: vec4<f32>,
    // x, y the two maps' layers; z which collision's light lights it.
    maps: vec4<u32>,
    // Its tidal shape: body frame to the ellipsoid's axes (x, y, z, w), and the semi-axes over its radius (xyz).
    shape_frame: vec4<f32>,
    shape: vec4<f32>,
}

// The frame (`throw/draw/gpu.rs` `RockFrameGpu`): what URP's globals and lights are to US's shader.
struct RockFrameGpu {
    // Render space to clip (US's `unity_MatrixVP`).
    clip_from_world: mat4x4<f32>,
    // xyz the camera in render space (US's `_WorldSpaceCameraPos`).
    camera: vec4<f32>,
    // x the ambient light (SE's `AmbientLighting`: US's SH ambient).
    ambient: vec4<f32>,
    // Per collision: towards its target's sun (w 1 when lit) and the sun's colour times its intensity (US's main light).
    light_dir: array<vec4<f32>, 4>,
    light_color: array<vec4<f32>, 4>,
}

@group(0) @binding(0) var<uniform> rframe: RockFrameGpu;
@group(0) @binding(1) var<storage, read> rocks: array<RockInstance>;
// `planet1_height`..`planet16_height` (R8: US's `.a` is `.r`) and their `_normals` (xyz the normal, a the shape's
// height), one layer each, level 0 only: US reads both with its inline linear repeat sampler at level 0.
@group(0) @binding(2) var height_maps: texture_2d_array<f32>;
@group(0) @binding(3) var normal_maps: texture_2d_array<f32>;
@group(0) @binding(4) var linear_repeat: sampler;

// The `HDRP Planet` material's (rendering-surface.md §6).
const DISPLACEMENT_AMOUNT: f32 = 1.0;
const DISPLACEMENT_EXPONENT: f32 = 0.2;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @builtin(instance_index) instance: u32,
}

struct RockOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // (Tw, t.w)
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) instance: u32,
}

// A unit quaternion's turn of v.
fn turn(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

// A body-frame vector through the tidal shape: stretched by `d.shape` along the axes of `d.shape_frame` (a place or a
// tangent with `power` 1; a normal with -1, the inverse transpose of the same stretch).
fn stretched(d: RockInstance, v: vec3<f32>, power: f32) -> vec3<f32> {
    let inv = vec4<f32>(-d.shape_frame.xyz, d.shape_frame.w);
    let axes = select(1.0 / d.shape.xyz, d.shape.xyz, power > 0.0);
    return turn(d.shape_frame, turn(inv, v) * axes);
}

// The two maps' UVs (VS0:47-60, PS0:283-290): q = flips (1 - 2 uv) + uv + offsets, for map A in xy and map B in zw.
fn map_uvs(d: RockInstance, uv: vec2<f32>) -> vec4<f32> {
    let q = d.flips * (uv.xyxy * -2.0 + 1.0) + uv.xyxy;
    return q + vec4<f32>(d.mix_offsets.z, 0.0, d.mix_offsets.w, 0.0);
}

// The two maps' heights mixed (VS0, PS0:327-338): a negative mix inverts its map.
fn mixed_height(a1: f32, a2: f32, mixes: vec2<f32>) -> f32 {
    let s1 = select(1.0 - a1, a1, mixes.x > 0.0);
    let s2 = select(1.0 - a2, a2, mixes.y > 0.0);
    return s1 * abs(mixes.x) + s2 * abs(mixes.y);
}

// VS e0 (rendering-surface.md §5.2): the sphere pushed in by the normal maps' alpha as far as `_Roughness` lets it, then
// placed; the normal and tangent turned with it (not displaced, as US's).
@vertex
fn vertex(v: Vertex) -> RockOut {
    let d = rocks[v.instance];
    let q = map_uvs(d, v.uv);
    let a1 = textureSampleLevel(normal_maps, linear_repeat, q.xy, d.maps.x, 0.0).a;
    let a2 = textureSampleLevel(normal_maps, linear_repeat, q.zw, d.maps.y, 0.0).a;
    let h = mixed_height(a1, a2, d.mix_offsets.xy);
    // pow(h, 0.2); h = 0 gives 0.
    let disp = exp2(log2(h) * DISPLACEMENT_EXPONENT);
    let k = 1.0 - d.mid.w * DISPLACEMENT_AMOUNT;
    let pd = disp * (v.position - k * v.position) + k * v.position;
    let w = turn(d.rotation, stretched(d, pd, 1.0)) * d.scale + d.position;
    var out: RockOut;
    out.clip = rframe.clip_from_world * vec4<f32>(w, 1.0);
    out.world = w;
    out.normal = normalize(turn(d.rotation, stretched(d, v.normal, -1.0)));
    out.tangent = vec4<f32>(normalize(turn(d.rotation, stretched(d, v.tangent.xyz, 1.0))), v.tangent.w);
    out.uv = v.uv;
    out.instance = v.instance;
    return out;
}

// PS e23 with the tile left out (rendering-surface.md §5.5-§5.7, §5.14).
@fragment
fn fragment(in: RockOut) -> @location(0) vec4<f32> {
    let d = rocks[in.instance];
    let q = map_uvs(d, in.uv);
    let mixes = d.mix_offsets.xy;
    // The height maps' normal (§5.5): each map's xy by its signed mix, flipped with its UVs; z both maps' (not mixed).
    let n1 = textureSampleLevel(normal_maps, linear_repeat, q.xy, d.maps.x, 0.0).xyz * 2.0 - 1.0;
    let b2 = textureSampleLevel(normal_maps, linear_repeat, q.zw, d.maps.y, 0.0).xyz;
    var nx = n1.xy * abs(mixes.x) * sign(mixes.x);
    nx = nx - 2.0 * nx * d.flips.xy;
    var ny = (b2.xy * 2.0 - 1.0) * abs(mixes.y) * sign(mixes.y);
    ny = ny - 2.0 * ny * d.flips.zw;
    let nh = vec3<f32>(nx + ny, n1.z + (b2.z * 2.0 - 1.0));
    // P6: with the tile, the crater normal blends in here (cb = min(100 |d.z|, 1), §5.5) and `elev` loses d.z (§5.6).
    let h1 = textureSampleLevel(height_maps, linear_repeat, q.xy, d.maps.x, 0.0).r;
    let h2 = textureSampleLevel(height_maps, linear_repeat, q.zw, d.maps.y, 0.0).r;
    let elev = mixed_height(h1, h2, mixes);
    // The base colour, `CUSTOM_COLOR_ON` (§5.7): the ramp Low, Mid, High by height, darker on slopes by `_Contrast`.
    let nn = normalize(nh);
    // (nz^20; D3D's `min` drops the NaN a negative z gives, which is 1.)
    let slope = select(1.0, min(exp2(log2(nn.z) * 20.0), 1.0), nn.z >= 0.0);
    let hs = saturate(elev);
    let c = sqrt(saturate(d.high.w * ((hs + slope - 1.0) - hs) + hs));
    var albedo = mix(d.low.rgb, d.mid.rgb, min(2.0 * c, 1.0));
    albedo = mix(albedo, d.high.rgb, max(2.0 * c - 1.0, 0.0));
    // The normal (§5.14): strength 1 (`(n.xy, lerp(1, n.z, 1))`, normalised), tangent to world with the undeformed
    // tangent and the deformed (here: turned) normal.
    let sgn = select(-1.0, 1.0, in.tangent.w > 0.0);
    let b = sgn * cross(in.normal, in.tangent.xyz);
    let n = normalize(in.tangent.xyz * nn.x + b * nn.y + in.normal * nn.z);
    let v = normalize(rframe.camera.xyz - in.world);
    // URP's lit surface (§5.14): dry rock, metallic 0 and smoothness 0 (diffuse albedo x 0.96, F0 0.04, roughness 1),
    // occlusion 1.
    let diffuse = albedo * 0.96;
    // GI: the SH ambient; the glossy environment is black space (as the fragments').
    let gi = vec3<f32>(rframe.ambient.x) * diffuse;
    // The main light, URP's direct BRDF at roughness 1.
    let l4 = rframe.light_dir[d.maps.z];
    let l = l4.xyz;
    let radiance = rframe.light_color[d.maps.z].rgb * (saturate(dot(n, l)) * l4.w);
    let h0 = v + l;
    let hv = h0 * inverseSqrt(max(dot(h0, h0), 0.0));
    let loh = saturate(dot(l, hv));
    let spec = 1.0 / (max(loh * loh, 0.1) * 6.00012) - 0.000061;
    let direct = (spec * 0.04 + diffuse) * radiance;
    // P6: the heat glow from the body's own surface tile (§5.11: the tile's temperature through the blackbody ramp and
    // the brightness curve, with the solids' extra light above US's bloom threshold) is added here; none until then.
    let emission = vec3<f32>(0.0);
    let rgb = min(gi + direct + emission, vec3<f32>(65504.0));
    return vec4<f32>(rgb, 1.0);
}
