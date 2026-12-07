//! Atmospheres' worked examples (port guide §4 step 18; therm §8 B, C) and their systems' gates.

use glam::{DVec3, Vec4};

use super::mass_loss::{compute_atmosphere_height, compute_magnetosphere};
use super::{ablation_mass_loss_job, atmosphere_from_composition_job, atmospheric_drag_system, Atmosphere};
use crate::usim::body::{Body, BodyKind};
use crate::usim::config::{Settings, G_LITERAL};
use crate::usim::ids::BodyId;
use crate::usim::materials::{MaterialBucket, CARBON_DIOXIDE, NITROGEN, OXYGEN, SILICATE, WATER};
use crate::usim::quirks::Quirks;
use crate::usim::radiation::tests::printed;
use crate::usim::world::UsWorld;

fn bucket(material_id: i32, mass: f64, gas: f32) -> MaterialBucket {
    MaterialBucket { material_id, mass, phases: Vec4::new(1.0 - gas, 0.0, gas, 0.0), ..Default::default() }
}

#[test]
fn atmosphere_from_composition_worked_example_c() {
    // therm §8 C: M 5.972e24, R 6.371e6, T 288; N2, O2, CO2 all gas, water 1e-5 gas, silicate none.
    let buckets = [
        bucket(NITROGEN, 3.87e18, 1.0),
        bucket(OXYGEN, 1.19e18, 1.0),
        bucket(CARBON_DIOXIDE, 3.2e15, 1.0),
        bucket(WATER, 1.4e21, 1e-5),
        bucket(SILICATE, 4e24, 0.0),
    ];
    let mut a = Atmosphere::new_celestial();
    atmosphere_from_composition_job(&mut a, &buckets, 5.972e24, 6.371e6, 288.0, G_LITERAL);
    printed(a.mass, 5.0772e18, 1e14);
    printed(a.pressure, 97745.0, 1.0);
    printed(a.scale_height, 8429.2, 0.1);
    printed(a.density, 1.1809, 1e-4);
    printed(a.emissivity, 0.28217, 1e-5);
    assert_eq!(a.layers, 1);
    // `HeatingJob.MultiLayerEmissivityFactor(e, 1) = e / 2`: 0.14108.
    printed(a.emissivity / 2.0, 0.14108, 1e-5);
    // The molecular weight and degrees of freedom are the `Celestial`'s, untouched.
    assert_eq!((a.mean_molecular_weight_dry_air, a.degrees_of_freedom), (43.5, 7.0));
    // No gas: zero pressure, emissivity 0 and one layer; a user-owned emissivity is kept.
    let mut user = Atmosphere { user_owns_emissivity: true, emissivity: 0.78, layers: 215, ..a };
    atmosphere_from_composition_job(&mut user, &[bucket(SILICATE, 4e24, 0.0)], 5.972e24, 6.371e6, 288.0, G_LITERAL);
    assert_eq!((user.mass, user.pressure, user.emissivity, user.layers), (0.0, 0.0, 0.78, 215));
    atmosphere_from_composition_job(&mut a, &[bucket(SILICATE, 4e24, 0.0)], 5.972e24, 6.371e6, 288.0, G_LITERAL);
    assert_eq!((a.mass, a.pressure, a.emissivity, a.layers), (0.0, 0.0, 0.0, 1));
}

#[test]
fn greenhouse_sum_above_one_becomes_layers() {
    // therm §5.10: the integer part of the greenhouse sum adds layers, the fraction is the emissivity. A thick CO2 air.
    let mut a = Atmosphere::new_celestial();
    atmosphere_from_composition_job(&mut a, &[bucket(CARBON_DIOXIDE, 4.8e20, 1.0)], 4.867e24, 6.0518e6, 737.0, G_LITERAL);
    let g = G_LITERAL * 4.867e24 / (6.0518e6f64 * 6.0518e6);
    let p = 4.8e20 * g / (std::f64::consts::PI * 4.0 * 6.0518e6 * 6.0518e6);
    let co2 = crate::usim::materials::material(CARBON_DIOXIDE).unwrap().extended;
    let sum = p.powf(co2.greenhouse_exponent) * co2.greenhouse_emissivity;
    assert!(sum > 1.0);
    assert_eq!(a.layers, sum.floor() as i32 + 1);
    assert!((a.emissivity - (sum - sum.floor())).abs() < 1e-12, "{} {} {}", a.emissivity, sum, a.layers);
}

