//! Tests of making bodies against BC's worked examples (§8.1: `data/t21/creation_examples.csv`, written by
//! `tools/t21_creation.py`, full digits), the game's self-tests (`runtime/captures/R7/selftests.csv`) and values
//! recomputed by me from the C# where BC prints none (each labelled).

use glam::DVec3;

use super::estimate::{density, seed_from_name};
use super::managed::Managed;
use super::*;
use crate::usim::collide::ImpactEvent;
use crate::usim::config::{Settings, G_LITERAL};
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::ids::BodyId;
use crate::usim::materials::{
    bucket_mass_sum, ARGON, CARBON_DIOXIDE, HYDROGEN, NITROGEN, OXYGEN, SULFUR_DIOXIDE,
};
use crate::usim::quirks::Quirks;
use crate::usim::world::{Command, CommandBuffer, PairEntity, UsWorld};

fn rel(a: f64, b: f64) -> f64 {
    ((a - b) / b).abs()
}

fn world() -> UsWorld {
    UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 0.0)
}

/// One paused frame at 60 fps (composition, easing and temperature run while paused).
fn step(w: &mut UsWorld, frames: usize) {
    for _ in 0..frames {
        w.step_frame(FrameInput {
            delta_time: 1.0 / 60.0,
            smooth_delta_time: 1.0 / 60.0,
            speed: 0.0,
            budget: SubstepBudget::Unbudgeted,
            fps: 60.0,
            tick_count: 0,
        });
    }
}

fn add(w: &mut UsWorld, b: Body) -> BodyId {
    w.add_body(b).unwrap()
}

/// The radius goal the first `CompositionSystem` pass sets (BC §5.6.3).
fn goal(w: &UsWorld, id: BodyId) -> f64 {
    w.body(id).unwrap().mass_radius_density_target.unwrap().radius_goal
}

/// One row of BC §8.1.
struct Row {
    material: i32,
    r_km: f64,
    m_a: f64,
    r_a_ecs: f64,
    r_a_eased: f64,
    planetoid: bool,
    r_b: f64,
    m_c: f64,
    rho_c: f64,
}

