//! Tests of fragmentation: the worked examples of frag §8 (oracle `data/t04/worked_examples.txt`, from
//! `tools/t04_rng.py`), FR's worked examples for the switches (T1.6 `data/t22/totalfrag.txt`, T1.10
//! `data/t22/startenergy.txt`, N1b), the budget, the edge cases, and whole frames (`tests/scenes.rs`).

use glam::{DVec3, Quat, Vec3};

use super::impact::{impact_fragmentation_job, Source};
use super::total::{total_fragmentation_job, Parent};
use super::*;
use crate::usim::body::{Body, BodyKind, BudgetContext, Tags};
use crate::usim::maths::sphere_volume;
use crate::usim::collide::{CollisionPair, ImpactEvent, ImpactState};
use crate::usim::config::Settings;
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::materials::{bucket_mass_sum, MaterialBucket, IRON, SILICATE};
use crate::usim::particles::{particle_lifetime_system, ParticleComponent};
use crate::usim::quirks::Quirks;
use crate::usim::report::{ParticleDeath, ReportEvent};
use crate::usim::rng::{job_rng, Random};
use crate::usim::world::{Command, CommandBuffer, PairEntity, UsWorld};

mod scenes;

fn world(quirks: Quirks) -> UsWorld {
    UsWorld::new(Settings::default(), quirks, 600.0)
}

fn assert_rel(actual: f64, expected: f64, rel: f64, what: &str) {
    let err = ((actual - expected) / expected).abs();
    assert!(err <= rel, "{what}: {actual:e} vs {expected:e} (rel {err:e})");
}

/// A live celestial with one silicate bucket holding its mass (fragments need something to take).
fn add_planet(w: &mut UsWorld, mass: f64, radius: f64, density: f64, position: DVec3, velocity: DVec3) -> BodyId {
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = mass;
    b.radius.value = radius;
    b.density.value = density;
    b.position.value = position;
    b.velocity.value = velocity;
    b.material_buckets = vec![MaterialBucket { material_id: SILICATE, mass, ..Default::default() }];
    let id = w.add_body(b).unwrap();
    w.try_init_bodies();
    id
}

// ---- The budget (frag §5.11) -------------------------------------------------------------------------------------------

#[test]
fn budget_follows_the_frame_rate() {
    // frag §5.11, §6: Reduction = clamp(FPS / 60); MaxNonAttracting = 2048 × it; GetMax runs from 2048 (s = 0) to
    // 2048 / 6 = 341.3 (s ≥ 1).
    // A frame rate that is not finite or not above 0 keeps the last good one (60 before any: `FPSCounter.FPS`'s start).
    let mut w = world(Quirks::universe_sandbox());
    for (fps, reduction) in [
        (0.0f32, 1.0),
        (60.0, 1.0),
        (30.0, 0.5),
        (0.0, 0.5),
        (f32::NAN, 0.5),
        (-5.0, 0.5),
        (f32::INFINITY, 0.5),
        (120.0, 1.0),
    ] {
        w.frame.fps = fps;
        update_budget_system(&mut w);
        assert_eq!(w.budget.reduction, reduction, "fps {fps}");
        assert_eq!(w.budget.max_non_attracting, 2048.0 * reduction);
        assert_eq!(w.budget.max_attracting, 64.0 * reduction);
    }
    // The golden captures' 2047.99988 (runtime-findings §1): an FPS one f32 step below 60.
    w.frame.fps = 59.999996;
    update_budget_system(&mut w);
    assert_eq!(w.budget.max_non_attracting, 2048.0 * 0.99999994f32 as f64);
    // Reduction off, or a target below 1: no reduction.
    w.settings.budget_enable_reduction = false;
    w.frame.fps = 10.0;
    update_budget_system(&mut w);
    assert_eq!(w.budget.reduction, 1.0);
    w.settings.budget_enable_reduction = true;
    w.settings.budget_target_fps = 0.5;
    update_budget_system(&mut w);
    assert_eq!(w.budget.reduction, 1.0);

    let mut b = Budget { max_non_attracting: 2048.0, smooth_budget_non_attracting: 0.0, ..Budget::default() };
    assert_eq!(b.max(BudgetContext::CollisionFragmentation), 2048.0);
    b.smooth_budget_non_attracting = 1.0;
    assert_eq!(b.max(BudgetContext::CollisionFragmentation), 2048.0f32 / 6.0);
    b.counts[1] = 300;
    assert_eq!(b.budget(BudgetContext::CollisionFragmentation), 300.0 / (2048.0f32 / 6.0));
    b.max_non_attracting = 0.0;
    assert_eq!(b.max(BudgetContext::CollisionFragmentation), 0.0, "budget 0");
    assert_eq!(b.budget(BudgetContext::CollisionFragmentation), 0.0);
}

