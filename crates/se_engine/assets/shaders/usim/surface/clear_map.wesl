// Ours, not US's: a job's `clear_after` (US's `GL.Clear` of the influence map at the end of the AdvanceSim chain) as a
// compute pass, so no device feature is needed for it. Writes 0 over the whole map.

@group(0) @binding(0) var map: texture_storage_2d<r32float, read_write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(map);
    if id.x < dims.x && id.y < dims.y {
        textureStore(map, id.xy, vec4<f32>(0.0));
    }
}
