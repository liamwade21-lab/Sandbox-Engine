//! Adaptive triangle bisection on the same grid that the terrain, collision
//! and vegetation use. A shared hypotenuse is split at one shared midpoint.
//! The parent transition, skirts, transforms and planet material stay in use.
//! Only the closest snowy tiles get a second mesh. No GPU object per boot.

use super::tracks::Print;
use super::*;

const ACTIVE: usize = 32;
const MAX_JOBS: usize = 4;
const MAX_UPLOADS: usize = 2;
const MAX_VERTICES: usize = 105_000;

#[derive(Component)]
pub(in crate::terrain) struct Patch {
    pub(in crate::terrain) key: TileKey,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Detail {
    band: u8,
    revision: u64,
}

pub(in crate::terrain) struct Tile {
    original: Handle<Mesh>,
    shown: Option<Detail>,
    task: Option<(Detail, Task<Mesh>)>,
    started: f64,
}

impl Tile {
    fn ready_for(&self, want: Detail, now: f64) -> bool {
        let Some(shown) = self.shown else { return true };
        if want == shown {
            return false;
        }
        // A moving axle can change the same tile four times per tick.
        // Batch successive edits on an already marked tile. Never delay
        // its first print, a detail change or the return to clean snow.
        if shown.band != want.band || shown.revision == 0 || want.revision == 0 {
            return true;
        }
        let interval = match want.band {
            3 => 1.0 / 32.0,
            2 => 1.0 / 20.0,
            _ => 1.0 / 12.0,
        };
        now - self.started >= interval
    }
}

struct Job {
    key: TileKey,
    radius: f64,
    grid: Arc<Vec<f32>>,
    cover: Arc<Vec<f32>>,
    detail: Detail,
    prints: Vec<Print>,
    seed: u64,
}

fn distance_band(distance: f32, prev: Option<Detail>) -> u8 {
    let hold = |band| if prev.is_some_and(|d| d.band >= band) { 1.25 } else { 0.0 };
    if distance < 4.8 + hold(3) {
        3
    } else if distance < 10.5 + hold(2) {
        2
    } else if distance < 22.0 + hold(1) {
        1
    } else {
        0
    }
}

/// The original stays visible until the tessellated mesh is ready and
/// returns on exit, including on cached entities that were just disabled.
pub(in crate::terrain) fn sync(
    cam: Res<FlyCamera>,
    time: Res<Time<Real>>,
    sb: Res<crate::sandbox::Sandbox>,
    bodies: Query<(&SystemBody, &Terrain)>,
    patches: Query<(Entity, &BodyAttached, &Patch)>,
    mut drawn: Query<&mut Mesh3d, Allow<Disabled>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut live: Local<NodeMap<Entity, Tile>>,
) {
    let mut targets = Vec::new();
    let now = time.elapsed_secs_f64();
    if cam.depth_m <= 0.0 {
        for (e, a, p) in &patches {
            let Ok((body, t)) = bodies.get(a.body) else { continue };
            let edge = (t.radius * std::f64::consts::FRAC_PI_2 * p.key.uv_rect().2) as f32;
            let Some(grid) = t.node_grid(&p.key) else { continue };
            let eye = (body.orient.inverse() * cam.pos.delta_m(body.pos)) / body.drawn_shape();
            let offset = eye - a.center - p.key.center_dir() * grid[COUNT / 2] as f64;
            // Distance to the tile's footprint, only subtracting its radius
            // from horizontal distance. Flying above it should reduce detail.
            let altitude = offset.dot(p.key.center_dir());
            let side = (offset.length_squared() - altitude * altitude).max(0.0).sqrt() as f32;
            let distance = (side - 0.79 * edge).max(0.0).hypot(altitude as f32);
            let band = distance_band(distance, live.get(&e).and_then(|l| l.shown));
            if band == 0 {
                continue;
            }
            let (revision, marks) = sb.tracks.nearby(body.obj, t.proc.seed, p.key, t.radius, body.drawn_shape());
            if revision == 0 && (band == 1 || edge < 1.7) {
                continue;
            }
            let detail = Detail { band, revision };
            let Some(cover) = t.snow.get(&p.key).and_then(|g| g.samples.as_ref()) else { continue };
            let job = Job { key: p.key, radius: t.radius, grid: grid.clone(), cover: cover.clone(), seed: t.proc.seed, prints: marks, detail };
            targets.push((distance + if revision == 0 { 12.0 } else { 0.0 }, e, job));
        }
    }
    targets.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    targets.truncate(ACTIVE);
    live.retain(|e, tile| {
        if targets.iter().any(|(_, id, _)| e == id) {
            return true;
        }
        if let Ok(mut mesh) = drawn.get_mut(*e) {
            mesh.0 = tile.original.clone();
        }
        false
    });
    let mut running = live.values().filter(|tile| tile.task.is_some()).count();
    let mut uploaded = 0;
    for (_, e, job) in targets {
        let Ok(mut mesh) = drawn.get_mut(e) else { continue };
        let tile = live.entry(e).or_insert_with(|| Tile { original: mesh.0.clone(), shown: None, task: None, started: now });
        if let Some((detail, task)) = &mut tile.task {
            if uploaded >= MAX_UPLOADS {
                continue;
            }
            let Some(done) = check_ready(task) else { continue };
            let detail = *detail;
            tile.task = None;
            running -= 1;
            // A wheeled or sliding object can move again while the job
            // runs. Show the finished trail while its next section builds.
            if detail == job.detail || (detail.revision != 0 && job.detail.revision != 0 && detail.band == job.detail.band) {
                if trace() && detail.revision != 0 {
                    info!(
                        "snow: mesh band {} marks {} vertices {} triangles {} edge {:.3} m",
                        detail.band,
                        job.prints.len(),
                        done.count_vertices(),
                        done.indices().map_or(0, |v| v.len() / 3),
                        job.radius * job.key.uv_rect().2 * std::f64::consts::FRAC_PI_2
                    );
                }
                mesh.0 = meshes.add(done);
                tile.shown = Some(detail);
                uploaded += 1;
            }
        }
        if running < MAX_JOBS && tile.ready_for(job.detail, now) {
            tile.started = now;
            tile.task = Some((job.detail, AsyncComputeTaskPool::get().spawn(async move { job.build() })));
            running += 1;
        }
    }
}

#[derive(Clone, Copy)]
struct Vertex {
    pos: Vec3,
    height: f32,
    uv: Vec2,
    amount: f32,
    morph: Vec4,
}

struct Cut<'a> {
    job: &'a Job,
    vertices: Vec<Vertex>,
    midpoint: NodeMap<(u32, u32), u32>,
    indices: Vec<u32>,
    border: Vec<(u32, u32)>,
    normal_spacing: f32,
    boot_spacing: f32,
}