#[test]
fn budget_counts_and_smoothing() {
    // `Simulation.NonAttracting` counts Attracted bodies without Attractor; the managed bodies count per BudgetType
    // (celestials in RingsAndBelts); the fill eases 2 % a frame once it is non-zero. With MaxNonAttracting 0 the fill
    // is NaN (no non-attracting body) and stays so: kept, and nothing panics.
    let mut w = world(Quirks::universe_sandbox());
    w.frame.fps = 60.0;
    add_planet(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO);
    let mut frag = Body::new(BodyKind::Fragment);
    frag.managed = Some(Box::new(crate::usim::body::ManagedBody {
        time_step_scalar: 100.0,
        budget_type: BudgetContext::CollisionFragmentation,
        particle: Some(ParticleComponent::default()),
        surface_grid: Default::default(),
        is_ghost: false,
        celestial_star: Default::default(),
    }));
    w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(frag)));
    w.play_command_buffer(CommandBuffer::Fragmentation);
    update_budget_system(&mut w);
    assert_eq!(w.budget.non_attracting, 1);
    assert_eq!(w.budget.counts, [1, 1, 0, 0, 0, 0]);
    let first = 1.0f32 / 2048.0;
    assert_eq!(w.budget.smooth_budget_non_attracting, first);
    update_budget_system(&mut w);
    assert_eq!(w.budget.smooth_budget_non_attracting, first * 0.02 + first * (1.0 - 0.02));

    let mut empty = world(Quirks::universe_sandbox());
    empty.settings.max_non_attracting = 0;
    update_budget_system(&mut empty);
    assert!(empty.budget.smooth_budget_non_attracting.is_nan(), "0 / 0, as US");
    assert_eq!(empty.budget.budget(BudgetContext::CollisionFragmentation), 0.0, "GetMax is 0 first");
}

// ---- Impact (frag §5.1-§5.3, §8) ---------------------------------------------------------------------------------------

#[test]
fn impact_worked_example_setup() {
    // frag §8 "Impact setup": Earth (5.972e24 kg, 6.371e6 m) hit by a 1e20 kg rock (2e5 m) at 20 km/s, quality High:
    // what `CreateImpactJob` gives fragmentation (data/t04/worked_examples.txt).
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 10.0;
    let t = 1.0;
    let p = add_planet(&mut w, 5.972e24 + t, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO);
    let rho2 = 1e20 / sphere_volume(2e5);
    let s = add_planet(&mut w, 1e20 - t, 2e5, rho2, DVec3::new(6.5e6, 0.0, 0.0), DVec3::new(-2.0e4, 0.0, 0.0));
    let pair = CollisionPair {
        primary: Some(p),
        secondary: Some(s),
        transferred_mass: t,
        impact_normal: Vec3::X,
        ..Default::default()
    };
    w.queue(CommandBuffer::CollisionEvents, Command::CreatePair(Box::new(PairEntity { pair, ..Default::default() })));
    w.play_command_buffer(CommandBuffer::CollisionEvents);
    crate::usim::collide::collision_events_system(&mut w);
    w.play_command_buffer(CommandBuffer::CollisionEvents);
    let pe = w.pairs().next().unwrap().1.clone();
    let i = pe.impact_event.unwrap();
    let f = pe.impact_fragmentation_event.unwrap();
    assert_rel(i.average_speed, 20700.70159, 1e-9, "AverageSpeed");
    assert_rel(i.estimated_total_energy, 2.142595231e28, 1e-9, "EstimatedTotalEnergy");
    assert_rel(i.shockwave_speed, 16560.56127, 1e-9, "ShockwaveSpeed");
    assert_rel(i.initial_ejection_velocity, 2266.808323, 1e-9, "InitialEjectionVelocity");
    assert_eq!(i.minimal_ejection_velocity, 2000.0);
    assert_rel(f.estimated_total_fragment_volume, 1.813778933e16, 1e-9, "Vtot");
    assert_rel(f.fragment_volume_range.min_volume, 8.85634e11, 1.5e-6, "min volume");
    assert_rel(f.fragment_volume_range.max_volume, 3.45397e13, 1.5e-6, "max volume");
    assert_eq!((f.available_fragment_volume, f.next_fragment_volume), (0.0, 0.0));
}

/// frag §8 "One impact fragment": the primary at the origin, identity rotation, no spin, at rest.
fn worked_example_primary() -> Source {
    Source {
        id: BodyId { index: 1, version: 1 },
        position: DVec3::ZERO,
        velocity: DVec3::ZERO,
        rotation: Quat::IDENTITY,
        angular_velocity: DVec3::ZERO,
        mass: 5.972e24,
        transferred_mass: 0.0,
        radius: 6.371e6,
        density: 5514.0,
        surface_temperature: 288.0,
    }
}

fn worked_example_event() -> (ImpactEvent, ImpactFragmentationEvent) {
    let impact = ImpactEvent {
        primary: Some(BodyId { index: 1, version: 1 }),
        secondary: Some(BodyId { index: 2, version: 1 }),
        state: ImpactState::PureExpansion,
        opening_angle: 0.2,
        intersection_ring_radius: 0.0,
        ejection_velocity: 3000.0,
        shockwave_speed: 16000.0,
        body_normal_initial: Vec3::Y,
        ..Default::default()
    };
    let range = FragmentVolumeRange { total_volume: 0.0, min_volume: 1.0e9, max_volume: 3.0e10, exponent: 0.0 };
    let f = ImpactFragmentationEvent { fragment_volume_range: range, available_fragment_volume: 2.0e10, ..Default::default() };
    (impact, f)
}