/// An attractor with therm §8 B's air and a 1 m, 1000 kg body 100 km above it at 7,800 m/s.
fn drag_world(fragment_of_attractor: bool) -> (UsWorld, BodyId, BodyId) {
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let mut planet = Body::new(BodyKind::Celestial);
    planet.mass.value = 5.972e24;
    planet.radius.value = 6.371e6;
    let a = w.add_body(planet).unwrap();
    let mut b = Body::new(BodyKind::Other);
    b.mass.value = 1000.0;
    b.radius.value = 1.0;
    b.position.value = DVec3::new(6.371e6 + 100000.0, 0.0, 0.0);
    b.velocity.value = DVec3::new(0.0, 7800.0, 0.0);
    let id = w.add_body(b).unwrap();
    w.try_init_bodies();
    w.body_mut(a).unwrap().atmosphere =
        Some(Atmosphere { density: 1.2, scale_height: 8500.0, mass: 5e18, ..Atmosphere::new_celestial() });
    let body = w.body_mut(id).unwrap();
    body.orbital_info.strongest_attractor = Some(a);
    if fragment_of_attractor {
        body.fragment_info = Some(crate::usim::fragment::FragmentInfo { origin_entity: Some(a), ..Default::default() });
    }
    w.state.advance_time = 1.0 / 60.0;
    (w, a, id)
}

#[test]
fn drag_worked_example_b() {
    // therm §8 B: ρ = 1.2 e^(−100000/8500) = 9.329e-06, F = 0.05 ρ v² π_f = 89.15 N against v_rel (the cap 1.17e8 N is far).
    let (mut w, _, id) = drag_world(false);
    atmospheric_drag_system(&mut w);
    let f = w.body(id).unwrap().force.value;
    printed(-f.y, 89.15, 0.01);
    assert_eq!((f.x, f.z), (0.0, 0.0));
    // A fragment ignores the air of the body it came from; nothing runs on a paused frame.
    let (mut w, _, id) = drag_world(true);
    atmospheric_drag_system(&mut w);
    assert_eq!(w.body(id).unwrap().force.value, DVec3::ZERO);
    let (mut w, _, id) = drag_world(false);
    w.state.advance_time = 0.0;
    atmospheric_drag_system(&mut w);
    assert_eq!(w.body(id).unwrap().force.value, DVec3::ZERO);
}

#[test]
fn drag_is_capped_at_a_quarter_of_the_speed() {
    // therm §5.11: `F ≤ 0.25 |v| m / Δ`. In the densest air (h → 0) a light body is capped.
    let (mut w, _, id) = drag_world(false);
    let b = w.body_mut(id).unwrap();
    b.position.value.x = 6.371e6 + 1.0;
    b.mass.value = 1e-3;
    atmospheric_drag_system(&mut w);
    let f = -w.body(id).unwrap().force.value.y;
    assert_eq!(f, 0.25 * 7800.0 * 1e-3 * 60.0);
}

#[test]
fn ablation_in_the_bottom_two_percent() {
    // therm §5.12: `0.005 ρ v³ m^(2/3) / (1e6 ρ_b^(2/3))` with ρ the air's at the body's height, only below 0.02 R.
    let (mut w, _, id) = drag_world(false);
    w.config.desired_delta = 10.0;
    w.body_mut(id).unwrap().density.value = 3000.0;
    ablation_mass_loss_job(&mut w);
    let rho = 1.2 * ((0.0 - 100000.0f64) / 8500.0).exp();
    let expected = 0.005 * rho * 7800.0f64.powf(3.0) * 1000.0f64.powf(2.0 / 3.0) / (1000000.0 * 3000.0f64.powf(2.0 / 3.0));
    assert_eq!(w.body(id).unwrap().composition.ablation_mass_loss, expected);
    // Above 0.02 R (127 km here) nothing; while paused the last value stays.
    w.body_mut(id).unwrap().position.value.x = 6.371e6 * 1.03;
    w.config.desired_delta = 0.0;
    ablation_mass_loss_job(&mut w);
    assert_eq!(w.body(id).unwrap().composition.ablation_mass_loss, expected);
    w.config.desired_delta = 10.0;
    ablation_mass_loss_job(&mut w);
    assert_eq!(w.body(id).unwrap().composition.ablation_mass_loss, 0.0);
}