impl Cut<'_> {
    fn add(&mut self, a: u32, b: u32) -> u32 {
        let k = (a.min(b), a.max(b));
        if let Some(&v) = self.midpoint.get(&k) {
            return v;
        }
        let p = self.vertices[a as usize];
        let q = self.vertices[b as usize];
        let id = self.vertices.len() as u32;
        self.vertices.push(Vertex {
            pos: p.pos.midpoint(q.pos),
            height: (p.height + q.height) * 0.5,
            uv: p.uv.midpoint(q.uv),
            amount: (p.amount + q.amount) * 0.5,
            morph: p.morph.midpoint(q.morph),
        });
        self.midpoint.insert(k, id);
        id
    }

    /// Split the long edge b..c, keeping the terrain's original winding.
    /// The padding grows with the edge so both sides reach a split before
    /// a child needs it. Only boot-sized leaves pay for millimetre detail.
    fn triangle(&mut self, a: u32, b: u32, c: u32, edge: f32, mut nearby: u64) {
        if self.vertices.len() >= MAX_VERTICES {
            return;
        }
        let p = self.vertices[b as usize];
        let q = self.vertices[c as usize];
        if nearby != 0 {
            let mid = p.pos.midpoint(q.pos);
            let mut bits = nearby;
            while bits != 0 {
                let i = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let print = &self.job.prints[i];
                let xy = print.coords(mid).abs() - print.bounds;
                if xy.max_element() > edge * 1.65 {
                    nearby &= !(1 << i);
                }
            }
        }
        // Keep individual treads stable as more prints enter the same tile.
        // In a heavily trampled patch, retain the outlines of older steps.
        let mut target = self.normal_spacing;
        let mut bits = nearby;
        while bits != 0 {
            let i = bits.trailing_zeros() as usize;
            let age = match i {
                0..=7 => 1.0,
                8..=19 => 2.0,
                _ => 3.8,
            };
            target = target.min(self.boot_spacing * self.job.prints[i].spacing.max(age));
            if target == self.boot_spacing {
                break;
            }
            bits &= bits - 1;
        }
        if edge > target {
            let m = self.add(b, c);
            let shorter = edge * std::f32::consts::FRAC_1_SQRT_2;
            self.triangle(m, a, b, shorter, nearby);
            self.triangle(m, c, a, shorter, nearby);
        } else {
            self.indices.extend_from_slice(&[a, b, c]);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let x = self.vertices[u as usize].uv;
                let y = self.vertices[v as usize].uv;
                if (x.x == y.x && (x.x == 0.0 || x.x == 1.0)) || (x.y == y.y && (x.y == 0.0 || x.y == 1.0)) {
                    self.border.push((u, v));
                }
            }
        }
    }
}