#[test]
fn impact_worked_example_one_fragment() {
    // frag §8: seed (Index 12, Version 1, Ticks 1000), PureExpansion, opening 0.2, EjectionVelocity 3000, shock 16000,
    // Delta 60, normal +Y, range [1e9, 3e10]. The budget holds one fragment (2e10 m³).
    let (impact, mut f) = worked_example_event();
    let mut rnd = job_rng(12, 1, 1000, false);
    let q = Quirks::universe_sandbox();
    let out = impact_fragmentation_job(&impact, &mut f, Some(&worked_example_primary()), None, 60.0, &mut rnd, &q);
    assert_eq!(out.len(), 1);
    let fr = out[0];
    let expect3 = |v: DVec3, e: [f64; 3], what: &str| {
        for k in 0..3 {
            assert_rel(v[k], e[k], 1e-12, what);
        }
    };
    expect3(fr.position, [-456777.87529047934, 6130912.803394186, -1662159.587695933], "position");
    expect3(fr.velocity, [-1422.3083251853047, 2219.989728838563, -5175.60842425455], "velocity");
    expect3(fr.angular_velocity, [-0.0003237431819531708, -0.0006344903565755147, -0.0003326383398266892], "spin");
    assert_rel(fr.mass, 90003612328254.88, 1e-14, "mass");
    assert_rel(fr.density, 5482.466378580273, 1e-14, "density");
    assert_rel(fr.radius, 1576.6372557504387, 1e-14, "radius");
    assert_eq!(fr.temperature as f32, 2474.088134765625, "surface temperature (f32)");
    let rot = [-0.847920835018158, -0.38024741411209106, -0.013966305181384087, 0.3691166639328003];
    for (k, e) in rot.into_iter().enumerate() {
        assert!((fr.rotation.to_array()[k] as f64 - e).abs() < 1e-6, "rotation {k}");
    }
    assert_rel(f.next_fragment_volume, 11815429325.433811, 1e-14, "next volume");
    assert_rel(f.available_fragment_volume, 2.0e10 - 16322744346.799942, 1e-12, "budget left");
    assert_eq!((fr.origin, fr.origin_kind, fr.budget), (worked_example_primary().id, BodyOrigin::ImpactFragmentation, BudgetContext::CollisionFragmentation));
    assert_eq!(fr.mask, [impact.primary, impact.secondary]);
    assert_eq!(fr.max_speed, fr.velocity.length() as f32, "vcom = 0");
    // The fragment body: frag §3's archetype.
    let b = fragment_body(&fr, &q);
    assert_eq!(b.tags, Tags::ATTRACTED | Tags::CAN_COLLIDE | Tags::HERMITE_4TH_ORDER);
    assert!(b.attractor.is_none() && b.major_collider.is_none() && b.managed.is_none());
    assert_eq!(b.n_body_member.unwrap().timestep_scalar, f64::MAX);
    assert_eq!(b.temperature.unwrap().surface, 2474.088134765625);
    assert_eq!(b.expansivity.unwrap().gas_temperature, 2474.088134765625);
    assert_eq!(b.composition.softness, 1.0);
    assert_eq!(b.instantiate_fragment.unwrap().mass, fr.mass);
    assert_eq!(b.collision_mask.as_deref(), Some(&[impact.primary.unwrap(), impact.secondary.unwrap()][..]));
}

#[test]
fn impact_budget_carries_over_and_edge_cases() {
    // The pre-drawn next volume is a debt: below it nothing spawns and the budget waits (frag §5.3).
    let q = Quirks::universe_sandbox();
    let (impact, mut f) = worked_example_event();
    f.available_fragment_volume = 1.0e9;
    let mut rnd = job_rng(12, 1, 1000, false);
    assert!(impact_fragmentation_job(&impact, &mut f, Some(&worked_example_primary()), None, 60.0, &mut rnd, &q).is_empty());
    assert_eq!(f.next_fragment_volume, 16322744346.799942);
    assert_eq!(f.available_fragment_volume, 1.0e9);
    // A primary drained to zero mass, or gone: nothing.
    let (impact, mut f) = worked_example_event();
    let drained = Source { mass: 0.0, ..worked_example_primary() };
    assert!(impact_fragmentation_job(&impact, &mut f, Some(&drained), None, 60.0, &mut Random::new(5), &q).is_empty());
    assert!(impact_fragmentation_job(&impact, &mut f, None, None, 60.0, &mut Random::new(5), &q).is_empty());
    // `MaxFragmentCount` 0 (FR T1.5, switch off): an infinite range, a NaN volume, no fragments, no panic.
    let (impact, mut f) = worked_example_event();
    f.fragment_volume_range = crate::usim::collide::equations::fragment_distribution(1.0e16, 0);
    f.available_fragment_volume = 1.0e20;
    assert!(impact_fragmentation_job(&impact, &mut f, Some(&worked_example_primary()), None, 60.0, &mut Random::new(5), &q).is_empty());
    assert!(f.next_fragment_volume.is_nan());
    // A range that is not above 0 would make US spin for ever: the port stops.
    let (impact, mut f) = worked_example_event();
    f.fragment_volume_range = FragmentVolumeRange { min_volume: -1.0, max_volume: -1.0, ..Default::default() };
    assert!(impact_fragmentation_job(&impact, &mut f, Some(&worked_example_primary()), None, 60.0, &mut Random::new(5), &q).is_empty());
    // Still intersecting with no secondary left (frag §7): the jet context's angle is finite, fragments are finite.
    let (mut impact, mut f) = worked_example_event();
    impact.state = ImpactState::Intersecting;
    impact.opening_angle = 0.0;
    impact.intersection_ring_center = DVec3::new(0.0, 6.371e6, 0.0);
    impact.intersection_ring_radius = 1.0e5;
    let out = impact_fragmentation_job(&impact, &mut f, Some(&worked_example_primary()), None, 60.0, &mut Random::new(5), &q);
    assert!(!out.is_empty() && out.iter().all(|fr| fr.position.is_finite() && fr.velocity.is_finite()));
}

