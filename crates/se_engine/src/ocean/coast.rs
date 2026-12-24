//! Body-fixed swash window. The offshore spectrum drives the open boundaries.
//! Interior wet/dry fronts move only through fluxes between neighbouring cells.

use super::{Basis, Field, State, Terrain, smooth, spectrum};
use bevy::math::{DVec3, Vec2, Vec3, Vec4, Vec4Swizzles};

mod incident;
mod projection;
pub(super) mod roller;
mod solver;
#[cfg(test)]
mod tests;

pub(super) const SIDE: usize = 96;
const COUNT: usize = SIDE * SIDE;
const MID: f32 = (SIDE as f32 - 1.) * 0.5;
const STRIDE: usize = 4;
const NODES: usize = SIDE / STRIDE + 1;
const BLOCKED: f32 = 1024.;
const OFFSHORE: f32 = 6.;

#[derive(Default)]
pub(super) struct Coast {
    grid: Option<Box<Grid>>,
    transform: Vec4,
    background: Vec2,
    gravity: f32,
    last: Option<DVec3>,
}

#[derive(Clone, Copy, Default)]
struct Cell {
    // Raw height stays in the planet's reference datum. Bed is relative to the tide.
    ground: f32,
    bed: f32,
    h: f32,
    // Depth-integrated discharges through the east and north faces (m²/s).
    q: Vec2,
    foam: f32,
    wet: f32,
    connected: bool,
}

impl Cell {
    /// Breaking waves arrive from the sea. A drained cell or a pool
    /// isolated behind a sill only has foam from its own flow.
    fn incoming(&self) -> f32 {
        if self.connected { smooth(0.004, 0.08, self.h) } else { 0. }
    }
}

#[derive(Default, Clone, Copy)]
struct Drift {
    mean: Vec3,
    flux: Vec2,
}

struct Grid {
    frame: Basis,
    // Offset of the current patch in the original swash lattice, modulo 256.
    travelled: Vec2,
    projection: projection::Projection,
    cells: Vec<Cell>,
    flux: Vec<Vec2>,
    drain: Vec<f32>,
    surface: Vec<Vec4>,
    // Horizontal velocity, rise rate and fresh air entrainment. This also
    // feeds the GPU, which uses the third channel for incoming foam.
    motion: Vec<Vec4>,
    drift: Vec<Drift>,
    reconnect: bool,
    frontier: Vec<usize>,
    cursor: usize,
    age: f32,
    revision: u64,
    level: f32,
}

impl Coast {
    pub(super) fn update(&mut self, terrain: &Terrain, sea: &State, dt: f32) {
        self.advance(sea, dt, terrain.dent_revision(), |dir| {
            let z = terrain.ground_height(dir)?;
            if terrain.dent().and_then(|dent| dent.sea(dir)).is_some_and(|water| water < 0.5) {
                return None;
            }
            Some(z as f32)
        });
    }

    fn advance(&mut self, sea: &State, dt: f32, revision: u64, bed: impl Fn(DVec3) -> Option<f32>) {
        let here = sea.basis;
        let level = sea.tide.level(here.up) as f32;
        let travel = self.last.replace(here.origin).map_or(0., |p| p.distance(here.origin));
        if !dt.is_finite() || !(0.0..=0.20).contains(&dt) || !level.is_finite()
            || !here.origin.is_finite() || here.radius < 400. || travel > 12.
            || sea.liquid.ice >= 0.995 || !sea.gravity.is_finite() || sea.gravity <= 0.
        {
            self.grid = None;
            self.transform = Vec4::ZERO;
            return;
        }
        if self.grid.as_ref().is_some_and(|g| g.revision != revision || (g.level - level).abs() > 0.5) {
            self.grid = None;
        }
        if self.grid.is_none() {
            self.transform = Vec4::ZERO;
            if dt == 0. || !near_shore(here, level, &bed) { return; }
            self.grid = Some(Box::new(Grid::new(here, level, revision, &bed)));
        }
        let grid = self.grid.as_deref_mut().unwrap();
        let delta = grid.frame.project(here.origin - grid.frame.origin).as_vec2();
        let shift = (delta / STRIDE as f32).round().as_ivec2() * STRIDE as i32;
        // A tile can refine into deep water or disappear without camera motion.
        let moving = shift.x != 0 || shift.y != 0;
        let refreshed = dt > 0. && grid.age > 0. && grid.cursor == 0;
        if (moving || refreshed) && !near_shore(here, level, &bed) {
            self.grid = None;
            self.transform = Vec4::ZERO;
            return;
        }
        if moving { grid.shift(shift.x, shift.y, &bed); }
        // Tangent axes may rotate by pi over a polar crossing. The solver grid
        // retains its transported axes; both consumers use this same inverse map.
        let offset = grid.frame.project(here.origin - grid.frame.origin).as_vec2();
        let rot = grid.frame.project(here.east).as_vec2().normalize_or(Vec2::X);
        let s = 1. / SIDE as f32;
        self.transform = Vec4::new(0.5 + offset.x * s, 0.5 + offset.y * s, rot.x * s, rot.y * s);
        self.background = here.project(sea.current).as_vec2();
        self.gravity = sea.gravity;
        if dt == 0. { return; }
        grid.refresh(&bed, level);
        let incident = incident::Waves::new(&sea.waves, offset, rot);
        let current = grid.frame.project(sea.current).as_vec2();
        grid.solve(sea, current, &incident, dt);
    }

