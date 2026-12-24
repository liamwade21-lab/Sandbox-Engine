//! Phase and fall of the local cloud condensate. The catalog does not
//! provide a vertical humidity profile or a separate cloud solvent inventory.
//! Use the ocean's volatile mixture where a liquid reservoir is specified.

use super::Vec4;
use se_core::liquid::Liquid;

const WATER: Vec4 = Vec4::new(273.15, 328., 380., 1.);
const AIR: Vec4 = Vec4::new(1., 0.0065, 1., 0.);

fn ramp(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Values sent to both the cloud pass and the precipitation listener.
/// No ocean means the original atmospheric weather rules still apply.
pub(crate) fn parameters(liquid: Option<Liquid>, gravity: f32, mean: f32, molten: bool) -> (Vec4, Vec4) {
    let Some(l) = liquid else { return (WATER, AIR) };
    let rho = l.air_kg_m3;
    let excess = l.density_kg_m3 - rho;
    // Water vapour leaves dissolved salts behind. Preserve the fresh snow
    // transition above a saline ocean, retaining mixed-solvent liquidus data.
    let water = ramp(0.95, 0.999, l.water);
    let freeze = l.freeze_k + water * (273.15 - l.freeze_k);
    let boil = l.boil_k;
    if molten || !(mean > 0. && mean < boil && boil > freeze + 0.1 && freeze > 0.
        && rho > 0.01 && excess > 0. && l.pressure_pa > 8. && gravity > 0.)
    {
        return (Vec4::ZERO, AIR);
    }
    // Use the surface bubble point from the pressure-corrected mixture.
    // Virga occupies the warmest part of that range, as for terrestrial rain.
    let strength = ramp(0.01, 0.05, rho) * ramp(8., 180., l.pressure_pa);
    let phase = Vec4::new(freeze, boil - 0.45 * (boil - freeze), boil, strength);
    // A representative drop scales with the capillary length sqrt(sigma /
    // (g delta_rho)). Balance weight less buoyancy against quadratic drag.
    let relative_weight = (gravity / 9.81) * (excess / 997.);
    let diameter = (l.tension_n_m / (0.072 * relative_weight)).sqrt().clamp(0.4, 2.5);
    let fall = (relative_weight * diameter * 1.204 / rho).sqrt().clamp(0.1, 3.);
    let contrast = (mean / 282. * (0.35 + 0.65 * l.water) / (1. + 0.045 * rho)).clamp(0.04, 1.5);
    let lapse = (0.0065 * gravity / 9.81).clamp(0.0001, 0.025);
    // Hydrostatic scale height P/(rho g) with a representative molar
    // entropy of vaporization of 10.5 R in the Clausius-Clapeyron slope.
    let pressure_gradient = rho * gravity / (10.5 * l.pressure_pa);
    let air = Vec4::new(contrast, lapse, fall, pressure_gradient).lerp(AIR, water);
    (phase, air)
}

#[cfg(test)]
mod tests {
    use super::*;
    use se_core::{catalog::Catalog, climate, proc_surface::ProcSurface};

    fn ocean(composition: &str, kelvin: f64, pressure: f32) -> Liquid {
        let mut cat = Catalog::new();
        cat.load_sc(&format!("Planet \"Test\" {{ ParentBody \"Sun\" Mass 1 Radius 6371 Ocean {{ Composition {{ {composition} }} }} }}"), "test.sc");
        let b = &cat.bodies[0];
        let surface = ProcSurface::for_body("Test", None, 6.371e6, b.mass_kg, kelvin, true, true, false);
        Liquid::for_body(b, &surface, None, None, pressure).unwrap()
    }

    #[test]
    fn salt_stays_in_the_sea_and_dry_worlds_keep_their_weather() {
        assert_eq!(parameters(None, 3.7, 220., false), (WATER, AIR));
        let brine = ocean("H2O 96.5 NaCl 3.5", 282., 1.);
        let (phase, air) = parameters(Some(brine), 9.81, 282., false);
        assert!(brine.freeze_k < 272.);
        assert_eq!(phase.x, 273.15);
        assert!(phase.y > 320. && phase.z == brine.boil_k && phase.w == 1.);
        assert_eq!(air, AIR);
    }

    #[test]
    fn cryogenic_rain_crosses_a_shorter_temperature_interval_and_falls_slowly() {
        let lake = ocean("C2H6 76 C3H8 8 CH4 10 N2 4", 96., 1.47);
        let (phase, air) = parameters(Some(lake), 1.354, 96., false);
        assert!(phase.x < 94. && phase.y > 94. && phase.z < 135. && phase.w == 1.);
        assert!((0.1..0.4).contains(&air.z));
        assert!(air.x < 0.2 && air.y < 0.001 && air.w > 0.);
        let thin = Liquid { air_kg_m3: 0.8, ..lake };
        assert!(parameters(Some(thin), 1.354, 96., false).1.z > air.z);
        assert!(parameters(Some(lake), 9.81, 96., false).1.z > air.z);
    }

    #[test]
    fn pressure_controls_evaporation_and_ineligible_reservoirs_are_silent() {
        let low = ocean("CH4 100", 94., 0.9);
        let high = ocean("CH4 100", 94., 1.8);
        let a = parameters(Some(low), 2., 94., false).0;
        let b = parameters(Some(high), 2., 94., false).0;
        assert!(b.z > a.z && b.y > a.y && a.y > a.x);
        assert_eq!(parameters(Some(low), 2., low.boil_k, false).0.w, 0.);
        assert_eq!(parameters(Some(low), 2., 94., true).0.w, 0.);
        for bad in [
            Liquid { pressure_pa: 0., ..low }, Liquid { air_kg_m3: 0., ..low },
            Liquid { boil_k: low.freeze_k, ..low }, Liquid { freeze_k: f32::NAN, ..low },
        ] {
            assert_eq!(parameters(Some(bad), 2., 94., false).0.w, 0.);
        }
    }

    #[test]
    fn procedural_volatile_inventory_drives_the_phase() {
        let mut cat = Catalog::new();
        cat.load_sc("Planet \"Generated\" { ParentBody \"Sun\" Mass 0.5 Radius 4000 }", climate::PROCEDURAL_SOURCE);
        let b = &cat.bodies[0];
        let surface = ProcSurface::for_body("Generated", None, 4e6, b.mass_kg, 213., true, true, false);
        let mut c = climate::Completion { has_ocean: true, ocean_depth_km: 12., t_surf: 213., ..Default::default() };
        c.volatiles.liquid[climate::H2O] = 67.4;
        c.volatiles.liquid[climate::NH3] = 32.6;
        let lake = Liquid::for_body(b, &surface, Some(&c), None, 3.).unwrap();
        let (phase, _) = parameters(Some(lake), 4., 213., false);
        assert!((phase.x - 176.).abs() < 3. && phase.y > 213. && phase.w > 0.);
    }
}
