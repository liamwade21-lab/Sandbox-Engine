//! Staggered shallow water equations with upwind momentum advection. Depth at cell centres,
//! discharge on faces. One metre spacing makes dt/dx numerically equal to dt.

use super::{Cell, Grid, SIDE, State, Vec2, Vec3, Vec4, incident::Waves, smooth};

/// The moving average of (surface displacement * orbital velocity) estimates
/// wave volume transport. Carry it forward in the crest and return it near the
/// bottom. Integral of 3(1-z)^2 - 1 over the water column is exactly zero.
pub(super) fn shear(drift: Vec3, below: f32, gravity: f32) -> Vec2 {
    if drift.z <= 0.1 { return Vec2::ZERO; }
    let height = 1. - (below / drift.z).clamp(0., 1.);
    let flow = Vec2::new(drift.x, drift.y) / drift.z;
    let limit = 0.20 * (gravity * drift.z).sqrt();
    flow.clamp_length_max(limit) * (smooth(0.1, 0.38, drift.z) * (3. * height * height - 1.))
}

#[derive(Clone, Copy)]
struct Step {
    dt: f32,
    g: f32,
    viscosity: f32,
    drag: f32,
    friction: f32,
    foam_seconds: f32,
}

impl Step {
    // A face opens only when one free surface clears the higher sill. Using
    // the free-surface gradient preserves a still lake over an uneven bottom.
    fn face(self, a: Cell, b: Cell, q: f32, neighbours: f32) -> f32 {
        let za = a.h + a.bed;
        let zb = b.h + b.bed;
        let sill = a.bed.max(b.bed);
        let high = za.max(zb);
        let low = za.min(zb);
        let open = (high - sill).max(0.);
        let pool = (low - sill).max(0.);
        // Interpolate upwind at a spillway, returning to the centred
        // column over continuous water. Depend on the drop, not on sign.
        let h = 0.5 * (open + pool + open.min((sill - low).max(0.)));
        if h <= 0.0001 { return 0.; }
        // The submerged part supplies pressure. A free overfall also
        // accelerates down the exposed step. Omitting this head traps an
        // unphysical layer on the draining face of a beach.
        let gradient = za.max(sill - 0.35) - zb.max(sill - 0.35);
        // A small amount of numerical diffusion, scaled by the speed
        // of a 4.8 cm swash layer, damps isolated grid-scale pulses.
        let transport = q + (0.5 * neighbours - q) * (self.dt * (self.g * 0.048).sqrt()).min(0.2);
        // Semi-implicit quadratic bed friction and viscous bottom shear.
        let resistance = self.drag + (self.friction * q.abs() + 3. * self.viscosity) / (h * h).max(0.0001);
        let next = (transport + self.g * self.dt * h * gradient) / (1. + self.dt * resistance);
        // A thin runup can be strongly supercritical. Retain the kinetic
        // head of a bore from the shelf even where the local depth falls
        // to millimetres. Limit face Courant numbers in both directions.
        let head = h + gradient.abs().min(0.35);
        let cap = h * ((self.g * head).sqrt() * 1.7).max((self.g * 8.).sqrt()).min(0.45 / self.dt);
        next.clamp(-cap, cap)
    }
}

impl Grid {
    pub(super) fn solve(&mut self, sea: &State, current: Vec2, waves: &Waves, dt: f32) {
        // Deep cells are a sponge connected to the spectral sea. The CFL limit
        // includes headroom above the six-metre shelf for breaking crests.
        let g = sea.gravity.clamp(0.04, 500.);
        let max_dt = (0.46 / (g * 12.).sqrt()).min(0.04);
        let steps = ((dt / max_dt).ceil() as usize).clamp(1, 5);
        let step = Step {
            dt: (dt / steps as f32).min(max_dt), g,
            viscosity: sea.liquid.kinematic_viscosity().clamp(0., 2.),
            friction: 0.012,
            drag: 0.018 + 3. * sea.liquid.ice.powi(2),
            foam_seconds: sea.foam_seconds(),
        };
        let mobile = 1. - smooth(0.6, 0.995, sea.liquid.ice);
        let rebuild = self.reconnect;
        if rebuild { self.connect(waves, step.g); }
        self.projection.update(&self.cells, current * mobile, step.g, rebuild);
        for _ in 0..steps {
            self.age = (self.age + step.dt).min(20.);
            self.force(waves, step);
            self.momentum(step);
            self.transport(step, mobile);
            self.advect(step);
        }
    }

