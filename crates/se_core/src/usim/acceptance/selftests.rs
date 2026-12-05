//! The game's own self-tests that tier 1 can run (`runtime/captures/R7/selftests.csv`; `mod.rs` lists all 29), each
//! with the game's threshold and the value the game measured typed in.

use glam::DVec3;

use crate::usim::body::{Body, Tags};
use crate::usim::config::Settings;
use crate::usim::create::{from_known_composition, from_mass_and_radius, CreationRandom};
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::ids::BodyId;
use crate::usim::materials::{
    determine_celestial_type, sphere_radius, CelestialType, CARBON_DIOXIDE, NITROGEN, OXYGEN, SILICATE, WATER,
};
use crate::usim::quirks::Quirks;
use crate::usim::world::UsWorld;

fn frame(w: &mut UsWorld, speed: f64) {
    w.step_frame(FrameInput {
        delta_time: 1.0 / 60.0,
        smooth_delta_time: 1.0 / 60.0,
        speed,
        budget: SubstepBudget::Unbudgeted,
        fps: 60.0,
        tick_count: 0,
    });
}

/// `Simulation.MakeBodyCompositionMass(material, mass)` (BC §5.3) for one material: made at `radius(M, 2800)` with no
/// tuning-factor signal, so it takes the model's radius in its first frames, and no starting temperature.
fn made_of(material: i32, mass: f64) -> Body {
    let mut b = from_known_composition(mass, sphere_radius(mass, 2800.0), &[(material, mass)], None, None).unwrap();
    b.tags.remove(Tags::DETERMINE_TUNING_FACTOR);
    b
}

#[test]
fn material_transfer_test() {
    // `MaterialTransferTest` (`selftests.csv` R7_4, `MaterialTransferTest.cs`): a Silicate planet of 5.97219e24 kg and
    // four bodies of Nitrogen, Carbon Dioxide, Oxygen and Water (0.25, 0.2, 0.15, 0.1 × 1.4e21 kg) at rest, 1.5, 2.5,
    // 3.5 and 4.5 planet radii away, heating, fragments and phases off; a second of real time later each material's
    // mass in the planet within rel 1e-6 of what fell in. The game measured each exactly (`WithinRelativeError(a=3.5E+20,
    // b=3.5E+20, tol=1E-06)` and so on), and ended with the planet alone (`MaterialTransferTest.bodies.csv`: Planet,
    // 5.97317e24 kg). The directions are `RandomOnUnitSphere` in the game; any four do. `EnablePhases` has no switch in
    // the port: phases only label the buckets' states, and the masses are what is checked.
    let settings = Settings { enable_heating: false, enable_fragments: false, ..Settings::default() };
    // A new `Simulation` runs at one day per real second (arch §5.9); the game took 77 frames (`selftests.csv`).
    let speed = 86400.0;
    let mut w = UsWorld::new(settings, Quirks::universe_sandbox(), speed);
    let planet_body = made_of(SILICATE, 5.97219e24);
    let r = planet_body.radius.value;
    let planet = w.add_body(planet_body).unwrap();
    let materials = [(NITROGEN, 0.25), (CARBON_DIOXIDE, 0.2), (OXYGEN, 0.15), (WATER, 0.1)];
    let directions = [DVec3::X, DVec3::Y, DVec3::Z, DVec3::NEG_X];
    let others: Vec<BodyId> = materials
        .iter()
        .zip(directions)
        .enumerate()
        .map(|(i, (&(m, share), d))| {
            let mut b = made_of(m, share * 1.4e21);
            b.position.value = d * r * (1.5 + i as f64);
            w.add_body(b).unwrap()
        })
        .collect();
    for _ in 0..77 {
        frame(&mut w, speed);
    }
    assert!(others.iter().all(|&id| w.body(id).is_none()), "all four fell in");
    let p = w.body(planet).expect("the planet");
    for (m, share) in materials {
        let in_planet: f64 = p.material_buckets.iter().filter(|b| b.material_id == m).map(|b| b.mass).sum();
        let expected = share * 1.4e21;
        assert!((in_planet - expected).abs() <= 1e-6 * expected, "material {m}: {in_planet:e} kg against {expected:e}");
    }
    let total = 5.97219e24 + 0.7 * 1.4e21;
    assert!((p.mass.value - total).abs() <= 1e-12 * total, "{:e}", p.mass.value);
}

