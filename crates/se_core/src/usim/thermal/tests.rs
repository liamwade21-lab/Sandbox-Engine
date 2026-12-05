//! `TemperatureSystem`'s tests (therm §8 A and the single-point path's edge cases).

use super::*;
use crate::usim::body::{Body, BodyKind};
use crate::usim::collide::ImpactEvent;
use crate::usim::config::{Settings, G_LITERAL};
use crate::usim::materials::DEGENERATE_MATTER;
use crate::usim::world::{Command, CommandBuffer, PairEntity};

/// US's behaviour.
fn us() -> Quirks {
    Quirks::universe_sandbox()
}

/// FR T1.9's fix alone.
fn fix() -> Quirks {
    Quirks { t1_9_t4_overflow: true, ..Quirks::universe_sandbox() }
}

fn rel(a: f64, b: f64) -> f64 {
    ((a - b) / b).abs()
}

fn bucket(material_id: i32, mass: f64) -> MaterialBucket {
    MaterialBucket { material_id, mass, ..Default::default() }
}

fn default_flags() -> HeatingFlags {
    HeatingFlags::new(&Settings::default())
}

#[test]
fn worked_example_a_earth_at_1_au() {
    // therm §8 A, port guide §4 step 8: full digits from `data/t09/worked_example.txt` and `data/v09/` (the same
    // numbers from two independent scripts, `tools/t09_worked_example.py`, `tools/v09_worked_example.py`).
    let (l_sun, d, r) = (3.846e26, 1.495978707e11, 6.371e6);
    let mut t = Temperature { surface: 287.0, ..Default::default() };
    // P7 writes this (therm §5.2's `RadiationJob`); set by hand.
    t.stellar_flux = (l_sun / (12.566370964050293 * (d * d))) as f32;
    assert_eq!(t.stellar_flux, 1367.5669f32);
    // An Earth: rock buckets make it a terrestrial planet, so the slab is 70 m of water.
    let buckets = [bucket(SILICATE, 5.972e24)];
    heat_capacity_job(&mut t, &buckets, 5.972e24, r, 5513.0, Some(&Polytrope::default()), G_LITERAL);
    assert_eq!(t.surface_heat_capacity, 2.926899e8f32);
    // User-owned emissivity 0.78, `AtmosphereLayersDatabase = 0` (N = 1), atmosphere mass > 0.
    let inputs = HeatingInputs {
        radius: r,
        albedo: 0.306,
        atmosphere: Some(AtmosphereInput { mass: 5e18, emissivity: 0.78, layers: 0 }),
        ..Default::default()
    };
    let delta = 3600.0;
    heating_job(&mut t, &inputs, [], &default_flags(), delta, &us());
    assert_eq!(t.emissivity_factor, 0.39f32);
    assert_eq!(t.star_power, 1.2102445846243954e+17);
    assert_eq!(t.cmb_power, 1595918715.8706403);
    assert_eq!(t.atmosphere_power, 7.652986658454134e+16);
    let a = std::f64::consts::PI * 4.0 * (r * r);
    assert_eq!(t.surface_heating_power() / a, 237.27286788906767, "q_in");
    // q_out is not stored: RadiatedPower = q_out · A.
    assert!(rel(t.radiated_power / a, 234.67732874005844) < 1e-15, "q_out");
    assert_eq!(t.radiated_power, 1.1970056775299768e+17);
    assert_eq!(t.equilibrium, 287.79028f32);
    assert_eq!(t.effective, 254.33644f32);
    assert_eq!(t.greenhouse_effect(), 33.453842f32);
    assert_eq!(t.heating_rate, 8.8675245e-09f32);
    single_point_temp_job(&mut t, delta, false, &us());
    assert_eq!(t.surface, 287.00003f32);
    // therm §5.5: the relaxation time C / (4 (1 - ef) σ T³) of example A, 2.835662307190187 years (v09).
    let tau = 2.926899e8f32 as f64 / (4.0 * (1.0f32 - 0.39f32) as f64 * STEFAN_BOLTZMANN * 287.0f64.powi(3));
    assert!(rel(tau / (365.25 * 86400.0), 2.835662307190187) < 1e-6);
}

