//! Archimedes forces at the centroid of the submerged part of each
//! collision shape. Plane clipping is in prop coordinates. The water
//! plane is the instantaneous local tangent, never the mean ocean.

use super::*;
use crate::ocean::{Impact as WaterImpact, Kind};
use crate::sandbox::water::Sea;
use crate::system::SystemBody;
use crate::terrain::Terrain;

use crate::ocean::ice::{Cover, Fractures};

// Thin frazil provides drag but cannot carry a person. Once the pack
// consolidates, perforated faces and the exposed sides of each lead
// enclose the pack. Use separate thresholds to avoid flicker on a thaw.
const FREEZE: f32 = 0.59;
const THAW: f32 = 0.54;

/// Mean sea elevation along each grid column, even below exposed sand.
/// Built only for consolidated ice. Terrain replacement, rebase and resize
/// discard this with the collider. Drift and tides reuse it.
pub(super) struct IceBase {
    heights: Vec<f32>,
    probe: Option<Vec3>,
}

impl IceBase {
    fn new(bed: &TerrainGrid, datum: impl Fn(Vec3) -> Option<f32>) -> Self {
        let mut probe = None;
        let mut best = f32::NEG_INFINITY;
        let mut heights = Vec::with_capacity(bed.heights.len());
        for (i, &z) in bed.heights.iter().enumerate() {
            let at = Vec3::new((i % bed.n) as f32 * bed.cell - bed.half(), (i / bed.n) as f32 * bed.cell - bed.half(), z);
            let mean = datum(at).unwrap_or(f32::NEG_INFINITY);
            heights.push(mean);
            if mean - z > best {
                best = mean - z;
                probe = Some(at.with_z(mean));
            }
        }
        Self { heights, probe }
    }
}

pub(super) struct Sheet {
    handle: ColliderHandle,
    keel: ColliderHandle,
    walls: Option<ColliderHandle>,
    level: f32,
    grid: TerrainGrid,
    cover: Cover,
    cells: Vec<bool>,
    revision: u64,
}

impl Sheet {
    pub(super) fn owns(&self, contact: ColliderHandle) -> bool {
        self.handle == contact || self.keel == contact || self.walls == Some(contact)
    }
}

// The two faces share the same heightfield. Generate only the exposed
// vertical edges of open leads. Thousands of solid interior quads do not
// need a triangle mesh or a separate physics body.
fn lead_edges(grid: &TerrainGrid, cells: &[bool], thickness: f32) -> Option<SharedShape> {
    if cells.is_empty() { return None; }
    let n = grid.n;
    let stride = n - 1;
    let point = |x: usize, y: usize| Vec3::new(x as f32 * grid.cell - grid.half(),
        y as f32 * grid.cell - grid.half(), grid.heights[y * n + x]);
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut edge = |a: Vec3, b: Vec3| {
        let i = vertices.len() as u32;
        vertices.extend([a, b, a - Vec3::Z * thickness, b - Vec3::Z * thickness]);
        triangles.extend([[i, i + 2, i + 1], [i + 1, i + 2, i + 3]]);
    };
    for y in 0..stride {
        for x in 0..stride {
            let k = x + y * stride;
            if !cells[k] { continue; }
            if x > 0 && !cells[k - 1] { edge(point(x, y), point(x, y + 1)); }
            if y > 0 && !cells[k - stride] { edge(point(x + 1, y), point(x, y)); }
            if x + 1 < stride && !cells[k + 1] { edge(point(x + 1, y + 1), point(x + 1, y)); }
            if y + 1 < stride && !cells[k + stride] { edge(point(x, y + 1), point(x + 1, y + 1)); }
        }
    }
    if triangles.is_empty() { return None; }
    Some(SharedShape::trimesh(vertices, triangles).expect("nonempty edges of ice grid"))
}

fn shelf_cell(grid: &TerrainGrid, cells: &[bool], x: f32, y: f32) -> bool {
    if cells.is_empty() { return true; }
    let at = |v| (((v + grid.half()) / grid.cell) as usize).min(grid.n - 2);
    cells[at(y) * (grid.n - 1) + at(x)]
}

impl SandboxWorld {
    #[cfg(test)]
    fn sync_ice(&mut self, fraction: f32, depth: impl FnOnce(Vec3) -> Option<f32>) {
        let cover = Cover { fraction, ..Default::default() };
        self.sync_pack(cover, None, |_| Some(0.0), |p| depth(p).map(|lid| lid - cover.freeboard()), |p| p.as_dvec3());
    }

    pub(super) fn discard_ice(&mut self) {
        self.ice_base = None;
        self.remove_sheet();
    }

    fn remove_sheet(&mut self) {
        if let Some(sheet) = self.ice.take() {
            self.world.remove_collider(sheet.handle);
            self.world.remove_collider(sheet.keel);
            if let Some(walls) = sheet.walls { self.world.remove_collider(walls); }
            self.world.wake_up_all(true);
        }
    }

    pub(in crate::sandbox) fn ice_at(&self, point: Vec3) -> Option<&TerrainGrid> {
        let h = self.ice_height(point.x, point.y)?;
        ((h - point.z).abs() < 0.02).then(|| &self.ice.as_ref().unwrap().grid)
    }

    pub(in crate::sandbox) fn ice_height(&self, x: f32, y: f32) -> Option<f32> {
        let sheet = self.ice.as_ref()?;
        let z = sheet.grid.height(x, y)?;
        if !shelf_cell(&sheet.grid, &sheet.cells, x, y) { return None; }
        (z > self.terrain()?.height(x, y)? + 0.001).then_some(z)
    }

