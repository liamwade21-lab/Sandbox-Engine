// All terms in gg_hash repeat every 69 lattice points. Keep the original
// gradient and its inverse length so the dot products still use gg_noise's
// arithmetic. The extra row on each axis is a copy of the first.
import super::gas_giant::{gg_hash, gg_noise};

@if(MAKE_GRADIENTS) @group(0) @binding(0) var result: texture_storage_3d<rgba32float, write>;

@if(MAKE_GRADIENTS) @compute @workgroup_size(4, 4, 4)
fn fill(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= textureDimensions(result)) {
        return;
    }
    let h = gg_hash(vec3<f32>(id % vec3<u32>(69u)));
    let g = vec3<f32>(h[0].x, h[1].x, h[2].x) - vec3<f32>(0.49999);
    textureStore(result, id, vec4<f32>(g, inverseSqrt(g.x * g.x + g.y * g.y + g.z * g.z)));
}

// The material already has a 3D noise slot. Airless patches still bind the
// original 64-cube there, and only terra variants may read the 70-cube.
@if(!MAKE_GRADIENTS) @group(constants::MATERIAL_BIND_GROUP) @binding(25) var noise_tex: texture_3d<f32>;

@if(!MAKE_GRADIENTS) fn corner(i: vec3<i32>, d: vec3<f32>) -> f32 {
    let a = textureLoad(noise_tex, i, 0);
    return a.w * (d.x * a.x + d.y * a.y + d.z * a.z);
}

@if(!MAKE_GRADIENTS) fn cached_noise(p: vec3<f32>) -> f32 {
    if textureDimensions(noise_tex).x != 70u {
        return gg_noise(p);
    }
    let i = floor(p);
    let c = vec3<i32>(i - floor(i * (1.0 / 69.0)) * 69.0);
    let f = p - i;
    let g = f - 1.0;
    let b = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let l = vec4<f32>(
        corner(c, f),
        corner(c + vec3<i32>(1, 0, 0), vec3<f32>(g.x, f.yz)),
        corner(c + vec3<i32>(0, 1, 0), vec3<f32>(f.x, g.y, f.z)),
        corner(c + vec3<i32>(1, 1, 0), vec3<f32>(g.xy, f.z)),
    );
    let h = vec4<f32>(
        corner(c + vec3<i32>(0, 0, 1), vec3<f32>(f.xy, g.z)),
        corner(c + vec3<i32>(1, 0, 1), vec3<f32>(g.x, f.y, g.z)),
        corner(c + vec3<i32>(0, 1, 1), vec3<f32>(f.x, g.yz)),
        corner(c + vec3<i32>(1, 1, 1), g),
    );
    let m = mix(l, h, b.z);
    let a = mix(m.xy, m.zw, b.y);
    return mix(a.x, a.y, b.x) * 1.1547005383792515;
}