/// The worked example with a secondary the size of the Moon, so the secondary's crater context is open.
fn n1b_case(quirks: Quirks, secondary_surface_temperature: f32) -> Vec<NewFragment> {
    let (mut impact, mut f) = worked_example_event();
    impact.opening_angle = 0.5;
    f.available_fragment_volume = 1.0e13;
    let p = worked_example_primary();
    let s = Source {
        id: BodyId { index: 2, version: 1 },
        position: DVec3::new(0.0, 8.0e6, 0.0),
        velocity: DVec3::ZERO,
        rotation: Quat::IDENTITY,
        angular_velocity: DVec3::ZERO,
        // Half swallowed already: the original mass is mass + transferredMass.
        mass: 3.673e22,
        transferred_mass: 3.673e22,
        radius: 1.7375e6,
        density: 3344.0,
        surface_temperature: secondary_surface_temperature,
    };
    let mut rnd = job_rng(12, 1, 1000, false);
    impact_fragmentation_job(&impact, &mut f, Some(&p), Some(&s), 60.0, &mut rnd, &quirks)
}

#[test]
fn n1b_secondary_fragments_use_the_secondary_density_and_temperature() {
    // FR §7 N1b: US gives a fragment from the secondary the primary's density (and so its mass) and surface
    // temperature; with the fix (N1's switch) it uses `(m_s + transferredMass_s) / Sphere.Volume(r_s)` for the mass,
    // density and radius, and the secondary's own surface temperature. `FragmentTemperature` keeps the primary's
    // density (`value4`) in FR's code: with both surfaces at 288 K the fixed temperatures are US's exactly. The draws
    // are the same, so the runs pick the same contexts.
    let fix = Quirks { n1_primary_by_mass: true, ..Quirks::universe_sandbox() };
    let us = n1b_case(Quirks::universe_sandbox(), 100.0);
    let fixed = n1b_case(fix, 100.0);
    let same_surface = n1b_case(fix, 288.0);
    assert_eq!(us.len(), fixed.len());
    let secondary = BodyId { index: 2, version: 1 };
    let rho_s = (3.673e22 + 3.673e22) / sphere_volume(1.7375e6);
    let mut seen = 0;
    for ((a, b), c) in us.iter().zip(&fixed).zip(&same_surface) {
        assert_eq!(a.origin, b.origin);
        if a.origin == secondary {
            seen += 1;
            // Same volume: the mass scales with the density used.
            assert_rel(b.mass / a.mass, rho_s / 5514.0, 1e-12, "mass ratio");
            assert_rel(b.density / a.density, rho_s / 5514.0, 1e-12, "density ratio");
            assert!(b.temperature < a.temperature, "the secondary's 100 K surface instead of 288 K");
            assert_eq!(c.temperature, a.temperature, "the density term is the primary's");
        } else {
            assert_eq!(a, b, "the primary's fragments are untouched");
        }
    }
    assert!(seen > 0, "some fragments came from the secondary");
}

// ---- Total fragmentation (frag §5.5, §8) -------------------------------------------------------------------------------

fn moon(budget_factor: f64) -> Parent {
    Parent {
        id: BodyId { index: 3, version: 1 },
        position: DVec3::ZERO,
        velocity: DVec3::ZERO,
        rotation: Quat::IDENTITY,
        angular_velocity: DVec3::ZERO,
        mass: 7.342e22,
        radius: 1.7374e6,
        density: 3344.0,
        core_temperature: 1600.0,
        surface_temperature: 250.0,
        explosion_speed: 0.0,
        budget_factor,
    }
}

/// data/t04/worked_examples.txt: the Moon's 10 fragments (mass, density, radius).
const MOON_FRAGMENTS: [(f64, f64, f64); 10] = [
    (1.4684e+22, 2508.0, 1118088.236),
    (1.322294198e+22, 2508.0, 1079702.193),
    (1.176188396e+22, 2508.0, 1038373.469),
    (1.030082583e+22, 2508.0, 993463.6184),
    (8.839767913e+21, 2508.0, 944078.7894),
    (7.37871e+21, 2508.0, 888903.8083),
    (5.917651652e+21, 125.4, 2241752.951),
    (4.456594174e+21, 125.4, 2039571.716),
    (2.995535826e+21, 125.4, 1786608.753),
    (1.534478348e+21, 125.4, 1429524.292),
];

