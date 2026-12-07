// Gas fragments and puffs as Universe Sandbox draws them: `SRP/Transparent Particles`, pass ForwardLit (RF §5.10.1, §5.7,
// §5.9; the decompile's `shaders/render/SRP_Transparent_Particles/p0_vs_dx_e2.asm` and `p0_ps_dx_e2.asm`; notes
// `data/t16/shader_solid_gas.md` §2, §5, §6). `cross.obj`'s three crossed diamonds per puff, instanced from
// `throw/fragments.rs`'s pooled buffer (sorted back to front there), blended in a pass of their own after the main pass
// (`fragments/gpu.rs` `gas_pass`): Blend SrcAlpha / OneMinusSrcAlpha, no depth write, no culling. Ours: they are drawn
// at 1 / `GAS_DIVISOR` of the solids' size into a target cleared to nothing, which `composite` then lays over the scene
// (One / OneMinusSrcAlpha: the same as blending each puff over the scene in turn).
//
// The scene's depth is read for the soft edge (US's `_CameraDepthTexture`), at the full-size pixel under the reduced
// one; with no depth attachment the soft factor is also what hides a puff behind something (it is 0 there). Left out:
// US's additional lights (asm l.388-471: its star point lights, none in a world yet).

import super::particle::{InstanceData, instances, pframe, instance_rows, world_of, normal_of, scale, data_a, data_b, color,
    custom_blackbody_color, main_light_dir, main_light_color, ramp_map, noise_map, glow_map, clamp_sampler, repeat_sampler,
    view_depth, ENVIRONMENT};
import super::blackbody::{ramp_uv, blackbody_emission, data_color, data_emission, COLOR_BODY_BY_DATA};

@if(MSAA) @group(1) @binding(0) var scene_depth: texture_depth_multisampled_2d;
@if(NO_MSAA) @group(1) @binding(0) var scene_depth: texture_depth_2d;
// The composite's: the puffs' target, read with linear clamp.
@group(1) @binding(1) var gas_target: texture_2d<f32>;
@group(1) @binding(2) var gas_sampler: sampler;

// The puffs are drawn at 1 / this of the solids' size each way (ours, `tune::GAS_DIVISOR`; a test reads both).
const GAS_DIVISOR: f32 = 2.0;

// The view preset's and the renderer's values (SpaceGoggles; RF §5.10.1, §6): `_ParticleOpacityClampLower` =
// `MinimumParticleOpacity`, `_SimpleParticleOpacityCoeff`, `_ParticleOpacityMultiplier`.
const OPACITY_LOWER: f32 = 0.2;
const OPACITY_COEFF: f32 = 0.1;
const OPACITY_MULTIPLIER: f32 = 1.0;
// The material's `_SimulationTime` (0: the noise does not move, shader_solid_gas.md §5.1).
const SIMULATION_TIME: f32 = 0.0;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @builtin(instance_index) instance: u32,
}

// The vertex stage's outputs (asm o3-o11; the tangent, o2, the pixel stage never reads: the gas has no normal map).
struct GasOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) data_b: vec4<f32>,
    @location(3) data_a: vec4<f32>,
    @location(4) custom_color: vec4<f32>,
    // (W, customBlackbodyIntensity)
    @location(5) world: vec4<f32>,
    // (Nw, scale.x)
    @location(6) normal: vec4<f32>,
    // Towards the camera from the puff's centre (constant per instance).
    @location(7) cam_dir: vec3<f32>,
    @location(8) @interpolate(flat) instance: u32,
}

// p0_vs_dx_e2.asm: no sphere blend; M and the place (l.60-99), the normal by M's inverse transpose (l.120-137), the
// camera's direction from the centre (l.139-143).
@vertex
fn vertex(v: Vertex) -> GasOut {
    let d = instances[v.instance];
    let r = instance_rows(d);
    let w = world_of(r, v.position);
    var out: GasOut;
    out.clip = pframe.clip_from_world * vec4<f32>(w, 1.0);
    out.uv = v.uv;
    out.color = color(d);
    out.data_b = data_b(d);
    out.data_a = data_a(d);
    out.custom_color = custom_blackbody_color(d);
    out.world = vec4<f32>(w, d.custom_blackbody_intensity);
    out.normal = vec4<f32>(normal_of(r, v.normal), scale(d).x);
    out.cam_dir = normalize(pframe.camera.xyz - d.position);
    out.instance = v.instance;
    return out;
}

