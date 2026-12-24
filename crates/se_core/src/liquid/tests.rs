use super::*;
use crate::{catalog::Catalog, climate::{self, CH4, H2O, NH3, N_ACTIVE}, proc_surface::SurfaceKind};

fn setup(block: &str, kelvin: f64) -> (BodyRecord, ProcSurface) {
    let mut cat = Catalog::new();
    cat.load_sc(&format!("Planet \"Fixture\" {{ ParentBody \"Sun\" Radius 6371 Mass 1\n{block}\n}}\n"), "fixture.sc");
    let b = cat.bodies.remove(0);
    let p = ProcSurface::for_body(&b.names[0], Some("Terra"), 6.371e6, b.mass_kg, kelvin, true, true, true);
    (b, p)
}

fn catalog_liquid(composition: &str, kelvin: f64, pressure: f32) -> Liquid {
    let (b, p) = setup(&format!("Ocean {{ Depth 2 Composition {{ {composition} }} }}"), kelvin);
    Liquid::for_body(&b, &p, None, None, pressure).unwrap()
}

fn inventory(components: &[(usize, f32)]) -> Completion {
    let mut c = Completion { has_ocean: true, ocean_depth_km: 6.25, ..Default::default() };
    for &(i, v) in components {
        c.volatiles.liquid[i] = v;
    }
    c
}

fn close(a: f32, b: f32, tolerance: f32) {
    assert!((a - b).abs() <= tolerance, "{a} != {b} within {tolerance}");
}

#[test]
fn freezing_follows_the_climate_mean_without_regenerating_the_sea() {
    let (b, mut p) = setup("", 304.);
    let mut c = inventory(&[(H2O, 0.7)]);
    c.t_surf = 304.;
    let at = |p: &ProcSurface, c: &Completion| Liquid::for_body(&b, p, Some(c), None, 1.).unwrap();
    let warm = at(&p, &c);
    assert_eq!(warm.ice, 0.);
    c.t_class = 225.;
    let cold = at(&p, &c);
    assert_eq!((cold.temperature_k, cold.ice), (225., 1.));
    assert_eq!((cold.seed, cold.depth_m, cold.salinity, cold.turbidity),
        (warm.seed, warm.depth_m, warm.salinity, warm.turbidity));
    p.set_climate(&b, f32::NAN);
    assert_eq!(at(&p, &c), cold);
    p.set_climate(&b, 315.);
    assert_eq!(at(&p, &c).ice, 0.);
    assert_eq!(p.temperature_k, 304.);
}

#[test]
fn a_catalog_climate_limits_the_phase_reference() {
    let (b, mut p) = setup("Climate { MinSurfaceTemp 280 MaxSurfaceTemp 320 } Ocean { Composition { H2O 100 } }", 280.);
    for (mean, expected) in [(240., 280.), (350., 320.), (291., 291.)] {
        p.set_climate(&b, mean);
        let l = Liquid::for_body(&b, &p, None, None, 1.).unwrap();
        assert_eq!(l.temperature_k, expected);
        assert_eq!(l.ice, 0.);
    }
}

#[test]
fn reference_seawater() {
    let w = catalog_liquid("H2O 96.5 NaCl 3.5", 293.15, 1.0);
    close(w.salinity, 0.035, 0.0001);
    close(w.density_kg_m3, 1024.76, 0.1);
    close(w.viscosity_pa_s * 1000.0, 1.077, 0.016);
    close(w.kinematic_viscosity() * 1.0e6, 1.05, 0.02);
    close(w.tension_n_m, 0.0736, 0.0003);
    close(w.ior, 1.341, 0.001);
    close(w.sound_m_s, 1521.5, 1.0);
    close(w.freeze_k, 271.24, 0.04);
    close(w.boil_k, 373.7, 0.25);
    assert_eq!((w.ice, w.vapor), (0.0, 0.0));
}

