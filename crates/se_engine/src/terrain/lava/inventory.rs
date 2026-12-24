//! Optional cross-check of the actual terrain decision using the installed
//! climate tables, catalog and the seeded system generator.

use super::*;
use se_core::{catalog::{Catalog, ObjectRef}, climate, ephemeris::Ephemeris, procgen, time::J2000};

#[derive(Default)]
struct Count {
    bodies: usize,
    cool: usize,
    temperate: usize,
    cool_generation: usize,
    terrain: usize,
    explicit: usize,
    mapped: usize,
}

impl Count {
    fn visit(&mut self, cat: &Catalog) {
        let mut roots = HashMap::new();
        let eph = Ephemeris::new(cat);
        for (i, b) in cat.bodies.iter().enumerate() {
            if !(150.0..16000.0).contains(&b.radius_km) || b.mass_kg <= 0. { continue; }
            let obj = ObjectRef::Body(i as u32);
            let Some(k) = cat.system_root(obj) else { continue };
            let stars = roots.entry(k).or_insert_with(|| climate::system_stars(cat, k));
            let light = climate::generation_light_from(&eph, cat, obj, J2000 + 9385., stars);
            let input = climate::catalog_body_in(cat, i, &light);
            let c = cat.climate.as_ref().and_then(|t| climate::complete(t, input.as_ref()?));
            let t = c.as_ref().map_or_else(|| climate::equilibrium_temperature(light.flux_mean, b), |m| m.t_surf as f64);
            let gh = b.block.sub("Atmosphere").and_then(|a| a.f64("Greenhouse")).unwrap_or(0.);
            let (params, given) = sg::catalog_input(cat, i, t - gh, gh, light.flux_mean, c.as_ref());
            let g = sg::generate(&params, &given);
            if g.classes.bulk >= sg::bulk::NEPTUNE { continue; }
            let s = b.block.sub("Surface").map(SurfaceParams::from_block).unwrap_or_default();
            let sea = climate::has_ocean(&b.block, c.as_ref());
            let name = &b.names[0];
            let mut p = ProcSurface::for_body(name, b.class.as_deref(), b.radius_km * 1000., b.mass_kg,
                t, params.pressure_atm > 0., sea, b.block.sub("Life").is_some());
            p.set_climate(b, params.t_class);
            let mean = p.mean_temperature(c.as_ref());
            let source = Source::for_body(b, &s, &p, &g);
            self.bodies += 1;
            self.cool += (mean < 245.) as usize;
            self.temperate += (245.0..350.0).contains(&mean) as usize;
            // Retain the old generation grouping to compare with earlier inventories.
            self.cool_generation += (t < 350.) as usize;
            // Compare each input with the original thermal_uniform, before
            // animated lava was introduced on generated terrain.
            let explicit = g.get(sg::LAVA_LEVEL);
            let native = explicit.unwrap_or(if p.kind.id() == 3.0 { 0.5 } else { 0.0 });
            if matches!(source, Source::Map(_)) {
                assert!(mapped(&s));
                self.mapped += 1;
                continue;
            }
            let disabled = b.block.bool("NoLava").unwrap_or(false) || p.kind.is_giant();
            if disabled || (native <= 0.01 && p.kind != SurfaceKind::Lava) {
                assert!(!source.active(), "{name}: extra lava at {mean} K");
            } else if native > 0.01 {
                assert_eq!(source.level(), native, "{name}: changed lava level");
            }
            if source.active() {
                self.terrain += 1;
                self.explicit += explicit.is_some() as usize;
                assert!(explicit.is_some() || t > 900., "{name}: spurious fallback at {t} K");
            }
        }
    }

    fn report(&self, group: &str) {
        eprintln!("{group}: {} bodies, {} below 245 K, {} at 245 to 350 K ({} below 350 K at generation), \
            {} original terrain materials ({} with LavaLevel), {} maps",
            self.bodies, self.cool, self.temperate, self.cool_generation, self.terrain, self.explicit, self.mapped);
    }
}

#[test]
#[ignore = "reads the installed SpaceEngine climate tables and catalog"]
fn no_cool_world_flooded_from_an_activity_index() {
    let root = std::env::var_os("SE_ROOT").map(std::path::PathBuf::from)
        .unwrap_or_else(|| "D:/SteamLibrary/steamapps/common/SpaceEngine".into());
    let tables = Arc::new(climate::ClimateTables::from_install(&root).unwrap());
    let mut catalog = Catalog::load(&Vfs::mount_install(&root).unwrap());
    catalog.climate = Some(tables.clone());
    let mut installed = Count::default();
    installed.visit(&catalog);
    installed.report("catalog");
    assert!(installed.mapped > 0 && installed.terrain > 0 && installed.temperate > 0);

    let mut generated = Count::default();
    for k in 0..210_u64 {
        let name = format!("RS 0-8-8-{k}");
        let (mass_sol, lum_bol, teff, radius_sol, ty) = match k / 42 {
            0 => (1., 1., 5778., 1., "G2V"),
            1 => (0.25, 0.008, 3160., 0.28, "M4V"),
            2 => (0.79, 0.34, 4800., 0.81, "K3V"),
            3 => (1.21, 2.3, 6480., 1.28, "F5V"),
            _ => (0.12, 0.00135, 2810., 0.15, "M6V"),
        };
        let s = procgen::StarParams {
            name: name.clone(), mass_sol, lum_bol, teff, radius_sol, age_gyr: 4.6,
            feh: 0., kind: se_core::star::StarKind::Normal, class: None, c_to_o: None,
            se_seed: Some((k as u32).wrapping_mul(0x9e37_79b9)),
        };
        let system = procgen::generate_planets(&s, k);
        let mut cat = Catalog::new();
        cat.climate = Some(tables.clone());
        cat.load_sc(&format!(r#"Star "{name}" {{ RA 1 Dec 2 Dist 10 Class "{ty}" MassSol {mass_sol} LumBol {lum_bol} Teff {teff} RadiusSol {radius_sol} Age 4.6 }}"#), "s.sc");
        cat.load_sc(&system.sc, climate::PROCEDURAL_SOURCE);
        cat.finalize();
        generated.visit(&cat);
    }
    generated.report("generated");
    assert!(generated.temperate > 0 && generated.cool > 0);
    assert!(generated.terrain > 0);
}