    /// uv = t.xy + (t.z*x - t.w*y, t.w*x + t.z*y) for tangent-plane metres.
    pub(super) fn transform(&self) -> Vec4 { self.transform }

    /// RGBA = elevation above tide, foam, ground wetness, spectrum replacement weight.
    pub(super) fn texels(&self) -> &[Vec4] {
        self.grid.as_ref().map_or(&[], |g| g.surface.as_slice())
    }

    pub(super) fn motion(&self) -> &[Vec4] {
        self.grid.as_ref().map_or(&[], |g| g.motion.as_slice())
    }

    // The vertical speed belongs to buoyancy. The GPU needs the open
    // water fraction instead. Pack it before the cubic reconstruction
    // so dry cells and edges have the same weight on both paths.
    pub(super) fn write_motion(&self, out: &mut [u8]) {
        let Some(grid) = &self.grid else { return };
        let stride = std::mem::size_of::<Vec4>();
        debug_assert_eq!(out.len(), stride * COUNT);
        for ((dst, m), cell) in out.chunks_exact_mut(stride).zip(self.motion()).zip(&grid.cells) {
            let packed = Vec4::new(m.x, m.y, cell.incoming(), m.w);
            dst.copy_from_slice(bytemuck::bytes_of(&packed));
        }
    }

    fn coords(&self, xy: Vec2) -> Option<(usize, f32, f32)> {
        let t = self.transform;
        let uv = t.xy() + Vec2::new(t.z * xy.x - t.w * xy.y, t.w * xy.x + t.z * xy.y);
        let p = uv * SIDE as f32 - Vec2::splat(0.5);
        if !(p.min_element() >= 0. && p.max_element() < SIDE as f32 - 1.) { return None; }
        let i = p.y as usize * SIDE + p.x as usize;
        Some((i, p.x.fract(), p.y.fract()))
    }

    pub(super) fn sample(&self, xy: Vec2) -> Vec4 {
        let Some(g) = self.grid.as_deref() else { return Vec4::ZERO };
        let Some((i, x, y)) = self.coords(xy) else { return Vec4::ZERO };
        reconstruct(&g.surface, i, x, y)
    }