#[test]
fn total_worked_example_moon() {
    // frag §8: the Moon swallowed by a black hole: BudgetFactor 0 → n = 10, density 0.75 × 3344 = 2508, gas (×0.05)
    // from i = 6, Σ = 1.1045 M.
    let q = Quirks::universe_sandbox();
    let out = total_fragmentation_job(&moon(0.0), 1536, &mut job_rng(3, 1, 7, false), &q);
    assert_eq!(out.len(), 10);
    for (fr, &(m, d, r)) in out.iter().zip(&MOON_FRAGMENTS) {
        assert_rel(fr.mass, m, 1e-9, "mass");
        assert_rel(fr.density, d, 1e-12, "density");
        assert_rel(fr.radius, r, 1e-9, "radius");
        assert!(fr.position.length() < 1.7374e6, "inside the body");
        assert_eq!((fr.origin_kind, fr.budget, fr.softness), (BodyOrigin::SelfFragmentation, BudgetContext::ExplosionFragmentation, 0.0));
        assert_eq!(fr.mask, [Some(BodyId { index: 3, version: 1 }), None]);
        assert_eq!(fr.angular_velocity, DVec3::ZERO);
    }
    let sum: f64 = out.iter().map(|f| f.mass).sum();
    assert_rel(sum, 8.109238967e22, 1e-9, "Σ");
    assert_rel(sum / 7.342e22, 1.104500, 1e-6, "Σ / M (printed to 7 digits)");
    // BudgetFactor 1 (the deformation trigger, or N4's fix): 0.75 × 2048 = 1536 fragments, Σ = 1.005648 M.
    let out = total_fragmentation_job(&moon(1.0), 1536, &mut job_rng(3, 1, 7, false), &q);
    assert_eq!(out.len(), 1536);
    assert_rel(out.iter().map(|f| f.mass).sum::<f64>() / 7.342e22, 1.005648, 1e-6, "Σ / M, n 1536");
    // A NaN BudgetFactor casts to int.MinValue: the floor of 10.
    assert_eq!(total_fragmentation_job(&moon(f64::NAN), 1536, &mut job_rng(3, 1, 7, false), &q).len(), 10);
}

#[test]
fn t1_6_total_fragmentation_masses_add_up_to_m() {
    // FR T1.6 (data/t22/totalfrag.txt): the fix scales every request by 0.90538706 for n = 10, so Σ = M; positions
    // come from the same draws (only the radius term moves them); the switch off is US's 1.1045 M.
    let on = Quirks { t1_6_total_fragmentation_mass_sum: true, ..Quirks::universe_sandbox() };
    let off = total_fragmentation_job(&moon(0.0), 1536, &mut job_rng(3, 1, 7, false), &Quirks::universe_sandbox());
    let fixed = total_fragmentation_job(&moon(0.0), 1536, &mut job_rng(3, 1, 7, false), &on);
    let sum: f64 = fixed.iter().map(|f| f.mass).sum();
    assert_rel(sum, 7.342e22, 1e-15, "Σ = M");
    for (a, b) in off.iter().zip(&fixed) {
        assert_rel(b.mass / a.mass, 0.90538706, 1e-8, "scale");
        assert_rel(b.radius / a.radius, 0.967412, 1e-6, "radius factor");
        assert_eq!(a.rotation, b.rotation, "no extra draws");
    }
    assert_rel(fixed[0].mass, 1.3295e22, 1e-4, "largest");
    assert_rel(fixed[9].mass, 1.3893e21, 1e-4, "smallest");
    // A massless body: zero requests, no 0/0.
    let empty = total_fragmentation_job(&Parent { mass: 0.0, ..moon(0.0) }, 1536, &mut job_rng(3, 1, 7, false), &on);
    assert!(empty.iter().all(|f| f.mass == 0.0));
}

/// A world with the Moon carrying `TotalFragmentation` (black-hole trigger, BudgetFactor 0) and buckets summing to M.
fn moon_world(quirks: Quirks) -> (UsWorld, BodyId) {
    let mut w = world(quirks);
    w.state.advance_time = 10.0;
    let id = add_planet(&mut w, 7.342e22, 1.7374e6, 3344.0, DVec3::ZERO, DVec3::ZERO);
    let b = w.body_mut(id).unwrap();
    b.material_buckets = vec![
        MaterialBucket { material_id: SILICATE, mass: 6.0e22, ..Default::default() },
        MaterialBucket { material_id: IRON, mass: 7.342e22 - 6.0e22, ..Default::default() },
    ];
    b.total_fragmentation = Some(TotalFragmentation::default());
    (w, id)
}

fn break_up(w: &mut UsWorld) -> Vec<BodyId> {
    total_fragmentation_system(w);
    w.play_command_buffer(CommandBuffer::Fragmentation);
    let ids: Vec<BodyId> = w.bodies().filter(|(_, b)| b.fragment_info.is_some()).map(|(id, _)| id).collect();
    instantiate_fragment_system(w);
    ids
}