#[rustfmt::skip]
const BC_8_1: [Row; 18] = [
    Row { material: SILICATE, r_km: 5.0, m_a: 1717760031129827.0, r_a_ecs: 4792.304200034611, r_a_eased: 4818.779115468072, planetoid: true, r_b: 4818.779115468072, m_c: 1918940230960224.0, rho_c: 3664.9058790626755 },
    Row { material: SILICATE, r_km: 50.0, m_a: 1.7177600311298268e+18, r_a_ecs: 47923.04200034611, r_a_eased: 48187.79115468064, planetoid: true, r_b: 48187.79115468064, m_c: 1.9189402309602322e+18, rho_c: 3664.9058790626914 },
    Row { material: SILICATE, r_km: 475.0, m_a: 1.4727645066899352e+21, r_a_ecs: 455268.89900328795, r_a_eased: 457784.01596946566, planetoid: false, r_b: 457784.01596946566, m_c: 1.645251380519531e+21, rho_c: 3664.9058790626955 },
    Row { material: SILICATE, r_km: 1737.0, m_a: 7.201980409429742e+22, r_a_ecs: 1664846.4790920233, r_a_eased: 1674043.8647136027, planetoid: false, r_b: 1673153.2888938398, m_c: 8.045460192220361e+22, rho_c: 3664.9058790627055 },
    Row { material: SILICATE, r_km: 3390.0, m_a: 5.353669718576209e+23, r_a_ecs: 3390000.0, r_a_eased: 3249168.660639932, planetoid: false, r_b: 3231559.39448549, m_c: 6.036249953270963e+23, rho_c: 3698.958945484505 },
    Row { material: SILICATE, r_km: 6371.0, m_a: 3.553655267957527e+24, r_a_ecs: 6371000.0, r_a_eased: 5957381.38343099, planetoid: false, r_b: 5849671.813284242, m_c: 4.399283947144755e+24, rho_c: 4061.3514174699494 },
    Row { material: IRON, r_km: 5.0, m_a: 4122816759061005.0, r_a_ecs: 4742.933700824097, r_a_eased: 4769.135870676945, planetoid: true, r_b: 4769.135870676945, m_c: 4750999222428842.0, rho_c: 9073.740130503616 },
    Row { material: IRON, r_km: 50.0, m_a: 4.122816759061005e+18, r_a_ecs: 47429.33700824097, r_a_eased: 47691.35870676938, planetoid: true, r_b: 47691.35870676938, m_c: 4.75099922242886e+18, rho_c: 9073.740130503653 },
    Row { material: IRON, r_km: 475.0, m_a: 3.534800018799929e+21, r_a_ecs: 450578.7015782891, r_a_eased: 453067.9077143088, planetoid: false, r_b: 452928.41878251, m_c: 4.073387958329952e+21, rho_c: 9073.740130503671 },
    Row { material: IRON, r_km: 1737.0, m_a: 1.7285560842218623e+23, r_a_ecs: 1737000.0, r_a_eased: 1635478.0041496633, planetoid: false, r_b: 1623597.1171666626, m_c: 2.0549168961310703e+23, rho_c: 9360.654125040974 },
    Row { material: IRON, r_km: 3390.0, m_a: 1.284940785570951e+24, r_a_ecs: 3390000.0, r_a_eased: 3045548.746589262, planetoid: false, r_b: 3019258.9115307154, m_c: 1.8437114134902243e+24, rho_c: 11298.095470890798 },
    Row { material: IRON, r_km: 6371.0, m_a: 8.529171263243464e+24, r_a_ecs: 6371000.0, r_a_eased: 5186769.37032464, planetoid: false, r_b: 5170230.843072811, m_c: 1.8455494018422523e+25, rho_c: 17037.82881313575 },
    Row { material: WATER, r_km: 5.0, m_a: 523584106907014.7, r_a_ecs: 4476.544874896592, r_a_eased: 4502.776815239598, planetoid: true, r_b: 4501.27538908142, m_c: 717418026291435.8, rho_c: 1370.16750177016 },
    Row { material: WATER, r_km: 50.0, m_a: 5.2358410690701466e+17, r_a_ecs: 44765.44874896591, r_a_eased: 45027.76815239595, planetoid: true, r_b: 45012.75389081416, m_c: 7.174180262914376e+17, rho_c: 1370.1675017701637 },
    Row { material: WATER, r_km: 475.0, m_a: 4.4890792365940166e+20, r_a_ecs: 425271.76311517606, r_a_eased: 427763.7974477612, planetoid: false, r_b: 427621.16196273407, m_c: 6.15096280291623e+20, rho_c: 1370.1675017701675 },
    Row { material: WATER, r_km: 1737.0, m_a: 2.1952091166965162e+22, r_a_ecs: 1555151.6895390754, r_a_eased: 1797618.3256947955, planetoid: false, r_b: 1775417.828702323, m_c: 2.0768722346198304e+22, rho_c: 946.0666115880322 },
    Row { material: WATER, r_km: 3390.0, m_a: 1.6318323441442314e+23, r_a_ecs: 3390000.0, r_a_eased: 3592813.9509128523, planetoid: false, r_b: 3591639.972714216, m_c: 1.3908295882460096e+23, rho_c: 852.2876930070311 },
    Row { material: WATER, r_km: 6371.0, m_a: 1.0831765706558834e+24, r_a_ecs: 6371000.0, r_a_eased: 6678645.616901901, planetoid: false, r_b: 6676562.486988395, m_c: 9.341987852484825e+23, rho_c: 862.4379799649216 },
];

fn rock_mix(material: i32) -> RockMix {
    match material {
        SILICATE => RockMix::Rock,
        IRON => RockMix::Iron,
        _ => RockMix::Ice,
    }
}

#[test]
fn seed_from_name_matches_the_csharp() {
    // `Utilities.SeedFromName` compiled from the decompile's C# (`Utilities.cs:4008`) and run on this machine.
    assert_eq!(seed_from_name("Earth"), -135358601);
    assert_eq!(seed_from_name("Moon"), 1482966368);
    assert_eq!(seed_from_name(""), -2128831035);
    assert_eq!(seed_from_name("Kepler-62 e"), -682452558);
    assert_eq!(seed_from_name("Mystery Rock"), -960616237);
    assert_eq!(seed_from_name("Vulcan"), -175838886);
}

#[test]
fn bc_8_1_column_c_consistent_mass() {
    // BC §8.1 column C: the `EstimateCompositionAndMassFromRadius` loop on the pure material is a rock's mass.
    // Silicate is a pure-silicate prototype here (RockMix::Rock is the 0.75 / 0.25 mix, checked below).
    for row in &BC_8_1 {
        let r = row.r_km * 1000.0;
        let mut m = Managed::new(0.0, r, 0.0);
        let proto = estimate::PlanetPrototype { abundances: vec![(row.material, 1.0)] };
        estimate::estimate_composition_and_mass_from_radius(&mut m, &proto);
        assert!(rel(m.mass, row.m_c) < 1e-12, "{} km {}: {} vs {}", row.r_km, row.material, m.mass, row.m_c);
        assert!(rel(m.density, row.rho_c) < 1e-12, "{} km: {}", row.r_km, m.density);
        if row.material != SILICATE {
            let b = rock(r, rock_mix(row.material), true, None).unwrap();
            assert!(rel(b.mass.value, row.m_c) < 1e-12);
            assert!(rel(b.radius.value, r) < 1e-12, "kept: {}", b.radius.value);
            assert!(rel(b.density.value, row.rho_c) < 1e-12);
        }
    }
}

