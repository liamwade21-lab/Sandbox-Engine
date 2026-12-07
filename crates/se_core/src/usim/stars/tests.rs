//! Stars against the worked examples (port guide §4 step 18; stars §8, the digits of `tools/t12_stellar_lookup.py`
//! and `tools/v12_check.py`; FR T3.2, T3.5, T3.7 from `tools/t22_*.py`), and the switches of FR §3.

use super::collision::lens_volume;
use super::death::{compact_remnant_mass, white_dwarf_remnant_mass};
use super::evolution::smooth_transition;
use super::lookup::{
    mass_age_gives_radius_temp_luminosity, Table, BROWN_DWARFS, SOLAR_LUMINOSITY, SOLAR_MASS, STARS, WHITE_DWARFS, YEAR,
};
use super::StarType;
use crate::usim::explosion::evaluate_supernova_luminosity;
use crate::usim::maths::sphere_volume;
use crate::usim::quirks::Quirks;
use crate::usim::radiation::tests::printed;

/// The age of `years` years in seconds.
fn years(years: f64) -> f64 {
    years * YEAR
}

#[test]
fn the_sun_at_4_6_gyr() {
    // stars §8 (a): 1 Msun at 4.6 Gyr (1.451649600000001e17 s), the Stars table: R 700669799.43 m, T 5774.158 K,
    // L 3.82674e26 W, current mass 1.98860e30 kg, not evolved.
    let r = mass_age_gives_radius_temp_luminosity(1.451649600000001E+17, SOLAR_MASS, &STARS);
    assert!(!r.evolved);
    printed(r.radius, 700669799.43, 0.01);
    printed(r.temperature, 5774.158, 0.001);
    printed(r.luminosity, 3.82674e26, 0.00001e26);
    printed(r.current_mass, 1.98860e30, 0.00001e30);
    printed(r.luminosity / SOLAR_LUMINOSITY, 0.99499, 0.00001);
    assert_eq!(r.out_mass, SOLAR_MASS);
}

#[test]
fn other_lookups() {
    // stars §8 (e): 5 Msun at 100 Myr: R 4.6915e9 m, T 13125 K, 1191 Lsun.
    let r = mass_age_gives_radius_temp_luminosity(years(1e8), 5.0 * SOLAR_MASS, &STARS);
    assert!(!r.evolved);
    printed(r.radius, 4.6915e9, 0.0001e9);
    printed(r.temperature, 13125.0, 1.0);
    printed(r.luminosity / SOLAR_LUMINOSITY, 1191.0, 1.0);
    // A 0.6 Msun white dwarf at 1 Gyr: 8.889e6 m, 8443 K, 7.452e-4 Lsun.
    let r = mass_age_gives_radius_temp_luminosity(years(1e9), 0.6 * SOLAR_MASS, &WHITE_DWARFS);
    assert!(!r.evolved);
    printed(r.radius, 8.889e6, 0.001e6);
    printed(r.temperature, 8443.0, 1.0);
    printed(r.luminosity / SOLAR_LUMINOSITY, 7.452e-4, 0.001e-4);
    // A 1.4 Msun white dwarf at 1 Gyr: looked up as 1.3 Msun (3.0e6 m, 18184 K) but evolved (> 1.39 Msun).
    let r = mass_age_gives_radius_temp_luminosity(years(1e9), 1.4 * SOLAR_MASS, &WHITE_DWARFS);
    assert!(r.evolved);
    printed(r.radius, 3.0e6, 0.1e6);
    printed(r.temperature, 18184.0, 1.0);
    assert_eq!(r.out_mass, 1.4 * SOLAR_MASS);
    // A 0.05 Msun brown dwarf at 1 Gyr: 6.3986e7 m, 1543 K.
    let r = mass_age_gives_radius_temp_luminosity(years(1e9), 0.05 * SOLAR_MASS, &BROWN_DWARFS);
    printed(r.radius, 6.3986e7, 0.0001e7);
    printed(r.temperature, 1543.0, 1.0);
}