#[test]
fn multi_layer_emissivity_factor_cases() {
    // therm §8 C: e = 0.2821667318461113, one layer → 0.14108336592305565 (`data/t09/worked_example.txt`).
    assert_eq!(multi_layer_emissivity_factor(0.2821667318461113, 1), 0.14108336592305565);
    // therm §5.5: N = 1 is e / 2; e = 1 is N / (N + 1); N < 1 counts as 1.
    assert_eq!(multi_layer_emissivity_factor(0.78, 0), 0.39);
    assert_eq!(multi_layer_emissivity_factor(1.0, 3), 0.75);
    assert_eq!(multi_layer_emissivity_factor(0.5, -4), 0.25);
}

#[test]
fn heat_capacity_by_body_type() {
    // therm §5.3. The spec prints only the Earth slab (2.926899e8, above) and the gas-giant floor; the other values
    // are the same formula evaluated with numpy f32 casts where the C# casts.
    let poly = Polytrope::default();
    // Gas giant with an unfilled polytrope: depth 0, so the 1e8 floor wins.
    let mut t = Temperature::default();
    heat_capacity_job(&mut t, &[bucket(HYDROGEN, 1.898e27)], 1.898e27, 6.9911e7, 1326.0, Some(&poly), G_LITERAL);
    assert_eq!(t.surface_heat_capacity, 100000000.0);
    // No polytrope: 1000 m of hydrogen at its liquid density 71.
    heat_capacity_job(&mut t, &[bucket(HYDROGEN, 1.898e27)], 1.898e27, 6.9911e7, 1326.0, None, G_LITERAL);
    assert_eq!(t.surface_heat_capacity, 1.0155536e9f32);
    // A filled polytrope: its atmosphere height and density, and its centre layer's temperature as the core.
    let filled = Polytrope {
        atmosphere_height: 1000.0,
        atmosphere_density: 71.0,
        layers: vec![crate::usim::materials::PolytropeLayer { temperature: 21000.0, ..Default::default() }],
        ..Default::default()
    };
    heat_capacity_job(&mut t, &[bucket(HYDROGEN, 1.898e27)], 1.898e27, 6.9911e7, 1326.0, Some(&filled), G_LITERAL);
    assert_eq!((t.surface_heat_capacity, t.core), (1.0155536e9f32, 21000.0));
    // A Sun: 1 % of its radius at its own density.
    heat_capacity_job(&mut t, &[bucket(HYDROGEN, 1.989e30)], 1.989e30, 6.957e8, 1408.0, None, G_LITERAL);
    assert_eq!(t.surface_heat_capacity, 1.4011e14f32);
    assert_eq!(t.core, core_temperature(6.957e8, 1408.0) as f32, "no layers: the planet formula");
    // A black hole (default branch): 10 m of silicate at its solid density.
    heat_capacity_job(&mut t, &[bucket(SILICATE, 1e30)], 1e30, 1.0e3, 1e20, None, G_LITERAL);
    assert_eq!(t.surface_heat_capacity, 4.0972508e7f32);
    // A small rock: a planetoid's water slab is no deeper than its radius.
    heat_capacity_job(&mut t, &[bucket(SILICATE, 1e13)], 1e13, 5.0, 3000.0, None, G_LITERAL);
    assert_eq!(t.surface_heat_capacity, 2.090642e7f32);
    // A user-owned heat capacity is left alone.
    t.user_owns_surface_heat_capacity = true;
    t.surface_heat_capacity = 7.0;
    heat_capacity_job(&mut t, &[bucket(SILICATE, 1e13)], 1e13, 5.0, 3000.0, None, G_LITERAL);
    assert_eq!(t.surface_heat_capacity, 7.0);
}