#[test]
fn rock_mix_masses() {
    // The Rock mix: Terrestrial × `NextRange(0.5, 1.5)` from `System.Random(SeedFromName("Rock"))` (.NET on this
    // machine: seed -1169713452, draws 0.39859851282024689, 0.87966214533879517), normalised.
    let p = RockMix::Rock.prototype();
    assert_eq!(p.abundances.iter().map(|a| a.0).collect::<Vec<_>>(), [SILICATE, IRON]);
    assert!(rel(p.abundances[0].1, 0.6614706243121776) < 1e-15 && rel(p.abundances[1].1, 0.33852937568782226) < 1e-15);
    // Masses through the column-C loop: my own recomputation of the C# (`t08`'s model functions with
    // `CreateLayers`/`ComputeRadiusJob` as written, plain f64), with those fractions.
    let cases = [
        (0.5, 2413116041279.2417),
        (5.0, 2413116041279248.5),
        (50.0, 2.4131160412792535e+18),
        (475.0, 2.0689453658918017e+21),
        (1737.0, 1.0193867661263948e+23),
        (3390.0, 7.974670537587116e+23),
        (6371.0, 6.43155331732396e+24),
        (20000.0, 5.628457424467707e+26),
    ];
    for (r_km, m) in cases {
        let b = rock(r_km * 1000.0, RockMix::Rock, true, None).unwrap();
        assert!(rel(b.mass.value, m) < 1e-12, "{r_km} km: {}", b.mass.value);
        let ids: Vec<i32> = b.material_buckets.iter().map(|x| x.material_id).collect();
        assert_eq!(ids, [SILICATE, IRON], "the prototype's order");
    }
    // Off any layer boundary: radii 1e-10 apart give masses 3e-10 apart (R³), not a jump.
    for r in [50e3, 1737e3, 6371e3] {
        let a = rock(r, RockMix::Rock, true, None).unwrap().mass.value;
        let b = rock(r * (1.0 + 1e-10), RockMix::Rock, true, None).unwrap().mass.value;
        assert!(rel(b / a, 1.0 + 3e-10) < 1e-9, "{r}: {a} {b}");
    }
}

/// `MakeBodyCompositionRadius(mat, R)` (BC §5.3, column A): `M = mat.Density × V(R)` at radius R.
fn make_body_composition_radius(material: i32, r: f64) -> Body {
    let rho = crate::usim::materials::material(material).unwrap().extended.reference_density_gas;
    let mass = rho * estimate::volume(r);
    let mut m = Managed::new(mass, r, rho);
    m.add_mass(material, mass);
    m.initialize();
    hand_off(m, Extras::default()).unwrap()
}

#[test]
fn bc_8_1_column_a_start_and_eased_radius() {
    // BC §8.1 column A: the radius the ECS starts at (the uncompressed radius at or below 7.349e22 kg interior mass)
    // and the radius the first frame eases it to (the per-frame model, full mass, core temperature from the start
    // radius and density; f32 `Temperature.Core`, so 1e-6).
    for row in &BC_8_1 {
        let b = make_body_composition_radius(row.material, row.r_km * 1000.0);
        assert!(rel(b.mass.value, row.m_a) < 1e-15, "{}", row.r_km);
        assert!(rel(b.radius.value, row.r_a_ecs) < 1e-12, "{} km {}: {}", row.r_km, row.material, b.radius.value);
        // Every default of a code-made body: no spin, albedo 0, age 0, ratio 0, full cohesion at 0 K.
        assert_eq!((b.angular_velocity.value, b.albedo.value, b.age.value), (DVec3::ZERO, 0.0, 0.0));
        assert_eq!(b.managed.as_ref().unwrap().surface_grid, SurfaceGridSettings::default());
        let cohesion = match row.material {
            SILICATE => 3e6,
            IRON => 1e7,
            _ => 2e5,
        };
        assert!(rel(b.constitution.unwrap().cohesion, cohesion) < 1e-15);
        assert!(!b.tags.contains(Tags::DETERMINE_TUNING_FACTOR) && b.tags.contains(Tags::SIMULATE_RADIUS));
        let mut w = world();
        let id = add(&mut w, b);
        step(&mut w, 1);
        let g = goal(&w, id);
        assert!(rel(g, row.r_a_eased) < 1e-6, "{} km {}: {g} vs {}", row.r_km, row.material, row.r_a_eased);
        let ty = determine_celestial_type(row.m_a, g, 0.0, G_LITERAL);
        assert_eq!(ty == CelestialType::Planetoid, row.planetoid);
    }
}

