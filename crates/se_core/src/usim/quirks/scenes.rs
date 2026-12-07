//! The game's set (`Quirks::game()`) in the throws the game plays (P10): each scene stays finite, returns, and does what
//! its fix is for, and prints what differs from US's set (`-- --nocapture`). The recorded scene R3b under the game's set
//! is `acceptance::game`'s; a body joining a running surface grid is `surface::tests::scene`'s.

use glam::DVec3;

use crate::usim::body::Body;
use crate::usim::config::Settings;
use crate::usim::create::{create_neutron_star, create_star, database_to_black_hole, database_to_star, rock, RockMix};
use crate::usim::fragment::BodyOrigin;
use crate::usim::ids::BodyId;
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::stars::scenes::{all_finite, earth, head_on, step, supernovae};
use crate::usim::stars::{StarKind, SupernovaType};
use crate::usim::world::UsWorld;

const SOLAR_MASS: f64 = 1.9891E+30;
const YEAR: f64 = 31557600.0;

/// The two sets, US's first.
const SETS: [(&str, fn() -> Quirks); 2] = [("US", Quirks::universe_sandbox), ("game", Quirks::game)];

/// What a scene left: each starting body's mass (`None`: gone), the supernovae seen, the bodies alive, the total
/// break-up pieces ever made.
#[derive(Debug)]
struct Outcome {
    masses: [Option<f64>; 2],
    supernovae: usize,
    bodies: usize,
    pieces: usize,
}

/// `frames` frames at `speed`, finite throughout and every step returning; `each` sees the world after every frame.
fn play(w: &mut UsWorld, ids: [BodyId; 2], frames: usize, speed: f64, mut each: impl FnMut(&UsWorld)) -> Outcome {
    let (mut novas, mut pieces) = (0, std::collections::HashSet::new());
    for f in 0..frames {
        step(w, speed);
        assert!(all_finite(w), "frame {f}");
        novas += supernovae(w);
        let total = |b: &Body| b.fragment_info.is_some_and(|i| i.origin == BodyOrigin::SelfFragmentation);
        pieces.extend(w.bodies().filter(|(_, b)| total(b)).map(|(id, _)| id));
        each(w);
    }
    Outcome { masses: ids.map(|id| w.body(id).map(|b| b.mass.value)), supernovae: novas, bodies: w.bodies().count(), pieces: pieces.len() }
}

/// `b` thrown head on at `a` (at rest) under each set, printed as `scene`: (set, outcome), `a` first.
fn thrown(scene: &str, a: fn() -> Body, b: fn() -> Body, gap: f64, speed: f64, frames: usize, sim_speed: f64) -> Vec<(&'static str, Outcome)> {
    SETS.iter()
        .map(|&(name, set)| {
            let (mut w, a, b) = head_on(set(), a(), b(), gap, speed);
            let o = play(&mut w, [a, b], frames, sim_speed, |_| {});
            eprintln!("{scene}, {name}: {o:?}");
            (name, o)
        })
        .collect()
}

fn neutron_star() -> Body {
    create_neutron_star(1.4 * SOLAR_MASS, 1e3 * YEAR, 10.0).unwrap()
}

/// An ice ball 15,000 km across: water, 1.77e24 kg, larger but lighter than Earth.
fn ice_ball() -> Body {
    rock(7.5e6, RockMix::Ice, true, Some(250.0)).unwrap()
}

/// The game's catalog Sun (`database_to_star` from the catalog's mass, radius, age, light and temperature).
fn the_sun() -> Body {
    database_to_star("Sun", SOLAR_MASS, 6.955e8, Some(4.6e9 * YEAR), Some(3.828e26), Some(5778.0), None).unwrap()
}

#[test]
fn n1_a_neutron_star_into_earth_survives_it() {
    // FR N1 with N1b: a neutron star of 1.4 Msun (radius 12.9 km) thrown at Earth at 50 km/s. US makes the larger
    // RADIUS the primary, so Earth (or the first of its pieces the star meets) swallows the star. The game's set makes
    // the heavier body the primary: the neutron star lives on and Earth does not outlast it.
    for (set, o) in thrown("N1 neutron star into Earth", earth, neutron_star, 1e7, 50_000.0, 600, 600.0) {
        if set == "game" {
            let star = o.masses[1].expect("the neutron star survives under the game's set");
            assert!(star >= 1.4 * SOLAR_MASS * (1.0 - 1e-9), "{star:e}");
            assert!(o.masses[0].is_none_or(|e| e < star), "the heavier body survives");
        }
    }
}