    fn connect(&mut self, waves: &Waves, gravity: f32) {
        // Only a path below the tidal datum connects a basin to the spectral
        // reservoir. Inside a closed pool the finite-volume step has sole
        // control, even if the pool is deep enough to qualify as offshore.
        self.reconnect = false;
        for c in &mut self.cells { c.connected = false; }
        let mut visit = |i: usize, frontier: &mut Vec<usize>| {
            let c = &mut self.cells[i];
            if c.bed < -0.025 && !c.connected {
                c.connected = true;
                // Warm start with the actual local phase. Avoid a flat sea
                // until the first train reaches the beach from the sponge.
                if self.age == 0. {
                    let (eta, q) = waves.target(i % SIDE, i / SIDE, -c.bed, gravity);
                    c.h = (c.h + eta).max(0.);
                    c.q = q;
                }
                frontier.push(i);
            }
        };
        let frontier = &mut self.frontier;
        for i in 0..SIDE {
            visit(i, frontier);
            visit(super::COUNT - SIDE + i, frontier);
            visit(i * SIDE, frontier);
            visit(i * SIDE + SIDE - 1, frontier);
        }
        while let Some(i) = frontier.pop() {
            if i % SIDE > 0 { visit(i - 1, frontier); }
            if i % SIDE + 1 < SIDE { visit(i + 1, frontier); }
            if i >= SIDE { visit(i - SIDE, frontier); }
            if i + SIDE < super::COUNT { visit(i + SIDE, frontier); }
        }
    }

    fn force(&mut self, waves: &Waves, step: Step) {
        // The derivative of smoothstep over two seconds integrates to one.
        // Spin up the background flow without damping the incoming waves.
        let part = (self.age / 2.).min(1.);
        let spin = 3. * part * (1. - part);
        let target = self.projection.target.as_slice();
        // No internal wavemaker on the shore. Feed only submerged perimeter
        // cells and the deep offshore shelf. Returning bores decay into the
        // relaxation band rather than bouncing off a closed computational wall.
        for (y, row) in self.cells.chunks_exact_mut(SIDE).enumerate() {
            let ey = y.min(SIDE - 1 - y);
            for (x, c) in row.iter_mut().enumerate() {
                let d = -c.bed;
                if !c.connected || d <= 0.08 { continue; }
                let edge = ey.min(x.min(SIDE - 1 - x)) as f32;
                let sponge = 1. - smooth(0., 10., edge);
                let offshore = smooth(2.4, 5.9, d);
                let strength = (sponge * 12.).max(offshore * 6.);
                let mean = target[x + y * SIDE];
                if strength <= 0. {
                    // Compensate bed losses in the projected current. No
                    // surface height nudging in the swash or breaking zone.
                    let source = step.drag + (step.friction * mean.length() + 3. * step.viscosity) / (d * d).max(0.01);
                    c.q += mean * (step.dt * (source.min(0.8) + spin));
                    continue;
                }
                let f = (step.dt * strength).min(1.);
                let (eta, q) = waves.target(x, y, d, step.g);
                let depth = d + eta;
                c.h += (depth - c.h) * f;
                c.q = c.q.lerp(q + mean, f);
            }
        }
    }

    fn momentum(&mut self, step: Step) {
        let c = &self.cells;
        for y in 0..SIDE {
            for x in 0..SIDE {
                let i = y * SIDE + x;
                let a = c[i];
                let ex = if x + 1 == SIDE { 0. } else {
                    let left = if x == 0 { 0. } else { c[i - 1].q.x };
                    step.face(a, c[i + 1], a.q.x, left + c[i + 1].q.x)
                };
                let ny = if y + 1 == SIDE { 0. } else {
                    let down = if y == 0 { 0. } else { c[i - SIDE].q.y };
                    step.face(a, c[i + SIDE], a.q.y, down + c[i + SIDE].q.y)
                };
                self.flux[i] = Vec2::new(ex, ny);
                let west = if x == 0 { 0. } else { self.flux[i - 1].x };
                let south = if y == 0 { 0. } else { self.flux[i - SIDE].y };
                let outgoing = ex.max(0.) + ny.max(0.) - west.min(0.) - south.min(0.);
                // A donor may send out at most its available depth. Scale all its
                // outgoing faces alike; the receiving cell uses the identical flux.
                let demand = step.dt * outgoing;
                self.drain[i] = if demand > a.h { a.h / demand } else { 1. };
            }
        }
    }