#[test]
fn bc_8_1_column_b_managed_radius() {
    // BC §8.1 column B: `SetKnownComposition("<mat>: 1", radius unknown)`: the managed model on the interior mass
    // (water keeps 0.1 % at the surface), core temperature at density 1000.
    for row in &BC_8_1 {
        let mut m = Managed::new(row.m_a, 0.0, 0.0);
        m.add_mass(row.material, row.m_a);
        m.total_interior_mass = row.m_a;
        m.total_mass = row.m_a;
        m.density = 1000.0;
        let r = m.hydrostatic_equilibrium_radius();
        assert!(rel(r, row.r_b) < 1e-12, "{} km {}: {r} vs {}", row.r_km, row.material, row.r_b);
    }
}

#[test]
fn keep_radius_keeps_it_and_otherwise_it_eases() {
    // The spec's "a tuning factor is set so the rock keeps the diameter the panel shows": over 100 frames.
    for mix in [RockMix::Rock, RockMix::Iron, RockMix::Ice] {
        for r in [500.0, 50e3, 1737e3, 6371e3, 20_000e3] {
            let mut w = world();
            let id = add(&mut w, rock(r, mix, true, None).unwrap());
            for _ in 0..100 {
                step(&mut w, 1);
                let now = w.body(id).unwrap().radius.value;
                assert!(rel(now, r) < 1e-9, "{r} {mix:?}: {now}");
            }
        }
    }
    // Without it (BC §5.6): a small rock starts at its uncompressed radius and eases to the model's. Numbers: my
    // recomputation (as `rock_mix_masses`) for the column-C masses: Iron 5 km starts at 4972.529436607215 m and eases
    // to 4999.999999999999 m; Water 1737 km at 1526689.495560298 m, easing to 1761937.9126376992 m.
    for (r, mix, start, end) in [
        (5e3, RockMix::Iron, 4972.529436607215, 4999.999999999999),
        (1737e3, RockMix::Ice, 1526689.495560298, 1761937.9126376992),
    ] {
        let b = rock(r, mix, false, None).unwrap();
        assert!(rel(b.radius.value, start) < 1e-12, "{}", b.radius.value);
        let mut w = world();
        let id = add(&mut w, b);
        step(&mut w, 1);
        assert!(rel(goal(&w, id), end) < 1e-6, "{}", goal(&w, id));
        step(&mut w, 99);
        let b = w.body(id).unwrap();
        assert!(rel(b.radius.value, goal(&w, id)) < 1e-12, "eased in 0.85 s of real time");
    }
}

#[test]
fn earth_and_moon_from_the_catalog() {
    let mut random = CreationRandom::new(12345);
    // Earth: US's own composition (`SetKnownComposition`: `MaterialsByDensityDescending` order), albedo 0.306.
    let e = from_mass_and_radius("earth", 5.97219e24, 6371000.0, None, Some(288.0), &mut random).unwrap();
    assert_eq!(e.kind, BodyKind::Celestial);
    let fractions = [
        (IRON, 0.246792213740458),
        (SILICATE, 0.752981791884292),
        (ARGON, 8.05108e-9),
        (OXYGEN, 1.8055452e-7),
        (CARBON_DIOXIDE, 3.59454e-10),
        (WATER, 0.0002393866),
        (NITROGEN, 6.7308408e-7),
    ];
    assert_eq!(e.material_buckets.len(), fractions.len());
    for (b, (id, f)) in e.material_buckets.iter().zip(fractions) {
        assert_eq!((b.material_id, b.mass), (id, f * 5.97219e24));
    }
    assert_eq!(e.albedo.value, 0.306f32);
    assert_eq!(e.age.value, 1.420092e17);
    assert_eq!(e.managed.as_ref().unwrap().surface_grid.elevation_to_radius_ratio, 0.003296185750514269f32);
    assert!(e.tags.contains(Tags::DETERMINE_TUNING_FACTOR | Tags::SIMULATE_RADIUS));
    assert_eq!(e.radius.value, 6371000.0);
    // Earth's row: a sidereal day about its RA 0 / Dec 90 axis, prograde = about the body's -Y.
    assert!(rel(e.angular_velocity.value.y, -std::f64::consts::PI * 2.0 / 86164.10035200001) < 1e-15);
    // The Moon (`DatabaseToMoon`: the string's order, Iron 0.15 / Silicate 0.85; under the gate, yet kept).
    let m = from_mass_and_radius("Moon", 7.3460292995153155e22, 1737500.0, None, None, &mut random).unwrap();
    let ids: Vec<(i32, f64)> = m.material_buckets.iter().map(|b| (b.material_id, b.mass)).collect();
    assert_eq!(ids, [(IRON, 0.15 * 7.3460292995153155e22), (SILICATE, 0.85 * 7.3460292995153155e22)]);
    assert_eq!(m.albedo.value, 0.11f32);
    assert_eq!(m.radius.value, 1737500.0);
    let period = 360.0 / 13.17635815 * 86400.0;
    assert!(rel(m.angular_velocity.value.length(), std::f64::consts::PI * 2.0 / period) < 1e-15);
    let mut w = world();
    let (ei, mi) = (add(&mut w, e), add(&mut w, m));
    for _ in 0..5 {
        step(&mut w, 1);
        assert!(rel(w.body(ei).unwrap().radius.value, 6371000.0) < 1e-9);
        assert!(rel(w.body(mi).unwrap().radius.value, 1737500.0) < 1e-9);
    }
    // `EarthRadiusTest` (`selftests.csv` R7_1: `WithinRelativeError(a=6371010, b=6371000, tol=0.01)`): one Earth
    // radius (6371010 m) against the body's radius.
    let r = w.body(ei).unwrap().radius.value;
    assert!((6371010.0 - r).abs() <= 0.01 * r);
}