#[test]
fn pure_water_and_dissolved_salts() {
    let fresh = catalog_liquid("H2O 100", 293.15, 1.0);
    let brine = catalog_liquid("h2o 90 NaCl 5 KCl 5", 293.15, 1.0);
    close(fresh.density_kg_m3, 998.21, 0.02);
    close(fresh.ior, 1.334, 0.001);
    close(fresh.tension_n_m, 0.0728, 0.0002);
    close(fresh.sound_m_s, 1482.0, 1.5);
    close(fresh.boil_k, 373.15, 0.25);
    assert_eq!(fresh.salinity, 0.0);
    assert!(brine.density_kg_m3 > fresh.density_kg_m3 + 65.0);
    assert!(brine.tension_n_m > fresh.tension_n_m);
    assert!(brine.boil_k > fresh.boil_k && brine.freeze_k < fresh.freeze_k);
}

#[test]
fn dissolved_gases_and_cryogenic_solvents() {
    let methane = catalog_liquid("CH4 100", 94.0, 1.47);
    let ethane = catalog_liquid("C2H6 100", 94.0, 1.47);
    let titan = catalog_liquid("C2H6 76 C3H8 8 CH4 10 N2 4", 94.0, 1.47);
    close(methane.tension_n_m, 0.0178, 0.0001);
    close(ethane.tension_n_m, 0.0318, 0.0001);
    assert!(methane.density_kg_m3 < titan.density_kg_m3 && titan.density_kg_m3 < ethane.density_kg_m3);
    assert!((0.3e-6..3.0e-6).contains(&titan.kinematic_viscosity()), "{titan:?}");
    assert!(methane.viscosity_pa_s < ethane.viscosity_pa_s * 0.25);
    assert!(methane.ior < titan.ior && titan.ior < ethane.ior);
    assert!(methane.boil_k < ethane.boil_k);
    assert_eq!(titan.salinity, 0.0);
    assert_eq!((titan.ice, titan.vapor), (0.0, 0.0));
    assert!(titan.absorption[2] > titan.absorption[0]);
    close(titan.hydrocarbon, 94.0 / 98.0, 0.0001);
}

#[test]
fn depressed_liquidus_of_known_mixtures() {
    // The alkane eutectic is at about 64.4 mol% methane (49.1% by mass).
    let hydrocarbons = catalog_liquid("CH4 49.1 C2H6 50.9", 80.0, 1.0);
    let ammonia = catalog_liquid("NH3 32.6 H2O 67.4", 230.0, 1.0);
    close(hydrocarbons.freeze_k, 71.15, 0.15);
    close(ammonia.freeze_k, 176.0, 0.1);
    assert_eq!(hydrocarbons.ice, 0.0);
    assert_eq!(ammonia.ice, 0.0);
}

#[test]
fn atmosphere_uses_supplied_density_then_molecular_mass_and_pressure() {
    let (b, p) = setup("Atmosphere { Density 4.8 }\nOcean { Height 0.2 Composition { CH4 100 } }", 94.0);
    let x = Liquid::for_body(&b, &p, None, None, 1.47).unwrap();
    assert_eq!(x.air_kg_m3, 4.8);
    assert_eq!(x.depth_m, 200.0);
    let (b, p) = setup("Atmosphere { Composition { N2 98 CH4 2 } }\nOcean { Composition { CH4 100 } }", 94.0);
    let y = Liquid::for_body(&b, &p, None, None, 1.47).unwrap();
    close(y.air_kg_m3, 5.29, 0.02);
    let z = Liquid::for_body(&b, &p, None, None, 0.0).unwrap();
    assert_eq!(z.air_kg_m3, 0.0);
    assert_eq!(z.vapor, 1.0);
}

#[test]
fn no_water_creation_or_lava_replacement() {
    let (b, mut p) = setup("", 250.0);
    assert!(Liquid::for_body(&b, &p, None, None, 1.0).is_none());
    let c = inventory(&[(H2O, 133.0)]);
    p.kind = SurfaceKind::GasGiant;
    assert!(Liquid::for_body(&b, &p, Some(&c), None, 1.0).is_none());
    let (b, p) = setup("NoOcean true\nOcean { Composition { CH4 1 } }", 94.0);
    assert!(Liquid::for_body(&b, &p, Some(&c), None, 1.0).is_none());
}