    fn transport(&mut self, step: Step, mobile: f32) {
        let dt = step.dt;
        let wet_decay = (-dt / 24.).exp();
        let average = 1. - (-dt / 4.).exp();
        let foam_decay = (-dt / step.foam_seconds).exp();
        let fade = mobile * smooth(0., 1.1, self.age);
        let old_foam = &self.surface;
        for y in 0..SIDE {
            for x in 0..SIDE {
                let i = y * SIDE + x;
                let f = self.flux[i];
                let east = if f.x < 0. { f.x * self.drain[i + 1] } else { f.x * self.drain[i] };
                let north = if f.y < 0. { f.y * self.drain[i + SIDE] } else { f.y * self.drain[i] };
                let west = if x == 0 { 0. } else { self.cells[i - 1].q.x };
                let south = if y == 0 { 0. } else { self.cells[i - SIDE].q.y };
                // Reuse the pressure scratch for upwind velocities before
                // the mass update changes the face depths. Only the east
                // and north neighbours are needed and are still untouched.
                let h0 = self.cells[i].h;
                let u = if x + 1 == SIDE { 0. } else { 2. * east / (h0 + self.cells[i + 1].h).max(0.003) };
                let v = if y + 1 == SIDE { 0. } else { 2. * north / (h0 + self.cells[i + SIDE].h).max(0.003) };
                self.flux[i] = Vec2::new(u, v);
                let c = &mut self.cells[i];
                c.q = Vec2::new(east, north);
                let gain = (west - east) + (south - north);
                let h = (c.h + dt * gain).max(0.);
                c.h = h;
                c.wet = (c.wet * wet_decay).max(smooth(0.002, 0.04, h));
                if h < 0.0005 {
                    c.foam = 0.;
                    self.motion[i] = Vec4::ZERO;
                    self.drift[i] = super::Drift::default();
                    continue;
                }
                // Upwind transport of aerated water, using the limited water flux.
                let old = old_foam[i].y;
                let mut incoming = 0.;
                if west > 0. { incoming += west * (old_foam[i - 1].y - old); }
                if south > 0. { incoming += south * (old_foam[i - SIDE].y - old); }
                if east < 0. { incoming -= east * (old_foam[i + 1].y - old); }
                if north < 0. { incoming -= north * (old_foam[i + SIDE].y - old); }
                let depth = h.max(0.025);
                let velocity = Vec2::new(west + east, south + north) * (0.5 / depth);
                let compression = gain / depth;
                let froude2 = velocity.length_squared() / (step.g * depth);
                let bore = smooth(0.09, 1.45, compression) * smooth(0.025, 0.68, froude2);
                let swash = smooth(0.35, 1.5, froude2) * (1. - smooth(0.08, 0.62, h));
                let bubbles = (old + incoming * dt / h).clamp(0., 1.) * foam_decay;
                let generation = (dt * (5. * bore + 3. * swash) * mobile).min(1.);
                c.foam = bubbles + (1. - bubbles) * generation;
                // Avoid huge reported speeds when a front enters a nearly dry
                // cell in a fraction of a timestep. Keep the flux conservative.
                let limit = 2. * (step.g * (depth + 0.15)).sqrt();
                let flow = velocity.clamp_length_max(limit);
                self.motion[i] = flow.extend(gain.clamp(-limit, limit)).extend(bore.max(swash) * mobile);
                // Exponentially weighted covariance removes the mean current
                // and setup. A still, deep pool therefore has no return shear.
                let m = &mut self.drift[i];
                let sample = flow.extend(h);
                if m.mean.z == 0. { m.mean = sample; }
                let delta = sample - m.mean;
                m.mean += average * delta;
                let signal = Vec2::new(delta.x, delta.y) * (h - m.mean.z);
                m.flux += average * (signal - m.flux);
            }
        }
        for (y, row) in self.surface.chunks_exact_mut(SIDE).enumerate() {
            let ey = y.min(SIDE - 1 - y);
            for (x, out) in row.iter_mut().enumerate() {
                let c = self.cells[y * SIDE + x];
                let edge = ey.min(x.min(SIDE - 1 - x)) as f32;
                let cover = fade * smooth(2., 13., edge) * (1. - smooth(2.5, 5., c.bed.abs()));
                // A submillimetre film belongs to the damp ground response.
                // Keep its depth in the conservative update.
                let eta = if c.h > 0.001 { c.h + c.bed } else { (c.bed - 0.005).min(c.wet * c.bed.max(0.)) };
                *out = Vec4::new(eta, c.foam, c.wet * cover, cover);
            }
        }
    }