#[test]
fn stars_older_than_the_table_come_back() {
    // stars §5.2 (quirk kept, port guide §6.3): 0.5 Msun at 20 Gyr is not evolved, frozen at the 10.1 isochrone:
    // R 3.1413e8 m, T 4030 K, L 0.04748 Lsun; a 0.6 Msun white dwarf at 6 Gyr likewise: 8.639e6 m, 5137 K.
    let r = mass_age_gives_radius_temp_luminosity(years(2e10), 0.5 * SOLAR_MASS, &STARS);
    assert!(!r.evolved);
    printed(r.radius, 3.1413e8, 0.0001e8);
    printed(r.temperature, 4030.0, 1.0);
    printed(r.luminosity / SOLAR_LUMINOSITY, 0.04748, 0.00001);
    let r = mass_age_gives_radius_temp_luminosity(years(6e9), 0.6 * SOLAR_MASS, &WHITE_DWARFS);
    assert!(!r.evolved);
    printed(r.radius, 8.639e6, 0.001e6);
    printed(r.temperature, 5137.0, 1.0);
    // Heavier than the upper block's heaviest row: evolved, all zeros (stars §5.2: the table tops out near 12 Msun).
    let r = mass_age_gives_radius_temp_luminosity(years(4e6), 12.0 * SOLAR_MASS, &STARS);
    assert!(r.evolved && r.radius == 0.0 && r.luminosity == 0.0);
    // A NaN mass matches no row: the all-zero answer, no panic.
    let r = mass_age_gives_radius_temp_luminosity(years(4e6), f64::NAN, &STARS);
    assert!(r.radius == 0.0 || r.radius.is_nan());
}

#[test]
fn the_tables_shape() {
    // stars §3: Stars 15365 rows, 71 ages from 6.6 by 0.05 (last exactly 10.1), 72 indices; white dwarfs 2877 (137
    // ages), neutron stars 286 (26), brown dwarfs 240 (10).
    assert_eq!(super::table::STARS_ROWS.len(), 15365 * 6);
    assert_eq!(super::table::STARS_UNIQUE_AGES.len(), 71);
    assert_eq!(super::table::STARS_UNIQUE_AGES[70], 10.1);
    assert_eq!(*super::table::STARS_AGE_INDICES.last().unwrap(), 15365);
    assert_eq!(super::table::WHITE_DWARFS_ROWS.len(), 2877 * 6);
    assert_eq!(super::table::NEUTRON_STARS_ROWS.len(), 286 * 6);
    assert_eq!(super::table::BROWN_DWARFS_ROWS.len(), 240 * 6);
    assert_eq!(super::table::NEUTRON_STARS_LOG_LUMINOSITY.len(), 286);
    // stars §3: block 37's rows 7940-7942 dip (0.29829, 0.34704, 0.30024 Msun).
    let m = |row: usize| super::table::STARS_ROWS[row * 6 + 1] / SOLAR_MASS;
    assert!((m(7940) - 0.29829).abs() < 1e-5 && (m(7941) - 0.34704).abs() < 1e-5 && (m(7942) - 0.30024).abs() < 1e-5);
}

#[test]
fn t3_5_neutron_star_luminosity() {
    // FR T3.5 (a) (`tools/t22_neutron.py`): 1.4 Msun at birth: US 1.3156 Lsun, the fix 1.1912e-1 Lsun; at 1 kyr: US
    // 1.0070 Lsun, the fix 2.9785e-3 Lsun.
    let us = Table::of(StarType::NeutronStar, &Quirks::universe_sandbox());
    let fix = Table::of(StarType::NeutronStar, &Quirks { t3_5_neutron_star_luminosity: true, ..Quirks::universe_sandbox() });
    let m = 1.4 * SOLAR_MASS;
    let l = |t: &Table, age: f64| mass_age_gives_radius_temp_luminosity(age, m, t).luminosity / SOLAR_LUMINOSITY;
    printed(l(&us, 0.0), 1.3156, 0.0001);
    printed(l(&fix, 0.0), 1.1912e-1, 0.0001e-1);
    printed(l(&us, years(1e3)), 1.0070, 0.0001);
    printed(l(&fix, years(1e3)), 2.9785e-3, 0.0001e-3);
    // The radius and temperature are the same table either way.
    let (a, b) = (mass_age_gives_radius_temp_luminosity(0.0, m, &us), mass_age_gives_radius_temp_luminosity(0.0, m, &fix));
    assert_eq!((a.radius, a.temperature), (b.radius, b.temperature));
}

