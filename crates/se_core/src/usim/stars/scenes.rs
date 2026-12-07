//! Made stars over a simulated year alone, and the scenes that must behave (the brief of P7b): stars and dead stars
//! thrown into planets and into each other, and a star left to die. Each must stay finite and never hang.

use glam::DVec3;

use super::lookup::{mass_age_gives_radius_temp_luminosity, Table, SOLAR_MASS, YEAR};
use super::{StarKind, StarType};
use crate::usim::body::Body;
use crate::usim::config::Settings;
use crate::usim::create::{
    create_neutron_star, create_star, create_white_dwarf, database_to_black_hole, database_to_star, from_mass_and_radius,
    known_body, CreationRandom,
};
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::ids::BodyId;
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::world::UsWorld;

pub(crate) fn step(w: &mut UsWorld, speed: f64) {
    w.step_frame(FrameInput {
        delta_time: 1.0 / 60.0,
        smooth_delta_time: 1.0 / 60.0,
        speed,
        budget: SubstepBudget::Unbudgeted,
        fps: 60.0,
        tick_count: 0,
    });
}

/// Every body's place, velocity, mass and radius are finite.
pub(crate) fn all_finite(w: &UsWorld) -> bool {
    w.bodies().all(|(_, b)| {
        b.position.value.is_finite() && b.velocity.value.is_finite() && b.mass.value.is_finite() && b.radius.value.is_finite()
    })
}

pub(crate) fn supernovae(w: &UsWorld) -> usize {
    w.report().events.iter().filter(|e| matches!(e, ReportEvent::Supernova { .. })).count()
}

/// `b` alone for a simulated year in 600 frames: finite, alive, no supernova; returns the body at the end.
fn a_year_alone(b: Body) -> Body {
    let speed = 365.25 * 86400.0 * 60.0 / 600.0;
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), speed);
    let id = w.add_body(b).unwrap();
    for f in 0..600 {
        step(&mut w, speed);
        assert!(all_finite(&w), "frame {f}");
        assert_eq!(supernovae(&w), 0, "frame {f}");
        assert!(w.body(id).is_some(), "died at frame {f}");
    }
    let b = w.body(id).unwrap().clone();
    assert!(b.temperature.is_some_and(|t| t.surface.is_finite()));
    b
}

/// A realistic body's radius and luminosity are where its table puts them at its age (within 1 %: the radius slews at
/// the sound speed, the age moved a frame on since the lookup).
fn on_its_table(b: &Body, ty: StarType) {
    let r = mass_age_gives_radius_temp_luminosity(b.age.value, b.mass.value, &Table::of(ty, &Quirks::universe_sandbox()));
    let l = b.luminosity.unwrap().value;
    assert!((l / r.luminosity - 1.0).abs() < 1e-2, "{} Msun: L {l:e} against {:e}", b.mass.value / SOLAR_MASS, r.luminosity);
    assert!((b.radius.value / r.radius - 1.0).abs() < 1e-2, "{} Msun: R {} against {}", b.mass.value / SOLAR_MASS, b.radius.value, r.radius);
}

#[test]
#[ignore = "about 15 s in a debug build: run with --release --include-ignored"]
fn made_stars_are_stable_for_a_year() {
    // Stars 0.08 to 10.9 Msun (`create_star`'s range: from 11 Msun US's star dies at once).
    for msun in [0.08, 0.2, 1.0, 5.0, 10.9] {
        let b = a_year_alone(create_star(msun * SOLAR_MASS, 0.0).unwrap());
        assert_eq!(StarKind::of(&b), Some(StarKind::Star));
        let s = b.stellar_state.unwrap();
        assert!(s.realistic && !s.evolved, "{msun}");
        on_its_table(&b, s.ty);
    }
    // White dwarfs 0.2 to 1.35 Msun at 1 Gyr.
    for msun in [0.2, 0.6, 1.0, 1.35] {
        let b = a_year_alone(create_white_dwarf(msun * SOLAR_MASS, 1e9 * YEAR).unwrap());
        assert_eq!(StarKind::of(&b), Some(StarKind::WhiteDwarf));
        on_its_table(&b, StarType::WhiteDwarf);
    }
    // Neutron stars 1.1 to 1.95 Msun at 1 kyr.
    for msun in [1.1, 1.4, 1.95] {
        let b = a_year_alone(create_neutron_star(msun * SOLAR_MASS, 1e3 * YEAR, 10.0).unwrap());
        assert_eq!(StarKind::of(&b), Some(StarKind::NeutronStar));
        on_its_table(&b, StarType::NeutronStar);
    }
    // Black holes 3 to 1e9 Msun: the radius pinned to the Schwarzschild radius, no light.
    for msun in [3.0, 1e3, 1e9] {
        let b = a_year_alone(database_to_black_hole(msun * SOLAR_MASS).unwrap());
        assert_eq!(StarKind::of(&b), Some(StarKind::BlackHole));
        let rs = 2.0 * 6.6740831E-11 * b.mass.value * 1.1126500560536185E-17;
        assert_eq!(b.radius.value, rs);
        assert_eq!(b.luminosity.unwrap().value, 0.0);
    }
}