#[test]
fn earth_shrink_test() {
    // `EarthShrinkTest` (`selftests.csv` R7_2, `EarthShrinkTest.cs`): Earth alone (`TestSimulations4.JustEarth`),
    // heating off, `Composition.SimulateRadius = false`, `DisplayRadius = 1`, `DisplayMass = Utilities.Mass(1,
    // DisplayDensity)`; two seconds of real time later Earth is alive and a `Planetoid`. The game passed (no measured
    // value: it checks inline; it ended with one body, `EarthShrinkTest.bodies.csv`). The managed setters write the
    // ECS at once (`CompositionComponent.cs:240-261, 499-533, 535-565`): the `SimulateRadius` tag goes, the target
    // eases the radius to 1 m and sets the mass, and `DisplayDensity` reads the stale `Density` (no density goal).
    let settings = Settings { enable_heating: false, ..Settings::default() };
    // 120 frames at 6 s a frame: the game's 726 s of simulated time over its two seconds.
    let speed = 360.0;
    let mut w = UsWorld::new(settings, Quirks::universe_sandbox(), speed);
    let mut random = CreationRandom::new(12345);
    let earth = w.add_body(from_mass_and_radius("Earth", 5.97219e24, 6371000.0, None, Some(288.0), &mut random).unwrap()).unwrap();
    frame(&mut w, speed);
    {
        let b = w.body_mut(earth).unwrap();
        b.tags.remove(Tags::SIMULATE_RADIUS);
        let (radius, mass, density) = (b.radius.value, b.mass.value, b.density.value);
        let target = b.mass_radius_density_target.as_mut().unwrap();
        target.set_radius(radius, 1.0);
        target.set_mass(mass, 4.1887902047863905 * 1.0f64.powf(3.0) * density);
        target.enabled = true;
    }
    for _ in 0..120 {
        frame(&mut w, speed);
    }
    let b = w.body(earth).expect("Earth is alive");
    let g = w.config().g;
    let ty = determine_celestial_type(b.mass.value, b.radius.value, b.composition.gas_thickness, g);
    assert_eq!(ty, CelestialType::Planetoid, "radius {} m, mass {:e} kg", b.radius.value, b.mass.value);
    assert!((b.radius.value - 1.0).abs() < 1e-9, "{}", b.radius.value);
}

#[test]
fn saturn_j2_test() {
    // `SaturnJ2Test` (`selftests.csv` R7_5, passes in the game; `SaturnJ2Test.cs`): Saturn of the Solar System scene,
    // `J2Enabled` on and `J2Mode = Simulated`, after `UniTask.Delay(200)` (12 frames at 60 fps): `J2.Approximates(0.0163,
    // 0.0025)`, |J2 - 0.0163| <= 0.0025. J2 comes from the shape alone (tidal §5.6: the catalog's spin-only steady
    // shape, `DatabaseToBody.cs:639`, and the composition's moment of inertia); the scene's other bodies raise no
    // shape Saturn's own spin does not, so Saturn is alone here, at the scene's speed of one day a second.
    let k = crate::usim::create::known_body("Saturn").expect("Saturn's row");
    let mut b = from_mass_and_radius("Saturn", k.mass, k.radius, None, None, &mut CreationRandom::new(12345)).unwrap();
    b.attractor.as_mut().expect("an attractor").use_j2 = true;
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 86400.0);
    let id = w.add_body(b).unwrap();
    for _ in 0..12 {
        frame(&mut w, 86400.0);
    }
    let j2 = w.body(id).unwrap().attractor.unwrap().j2value;
    eprintln!("Saturn's J2 after 12 frames: {j2}");
    assert!((j2 - 0.0163).abs() <= 0.0025, "{j2}");
}