#[test]
fn specific_heat_and_core_of_an_earth() {
    // therm §5.3: the mass-weighted f32 specific heats (Fe 449.45831, Si 1248.90295 J/(kg K)), numpy f32.
    let m = 5.97219e24;
    let mut t = Temperature::default();
    let buckets = [bucket(crate::usim::materials::IRON, 0.325 * m), bucket(SILICATE, 0.675 * m)];
    heat_capacity_job(&mut t, &buckets, m, 6371010.0, 5513.0, Some(&Polytrope::default()), G_LITERAL);
    assert_eq!(t.specific_heat_capacity, 989.08344f32);
    // A terrestrial planet's core is the radius-density formula even with a polytrope.
    assert_eq!(t.core, core_temperature(6371010.0, 5513.0) as f32);
    // No mass: the 500 default. Degenerate Matter: NaN (kept).
    heat_capacity_job(&mut t, &[bucket(SILICATE, 0.0)], 1e13, 5.0, 3000.0, None, G_LITERAL);
    assert_eq!(t.specific_heat_capacity, 500.0);
    heat_capacity_job(&mut t, &[bucket(DEGENERATE_MATTER, 1e13)], 1e13, 5.0, 3000.0, None, G_LITERAL);
    assert!(t.specific_heat_capacity.is_nan());
}

#[test]
fn heating_rate_needs_heat_capacity_and_heating() {
    // therm §5.5, §7: no heat capacity, or heating off, gives HeatingRate 0; heating off pins Eq and Teff to T.
    let inputs = HeatingInputs { radius: 1e6, albedo: 0.3, ..Default::default() };
    let mut t = Temperature { surface: 300.0, stellar_flux: 1000.0, ..Default::default() };
    heating_job(&mut t, &inputs, [], &default_flags(), 60.0, &us());
    assert_eq!(t.heating_rate, 0.0);
    t.surface_heat_capacity = 1e6;
    heating_job(&mut t, &inputs, [], &HeatingFlags::new(&Settings { enable_heating: false, ..Settings::default() }), 60.0, &us());
    assert_eq!((t.heating_rate, t.equilibrium, t.effective), (0.0, 300.0, 300.0));
    assert_eq!((t.star_power, t.cmb_power, t.radiated_power), (0.0, 0.0, 0.0));
}

#[test]
fn impact_power_goes_to_the_primary_only() {
    // therm §5.5, port guide §6.1: ImpactPower = Σ 0.1 · EnergyPerStep / delta over the impacts whose primary is
    // the body; the secondary gets nothing; a paused frame gives 0.
    let mut w = UsWorld::new(Settings::default(), us(), 0.0);
    let mut ids = Vec::new();
    for radius in [6.371e6, 1e6] {
        let mut b = Body::new(BodyKind::Celestial);
        b.mass.value = 1e24;
        b.radius.value = radius;
        b.material_buckets = vec![bucket(SILICATE, 1e24)];
        b.temperature.as_mut().unwrap().needs_initialization = false;
        b.temperature.as_mut().unwrap().surface = 288.0;
        ids.push(w.add_body(b).unwrap());
    }
    w.try_init_bodies();
    let (primary, secondary) = (ids[0], ids[1]);
    for e in [8.4035e27, 1.5e26] {
        let event = ImpactEvent { primary: Some(primary), secondary: Some(secondary), energy_per_step: e, ..Default::default() };
        let pair = PairEntity { impact_event: Some(event), ..Default::default() };
        w.queue(CommandBuffer::CollisionEvents, Command::CreatePair(Box::new(pair)));
    }
    w.play_command_buffer(CommandBuffer::CollisionEvents);
    w.state.advance_time = 60.0;
    temperature_system(&mut w);
    let p = w.body(primary).unwrap().temperature.unwrap();
    assert_eq!(p.impact_power, 0.0 + 0.1 * 8.4035e27 / 60.0 + 0.1 * 1.5e26 / 60.0);
    assert_eq!(w.body(secondary).unwrap().temperature.unwrap().impact_power, 0.0);
    // The impact heat is in q_in and warms the primary.
    assert!(p.heating_rate > 0.0 && p.surface > 288.0, "{p:?}");
    w.state.advance_time = 0.0;
    temperature_system(&mut w);
    assert_eq!(w.body(primary).unwrap().temperature.unwrap().impact_power, 0.0);
}