#[test]
fn create_refuses_what_is_not_safe() {
    let m = SOLAR_MASS;
    assert!(create_star(0.05 * m, 0.0).is_err() && create_star(11.0 * m, 0.0).is_err(), "outside 0.08 to 11 Msun");
    assert!(create_star(m, 1.0).is_err() && create_star(f64::NAN, 0.5).is_err());
    assert!(create_white_dwarf(1.4 * m, 1e9 * YEAR).is_err(), "above 1.39 Msun");
    assert!(create_neutron_star(2.0 * m, 1e3 * YEAR, 10.0).is_err(), "evolved at 2 Msun");
    assert!(database_to_black_hole(0.0).is_err() && database_to_black_hole(f64::INFINITY).is_err());
    // The safe ends are made.
    assert!(create_star(10.9 * m, 0.999).is_ok() && create_white_dwarf(1.39 * m, 1e9 * YEAR).is_ok());
    assert!(create_neutron_star(1.95 * m, 1e3 * YEAR, 10.0).is_ok());
}

// ---- Scenes ------------------------------------------------------------------------------------------------------

/// US's catalog Earth at rest at the origin, 288 K.
pub(crate) fn earth() -> Body {
    let k = known_body("Earth").unwrap();
    from_mass_and_radius("Earth", k.mass, k.radius, None, Some(288.0), &mut CreationRandom::new(12345)).unwrap()
}

/// `a` at rest at the origin, `b` `gap` m beyond their touching distance on +x, moving at `speed` m/s toward it.
pub(crate) fn head_on(quirks: Quirks, a: Body, mut b: Body, gap: f64, speed: f64) -> (UsWorld, BodyId, BodyId) {
    let mut w = UsWorld::new(Settings::default(), quirks, 60.0);
    b.position.value = DVec3::new(a.radius.value + b.radius.value + gap, 0.0, 0.0);
    b.velocity.value = DVec3::new(-speed, 0.0, 0.0);
    let (a, b) = (w.add_body(a).unwrap(), w.add_body(b).unwrap());
    (w, a, b)
}

/// `frames` frames at `speed`, finite throughout; the supernovae seen.
fn run(w: &mut UsWorld, frames: usize, speed: f64) -> usize {
    let mut seen = 0;
    for f in 0..frames {
        step(w, speed);
        assert!(all_finite(w), "frame {f}");
        seen += supernovae(w);
    }
    seen
}

#[test]
fn a_sun_like_star_thrown_into_earth() {
    // stars §8 (c) the other way round: no supernova (Earth is under 10 % of the star's mass); the star ends with the
    // Earth's mass (the gain kept only by the bucket move, with no black hole none is lost) and keeps shining.
    let (mut w, earth, star) = head_on(Quirks::universe_sandbox(), earth(), create_star(SOLAR_MASS, 0.5).unwrap(), 1e7, 50_000.0);
    assert_eq!(run(&mut w, 300, 60.0), 0);
    let s = w.body(star).expect("the star survives");
    assert!(s.luminosity.unwrap().value > 1e26);
    assert!(w.body(earth).is_none_or(|e| e.mass.value < 5.97e24), "the Earth goes into the star");
}

#[test]
fn earth_thrown_into_the_sun() {
    // stars §8 (c): the mass test `5.972e24 > 0.1 · 1.9891e30` fails: never a supernova; the Sun eases (it is
    // `AffectedByCollision` while the impact lives).
    let sun = create_star(SOLAR_MASS, 0.5).unwrap();
    let (mut w, sun, earth) = head_on(Quirks::universe_sandbox(), sun, earth(), 1e7, 50_000.0);
    let mut affected = false;
    for _ in 0..300 {
        assert_eq!(run(&mut w, 1, 60.0), 0);
        affected |= w.body(sun).and_then(|b| b.stellar_state).is_some_and(|s| s.affected_by_collision);
    }
    assert!(affected, "the hit eases the Sun");
    assert!(w.body(earth).is_none_or(|e| e.mass.value < 5.97e24));
}

