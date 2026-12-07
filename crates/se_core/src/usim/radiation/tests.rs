//! Star light (therm §5.2, §8 A; light-only-suns.md §8 A), its fixes (FR T3.1, T3.4), the GPU source list (STF
//! §5.1) and the light-only sun (light-only-suns.md §3.1, §5.2).

use glam::DVec3;

use super::{radiation_sources, radiation_system};
use crate::usim::body::{Body, BodyKind};
use crate::usim::config::Settings;
use crate::usim::create::{from_mass_and_radius, light_only_sun, CreationRandom, STAR_MASS_LINE};
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::ids::BodyId;
use crate::usim::quirks::Quirks;
use crate::usim::thermal::Temperature;
use crate::usim::world::{BodyEdit, UsWorld, UsimError};

/// therm §8 A and light-only-suns.md §8: the catalog Sun at 1 AU.
pub(crate) const SUN_LUMINOSITY: f64 = 3.846e26;
pub(crate) const AU: f64 = 1.495978707e11;
pub(crate) const SUN_MASS: f64 = 1.98847e30;
pub(crate) const SUN_RADIUS: f64 = 6.957e8;

/// Within half a unit of the printed value's last digit.
pub(crate) fn printed(actual: f64, printed: f64, last_digit: f64) {
    assert!((actual - printed).abs() <= 0.5 * last_digit, "{actual:e} vs the printed {printed:e}");
}

pub(crate) fn sun_at(position: DVec3) -> Body {
    light_only_sun(SUN_MASS, SUN_RADIUS, SUN_LUMINOSITY, 5772.0, position).unwrap()
}

/// therm §8 A's receiver: an Earth-like rock (no buckets needed for the flux).
fn rock(radius: f64, mass: f64) -> Body {
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = mass;
    b.radius.value = radius;
    b.temperature = Some(Temperature { surface: 287.0, authored: true, ..Default::default() });
    b
}

fn world(quirks: Quirks, bodies: Vec<Body>) -> (UsWorld, Vec<BodyId>) {
    let mut w = UsWorld::new(Settings::default(), quirks, 600.0);
    let ids = bodies.into_iter().map(|b| w.add_body(b).unwrap()).collect();
    w.try_init_bodies();
    (w, ids)
}

#[test]
fn stellar_flux_at_one_au() {
    // therm §8 A: `StellarFlux = (float)(L / (12.566370964050293 d²)) = 1367.5669 W/m²`.
    let (mut w, ids) = world(Quirks::universe_sandbox(), vec![sun_at(DVec3::new(AU, 0.0, 0.0)), rock(6.371e6, 5.972e24)]);
    radiation_system(&mut w);
    let t = w.body(ids[1]).unwrap().temperature.unwrap();
    printed(t.stellar_flux as f64, 1367.5669, 1e-4);
    // The sun receives nothing (it has no `Temperature` and is an emitter).
    assert!(w.body(ids[0]).unwrap().temperature.is_none());
}

#[test]
fn radiation_pressure_us_and_t3_1_fix() {
    // FR T3.1 worked example (tools/t22_radiation.py): Earth at 1 AU, F bug 1.8274e+09 N, fix 5.8169e+08 N; a fragment of
    // opacity 500 m²/kg: acceleration bug 7.1655e-03, fix 2.2809e-03 m/s².
    for (fix, earth, opaque) in [(false, 1.8274e9, 7.1655e-3), (true, 5.8169e8, 2.2809e-3)] {
        let quirks = Quirks { t3_1_radiation_pressure_pi: fix, ..Quirks::universe_sandbox() };
        let mut frag = rock(10.0, 1000.0);
        frag.composition.opacity = 500.0;
        let (mut w, ids) =
            world(quirks, vec![sun_at(DVec3::new(-AU, 0.0, 0.0)), rock(6.371e6, 5.972e24), frag]);
        radiation_system(&mut w);
        let f = w.body(ids[1]).unwrap().force.value;
        printed(f.x, earth, 1e5);
        assert_eq!((f.y, f.z), (0.0, 0.0), "pushed straight away from the sun");
        printed(w.body(ids[2]).unwrap().force.value.x / 1000.0, opaque, 1e-7);
    }
}