/// A rock of 1 km with no heat input but the CMB, at 300 K.
fn lone_rock(quirks: Quirks) -> (UsWorld, BodyId) {
    let mut w = UsWorld::new(Settings::default(), quirks, 0.0);
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = 1e13;
    b.radius.value = 1000.0;
    b.material_buckets = vec![bucket(SILICATE, 1e13)];
    let t = b.temperature.as_mut().unwrap();
    t.needs_initialization = false;
    t.surface = 300.0;
    let id = w.add_body(b).unwrap();
    w.try_init_bodies();
    (w, id)
}

#[test]
fn cools_toward_the_cosmic_background_and_not_below() {
    // port guide §2 tier 3 ("bodies cool towards the cosmic background temperature", therm §5.5): Newton steps on
    // the concave q_in - σT⁴ never overshoot, and the 80 % clamp catches any that would.
    let (mut w, id) = lone_rock(us());
    w.state.advance_time = 1e13;
    let mut last = 300.0f32;
    for _ in 0..200 {
        temperature_system(&mut w);
        let t = w.body(id).unwrap().temperature.unwrap();
        assert!(t.surface <= last, "{} after {}", t.surface, last);
        assert!(t.surface >= t.equilibrium, "{} below {}", t.surface, t.equilibrium);
        last = t.surface;
    }
    let t = w.body(id).unwrap().temperature.unwrap();
    assert!((t.equilibrium as f64 - 2.72548).abs() < 1e-5, "{}", t.equilibrium);
    assert!(((t.surface - t.equilibrium) as f64) < 1e-5, "{}", t.surface);
}

#[test]
fn a_paused_frame_steps_nothing() {
    // therm §4, §7: the system runs while paused: the powers are rebuilt, `LaserPower` is used up, the step is 0.
    let (mut w, id) = lone_rock(us());
    w.state.advance_time = 0.0;
    w.body_mut(id).unwrap().temperature.as_mut().unwrap().laser_power = 1e12;
    temperature_system(&mut w);
    let t = w.body(id).unwrap().temperature.unwrap();
    assert_eq!(t.surface, 300.0);
    // The laser's 1e12 W is in this frame's q_in, so the rate is positive.
    assert!(t.heating_rate > 0.0 && t.cmb_power > 0.0, "the rate is still computed: {t:?}");
    assert_eq!(t.laser_power, 0.0, "kept: laser power is consumed by a paused frame");
    // Kept (therm §7): `NeedsInitialization` still resolves while paused, here to the CMB equilibrium.
    let t = w.body_mut(id).unwrap().temperature.as_mut().unwrap();
    t.needs_initialization = true;
    temperature_system(&mut w);
    let t = w.body(id).unwrap().temperature.unwrap();
    assert!(!t.needs_initialization);
    assert!((t.surface as f64 - 2.72548).abs() < 1e-5, "{}", t.surface);
}

/// FR T1.9's worked example (`tools/t22_t4.py`): a body of radius 1 m, water slab C = 2.93e8, ef = 0, the given
/// `q_in` (as laser power, no CMB), frames of `delta`. Returns frame 1's heating rate and T after each frame.
fn t4_run(t0: f32, q_in: f64, delta: f64, frames: usize, cooling: bool, quirks: &Quirks) -> (f32, Vec<f32>) {
    let s = Settings { cooling_enabled: cooling, cmb_heating: false, ..Settings::default() };
    let flags = HeatingFlags::new(&s);
    let inputs = HeatingInputs { radius: 1.0, ..Default::default() };
    let a = std::f64::consts::PI * 4.0;
    let mut t = Temperature { surface: t0, surface_heat_capacity: 2.93e8, ..Default::default() };
    let mut rate = None;
    let mut out = Vec::new();
    for _ in 0..frames {
        t.laser_power = q_in * a;
        heating_job(&mut t, &inputs, [], &flags, delta, quirks);
        rate.get_or_insert(t.heating_rate);
        single_point_temp_job(&mut t, delta, false, quirks);
        out.push(t.surface);
    }
    (rate.unwrap(), out)
}

