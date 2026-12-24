//! Long-wave incident height and transport direction from the actual offshore
//! modes. The phase is in the active tangent frame, the sponge in grid space.

use super::{Field, MID, NODES, OFFSHORE, STRIDE, Vec2, Vec4, Vec4Swizzles, smooth, spectrum};

const GAINS: usize = 64;

pub(super) struct Waves {
    lattice: [Vec4; NODES * NODES],
    gains: [f32; GAINS],
}

impl Waves {
    pub(super) fn new(waves: &spectrum::Spectrum, offset: Vec2, rot: Vec2) -> Self {
        let mut lattice = [Vec4::ZERO; NODES * NODES];
        // Separate x and y phase factors. ~2*NODES trig evaluations per mode,
        // without ever evaluating the whole spectrum per metre of beach.
        // Each complex amplitude also carries its propagation direction.
        // The product below gives the group contribution to transport.
        let mut a = [Vec4::ZERO; NODES * NODES];
        let mut b = a;
        for (i, mode) in waves.train[..spectrum::GEOMETRY].iter().enumerate() {
            let k = mode.xy();
            let mag = k.length();
            let amplitude = mode.w * (1. - smooth(0.31, 0.69, mag));
            if amplitude <= 1e-6 || mag <= 1e-6 { continue; }
            let grid_k = Vec2::new(rot.x * k.x - rot.y * k.y, rot.y * k.x + rot.x * k.y);
            let dir = grid_k / mag;
            let phase = mode.z - grid_k.dot(offset + Vec2::splat(MID));
            let step = grid_k * STRIDE as f32;
            let weight = if i < spectrum::LONG { waves.bound[i / 4][i % 4] } else { 0. };
            let harmonic = if i < spectrum::LONG { 0.5 * amplitude * (mag - weight * weight) }
                else { (mode.w * mag * 0.65).min(0.09) };
            let xs: [(f32, f32); NODES] = std::array::from_fn(|x| (step.x * x as f32).sin_cos());
            let coeff = Vec4::new(1., dir.x, dir.y, 0.) * amplitude;
            for (y, row) in lattice.chunks_exact_mut(NODES).enumerate() {
                let (sy, cy) = (phase + step.y * y as f32).sin_cos();
                for (x, (out, &(sx, cx))) in row.iter_mut().zip(&xs).enumerate() {
                    let c = cx * cy - sx * sy;
                    if weight > 0. {
                        let j = y * NODES + x;
                        a[j] += coeff * (c * weight);
                        b[j] += coeff * ((sx * cy + cx * sy) * weight);
                    }
                    *out += coeff * (c + harmonic * (2. * c * c - 1.));
                }
            }
        }
        for (j, target) in lattice.iter_mut().enumerate() {
            *target += (a[j] * a[j].x - b[j] * b[j].x) * 0.5;
        }
        let gains = std::array::from_fn(|i| {
            let mut f = Field { height: 1., ..Field::default() };
            let depth = i as f32 * OFFSHORE / (GAINS - 1) as f32;
            spectrum::shoal(depth, waves.hs, waves.peak, &mut f);
            f.height
        });
        Self { lattice, gains }
    }

    /// Return target surface height and transport vector for the relaxation zone.
    pub(super) fn target(&self, x: usize, y: usize, depth: f32, gravity: f32) -> (f32, Vec2) {
        let p = (depth * ((GAINS - 1) as f32 / OFFSHORE)).clamp(0., (GAINS - 1) as f32);
        let i = (p as usize).min(GAINS - 2);
        let gain = self.gains[i] + (self.gains[i + 1] - self.gains[i]) * (p - i as f32);
        let j = (y / STRIDE) * NODES + x / STRIDE;
        let a = &self.lattice;
        let fx = (x % STRIDE) as f32 / STRIDE as f32;
        let fy = (y % STRIDE) as f32 / STRIDE as f32;
        let z = a[j].lerp(a[j + 1], fx).lerp(a[j + NODES].lerp(a[j + NODES + 1], fx), fy);
        let h = (gain * z.x).clamp(-0.72 * depth, 0.72 * depth);
        // Linear long-wave characteristic q = eta sqrt(g h). Limit extreme
        // multi-directional cancellation without losing the incident direction.
        let q = (Vec2::new(z.y, z.z) * gain).clamp_length_max(0.72 * depth) * (gravity * depth).sqrt();
        (h, q)
    }
}