#[test]
fn catalog_bodies_take_their_steady_shape() {
    // tidal §5.7, BC §5.1 (`DatabaseToBody.cs:639`): a catalog body's `Celestial.Deformation` is the spin-only steady
    // shape with its cohesion and `G = 6.6740831E-11`, which clears `NeedsStabilization`: no `StabilizeDeformation`.
    let mut random = CreationRandom::new(12345);
    let e = from_mass_and_radius("earth", 5.97219e24, 6371000.0, None, Some(288.0), &mut random).unwrap();
    assert!(!e.tags.contains(Tags::STABILIZE_DEFORMATION));
    let c = e.constitution.unwrap();
    let f = e.deformation_state.as_deref().unwrap().deformation;
    let want = crate::usim::tides::spin_only_steady_state(e.angular_velocity.value, c.cohesion, e.mass.value, e.radius.value, e.density.value, G_LITERAL);
    assert_eq!(f, want);
    // A sidereal day about the body's -Y: flattened along y by about 1/580 (tidal §8.4's 1.725e-3).
    assert!(((1.0 - f.y_axis.y / f.x_axis.x) - 1.725e-3).abs() < 1e-4, "{f}");
    // A code-made body is stabilised on its first frame instead.
    let r = rock(1e5, RockMix::Rock, true, Some(200.0)).unwrap();
    assert!(r.tags.contains(Tags::STABILIZE_DEFORMATION));
    assert_eq!(r.deformation_state.as_deref().unwrap().deformation, glam::DMat3::IDENTITY);
}

#[test]
fn solar_system_objects_get_no_tuning_factor_signal() {
    // `DatabaseToSolarSystemObject` (`DatabaseToBody.cs:876-1010`) never sets `NeedsSetTuningFactor`, so Ceres (below
    // the 7.349e22 kg gate) starts at its uncompressed radius and its model radius is not tuned to the catalog's
    // (BC §5.4; R3a's recorded Ceres relaxes from 392,629 m to 393,921 m before contact); a moon has the signal
    // (`DatabaseToMoon`, `:798`) and keeps its radius.
    let mut random = CreationRandom::new(12345);
    let k = known_body("Ceres").unwrap();
    assert_eq!(k.kind, KnownKind::SolarSystemObject);
    let c = from_mass_and_radius("Ceres", k.mass, k.radius, None, Some(200.0), &mut random).unwrap();
    assert!(!c.tags.contains(Tags::DETERMINE_TUNING_FACTOR) && c.tags.contains(Tags::SIMULATE_RADIUS));
    assert!(c.radius.value < 0.9 * k.radius, "the uncompressed radius: {} against {}", c.radius.value, k.radius);
    let m = from_mass_and_radius("Moon", 7.3460292995153155e22, 1737500.0, None, None, &mut random).unwrap();
    assert!(m.tags.contains(Tags::DETERMINE_TUNING_FACTOR));
}

#[test]
fn water_planet_radius_self_test() {
    // `WaterPlanetRadiusTest` (`selftests.csv` R7_6): `MakeBodyCompositionMass("Water", 5.97219e24)`, and its
    // `Composition.TargetRadius` (the ECS radius goal once the body exists, `CompositionComponent.cs:499-512`) within
    // 0.001 of 11244832.65 m; the game measured 11248365.444716135 m. Made at radius(M, 2800) = 7985381.300325026 m
    // (above the gate, so kept until the first frame); my plain-f64 recomputation of the per-frame model at that
    // radius and density gives 11248365.48459978 m.
    let b = from_mass_and_mix("Water Planet", 5.97219e24, MassMix::Rock(RockMix::Ice), None).unwrap();
    assert!(rel(b.radius.value, 7985381.300325026) < 1e-15);
    let mut w = world();
    let id = add(&mut w, b);
    step(&mut w, 1);
    let target = goal(&w, id);
    assert!((target - 11244832.65).abs() <= 0.001 * 11244832.65, "{target}");
    assert!(rel(target, 11248365.444716135) < 1e-6, "{target}");
    assert!(rel(target, 11248365.48459978) < 1e-6, "{target}");
}