#[test]
fn n1_an_ice_ball_larger_than_earth_does_not_swallow_it() {
    // FR N1: US makes the larger ice ball the primary and it swallows Earth; the game's set makes Earth the primary.
    assert!(ice_ball().mass.value < earth().mass.value && ice_ball().radius.value > earth().radius.value);
    // After 600 s of merging, US's ice ball has gained (it is swallowing Earth); the game's has lost to Earth.
    let start = ice_ball().mass.value;
    for (set, o) in thrown("N1 ice ball into Earth", earth, ice_ball, 1e6, 10_000.0, 600, 60.0) {
        let earth_mass = o.masses[0].expect("Earth is still there");
        let ice = o.masses[1].unwrap_or(0.0);
        match set {
            "US" => assert!(ice > start, "US: the ice ball is the primary, {ice:e}"),
            _ => assert!(ice < start && earth_mass > ice, "game: Earth is the primary, ice {ice:e}, Earth {earth_mass:e}"),
        }
    }
}

/// Earth hit off centre by a Moon-sized rock at 5 km/s under `q`: Earth's spin (rad/s) and mass after 600 frames.
fn off_centre_merge(q: Quirks) -> (f64, f64) {
    let mut moon = rock(1.7374e6, RockMix::Rock, true, Some(250.0)).unwrap();
    moon.position.value = DVec3::new(6.371e6 + 1.7374e6 + 1e6, 0.8 * 6.371e6, 0.0);
    moon.velocity.value = DVec3::new(-5_000.0, 0.0, 0.0);
    let mut w = UsWorld::new(Settings::default(), q, 60.0);
    let (e, m) = (w.add_body(earth()).unwrap(), w.add_body(moon).unwrap());
    let o = play(&mut w, [e, m], 600, 60.0, |_| {});
    let earth = w.body(e).expect("Earth survives");
    eprintln!("{o:?}, spin {:e}", earth.angular_velocity.value.length());
    (earth.angular_velocity.value.length(), earth.mass.value)
}

#[test]
fn n2_an_off_centre_merge_spins_the_survivor_by_its_new_inertia() {
    // FR N2: US divides the merged angular momentum by the pre-merge moment of inertia, the fix by the post-merge one.
    let start = earth().mass.value;
    let (us, _) = off_centre_merge(Quirks::universe_sandbox());
    let (no_n2, _) = off_centre_merge(Quirks { n2_merge_spin_inertia: false, ..Quirks::game() });
    let (game, mass) = off_centre_merge(Quirks::game());
    eprintln!("N2: spin US {us:e}, game without N2 {no_n2:e}, game {game:e} rad/s; Earth gained {:e} kg", mass - start);
    // A graze: the rock hands Earth some of its mass (most leaves again as fragments), so the post-merge inertia is a
    // few parts in 1e3 larger at most.
    assert!(mass > start, "the rock merged");
    assert!(game < no_n2 && game > 0.99 * no_n2, "the post-merge inertia spins it a little slower: {}", game / no_n2);
}

#[test]
fn n4_a_black_hole_of_5_msun_through_earth_breaks_it_into_more_than_10() {
    // FR N4: a 5 Msun black hole inside Earth (1,000 km from its centre, 1 km/s), then thrown through it at 50 km/s.
    // US leaves the Earth's `BudgetFactor` at 0 (10 pieces); the game's set breaks it into more.
    // FR T3.6 (on in the game's set): US's hole keeps none of what it swallows (no impact event, so its buckets never
    // move and the bucket rebuild undoes the gain); the game's keeps it.
    let hole = || database_to_black_hole(5.0 * SOLAR_MASS).unwrap();
    let start = hole().mass.value;
    for (case, gap, speed) in [("inside", -7.3e6, 1_000.0), ("through", 1e7, 50_000.0)] {
        for (set, o) in thrown(&format!("N4 hole {case}"), earth, hole, gap, speed, 300, 60.0) {
            let end = o.masses[1].expect("the hole stays");
            eprintln!("N4 hole {case}, {set}: the hole gained {:e} kg", end - start);
            if case == "inside" {
                assert_eq!(o.pieces > 10, set == "game", "{set}: {} pieces", o.pieces);
            }
            if set == "game" {
                assert!(end > start && end - start <= earth().mass.value, "game (T3.6): the hole keeps what it swallowed, {end:e}");
            }
        }
    }
}

/// A star made as the game's panel makes a thrown one (`create_star`, a Sun's mass, an age draw of 0.5).
fn thrown_sun() -> Body {
    create_star(SOLAR_MASS, 0.5).unwrap()
}