/// `data/t22/t4.txt` prints 4 significant digits (`%.4g`).
fn assert_g4(got: &[f32], printed: &[f64]) {
    assert_eq!(got.len(), printed.len());
    for (&g, &p) in got.iter().zip(printed) {
        assert_eq!(format!("{:.3e}", g as f64), format!("{:.3e}", p), "{got:?} vs {printed:?}");
    }
}

#[test]
fn t1_9_t4_overflow_kept_and_fixed() {
    let sigma = STEFAN_BOLTZMANN;
    // Outcome (b): Eq 255 K far below. US: HR -inf, the 80 % drop each frame. Fix: the true implicit step.
    let (hr, ts) = t4_run(5e9, 240.0, 10.0, 6, true, &us());
    assert_eq!(hr, f32::NEG_INFINITY);
    assert_g4(&ts, &[1e9, 7.5e8, 5.625e8, 4.219e8, 3.164e8, 2.373e8]);
    let (hr, ts) = t4_run(5e9, 240.0, 10.0, 6, true, &fix());
    assert_g4(&[hr], &[-1.25e8]);
    assert_g4(&ts, &[3.75e9, 2.812e9, 2.109e9, 1.582e9, 1.187e9, 8.899e8]);
    // Outcome (a): 0.2 T < Eq = 3e9 K < T.
    let q = sigma * 3e9f64.powi(4);
    assert_g4(&t4_run(5e9, q, 10.0, 4, true, &us()).1, &[3.4e9, 3.065e9, 3.002e9, 3e9]);
    assert_g4(&t4_run(5e9, q, 10.0, 4, true, &fix()).1, &[3.912e9, 3.272e9, 3.032e9, 3.001e9]);
    // Eq = 6e9 K above T: US flips between T and 0.2 T every frame (FR's correction of therm §7).
    let q = sigma * 6e9f64.powi(4);
    assert_g4(&t4_run(5e9, q, 10.0, 4, true, &us()).1, &[1e9, 5e9, 1e9, 5e9]);
    assert_g4(&t4_run(5e9, q, 10.0, 4, true, &fix()).1, &[5.8e9, 5.96e9, 5.992e9, 5.998e9]);
    // Paused, and cooling off: US's T is NaN for good; the fix keeps it.
    assert!(t4_run(5e9, 240.0, 0.0, 2, true, &us()).1.iter().all(|t| t.is_nan()));
    assert_eq!(t4_run(5e9, 240.0, 0.0, 2, true, &fix()).1, vec![5e9, 5e9]);
    assert!(t4_run(5e9, 240.0, 10.0, 2, false, &us()).1.iter().all(|t| t.is_nan()));
    assert_eq!(t4_run(5e9, 240.0, 10.0, 2, false, &fix()).1, vec![5e9, 5e9]);
    // Below 4.29e9 K both are the same, bit for bit.
    let below = t4_run(4e9, 240.0, 10.0, 3, true, &us());
    assert_eq!(below, t4_run(4e9, 240.0, 10.0, 3, true, &fix()));
    assert_g4(&below.1, &[3e9, 2.25e9, 1.687e9]);
    // Above 6.98e12 K (T³ overflows too) US is NaN even running and cooling; the fix steps. Paused at 5e13 K the
    // fixed heating rate itself overflows f32: the fix's `delta > 0` guard keeps T.
    assert!(t4_run(1e13, 240.0, 10.0, 1, true, &us()).1[0].is_nan());
    let fixed = t4_run(1e13, 240.0, 10.0, 1, true, &fix()).1[0];
    assert!(fixed.is_finite() && fixed < 1e13 && fixed > 1e12, "{fixed}");
    let (hr, ts) = t4_run(5e13, 240.0, 0.0, 1, true, &fix());
    assert_eq!((hr, ts[0]), (f32::NEG_INFINITY, 5e13));
}