#[test]
fn unknown_names_take_the_type_hint() {
    // A name without a composition in US's database (Kepler-62 e is in its Planets table with none): density 6288
    // > 2800, Terrestrial; the prototype × `NextRange(0.5, 1.5)` from `System.Random(SeedFromName(name))` (draws
    // 0.75857072358884414, 0.956485474927577 from .NET on this machine), then the five tilts. Buckets: my
    // recomputation (as `rock_mix_masses`).
    let mut random = CreationRandom::new(12345);
    let b = from_mass_and_radius("Kepler-62 e", 2.6874855e25, 10067184.0, None, Some(270.0), &mut random).unwrap();
    let got: Vec<i32> = b.material_buckets.iter().map(|x| x.material_id).collect();
    assert_eq!(got, [SILICATE, IRON]);
    assert!(rel(b.material_buckets[0].mass, 2.2548277051253316e+25) < 1e-9, "{}", b.material_buckets[0].mass);
    assert!(rel(b.material_buckets[1].mass, 4.3265779487466775e+24) < 1e-9);
    // Seed 12345 makes both streams `System.Random(12345)` (.NET: 0.066746934813795109, 0.070159508879370752).
    // `PropertyEstimate`: albedo u1³, then the spin period u2² × 98 p + 2 p (p: break-up period at the density).
    // `MathS`: the elevation ratio 0.001 + (float)u1 × 0.002, then (the row's temperature unknown) 290 + (float)u2 × 10,
    // drawn though the caller passed 270 K.
    let (u1, u2) = (0.066746934813795109f64, 0.070159508879370752f64);
    assert_eq!(b.albedo.value, (u1 * u1 * u1) as f32);
    let p = std::f64::consts::PI * 2.0
        / (std::f64::consts::PI * 4.0 * 6.6740831E-11 * density(2.6874855e25, 10067184.0) / 3.0).sqrt();
    let period = u2 * u2 * (100.0 * p - 2.0 * p) + 2.0 * p;
    assert!(rel(b.angular_velocity.value.y, -std::f64::consts::PI * 2.0 / period) < 1e-14);
    let ratio = b.managed.as_ref().unwrap().surface_grid.elevation_to_radius_ratio;
    assert_eq!(ratio, 0.001f32 + u1 as f32 * (0.003f32 - 0.001f32));
    assert_eq!(b.temperature.unwrap().surface, 270.0, "the caller's temperature");
    let mut after = DotNetRandom::new(12345);
    after.next_double();
    after.next_double();
    assert_eq!(random.maths, after, "two MathS draws, the temperature's included");
    let mut again = CreationRandom::new(12345);
    let t = from_mass_and_radius("Kepler-62 e", 2.6874855e25, 10067184.0, None, None, &mut again).unwrap();
    assert_eq!(t.temperature.unwrap().surface, 290.0f32 + u2 as f32 * (300.0f32 - 290.0f32));
    assert!(t.temperature.unwrap().authored);
    // An ocean world: Vulcan's third draw (0.34097939279907352) is below 0.5 and 6e24 kg is in the ocean range, so
    // `MakeRandomOcean` (sea level 0.6 + 0.2 × 0.69688122751977355) and `MakeRandomAtmosphere` (Argon, Sulfur
    // Dioxide, Nitrogen: the three lowest of its six `Next()` keys). Masses: my recomputation.
    let v = from_mass_and_radius("Vulcan", 6.0e24, 6.4e6, None, None, &mut random).unwrap();
    let expect = [
        (SILICATE, 4.5463484634020325e+24),
        (IRON, 1.4536515365979682e+24),
        (ARGON, 9.22916244401979e+18),
        (SULFUR_DIOXIDE, 2231261047615206.5),
        (NITROGEN, 1.0950733535959638e+18),
    ];
    assert_eq!(v.material_buckets.len(), expect.len());
    for (b, (id, m)) in v.material_buckets.iter().zip(expect) {
        assert_eq!(b.material_id, id);
        assert!(rel(b.mass, m) < 1e-9, "{id}: {} vs {m}", b.mass);
    }
    let grid = v.managed.as_ref().unwrap().surface_grid;
    assert!(grid.override_starting_sea_level);
    assert_eq!(grid.starting_sea_level, 0.7393762455039548f64 as f32);
    // The mass stays the given one (the atmosphere is under 0.01 %); the buckets carry the extra.
    assert_eq!(v.mass.value, 6.0e24);
    assert!(bucket_mass_sum(&v.material_buckets) > 6.0e24);
}