#[test]
fn explicit_inventory_wins_and_procedural_volatiles_mix() {
    let c = inventory(&[(CH4, 3.0), (NH3, 1.0)]);
    let (b, p) = setup("Ocean { Composition { H2O 100 } }", 300.0);
    let water = Liquid::for_body(&b, &p, Some(&c), None, 1.0).unwrap();
    assert_eq!(water.water, 1.0);
    assert_eq!(water.salinity, 0.0);
    let (b, p) = setup("", 145.0);
    let blend = Liquid::for_body(&b, &p, Some(&c), None, 2.0).unwrap();
    assert_eq!(blend.water, 0.0);
    assert_eq!(blend.hydrocarbon, 0.75);
    assert_eq!(blend.depth_m, 6250.0);
    let bigger = inventory(&[(CH4, 30.0), (NH3, 10.0)]);
    assert_eq!(Some(blend), Liquid::for_body(&b, &p, Some(&bigger), None, 2.0));
}

#[test]
fn reported_solvents_match_the_resolved_liquid() {
    let c = inventory(&[(NH3, 1.), (CH4, 3.)]);
    let (b, p) = setup("", 125.);
    let (liquid, blend) = Liquid::resolve(&b, &p, Some(&c), None, 2.).unwrap();
    assert_eq!(&*blend, &[("CH4", liquid.hydrocarbon), ("NH3", 0.25)]);
    let (b, p) = setup("Ocean { Composition { H2O 96.5 NaCl 3.5 } }", 300.);
    let (liquid, explicit) = Liquid::resolve(&b, &p, Some(&c), None, 1.).unwrap();
    assert_eq!(&*explicit, &[("H2O", 1.)]);
    close(liquid.salinity, 0.035, 0.0001);
}

#[test]
fn generated_seeds_are_stable_and_independent() {
    let (b, mut p) = setup("", 292.0);
    let c = inventory(&[(H2O, 0.015)]);
    let sample = |s: &ProcSurface| Liquid::for_body(&b, s, Some(&c), None, 1.0).unwrap();
    let base = sample(&p);
    assert!(base.absorption[0] > base.absorption[2]);
    for seed in 42..98 {
        p.seed = seed;
        let another = sample(&p);
        assert_ne!(base.salinity, another.salinity);
        assert_ne!(base.absorption, another.absorption);
        assert_eq!(sample(&p), another);
    }
    p.seed = base.seed;
    assert_eq!(sample(&p), base);
}

#[test]
fn pressure_at_depth_and_surface_phase_behavior() {
    let w = catalog_liquid("H2O 100", 293.15, 1.0);
    assert_eq!(w.pressure_at(-30.0, 9.81), ATM);
    close(w.pressure_at(10.0, 9.81), 199250.0, 50.0);
    close(w.pressure_at(20.0, 0.8), w.pressure_at(10.0, 1.6), 1.0);
    let thin = catalog_liquid("H2O 100", 360.0, 0.5);
    let heavy = catalog_liquid("H2O 100", 360.0, 5.0);
    assert_eq!(thin.vapor, 1.0);
    assert_eq!(heavy.vapor, 0.0);
    close(thin.boil_k, 354.8, 0.5);
    close(heavy.boil_k, 425.5, 1.0);
    let ice = w.at_temperature(260.0);
    assert_eq!(ice.ice, 1.0);
    close(w.at_temperature(w.freeze_k).ice, 0.5, 1.0e-6);
    assert!(ice.viscosity_pa_s > w.viscosity_pa_s);
    assert!(w.at_temperature(300.0).tension_n_m < w.tension_n_m);
    assert_eq!(w.at_temperature(f32::NAN), w);
}

#[test]
fn every_solver_species_is_finite_across_extremes() {
    let (b, p) = setup("", 287.0);
    for i in 0..N_ACTIVE {
        for t in [3.0, 70.0, 94.0, 175.0, 230.0, 296.0, 420.0, 620.0, 923.0, 3100.0] {
            let c = Completion { t_surf: t, ..inventory(&[(i, 1.0)]) };
            for pressure in [0.0, 0.002, 1.0, 5000.0] {
                let x = Liquid::for_body(&b, &p, Some(&c), None, pressure).unwrap();
                for q in [x, x.at_temperature(t * 1.05), x.at_temperature(t * 0.95)] {
                    for n in [q.ior, q.sound_m_s, q.kinematic_viscosity(), q.density_kg_m3, q.tension_n_m, q.boil_k] {
                        assert!(n > 0.0 && n.is_finite(), "species={i}: {q:?}");
                    }
                    assert!(q.ior > 1.0);
                    assert!(q.ice + q.vapor <= 1.00001);
                    assert!(q.absorption.into_iter().chain(q.scattering).all(|n| n > 0.0 && n.is_finite()));
                }
            }
        }
    }
}