impl Job {
    /// A thin wind crust between the broad swells on the collision grid.
    /// Sample relative to the body, never relative to the moving camera.
    fn relief(&self, v: Vertex, center: DVec3) -> (f32, f32) {
        if v.amount == 0.0 {
            return (0.0, 0.0);
        }
        let q = (center + v.pos.as_dvec3()).normalize() * self.radius;
        let drift = gradient(q * DVec3::new(1.2, 4.8, 2.7), self.seed ^ 0x376) as f32;
        let ripple = gradient(q * DVec3::new(2.3, 8.5, 4.1), self.seed ^ 0xc03) as f32;
        let mut cut = 0.0f32;
        let mut rim = 0.0f32;
        let mut pressure = 0.0f32;
        for stamp in &self.prints {
            let xy = stamp.coords(v.pos);
            if xy.abs().cmpgt(stamp.bounds).any() {
                continue;
            }
            let mark = stamp.imprint(xy);
            cut = cut.min(mark.x);
            rim = rim.max(mark.x);
            pressure = pressure.max(mark.y);
        }
        // Crossing a trail cannot excavate rock. Compression wins over any
        // ridge from another impression, and smooths the loose crystals.
        let powder = (0.020 * drift + 0.008 * ripple) * (1.0 - pressure * 0.86);
        let lift = if cut < 0.0 { cut } else { rim };
        ((powder + lift) * v.amount, pressure * v.amount)
    }

