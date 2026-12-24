// The weapon in the player's hands (sandbox/viewmodel.rs `ViewMaterial`): Half-Life 2's first-person model, skinned by a
// bone palette of its own (one storage buffer written in place each frame, as the Viltrumite hero's), lit as the props are
// (sandbox_prop.wesl: ground_light.wesl `lit_surface` with the light at the player's place). The meshes' transform is the
// identity: the palette takes a bind-pose vertex straight to the camera-relative render frame, the weapon's sway, bob and
// its own narrower field of view included.

import bevy_pbr::render::mesh_view_bindings::view;
import super::hero_frame::{HeroFrame, HeroLight};
import super::sandbox_light::sandbox_lit;
import super::ocean_common::{OceanFrame, light_flux};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<storage, read> frame: HeroFrame;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<storage, read> prop_light: HeroLight;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var diff_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var diff_smp: sampler;
// rgb the colour over the texture's; a the alpha below which a pixel is cut out (0: none are).
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> tint: vec4<f32>;
// x: light of its own, as a share of full daylight on white; y: 1 when the mesh is seen from both sides; z the least that
// daylight counts as; w: how much narrower the weapon's field of view is than the world's (Source's `viewmodel_fov` 54
// against 75: the tangents' ratio), which draws it that much larger about the view's middle.
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> glow: vec4<f32>;
// Per bone: bind-pose model space (Source units) to the render frame.
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var<storage, read> palette: array<mat4x4<f32>>;
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var<storage, read> sea: OceanFrame;
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var sea_grid: texture_2d_array<f32>;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(2) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
};

@vertex
fn vertex(v: Vertex) -> VertexOut {
    let w = v.weights;
    let m = palette[v.joints.x] * w.x + palette[v.joints.y] * w.y + palette[v.joints.z] * w.z + palette[v.joints.w] * w.w;
    let world = (m * vec4<f32>(v.position, 1.0)).xyz;
    var o: VertexOut;
    let eye = view.view_from_world * vec4<f32>(world, 1.0);
    o.clip = view.clip_from_view * vec4<f32>(eye.xy * glow.w, eye.z, 1.0);
    // In front of the world, as Source draws a view model in the nearest slice of the depth range: the hands and the
    // barrel never go into a wall he stands against. (Reverse z: 1 is the near plane. The order within the model is kept.)
    o.clip.z = o.clip.w * 0.9 + o.clip.z * 0.1;
    o.world_normal = (m * vec4<f32>(v.normal, 0.0)).xyz;
    o.world = world;
    o.uv = v.uv;
    return o;
}

// This model has a narrower FOV and an artificial depth slice. The
// underwater pass sees only that slice. Use each skinned position before
// projection to recover the actual light path and the receiver depth.
fn immersed_weapon(world: vec3<f32>, z: f32, dry: vec3<f32>, albedo: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if sea.axis_y.w < 0.5 || sea.key.w >= 0.0 {
        return dry;
    }
    let up = sea.up.xyz;
    let eye = -sea.key.w;
    let rise = dot(world, up);
    let depth = max(0.0, eye - rise);
    let ext = max(sea.extinction.rgb, vec3<f32>(0.0));
    let ice = clamp(sea.optical.y, 0.0, 1.0);
    let eta = 1.0 / max(1.01, sea.optical.x);
    let sun = normalize(frame.light.sun_dir.xyz);
    let incoming = -refract(-sun, up, eta);
    let incidence = clamp(dot(up, sun), 0.0, 1.0);
    let mu = max(0.25, dot(up, incoming));

    // Fresnel loss and the projected area of a refracted bundle. Focus
    // direct sunlight with the same photon field that lights the floor.
    let r = (1.0 - eta) / (1.0 + eta);
    let through = (1.0 - r * r) * (1.0 - pow(1.0 - incidence, 5.0));
    let p = sea.adjust.xy + vec2<f32>(dot(world, sea.axis_x.xyz), dot(world, sea.axis_y.xyz));
    let flux = light_flux(sea_grid, diff_smp, sea.photons, sea.beam.z, p + sea.beam.xy * depth, depth);
    let focus = 1.0 + 0.73 * flux * (1.0 - ice) * (1.0 - 0.57 * clamp(sea.optical.z, 0.0, 1.0));
    let beam = exp(-ext * (depth / mu)) * (through * incidence / mu * max(0.0, focus) * (1.0 - ice));

    // Diffuse skylight occupies the refracted sky cone. Some of the
    // forward-scattered light stays in the diffuse field. There is no
    // constant fill, so a dark column cannot illuminate the weapon.
    let diffuse_ext = max(ext - 0.45 * sea.scatter.rgb, vec3<f32>(0.0));
    let ambient = exp(-diffuse_ext * (1.35 * depth)) * (eta * eta * (1.0 - 0.84 * ice));
    var light = prop_light;
    light.sun = vec4<f32>(light.sun.rgb * beam, light.sun.w);
    light.sky = vec4<f32>(light.sky.rgb * ambient, light.sky.w);
    light.flat_e = vec4<f32>(light.flat_e.rgb * ambient, light.flat_e.w);
    light.haze_a = vec4<f32>(light.haze_a.rgb * ambient, light.haze_a.w);
    // Self-lit details lose light only over the return trip to the eye.
    let original_day = max(max(prop_light.sun.r, prop_light.sun.g), prop_light.sun.b);
    let emission = vec4<f32>(glow.xy, max(glow.z, original_day), glow.w);
    let lit = sandbox_lit(light, incoming, up, frame.town.rgb * ambient, emission, albedo, n);

    // Stop at the waterline for a barrel poking out of the water. Account
    // for the short distance already shaded by the camera's volume pass.
    let view_pos = (view.view_from_world * vec4<f32>(world, 1.0)).xyz;
    let oblique = length(vec3<f32>(view_pos.xy * glow.w, view_pos.z)) / max(0.001, -view_pos.z);
    let covered = view.clip_from_view[3][2] * oblique / max(0.001, z);
    let path = max(0.0, length(world) * min(1.0, eye / max(0.0001, rise)) - covered);
    let received = mix(dry, lit, smoothstep(0.0, 0.065, depth)) * exp(-ext * path);
    return mix(dry, received, smoothstep(0.0, 0.20, eye) * sea.up.w);
}

@fragment
fn fragment(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let texel = textureSample(diff_tex, diff_smp, in.uv);
    if tint.a > 0.0 && texel.a < tint.a {
        discard;
    }
    var n = normalize(in.world_normal);
    if glow.y > 0.5 && !front {
        n = -n;
    }
    let albedo = texel.rgb * tint.rgb;
    // (The light, the street lamps by night and its own glow: sandbox_light.wesl, shared by the props, the weapon and the skater.)
    let c = sandbox_lit(prop_light, frame.light.sun_dir.xyz, frame.up.xyz, frame.town.rgb, glow, albedo, n);
    return vec4<f32>(immersed_weapon(in.world, in.clip.z, c, albedo, n), 1.0);
}