// p0_ps_dx_e2.asm.
@fragment
fn fragment(in: GasOut) -> @location(0) vec4<f32> {
    let n0 = normalize(in.normal.xyz);
    // The fragment's view depth: clip w (l.71-74).
    let frag_eye = (pframe.clip_from_world * vec4<f32>(in.world.xyz, 1.0)).w;
    // The noise (l.80-90; shader_solid_gas.md §5.1).
    let t = SIMULATION_TIME + 1.0;
    let s1 = textureSample(noise_map, repeat_sampler, in.uv + t * 9.34515).ra;
    let s2 = textureSample(noise_map, repeat_sampler, in.uv - t * 10.741449).gb;
    let p = ((in.uv * 0.25 + in.data_b.x) * 10.0 + s1 * s2) * 0.3;
    let noise = textureSample(noise_map, repeat_sampler, p).r;
    // The glow (l.91-145): the temperature spread by the noise.
    let t_eff = clamp(noise * 0.79999995 + 0.5, 0.75, 1.15) * in.data_a.x;
    let ramp = textureSample(ramp_map, clamp_sampler, ramp_uv(t_eff)).rgb;
    let c = in.color.rgb;
    // The lit base colour and colour by data (l.146-181, off).
    let base = saturate(mix(c, data_color(c, c), COLOR_BODY_BY_DATA));
    let emission = data_emission(blackbody_emission(ramp, in.custom_color, in.world.w, t_eff), c);
    let glow = textureSample(glow_map, repeat_sampler, in.uv).r;
    // The soft edge over half the radius (l.182-193): the scene's view depth at this pixel (the full-size pixel under
    // this reduced one).
    let pix = clamp(vec2<i32>(in.clip.xy * GAS_DIVISOR), vec2<i32>(0), vec2<i32>(textureDimensions(scene_depth)) - 1);
    let scene_eye = view_depth(textureLoad(scene_depth, pix, 0));
    let soft = saturate((scene_eye - frag_eye) / (in.normal.w * 0.5));
    // The opacity (l.194-214): planes edge-on to the camera vanish, the puff's shape, the noise, the life left
    // (E/E0: only gas fades), the batch's fade.
    let cf = min(abs(dot(in.cam_dir, n0)), 1.0);
    let cf3 = cf * cf * cf;
    let a0 = cf3 * (glow * glow) * noise * (1.0 - saturate(in.data_b.z)) * (in.data_b.w * OPACITY_MULTIPLIER);
    let a1 = saturate(a0 * soft + a0 * soft);
    let tau = max(1.0 - exp2(log2(OPACITY_COEFF) * in.data_a.z), 0.0);
    let a2 = max(a1 * OPACITY_LOWER, tau * a1);
    let alpha = saturate(in.data_b.y) * a2;
    if alpha - 0.0001 < 0.0 {
        discard;
    }
    // URP's lit surface: metallic 0 (x 0.96, F0 0.04), smoothness 0, occlusion 1; both faces take the plane's normal
    // (l.236-262).
    let n = n0;
    let v = normalize(pframe.camera.xyz - in.world.xyz);
    let diffuse = base * 0.96;
    // GI: the SH ambient and the glossy environment at mip 6 (l.243-366).
    let gi = vec3<f32>(pframe.ambient.x) * diffuse + ENVIRONMENT * (0.04 * 0.5);
    // The main light (l.367-386).
    let l4 = main_light_dir(in.instance);
    let l = l4.xyz;
    let radiance = main_light_color(in.instance) * (saturate(dot(n, l)) * l4.w);
    let h0 = v + l;
    let h = h0 * inverseSqrt(max(dot(h0, h0), 0.0));
    let loh = saturate(dot(l, h));
    let spec = 1.0 / (max(loh * loh, 0.1) * 6.00012) - 0.000061;
    let direct = (spec * 0.04 + diffuse) * radiance;
    // (l.472-476: the emission as US's.)
    let rgb = min(gi + direct + emission, vec3<f32>(65504.0));
    return vec4<f32>(rgb, min(alpha, 65504.0));
}

// The puffs' target over the scene (ours): a full-size pixel reads the reduced target where it lies on it, filtered.
@fragment
fn composite(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = p.xy / (GAS_DIVISOR * vec2<f32>(textureDimensions(gas_target)));
    return textureSampleLevel(gas_target, gas_sampler, uv, 0.0);
}