#[test]
fn magnetosphere_and_air_height() {
    // therm §5.13: Earth's field 0.31869 G against the Sun's wind pressure at 1 AU, `L / (π 1199169832 d²)`.
    let p = 3.846e26 / (std::f64::consts::PI * 1199169832.0 * 1.495978707e11 * 1.495978707e11);
    let rm = compute_magnetosphere(6.371e6, p, 0.31869);
    let x: f64 = 0.31869 * 0.31869 * 1E-08 / (1.2566370614359173E-06 * p);
    assert_eq!(rm, 6.371e6 * x.powf(0.166667));
    assert!(rm > 6.371e6 * 2.0, "Earth's field stands well above its air: {rm}");
    assert_eq!(compute_atmosphere_height(10.0, 8000.0), 0.0);
    assert_eq!(compute_atmosphere_height(500.0, 8000.0), -8000.0 * 0.1f64.ln());
    assert_eq!(compute_atmosphere_height(101325.0, 8000.0), -8000.0 * (1000.0f64 / 101325.0).ln());
}

/// The rock's radius: 1000 km across. A 100 km rock at 20 km/s heats the gridless Earth to only 631 K, where no air
/// escapes either way; this one to about 1e5 K (the merges' figure that made the rule).
const ROCK_RADIUS: f64 = 500_000.0;

/// A gridless Earth hit head-on by a 1000 km rock at 20 km/s, run for a simulated day: its starting and final mass,
/// the mass it lost to `MassLossSystem` (therm §5.13) and its hottest surface temperature in the first 600 s.
fn earth_hit_by_a_rock(trust: bool) -> (f64, f64, f64, f32) {
    use crate::usim::create::{from_mass_and_radius, rock, CreationRandom, RockMix};
    use crate::usim::frame::{FrameInput, SubstepBudget};
    let settings = Settings { trust_untiled_surface_temperature: trust, ..Settings::default() };
    let mut w = UsWorld::new(settings, Quirks::universe_sandbox(), 60.0);
    let k = crate::usim::create::known_body("Earth").expect("Earth's row");
    let earth = from_mass_and_radius("Earth", k.mass, k.radius, None, Some(288.0), &mut CreationRandom::new(12345)).unwrap();
    let start = earth.mass.value;
    let earth = w.add_body(earth).unwrap();
    let mut r = rock(ROCK_RADIUS, RockMix::Rock, true, Some(288.0)).unwrap();
    r.position.value = DVec3::new(k.radius + ROCK_RADIUS + 200_000.0, 0.0, 0.0);
    r.velocity.value = DVec3::new(-20_000.0, 0.0, 0.0);
    w.add_body(r).unwrap();
    let step = |w: &mut UsWorld, speed: f64| {
        w.step_frame(FrameInput {
            delta_time: 1.0 / 60.0,
            smooth_delta_time: 1.0 / 60.0,
            speed,
            budget: SubstepBudget::Unbudgeted,
            fps: 60.0,
            tick_count: 0,
        });
    };
    // The impact at 1 s a frame, then the rest of the day at a quarter hour a frame.
    let mut hottest = 0.0f32;
    while w.simulation().time_passed < 600.0 {
        step(&mut w, 60.0);
        hottest = hottest.max(w.body(earth).and_then(|b| b.temperature).map_or(0.0, |t| t.surface));
    }
    while w.simulation().time_passed < 86400.0 {
        step(&mut w, 54000.0);
    }
    let (mass, lost) = w.body(earth).map_or((0.0, f64::INFINITY), |b| (b.mass.value, b.composition.total_mass_lost));
    (start, mass, lost, hottest)
}

#[test]
fn a_gridless_earth_keeps_its_mass_unless_its_surface_temperature_is_trusted() {
    // B8, "A world without the surface map": the hit heats the gridless Earth's single-point surface to about 1e5 K.
    // Untrusted (the default) it loses nothing to its air's escape, so it keeps its mass but for what the fragments
    // carry off (it gains part of the rock); trusted, US's mass loss takes its air (5.08e18 kg, therm §8 C) and more.
    let (start, mass, lost, hottest) = earth_hit_by_a_rock(false);
    eprintln!("untrusted: {mass:e} kg of {start:e}, {lost:e} kg lost to the air's escape, {hottest} K at most");
    assert!(hottest > 5e4, "{hottest}");
    assert_eq!(lost, 0.0);
    assert!(mass > 0.99 * start, "{mass:e} of {start:e}");
    let (_, mass, lost, hottest) = earth_hit_by_a_rock(true);
    eprintln!("trusted: {mass:e} kg, {lost:e} kg lost to the air's escape, {hottest} K at most");
    assert!(lost > 5.0772e18, "{lost:e}");
}