    pub(super) fn apply(&self, xy: Vec2, below: f32, field: &mut Field) {
        let Some(g) = self.grid.as_deref() else { return };
        let Some((i, x, y)) = self.coords(xy) else { return };
        let sample = reconstruct(&g.surface, i, x, y);
        let a = sample.w;
        if a <= 0. { return; }
        let v = reconstruct(&g.motion, i, x, y);
        let moment = |n: usize| {
            let cell = g.drift[n];
            cell.flux.extend(cell.mean.z)
        };
        let drift = moment(i).lerp(moment(i + 1), x).lerp(moment(i + SIDE).lerp(moment(i + SIDE + 1), x), y);
        let shear = solver::shear(drift, below, self.gravity);
        let t = self.transform;
        let u = Vec2::new(v.x, v.y) + shear;
        let rotate = |v: Vec2| Vec2::new(t.z * v.x + t.w * v.y, t.z * v.y - t.w * v.x) * SIDE as f32;
        let local = rotate(u);
        // Match the solver axes even if they turn relative to the viewer.
        // ocean_field stores this stencil in the lower half of the coast
        // atlas. Sampling the gradients commutes with the cubic filter.
        let slope = reconstruct_from(i, x, y, |j| {
            let p = &g.surface;
            let (col, row) = (j % SIDE, j / SIDE);
            let diff = |pos: usize, stride: usize| {
                let lo = if pos == 0 { j } else { j - stride };
                let hi = if pos + 1 == SIDE { j } else { j + stride };
                p[hi].x - p[lo].x
            };
            let dx = diff(col, 1);
            let dy = diff(row, SIDE);
            Vec4::new(dx * 0.5, dy * 0.5, g.cells[j].incoming(), 0.)
        });
        field.height += a * (sample.x - field.height);
        // The short breaking crests are absent from the metre grid.
        // Preserve their aeration as the flow takes over. Both models
        // can see the same breaker, so count its coverage only once.
        let froth = sample.y.max(slope.z * field.foam);
        field.foam += a * (froth - field.foam);
        field.slope = field.slope.lerp(rotate(slope.xy()), a);
        // The caller adds the ambient current after evaluating this field.
        field.flow = field.flow.lerp(local - self.background, a);
        field.rise += a * (v.z - field.rise);
    }
}

// The solver conserves cell averages. Reconstruct a continuous field
// only at query time, just as ocean_sampling.wesl does at the lens.
// The positive cubic weights sum to one, preserve ramps and cannot ring
// past the extrema of the wet fractions. Centre differences keep exact
// constant values, including zero and one. The one-cell perimeter has
// no outside neighbour and uses the old linear sample in both paths.
fn reconstruct(a: &[Vec4], i: usize, x: f32, y: f32) -> Vec4 {
    reconstruct_from(i, x, y, |j| a[j])
}

fn reconstruct_from(i: usize, x: f32, y: f32, at: impl Fn(usize) -> Vec4) -> Vec4 {
    if !(1..SIDE - 2).contains(&(i % SIDE)) || !(1..SIDE - 2).contains(&(i / SIDE)) {
        return at(i).lerp(at(i + 1), x).lerp(at(i + SIDE).lerp(at(i + SIDE + 1), x), y);
    }
    let weights = |t: f32| {
        let s = 1. - t;
        [s.powi(3) / 6., (4. - 6. * s * s + 3. * s.powi(3)) / 6., t.powi(3) / 6.]
    };
    let cubic = |a: Vec4, b: Vec4, c: Vec4, d: Vec4, w: [f32; 3]| {
        b + (a - b) * w[0] + (c - b) * w[1] + (d - b) * w[2]
    };
    let w = weights(x);
    let row = |j: usize| cubic(at(j - 1), at(j), at(j + 1), at(j + 2), w);
    cubic(row(i - SIDE), row(i), row(i + SIDE), row(i + SIDE * 2), weights(y))
}

fn near_shore(frame: Basis, level: f32, bed: &impl Fn(DVec3) -> Option<f32>) -> bool {
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    for y in [-34., 0., 34.] {
        for x in [-34., 0., 34.] {
            let p = frame.origin + frame.lift(Vec2::new(x, y));
            if let Some(z) = bed(p.normalize()).filter(|z| z.is_finite()) {
                low = low.min(z - level);
                high = high.max(z - level);
            }
        }
    }
    low < -0.025 && high > -3.5 && high - low > 0.03
}

fn ground(frame: Basis, x: usize, y: usize, bed: &impl Fn(DVec3) -> Option<f32>) -> f32 {
    let pt = frame.origin + frame.lift(Vec2::new(x as f32 - MID, y as f32 - MID));
    bed(pt.normalize()).filter(|v| v.is_finite()).map_or(BLOCKED, |v| v.clamp(-128., 128.))
}

impl Grid {
    fn new(frame: Basis, level: f32, revision: u64, bed: &impl Fn(DVec3) -> Option<f32>) -> Self {
        let mut g = Self {
            frame, level, revision, age: 0., cursor: 0, travelled: Vec2::ZERO, projection: Default::default(),
            cells: vec![Cell::default(); COUNT], flux: vec![Vec2::ZERO; COUNT],
            drain: vec![1.; COUNT], surface: vec![Vec4::ZERO; COUNT], motion: vec![Vec4::ZERO; COUNT],
            drift: vec![Drift::default(); COUNT], reconnect: true, frontier: Vec::new(),
        };
        g.fill(SIDE as i32, 0, bed);
        g
    }

