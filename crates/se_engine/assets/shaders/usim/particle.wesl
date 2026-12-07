// What Universe Sandbox's two fragment shaders share (`SRP/Particles` for solid fragments, `SRP/Transparent Particles`
// for gas; the decompile's `shaders/render/SRP_Particles/`, `SRP_Transparent_Particles/`, notes in
// `data/t16/shader_solid_gas.md`): the 112-byte instance record, the frame's values, and the vertex maths both vertex
// stages do (their `p0_vs_dx_e2.asm`). `fragments.wesl` and `gas.wesl` import from here; `throw/fragments.rs` writes
// the records (its `InstanceData`, `FrameGpu`: tests read both files).
//
// Frames: the records are in the game's render space (the camera at the origin, right-handed). The meshes were
// converted to it once, when loaded (`fragments.rs` `convert_mesh`: z negated, triangles reversed, tangent w negated),
// so US's maths runs here unchanged.

// US's `StandardParticleRenderer.InstanceData` (RF §3.1), byte for byte. WGSL cannot start a vec4 at byte 12, so the
// fields that do are split into a first scalar and the rest.
struct InstanceData {
    // Camera-relative render-space place (US's `TransformedPosition`).
    position: vec3<f32>,
    // The unit quaternion (x, y, z, w).
    rotation_x: f32,
    rotation_yzw: vec3<f32>,
    // Uniform: max(radius, MinimumSize * PixelScale) in render units.
    scale_x: f32,
    scale_yz: vec2<f32>,
    // `GeometryColor`, linear.
    color_rg: vec2<f32>,
    color_ba: vec2<f32>,
    // A custom blackbody colour, a = 1 when used (never for fragments).
    custom_blackbody_color_rg: vec2<f32>,
    custom_blackbody_color_ba: vec2<f32>,
    // clamp(CustomRadiativeFlux / 1000, 0, 65536) * EmitsLight.
    custom_blackbody_intensity: f32,
    // x temperature (K), y 0.75 (unused), z optical depth (t/m^2), w clamp01(80000 / g / R).
    data_a_x: f32,
    data_a_yzw: vec3<f32>,
    // x `DoubleData.y`, y coverage^2, z lifetime used (1 - E/E0), w the batch's fade.
    data_b_x: f32,
    data_b_yzw: vec3<f32>,
    // Written as 1, read by neither shader (RF §2.3).
    soft_particle_fade: f32,
}

// The frame (ours: what URP's globals and lights are to US's shaders).
struct FrameGpu {
    // Render space to clip (US's `unity_MatrixVP`).
    clip_from_world: mat4x4<f32>,
    // xyz the camera in render space (US's `_WorldSpaceCameraPos`); w unused.
    camera: vec4<f32>,
    // The view's projection as view depth from the depth buffer: d = y / (raw + x) (`fragments/gpu.rs`); zw unused.
    depth: vec4<f32>,
    // x the ambient light (SE's `AmbientLighting`: US's SH ambient); yzw unused.
    ambient: vec4<f32>,
    // The hit ground's glow knee (`tune::GLOW_KNEE_K`, `GLOW_STEP`, `GLOW_MAX`; `blackbody.wesl` `knee_glow`); w unused.
    knee: vec4<f32>,
    // Per collision: towards its target's sun (w 1 when lit) and the sun's colour times its intensity: US's main light
    // (`_MainLightPosition`, `_MainLightColor`).
    light_dir: array<vec4<f32>, 4>,
    light_color: array<vec4<f32>, 4>,
    // Per collision: x its sun's surface temperature (K), y its sun's surface radiance in the light's units (what a
    // glow from `knee_glow` is multiplied by: `fragments::Collisions`); zw unused.
    light_star: array<vec4<f32>, 4>,
}

@group(0) @binding(0) var<uniform> pframe: FrameGpu;
@group(0) @binding(1) var<storage, read> instances: array<InstanceData>;
// Per instance, which collision's light lights it (an index into `pframe.light_dir`).
@group(0) @binding(2) var<storage, read> light_index: array<u32>;
// US's textures (`assets/usim/textures`, as stored: rows in Unity's order, sampled with US's own UVs).
// `stones_color` (sRGB; a: occlusion) and `stones_normal_smoothness` (linear): the solids (`_DiffuseMap`, `_NormalMap`).
@group(0) @binding(3) var diffuse_map: texture_2d<f32>;
@group(0) @binding(4) var normal_map: texture_2d<f32>;
// `LDR_Blackbody_Temperature_Ramp` (sRGB), read at column 0 with linear clamp (both shaders' inline sampler 85).
@group(0) @binding(5) var ramp_map: texture_2d<f32>;
// `gas_particle_noise` and `glow_04` (sRGB): the gas, through the inline sampler 2 (trilinear repeat).
@group(0) @binding(6) var noise_map: texture_2d<f32>;
@group(0) @binding(7) var glow_map: texture_2d<f32>;
// Trilinear clamp (the stones' maps' own sampler, and the ramp's) and trilinear repeat.
@group(0) @binding(8) var clamp_sampler: sampler;
@group(0) @binding(9) var repeat_sampler: sampler;

