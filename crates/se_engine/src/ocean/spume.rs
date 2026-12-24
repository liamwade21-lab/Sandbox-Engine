//! Wind strips droplets off a breaking wave. Track larger drops ballistically
//! in spray.rs. The small fraction that travels in the air forms a thin
//! scattering layer with a finite settling time (ocean_history.wesl).
use super::{smooth, Liquid};

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Spume {
    /// Peak optical depth added per second over a fully breaking crest.
    pub source: f32,
    /// Downward terminal speed of the optically important fraction.
    pub settling: f32,
}

// Drag balance for a small spherical drop. Start from the Stokes result,
// iterating the finite Reynolds correction. Treat the gas viscosity as a
// temperature scaled approximation. We do not have its detailed composition.
fn fall_speed(l: Liquid, g: f32, d: f32) -> f32 {
    let mu = 1.8e-5 * (l.temperature_k.max(25.) / 288.).powf(0.72);
    let stokes = (l.density_kg_m3 - l.air_kg_m3).max(0.) * g * d * d / (18. * mu);
    let mut v = stokes;
    for _ in 0..6 {
        let re = l.air_kg_m3 * d * v / mu;
        v = stokes / (1. + 0.15 * re.powf(0.687)).max(0.44 * re / 24.);
    }
    v.clamp(0.008, 16.)
}

pub(super) fn resolve(l: Liquid, gravity: f32, wind: f32, hs: f32) -> Spume {
    if wind < 0.1 || l.air_kg_m3 < 1e-5 || l.ice > 0.995 || hs < 0.04 {
        return Spume::default();
    }
    let rho = l.density_kg_m3.max(1.);
    let g = gravity.max(0.01);
    let sigma = l.tension_n_m.max(1e-5);
    let scale = (sigma / (g * rho)).sqrt();
    // Aerodynamic vs capillary stress on a crest, reduced by viscous
    // dissipation. On Earth the transition to vigorous tearing is near
    // 20 m/s. The extrapolation to other liquids is a similarity model.
    let oh = l.viscosity_pa_s / (rho * sigma * scale).sqrt();
    let we = l.air_kg_m3 * (0.68 * wind).powi(2) * scale / sigma / (1. + 5. * oh);
    let tearing = smooth(1.9, 11., we);
    let breakup = smooth(5., 29., we);
    let film = (1. - l.ice).powi(2) * (1. - 0.75 * l.vapor) / (1. + 5. * oh);
    let source = tearing * (0.014 + 0.108 * breakup) * film * smooth(0.06, 1.5, hs);
    // The fine mode has disproportionately large scattering area per
    // unit mass. Larger fragments remain in the launch pool.
    let diameter = (scale * (0.048 - 0.024 * breakup)).clamp(22e-6, 250e-6);
    Spume { source, settling: fall_speed(l, g, diameter) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spindrift_responds_to_stress_and_the_free_liquid_fraction() {
        let l = Liquid::default();
        let rate = |l, g, u| resolve(l, g, u, 6.).source;
        let gale = rate(l, 9.81, 20.);
        let extreme = rate(l, 9.81, 38.);
        assert_eq!(rate(l, 9.81, 5.), 0.);
        assert!(gale > 0.008 && extreme > 4. * gale);
        assert!(rate(l, 2., 20.) > gale);
        assert!(rate(Liquid { tension_n_m: 0.024, ..l }, 9.81, 17.) > rate(l, 9.81, 17.));
        for m in [
            Liquid { viscosity_pa_s: 2., ..l },
            Liquid { air_kg_m3: 0., ..l },
            Liquid { ice: 0.90, ..l },
        ] {
            assert!(rate(m, 9.81, 38.) < 0.05 * extreme);
        }
        assert_eq!(resolve(l, 9.81, 28., 0.01).source, 0.);
    }

    #[test]
    fn small_drops_settle_slowly_until_gravity_wins() {
        let l = Liquid::default();
        let v = fall_speed(l, 9.81, 100e-6);
        assert!((0.20..0.29).contains(&v));
        assert!(fall_speed(l, 1.5, 100e-6) < v * 0.26);
        assert!(fall_speed(l, 9.81, 200e-6) > v * 2.);
        for g in [0.01, 1., 9.81, 120.] {
            let p = resolve(l, g, 80., 45.);
            assert!(p.source.is_finite() && (0.008..=16.).contains(&p.settling));
        }
    }
}
