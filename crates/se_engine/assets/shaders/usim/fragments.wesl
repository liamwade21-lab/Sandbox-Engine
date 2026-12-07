// Solid fragments as Universe Sandbox draws them: `SRP/Particles`, pass ForwardLit, `PROCEDURAL_INSTANCING_ON` (RF §5.3;
// the decompile's `shaders/render/SRP_Particles/p0_vs_dx_e2.asm` and `p0_ps_dx_e2.asm`, the same maths as Vulkan
// `p0_vk_e10`; notes `data/t16/shader_solid_gas.md` §2, §4, §6). One of the four stone meshes per draw, instanced from
// `throw/fragments.rs`'s pooled buffer, drawn opaque in the main pass (Bevy's alpha-mask phase: US's queue 2450).
//
// Left out, inactive for particles: the hologram (dither, clip, rim and stripes: `_HoloOpacity` is 0, so alpha is 1;
// asm l.258-343, 366-379) and US's additional lights (asm l.551-641: its star point lights, none in a world yet).
//
// Ours: the glow's brightness. US's (the radiated power through its brightness filter) is flat above about 870 K and
// several times what this engine's exposure shows unclipped, so every fragment above about 2,000 K came out one flat
// cream; a solid takes US's ramp colour at the hit ground's brightness for that temperature instead (`knee_glow`, the
// ground's rule and knee), so it shows the ramp's colours and the hotter cracks.

import super::particle::{InstanceData, instances, pframe, instance_rows, world_of, tangent_of, normal_of, data_a, color,
    main_light_dir, main_light_color, main_light_star, diffuse_map, normal_map, ramp_map, clamp_sampler, ENVIRONMENT};
import super::blackbody::{ramp_uv, knee_glow, data_color, data_emission, COLOR_BODY_BY_DATA};

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @builtin(instance_index) instance: u32,
}

// The vertex stage's outputs (asm o2-o9).
struct SolidOut {
    @builtin(position) clip: vec4<f32>,
    // (Tw, t.w)
    @location(0) tangent: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) data_a: vec4<f32>,
    @location(4) world: vec3<f32>,
    @location(5) normal: vec3<f32>,
    @location(6) @interpolate(flat) instance: u32,
}

// p0_vs_dx_e2.asm: the rock blended towards a unit sphere by dataA.w (l.56-64), then M and the place (l.67-105), the
// tangent by M (l.107-114), the ORIGINAL mesh normal by M's inverse transpose (l.122-139).
@vertex
fn vertex(v: Vertex) -> SolidOut {
    let d = instances[v.instance];
    let a = data_a(d);
    let u = v.position * inverseSqrt(dot(v.position, v.position));
    let shaped = a.w * (v.position - u) + u;
    let r = instance_rows(d);
    let w = world_of(r, shaped);
    var out: SolidOut;
    out.clip = pframe.clip_from_world * vec4<f32>(w, 1.0);
    out.tangent = vec4<f32>(tangent_of(r, v.tangent.xyz), v.tangent.w);
    out.uv = v.uv;
    out.color = color(d);
    out.data_a = a;
    out.world = w;
    out.normal = normal_of(r, v.normal);
    out.instance = v.instance;
    return out;
}

// URP's `UnpackNormalmapRGorAG` (asm l.345-352).
fn unpack_normal(t: vec4<f32>) -> vec3<f32> {
    let xy = vec2<f32>(2.0 * (t.a * t.r), t.g + t.g) - 1.0;
    return vec3<f32>(xy, max(sqrt(1.0 - min(dot(xy, xy), 1.0)), 0.0));
}

// Shader Graph's Blend Overlay, base = C, blend = d, per channel (asm l.146-156).
fn overlay(c: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    return select(1.0 - 2.0 * (1.0 - c) * (1.0 - d), 2.0 * d * c, c <= vec3<f32>(0.5));
}

// p0_ps_dx_e2.asm.
@fragment
fn fragment(in: SolidOut) -> @location(0) vec4<f32> {
    // The base colour: the fragment's birth colour overlaid with the stones' map (l.145-156).
    let tex = textureSample(diffuse_map, clamp_sampler, in.uv);
    let c = in.color.rgb;
    let albedo_raw = overlay(c, tex.rgb);
    // The glow: dark cracks hotter (l.157-210) in the ramp's colour, at the ground's brightness (ours, above), then colour
    // by data (l.211-257, off).
    let t_eff = (tex.r * -0.4 + 1.15) * in.data_a.x;
    let ramp = textureSample(ramp_map, clamp_sampler, ramp_uv(t_eff)).rgb;
    let star = main_light_star(in.instance);
    let emission = data_emission(knee_glow(ramp, t_eff, star.x, pframe.knee) * star.y, c);
    // (The hologram's `saturate(lerp(albedo, 0.95 holoLum, saturate(2 _HoloOpacity)))` is a plain saturate at opacity 0.)
    let albedo = saturate(mix(albedo_raw, data_color(c, albedo_raw), COLOR_BODY_BY_DATA));
    // The normal: the full map on rocks, high-passed on spheres (l.344-365), in the interpolated, unnormalised frame
    // (l.380-401; unity_WorldTransformParams.w is 1).
    let n_fine = unpack_normal(textureSample(normal_map, clamp_sampler, in.uv));
    let n_low = unpack_normal(textureSampleLevel(normal_map, clamp_sampler, in.uv, 4.0));
    let n_hp = n_fine - n_low + vec3<f32>(0.0, 0.0, 1.0);
    let nt = mix(n_hp, n_fine, in.data_a.w);
    let sgn = select(-1.0, 1.0, 0.0 < in.tangent.w);
    let b = sgn * cross(in.normal, in.tangent.xyz);
    let n = normalize(in.tangent.xyz * nt.x + b * nt.y + in.normal * nt.z);
    let v = normalize(pframe.camera.xyz - in.world.xyz);
    // URP's lit surface: metallic 0 (diffuse albedo x 0.96, F0 0.04), smoothness 0.01, occlusion stones_color.a (l.410-414).
    let diffuse = albedo * 0.96;
    let occlusion = min(tex.a, 1.0);
    // GI: the SH ambient and the glossy environment at mip 5.98 (l.403-527).
    let fres1 = 1.0 - saturate(dot(n, v));
    let fres = fres1 * fres1 * fres1 * fres1;
    let gi = vec3<f32>(pframe.ambient.x) * diffuse + ENVIRONMENT * ((fres * 0.01 + 0.04) * 0.510049);
    // The main light (l.528-550).
    let l4 = main_light_dir(in.instance);
    let l = l4.xyz;
    let radiance = main_light_color(in.instance) * (saturate(dot(n, l)) * l4.w);
    let h0 = v + l;
    let h = h0 * inverseSqrt(max(dot(h0, h0), 0.0));
    let noh = saturate(dot(n, h));
    let loh = saturate(dot(l, h));
    let dterm = (noh * noh) * -0.039404 + 1.00001;
    let spec = 0.960596 / (dterm * dterm * max(loh * loh, 0.1) * 5.9204) - 0.000061;
    let direct = (spec * 0.04 + diffuse) * radiance;
    // (l.642-647.)
    let rgb = min(gi * occlusion + direct + emission, vec3<f32>(65504.0));
    return vec4<f32>(rgb, 1.0);
}