    /// A parked vehicle needs its feet on today's sea. Probe at the
    /// board height so even a kilometre-deep column starts near the
    /// surface. If the tide has gone out, only the exposed bed remains.
    pub(crate) fn landing_height(&self, x: f32, y: f32, sea: Option<(&crate::system::SystemBody, &Terrain)>) -> Option<f32> {
        if let Some(top) = self.ice_height(x, y) { return Some(top); }
        let base = self.board_height(x, y)?;
        let Some((body, terrain)) = sea else { return Some(base); };
        let bed = self.terrain()?.height(x, y)?;
        let water = Sea { frame: &self.frame, body, terrain };
        let h = water.at(Vec3::new(x, y, base)).map_or(bed, |s| base + s.depth_m as f32);
        Some(h.max(bed))
    }

    pub(super) fn hull_hits_ice(&self, pose: &Pose3, half: Vec3) -> bool {
        self.ice.as_ref().is_some_and(|s| self.box_hits_field(s.handle, pose, half)
            || self.box_hits_field(s.keel, pose, half)
            || s.walls.is_some_and(|h| self.box_hits_field(h, pose, half)))
    }

    /// A drifting plate can catch the edge of the hull while the centre
    /// is still in a lead. Find the two clearance limits over every closed
    /// cell that intersects the footprint, including a sloping waterline.
    pub(in crate::sandbox) fn ice_span(&self, at: Vec3, half: f32) -> Option<(f32, f32)> {
        let sheet = self.ice.as_ref()?;
        let grid = &sheet.grid;
        let bed = self.terrain()?;
        let edge = grid.half();
        if at.x.abs().max(at.y.abs()) >= edge + half { return None; }
        let index = |v: f32| (((v + edge) / grid.cell) as usize).min(grid.n - 2);
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for y in index(at.y - half)..=index(at.y + half) {
            for x in index(at.x - half)..=index(at.x + half) {
                if !sheet.cells.is_empty() && !sheet.cells[y * (grid.n - 1) + x] { continue; }
                let left = x as f32 * grid.cell - edge;
                let back = y as f32 * grid.cell - edge;
                for px in [left.max(at.x - half), (left + grid.cell).min(at.x + half)] {
                    for py in [back.max(at.y - half), (back + grid.cell).min(at.y + half)] {
                        let Some(z) = grid.height(px, py) else { continue };
                        if let Some(h) = bed.height(px, py).filter(|h| z > *h + 0.001) {
                            lo = lo.min((z - sheet.cover.thickness()).max(h));
                            hi = hi.max(z);
                        }
                    }
                }
            }
        }
        (lo <= hi).then_some((lo, hi))
    }

    /// Sample the tide at the deepest eligible point. The cached signed
    /// datum keeps intertidal flats independent of the board's riding mesh.
    pub(in crate::sandbox) fn sync_pack(&mut self, cover: Cover, openings: Option<&Fractures>,
        datum: impl Fn(Vec3) -> Option<f32>,
        tide: impl FnOnce(Vec3) -> Option<f32>, point: impl Fn(Vec3) -> bevy::math::DVec3) {
        self.frozen_sea = cover.fraction >= if self.frozen_sea { THAW } else { FREEZE };
        if !self.frozen_sea {
            self.ice_base = None;
            if self.ice.is_some() { self.remove_sheet(); self.refresh(); }
            return;
        }
        let Some((_, bed)) = self.terrain.as_ref() else { return };
        let n = bed.n;
        let base = self.ice_base.get_or_insert_with(|| IceBase::new(bed, datum));
        let Some(water) = base.probe.and_then(tide) else {
            if self.ice.is_some() { self.remove_sheet(); self.refresh(); }
            return;
        };
        let level = water + cover.freeboard();
        let openings = openings.filter(|f| f.len() > 0);
        let revision = openings.map_or(0, |f| f.revision());
        let solid = cover.fraction >= 0.935 && openings.is_none();
        // The thinnest collision feature is one terrain cell. Keep asleep
        // props asleep between meaningful translations of the pack.
        if self.ice.as_ref().is_some_and(|s| (level - s.level).abs() < 0.015
            && (cover.thickness() - s.cover.thickness()).abs() < 0.024
            && s.revision == revision && solid == s.cells.is_empty() && (solid || ((cover.fraction - s.cover.fraction).abs() < 0.018
                && cover.drift.distance_squared(s.cover.drift) < (bed.cell as f64 * 0.38).powi(2)))) { return; }

        // Only the tide can wet a column. Freeboard alone must never turn
        // adjacent dry ground into a slippery extension of the sheet.
        let mut grid = bed.clone();
        for (z, &mean) in grid.heights.iter_mut().zip(&base.heights) {
            if mean + water > *z + 0.001 { *z = mean + level; }
        }
        let heights = Array2::from_fn(n, n, |i, j| grid.heights[(n - 1 - i) * n + j]);
        let size = grid.half() * 2.0;
        let mut shape = SharedShape::heightfield(heights, Vec3::new(size, 1.0, size));
        let field = shape.make_mut().as_heightfield_mut().unwrap();
        let mut cells = if solid { Vec::new() } else { vec![false; (n - 1) * (n - 1)] };
        for y in 0..n - 1 {
            for x in 0..n - 1 {
                let i = y * n + x;
                let wet = [i, i + 1, i + n, i + n + 1].into_iter().any(|k| grid.heights[k] > bed.heights[k] + 0.001);
                let blocked = solid || (wet && {
                    let here = point(Vec3::new((x as f32 + 0.5) * bed.cell - bed.half(),
                        (y as f32 + 0.5) * bed.cell - bed.half(), grid.heights[i]));
                    cover.solid(here) && !openings.is_some_and(|f| f.open(here))
                });
                if !solid { cells[y * (n - 1) + x] = wet && blocked; }
                if !wet || !blocked {
                    field.set_cell_status(n - 2 - y, x, rapier3d::parry::shape::HeightFieldCellStatus::CELL_REMOVED);
                }
            }
        }
        let rot = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let collider = |shape, pos| ColliderBuilder::new(shape)
            .position(pos)
            .collision_groups(groups(G_TERRAIN, G_PROP | G_HELD | G_PLAYER))
            .friction_combine_rule(CoefficientCombineRule::Min)
            .friction(0.11)
            .restitution(0.02);
        self.remove_sheet();
        let thickness = cover.thickness();
        let handle = self.world.insert_collider(collider(shape.clone(), Pose3::from_parts(Vec3::ZERO, rot)), None);
        let keel = self.world.insert_collider(collider(shape, Pose3::from_parts(-Vec3::Z * thickness, rot)), None);
        let walls = lead_edges(&grid, &cells, thickness).map(|shape|
            self.world.insert_collider(collider(shape, Pose3::IDENTITY), None));
        self.ice = Some(Sheet { handle, keel, walls, level, grid, cells, cover, revision });

        // A rising tide or a new freeze can catch a floating prop halfway
        // through the lid. Keep a submerged body underneath if it fits.
        let bed = &self.terrain.as_ref().unwrap().1;
        let sheet = self.ice.as_ref().unwrap();
        let grid = &sheet.grid;
        for p in self.props.values_mut() {
            if p.frozen || p.held || p.out_of_range { continue; }
            let Some(b) = self.world.bodies.get_mut(p.handle) else { continue };
            let Some(c) = b.colliders().first().and_then(|i| self.world.colliders.get(*i)) else { continue };
            let at = b.center_of_mass();
            let Some((top, floor)) = grid.height(at.x, at.y).zip(bed.height(at.x, at.y)) else { continue };
            if top <= floor + 0.001 || !shelf_cell(grid, &sheet.cells, at.x, at.y) { continue; }
            let bounds = c.shape().compute_aabb(b.position());
            let bottom = top - thickness;
            if bounds.mins.z >= top || bounds.maxs.z <= bottom { continue; }
            let under = bottom - bounds.maxs.z - 0.003;
            let dz = if at.z < top - cover.freeboard() && bounds.mins.z + under > floor {
                under
            } else { top - bounds.mins.z + 0.003 };
            b.set_translation(b.translation() + Vec3::Z * dz, true);
            if b.linvel().z * dz < 0.0 { b.set_linvel(b.linvel().with_z(0.0), true); }
            p.now.pos.z += dz;
            p.prev.pos.z += dz;
            p.last_vel = b.linvel();
        }
        self.world.wake_up_all(true);
        self.refresh();
    }
}

