//! Broken ground: the rock an impact throws (`hero_debris.wesl`). Real, lit, solid pieces in the main pass, not sprites: slabs heaved up
//! round the crater's lip, and chunks that fly, tumble, bounce and lie where they stop.
//!
//! One mesh holds a whole burst (`PIECES` broken stones, each knowing its number), one entity a burst (`BURSTS`), one material for all.
//! Nothing is simulated: the vertex shader works each piece's flight out from the burst's age and the piece's own hash (thrown, two or
//! three hops, at rest), in the body's gravity, over the ground's heights round it (`DebrisGpu::ground`, sixteen of them, read again as
//! finer ground loads). A burst's slot is reused farthest first; its pieces lie there until then.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{Indices, MeshTag, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;

use super::tune;

/// `hero_debris.wesl`'s: bursts at once, the pieces of one, how many of those are slabs of the lip, and the ground's heights round it.
pub const BURSTS: usize = 12;
pub const PIECES: usize = 190;
const SLABS: usize = 56;
pub const SPOKES: usize = 8;

/// `hero_debris.wesl` `DebrisBurst`: `at` xyz the crater's middle on the ground as it was, from the camera (m), w its age (s); `up` xyz
/// the ground's normal there, w the crater's radius (m; 0: nothing here); `look` x its seed, y gravity (m/s2), z the pit's depth (m), w how
/// many pieces; `way` xyz the way what struck was going along the ground (a share of the throw), w how
/// hot (0..1); `tint` rgb the earth's colour (albedo) where the ground's own isn't known, w how much of what flies is earth and not rock;
/// `skin` x where the ground's colour is in the tints (`fx::crater_tint`, under 0: nowhere), y its crater's seed;
/// `ground` the ground's height over the plane at `at`, 1.6 and 4 radii out, a spoke each eighth of the way round.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct DebrisGpu {
    pub at: Vec4,
    pub up: Vec4,
    pub look: Vec4,
    pub way: Vec4,
    pub tint: Vec4,
    pub skin: Vec4,
    pub ground: [Vec4; SPOKES / 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct DebrisTableGpu {
    /// xyz his middle from the camera, w 1 while he's there: a plate that would stand between them stays down.
    pub him: Vec4,
    pub bursts: [DebrisGpu; BURSTS],
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct DebrisMaterial {
    #[storage(0, read_only)]
    pub frame: Handle<ShaderBuffer>,
    #[storage(1, read_only)]
    pub light: Handle<ShaderBuffer>,
    #[texture(2)]
    #[sampler(3)]
    pub diffuse: Handle<Image>,
    #[texture(4)]
    #[sampler(5)]
    pub normal: Handle<Image>,
    #[storage(6, read_only)]
    pub table: Handle<ShaderBuffer>,
    #[storage(7, read_only)]
    pub tints: Handle<ShaderBuffer>,
}

impl Material for DebrisMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/hero_debris.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "shaders/hero_debris.wesl".into()
    }
    fn specialize(_pipeline: &MaterialPipeline, descriptor: &mut RenderPipelineDescriptor, layout: &MeshVertexBufferLayoutRef, _key: MaterialPipelineKey<Self>) -> Result<(), SpecializedMeshPipelineError> {
        let vertex_layout = layout.0.get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0), Mesh::ATTRIBUTE_NORMAL.at_shader_location(1), Mesh::ATTRIBUTE_UV_0.at_shader_location(2)])?;
        descriptor.vertex.buffers = vec![vertex_layout];
        // (The shader lays each stone out in axes across the ground of the other hand (`across`, its up between them), which turns every
        // triangle over: without this only the stones' insides were drawn.)
        descriptor.primitive.front_face = bevy::render::render_resource::FrontFace::Cw;
        Ok(())
    }
}

#[derive(Component)]
pub struct DebrisPart;