#[test]
fn paused_force_and_stale_flux_us_and_t3_4_fix() {
    // FR T3.4 worked example (tools/t22_radiation.py): an opacity-2000 fragment at 1 AU paused for 600 frames, then one
    // frame at 1x (1/60 s): Δv bug 2.8710e-01 m/s, fix (gate only) 4.7770e-04 m/s.
    for (fix, dv, digit) in [(false, 2.8710e-1, 1e-5), (true, 4.7770e-4, 1e-8)] {
        let quirks = Quirks { t3_4_radiation_paused: fix, ..Quirks::universe_sandbox() };
        let mut frag = rock(10.0, 1000.0);
        frag.composition.opacity = 2000.0;
        let (mut w, ids) = world(quirks, vec![sun_at(DVec3::new(-AU, 0.0, 0.0)), frag]);
        w.state.advance_time = 0.0;
        for _ in 0..600 {
            radiation_system(&mut w);
        }
        w.state.advance_time = 1.0 / 60.0;
        radiation_system(&mut w);
        // `ForceJob`: `v += F / m · AdvanceTime`.
        let b = w.body(ids[1]).unwrap();
        printed(b.force.value.x / b.mass.value / 60.0, dv, digit);
        // Stale flux: with the last emitter gone US keeps 1367.57 W/m², the fix falls to 0.
        w.remove_body(ids[0], crate::usim::ids::KillReason::Deletion).unwrap();
        crate::usim::world::destroy_entity_system(&mut w);
        crate::usim::world::pending_destruction_system(&mut w);
        radiation_system(&mut w);
        let flux = w.body(ids[1]).unwrap().temperature.unwrap().stellar_flux;
        if fix {
            assert_eq!(flux, 0.0);
        } else {
            printed(flux as f64, 1367.5669, 1e-4);
        }
    }
}

#[test]
fn gpu_sources_cutoff_and_fallback() {
    // STF §5.1: the cutoff `7.125634793166226E-08 · Tb⁴` with Tb = 2.72548 K; the Sun qualifies out to ~9.9e15 m
    // (light-only-suns.md §5.3).
    let (w, _) = world(
        Quirks::universe_sandbox(),
        vec![sun_at(DVec3::new(AU, 0.0, 0.0)), sun_at(DVec3::new(2e16, 0.0, 0.0)), rock(6.371e6, 5.972e24)],
    );
    let tb = 2.72548f64;
    let cutoff = 7.125634793166226E-08 * tb * tb * tb * tb;
    let list = radiation_sources(&w, &[DVec3::ZERO], cutoff);
    assert_eq!(list, vec![(DVec3::new(AU, 0.0, 0.0), SUN_LUMINOSITY)], "the far sun is below the cutoff");
    // Nothing bright enough: the nearest emitter alone.
    let far = radiation_sources(&w, &[DVec3::new(-1e17, 0.0, 0.0)], cutoff);
    assert_eq!(far, vec![(DVec3::new(AU, 0.0, 0.0), SUN_LUMINOSITY)]);
    assert!(radiation_sources(&w, &[], cutoff).is_empty(), "no surface body: nothing");
}