#[test]
fn total_break_up_drains_the_buckets_in_creation_order() {
    // frag §5.6, §7, §8: fragments i = 0..6 take their full masses (cumulative 7.2106e22), i = 7 only the 1.314e21 kg
    // left (the verifier's 1.30e20 is a slip, port guide §8.3), i = 8 and 9 nothing; those die on the next
    // `ParticleLifetimeSystem` pass. The parent loses Attractor and is destroyed with `KillReason::Explosion`.
    let (mut w, moon) = moon_world(Quirks::universe_sandbox());
    let frags = break_up(&mut w);
    assert_eq!(frags.len(), 10);
    assert!(frags.windows(2).all(|p| p[0].index < p[1].index), "ids in creation order");
    let given: Vec<f64> = frags.iter().map(|&id| bucket_mass_sum(&w.body(id).unwrap().material_buckets)).collect();
    for i in 0..7 {
        assert_rel(given[i], MOON_FRAGMENTS[i].0, 1e-9, "full");
    }
    assert_rel(given[7], 1.314e21, 1e-3, "the remainder");
    assert_rel(given[7], 7.342e22 - given[..7].iter().sum::<f64>(), 1e-9, "the remainder exactly");
    assert_eq!((given[8], given[9]), (0.0, 0.0));
    let parent = w.body(moon).unwrap();
    assert!(bucket_mass_sum(&parent.material_buckets).abs() < 1e7, "drained");
    assert!(parent.attractor.is_none() && parent.total_fragmentation.is_none());
    assert_eq!(parent.destroy_entity, Some(KillReason::Explosion));
    assert!(w.report.events.contains(&ReportEvent::BreakUp { id: moon }));
    for &id in &frags {
        let b = w.body(id).unwrap();
        assert!(b.instantiate_fragment.is_none() && b.managed.is_some() && b.lifetime.is_some());
        let p = b.managed.as_ref().unwrap().particle.as_ref().unwrap();
        assert!((900.0..=14400.0).contains(&p.start_energy) && p.energy == p.start_energy);
    }
    // The next managed pass ends the two empty ones.
    w.simulation.synced = true;
    w.report.clear();
    particle_lifetime_system(&mut w);
    let died: Vec<BodyId> = w
        .report
        .events
        .iter()
        .filter_map(|e| match *e {
            ReportEvent::ParticleDied { id, cause: ParticleDeath::NoMaterial } => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(died, vec![frags[8], frags[9]]);
    assert_eq!(w.body(frags[8]).unwrap().destroy_entity, Some(KillReason::Timeout));
}

#[test]
fn start_energy_takes_every_eleventh_draw() {
    // frag §5.6, `ParticleCreator.cs:12-19`: each fragment makes 11 draws from the main thread's `ThreadSafeRandom`
    // (`StartEnergy`, `DoubleData` ×3, `Quat()` ×3, `Seed`, `Color2` ×3), so fragment k's `StartEnergy` is
    // 3600 · Range(0.5, 2)² of draw 11k. NRandom(12345)'s xorshift128 recomputed in Python (no 0 or int.MaxValue among
    // the first 40 draws, so no redraw): 11554.040402402463, 1895.5791847787023, 12159.982348403544 (one draw a
    // fragment would give 9636.76 for the second).
    let (mut w, _) = moon_world(Quirks::universe_sandbox());
    let frags = break_up(&mut w);
    let start = |id: BodyId| {
        let b = w.body(id).unwrap();
        let p = b.managed.as_ref().unwrap().particle.as_ref().unwrap();
        assert_eq!(b.lifetime.unwrap().start_energy, p.start_energy);
        p.start_energy
    };
    assert_eq!(
        [start(frags[0]), start(frags[1]), start(frags[2])],
        [11554.040402402463, 1895.5791847787023, 12159.982348403544]
    );
}

#[test]
fn random_seed_seeds_the_stream() {
    // `Settings::random_seed` is `ThreadSafeRandom.Seed`; the stream is made at its first draw
    // (`ThreadSafeRandom.Initialize`), so a seed set before the first fragment counts. NRandom(7) in Python: the first
    // `StartEnergy` is 11782.035144233494.
    let (mut w, _) = moon_world(Quirks::universe_sandbox());
    assert_eq!(w.settings.random_seed, 12345, "the golden captures' seed by default");
    w.settings.random_seed = 7;
    let frags = break_up(&mut w);
    let p = w.body(frags[0]).unwrap().managed.as_ref().unwrap().particle.as_ref().unwrap();
    assert_eq!(p.start_energy, 11782.035144233494);
}

#[test]
fn t1_6_break_up_keeps_every_fragment() {
    // FR T1.6 with the buckets: Σ requests = M, so every fragment gets its full mass and none is left empty.
    let (mut w, moon) = moon_world(Quirks { t1_6_total_fragmentation_mass_sum: true, ..Quirks::universe_sandbox() });
    let frags = break_up(&mut w);
    let given: Vec<f64> = frags.iter().map(|&id| bucket_mass_sum(&w.body(id).unwrap().material_buckets)).collect();
    assert!(given.iter().all(|&m| m > 1.0e21));
    assert_rel(given.iter().sum::<f64>(), 7.342e22, 1e-14, "Σ given = M");
    assert!(bucket_mass_sum(&w.body(moon).unwrap().material_buckets).abs() < 1e8);
}

#[test]
fn seeds_differ_between_bodies_and_repeat_between_runs() {
    // frag §5.0 through real ids: two bodies breaking up in one frame draw different streams; the same scene run twice
    // makes identical fragments.
    let run = || {
        let (mut w, _) = moon_world(Quirks::universe_sandbox());
        let other = add_planet(&mut w, 7.342e22, 1.7374e6, 3344.0, DVec3::new(1.0e9, 0.0, 0.0), DVec3::ZERO);
        w.body_mut(other).unwrap().total_fragmentation = Some(TotalFragmentation::default());
        let frags = break_up(&mut w);
        frags.iter().map(|&id| w.body(id).unwrap().clone()).collect::<Vec<Body>>()
    };
    let (a, b) = (run(), run());
    assert_eq!(a.len(), 20);
    assert_eq!(a, b, "deterministic");
    let rel = |f: &Body| f.position.value - DVec3::new(if f.position.value.x > 5.0e8 { 1.0e9 } else { 0.0 }, 0.0, 0.0);
    assert_ne!(rel(&a[0]), rel(&a[10]), "different streams for different bodies");
    assert_eq!(a[0].mass.value, a[10].mass.value, "same requests");
}

#[test]
fn seeds_differ_between_pairs() {
    // Two impact events in one frame: each pair entity seeds its own stream.
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 60.0;
    // `ConfigurationSystem` copies the flags each frame; here the system runs alone.
    w.config.fragmentation_flags = w.settings.fragmentation_flags();
    let p = add_planet(&mut w, 5.972e24, 6.371e6, 5514.0, DVec3::ZERO, DVec3::ZERO);
    let (mut impact, mut f) = worked_example_event();
    impact.primary = Some(p);
    impact.secondary = None;
    // Enough for a few fragments whatever each stream draws first.
    f.available_fragment_volume = 1.0e11;
    for _ in 0..2 {
        let pe = PairEntity { impact_event: Some(impact), impact_fragmentation_event: Some(f), ..Default::default() };
        w.queue(CommandBuffer::CollisionEvents, Command::CreatePair(Box::new(pe)));
    }
    w.play_command_buffer(CommandBuffer::CollisionEvents);
    impact_event_fragmentation_system(&mut w);
    w.play_command_buffer(CommandBuffer::Fragmentation);
    let frags: Vec<&Body> = w.bodies().filter(|(_, b)| b.fragment_info.is_some()).map(|(_, b)| b).collect();
    assert!(frags.len() >= 2);
    assert_ne!(frags[0].position.value, frags[frags.len() - 1].position.value);
    let born: Vec<u32> = w
        .report
        .events
        .iter()
        .filter_map(|e| match *e {
            ReportEvent::FragmentsBorn { source, count, .. } if source == p => Some(count),
            _ => None,
        })
        .collect();
    assert_eq!(born.len(), 2, "one report per event");
}

#[test]
fn instantiation_edge_cases() {
    // frag §5.6: a request of 0 kg, or a source that is gone, gets the entity destroyed straight away; a source with
    // no buckets gives nothing (the fragment dies on the next pass). Nothing happens while paused.
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 10.0;
    let src = add_planet(&mut w, 1.0e20, 1.0e5, 3000.0, DVec3::ZERO, DVec3::ZERO);
    w.body_mut(src).unwrap().material_buckets.clear();
    let make = |source: BodyId, mass: f64| NewFragment {
        position: DVec3::X,
        velocity: DVec3::ZERO,
        rotation: Quat::IDENTITY,
        angular_velocity: DVec3::ZERO,
        mass,
        radius: 1.0,
        density: 3000.0,
        origin: source,
        origin_kind: BodyOrigin::ImpactFragmentation,
        softness: 1.0,
        temperature: f64::NAN,
        max_speed: 0.0,
        budget: BudgetContext::CollisionFragmentation,
        mask: [Some(source), None],
    };
    let gone = BodyId { index: 40, version: 3 };
    for f in [make(src, 0.0), make(gone, 5.0), make(src, 5.0)] {
        w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(fragment_body(&f, &w.quirks))));
    }
    w.play_command_buffer(CommandBuffer::Fragmentation);
    let ids: Vec<BodyId> = w.bodies().filter(|(_, b)| b.fragment_info.is_some()).map(|(id, _)| id).collect();
    assert_eq!(ids.len(), 3);
    let t = w.body(ids[0]).unwrap().temperature.unwrap();
    assert!(t.surface == 0.0 && t.needs_initialization, "a NaN temperature asks for initialisation");
    w.state.advance_time = 0.0;
    instantiate_fragment_system(&mut w);
    assert!(ids.iter().all(|&id| w.body(id).unwrap().instantiate_fragment.is_some()), "paused: waits");
    w.state.advance_time = 10.0;
    w.report.clear();
    instantiate_fragment_system(&mut w);
    // Gone when the system returns: US destroys them inside it (`InstantiateFragmentSystem.cs:454`).
    assert!(w.body(ids[0]).is_none() && w.body(ids[1]).is_none());
    assert!(w.report.events.contains(&ReportEvent::BodyRemoved { id: ids[0], reason: KillReason::None }));
    let kept = w.body(ids[2]).unwrap();
    assert!(kept.managed.is_some() && kept.material_buckets.is_empty());
    assert!(kept.managed.as_ref().unwrap().particle.as_ref().unwrap().materials.is_empty());
}

