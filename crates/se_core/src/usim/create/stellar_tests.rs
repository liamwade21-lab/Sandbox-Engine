//! Tests of `stellar`'s paths against the C# (P7b's review, 2026-12-06): `create_star`'s managed lookup and its range,
//! `database_to_star`'s age fit, the neutron star's first light.

use super::*;
use crate::usim::stars::lookup::{
    managed_mass_age_gives_radius_temp_luminosity, mass_age_gives_radius_temp_luminosity, Table, SOLAR_LUMINOSITY,
    SOLAR_MASS, YEAR,
};
use crate::usim::stars::StarType;

const R_SUN: f64 = 695_700_000.0;

#[test]
fn the_managed_lookup_matches_the_reviewers_copy() {
    // `chk_p7b_tools/lk.py` (`look(age, m, managed=True)` over `data/t12/stars.csv`): (Msun, log age, radius m, K).
    let table = Table::of(StarType::Regular, &crate::usim::quirks::Quirks::universe_sandbox());
    for (msun, la, radius, temperature) in [
        (0.5, 9.0, 302837125.8631483, 4021.6104433421337),
        (1.0, 9.5, 669547169.0439104, 5736.122479085176),
        (5.0, 7.5, 2112560308.0815754, 16699.366644155),
        (10.5, 6.9, 3320068617.758196, 25362.299193675994),
    ] {
        let r = managed_mass_age_gives_radius_temp_luminosity(10f64.powf(la) * YEAR, msun * SOLAR_MASS, &table);
        assert!(!r.evolved && (r.radius / radius - 1.0).abs() < 1e-12, "{msun}: {}", r.radius);
        assert!((r.temperature / temperature - 1.0).abs() < 1e-12, "{msun}: {}", r.temperature);
    }
    // The block whose two ages are equal: the managed lookup has no guard (−∞), the ECS's has (finite).
    let age = 10f64.powf(6.67) * YEAR;
    let managed = managed_mass_age_gives_radius_temp_luminosity(age, 11.1 * SOLAR_MASS, &table);
    assert_eq!((managed.radius, managed.temperature), (f64::NEG_INFINITY, 0.0));
    assert!(mass_age_gives_radius_temp_luminosity(age, 11.1 * SOLAR_MASS, &table).radius.is_finite());
}

#[test]
fn create_star_is_finite_and_on_its_table_across_its_range() {
    let draws = [0.0, 0.1, 0.25, 0.5, 0.75, 0.9, 0.999];
    let mut made = 0;
    for msun in [0.08, 0.09, 0.1, 0.3, 0.7, 1.0, 1.5, 2.0, 3.0, 5.0, 7.0, 9.0, 10.0, 10.5, 10.9, 10.99] {
        for draw in draws {
            let Ok(b) = create_star(msun * SOLAR_MASS, draw) else { continue };
            made += 1;
            let l = b.luminosity.unwrap().value;
            assert!(b.radius.value.is_finite() && b.radius.value > 0.0 && l.is_finite() && l > 0.0, "{msun} {draw}");
            let s = b.stellar_state.unwrap();
            assert!(s.realistic, "{msun}");
            let r = managed_mass_age_gives_radius_temp_luminosity(b.age.value, b.mass.value, &Table::of(s.ty, &Default::default()));
            assert!(!r.evolved && (r.radius / b.radius.value - 1.0).abs() < 1e-9 && (r.luminosity / l - 1.0).abs() < 1e-9, "{msun} {draw}");
            // A star keeps a radius of its mass's order (never a red dwarf's at 10 Msun).
            if msun >= 1.0 {
                assert!(b.radius.value > 0.5 * R_SUN, "{msun} {draw}: {}", b.radius.value / R_SUN);
            }
        }
    }
    // Every (mass, draw) of the grid is made but where the lookup itself has no finite star.
    assert!(made >= 16 * draws.len() - 4, "{made}");
}

#[test]
fn create_star_refuses_outside_its_range() {
    for msun in [0.0749, 0.079, 11.0, 11.05, 11.5, 11.9, 12.0, 20.0, 50.0] {
        assert!(create_star(msun * SOLAR_MASS, 0.1).is_err(), "{msun}");
    }
    assert!(create_star(f64::NAN, 0.5).is_err() && create_star(SOLAR_MASS, 1.0).is_err() && create_star(SOLAR_MASS, -0.1).is_err());
}

#[test]
fn catalog_stars_without_an_age_are_fitted() {
    // (name, Msun, radius in Rsun, K, US's light in Lsun): Sirius A, Vega, a 5 Msun B star (real 25.4, 40.12, 540).
    // US's own digits, to the bit: the P7c review's Python copy of US's code gives exactly these.
    for (name, msun, r_rsun, t, l_us) in [
        ("Sirius A", 2.063, 1.711, 9940.0, 20.422248002343714),
        ("Vega", 2.135, 2.362, 9602.0, 24.467794838584794),
        ("B5", 5.0, 2.7, 15700.0, 856.4223795837081),
    ] {
        let b = database_to_star(name, msun * SOLAR_MASS, r_rsun * R_SUN, None, None, Some(t), None).unwrap();
        let l = b.luminosity.unwrap().value / SOLAR_LUMINOSITY;
        eprintln!("{name}: {l} Lsun, age {:e} yr", b.age.value / YEAR);
        assert_eq!(l, l_us, "{name}");
    }
    // With only the radius it is fitted from the radius; with nothing it is 4 Gyr's star.
    let b = database_to_star("Vega", 2.135 * SOLAR_MASS, 2.362 * R_SUN, None, None, None, None).unwrap();
    assert!(b.luminosity.unwrap().value / SOLAR_LUMINOSITY < 80.0);
    assert!(database_to_star("X", SOLAR_MASS, R_SUN, None, None, Some(f64::NAN), None).is_err());
}

#[test]
fn a_neutron_star_starts_dark() {
    // `CreateNeutronStar` never sets `Celestial.Luminosity` (`BodyTools.cs:424-453`).
    let b = create_neutron_star(1.4 * SOLAR_MASS, 1e3 * YEAR, 10.0).unwrap();
    assert_eq!(b.luminosity.unwrap().value, 0.0);
}