#[derive(Default)]
pub(super) struct Float {
    hull: Option<Hull>,
    fraction: f32,
    wake_in: f32,
    // Removed after this Rapier step, even if the player changes modes.
    lift_n: f32,
    late_drag: Option<(Vec3, f32, f32)>,
}

impl Float {
    pub(super) fn finish_step(&mut self, b: &mut RigidBody) -> Vec3 {
        if self.lift_n != 0.0 {
            b.add_force(-Vec3::Z * self.lift_n, false);
            self.lift_n = 0.0;
        }
        // The swept displacement includes the dry part of the flight,
        // but the final velocity must include all the drag. A collision
        // may already have removed this momentum. Never undo a rebound.
        if let Some((dir, target, limit)) = self.late_drag.take() {
            let v = b.linvel();
            let dv = -dir * (v.dot(dir) - target).clamp(0.0, limit);
            b.set_linvel(v + dv, false);
            return dv;
        }
        Vec3::ZERO
    }
}

impl Prop {
    pub(in crate::sandbox) fn immersion(&self) -> f32 { self.fluid.fraction }
}

// Closed convex pieces, all in the same local frame. Oriented triangles
// are generated once, when the prop first comes close enough to get wet.
#[derive(Default)]
struct Hull {
    faces: Vec<[Vec3; 3]>,
    sphere: Option<(Vec3, f32)>,
    volume: f32,
    centre: Vec3,
    half: Vec3,
}

#[derive(Default, Clone, Copy)]
struct Displaced {
    volume: f32,
    centre: Vec3,
    projected: f32,
}

impl Hull {
    fn new(shape: &dyn Shape) -> Self {
        let mut hull = Self::default();
        let Some(parts) = shape.as_compound() else { return hull };
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        let mut sum = Vec3::ZERO;
        for (pose, piece) in parts.shapes() {
            let (points, tris) = if let Some(b) = piece.as_cuboid() {
                b.to_trimesh()
            } else if let Some(h) = piece.as_convex_polyhedron() {
                h.to_trimesh()
            } else if let Some(b) = piece.as_ball() {
                // A ball is the only component in a PropShape::Ball.
                let centre = *pose * Vec3::ZERO;
                let r = b.radius;
                return Self { volume: std::f32::consts::TAU * (2.0 / 3.0) * r.powi(3), sphere: Some((centre, r)), centre, half: Vec3::splat(r), faces: Vec::new() };
            } else {
                continue;
            };
            let pts: Vec<_> = points.into_iter().map(|p| *pose * p).collect();
            let mid = pts.iter().copied().sum::<Vec3>() / pts.len().max(1) as f32;
            for &p in &pts { lo = lo.min(p); hi = hi.max(p); }
            for [i, j, k] in tris {
                let [a, b, c] = [i, j, k].map(|n| pts[n as usize]);
                let six = (a - mid).dot((b - mid).cross(c - mid));
                let dv = six.abs() / 6.0;
                hull.volume += dv;
                sum += (a + b + c + mid) * (dv * 0.25);
                hull.faces.push(if six < 0.0 { [a, c, b] } else { [a, b, c] });
            }
        }
        if hull.volume > 0.0 {
            hull.centre = sum / hull.volume;
            hull.half = (hi - hull.centre).max(hull.centre - lo);
        }
        hull
    }

    // Signed distance of the lowest point from the liquid plane. This is
    // only needed on fast entries. A rotated or hollow hull may touch much
    // later than its bounding sphere, especially on a grazing trajectory.
    fn clearance(&self, normal: Vec3, plane: Vec3) -> f32 {
        if let Some((centre, r)) = self.sphere { return (centre - plane).dot(normal) - r; }
        let lowest = self.faces.iter().flatten().map(|p| p.dot(normal)).fold(f32::INFINITY, f32::min);
        lowest - plane.dot(normal)
    }

