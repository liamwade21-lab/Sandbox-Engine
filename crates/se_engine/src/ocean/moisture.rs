//! A freshly visited beach can still be damp from the last high tide.
//! Estimate the residual moisture of exposed pores from the same ephemeris
//! as the live chart. Short lived pools and glossy wash belong to coast.rs.
use super::*;
use std::collections::VecDeque;

const STEP_S: f64 = 300.;
const COUNT: usize = 144;

#[derive(Default)]
pub(super) struct Exposure {
    last: i64,
    history: VecDeque<tides::Tide>,
    pub uniform: [Vec4; 3],
}

// Effective grain diameter is a proxy for sorting. A turbid, sheltered
// beach retains finer sediment. Use a fully wetting capillary with an
// effective throat radius, then allow for poorer wetting of coarse grains.
// Drainage is faster for coarse grains and larger rho*g/mu. Exposure to
// wind and heat shortens the lifetime of a surface stain.
fn properties(l: Liquid, g: f32, wind: f32, daylight: f32) -> (f32, f32, f32) {
    let grain = (1.17 - 0.81 * l.turbidity).clamp(0.35, 1.25);
    let weight = (l.density_kg_m3 * g).max(0.1);
    let capillary = (2. * l.tension_n_m / (weight * 0.00010 * grain)).clamp(0.015, 0.9);
    let drain = (weight / 10000. * 0.001 / l.viscosity_pa_s.max(0.00001) * grain * grain).sqrt();
    let vapour = ((l.temperature_k - l.freeze_k) / (l.boil_k - l.freeze_k).max(1.)).clamp(0., 1.);
    let drying = (0.24 + 0.75 * vapour + 0.35 * daylight + 0.03 * wind + 4. * l.vapor).max(0.1);
    let half = (9000. / (0.62 * drain + 0.38 * drying)).clamp(1200., 14400.);
    let contrast = (0.22 + 0.09 * l.turbidity) * (1. - l.ice) * (1. - l.vapor);
    (capillary, half, contrast)
}

// At each eighth of the remaining saturation find the highest water
// reached within the corresponding lookback time. The inverse of this
// monotone curve gives time since inundation at any bed height, even
// when more than one crest of the tide passed during the interval.
fn envelope(now: f32, first_s: f32, half: f32, past: impl Iterator<Item = f32>) -> [f32; 8] {
    let mut out = [0.; 8];
    let mut levels = past.chain(std::iter::repeat(now));
    let mut left = (0., now);
    let mut right = (first_s, levels.next().unwrap());
    let mut high = now;
    for (i, value) in out.iter_mut().enumerate() {
        let t = if i == 7 { 4.5 * half } else { -half * (1. - (i + 1) as f32 / 8.).log2() };
        let t = t.min((COUNT - 1) as f32 * STEP_S as f32);
        while right.0 < t {
            high = high.max(right.1);
            left = right;
            right = (left.0 + STEP_S as f32, levels.next().unwrap());
        }
        let blend = ((t - left.0) / (right.0 - left.0).max(0.001)).clamp(0., 1.);
        high = high.max(left.1 + (right.1 - left.1) * blend);
        *value = high - now;
    }
    out
}

impl State {
    pub(super) fn update_exposure<'a>(&mut self, b: &SystemBody, cat: &se_core::catalog::Catalog,
        bodies: impl Iterator<Item = &'a SystemBody>, day: f32, active: bool) {
        self.exposure.uniform = [Vec4::ZERO; 3];
        // Arbitrary orbit edits do not have a reliable past ephemeris.
        if !active || b.runtime || self.tide.sources == 0 || self.liquid.ice >= 1. { return; }
        let step = (self.jd - se_core::time::J2000) * (86400. / STEP_S);
        let index = step.floor() as i64;
        if self.exposure.history.is_empty() || self.exposure.last != index {
            let delta = index.saturating_sub(self.exposure.last);
            let add = if self.exposure.history.is_empty() || delta < 0 {
                COUNT
            } else { (delta as usize).min(COUNT) };
            let dates = (0..add).rev().map(|i| se_core::time::J2000 + (index as f64 - i as f64) * (STEP_S / 86400.));
            let past = tides::project(b, self, cat, bodies, dates);
            let h = &mut self.exposure.history;
            h.drain(..add.min(h.len()));
            h.extend(past);
            self.exposure.last = index;
        }
        let up = self.basis.up;
        let (rise, half, contrast) = properties(self.liquid, self.gravity, self.wind.length() as f32, day);
        let high = envelope(self.datum_at(up) as f32, ((step - index as f64) * STEP_S) as f32, half,
            self.exposure.history.iter().rev().map(|t| t.level(up) as f32));
        self.exposure.uniform = [Vec4::new(rise, half, contrast, high[7]),
            Vec4::from_slice(&high[..4]), Vec4::from_slice(&high[4..])];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_flood_and_ebb_have_different_moisture_at_the_same_height() {
        // A linear fall of 0.5 m an hour leaves a 2 m bank exposed for
        // four hours. The opposite leg has not flooded the bank yet.
        for first in [0., 123., 299.] {
            let levels = (0..COUNT).map(|i| (i as f32 * 300. + first) / 7200.);
            let down = envelope(0., first, 7200., levels.clone());
            let up = envelope(0., first, 7200., levels.map(|h| -h));
            assert_eq!(up, [0.; 8]);
            assert!((down[3] - 1.).abs() < 0.00001);
            assert!((down[5] - 2.).abs() < 0.00001);
            assert!(down.windows(2).all(|w| w[0] <= w[1]));
        }
    }

    #[test]
    fn a_second_ebb_retains_the_previous_peak_without_exceeding_it() {
        let levels = (0..COUNT).map(|i| if i == 3 { -1. } else if i == 55 { 3.2 } else { -3. });
        let high = envelope(-3., 0., 9100., levels);
        assert!(high[0] >= 1.99 && (high[7] - 6.2).abs() < 1e-5);
        assert!(high.windows(2).all(|w| w[0] <= w[1]));
        assert!(high.iter().all(|x| *x <= 6.21));
    }

    #[test]
    fn drainage_and_capillary_height_respond_to_the_actual_fluid() {
        let sea = Liquid { temperature_k: 293., freeze_k: 271., boil_k: 373.,
            density_kg_m3: 1025., tension_n_m: 0.074, viscosity_pa_s: 0.0011,
            turbidity: 0.2, vapor: 0., ice: 0., ..default() };
        let (fringe, half, gain) = properties(sea, 9.81, 6., 0.7);
        assert!((0.11..0.19).contains(&fringe));
        assert!((7500.0..12000.).contains(&half));
        let weak = properties(sea, 2., 6., 0.7);
        assert!(weak.0 > fringe && weak.1 > half);
        let thick = properties(Liquid { viscosity_pa_s: 0.009, ..sea }, 9.81, 6., 0.7);
        assert!(thick.1 > half);
        let hot = properties(Liquid { vapor: 0.8, ..sea }, 9.81, 20., 1.);
        assert!(hot.1 < half && hot.2 < gain);
        assert_eq!(properties(Liquid { ice: 1., ..sea }, 9.81, 1., 1.).2, 0.);
    }
}