#[test]
fn two_suns_merging() {
    // stars §8 (b): two Suns meeting deep (lens over 10 % of both volumes) both go Type Ia on the next frame: both
    // deleted, two novas.
    let (mut w, a, b) = head_on(Quirks::universe_sandbox(), create_star(SOLAR_MASS, 0.5).unwrap(), create_star(SOLAR_MASS, 0.5).unwrap(), 1e7, 500_000.0);
    let novas = run(&mut w, 600, 600.0);
    assert_eq!(novas, 2, "both stars went Type Ia");
    assert!(w.body(a).is_none() && w.body(b).is_none());
    assert!(w.explosion_shells().all(|(_, s)| s.nova.is_some()));
}

#[test]
fn a_neutron_star_through_earth() {
    let ns = create_neutron_star(1.4 * SOLAR_MASS, 1e3 * YEAR, 10.0).unwrap();
    let (mut w, _, ns) = head_on(Quirks::universe_sandbox(), earth(), ns, 1e7, 50_000.0);
    assert_eq!(run(&mut w, 300, 60.0), 0);
    assert!(w.bodies().count() > 0);
    let _ = ns;
}

#[test]
fn a_black_hole_of_5_msun_through_earth() {
    // FR T3.6 and N4, each off and on. The hole stays a black hole, its radius its Schwarzschild radius. T3.6: US's
    // hole keeps none of the Earth it swallows (no ImpactEvent, so its buckets are not moved and the rebuild undoes the
    // gain); the fix keeps it. N4: inside the Earth, US's hole leaves the Earth's `BudgetFactor` at 0, so it breaks into
    // at most 10 pieces; the fix lets it break into more.
    let earth_mass = earth().mass.value;
    let pass = |t3_6: bool, n4: bool, inside: bool| {
        let q = Quirks { t3_6_black_hole_mass_gain: t3_6, n4_black_hole_budget_factor: n4, ..Quirks::universe_sandbox() };
        let hole = database_to_black_hole(5.0 * SOLAR_MASS).unwrap();
        let start = hole.mass.value;
        // N4's case: the hole already inside the Earth (1,000 km from its centre, 1 km/s); T3.6's: thrown in at 50 km/s.
        let (mut w, _, hole) = if inside { head_on(q, earth(), hole, -7.3e6, 1_000.0) } else { head_on(q, earth(), hole, 1e7, 50_000.0) };
        // The Earth's total-fragmentation pieces (`SelfFragmentation`), each counted once.
        let mut pieces = std::collections::HashSet::new();
        for f in 0..300 {
            step(&mut w, 60.0);
            assert!(all_finite(&w), "frame {f}");
            assert_eq!(supernovae(&w), 0);
            let total = |b: &&Body| b.fragment_info.is_some_and(|i| i.origin == crate::usim::fragment::BodyOrigin::SelfFragmentation);
            pieces.extend(w.bodies().filter(|(_, b)| total(b)).map(|(id, _)| id));
        }
        let pieces = pieces.len();
        let h = w.body(hole).expect("the hole stays");
        assert_eq!(StarKind::of(h), Some(StarKind::BlackHole));
        assert!((h.radius.value / 14770.8954 - 1.0).abs() < 1e-6, "FR T3.6: Rs 14770.8954 m, {}", h.radius.value);
        eprintln!("t3_6 {t3_6} n4 {n4}: gained {:e} kg, at most {pieces} pieces", h.mass.value - start);
        (h.mass.value - start, pieces)
    };
    let (us_gain, _) = pass(false, false, false);
    let (fixed_gain, _) = pass(true, false, false);
    let (_, us_pieces) = pass(false, false, true);
    let (_, n4_pieces) = pass(false, true, true);
    assert_eq!(us_gain, 0.0, "US (T3.6 off): the swallowed Earth's mass is undone by the bucket rebuild");
    assert!(fixed_gain > 0.0 && fixed_gain <= earth_mass, "T3.6 on: the hole keeps what it swallowed, {fixed_gain:e}");
    assert_eq!(us_pieces, 10, "US (N4 off): BudgetFactor 0, the floor of 10 pieces");
    assert!(n4_pieces > 10, "N4 on: more than 10 pieces, {n4_pieces}");
}