#[test]
fn extreme_inputs_never_panic() {
    let mut random = CreationRandom::new(1);
    for mix in [RockMix::Rock, RockMix::Iron, RockMix::Ice] {
        for r in [500.0, 20_000e3] {
            match rock(r, mix, true, None) {
                Ok(b) => assert!(b.mass.value.is_finite() && b.radius.value > 0.0 && b.density.value > 0.0, "{r} {mix:?}"),
                Err(e) => panic!("{r} m {mix:?} should be made: {e}"),
            }
        }
    }
    let jupiter = from_mass_and_radius("Not Jupiter", 1.89813e27, 69911000.0, None, None, &mut random).unwrap();
    let h = jupiter.material_buckets.iter().find(|b| b.material_id == HYDROGEN).unwrap();
    assert!(h.mass > 0.5 * 1.89813e27, "a gas giant prototype");
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(rock(bad, RockMix::Rock, true, None).is_err());
        assert!(from_mass_and_radius("X", bad, 1e6, None, None, &mut random).is_err());
        assert!(from_mass_and_radius("X", 1e22, bad, None, None, &mut random).is_err());
        assert!(from_known_composition(bad, 1e6, &[(IRON, 1e22)], None, None).is_err());
        assert!(from_mass_and_mix("X", bad, MassMix::Estimated, None).is_err());
    }
    assert!(rock(1e6, RockMix::Rock, true, Some(f32::NAN)).is_err());
    assert!(from_mass_and_mix("Sun", 1.989e30, MassMix::Estimated, None).is_err(), "stars are P7's");
    assert!(from_known_composition(1e22, 1e6, &[(12345, 1e22)], None, None).is_err());
    // An empty composition gets `Hydrogen = Mass` (`Initialize`).
    let b = from_known_composition(1e22, 1e6, &[], None, None).unwrap();
    assert_eq!(b.material_buckets[0].material_id, HYDROGEN);
}

/// Every entry point's body, for the temperature and heat tests.
fn one_of_each(t: Option<f32>) -> Vec<Body> {
    let mut random = CreationRandom::new(12345);
    vec![
        rock(50e3, RockMix::Rock, true, t).unwrap(),
        from_mass_and_radius("Earth", 5.97219e24, 6371000.0, None, t, &mut random).unwrap(),
        from_mass_and_radius("Made-up", 1e22, 1.2e6, None, t, &mut random).unwrap(),
        from_known_composition(1e21, 5e5, &[(SILICATE, 7e20), (IRON, 3e20)], None, t).unwrap(),
        from_mass_and_mix("Lump", 1e20, MassMix::Estimated, t).unwrap(),
    ]
}

#[test]
fn creation_random_seeding() {
    // `ThreadSafeRandom.Reseed` (`ThreadSafeRandom.cs:54-63`): both streams `System.Random(seed)`; unseeded,
    // `PropertyEstimate.Random(42)` and `MathS.Random` from the tick count.
    assert_eq!(CreationRandom::new(12345).property_estimate, DotNetRandom::new(12345));
    assert_eq!(CreationRandom::new(12345).maths, DotNetRandom::new(12345));
    let mut u = CreationRandom::unseeded(777);
    assert_eq!(u.property_estimate.next(), 1434747710, "Random(42)'s first Next on .NET");
    assert_eq!(u.maths, DotNetRandom::new(777));
}

#[test]
fn starting_temperature_or_the_snap() {
    // `Some(t)`: `Surface = t`, `Authored`, no `NeedsInitialization`; it stays (paused, no heating step).
    for b in one_of_each(Some(250.0)) {
        let t0 = b.temperature.unwrap();
        assert_eq!((t0.surface, t0.authored, t0.needs_initialization, t0.equilibrium), (250.0, true, false, 0.0));
        let mut w = world();
        let id = add(&mut w, b);
        step(&mut w, 3);
        assert_eq!(w.body(id).unwrap().temperature.unwrap().surface, 250.0);
    }
    // `None`: a catalog planet starts at US's own temperature (Earth's row: 287 K; an unknown name: 290-300 K drawn
    // from `MathS`), authored; every other path snaps to its equilibrium on its first frame, which with no star is
    // the cosmic background.
    for (i, b) in one_of_each(None).into_iter().enumerate() {
        if i == 1 || i == 2 {
            let t0 = b.temperature.unwrap();
            assert!(t0.authored && !t0.needs_initialization);
            if i == 1 {
                assert_eq!(t0.surface, 287.0);
            } else {
                assert!((290.0..300.0).contains(&t0.surface), "{}", t0.surface);
            }
            let mut w = world();
            let id = add(&mut w, b);
            step(&mut w, 3);
            assert_eq!(w.body(id).unwrap().temperature.unwrap().surface, t0.surface);
            continue;
        }
        let t0 = b.temperature.unwrap();
        assert_eq!((t0.surface, t0.authored, t0.needs_initialization), (0.0, false, true));
        let mut w = world();
        let id = add(&mut w, b);
        step(&mut w, 3);
        let t = w.body(id).unwrap().temperature.unwrap();
        assert!(!t.needs_initialization);
        assert!((t.surface - 2.72548).abs() < 1e-3, "{}", t.surface);
    }
}