#[test]
fn generated_climate_tables_supply_phase_state() {
    let (b, p) = setup("", 180.0);
    let mut s = vec![climate::Species::default(); N_ACTIVE];
    s[CH4].name = "CH4".into();
    s[CH4].triple_t = 90.65;
    let tables = ClimateTables { species: s, xuv_hi: [0.0; 8], xuv_lo: [0.0; 8], atm_models: Vec::new() };
    let c = Completion { t_surf: 94.0, density_kg_m3: 5.0, ..inventory(&[(CH4, 100.0)]) };
    let w = Liquid::for_body(&b, &p, Some(&c), Some(&tables), 1.47).unwrap();
    assert_eq!(w.freeze_k, 90.65);
    assert_eq!(w.air_kg_m3, 5.0);
    assert_eq!(w.temperature_k, 94.0);
    assert_eq!(w.ice, 0.0);
}

fn mass_fixture(tag: &str, fields: &str) -> BodyRecord {
    let mut cat = Catalog::new();
    cat.load_sc(&format!("{tag} \"Fixture\" {{ ParentBody \"Primary\" Radius 2574.91\n{fields}\n}}\n"), "fixture.sc");
    cat.bodies.remove(0)
}

#[test]
fn catalog_kg_matches_titan_gravity_and_pressure() {
    let b = mass_fixture("Moon", "MassKg 1.34518e23");
    let g = surface_gravity(&b, b.radius_km * 1000.0).unwrap();
    // Independent reference from JPL SAT441 GM (km^3/s^2) and mean radius (km).
    let reference = 8978.13710 * 1000.0 / 2574.76_f64.powi(2);
    close(g, reference as f32, 0.0003);
    let sea = catalog_liquid("CH4 100", 94.0, 1.47);
    close(sea.pressure_at(10.0, g) - sea.pressure_pa, 6093.6, 1.0);
}

#[test]
fn catalog_mass_units_and_overrides_preserve_resolved_bodies() {
    use crate::units::{EARTH_MASS_KG, JUPITER_MASS_KG, SOLAR_MASS_KG};
    for (fields, kg) in [
        ("MassEarth 0.25", 0.25 * EARTH_MASS_KG),
        ("Mass 0.5 MassKg 1", 0.5 * EARTH_MASS_KG),
        ("MassSol 0.01", 0.01 * SOLAR_MASS_KG),
        ("MassJup 3", 3.0 * JUPITER_MASS_KG),
        ("Msini 1 MassKg 9E+24", 9e24),
    ] {
        assert_eq!(physical_mass_kg(&mass_fixture("Planet", fields)), kg);
    }
    let mut rock = mass_fixture("Asteroid", "MassKg 30\nmassKG 4.64E+18");
    assert_eq!(physical_mass_kg(&rock), 4.64e18);
    rock.source = crate::catalog::RUNTIME_SOURCE.into();
    rock.mass_kg = 5000.0;
    assert_eq!(physical_mass_kg(&rock), 5000.0);
    let mut planet = mass_fixture("Planet", "Msini 0.1");
    planet.mass_kg = 0.15 * EARTH_MASS_KG;
    assert_eq!(physical_mass_kg(&planet), planet.mass_kg);
    planet.source = climate::PROCEDURAL_SOURCE.into();
    assert_eq!(physical_mass_kg(&planet), planet.mass_kg);
}