#[test]
#[ignore = "about 20 s in a debug build: run with --release --include-ignored"]
fn a_20_msun_star_dies_into_a_supernova_and_its_remnant() {
    // stars §5.6: a realistic 20 Msun star (above the table: evolved on its first evolution frame) goes Type II on the
    // frame after; its shell passes its old radius at c/10 and the body becomes a 3 Msun neutron star (20 Msun leaves
    // exactly 3.0, stars §5.6). Made by hand, as stars §8 (d)'s 25 Msun star is.
    let mut star = create_star(10.0 * SOLAR_MASS, 0.0).unwrap();
    star.mass.value = 20.0 * SOLAR_MASS;
    for bucket in star.material_buckets.iter_mut() {
        bucket.mass *= 2.0;
    }
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
    let id = w.add_body(star).unwrap();
    let mut novas = Vec::new();
    for f in 0..600 {
        step(&mut w, 600.0);
        assert!(all_finite(&w), "frame {f}");
        novas.extend(w.report().events.iter().filter_map(|e| match e {
            ReportEvent::Supernova { kind, .. } => Some(*kind),
            _ => None,
        }));
    }
    assert_eq!(novas, [super::SupernovaType::TypeII]);
    let b = w.body(id).expect("the remnant");
    assert_eq!(StarKind::of(b), Some(StarKind::NeutronStar));
    assert!((b.mass.value / (3.0 * SOLAR_MASS) - 1.0).abs() < 1e-9, "{}", b.mass.value / SOLAR_MASS);
    assert!(b.radius.value < 2e4, "{}", b.radius.value);
}

// ---- FR §3's switches of these sections, one test each ------------------------------------------------------------

/// A world with a gridless Earth at rest and a nova shell of `luminosity` W 1 AU away (radius 1e9 m, growing at c/10,
/// dissipating after a few frames at a day a frame: mass 1e14 kg against 1e-20 kg/m³... made thin so it goes at once).
fn earth_and_a_nova(quirks: Quirks, mass: f64) -> (UsWorld, BodyId) {
    use crate::usim::explosion::{ExplosionForce, ExplosionShell, NovaShell};
    let mut w = UsWorld::new(Settings::default(), quirks, 60.0);
    let id = w.add_body(earth()).unwrap();
    step(&mut w, 60.0);
    let shell = ExplosionShell {
        position: DVec3::new(1.495978707e11, 0.0, 0.0),
        velocity: DVec3::ZERO,
        force: ExplosionForce {
            outer_radius: 1e9,
            expansion_speed: 29979245.8,
            mass,
            wave_front_ratio: 0.01,
            dissipation_limit: 1E-20,
            progenitor_luminosity: 1e30,
            ..Default::default()
        },
        nova: Some(NovaShell { luminosity: 1e30, progenitor: id, kind: super::SupernovaType::TypeIa, total_cloud_mass: 0.0 }),
    };
    w.create_shell(shell);
    (w, id)
}

#[test]
fn t3_2_nova_flux_reset() {
    // FR T3.2: US's `NovaFlux` only grows while a nova shines and stays when it is gone, and the light is counted in
    // `StellarFlux` too; the fix resets it each frame (0 once the shell is gone) and counts it once.
    let flux = |w: &UsWorld, id| w.body(id).unwrap().temperature.unwrap();
    for fix in [false, true] {
        let (mut w, id) = earth_and_a_nova(Quirks { t3_2_nova_flux_reset: fix, ..Quirks::universe_sandbox() }, 1e40);
        step(&mut w, 60.0);
        let first = flux(&w, id);
        step(&mut w, 60.0);
        let second = flux(&w, id);
        assert!(first.nova_flux > 0.0);
        if fix {
            assert!(second.nova_flux < 1.5 * first.nova_flux, "reset each frame");
            assert_eq!(second.stellar_flux, 0.0, "counted once");
        } else {
            assert!(second.nova_flux > 1.5 * first.nova_flux, "grows");
            assert!(second.stellar_flux > 0.0, "counted twice");
        }
        // The shell gone (made thin enough to dissipate): US keeps the flux, the fix falls to 0.
        let (mut w, id) = earth_and_a_nova(Quirks { t3_2_nova_flux_reset: fix, ..Quirks::universe_sandbox() }, 1e5);
        for _ in 0..3 {
            step(&mut w, 60.0);
        }
        assert_eq!(w.explosion_shells().count(), 0);
        assert_eq!(flux(&w, id).nova_flux == 0.0, fix);
    }
}