#[test]
fn a_sun_thrown_into_the_sun() {
    // The P10 brief's question a: a Sun thrown at the catalog Sun at 50 and 500 km/s. stars §5.5
    // (`StellarCollisionSystem.cs:441-483`): two stars meeting deep (lens over 10 % of both volumes, the other over 10 %
    // of the star's mass) are both `SupernovaTriggered`; next frame `StellarDeathSystem` deletes each, under 8 Msun, as
    // a Type Ia (`StellarDeathSystem.cs:345-349`). What is left is the merge's fragments. Under the game's set the same
    // (no switch touches it), but the novas start at the dying stars' own light (FR T3.5 b), not 1 W.
    for speed in [50_000.0, 500_000.0] {
        for &(name, set) in &SETS {
            let (mut w, target, sun) = head_on(set(), the_sun(), thrown_sun(), 1e7, speed);
            let mut novas = Vec::new();
            let mut floors = Vec::new();
            let o = play(&mut w, [target, sun], 600, 600.0, |w| {
                for e in &w.report().events {
                    if let ReportEvent::Supernova { id, kind, .. } = e {
                        novas.push((*id, *kind));
                    }
                }
                floors.extend(w.explosion_shells().map(|(_, s)| s.force.progenitor_luminosity));
            });
            let largest = w.bodies().map(|(_, b)| b).max_by(|a, b| a.radius.value.total_cmp(&b.radius.value)).expect("something is left");
            eprintln!(
                "Sun into Sun at {} km/s, {name}: {o:?}; novas {novas:?}; the largest left: {:e} kg, {:e} m, {} kg/m3 ({:?})",
                speed / 1e3,
                largest.mass.value,
                largest.radius.value,
                largest.density.value,
                StarKind::of(largest)
            );
            assert_eq!(o.supernovae, 2, "{name}: both stars go");
            assert!(o.bodies > 0, "{name}: the merge's fragments are left");
            assert!(o.masses.iter().all(Option::is_none), "{name}: both deleted (Type Ia under 8 Msun)");
            assert!(novas.iter().all(|n| n.1 == SupernovaType::TypeIa), "{name}: {novas:?}");
            let floor = floors.iter().copied().fold(f64::INFINITY, f64::min);
            match name {
                "US" => assert_eq!(floor, 1.0, "US: the nova's floor is 1 W"),
                _ => assert!(floor > 1e25, "game: the dying star's own light, {floor:e} W"),
            }
        }
    }
}

#[test]
fn an_earth_sized_rock_into_the_sun() {
    // The P10 brief's question b: an Earth-sized rock swallowed by the catalog Sun at 50 km/s, 10 s a frame. The
    // Sun's surface temperature jumps (therm §5.5: `TemperatureSystem.cs:501-506` adds `0.1 · EnergyPerStep / delta`
    // of every impact event whose primary it is to its heating, so its equilibrium climbs, and the single-point step,
    // `:1587-1599`, follows by 0.8 of the gap) and returns to the luminosity's temperature once the event is over (the
    // realistic-star snap, `:1594-1598`). No switch of the game's set touches it: the same track under both.
    let rock_earth = || rock(6.371e6, RockMix::Rock, true, Some(288.0)).unwrap();
    let mut tracks = Vec::new();
    for &(name, set) in &SETS {
        let (mut w, sun, r) = head_on(set(), the_sun(), rock_earth(), 1e7, 50_000.0);
        let mut temps = Vec::new();
        let o = play(&mut w, [sun, r], 1200, 600.0, |w| temps.push(w.body(sun).and_then(|b| b.temperature).map_or(f32::NAN, |t| t.surface)));
        let hot: Vec<usize> = (0..temps.len()).filter(|&f| temps[f] > 6000.0).collect();
        let max = temps.iter().copied().fold(0.0f32, f32::max);
        eprintln!(
            "rock into the Sun, {name}: {o:?}; surface max {max} K, above 6,000 K on {} frames ({:?}..{:?}), last {} K",
            hot.len(),
            hot.first(),
            hot.last(),
            temps.last().unwrap()
        );
        assert!(o.masses[0].is_some() && o.masses[1].is_none(), "{name}: the Sun swallows the rock");
        assert!(max > 3e4, "{name}: the impact heats the Sun's surface, {max} K");
        assert!((temps.last().unwrap() - 5778.0).abs() < 50.0, "{name}: back at the Sun's own, {} K", temps.last().unwrap());
        tracks.push(temps);
    }
    let gap = tracks[0].iter().zip(&tracks[1]).map(|(a, b)| ((a - b) / a).abs()).fold(0.0f32, f32::max);
    let first = tracks[0].iter().zip(&tracks[1]).position(|(a, b)| a != b);
    eprintln!("rock into the Sun: the two tracks part at frame {first:?}, by at most {gap:e} relative");
    // The game's other fixes move the rock's fragments and so the Sun's mass in its last digits (1.5e-6 at most).
    assert!(gap < 1e-5, "no switch of the game's set changes the Sun's temperature: {gap:e}");
}