/// The bursts' entities, their buffer, and which show.
pub struct Debris {
    pub entities: [Entity; BURSTS],
    pub shown: [bool; BURSTS],
    pub buffer: Handle<ShaderBuffer>,
    pub table: Box<DebrisTableGpu>,
    /// Frames the last one stays out as a speck, so its pipeline is built before a crater needs it.
    pub warm: u32,
}

/// A number 0..1 from two.
fn hash(a: u32, b: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9e37_79b1) ^ b.wrapping_mul(0x85eb_ca77) ^ 0x5bd1_e995;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 13;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 16;
    h as f32 / u32::MAX as f32
}

/// The burst's mesh: `PIECES` stones of about unit radius, each an icosahedron (the bigger ones split once) with its corners knocked in
/// and out and its faces flat, as rock breaks. The piece's number is in uv.x, its face's shade in uv.y.
pub fn mesh() -> Mesh {
    let g = (1.0 + 5f32.sqrt()) / 2.0;
    let corners: Vec<Vec3> = [
        [-1.0, g, 0.0], [1.0, g, 0.0], [-1.0, -g, 0.0], [1.0, -g, 0.0], [0.0, -1.0, g], [0.0, 1.0, g],
        [0.0, -1.0, -g], [0.0, 1.0, -g], [g, 0.0, -1.0], [g, 0.0, 1.0], [-g, 0.0, -1.0], [-g, 0.0, 1.0],
    ].iter().map(|c| Vec3::from_array(*c).normalize()).collect();
    let faces: [[usize; 3]; 20] = [
        [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
        [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
    ];
    let (mut pos, mut normal, mut uv) = (Vec::<[f32; 3]>::new(), Vec::<[f32; 3]>::new(), Vec::<[f32; 2]>::new());
    for piece in 0..PIECES as u32 {
        // A point of the sphere moved in or out by where it is, the same for every face that shares it; three cuts make flats.
        // (Three roughly square to one another first: rock parts along its joints, in blocks.)
        // The plates of the lip lie flat in the ground: their tops are the ground's own face.
        let plate = (piece as usize) < SLABS;
        let loose = if plate { 0.04 } else { 0.5 };
        let turn = Quat::from_euler(EulerRot::XYZ, loose * hash(piece, 21), 6.0 * hash(piece, 22), loose * hash(piece, 23));
        let cuts: [(Vec3, f32); 9] = std::array::from_fn(|k| {
            let at = |n: u32| hash(piece * 11 + k as u32, n) * 2.0 - 1.0;
            let any = Vec3::new(at(1), at(2), at(3)).normalize_or(Vec3::Y);
            let square = [Vec3::X, Vec3::Y, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Y, Vec3::NEG_Z];
            let deep = hash(piece * 11 + k as u32, 4);
            square.get(k).map_or((any, 0.5 + 0.3 * deep), |s| if plate && k == 1 { (Vec3::Y, 0.42) } else { ((turn * *s + 0.22 * any).normalize(), 0.46 + 0.26 * deep) })
        });
        let shaped = |p: Vec3| {
            let key = (p * 53.0).round().as_ivec3();
            let bump = hash(piece, (key.x * 7919 + key.y * 104_729 + key.z * 1_299_709) as u32);
            let mut q = p * (0.92 + 0.22 * bump);
            for (n, d) in cuts {
                let over = q.dot(n) - d;
                if over > 0.0 {
                    q -= n * over;
                }
            }
            q
        };
        let mut triangles: Vec<[Vec3; 3]> = faces.iter().map(|f| f.map(|i| corners[i])).collect();
        if piece < 64 {
            triangles = triangles
                .iter()
                .flat_map(|&[a, b, c]| {
                    let (ab, bc, ca) = ((a + b).normalize(), (b + c).normalize(), (c + a).normalize());
                    [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
                })
                .collect();
        }
        for (f, t) in triangles.iter().enumerate() {
            let mut q = t.map(shaped);
            let mut n = (q[1] - q[0]).cross(q[2] - q[0]);
            if n.length() < 1e-6 {
                continue;
            }
            // (Facing out, and wound so.)
            if n.dot(q[0] + q[1] + q[2]) < 0.0 {
                q.swap(1, 2);
                n = -n;
            }
            let n = n.normalize();
            for p in q {
                pos.push(p.into());
                normal.push(n.into());
                uv.push([piece as f32, hash(piece * 131 + f as u32, 9)]);
            }
        }
    }
    let count = pos.len() as u32;
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normal)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32((0..count).collect()))
}

/// The bursts, made once (hidden; the last a speck at the camera while `warm`, so its pipeline is built).
#[allow(clippy::too_many_arguments)]
pub fn spawn(commands: &mut Commands, meshes: &mut Assets<Mesh>, materials: &mut Assets<DebrisMaterial>, buffers: &mut Assets<ShaderBuffer>, frame: Handle<ShaderBuffer>, light: Handle<ShaderBuffer>, diffuse: Handle<Image>, normal: Handle<Image>, tints: Handle<ShaderBuffer>, warm: bool) -> Debris {
    let table = Box::<DebrisTableGpu>::default();
    let buffer = buffers.add(ShaderBuffer::new(crate::stars::gpu_bytes(&*table), RenderAssetUsages::default()));
    let mesh = meshes.add(mesh());
    let material = materials.add(DebrisMaterial { frame, light, diffuse, normal, table: buffer.clone(), tints });
    let entities = std::array::from_fn(|i| {
        let show = warm && i == BURSTS - 1;
        commands
            .spawn((
                Name::new("Viltrumite debris"),
                DebrisPart,
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                MeshTag::new(i as u32),
                // (Placed by its record, from the camera: the entity itself stays where the camera is.)
                Transform::IDENTITY,
                if show { Visibility::Visible } else { Visibility::Hidden },
                NoFrustumCulling,
            ))
            .id()
    });
    Debris { entities, shown: [false; BURSTS], buffer, table, warm: tune::RIM_WARM_FRAMES }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_debris_records_match_the_shader() {
        use crate::shader_text::{assert_same_record, const_value, shader, source};
        let (rust, wgsl) = (source("viltrumite/debris.rs"), shader("hero_debris.wesl"));
        let structs = [("DebrisGpu", "DebrisBurst")];
        assert_same_record(&rust, "DebrisGpu", &wgsl, "DebrisBurst", &[("SPOKES", SPOKES)], &structs);
        assert_same_record(&rust, "DebrisTableGpu", &wgsl, "DebrisTable", &[("BURSTS", BURSTS)], &structs);
        for (name, value) in [("SLABS", SLABS), ("PIECES", PIECES), ("SPOKES", SPOKES)] {
            assert_eq!(const_value(&wgsl, name), format!("{value}"), "{name}");
        }
        assert!(wgsl.contains(&format!("tints: array<vec4<f32>, {}>", super::super::fx::TINTS)), "the ground's colours");
    }

    #[test]
    fn the_stones_are_closed_and_about_unit_size() {
        let m = mesh();
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("no positions") };
        assert!(p.len() % 3 == 0 && p.len() < 40_000, "{}", p.len());
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(n)) = m.attribute(Mesh::ATTRIBUTE_NORMAL) else { panic!("no normals") };
        for (t, n) in p.chunks_exact(3).zip(n.chunks_exact(3)) {
            let [a, b, c] = [t[0], t[1], t[2]].map(Vec3::from_array);
            let n = Vec3::from_array(n[0]);
            assert!(n.dot(a + b + c) >= 0.0 && (b - a).cross(c - a).dot(n) > 0.0, "a face looking in");
        }
        for q in p {
            let l = Vec3::from_array(*q).length();
            assert!((0.2..1.3).contains(&l), "{l}");
        }
    }
}
