//! Near ocean tessellation. A patch keeps its own coarse mesh. Three
//! reference grids serve every closer view, at every body and heading.
//! The vertex shader reads the patch's original triangular height field.
//! Grid density is independent of terrain streaming and collision detail.
use super::*;

const BASE: usize = GRID - 1;
const SUBDIVISIONS: [usize; 3] = [64, 128, 256];
const FINEST_M: f32 = 0.078;
const SPACING: f32 = 0.0046;
const MAX_PATCH_M: f32 = 160.;

/// Contract only the distance along the sight line. The lateral cost
/// still grows in real metres, so a narrow view of a distant coast does
/// not request the same terrain resolution around the whole planet.
#[derive(Clone, Copy, Default)]
pub(super) struct Focus {
    axis: DVec3,
    reduction: f64,
}

impl Focus {
    pub(super) fn new(axis: DVec3, height: f64, vertical_deg: f32) -> Self {
        if height <= 16_000. || !(0.0..crate::camera::DEFAULT_FOV_DEG).contains(&vertical_deg) {
            return Self::default();
        }
        let t = ((height - 16_000.) / 64_000.).min(1.);
        let pitch = (0.5 * (vertical_deg as f64).to_radians()).tan() * (1. + std::f64::consts::SQRT_2);
        Self { axis: axis.normalize_or_zero(), reduction: (1. - pitch.max(0.0002)) * t * t * (3. - 2. * t) }
    }

    pub(super) fn range(self, offset: DVec3) -> f64 {
        if self.reduction == 0. { return offset.length(); }
        let forward = offset.dot(self.axis).max(0.);
        (offset - self.axis * (self.reduction * forward)).length()
    }
}

#[derive(Resource)]
pub(super) struct Grids([Handle<Mesh>; 3]);

impl FromWorld for Grids {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        Self(SUBDIVISIONS.map(|cells| meshes.add(reference(cells))))
    }
}

/// Nominal sample pitch, in metres. This is a conservative lower bound
/// over the visible part of the patch. The shader continuously collapses
/// its extra vertices into their parent grid using the actual distance.
fn pitch(distance: f32, weight: f32) -> f32 {
    let projected = distance * SPACING * (distance / 38.).max(1.);
    FINEST_M.max(projected) / weight.max(0.001)
}

fn choice(edge: f32, distance: f32, weight: f32) -> usize {
    let pitch = pitch(distance, weight);
    if edge <= BASE as f32 * pitch { 0 }
    else if edge <= 64. * pitch { 1 }
    else if edge <= 128. * pitch { 2 }
    else { 3 }
}

impl Grids {
    pub(super) fn choose<'a>(&'a self, sea: &'a SeaPatch, range_m: f64, weight: f32) -> &'a Handle<Mesh> {
        let lod = choice(sea.detail_m, (range_m - sea.extent_m).max(0.) as f32, weight);
        if lod == 0 { &sea.coarse } else { &self.0[lod - 1] }
    }
}

fn reference(n: usize) -> Mesh {
    // The outer ring also spans the old flanges, with the same winding.
    let side = n + 3;
    let mut uv = Vec::with_capacity(side * side);
    let mut indices = Vec::with_capacity((side - 1).pow(2) * 6);
    for y in 0..side {
        for x in 0..side {
            uv.push([(x as f32 - 1.) / n as f32, (y as f32 - 1.) / n as f32]);
            if x + 1 < side && y + 1 < side {
                let a = (y * side + x) as u32;
                let b = a + side as u32;
                indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
    }
    let count = uv.len();
    // Ordinary patches carry a unit direction. A negative z outside
    // that range identifies a reference grid and its subdivision count.
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; count])
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32; 3]; count])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_attribute(ATTRIBUTE_HEIGHT, vec![0.0f32; count])
        .with_inserted_attribute(ATTRIBUTE_MORPH, vec![[0.0f32; 4]; count])
        .with_inserted_attribute(ATTRIBUTE_BODY_DIR, vec![[0., 0., -(n as f32)]; count])
        .with_inserted_indices(Indices::U32(indices))
}

fn corners(key: TileKey, r: f64) -> [Vec3; 4] {
    // Subtract at f64 precision. Interpolating already rounded unit
    // directions would place neighbouring samples on top of one another.
    let (u, v, du) = key.uv_rect();
    let mid = key.center_dir();
    [(u,v), (u+du,v), (u,v+du), (u+du,v+du)].map(|(x,y)|
        ((key.face.uv_to_dir(x, y) - mid) * r).as_vec3())
}

pub(super) fn eligible(edge_m: f32, radius_m: f64) -> bool {
    // Bound the tangential error of the four corner interpolation, even
    // for an ocean on a very small satellite. Finer nodes remain eligible.
    edge_m <= MAX_PATCH_M && edge_m > FINEST_M * BASE as f32 &&
        (edge_m as f64).powi(2) < radius_m * 0.02
}