#[test]
fn light_only_sun_has_exactly_its_components() {
    let s = sun_at(DVec3::new(1.0, 2.0, 3.0));
    assert!(s.is_light_only_sun());
    assert_eq!(s.tags, crate::usim::body::Tags::RADIATION_SOURCE);
    assert_eq!(s.n_body_member.unwrap().safe_timestep, f64::MAX);
    assert!(s.attractor.is_none() && s.temperature.is_none() && s.atmosphere.is_none() && s.major_collider.is_none());
    assert!(s.tidal_effects.is_none() && s.deformation_state.is_none() && s.polytrope.is_none());
    assert!(s.material_buckets.is_empty() && s.expansivity.is_none() && s.mass_radius_density_target.is_none());
    assert_eq!(s.luminosity.unwrap().value, SUN_LUMINOSITY);
    // The edge: US's star line, finite values above 0.
    let refused = |m: f64, r: f64, l: f64, t: f64| light_only_sun(m, r, l, t, DVec3::ZERO).is_err();
    assert!(refused(STAR_MASS_LINE, 1.0, 1.0, 1.0), "at the line US takes the light away");
    assert!(light_only_sun(STAR_MASS_LINE * 1.0000001, 1.0, 1.0, 1.0, DVec3::ZERO).is_ok());
    assert!(refused(SUN_MASS, 0.0, 1.0, 1.0) && refused(SUN_MASS, 1.0, 0.0, 1.0) && refused(SUN_MASS, 1.0, 1.0, -1.0));
    assert!(refused(f64::NAN, 1.0, 1.0, 1.0) && refused(SUN_MASS, 1.0, f64::INFINITY, 1.0));
    assert!(light_only_sun(SUN_MASS, 1.0, 1.0, 1.0, DVec3::NAN).is_err());
}

fn step(w: &mut UsWorld, speed: f64) {
    w.step_frame(FrameInput {
        delta_time: 1.0 / 60.0,
        smooth_delta_time: 1.0 / 60.0,
        speed,
        budget: SubstepBudget::Unbudgeted,
        fps: 60.0,
        tick_count: 0,
    });
}

fn earth() -> Body {
    from_mass_and_radius("Earth", 5.97219e24, 6371000.0, None, Some(288.0), &mut CreationRandom::new(12345)).unwrap()
}

#[test]
fn light_only_sun_heats_and_never_changes_the_step() {
    // An Earth made by `create` and a rock 1e9 m from it, with and without a light-only sun 1 AU away.
    let run = |with_sun: bool| {
        let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 3600.0);
        let e = w.add_body(earth()).unwrap();
        let mut rock = crate::usim::create::rock(1000.0, crate::usim::create::RockMix::Rock, true, Some(280.0)).unwrap();
        rock.position.value = DVec3::new(0.0, 1e9, 0.0);
        w.add_body(rock).unwrap();
        if with_sun {
            w.add_body(sun_at(DVec3::new(AU, 0.0, 0.0))).unwrap();
        }
        let mut steps = Vec::new();
        for _ in 0..20 {
            step(&mut w, 3600.0);
            steps.push((w.state().step_count, w.state().lowest_safe_timestep, w.state().slowest_entity));
        }
        (w, e, steps)
    };
    let (w, e, steps) = run(true);
    let (bare, be, bare_steps) = run(false);
    // It never changes the safe step, the slowest body or the substeps.
    assert_eq!(steps, bare_steps);
    // It heats: therm §8 A's flux, and `StarPower = F π_f R² (1 − a)` with the catalog albedo 0.306.
    let earth_now = w.body(e).unwrap();
    let t = earth_now.temperature.unwrap();
    printed(t.stellar_flux as f64, 1367.5669, 1e-4);
    let r = earth_now.radius.value;
    let star_power = t.stellar_flux as f64 * 3.1415927410125732 * r * r * (1.0 - 0.30599999427795410);
    assert_eq!(t.star_power, star_power);
    assert_eq!(bare.body(be).unwrap().temperature.unwrap().star_power, 0.0);
}