    fn build(self) -> Mesh {
        let center = self.key.center_dir() * self.radius;
        let up = self.key.center_dir().as_vec3();
        let edge = (self.radius * std::f64::consts::FRAC_PI_2 * self.key.uv_rect().2) as f32;
        let vertices = node_vertices(self.key, self.radius, &self.grid);
        let at = |i: usize, j: usize| Vec4::from_array(vertices[j * GRID + i]);
        let mut base = Vec::with_capacity(COUNT * 5);
        for j in 0..GRID {
            for i in 0..GRID {
                let (x, y) = (i & !1, j & !1);
                let point = at(i, j);
                let parent = match (i & 1, j & 1) {
                    (1, 1) => at(x + 2, y).midpoint(at(x, y + 2)),
                    (0, 1) => at(x, y).midpoint(at(x, y + 2)),
                    (1, 0) => at(x, y).midpoint(at(x + 2, y)),
                    _ => point,
                };
                base.push(Vertex {
                    pos: point.truncate(),
                    height: point.w,
                    morph: parent - point,
                    uv: Vec2::new(i as f32, j as f32) / SIDE as f32,
                    amount: self.cover[j * GRID + i],
                });
            }
        }
        let (spacing, boot): (f32, f32) = match self.detail.band {
            3 => (0.121, 0.0068),
            2 => (0.235, 0.013),
            _ => (0.49, 0.026),
        };
        let mut cut = Cut {
            job: &self,
            vertices: base,
            midpoint: NodeMap::new(),
            indices: Vec::new(),
            border: Vec::new(),
            normal_spacing: spacing.max(edge / 96.0),
            boot_spacing: boot,
        };
        let mask = (1u64 << self.prints.len()) - 1;
        let diag = edge * std::f32::consts::SQRT_2 / SIDE as f32;
        loop {
            for j in 0..SIDE {
                for i in 0..SIDE {
                    let a = (j * GRID + i) as u32;
                    let (b, c) = (a + 1, a + GRID as u32);
                    cut.triangle(a, c, b, diag, mask);
                    cut.triangle(c + 1, b, c, diag, mask);
                }
            }
            if cut.vertices.len() < MAX_VERTICES {
                break;
            }
            // Extremely compressed cube corners or a resized world. Never
            // publish half a subdivision or leave an unmatched interior edge.
            cut.vertices.truncate(COUNT);
            cut.midpoint.clear();
            cut.indices.clear();
            cut.border.clear();
            cut.boot_spacing *= 1.5;
            cut.normal_spacing *= 1.5;
        }
        let Cut { vertices, mut indices, border, .. } = cut;
        let size = vertices.len() + border.len();
        let mut pos = Vec::with_capacity(size);
        let mut uv = Vec::with_capacity(size);
        let mut height = Vec::with_capacity(size);
        let mut data = Vec::with_capacity(size);
        let mut morph = Vec::with_capacity(size);
        for &v in &vertices {
            let (lift, pressure) = self.relief(v, center);
            pos.push(v.pos + up * lift);
            uv.push(v.uv.to_array());
            height.push(v.height + lift);
            data.push(vertex_data(v.amount, pressure));
            morph.push(v.morph.to_array());
        }
        let mut normals = vec![Vec3::ZERO; pos.len()];
        for t in indices.chunks_exact(3) {
            let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
            let n = (pos[b] - pos[a]).cross(pos[c] - pos[a]);
            normals[a] += n;
            normals[b] += n;
            normals[c] += n;
        }
        let mut lower = NodeMap::new();
        for (a, b) in border {
            let mut bottom = |id: u32| {
                *lower.entry(id).or_insert_with(|| {
                    let i = id as usize;
                    let k = pos.len() as u32;
                    pos.push(pos[i] - up * (20.0 + edge * 0.03));
                    normals.push(normals[i]);
                    uv.push(uv[i]);
                    height.push(height[i]);
                    data.push(data[i]);
                    morph.push(morph[i]);
                    k
                })
            };
            let (u, v) = (bottom(a), bottom(b));
            indices.extend_from_slice(&[a, b, u, u, b, v, a, u, b, u, v, b]);
        }
        let positions: Vec<_> = pos.into_iter().map(|p| p.to_array()).collect();
        let normals: Vec<_> = normals.into_iter().map(|n| n.normalize_or(up).to_array()).collect();
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
            .with_inserted_attribute(ATTRIBUTE_HEIGHT, height)
            .with_inserted_attribute(ATTRIBUTE_BODY_DIR, data)
            .with_inserted_attribute(ATTRIBUTE_MORPH, morph)
            .with_inserted_indices(Indices::U32(indices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(band: u8, stamped: bool) -> Job {
        let key = TileKey { face: CubeFace::PosY, level: 20, col: 524288, row: 524288 };
        let mut marks = Tracks::default();
        let radius = 6_378_137.0;
        let body = ObjectRef::Body(3);
        if stamped {
            let foot = Foot { dir: key.center_dir(), forward: DVec3::Z, left: true, force: 1.0 };
            marks.press(body, 127, foot);
        }
        let (revision, prints) = marks.nearby(body, 127, key, radius, DVec3::ONE);
        Job {
            radius,
            key,
            detail: Detail { band, revision },
            prints,
            seed: 127,
            grid: Arc::new(vec![1200.0; COUNT]),
            cover: Arc::new(vec![1.0; COUNT]),
        }
    }

    fn patch(band: u8, stamped: bool) -> Mesh {
        job(band, stamped).build()
    }

    #[test]
    fn frequent_track_edits_batch_but_first_contact_and_clean_ground_are_immediate() {
        let clean = Detail { band: 3, revision: 0 };
        let first = Detail { band: 3, revision: 1 };
        let second = Detail { band: 3, revision: 2 };
        let mut tile = Tile { original: Handle::default(), shown: None, task: None, started: 1.0 };
        assert!(tile.ready_for(first, 1.0));
        tile.shown = Some(clean);
        assert!(tile.ready_for(first, 1.0));
        tile.shown = Some(first);
        assert!(!tile.ready_for(second, 1.005));
        assert!(tile.ready_for(second, 1.04));
        assert!(tile.ready_for(clean, 1.005));
        assert!(tile.ready_for(Detail { band: 2, ..first }, 1.005));
        assert!(!tile.ready_for(first, 2.0));
    }

    #[test]
    fn actual_triangles_sink_below_the_surrounding_powder_and_coarsen_with_distance() {
        let fine = patch(3, true);
        let untouched = patch(3, false);
        let far = patch(1, true);
        let count = |m: &Mesh| m.indices().unwrap().len();
        assert!(count(&fine) > count(&untouched));
        assert!(count(&fine) > 4 * count(&far));
        let depression = |m: &Mesh| {
            let pos = m.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap();
            let data = m.attribute(ATTRIBUTE_BODY_DIR).unwrap().as_float3().unwrap();
            let mut well = 1200.0f32;
            for (p, mark) in pos.iter().zip(data) {
                if mark[1] > 0.6 {
                    assert!(p[0].abs() < 0.15 && p[2].abs() < 0.18);
                    well = well.min(p[1]);
                }
            }
            1200.0 - well
        };
        assert!((0.04..0.08).contains(&depression(&fine)));
        assert_eq!(depression(&untouched), 0.0);
        assert!((0.024..0.08).contains(&depression(&far)));
        assert!(fine.count_vertices() < MAX_VERTICES);
    }

    #[test]
    fn adaptive_edges_are_closed_and_triangles_face_out_including_the_tile_seam() {
        assert_closed(patch(3, true));
    }

    #[test]
    fn busy_patch_stays_watertight_through_the_subdivision_limit() {
        let mut j = job(3, true);
        let mut tracks = Tracks::default();
        let body = ObjectRef::Body(3);
        let shape = DVec3::splat(0.44);
        let (u, v, size) = j.key.uv_rect();
        for n in 0..48 {
            let dir = j.key.face.uv_to_dir(u + (0.1 + 0.1 * (n % 8) as f64) * size, v + (0.1 + 0.15 * (n / 8) as f64) * size);
            let foot = Foot { dir, forward: DVec3::Z, left: n % 2 == 0, force: 1.0 };
            tracks.press(body, j.seed, foot);
        }
        j.prints = tracks.nearby(body, j.seed, j.key, j.radius, shape).1;
        assert_eq!(j.prints.len(), 48);
        let mesh = j.build();
        assert!(mesh.count_vertices() < MAX_VERTICES + 5000);
        assert_closed(mesh);
    }

    fn assert_closed(tile: Mesh) {
        let pos = tile.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap();
        let mut edges = NodeMap::<(usize, usize), usize>::new();
        let index: Vec<_> = tile.indices().unwrap().iter().collect();
        let mut previous = 0;
        for f in index.chunks_exact(3) {
            let (a, b, c) = (f[0], f[1], f[2]);
            let [x, y, z] = [a, b, c].map(|i| Vec3::from_array(pos[i]));
            if x.y.min(y.y).min(z.y) < 1190.0 {
                break;
            }
            assert!((y - x).cross(z - x).y > 0.0);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                *edges.entry((u.min(v), u.max(v))).or_default() += 1;
            }
            previous += 3;
        }
        // Each border segment has four skirt triangles. All other surface
        // edges should belong to exactly two triangles with no T junctions.
        let border = (index.len() - previous) / 12;
        assert_eq!(edges.values().filter(|n| **n == 1).count(), border);
        assert!(edges.values().all(|n| *n <= 2));
    }
}