/// Ground and water have separate copies of the patch bindings. Water
/// does not use the terrain palette or the ground's lights image. Reuse
/// those slots to avoid two new descriptors in every material. Keep the
/// full signed height at each of the 33² corners in four unfiltered bytes.
pub(super) fn prepare(u: &mut PlanetUniform, key: TileKey, radius_m: f64, h: &[f32]) -> Image {
    let [a, b, c, d] = corners(key, radius_m);
    u.proc_pal0 = a.extend(FINEST_M);
    u.proc_pal1 = b.extend(SPACING);
    u.proc_pal2 = c.extend(0.);
    u.proc_pal3 = d.extend(0.);
    debug_assert_eq!(h.len(), GRID * GRID);
    Image::new(
        Extent3d { width: GRID as u32, height: GRID as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        h.iter().flat_map(|x| x.to_le_bytes()).collect(),
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnification_refines_only_the_viewed_shore() {
        let direction = DVec3::new(2., -8., 9.).normalize();
        let cross = direction.any_orthonormal_vector() * 41_000.;
        let base = 31_334.;
        let extent = base * (0.5 * 45f64.to_radians()).tan();
        for d in [180_000., 1_100_000., 4_820_000., 12_600_000., 24_500_000.] {
            let fov = 2. * f64::atan(extent / d).to_degrees();
            let lens = Focus::new(direction, d, fov as f32);
            let target = direction * d;
            assert!((lens.range(target) - base).abs() < 0.004);
            assert!((lens.range(target + cross) - base.hypot(41_000.)).abs() < 0.004);
            assert!((lens.range(-target) - d).abs() < 1e-6);
            assert!((lens.range(cross) - 41_000.).abs() < 1e-6);
            assert_eq!(Focus::new(direction, 25., fov as f32).range(target), target.length());
            assert_eq!(Focus::new(direction, d, 45.).range(target), target.length());
        }
    }

    #[test]
    fn detail_ends_only_when_vertices_are_on_the_parent_lattice() {
        for edge in [2.5, 4., 9.55, 19.1, 32., 79., 150.] {
            let mut last = 3;
            for d in 0..2000 {
                let d = d as f32;
                let lod = choice(edge, d, 1.);
                assert!(lod <= last && lod < 4);
                if lod < 3 {
                    let pitch = pitch(d, 1.);
                    assert!(pitch >= 2. * edge / SUBDIVISIONS[lod] as f32);
                }
                last = lod;
            }
            assert_eq!(last, 0);
        }
        assert_eq!(choice(0., 0., 1.), 0);
        assert_eq!(choice(MAX_PATCH_M, 0., 0.), 0);
        assert_eq!(choice(9.55, 0., 1.), 2);
        assert_eq!(choice(9.55, 0., 0.62), 2);
        assert_eq!(choice(9.55, 62., 1.), 0);
    }

    #[test]
    fn subcell_projection_has_millimetre_accuracy_on_all_faces() {
        // Reproduce the GPU interpolation and correction around the local
        // pivot. The reference uses the double precision planet convention.
        let mut count = 0;
        let mut worst = 0.0f64;
        for radius in [9800., 1.26e6, 6.378e6, 8.9e7] {
            for level in 10..=MAX_GEOM_LEVEL {
                let n = 1u32 << level;
                let width = radius * std::f64::consts::FRAC_PI_2 / n as f64;
                if !eligible(width as f32, radius) { continue; }
                for face in CubeFace::ALL {
                    for (col,row) in [(0,0), (n-1,0), (n-1,n-1), (n/2,0), (n/2,n/2), (n/3,2*n/7)] {
                        let key = TileKey { face, col, row, level };
                        let mid = key.center_dir() * radius;
                        let centre = -mid.as_vec3();
                        let [a,b,c,d] = corners(key, radius);
                        let (u,v,size) = key.uv_rect();
                        for (x,y) in [(0.0,0.0), (0.5,0.5), (0.0,0.5), (0.21,0.67), (1.,1.)] {
                            let q = a.lerp(b,x).lerp(c.lerp(d,x),y);
                            let lift = (2. * q.dot(centre) - q.length_squared()) / (2. * radius as f32);
                            let got = q + (q - centre).normalize() * lift;
                            let want = face.uv_to_dir(u + size * x as f64, v + size * y as f64) * radius - mid;
                            worst = worst.max(got.as_dvec3().distance(want));
                            count += 1;
                        }
                    }
                }
            }
        }
        assert!(count > 900 && worst < 0.006, "{count} vertices, maximum offset {worst} m");
    }
}
