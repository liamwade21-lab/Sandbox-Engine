//! A depth weighted pressure projection for the mean flow. See Haley,
//! Agarwal and Lermusiaux, Ocean Modelling 89 (2015). This local 2D
//! solve corrects the outside current. The wave flux remains free.
use super::{Cell, SIDE, Vec2, Vec4};

// Project the two unit currents on the wet lattice. A face is open
// only to the still-water depth shared by its neighbours.
#[derive(Default)]
pub(super) struct Projection {
    face: Vec<Vec2>,
    stencil: Vec<(Vec4, Vec2)>,
    phi: Vec<Vec2>,
    pub(super) target: Vec<Vec2>,
    tick: u32,
    passes: u16,
    last: Vec2,
    refresh: bool,
}

impl Projection {
    // Reuse the potential on the overlapping part of a moving window.
    pub(super) fn shift(&mut self, dx: i32, dy: i32) {
        if self.phi.is_empty() { return; }
        let n = SIDE * SIDE;
        let shift = dx + dy * SIDE as i32;
        let src = shift.max(0) as usize;
        let dst = (-shift).max(0) as usize;
        self.phi.copy_within(src..n - dst, dst);
        for (i, p) in self.phi.iter_mut().enumerate() {
            let x = (i % SIDE) as i32;
            let y = (i / SIDE) as i32;
            let interior = 1..SIDE as i32 - 1;
            if !interior.contains(&x) || !interior.contains(&y)
                || !interior.contains(&(x + dx)) || !interior.contains(&(y + dy)) { *p = Vec2::ZERO; }
        }
        self.refresh = true;
        self.passes = 0;
    }

    fn assemble(&mut self, cells: &[Cell]) {
        for y in 0..SIDE {
            for x in 0..SIDE {
                let i = x + SIDE * y;
                let depth = |j: usize| if cells[j].connected { -cells[j].bed } else { 0. };
                let h = depth(i);
                let east = if x + 1 < SIDE { h.min(depth(i + 1)) } else { 0. };
                let north = if y + 1 < SIDE { h.min(depth(i + SIDE)) } else { 0. };
                self.face[i] = Vec2::new(east, north);
                if x == 0 || y == 0 || x + 1 == SIDE || y + 1 == SIDE { continue; }
                let west = self.face[i - 1].x;
                let south = self.face[i - SIDE].y;
                let scale = 1.0 / (west + east + south + north).max(0.001);
                let weights = Vec4::new(west, east, south, north) * scale;
                let source = Vec2::new(west - east, south - north) * scale;
                self.stencil[i] = (weights, source);
                if h <= 0.0 { self.phi[i] = Vec2::ZERO; }
            }
        }
        self.refresh = false;
    }

    // Solve div(H grad phi) = div(H U) for both unit basis vectors.
    // Open edges use zero potential. Dry faces have zero conductance.
    // Keep the red/black SOR iterate across frames so a change of wind
    // can use the current solution without solving the system again.
    pub(super) fn update(&mut self, cells: &[Cell], current: Vec2, g: f32, rebuild: bool) {
        let n = SIDE * SIDE;
        let first = self.phi.is_empty();
        if first {
            self.phi.resize(n, Vec2::ZERO);
            self.face.resize(n, Vec2::ZERO);
            self.stencil.resize(n, (Vec4::ZERO, Vec2::ZERO));
            self.target.resize(n, Vec2::ZERO);
        }
        self.tick = self.tick.wrapping_add(1);
        if first || rebuild || self.refresh || self.tick % 16 == 0 { self.assemble(cells); }
        if self.passes >= 140 && !rebuild && self.tick % 4 != 0
            && (self.last - current).length_squared() < 0.0001 { return; }
        self.last = current;
        self.passes = self.passes.saturating_add(1);
        let a = &mut self.phi;
        for _ in 0..(if first { 12 } else { 1 }) {
            for color in 0..2 {
                for y in 1..SIDE - 1 {
                    for x in ((1 + ((y + color) & 1))..SIDE - 1).step_by(2) {
                        let i = x + SIDE * y;
                        let (w, b) = self.stencil[i];
                        let p = a[i - 1] * w.x + a[i + 1] * w.y + a[i - SIDE] * w.z + a[i + SIDE] * w.w + b;
                        a[i] = a[i].lerp(p, 1.85);
                    }
                }
            }
        }
        let ceiling = 2.7 * current.length();
        for i in 0..n {
            let h = self.face[i];
            let east = a[(i + 1).min(n - 1)] - a[i];
            let north = a[(i + SIDE).min(n - 1)] - a[i];
            let u = current - Vec2::new(east.dot(current), north.dot(current));
            // Do not drive supercritical flow by pumping a large basin
            // through an unresolved one metre strait. This bounds only
            // the background source, never the moving wave or the flux.
            let cap = |h: f32| ceiling.min(0.49 * (g * h).sqrt());
            let limit = Vec2::new(cap(h.x), cap(h.y));
            self.target[i] = h * u.clamp(-limit, limit);
        }
    }
}