// ---- Particle decay (expl §5.10; FR T1.10) -----------------------------------------------------------------------------

/// A live particle-carrying fragment in context `ctx`, with the budget at 0.8 for every context (FR T1.10's example:
/// budget 0.8, ρ 3000, dt 10 s).
fn decay_world(quirks: Quirks, start: f64, energy: f64, ctx: BudgetContext) -> (UsWorld, BodyId) {
    let mut w = world(quirks);
    let mut b = Body::new(BodyKind::Fragment);
    b.mass.value = 1.0e10;
    b.density.value = 3000.0;
    let inverse = 1.0 / start;
    b.managed = Some(Box::new(crate::usim::body::ManagedBody {
        time_step_scalar: 100.0,
        budget_type: ctx,
        particle: Some(ParticleComponent {
            energy,
            start_energy: start,
            inverse_start_energy: inverse,
            materials: vec![1.0e10],
            ..Default::default()
        }),
        surface_grid: Default::default(),
        is_ghost: false,
        celestial_star: Default::default(),
    }));
    w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(b)));
    w.play_command_buffer(CommandBuffer::Fragmentation);
    let id = w.live_ids()[0];
    // GetMax = 30 / 6 = 5 at s = 1; GetBudget = 4 / 5 = 0.8 (f32).
    w.budget.smooth_budget_non_attracting = 1.0;
    w.budget.max_non_attracting = 30.0;
    w.budget.fractions = [1.0; 6];
    w.budget.fraction_sum = 6.0;
    w.budget.counts = [0; 6];
    w.budget.counts[ctx as usize] = 4;
    w.simulation.synced = true;
    w.simulation.time_delta = 10.0;
    (w, id)
}