    fn swept(&self, normal: Vec3, plane: Vec3, motion: Vec3, plunge: f32) -> (Displaced, f32) {
        let wet = self.wet(normal, plane, motion);
        if plunge <= 0.25 * self.half.max_element() || wet.volume >= self.volume * 0.25 { return (wet, 0.0); }
        let dry = if wet.volume > 0.0 { 0.0 } else { (self.clearance(normal, plane) / plunge).clamp(0.0, 1.0) };
        if dry >= 1.0 { return (wet, 1.0); }
        // Integrate over the part of the tick after first contact. Sampling
        // halfway through the whole tick misses late entries completely.
        let midpoint = 0.5 * (1.0 + dry) * plunge;
        (self.wet(normal, plane + normal * midpoint, motion), dry)
    }

    fn wet(&self, normal: Vec3, plane: Vec3, motion: Vec3) -> Displaced {
        let d = (plane - self.centre).dot(normal);
        if let Some((centre, r)) = self.sphere {
            // Volume and first moment of a spherical cap with height h.
            let h = (r + d).clamp(0.0, 2.0 * r);
            let volume = std::f32::consts::PI * h * h * (r - h / 3.0);
            let z = -0.75 * (2.0 * r - h).powi(2) / (3.0 * r - h).max(1e-6);
            let projected = std::f32::consts::PI * r * r * (h / (2.0 * r)).sqrt();
            return Displaced { volume, centre: centre + normal * z, projected };
        }
        let extent = self.half.dot(normal.abs());
        if d <= -extent { return Displaced::default(); }
        if d >= extent {
            let a = self.half;
            let projected = 4.0 * Vec3::new(a.y * a.z, a.z * a.x, a.x * a.y).dot(motion.abs());
            return Displaced { volume: self.volume, centre: self.centre, projected };
        }

        // Clip triangles against the tangent plane. A triangle closing the
        // waterline contributes no volume because the reference is on it.
        let reference = self.centre + normal * d;
        let mut sum = Vec3::ZERO;
        let mut six = 0.0;
        let mut front = 0.0;
        let mut back = 0.0;
        for face in &self.faces {
            let mut points = [Vec3::ZERO; 4];
            let mut n = 0;
            let mut a = face[2] - reference;
            let mut za = a.dot(normal);
            for p in face {
                let b = *p - reference;
                let zb = b.dot(normal);
                if (za <= 0.0) != (zb <= 0.0) {
                    points[n] = a.lerp(b, za / (za - zb));
                    n += 1;
                }
                if zb <= 0.0 {
                    points[n] = b;
                    n += 1;
                }
                a = b;
                za = zb;
            }
            for i in 2..n {
                let (a, b, c) = (points[0], points[i - 1], points[i]);
                let area = (b - a).cross(c - a);
                let v = a.dot(area);
                sum += (a + b + c) * v;
                six += v;
                let along = 0.5 * area.dot(motion);
                front += along.max(0.0);
                back += (-along).max(0.0);
            }
        }
        if six <= self.volume * 1e-6 { return Displaced::default(); }
        Displaced {
            volume: (six / 6.0).min(self.volume),
            centre: self.centre + (reference + sum * (0.25 / six) - self.centre).clamp(-self.half, self.half),
            // The waterline closes the smaller projected side.
            projected: front.max(back),
        }
    }
}

/// A collision hull is an envelope. Water can pass through an open metal
/// frame but not through a sealed barrel or the cabin of a parked ship.
/// Limit the excluded volume of porous/open props by the material mass.
fn excluded(volume: f32, mass: f32, surface: Surface) -> f32 {
    let bound = match surface {
        Surface::Metal if mass < 10_000.0 => 2_900.0,
        Surface::Concrete => 2_200.0,
        Surface::Glass => 2_400.0,
        Surface::Wood => 490.0,
        Surface::Flesh => 970.0,
        _ => return volume,
    };
    volume.min(mass / bound)
}

struct Force {
    dt: f32,
    gravity: f32,
    displaced: f32,
    fraction: f32,
    density: f32,
    area: f32,
    viscosity: f32,
    ice: f32,
    flow: Vec3,
}

impl Force {
    fn apply(&self, body: &mut RigidBody, centre: Vec3, dry: f32, state: &mut Float) -> Vec3 {
        let dt = self.dt * (1.0 - dry);
        let m = body.mass().max(0.001);
        let ratio = self.displaced * self.density / m;
        let v = body.linvel();
        let w = body.angvel();
        // A share of displaced liquid accelerates with the body. Solve
        // (m + added_mass) * a = rho*g*V - m*g + drag. Rapier will still
        // add gravity after these impulses.
        let added = 0.48 * ratio;
        let lift = self.gravity * dt * (ratio + added) / (1.0 + added);
        let rel = v + Vec3::Z * (lift - self.gravity * self.dt) - self.flow;
        let radius = (self.displaced * 0.239).cbrt().max(0.015);
        // A body bobbing across the surface also loses energy radiating
        // gravity waves. Use their local frequency scale. Pure quadratic
        // drag alone lets a light prop bob almost indefinitely in low g.
        let radiation = 0.74 * (self.gravity / radius).sqrt() * self.displaced * self.density * (1.0 - self.fraction).max(0.0).sqrt();
        let drag = 0.5 * self.density * self.area * (0.91 + 1.25 * self.ice) * rel.length()
            + 6.0 * std::f32::consts::PI * self.viscosity * radius + radiation;
        let k = dt * drag / (m * (1.0 + added));
        // Keep the ballistic portion of this sweep. Applying an impulse
        // for the whole tick could strand a fast object above the water.
        let damp = (1.0 - dry) * k / (1.0 + k);
        if dry > 0.0 && let Some(dir) = rel.try_normalize() {
            let speed = rel.length();
            state.late_drag = Some((dir, self.flow.dot(dir) + speed / (1.0 + k), dry * speed * k / (1.0 + k)));
        }
        // Pressure and form drag act through the displaced volume, so
        // partially immersed boxes right themselves instead of levitating.
        // Match gravity in every solver substep. Delivering all the lift
        // up front leaves a stationary float with a fictitious downward
        // velocity at the end of every frame. The restoring moment still
        // acts at the centre of buoyancy.
        state.lift_n = m * lift / self.dt;
        let dv = Vec3::Z * lift - rel * damp;
        let wake = body.is_sleeping() || self.fraction < 0.999;
        body.add_force(Vec3::Z * state.lift_n, wake);
        body.apply_impulse(-rel * (damp * m), false);
        body.apply_torque_impulse((centre - body.center_of_mass()).cross(dv * m), false);
        let spin = body.angvel();
        let wet = ratio / (1.0 + ratio);
        let angular_drag = wet * (3.0 + 1.15 * radius * spin.length() + 3.0 * self.ice);
        // Tiny moments of inertia (thin sheets) can otherwise turn a single
        // corner of a newly wetted hull through a whole revolution per tick.
        body.set_angvel(spin.clamp_length_max(w.length().max(12.0)) / (1.0 + dt * angular_drag), false);
        dv
    }
}

