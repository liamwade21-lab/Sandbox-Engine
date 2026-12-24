//! Effective viscosity of mobile suspensions. See docs/ocean-liquid.md for the
//! applicability of the particle and frazil parameterizations.

use super::{Liquid, smooth};

/// Mass per kg of carrier. Densities and moduli below use SI units.
#[derive(Default)]
pub(super) struct Minerals {
    pub quartz: f32,
    pub calcite: f32,
}

/// Krieger and Dougherty for grains with intrinsic viscosity 2.5 and a random
/// close packing fraction of 0.64. Excess grains settle out of the mobile phase.
fn grains(phi: f32) -> f32 {
    (1.0 - phi / 0.64).powf(-1.6)
}

impl Minerals {
    /// Blend particle volume, mass and isentropic compressibility with the carrier.
    /// Return the scattering from that same loading at 550 nm in inverse metres.
    pub fn suspend(&self, fluid: &mut Liquid) -> f32 {
        const QUARTZ: f32 = 2650.0;
        const CALCITE: f32 = 2710.0;
        const SCATTER_PER_KG: f32 = 500.0;
        let background = 0.62 * fluid.turbidity.powf(1.35);
        let rho = fluid.density_kg_m3;
        let (phi, calcite) = if self.quartz + self.calcite > 0.0 {
            let q = self.quartz / QUARTZ;
            let c = self.calcite / CALCITE;
            let v = c + q;
            if v <= 0.0 { return background; }
            ((v / (v + rho.recip())).min(0.60), c / v)
        } else {
            // Estimate dilute silicate loading from the generated optical turbidity.
            // The coastal calibration is for water. No inferred grains in pure methane.
            (fluid.water * background / (SCATTER_PER_KG * QUARTZ), 0.0)
        };
        if phi <= 0.0 { return background; }
        let solid_density = QUARTZ + (CALCITE - QUARTZ) * calcite;
        let solid_compliance = (1.0 - calcite) / 36.6e9 + calcite / 76.8e9;
        let compliance = (1.0 - phi) / (rho * fluid.sound_m_s.powi(2)) + phi * solid_compliance;
        fluid.density_kg_m3 += phi * (solid_density - rho);
        fluid.sound_m_s = (fluid.density_kg_m3 * compliance).sqrt().recip();
        fluid.viscosity_pa_s *= grains(phi);

        // Dilute specific scattering fails for packed grains. Cap the optical
        // mean free path at the centimetre scale while retaining the true inertia.
        let scattering = (phi * solid_density * SCATTER_PER_KG).min(80.0);
        if scattering > background {
            fluid.turbidity = (scattering / 0.62).min(1.0).powf(1.0 / 1.35);
        }
        background.max(scattering)
    }
}

/// Relative viscosity of a thin suspension of ice crystals. Normalized packing
/// follows the partial cover of a patch. The aqueous term is eq. 20 in Herman
/// et al. (2020), with the zero-concentration offset removed for continuity.
/// Without water, use only the weaker granular estimate for unknown crystal shapes.
fn slush(ice: f32, water: f32) -> f32 {
    if ice == 0.0 { return 1.0; }
    let c = ice * water;
    let frazil = 1.0 + c * (2.5 + 10.05 * c) + 0.00273 * (16.6 * c).exp_m1();
    frazil * grains(0.28 * (ice - c))
}

impl Liquid {
    pub(super) fn set_cover(&mut self, cover: f32) {
        if self.ice != cover {
            // Remove the reference layer when a cold planet locally thaws.
            self.viscosity_pa_s *= slush(cover, self.water) / slush(self.ice, self.water);
            self.ice = cover;
        }
    }

    /// Sample from the temperature-adjusted surface. A smoothed 10 cm grease layer
    /// damps short waves and impedes impacts without thickening the deep ocean.
    pub fn at_depth(mut self, depth_m: f32) -> Self {
        if self.ice > 0.0 && depth_m > 0.0 {
            self.set_cover(self.ice * (1.0 - smooth((depth_m - 0.02) / 0.16)));
        }
        self
    }
}