#[test]
fn unknown_mass_or_invalid_radius_has_no_surface_gravity_estimate() {
    for fields in ["", "MassKg 0", "MassEarth -2", "MassEarth 1e300", "Atmosphere { Density 4.8 }"] {
        let b = mass_fixture("DwarfMoon", fields);
        assert_eq!(physical_mass_kg(&b), 0.0);
        assert_eq!(surface_gravity(&b, 1.0e6), None);
    }
    let b = mass_fixture("Planet", "Mass 1");
    for r in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(surface_gravity(&b, r), None);
    }
}

#[test]
fn suspended_grains_change_pressure_viscosity_sound_and_visibility() {
    let clear = catalog_liquid("H2O 100", 293.15, 1.0);
    let cloudy = catalog_liquid("H2O 90 SiO2 10", 293.15, 1.0);
    let slurry = catalog_liquid("H2O 50 SiO2 50", 293.15, 1.0);
    let packed = catalog_liquid("H2O 20 SiO2 80", 293.15, 1.0);
    // Equal masses of quartz and fresh water give 27.36% solids by volume.
    close(slurry.density_kg_m3, 1450.17, 0.1);
    close(slurry.viscosity_pa_s / clear.viscosity_pa_s, 2.441, 0.002);
    close(slurry.sound_m_s, 1427.0, 2.0);
    close(packed.viscosity_pa_s / clear.viscosity_pa_s, 84.45, 0.05);
    assert!(cloudy.scattering[1] > 40.0 && cloudy.scattering[1] > clear.scattering[1]);
    assert!(cloudy.density_kg_m3 < slurry.density_kg_m3);
    assert!(packed.pressure_at(1.0, 10.0) > slurry.pressure_at(1.0, 10.0));
    assert!(packed.kinematic_viscosity() > 30.0 * clear.kinematic_viscosity());
    assert!(packed.at_temperature(315.0).viscosity_pa_s < packed.viscosity_pa_s);
    assert_eq!(packed.at_depth(1.0), packed);
    // A different solid changes the mechanical response, while salt stays dissolved.
    let carbonate = catalog_liquid("H2O 1 CaCO3 1", 293.15, 1.0);
    assert!(carbonate.density_kg_m3 > slurry.density_kg_m3);
    let brine = catalog_liquid("H2O 96.5 NaCl 3.5 SiO2 20", 293.15, 1.0);
    close(brine.salinity, 0.035, 0.0001);
    close(brine.freeze_k, 271.24, 0.04);
}

#[test]
fn cooling_a_generated_ocean_thickens_only_the_shallow_crystal_layer() {
    let (b, p) = setup("", 288.0);
    let c = inventory(&[(H2O, 2.0)]);
    let sea = Liquid::for_body(&b, &p, Some(&c), None, 1.0).unwrap();
    let partial = sea.at_temperature(sea.freeze_k);
    let frozen = sea.at_temperature(sea.freeze_k - 4.0);
    let deep = frozen.at_depth(0.5);
    assert_eq!(frozen.ice, 1.0);
    assert_eq!(frozen, frozen.at_depth(-0.1));
    assert_eq!(deep.ice, 0.0);
    assert_eq!(deep.density_kg_m3, frozen.density_kg_m3);
    close(partial.viscosity_pa_s / partial.at_depth(1.0).viscosity_pa_s, 15.745, 0.002);
    close(frozen.viscosity_pa_s / deep.viscosity_pa_s, 44216.5, 1.0);
    close(frozen.at_depth(0.10).viscosity_pa_s / deep.viscosity_pa_s, 15.745, 0.005);
    let thawed = frozen.at_temperature(sea.temperature_k);
    close(thawed.viscosity_pa_s, sea.viscosity_pa_s, 1.0e-7);
    assert_eq!(thawed.ice, 0.0);
    assert_eq!(frozen.at_temperature(frozen.temperature_k), frozen);
}

#[test]
fn hydrocarbon_crystals_do_not_use_water_grease_ice_coefficients() {
    let titan = catalog_liquid("C2H6 76 C3H8 8 CH4 10 N2 4", 94.0, 1.47);
    assert_eq!(titan, titan.at_depth(1.0));
    let cold = titan.at_temperature(titan.freeze_k - 3.0);
    let relative = cold.viscosity_pa_s / cold.at_depth(1.0).viscosity_pa_s;
    assert!((2.0..3.0).contains(&relative));
}