impl SandboxWorld {
    pub(in crate::sandbox) fn fluid_step(&mut self, b: &SystemBody, terrain: &Terrain, events: &mut Vec<WaterImpact>) {
        let dt = self.world.integration_parameters.dt;
        let sea = Sea { body: b, terrain, frame: &self.frame };
        for p in self.props.values_mut() {
            if p.frozen || p.out_of_range { continue; }
            let Some(body) = self.world.bodies.get_mut(p.handle) else { continue };
            let at = body.center_of_mass();
            let state = &mut p.fluid;
            state.wake_in = (state.wake_in - dt).max(0.0);
            let Some(sample) = sea.at(at) else { state.fraction = 0.0; continue };
            let h = sample.depth_m as f32;
            let cap = self.ice.as_ref().filter(|s| shelf_cell(&s.grid, &s.cells, at.x, at.y))
                .and_then(|s| s.grid.height(at.x, at.y));
            if cap.is_some_and(|z| at.z >= z) {
                state.fraction = 0.0;
                continue;
            }
            let flow = sea.flow(sample);
            let v = body.linvel() - flow;
            if h < -p.radius * 1.1 - v.length() * dt { state.fraction = 0.0; continue; }
            if state.hull.is_none() {
                let Some(c) = body.colliders().first().and_then(|i| self.world.colliders.get(*i)) else { continue };
                state.hull = Some(Hull::new(c.shape()));
            }
            let Some(hull) = state.hull.as_ref().filter(|h| h.volume > 1e-10) else { continue };
            let rot = *body.rotation();
            let inv = rot.inverse();
            let up = (self.frame.axes.transpose() * sample.normal).as_vec3().try_normalize().unwrap_or(Vec3::Z);
            let surface = at + Vec3::Z * h;
            let plane = inv * (surface - body.translation());
            let normal = inv * up;
            let motion = inv * v.normalize_or_zero();
            let plunge = -up.dot(v) * dt;
            let (wet, dry) = hull.swept(normal, plane, motion, plunge);
            let previous = state.fraction;
            state.fraction = wet.volume / hull.volume;
            let effective = excluded(hull.volume, p.mass, p.surface);
            let size = (effective * 0.239).cbrt().clamp(0.02, p.radius.max(0.02));
            let crossing = previous < 0.002 && state.fraction >= 0.002;
            let emerging = previous >= 0.002 && state.fraction < 0.002;
            if cap.is_none() && state.wake_in <= 0.0 && h.abs() < p.radius * 1.25 + plunge.abs() {
                let fast = v.dot(up).abs() > 0.38;
                let kind = if crossing && fast {
                    Some(Kind::Entry)
                } else if emerging && fast {
                    Some(Kind::Exit)
                } else if (0.002..0.995).contains(&state.fraction) && v.reject_from_normalized(up).length_squared() > 0.38 {
                    Some(Kind::Wake)
                } else { None };
                if let Some(kind) = kind {
                    let contact = surface + v.reject_from_normalized(up) * (dry * dt);
                    sea.hit(events, kind, contact, v, p.mass, size);
                    state.wake_in = (size / v.length().max(0.1)).clamp(0.065, 0.32);
                }
            }
            if p.held || wet.volume <= 0.0 { continue; }
            let displaced = effective * state.fraction;
            let density = sample.liquid.density_kg_m3;
            // A resting negative-buoyancy prop need not wake until a current
            // or a new liquid is strong enough to lift it.
            if body.is_sleeping() && density * effective < p.mass && flow.length_squared() < 0.20 { continue; }
            let area = wet.projected * (effective / hull.volume).powf(2.0 / 3.0);
            let force = Force {
                dt, gravity: self.gravity, displaced, fraction: state.fraction, density, area, flow,
                viscosity: sample.liquid.viscosity_pa_s, ice: sample.liquid.ice,
            };
            // Water has its own sound. Don't turn the deceleration into a
            // second, spurious impact against a hard object in world.step.
            let centre = body.translation() + rot * wet.centre;
            p.last_vel += force.apply(body, centre, dry, state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::movement::TICK;

    fn frame() -> LocalFrame {
        LocalFrame::at(ObjectRef::Body(0), DVec3::ONE, DVec3::Z * 6_371_000.0)
    }

    fn cube() -> Hull {
        let shared = SharedShape::compound(vec![(Pose3::identity(), SharedShape::cuboid(0.5, 0.5, 0.5))]);
        Hull::new(&*shared)
    }

    #[test]
    fn ocean_displaced_volume_and_centre_of_buoyancy() {
        let hull = cube();
        assert!((hull.volume - 1.0).abs() < 1e-5);
        for height in 1..100 {
            let h = height as f32 * 0.01;
            let d = hull.wet(Vec3::Z, Vec3::Z * (h - 0.5), Vec3::X);
            assert!((d.volume - h).abs() < 1e-5, "volume {}", d.volume);
            assert!((d.centre.z - (h - 1.0) * 0.5).abs() < 1e-5);
            assert!((d.projected - h).abs() < 1e-5);
        }
        for normal in [Vec3::ONE.normalize(), Vec3::new(0.5, 0.3, 1.0).normalize()] {
            let a = hull.wet(normal, normal * 0.13, Vec3::Y);
            let b = hull.wet(-normal, normal * 0.13, Vec3::Y);
            assert!((a.volume + b.volume - 1.0).abs() < 1e-5);
            assert!((a.volume * a.centre + b.volume * b.centre).length() < 1e-5);
        }
    }

    #[test]
    fn ocean_rounded_bottoms_and_offset_colliders() {
        let mid = Vec3::new(1.75, -2.0, 4.0);
        let shared = SharedShape::compound(vec![(Pose3::from_translation(mid), SharedShape::ball(0.5))]);
        let hull = Hull::new(&*shared);
        let half = hull.wet(Vec3::Y, mid, Vec3::Z);
        assert!((half.volume - std::f32::consts::PI / 12.0).abs() < 1e-6);
        assert!((half.centre - (mid - Vec3::Y * 0.1875)).length() < 1e-6);
    }

    #[test]
    fn ocean_swept_entry_preserves_flight_then_dissipates_momentum() {
        let mut w = SandboxWorld::new(frame(), TICK);
        let grid = TerrainGrid { n: 33, cell: 1.0, heights: vec![-8.0; 33 * 33] };
        w.set_terrain(grid);
        let shape = PropShape::Box { centre: Vec3::ZERO, half: Vec3::splat(0.05) };
        let id = w.spawn(&shape, Vec3::Z * 1.4, Quat::IDENTITY, 0.9, Surface::WoodCrate).unwrap();
        w.set_velocity(id, -Vec3::Z * 100.0, None);
        let p = w.props.get_mut(&id).unwrap();
        let b = w.world.bodies.get_mut(p.handle).unwrap();
        let hull = Hull::new(w.world.colliders[b.colliders()[0]].shape());
        let plane = -b.translation();
        let (miss, _) = hull.swept(Vec3::Z, plane, -Vec3::Z, 1.34);
        assert_eq!(miss.volume, 0.0);
        let (wet, dry) = hull.swept(Vec3::Z, plane, -Vec3::Z, 1.50);
        assert!((dry - 0.9).abs() < 1e-5);
        assert!((wet.volume / hull.volume - 0.75).abs() < 0.001);
        let f = Force {
            dt: TICK, gravity: 9.81, density: 1000.0, displaced: wet.volume, fraction: wet.volume / hull.volume,
            area: wet.projected, viscosity: 0.001, ice: 0.0, flow: Vec3::ZERO,
        };
        f.apply(b, b.translation() + wet.centre, dry, &mut p.fluid);
        w.step(&mut Vec::new());
        let (at, v) = w.motion(id).unwrap();
        assert!(at.z < 0.05 && (-78.0..-40.0).contains(&v.z), "entry {at:?} {v:?}");
        assert!(w.body(id).unwrap().user_force().length() < 1e-5);
    }

    #[test]
    fn ocean_archimedes_equilibrium_and_sinking_in_rapier() {
        let hull = cube();
        for (gravity, density, material) in [(9.81, 1026.0, Surface::WoodCrate), (1.35, 450.0, Surface::WoodCrate), (9.81, 1026.0, Surface::Metal)] {
            let mut w = SandboxWorld::new(frame(), TICK);
            w.gravity = gravity;
            w.set_terrain(TerrainGrid { n: 33, cell: 1.0, heights: vec![-8.0; 33 * 33] });
            let shape = PropShape::Box { centre: Vec3::ZERO, half: Vec3::splat(0.5) };
            let id = w.spawn(&shape, Vec3::Z * 0.6, Quat::IDENTITY, 200.0, material).unwrap();
            let volume = excluded(hull.volume, 200.0, material);
            let mut impacts = Vec::new();
            for _ in 0..1200 {
                let p = w.props.get_mut(&id).unwrap();
                let b = w.world.bodies.get_mut(p.handle).unwrap();
                let at = b.translation();
                let rot = *b.rotation();
                let inv = rot.inverse();
                let wet = hull.wet(inv * Vec3::Z, inv * (-at), inv * b.linvel().normalize_or_zero());
                if wet.volume > 0.0 {
                    let f = Force { dt: TICK, gravity, density, displaced: volume * wet.volume, fraction: wet.volume, area: wet.projected * volume.powf(2.0 / 3.0), viscosity: 0.001, ice: 0.0, flow: Vec3::ZERO };
                    f.apply(b, at + rot * wet.centre, 0.0, &mut p.fluid);
                }
                w.step(&mut impacts);
            }
            let (at, vel) = w.motion(id).unwrap();
            let target = if material == Surface::Metal { -7.5 } else { 0.5 - 200.0 / density };
            assert!((target - at.z).abs() < 0.012 && vel.length() < 0.012, "expected {target}, got {at:?} {vel:?}");
        }
    }

    #[test]
    fn ocean_streaming_a_deep_bed_does_not_drop_a_float() {
        let frame = frame();
        let size = Size { radius_m: frame.anchor.length(), shape: DVec3::ONE };
        let mut w = SandboxWorld::new(frame, TICK);
        let grid = |z| TerrainGrid { n: 33, cell: 1.0, heights: vec![z; 33 * 33] };
        w.replace_ground(frame, size, grid(0.0), None);
        let shape = PropShape::Box { centre: Vec3::ZERO, half: Vec3::splat(0.5) };
        let id = w.spawn(&shape, Vec3::Z * 0.42, Quat::IDENTITY, 80.0, Surface::WoodCrate).unwrap();
        for h in [-0.3, -425.0, -37.0, -1700.0] {
            w.replace_ground(frame, size, grid(h), Some(grid(0.0)));
            w.lift_onto_ground();
            let (p, _) = w.motion(id).unwrap();
            assert!((p.z - 0.42).abs() < 0.005, "bed {h} float {p:?}");
        }
        // The same grid becoming dry land must still carry the crate with it.
        w.replace_ground(frame, size, grid(0.25), None);
        assert!((w.motion(id).unwrap().0.z - 0.67).abs() < 0.005);
    }

    #[test]
    fn ocean_pack_ice_holds_props_and_stops_sweeps_from_both_sides() {
        let frame = frame();
        let mut world = SandboxWorld::new(frame, TICK);
        let grid = |z| TerrainGrid { n: 33, cell: 1.0, heights: vec![z; 33 * 33] };
        let size = Size { radius_m: frame.anchor.length(), shape: DVec3::ONE };
        world.replace_ground(frame, size, grid(-8.0), Some(grid(0.0)));
        let shape = PropShape::Box { centre: Vec3::ZERO, half: Vec3::splat(0.25) };
        let id = world.spawn(&shape, Vec3::new(3.0, 0.0, 0.12), Quat::IDENTITY, 15.0, Surface::WoodCrate).unwrap();
        world.sync_ice(0.56, |_| panic!("frazil queried"));
        assert!(world.ice_height(0.0, 0.0).is_none());
        world.sync_ice(0.99, |_| Some(0.08));
        assert!(world.motion(id).unwrap().0.z > 0.32);
        let inner = Vec3::splat(0.08);
        assert!(world.box_blocked(Vec3::new(0., 0., -0.42), inner));
        assert!(!world.box_blocked(Vec3::new(0., 0., -1.76), inner));
        for side in [-1.0, 1.0] {
            let at = Vec3::new(0.18, 0.39, 2.0 * side);
            let hit = world.sweep_box(at, -at, Vec3::splat(0.3)).unwrap();
            let slab = world.ice.as_ref().unwrap().cover.thickness();
            let z = if side < 0. { 0.08 - slab } else { 0.08 };
            assert!((hit.point.z - z).abs() < 0.005 && hit.normal.z * side > 0.95, "{hit:?}");
        }
        let mut impacts = Vec::new();
        for _ in 0..180 { world.step(&mut impacts); }
        assert!((world.motion(id).unwrap().0.z - 0.33).abs() < 0.02);
        assert!(!world.ground_contacts(id).is_empty());
        world.sync_ice(0.97, |_| Some(0.18));
        assert!((world.motion(id).unwrap().0.z - 0.43).abs() < 0.02);
        world.sync_ice(0.53, |_| None);
        assert!(world.ice_height(0.0, 0.0).is_none());
        for _ in 0..30 { world.step(&mut impacts); }
        assert!(world.motion(id).unwrap().0.z < 0.0, "still held by removed ice");
        world.sync_ice(1.0, |_| Some(0.0));
        world.resize(Size { radius_m: size.radius_m * 1.1, ..size });
        assert!(world.ice.is_none());
        world.sync_ice(1.0, |_| Some(0.0));
        world.rebase(frame);
        assert!(world.ice.is_none());
        world.sync_ice(1.0, |_| Some(0.0));
        world.clear_terrain();
        assert!(world.ray(Vec3::Z, -Vec3::Z, 5.0, None).is_none());
    }

    #[test]
    fn ocean_leads_remain_open_to_swimmers_and_rays_until_the_pack_joins() {
        let f = frame();
        let mut w = SandboxWorld::new(f, TICK);
        let grid = |z| TerrainGrid { n: 65, cell: 1.0, heights: vec![z; 65 * 65] };
        let size = Size { radius_m: f.anchor.length(), shape: DVec3::ONE };
        w.replace_ground(f, size, grid(-8.0), Some(grid(0.0)));
        let mut open = 0;
        let mut closed = 0;
        w.sync_ice(0.64, |_| Some(0.0));
        for y in -25..25 {
            for x in -25..25 {
                let p = Vec3::new(x as f32 + 0.47, y as f32 + 0.51, 1.);
                let shelf = w.ice_height(p.x, p.y).is_some();
                assert_eq!(w.ray(p, -Vec3::Z, 2., None).is_some(), shelf);
                if shelf { closed += 1; } else { open += 1; }
            }
        }
        assert!(closed > 300 && open > 300, "open {open} closed {closed}");
        w.sync_ice(0.56, |_| Some(0.0));
        assert!(w.ice.is_some(), "thaw hysteresis");
        w.sync_ice(0.50, |_| Some(0.0));
        assert!(w.ice.is_none());
    }

    #[test]
    fn ocean_pack_ice_keeps_divers_below_and_lifts_treading_swimmers() {
        use crate::sandbox::{movement::{Player, UNIT_M}, water};
        let mut w = SandboxWorld::new(frame(), TICK);
        let grid = |z| TerrainGrid { n: 33, cell: 1.0, heights: vec![z; 33 * 33] };
        w.set_terrain(grid(-8.0));
        w.board = Some(grid(0.0));
        w.sync_ice(1.0, |_| Some(0.0));
        for (depth, above) in [(1.09, true), (1.26, true), (1.32, false), (5.0, false)] {
            let mut p = Player::at(-Vec3::Z * depth / UNIT_M);
            water::clear_ice(&mut p, &w, &mut water::Swimmer::default());
            assert_eq!(p.origin.z > 0.0, above);
            if !above {
                let head = (p.origin.z + crate::sandbox::movement::HULL_HEIGHT) * UNIT_M;
                assert!(head < -w.ice.as_ref().unwrap().cover.thickness());
            }
        }
        let mut swim = water::Swimmer::default();
        // The wave trough collapses by 35 cm as slush locks solid.
        swim.last_eye_m = Some(0.10);
        let mut p = Player::at(-Vec3::Z * 1.47 / UNIT_M);
        water::clear_ice(&mut p, &w, &mut swim);
        assert!(p.origin.z > 0.0);
        assert!(swim.last_eye_m.is_none());
        // Previously submerged but in a crest that now flattens.
        swim.last_eye_m = Some(-0.17);
        let mut p = Player::at(-Vec3::Z * 1.16 / UNIT_M);
        water::clear_ice(&mut p, &w, &mut swim);
        assert!(p.origin.z * UNIT_M < -1.37);
    }

    #[test]
    fn ocean_frozen_tide_floods_only_low_undrained_sand_without_a_board() {
        let mut w = SandboxWorld::new(frame(), TICK);
        let mut bed = TerrainGrid { n: 33, cell: 1.0, heights: vec![0.20; 33 * 33] };
        for row in bed.heights.chunks_exact_mut(33) { row[20..].fill(0.46); }
        w.set_terrain(bed);
        assert!(w.board.is_none());
        let cover = Cover { fraction: 1.0, ..Default::default() };
        // A bed 20 cm above mean sea is wet at +40 cm. A dry bank
        // within freeboard and a drained impact basin must stay dry.
        w.sync_pack(cover, None, |p| (p.x > -4.0).then_some(0.0), |_| Some(0.40), |p| p.as_dvec3());
        let top = 0.40 + cover.freeboard();
        assert!((w.ice_height(0.0, 0.0).unwrap() - top).abs() < 1e-5);
        assert_eq!(w.board_height(0.0, 0.0), Some(0.20));
        for (x, expected) in [(-7.5, 0.20), (0.5, top), (7.5, 0.46)] {
            assert!((w.landing_height(x, 0.27, None).unwrap() - expected).abs() < 1e-5);
            let hit = w.ray(Vec3::new(x, 0.27, 1.5), -Vec3::Z, 3., None).unwrap();
            assert!((hit.point.z - expected).abs() < 0.002, "{hit:?}");
        }
        // The deepest point dries and floods again with the same bed.
        w.sync_pack(cover, None, |_| panic!("rebuilt datum"), |_| None, |p| p.as_dvec3());
        assert!(w.ice.is_none());
        w.sync_pack(cover, None, |_| panic!("rebuilt datum"), |_| Some(0.35), |p| p.as_dvec3());
        assert!((w.ice_height(0., 0.).unwrap() - 0.35 - cover.freeboard()).abs() < 1e-5);
        w.clear_terrain();
        assert!(w.ice_base.is_none());
    }

    #[test]
    fn ocean_diver_stays_below_a_plate_covering_only_one_shoulder() {
        use crate::sandbox::{movement::{HULL_HEIGHT, HULL_HALF, Player, UNIT_M}, water};
        let mut w = SandboxWorld::new(frame(), TICK);
        w.set_terrain(TerrainGrid { n: 65, cell: 1.0, heights: vec![-8.0; 65 * 65] });
        w.sync_ice(0.64, |_| Some(0.0));
        let half = HULL_HALF * UNIT_M;
        let height = HULL_HEIGHT * UNIT_M;
        let mut edge = None;
        'outer: for y in -26..26 {
            for x in -26..26 {
                let a = Vec3::new(x as f32 - 0.15, y as f32 + 0.5, -1.30);
                if w.ice_height(a.x, a.y).is_none() && w.ice_height(a.x + half, a.y).is_some() {
                    edge = Some(a);
                    break 'outer;
                }
            }
        }
        let at = edge.expect("open lead beside a solid floe");
        // Travel both vertically through a lead and sideways into the
        // floating rim, without touching the two horizontal faces.
        let slab = w.ice.as_ref().unwrap().cover.thickness();
        let mid = at.with_z(-0.5 * slab);
        let side = w.ray(mid, Vec3::X, 0.32, None).expect("submerged floe edge");
        assert!((side.point.x - at.x - 0.15).abs() < 0.002, "{side:?}");
        assert!(w.ray(mid.with_z(-2.), Vec3::Z, 2.5, None).is_none());
        let box_half = Vec3::splat(0.045);
        assert!(!w.box_blocked(mid, box_half));
        assert!(w.box_blocked(mid + Vec3::X * 0.37, box_half));
        let rim = w.sweep_box(mid, mid + Vec3::X * 0.65, box_half).unwrap();
        assert!(rim.normal.x < -0.98 && rim.fraction < 0.3, "{rim:?}");
        let centre = at + Vec3::Z * (height * 0.5);
        let inner = Vec3::new(half, half, height * 0.5) - Vec3::splat(0.003);
        assert!(w.box_blocked(centre, inner));
        assert!(!w.box_in_ground(centre, inner));
        let mut p = Player::at(at / UNIT_M);
        let mut swim = water::Swimmer::default();
        swim.last_eye_m = Some(-0.08);
        crate::sandbox::unstick(&mut p, &w);
        water::clear_ice(&mut p, &w, &mut swim);
        assert!(p.origin.z * UNIT_M + height < -slab);
        assert!(!w.box_blocked(p.origin * UNIT_M + Vec3::Z * (height * 0.5), inner));
        // Ordinary bed recovery still applies when no ice is in the box.
        p.origin.z = -8.08 / UNIT_M;
        crate::sandbox::unstick(&mut p, &w);
        assert!((p.origin.z * UNIT_M + 8.0).abs() < 0.03);
    }

    #[test]
    fn ocean_static_support_for_skater_leaves_bed_free_for_diving() {
        let mut w = SandboxWorld::new(frame(), TICK);
        let grid = |z| TerrainGrid { n: 33, cell: 1.0, heights: vec![z; 33 * 33] };
        w.set_terrain(grid(-8.0));
        w.board = Some(grid(0.0));
        assert_eq!(w.board_start(-Vec3::Z), Vec3::ZERO);
        assert!(w.static_triangles().0.iter().all(|p| p.z == 0.0));
        let bed = w.ray(Vec3::new(0.15, 0.23, 2.0), -Vec3::Z, 15.0, None).unwrap();
        assert!((bed.point.z + 8.0).abs() < 0.001);
        w.clear_terrain();
        assert_eq!(w.board_start(-Vec3::Z), -Vec3::Z);
    }
}