#[test]
fn light_only_sun_pulls_and_hits_nothing() {
    // A rock at rest inside the sun's radius, 1e8 m from its centre: a star of that mass would pull it at 13 km/s²
    // and swallow it. Two frames of 1 s: the rock moves only by the light's push (a few µm/s²).
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 60.0);
    let mut probe = crate::usim::create::rock(1000.0, crate::usim::create::RockMix::Rock, true, Some(280.0)).unwrap();
    probe.position.value = DVec3::new(0.0, 1e8, 0.0);
    let p = w.add_body(probe).unwrap();
    let sun = w.add_body(sun_at(DVec3::ZERO)).unwrap();
    for _ in 0..4 {
        step(&mut w, 60.0);
    }
    let moved = (w.body(p).unwrap().position.value - DVec3::new(0.0, 1e8, 0.0)).length();
    assert!(moved < 1e-3, "{moved} m");
    assert_eq!(w.pairs().count(), 0);
    let s = w.body(sun).unwrap();
    assert_eq!(s.position.value, DVec3::ZERO);
    assert_eq!(s.n_body_member.unwrap().safe_timestep, f64::MAX);
    assert!(w.body(p).unwrap().temperature.unwrap().stellar_flux > 1e9, "it is lit");
}

#[test]
fn light_only_sun_position_edit() {
    let (mut w, ids) = world(Quirks::universe_sandbox(), vec![sun_at(DVec3::ZERO), rock(6.371e6, 5.972e24)]);
    let p = DVec3::new(AU, 1.0, -2.0);
    w.edit(ids[0], BodyEdit::LightOnlySunPosition(p)).unwrap();
    let s = w.body(ids[0]).unwrap();
    assert_eq!((s.position.value, s.position.previous_value), (p, p), "written at once");
    assert!(matches!(w.edit(ids[1], BodyEdit::LightOnlySunPosition(p)), Err(UsimError::Rejected(..))));
    assert_eq!(w.edit(ids[0], BodyEdit::LightOnlySunPosition(DVec3::NAN)), Err(UsimError::NotFinite("position")));
}

#[test]
fn light_only_sun_takes_no_other_edit() {
    // The review of 13caf05 (B8): every edit but its place and its light is refused, so nothing can move it below the
    // star line, resize it, set it moving or blow it up; `remove_body` still removes it.
    let (mut w, ids) = world(Quirks::universe_sandbox(), vec![sun_at(DVec3::ZERO), rock(6.371e6, 5.972e24)]);
    let sun = ids[0];
    let refused = [
        BodyEdit::TargetMass(1e20),
        BodyEdit::PhysicsMass(1e20),
        BodyEdit::Velocity(DVec3::X),
        BodyEdit::Position(DVec3::X),
        BodyEdit::Radius(1.0),
        BodyEdit::Density(1.0),
        BodyEdit::AngularVelocity(DVec3::X),
        BodyEdit::Rotation(glam::Quat::IDENTITY),
        BodyEdit::SurfaceSoftness(1.0),
        BodyEdit::Viscosity(1.0),
        BodyEdit::Cohesion(1.0),
        BodyEdit::SetBodyToExplode { explode_after_seconds: 0.0, explosion_velocity: -1.0 },
    ];
    for edit in refused {
        assert!(matches!(w.edit(sun, edit), Err(UsimError::Rejected(..))), "{edit:?}");
    }
    assert!(w.timed_explosions().is_empty());
    for _ in 0..3 {
        step(&mut w, 60.0);
    }
    let s = w.body(sun).expect("still there");
    assert_eq!((s.mass.value, s.position.value), (SUN_MASS, DVec3::ZERO));
    w.remove_body(sun, crate::usim::ids::KillReason::Deletion).unwrap();
    step(&mut w, 60.0);
    assert!(w.body(sun).is_none());
}