#[test]
fn t3_5_nova_luminosity_floor() {
    // FR T3.5 (b): a Type Ia's shell starts at `ProgenitorLuminosity` 1 W in US (`l_before − l_after` is 0); the fix
    // gives it the dying star's own light.
    for fix in [false, true] {
        let q = Quirks { t3_5_nova_luminosity_floor: fix, ..Quirks::universe_sandbox() };
        let (mut w, _, _) = head_on(q, create_star(SOLAR_MASS, 0.5).unwrap(), create_star(SOLAR_MASS, 0.5).unwrap(), 1e7, 500_000.0);
        let mut floor = None;
        for _ in 0..600 {
            step(&mut w, 600.0);
            if let Some((_, s)) = w.explosion_shells().next() {
                floor = Some(s.force.progenitor_luminosity);
                break;
            }
        }
        let floor = floor.expect("a nova");
        if fix {
            // The drawn Sun-like star's own light (0.24 Lsun at its age).
            assert!(floor > 1e25, "{floor}");
        } else {
            assert_eq!(floor, 1.0);
        }
    }
}

#[test]
fn t3_7_affected_by_collision() {
    // FR T3.7: (a) a body of exactly the star line's mass gets star components with the fix (`>=`), none in US (`>`);
    // (b) `AffectedByCollision` with no impact event anywhere stays set in US and is reset by the fix.
    for fix in [false, true] {
        let q = Quirks { t3_7_affected_by_collision: fix, ..Quirks::universe_sandbox() };
        let mut w = UsWorld::new(Settings::default(), q, 60.0);
        let mut b = Body::new(crate::usim::body::BodyKind::Celestial);
        b.mass.value = super::STAR_MASS_LINE;
        b.radius.value = 7e7;
        let line = w.add_body(b).unwrap();
        let mut s = create_star(SOLAR_MASS, 0.5).unwrap();
        s.position.value = DVec3::new(1e12, 0.0, 0.0);
        let star = w.add_body(s).unwrap();
        step(&mut w, 60.0);
        w.body_mut(star).unwrap().stellar_state.as_mut().unwrap().affected_by_collision = true;
        step(&mut w, 60.0);
        assert_eq!(w.body(line).unwrap().stellar_state.is_some(), fix);
        assert_eq!(w.body(star).unwrap().stellar_state.unwrap().affected_by_collision, !fix);
    }
}

// FR T3.6's test is `collide::tests::t3_6_material_transfer_visits_every_pair` (its code is the collision's; the black-hole
// pair is visited with the fix). A rock thrown at a hole is torn apart by the tides long before it is swallowed.