/// Passes until the particle is queued for destruction (`None`: alive after `limit`).
fn passes_to_death(w: &mut UsWorld, id: BodyId, limit: u32) -> Option<u32> {
    for pass in 1..=limit {
        particle_lifetime_system(w);
        if w.body(id).unwrap().destroy_entity.is_some() {
            return Some(pass);
        }
    }
    None
}

#[test]
fn t1_10_start_energy_zero() {
    // FR T1.10 (data/t22/startenergy.txt): StartEnergy 0 and Energy 0 give 0·inf = NaN and never die in US; the fix
    // (`!(E > 0)` inside the decay branch) ends them on pass 1, and leaves ring particles (RingsAndBelts skips the
    // branch) alive. Energy 5 with start 0 decays normally in both.
    let us = Quirks::universe_sandbox();
    let fix = Quirks { t1_10_start_energy_zero: true, ..Quirks::universe_sandbox() };
    let frag = BudgetContext::CollisionFragmentation;
    let (mut w, id) = decay_world(us, 0.0, 0.0, frag);
    assert_eq!(passes_to_death(&mut w, id, 1000), None);
    assert!(w.body(id).unwrap().managed.as_ref().unwrap().particle.as_ref().unwrap().energy.is_nan());
    let (mut w, id) = decay_world(fix, 0.0, 0.0, frag);
    assert_eq!(passes_to_death(&mut w, id, 1000), Some(1));
    for q in [us, fix] {
        let (mut w, id) = decay_world(q, 0.0, 0.0, BudgetContext::RingsAndBelts);
        assert_eq!(passes_to_death(&mut w, id, 1000), None, "ring particles stay");
        let (mut w, id) = decay_world(q, 0.0, 5.0, frag);
        assert_eq!(passes_to_death(&mut w, id, 1000), Some(501));
    }
}

#[test]
fn decay_of_a_normal_fragment() {
    // FR T1.10's third row: StartEnergy 3600 dies on pass 87,813 (≈ 878,000 s, expl §8 ex. 8), with or without the fix.
    for q in [Quirks::universe_sandbox(), Quirks { t1_10_start_energy_zero: true, ..Quirks::universe_sandbox() }] {
        let (mut w, id) = decay_world(q, 3600.0, 3600.0, BudgetContext::CollisionFragmentation);
        assert_eq!(passes_to_death(&mut w, id, 100_000), Some(87813));
    }
}

#[test]
fn particle_lifetime_gates() {
    // Not synced: nothing. A budget below half: no decay. No mass: dies (NoMass). Suspended: skipped.
    let frag = BudgetContext::CollisionFragmentation;
    let (mut w, id) = decay_world(Quirks::universe_sandbox(), 1000.0, 1000.0, frag);
    w.simulation.synced = false;
    particle_lifetime_system(&mut w);
    assert_eq!(w.body(id).unwrap().managed.as_ref().unwrap().particle.as_ref().unwrap().energy, 1000.0);
    w.simulation.synced = true;
    w.budget.counts = [0; 6];
    particle_lifetime_system(&mut w);
    assert_eq!(w.body(id).unwrap().managed.as_ref().unwrap().particle.as_ref().unwrap().energy, 1000.0);
    w.body_mut(id).unwrap().n_body_member = None;
    w.body_mut(id).unwrap().mass.value = 0.0;
    particle_lifetime_system(&mut w);
    assert!(w.body(id).unwrap().destroy_entity.is_none(), "suspended");
    w.body_mut(id).unwrap().n_body_member = Some(Default::default());
    particle_lifetime_system(&mut w);
    assert_eq!(w.body(id).unwrap().destroy_entity, Some(KillReason::Timeout));
    assert!(w.report.events.contains(&ReportEvent::ParticleDied { id, cause: ParticleDeath::NoMass }));
}
