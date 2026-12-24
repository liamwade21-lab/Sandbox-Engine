//! Approximate the bound second harmonic of a *group*, including the
//! sum frequencies of wave pairs. A self harmonic per independent mode
//! tends to zero as the spectrum is sampled more densely. The narrowband
//! expression of Tayfun instead squares the complex sum of amplitudes.
//! We taper it in log wavenumber and direction for a broad crossing sea.
//! See docs/ocean-rendering.md for the approximation and limits.
use super::{Vec2, Vec4, Vec4Swizzles, GROUPS, LONG, N};

/// Factor the interaction weight as w_i w_j. This gives O(n) evaluation
/// on the GPU, at a contact point and at the shallow solver's boundary.
/// For one direction and one frequency w_i = sqrt(k). Residual self
/// harmonics outside the group supply the rest of the 0.5 k a² term.
pub(super) fn weights(train: &[Vec4; N]) -> [Vec4; GROUPS] {
    let mut moment = Vec4::ZERO;
    for m in &train[..LONG] {
        let k = m.xy().length().max(1e-6);
        moment += Vec4::new(m.x / k, m.y / k, k.ln(), 1.) * (m.w * m.w);
    }
    let mut coeff = [Vec4::ZERO; GROUPS];
    if moment.w < 1e-10 { return coeff; }
    let mean = moment / moment.w;
    // Avoid extrapolating a weakly nonlinear model into overturning.
    let steepness = (0.5 * moment.w).sqrt() * mean.z.exp();
    let gain = (0.14 / steepness.max(0.14)).sqrt();
    for (i, m) in train[..LONG].iter().enumerate() {
        let k = m.xy().length().max(1e-6);
        let delta = (k.ln() - mean.z) / 0.86;
        // A small directional resultant means a crossing or diffuse
        // spectrum. Avoid normalising it into an arbitrary direction.
        let alignment = mean.xy().dot(m.xy() / k).clamp(-1., 1.);
        let taper = (0.55 + 0.45 * alignment) * (-0.5 * delta * delta).exp();
        coeff[i / 4][i % 4] = gain * k.sqrt() * taper;
    }
    coeff
}

/// Store in-phase and quadrature amplitudes plus their spatial and
/// temporal derivatives. We can reuse the sin/cos pair of the linear
/// field. For a submerged query, the product of two decays supplies
/// exp(-(k_i + k_j) * depth) independently from the free surface.
#[derive(Default)]
pub(super) struct Group {
    value: Vec2,
    real_slope: Vec2,
    imag_slope: Vec2,
    orbital: Vec2,
    rate: Vec2,
}

impl Group {
    #[inline]
    pub(super) fn add(&mut self, k: Vec2, component: Vec2, omega: f32, decay: f32) {
        self.value += component;
        self.real_slope -= k * component.y;
        self.imag_slope += k * component.x;
        self.orbital += component * decay;
        self.rate += Vec2::new(component.y, -component.x) * (omega * decay);
    }

    pub(super) fn apply(self, field: &mut super::Field, visible: f32) {
        let a = self.value;
        field.height += 0.5 * (a.x * a.x - a.y * a.y) * visible;
        field.slope += (self.real_slope * a.x - self.imag_slope * a.y) * visible;
        field.rise += (self.orbital.x * self.rate.x - self.orbital.y * self.rate.y) * visible;
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{Basis, DVec3, Liquid, Spectrum};

    fn sea(seed: u64) -> Spectrum {
        let l = Liquid { seed, ..Liquid::default() };
        let frame = Basis::new(DVec3::Z * 6_378_000.);
        let mut waves = Spectrum::new(l, 9.81);
        waves.update(&frame, 152.7, l, 9.81, frame.east * 17., 0.52);
        waves
    }

    #[test]
    fn splitting_a_coherent_crest_preserves_the_stokes_limit() {
        // Two copies of the same wave at half amplitude also have a
        // cross term. Without it the nonlinear height would halve.
        for n in [1, 2, 8, 32, LONG] {
            let mut waves = sea(769);
            let k = waves.modes[0].k as f32;
            waves.train.fill(Vec4::ZERO);
            let amplitude = 0.045 / k;
            for i in 0..n {
                waves.modes[i] = waves.modes[0];
                waves.train[i] = Vec4::new(k, 0., 0., amplitude / n as f32);
            }
            waves.bound = weights(&waves.train);
            let f = waves.at(Vec2::ZERO, 0.);
            let expected = amplitude + 0.5 * k * amplitude * amplitude;
            assert!((f.height - expected).abs() < 1.5e-5 * expected, "{n} {}", f.height);
            assert_eq!(f.rise, 0.);
        }
    }

    #[test]
    fn group_slope_and_surface_speed_are_derivatives_of_the_displacement() {
        let mut waves = sea(2);
        let p = Vec2::new(5.2, 0.2);
        let f = waves.at(p, 0.);
        let dx = 0.003;
        for axis in [Vec2::X, Vec2::Y] {
            let a = waves.at(p + axis * dx, 0.).height;
            let b = waves.at(p - axis * dx, 0.).height;
            assert!(((a - b) / (2. * dx) - f.slope.dot(axis)).abs() < 0.002);
        }
        let dt = 0.0025;
        let start = waves.train;
        let mut at_time = |seconds: f32| {
            for (i, m) in waves.train.iter_mut().enumerate() {
                m.z = start[i].z - seconds * waves.modes[i].omega as f32;
            }
            waves.at(p, 0.).height
        };
        let speed = (at_time(dt) - at_time(-dt)) / (2. * dt);
        assert!((speed - f.rise).abs() < 0.0025, "{speed} and {}", f.rise);
    }

    #[test]
    fn a_narrow_directional_train_has_taller_crests_without_a_mean_level_shift() {
        let mut sea = sea(83);
        sea.train.fill(Vec4::ZERO);
        // The same free-wave energy is distributed across nine
        // independent phases. Compare the ensemble with just the self
        // harmonics at the same instants and positions.
        let mut seed = 567;
        for i in 0..9 {
            let j = 56 + i;
            let k = sea.modes[j].k as f32;
            sea.train[j] = Vec4::new(k, 0., 0., 0.72);
        }
        let weights = weights(&sea.train);
        let mut sums = [[0.; 3]; 2];
        let count = 24_000;
        for _ in 0..count / 2 {
            for m in &mut sea.train[56..65] {
                m.z = (super::super::random(&mut seed) * std::f64::consts::TAU) as f32;
            }
            for _ in 0..2 {
                for (i, s) in sums.iter_mut().enumerate() {
                    sea.bound = if i == 0 { [Vec4::ZERO; GROUPS] } else { weights };
                    let z = sea.at(Vec2::ZERO, 0.).height as f64;
                    s[0] += z;
                    s[1] += z * z;
                    s[2] += z * z * z;
                }
                for m in &mut sea.train[56..65] { m.z += std::f32::consts::PI; }
            }
        }
        let [single, group] = sums.map(|s| {
            let [mean, power, cube] = s.map(|x| x / count as f64);
            let variance = power - mean * mean;
            let skew = (cube - 3. * mean * power + 2. * mean.powi(3)) / variance.powf(1.5);
            (mean, variance, skew)
        });
        eprintln!("Self harmonics {single:?}, interacting train {group:?}");
        assert!(group.0.abs() < 0.02 && (group.1 / single.1 - 1.).abs() < 0.05);
        assert!(group.2 > 0.10 && group.2 > single.2 * 3.);
    }
}