#[test]
fn remnant_masses() {
    // stars §8 (d): 25 Msun leaves ((25 − 20)/100 · 12 + 3) Msun = 3.6 Msun = 7.16076e30 kg, a black hole whose
    // radius `2 · 6.6740831e-11 · 7.16076e30 / 89875517873681760` is 10635.04 m. stars §5.6: 20 Msun leaves exactly 3
    // Msun (a neutron star), 8 Msun 1.1 Msun; a white dwarf of 1 Msun or less 0.541 Msun.
    let m = compact_remnant_mass(25.0 * SOLAR_MASS);
    printed(m, 7.16076e30, 0.00001e30);
    printed(2.0 * 6.6740831E-11 * m / 89875517873681760.0, 10635.04, 0.01);
    assert!((compact_remnant_mass(20.0 * SOLAR_MASS) / SOLAR_MASS - 3.0).abs() < 1e-12);
    assert!((compact_remnant_mass(8.0 * SOLAR_MASS) / SOLAR_MASS - 1.1).abs() < 1e-12);
    assert_eq!(compact_remnant_mass(200.0 * SOLAR_MASS), 2.9836499999999997E+31);
    assert_eq!(white_dwarf_remnant_mass(0.5 * SOLAR_MASS), 0.541 * SOLAR_MASS);
    assert_eq!(white_dwarf_remnant_mass(20.0 * SOLAR_MASS), 1.08 * SOLAR_MASS);
}

#[test]
fn two_suns_lens_volume() {
    // stars §8 (b): R = 6.957e8 m each, centres 1.0 R apart: lens 4.4076e26 m³ > 0.1·(V1+V2) = 2.8209e26; at 1.5 R
    // 1.2121e26, under it. stars §5.5: equal radii pass for d < 1.2168 R.
    let r = 6.957e8;
    printed(lens_volume(r, r, r), 4.4076e26, 0.0001e26);
    printed(0.1 * (sphere_volume(r) + sphere_volume(r)), 2.8209e26, 0.0001e26);
    printed(lens_volume(r, r, 1.5 * r), 1.2121e26, 0.0001e26);
    let limit = 0.1 * 2.0 * sphere_volume(r);
    assert!(lens_volume(r, r, 1.2167 * r) > limit && lens_volume(r, r, 1.2169 * r) < limit);
    assert_eq!(lens_volume(r, r, 2.0 * r), 0.0);
}

#[test]
fn supernova_light_curve() {
    // FR T3.5 (`tools/t22_novaflux.py`): curve(0) = 1.0233e28 W = 26.61 Lsun; the peak, curve(18.7 d) = 1.6020e36 W.
    printed(evaluate_supernova_luminosity(0.0), 1.0233e28, 0.0001e28);
    printed(evaluate_supernova_luminosity(18.7 * 86400.0), 1.6020e36, 0.0001e36);
    // Past the last point the end value, 10^(20 − 6.99).
    assert_eq!(evaluate_supernova_luminosity(1e20), 10.0f64.powf(20.0 - 6.99));
    // FR T3.2: the peak's instantaneous flux at 1 AU, 5.6963e12 W/m² (therm §5.9's formula).
    let peak = evaluate_supernova_luminosity(18.7 * 86400.0);
    let flux = crate::usim::thermal::nova_flux(peak, glam::DVec3::ZERO, glam::DVec3::new(1.495978707e11, 0.0, 0.0), 6.371e6);
    printed(flux as f64, 5.6963e12, 0.0002e12);
}

#[test]
fn smoothing_holds_steps_and_snaps() {
    // stars §5.4 `SmoothTransition`: within 2|d| it snaps; on the same side it steps d/2 (holding past 20|d|); across
    // it steps 2d; with d = 0 the value holds.
    assert_eq!(smooth_transition(1.0, 1.001, 0.999), (1.0, true));
    assert_eq!(smooth_transition(1.0, 1.1, 0.99), (1.1 + 0.01 / 2.0, false));
    assert_eq!(smooth_transition(1.0, 2.0, 0.99), (2.0, false), "past 20|d|: held");
    assert_eq!(smooth_transition(1.0, 0.9, 0.99), (0.9 + 2.0 * (1.0 - 0.99), false));
    assert_eq!(smooth_transition(1.0, 0.9, 1.0), (0.9, false), "d = 0 holds");
}