    fn shift(&mut self, dx: i32, dy: i32, bed: &impl Fn(DVec3) -> Option<f32>) {
        let p = self.frame.origin + self.frame.lift(Vec2::new(dx as f32, dy as f32));
        let up = p.normalize();
        let east = self.frame.north.cross(up).normalize();
        self.frame = Basis { origin: up * self.frame.radius, up, east, north: up.cross(east), radius: self.frame.radius };
        self.travelled = (self.travelled + Vec2::new(dx as f32, dy as f32)).rem_euclid(Vec2::splat(256.));
        let offset = dx + dy * SIDE as i32;
        // Row wraps belong to the newly exposed border and are filled below.
        let n = offset.unsigned_abs() as usize;
        let src = if offset < 0 { 0 } else { n };
        let dst = if offset < 0 { n } else { 0 };
        self.cells.copy_within(src..src + COUNT - n, dst);
        self.surface.copy_within(src..src + COUNT - n, dst);
        self.motion.copy_within(src..src + COUNT - n, dst);
        self.drift.copy_within(src..src + COUNT - n, dst);
        self.projection.shift(dx, dy);
        self.reconnect = true;
        self.fill(dx, dy, bed);
    }

    // Coarse bootstrap, then replace it with the actual one-metre samples in
    // refresh(). A missing terrain corner closes the cell rather than admitting
    // an ocean through an unloaded tile or a crater the impact solver dried.
    fn fill(&mut self, dx: i32, dy: i32, bed: &impl Fn(DVec3) -> Option<f32>) {
        let mut nodes = [f32::NAN; NODES * NODES];
        for y in 0..SIDE {
            for x in 0..SIDE {
                if (0..SIDE as i32).contains(&(x as i32 + dx)) && (0..SIDE as i32).contains(&(y as i32 + dy)) {
                    continue;
                }
                let mut sample = |x: usize, y: usize| {
                    let v = &mut nodes[y * NODES + x];
                    if v.is_nan() { *v = ground(self.frame, x * STRIDE, y * STRIDE, bed); }
                    *v
                };
                let (u, v) = (x / STRIDE, y / STRIDE);
                let a = sample(u, v);
                let b = sample(u + 1, v);
                let c = sample(u, v + 1);
                let d = sample(u + 1, v + 1);
                let z = if a.max(b).max(c).max(d) >= BLOCKED { BLOCKED } else {
                    let fx = (x % STRIDE) as f32 / STRIDE as f32;
                    let fy = (y % STRIDE) as f32 / STRIDE as f32;
                    let lo = a + (b - a) * fx;
                    lo + (c + (d - c) * fx - lo) * fy
                };
                let bottom = (z - self.level).max(-OFFSHORE);
                let i = y * SIDE + x;
                self.cells[i] = Cell { ground: z, bed: bottom, h: (-bottom).max(0.), ..Cell::default() };
                self.surface[i] = Vec4::ZERO;
                self.motion[i] = Vec4::ZERO;
                self.drift[i] = Drift::default();
            }
        }
    }

    fn refresh(&mut self, bed: &impl Fn(DVec3) -> Option<f32>, level: f32) {
        // A relatively prime step revisits all cells even if the player stops.
        // This amortizes terrain LOD changes without a full terrain scan per frame.
        for _ in 0..96 {
            self.cursor = (self.cursor + 137) % COUNT;
            let i = self.cursor;
            let z = ground(self.frame, i % SIDE, i / SIDE, bed);
            let c = &mut self.cells[i];
            if z != c.ground {
                let b = (z - self.level).max(-OFFSHORE);
                self.reconnect |= (c.bed < -0.025) != (b < -0.025);
                let previous = if c.h > 0. { c.h + c.bed } else { 0. };
                let h = (previous - b).max(0.);
                c.q *= (h / c.h.max(0.01)).min(1.);
                c.h = h;
                c.ground = z;
                c.bed = b;
            }
        }
        if self.level != level {
            for c in &mut self.cells {
                let b = (c.ground - level).max(-OFFSHORE);
                self.reconnect |= (c.bed < -0.025) != (b < -0.025);
                if c.h > 0. { c.h = (c.h + (c.bed - b)).max(0.); }
                c.bed = b;
            }
            self.level = level;
        }
    }
}