// What URP's GI sees in space here: no reflection probe or sky cube, so the glossy environment is black (ours; the
// SH ambient is `pframe.glow.y`).
const ENVIRONMENT: vec3<f32> = vec3<f32>(0.0, 0.0, 0.0);

fn rotation(d: InstanceData) -> vec4<f32> {
    return vec4<f32>(d.rotation_x, d.rotation_yzw);
}

fn scale(d: InstanceData) -> vec3<f32> {
    return vec3<f32>(d.scale_x, d.scale_yz);
}

fn color(d: InstanceData) -> vec4<f32> {
    return vec4<f32>(d.color_rg, d.color_ba);
}

fn custom_blackbody_color(d: InstanceData) -> vec4<f32> {
    return vec4<f32>(d.custom_blackbody_color_rg, d.custom_blackbody_color_ba);
}

fn data_a(d: InstanceData) -> vec4<f32> {
    return vec4<f32>(d.data_a_x, d.data_a_yzw);
}

fn data_b(d: InstanceData) -> vec4<f32> {
    return vec4<f32>(d.data_b_x, d.data_b_yzw);
}

// The rows of M = diag(s) * R(q), each with the place's component in w, so that W = (dot(row, (v, 1)))
// (SRP_Particles/p0_vs_dx_e2.asm l.67-103; SRP_Transparent_Particles/p0_vs_dx_e2.asm l.60-97).
struct Rows {
    x: vec4<f32>,
    y: vec4<f32>,
    z: vec4<f32>,
}

fn instance_rows(d: InstanceData) -> Rows {
    let q = rotation(d);
    let s = scale(d);
    let p = d.position;
    let xx = q.x * q.x;
    let yy = q.y * q.y;
    let zz = q.z * q.z;
    let xy = q.x * q.y;
    let xz = q.x * q.z;
    let yz = q.y * q.z;
    let wx = q.w * q.x;
    let wy = q.w * q.y;
    let wz = q.w * q.z;
    var r: Rows;
    r.x = vec4<f32>(s.x * vec3<f32>(1.0 - 2.0 * (yy + zz), 2.0 * (xy - wz), 2.0 * (xz + wy)), p.x);
    r.y = vec4<f32>(s.y * vec3<f32>(2.0 * (xy + wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz - wx)), p.y);
    r.z = vec4<f32>(s.z * vec3<f32>(2.0 * (xz - wy), 2.0 * (yz + wx), 1.0 - 2.0 * (xx + yy)), p.z);
    return r;
}

// W = M v + P (asm l.88-104).
fn world_of(r: Rows, v: vec3<f32>) -> vec3<f32> {
    let v4 = vec4<f32>(v, 1.0);
    return vec3<f32>(dot(r.x, v4), dot(r.y, v4), dot(r.z, v4));
}

// Tw = normalize(M t) with max(dot, 0) before the inverse square root (SRP_Particles asm l.108-114).
fn tangent_of(r: Rows, t: vec3<f32>) -> vec3<f32> {
    let w = vec3<f32>(dot(r.x.xyz, t), dot(r.y.xyz, t), dot(r.z.xyz, t));
    return w * inverseSqrt(max(dot(w, w), 0.0));
}

// Nw = normalize(inverse(M)^T n), the inverse from cofactors over the determinant (SRP_Particles asm l.122-139).
fn normal_of(r: Rows, n: vec3<f32>) -> vec3<f32> {
    let a = r.x.xyz;
    let b = r.y.xyz;
    let c = r.z.xyz;
    let bc = cross(b, c);
    let inv_det = 1.0 / dot(a, bc);
    let w = vec3<f32>(dot(n, bc * inv_det), dot(n, cross(c, a) * inv_det), dot(n, cross(a, b) * inv_det));
    return w * inverseSqrt(max(dot(w, w), 0.0));
}

// The scene's view depth at a pixel from the depth buffer's value (ours: URP's `LinearEyeDepth` for this engine's
// projection, `fragments/gpu.rs` `depth_params`).
fn view_depth(raw: f32) -> f32 {
    return pframe.depth.y / (raw + pframe.depth.x);
}

// URP's main light for an instance: its collision's sun.
fn main_light_dir(i: u32) -> vec4<f32> {
    return pframe.light_dir[light_index[i]];
}

fn main_light_color(i: u32) -> vec3<f32> {
    return pframe.light_color[light_index[i]].rgb;
}

// The instance's collision's sun: its surface temperature and radiance (`pframe.light_star`).
fn main_light_star(i: u32) -> vec2<f32> {
    return pframe.light_star[light_index[i]].xy;
}