#[test]
fn every_body_has_buckets_and_heats() {
    // Buckets give a `SurfaceHeatCapacity`, and an impact on the body heats it (therm §5.3, §5.5).
    for b in one_of_each(Some(100.0)) {
        assert!(!b.material_buckets.is_empty());
        let mut w = world();
        let id = add(&mut w, b);
        step(&mut w, 1);
        let t = w.body(id).unwrap().temperature.unwrap();
        assert!(t.surface_heat_capacity > 0.0, "{t:?}");
        let event = ImpactEvent { primary: Some(id), secondary: None, energy_per_step: 1e25, ..Default::default() };
        let pair = PairEntity { impact_event: Some(event), ..Default::default() };
        w.queue(CommandBuffer::CollisionEvents, Command::CreatePair(Box::new(pair)));
        w.play_command_buffer(CommandBuffer::CollisionEvents);
        w.state.advance_time = 60.0;
        crate::usim::thermal::temperature_system(&mut w);
        let t = w.body(id).unwrap().temperature.unwrap();
        assert!(t.impact_power > 0.0 && t.heating_rate > 0.0 && t.surface > 100.0, "{t:?}");
    }
}

#[test]
fn known_bodies_get_their_rows_height_maps() {
    use crate::usim::surface::{HeightMap, HeightMaps};
    // `ubox.db` `Texture3` through `AddBodyAppearance`: map 1 at the default mix 1, offset 0, no flips; map 2 empty
    // and unused (`useHeightMap1 = false`). A planet with a `Texture1` (Earth, Mars) gets no `Randomize`; the Moon
    // does, but its source is set, so its maps are not drawn (fresh-rock.md §2.1).
    let catalog = |name: &'static str| HeightMaps { maps: [HeightMap::Named(name), HeightMap::Blank], ..HeightMaps::default() };
    for (body, mass, radius, map) in [
        ("Earth", 5.97219e24, 6.371e6, "Textures/Planets/earth_height"),
        ("Moon", 7.342e22, 1.7374e6, "Textures/Planets/moon_height"),
        ("Mars", 6.4171e23, 3.3895e6, "Textures/Planets/mars_height"),
    ] {
        let b = from_mass_and_radius(body, mass, radius, None, None, &mut CreationRandom::new(12345)).unwrap();
        let maps = b.height_maps.unwrap();
        assert_eq!(maps, catalog(map), "{body}");
        assert_eq!((maps.use_maps, maps.mix), ([true, false], [1.0, 1.0]));
    }
    // A row with no `Texture3` but a moon's `AutoGenerate` (Triton) is drawn as a rock is.
    let triton = from_mass_and_radius("Triton", 2.139e22, 1.3534e6, None, None, &mut CreationRandom::new(12345)).unwrap();
    assert!(matches!(triton.height_maps.unwrap().maps[0], HeightMap::Planet(1..=16)));
    // The harness's bodies carry none (a recorded body's appearance comes with its save).
    let known = from_known_composition(1e20, 2e5, &[(SILICATE, 1e20)], None, Some(250.0)).unwrap();
    assert!(known.height_maps.is_none());
    // The appearance's stream is its own: shifting it changes no creation draw (albedo, spin, ratio, temperature).
    let mut a = CreationRandom::new(12345);
    let mut b = CreationRandom::new(12345);
    b.planet_appearance.next();
    let made_a = from_mass_and_radius("A rocky planet", 3e24, 6e6, None, None, &mut a).unwrap();
    let made_b = from_mass_and_radius("A rocky planet", 3e24, 6e6, None, None, &mut b).unwrap();
    assert_eq!((a.property_estimate, a.maths), (b.property_estimate, b.maths));
    assert_eq!((made_a.albedo, made_a.angular_velocity, made_a.temperature), (made_b.albedo, made_b.angular_velocity, made_b.temperature));
    assert_ne!(made_a.height_maps, made_b.height_maps);
}