    // Conservative momentum advection on the dual cells centred on
    // east and north faces. Each pair shares one mass flux and one
    // upwind velocity. Two uniform crossing flows remain uniform.
    fn advect(&mut self, step: Step) {
        let upwind = |mass: Vec2, left: Vec2, right: Vec2| {
            mass.max(Vec2::ZERO) * left + mass.min(Vec2::ZERO) * right
        };
        let mut west = Vec2::ZERO;
        let mut south = [Vec2::ZERO; SIDE];
        let c = &mut self.cells;
        let v = &self.flux;
        let half_dt = 0.5 * step.dt;
        for y in 0..SIDE {
            for (x, incoming) in south.iter_mut().enumerate() {
                let i = x + y * SIDE;
                let a = c[i].q;
                let r = if x + 1 < SIDE { i + 1 } else { i };
                let n = if y + 1 < SIDE { i + SIDE } else { i };
                let right = c[r].q;
                let adjacent = c[n].q;
                let east = if r == i { Vec2::ZERO } else {
                    upwind(Vec2::splat(a.x) + Vec2::new(right.x, adjacent.x), v[i], v[r])
                };
                let north = if n == i { Vec2::ZERO } else {
                    upwind(Vec2::splat(a.y) + Vec2::new(right.y, adjacent.y), v[i], v[n])
                };
                let mut q = a + half_dt * ((west - east) + (*incoming - north));
                if r == i { q.x = 0.; }
                if n == i { q.y = 0.; }
                c[i].q = q;
                west = east;
                *incoming = north;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocean::Basis;
    use bevy::math::DVec3;

    fn column() -> Grid {
        Grid::new(Basis::new(DVec3::Z * 6.371e6), 0., 0, &|_| Some(0.))
    }

    fn ideal(g: f32, dt: f32) -> Step {
        Step { g, dt, drag: 0., friction: 0., viscosity: 0., foam_seconds: 2.9 }
    }

    // Ritter's frictionless dam release, SWASHES section 4.1. Follow
    // the fan for 14 incident travel cells before it reaches a boundary.
    // Separate height and discharge checks catch a missing momentum term
    // even when a position-only comparison sees water on the dry side.
    #[test]
    fn dry_reservoir_release_transports_momentum_at_different_gravities() {
        for (g, height, steps) in [(9.81_f32, 1.0, 360), (1.4, 1.0, 744), (28., 1.0, 240), (9.81, 3., 360)] {
            let mut grid = column();
            let c = (g * height).sqrt();
            let step = ideal(g, 14. / (c * steps as f32));
            let mid = SIDE / 2;
            for (i, cell) in grid.cells.iter_mut().enumerate() {
                if i % SIDE < mid { cell.h = height; }
            }
            for _ in 0..steps {
                grid.momentum(step);
                grid.transport(step, 1.);
                grid.advect(step);
            }
            let mut error = Vec2::ZERO;
            let mut front = 0.;
            let mut mass = 0.;
            let mut west = 0.;
            for x in 0..SIDE {
                let cell = grid.cells[SIDE * mid + x];
                let distance = x as f32 - mid as f32 + 0.5;
                let xi = distance / 14.;
                let h = ((2. - xi) / 3.).clamp(0., 1.).powi(2);
                let speed = (2. / 3.) * (1. + xi).max(0.);
                let discharge = (west + cell.q.x) * 0.5 / (height * c);
                error += Vec2::new(cell.h / height - h, discharge - h * speed).abs() / 14.;
                mass += cell.h;
                if cell.h > 0.01 * height { front = distance; }
                assert!(cell.h >= 0. && cell.q.y.abs() < 1e-6);
                west = cell.q.x;
            }
            assert!((mass / height - mid as f32).abs() < 0.001);
            assert!(error.max_element() < 0.06 && (18.0..26.).contains(&front),
                "g {g}, h {height}, normalized L1 {error:?}, 1% front {front} m");
        }
    }

    #[test]
    fn cross_flow_carries_a_ribbon_of_transverse_momentum() {
        let mut grid = column();
        let step = ideal(9.81, 0.02);
        let mid = SIDE / 2;
        for (i, cell) in grid.cells.iter_mut().enumerate() {
            let x = i % SIDE;
            let y = i / SIDE;
            cell.h = 2.;
            cell.q.x = if x.abs_diff(mid) < 18 && (mid - 3..mid + 3).contains(&y) { 2. } else { 0. };
            cell.q.y = if y.abs_diff(mid) < 18 && (mid - 5..mid + 5).contains(&x) { 1. } else { 0. };
        }
        // Isolate the conservation of the advection substep on the
        // interior. The momentum ribbon has no contact with the walls.
        for (cell, q) in grid.cells.iter().zip(&mut grid.flux) { *q = 0.5 * cell.q; }
        let sum = |b: &Grid| b.cells.iter().fold(Vec2::ZERO, |s, c| s + c.q);
        let before = sum(&grid);
        grid.advect(step);
        assert!((sum(&grid) - before).abs().max_element() < 0.02);
        assert_eq!(grid.cells[mid * SIDE + mid].q, Vec2::new(2., 1.));
        assert!(grid.cells[mid * SIDE + mid + 5].q.y > 0.);
        assert!(grid.cells[(mid + 3) * SIDE + mid].q.x > 0.);
    }
}