#[test]
fn a_sun_thrown_into_the_catalog_sun_dims_only_as_it_loses_mass() {
    // core-L item 6 (the review of P7b-game: "the Sun dimmed from 0.995 to 0.33 suns before contact"). The game's Sun
    // (SE's mass, radius, light, 5778 K, 4.6 Gyr) with a thrown 1 Msun star coming at 500 km/s from 3e6 km, 1000x. Its
    // light does not move before the two touch (the age's 1e-14 a frame aside); from then `StellarEvolutionSystem` (stars §5.4) reads it off the table at
    // its falling mass (`TransferMassSystem`, coll §5.4, gives it to the other star): US's own rule, under both sets. The
    // game's set only starts it at once: by FR N1 the heavier body is the primary, and the thrown star (US's solar mass,
    // 1.9891e30 kg) outweighs SE's Sun (1.9885e30 kg) by 0.03 %, so the Sun is the secondary from the first contact; in
    // US's set the larger radius (the Sun's) is the primary.
    for (q, sun_first) in [(Quirks::universe_sandbox(), true), (Quirks::game(), false)] {
        let sun = database_to_star("Sun", 1.9885e30, 6.957e8, Some(4.6e9 * YEAR), Some(3.828e26), Some(5778.0), None).unwrap();
        let start = sun.luminosity.unwrap().value;
        let mut star = create_star(SOLAR_MASS, 0.5).unwrap();
        star.position.value = DVec3::new(3e9, 0.0, 0.0);
        star.velocity.value = DVec3::new(-5e5, 0.0, 0.0);
        let mut w = UsWorld::new(Settings::default(), q, 1000.0);
        let (s, t) = (w.add_body(sun).unwrap(), w.add_body(star).unwrap());
        let (mut contact, mut last) = (None, None);
        for f in 0..400 {
            step(&mut w, 1000.0);
            assert!(all_finite(&w), "frame {f}");
            contact = contact.or_else(|| {
                w.report().events.iter().find_map(|e| match *e {
                    ReportEvent::ContactStarted { primary, secondary } if [primary, secondary] == [s, t] || [primary, secondary] == [t, s] => Some((f, primary)),
                    _ => None,
                })
            });
            let Some(b) = w.body(s) else { break };
            let l = b.luminosity.unwrap().value;
            if contact.is_none() {
                // Only the age moves it (3,000 s a frame against 4.6 Gyr).
                assert!((l / start - 1.0).abs() < 1e-12, "frame {f}: the light moved before contact: {l:e} against {start:e}");
            }
            last = Some((l, b.mass.value, mass_age_gives_radius_temp_luminosity(b.age.value, b.mass.value, &Table::of(StarType::Regular, &q)).luminosity));
        }
        let (f, primary) = contact.expect("they touch");
        let (l, m, table) = last.unwrap();
        eprintln!("first contact frame {f}; last light {:.3} of the start at {:.3} of its mass, the table's {:.3}", l / start, m / 1.9885e30, table / start);
        assert_eq!(primary == s, sun_first);
        assert!(l < 0.5 * start && m < 0.9 * 1.9885e30, "dimmed as it lost mass");
        // The table's light at its mass, a frame behind it: the light is looked up before the frame's transfer (the
        // collision group runs after `StellarEvolutionSystem`) and eased while the hit lasts (`AffectedByCollision`).
        assert!((l / table - 1.0).abs() < 0.2, "the table's light at its mass: {l:e} against {table:e}");
    }
}

#[test]
fn a_star_into_the_sun_leaves_its_impact_fragments() {
    // Task V-core item 3 (the review's `throw place star 1 2100000000 0 0 -1000000 0 0 Sun` at 1000x, which left "a body
    // of 7.5e27 kg"): both stars go Type Ia on meeting deep (stars §8 (b); `StellarCollisionSystem.cs:441-483`,
    // `StellarDeathSystem.cs:345-349`), but the contact before it already made impact fragments of star matter
    // (`ImpactEventFragmentationSystem`, frag §5.1-§5.3), and nothing in US removes those with the stars: 220 under
    // US's set, 189 under the game's, the heaviest 7.5e27 kg (0.4 % of a Sun), gas at 8-11 kg/m³, expanding. The game
    // takes the heaviest piece left as the collision's main body: that is the body the review saw.
    use crate::usim::fragment::BodyOrigin;
    for (q, born) in [(Quirks::universe_sandbox(), 220), (Quirks::game(), 189)] {
        let sun = database_to_star("Sun", 1.9885e30, 6.957e8, Some(4.6e9 * YEAR), Some(3.828e26), Some(5778.0), None).unwrap();
        let mut star = create_star(SOLAR_MASS, 0.5).unwrap();
        star.position.value = DVec3::new(2.1e9, 0.0, 0.0);
        star.velocity.value = DVec3::new(-1e6, 0.0, 0.0);
        let mut w = UsWorld::new(Settings::default(), q, 1000.0);
        let (s, t) = (w.add_body(sun).unwrap(), w.add_body(star).unwrap());
        let (mut novas, mut after) = (0, 0);
        for f in 0..560 {
            step(&mut w, 1000.0);
            assert!(all_finite(&w), "frame {f}");
            after += w.report().events.iter().filter(|e| novas > 0 && matches!(e, ReportEvent::BodyAdded { .. })).count();
            novas += supernovae(&w);
        }
        assert_eq!(novas, 2, "both stars went Type Ia");
        assert!(w.body(s).is_none() && w.body(t).is_none());
        assert_eq!(after, 0, "nothing is born after the novas");
        let left: Vec<&Body> = w.bodies().map(|(_, b)| b).collect();
        assert_eq!(left.len(), born, "the impact fragments left");
        assert!(left.iter().all(|b| b.fragment_info.is_some_and(|i| i.origin == BodyOrigin::ImpactFragmentation) && b.density.is_gas()));
        let heaviest = left.iter().map(|b| b.mass.value).fold(0.0, f64::max);
        assert!(heaviest > 7.4e27 && heaviest < 7.6e27, "{heaviest:e}");
    }
}