#[test]
fn light_only_sun_light_edit() {
    let (mut w, ids) = world(Quirks::universe_sandbox(), vec![sun_at(DVec3::ZERO), rock(6.371e6, 5.972e24)]);
    let light = |luminosity_w, temperature_k| BodyEdit::LightOnlySunLight { luminosity_w, temperature_k };
    w.edit(ids[0], light(1e27, 9000.0)).unwrap();
    assert_eq!(w.body(ids[0]).unwrap().luminosity.unwrap().value, 1e27, "written at once");
    assert!(matches!(w.edit(ids[1], light(1e27, 9000.0)), Err(UsimError::Rejected(..))), "not a light-only sun");
    assert!(matches!(w.edit(ids[0], light(0.0, 9000.0)), Err(UsimError::Rejected(..))));
    assert!(matches!(w.edit(ids[0], light(1e27, -1.0)), Err(UsimError::Rejected(..))));
    assert_eq!(w.edit(ids[0], light(f64::NAN, 9000.0)), Err(UsimError::NotFinite("luminosity")));
    assert_eq!(w.edit(ids[0], light(1e27, f64::INFINITY)), Err(UsimError::NotFinite("temperature")));
    assert_eq!(w.body(ids[0]).unwrap().luminosity.unwrap().value, 1e27);
}

/// A lone Earth made by `create` (its catalog row: 288 K, albedo 0.306, its own air), with or without a light-only Sun
/// 1 AU away, run for a simulated year at `speed`: (start, end, its equilibrium, the coldest and warmest it was).
fn earth_for_a_year(speed: f64, with_sun: bool) -> (f32, f32, f32, f32, f32) {
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), speed);
    let e = w.add_body(earth()).unwrap();
    if with_sun {
        w.add_body(sun_at(DVec3::new(AU, 0.0, 0.0))).unwrap();
    }
    let start = w.body(e).unwrap().temperature.unwrap().surface;
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    while w.simulation().time_passed < 365.25 * 86400.0 {
        step(&mut w, speed);
        let t = w.body(e).unwrap().temperature.unwrap().surface;
        assert!(t.is_finite());
        (lo, hi) = (lo.min(t), hi.max(t));
    }
    // No volatile fragment from a quiet Earth (the claim of the game's `SolarSystemVolatilizationTest`).
    assert_eq!(w.bodies().count(), 1 + with_sun as usize);
    let t = w.body(e).unwrap().temperature.unwrap();
    (start, t.surface, t.equilibrium, lo, hi)
}

#[test]
fn a_lone_earth_warms_towards_its_equilibrium_and_cools_without_the_sun() {
    // therm §5.5: `Equilibrium = (q_in / ((1 − ef) σ))^¼` with q_in the absorbed light (therm §8 A: 1367.5669 W/m²,
    // albedo 0.306) and the CMB, ef the greenhouse of the Earth's own air (therm §5.10); the slab relaxes over
    // `C / (4 (1 − ef) σ T³)` (2.8 years at 287 K, therm §5.5), so a year moves it about 30 % of the way and never past
    // it. Measured: equilibrium 287.35 K (therm §8 A's 287.79 K is for the catalog's user-owned emissivity 0.78; the
    // simulated air of a made Earth gives a little less), 288 → 287.83 K in a year at 1e6 and 1e7 s/s; without the Sun
    // 288 → 260.1 K, its equilibrium the CMB's 2.73 K.
    for speed in [1e5, 1e6, 1e7] {
        let (start, end, eq, lo, hi) = earth_for_a_year(speed, true);
        eprintln!("with the Sun at {speed} s/s: {start} K -> {end} K (equilibrium {eq} K, range {lo}-{hi})");
        if speed == 1e5 {
            // quirk kept (light-only-suns.md §7): a frame's step (9e-6 K at 1,667 s) is under half an f32 step at 288 K
            // (1.5e-5 K) and is lost every frame: at this speed the temperature, an f32, never moves.
            assert_eq!(end, start);
        } else {
            assert!((end - eq).abs() < (start - eq).abs(), "{start} -> {end} against {eq}");
        }
        assert!(lo >= start.min(eq) - 0.01 && hi <= start.max(eq) + 0.01, "it never overshoots");
        let (start, end, eq, _, _) = earth_for_a_year(speed, false);
        eprintln!("without it at {speed} s/s: {start} K -> {end} K (equilibrium {eq} K)");
        assert!(end < start - 1.0 && eq < 5.0, "it cools towards the CMB's {eq} K");
    }
}