#[test]
fn star_snap_and_floor() {
    // therm §5.6: a step that would go below 0 K drops 80 % instead; a realistic star far from its equilibrium
    // with a tiny step jumps 80 % of the way (not when authored or paused).
    let mut t = Temperature { surface: 100.0, equilibrium: 0.0, heating_rate: -1.0, ..Default::default() };
    single_point_temp_job(&mut t, 1000.0, false, &us());
    assert_eq!(t.surface, 100.0 - 0.8 * 100.0);
    let star = Temperature { surface: 5000.0, equilibrium: 5772.0, heating_rate: 1e-6, ..Default::default() };
    let mut t = star;
    single_point_temp_job(&mut t, 10.0, true, &us());
    assert_eq!(t.surface, 5000.0 + 0.8f32 * 772.0);
    let mut t = Temperature { authored: true, ..star };
    single_point_temp_job(&mut t, 10.0, true, &us());
    assert_eq!(t.surface, 5000.0 + (1e-6f64 * 10.0) as f32);
    let mut t = star;
    single_point_temp_job(&mut t, 0.0, true, &us());
    assert_eq!(t.surface, 5000.0);
}

#[test]
fn needs_initialization_snaps_once() {
    // therm §5.5: luminosity first, then the brown dwarf, then q_in with max(1 - ef, 0.01); else it waits.
    let flags = default_flags();
    let base = Temperature { needs_initialization: true, surface: 50.0, ..Default::default() };
    let inputs = HeatingInputs { radius: 7e8, luminosity: Some(3.846e26), ..Default::default() };
    let mut t = base;
    heating_job(&mut t, &inputs, [], &flags, 0.0, &us());
    let a = std::f64::consts::PI * 4.0 * (7e8 * 7e8);
    assert_eq!(t.surface, (3.846e26 / (a * STEFAN_BOLTZMANN)).powf(0.25) as f32);
    assert!(!t.needs_initialization);
    let mut t = base;
    let bd = HeatingInputs { radius: 7e7, brown_dwarf_temperature: Some(1200.0), ..Default::default() };
    heating_job(&mut t, &bd, [], &flags, 0.0, &us());
    assert_eq!((t.surface, t.effective, t.needs_initialization), (1200.0, 1200.0, false));
    assert!(t.fusion_power > 0.0);
    // Nothing heats it (all sources off): it stays pending.
    let off = Settings { cmb_heating: false, ..Settings::default() };
    let mut t = base;
    heating_job(&mut t, &HeatingInputs { radius: 1.0, ..Default::default() }, [], &HeatingFlags::new(&off), 0.0, &us());
    assert!(t.needs_initialization && t.surface == 50.0);
}

#[test]
fn ram_pressure_power() {
    // therm §5.5: 0.5 · AblationMassLoss · |v - v_attractor|² · exp(-T / 500).
    let mut t = Temperature { surface: 1000.0, ..Default::default() };
    let inputs = HeatingInputs { radius: 10.0, ablation_mass_loss: 2.0, attractor_speed_sq: Some(1e8), ..Default::default() };
    heating_job(&mut t, &inputs, [], &default_flags(), 1.0, &us());
    assert_eq!(t.ram_pressure_power, 0.5 * 2.0 * 1e8 * (-1000.0f64 / 500.0).exp());
    let inputs = HeatingInputs { attractor_speed_sq: None, ..inputs };
    heating_job(&mut t, &inputs, [], &default_flags(), 1.0, &us());
    assert_eq!(t.ram_pressure_power, 0.0);
}

#[test]
fn a_grid_body_takes_its_readback_and_skips_the_single_point_step() {
    // therm §5.7: `TemperatureFromSurface` sets `Temperature.Surface` to the readback's mean; `SinglePointTempJob` is
    // `WithNone<Surface>`. The same rock cools toward the background without a readback (as above).
    let (mut w, id) = lone_rock(us());
    w.state.advance_time = 1e13;
    w.body_mut(id).unwrap().surface_readback = Some(1583.68);
    temperature_system(&mut w);
    let t = w.body(id).unwrap().temperature.unwrap();
    assert_eq!(t.surface, 1583.68);
    assert!(t.heating_rate < 0.0, "the heating job still runs: {t:?}");
    w.body_mut(id).unwrap().surface_readback = None;
    temperature_system(&mut w);
    assert!(w.body(id).unwrap().temperature.unwrap().surface < 1583.68);
}
