//! The tests of the stars in `worlds/` (P7b-game): making each kind and the redraw rule, runs repeating, a star as a
//! target, the suns following their stars, which stars are suns, and the stellar wind's puffs.

use se_core::usim::rng::NRandom;
use se_core::usim::world::BodyEdit;
use se_core::usim::{Body, StarKind};

use super::collision::{is_puff, star_light};
use super::make::with_age_draws;
use super::suns::system_suns;
use super::target::StarSpec;
use super::tests::{Game, rock_at, spec, spec_in, system};
use super::*;
use crate::throw::{BodyOverride, StarLight};

const SUN: f64 = tune::US_SOLAR_MASS_KG;

/// A star-like body of `kind` and `mass` (solar masses) thrown from `place` at rest.
fn star_at(kind: StarKind, mass: f64, place: DVec3) -> Throw {
    Throw { make: Make::Star(kind, mass * SUN), ..rock_at(place, DVec3::ZERO) }
}

/// Each kind is made across its panel range, as its kind, at its mass; just outside the range it is refused, saying the
/// range.
#[test]
fn each_kind_is_made_across_its_range_and_refused_outside_it() {
    let cases: [(StarKind, &[f64], [f64; 2]); 4] = [
        (StarKind::Star, &[0.08, 0.2, 1.0, 5.0, 10.0, 10.99], [0.079, 11.0]),
        (StarKind::WhiteDwarf, &[0.2, 0.6, 1.0, 1.35], [0.19, 1.36]),
        (StarKind::NeutronStar, &[1.1, 1.4, 1.95], [1.09, 1.96]),
        (StarKind::BlackHole, &[3.0, 5.0, 1.0e3, 1.0e9], [2.99, 1.01e9]),
    ];
    for (kind, inside, outside) in cases {
        for &m in inside {
            let mut thread = thread_stream("Earth");
            let b = make_star(kind, m * SUN, &mut thread).unwrap_or_else(|e| panic!("{kind:?} {m}: {e}"));
            assert_eq!(StarKind::of(&b), Some(kind), "{m}");
            assert!(b.radius.value > 0.0 && b.radius.value.is_finite(), "{kind:?} {m}: radius {}", b.radius.value);
            assert!((b.mass.value / (m * SUN) - 1.0).abs() < 0.05, "{kind:?} {m}: {} kg", b.mass.value);
        }
        let (lo, hi) = tune::star_mass_range_suns(kind);
        for m in outside {
            let e = make_star(kind, m * SUN, &mut thread_stream("Earth")).unwrap_err();
            assert!(e.contains(&format!("{lo} to {hi} solar masses")), "{kind:?} {m}: {e}");
        }
    }
    // A black hole's radius is 0.99999 of its Schwarzschild radius: 14.77 km at 5 solar masses.
    let hole = make_star(StarKind::BlackHole, 5.0 * SUN, &mut thread_stream("Earth")).unwrap();
    assert!((hole.radius.value - 14_772.0).abs() < 5.0, "{}", hole.radius.value);
}

/// The redraw rule: a refused age draw is drawn again from the same stream, at most eight times in all; then the last
/// refusal is the answer and the stream has moved on by exactly those draws.
#[test]
fn a_refused_age_is_drawn_again_eight_times_at_most() {
    let start = NRandom::new(77);
    let draws = |n: usize| {
        let mut t = start;
        (0..n).map(|_| t.next_double()).collect::<Vec<_>>()
    };
    // Refused twice, made on the third draw, from the third number of the stream.
    let (mut thread, mut seen) = (start, Vec::new());
    let made = with_age_draws(&mut thread, |u| {
        seen.push(u);
        if seen.len() < 3 { Err("refused") } else { Ok(u) }
    });
    assert_eq!(made, Ok(draws(3)[2]));
    assert_eq!(seen, draws(3));
    // Always refused: eight draws, the last refusal.
    let (mut thread, mut n) = (start, 0);
    let made: Result<f64, usize> = with_age_draws(&mut thread, |_| {
        n += 1;
        Err(n)
    });
    assert_eq!((made, n), (Err(tune::MAX_AGE_DRAWS), tune::MAX_AGE_DRAWS));
    let mut after = start;
    for _ in 0..tune::MAX_AGE_DRAWS {
        after.next_double();
    }
    assert_eq!(thread, after);
}

/// Runs repeat: the same throws give the same bodies; each throw takes the stream's next draws (two Suns in a row
/// differ), the ones `make_star` gives from the stream a new collision starts with.
#[test]
fn the_same_star_throws_give_the_same_bodies() {
    let earth = spec(3, "Earth", 5.972e24, 6.371e6);
    let run = || {
        let mut w = ThrowWorlds::default();
        for (k, z) in [(StarKind::Star, 1.0e10), (StarKind::Star, -1.0e10), (StarKind::NeutronStar, 2.0e10)] {
            let mass = if k == StarKind::Star { 1.0 } else { 1.4 };
            w.throw(earth.obj, Some(&earth), &star_at(k, mass, DVec3::new(0.0, 0.0, z)), 600.0, UPos::ZERO).unwrap();
        }
        let c = &mut w.collisions[0];
        let ids: Vec<BodyId> = c.thrown.iter().map(|t| t.0).collect();
        ids.into_iter().map(|id| c.world().body(id).cloned().unwrap()).collect::<Vec<Body>>()
    };
    let (a, b) = (run(), run());
    let key = |x: &Body| (x.radius.value.to_bits(), x.mass.value.to_bits(), x.age.value.to_bits(), x.angular_velocity.value.to_array().map(f64::to_bits));
    assert_eq!(a.iter().map(key).collect::<Vec<_>>(), b.iter().map(key).collect::<Vec<_>>());
    assert_ne!(a[0].age.value, a[1].age.value, "each star takes the stream's next draw");
    let mut thread = thread_stream("Earth");
    let first = make_star(StarKind::Star, SUN, &mut thread).unwrap();
    let second = make_star(StarKind::Star, SUN, &mut thread).unwrap();
    assert_eq!((key(&first), key(&second)), (key(&a[0]), key(&a[1])));
}

/// The Sun as the collision's target: made by `database_to_star` with the catalog's radius, its override carries the
/// body's light every frame; when it dies (here made far heavier than its age allows: the core's stellar death turns
/// the same body into a remnant) its override goes, light and all, and the remnant carries on as the main body, a thrown
/// body of its kind.
#[test]
fn a_star_targets_light_is_written_each_frame_and_gone_when_it_dies() {
    let cat = system();
    let sun = TargetSpec {
        star: Some(StarSpec { kind: StarKind::Star, luminosity_w: 3.828e26, temperature_k: 5772.0, age_s: None }),
        ..spec_in(&cat, "Sun", 1.989e30, 6.957e8)
    };
    let none = BodyOverrides::default();
    let mut w = ThrowWorlds::default();
    let mut game = Game::new();
    w.throw(sun.obj, Some(&sun), &rock_at(DVec3::new(0.0, 0.0, 1.0e11), DVec3::ZERO), game.rate, UPos::ZERO).unwrap();
    let mut lights = Vec::new();
    for _ in 0..30 {
        assert!(game.lit_frame(&mut w, &cat, &none).is_empty());
        let c = &mut w.collisions[0];
        let shown = c.shown(UPos::ZERO);
        let o = c.target_override(&shown);
        let body = c.main_body().unwrap();
        assert_eq!(StarKind::of(body), Some(StarKind::Star));
        assert_eq!(o.star, Some(star_light(body)));
        assert!(!o.gone && (o.radius_m / sun.radius_m - 1.0).abs() < 1e-3, "{}", o.radius_m);
        lights.push(o.star.unwrap());
    }
    assert!(lights.iter().all(|l| l.luminosity_w > 1.0e26 && l.temperature_k > 4000.0), "{:?}", lights.last());
    assert_eq!(w.collisions[0].suns.as_ref().map(Vec::len), Some(0), "a star thrown at is no sun of its own world");
    // Made 9 times heavier than its age allows: it dies.
    let c = &mut w.collisions[0];
    let main = c.main;
    c.world().edit(main, BodyEdit::TargetMass(9.0 * SUN)).unwrap();
    let mut died = None;
    for frame in 0..60 {
        assert!(game.lit_frame(&mut w, &cat, &none).is_empty(), "frame {frame}");
        let c = &mut w.collisions[0];
        if !c.target_alive() {
            died = Some(frame);
            break;
        }
    }
    assert!(died.is_some(), "the Sun never died");
    let c = &mut w.collisions[0];
    let shown = c.shown(UPos::ZERO);
    let o = c.target_override(&shown);
    assert!(o.gone && o.star.is_none());
    let left = c.main_body().map(StarKind::of);
    assert!(matches!(left, Some(Some(StarKind::WhiteDwarf | StarKind::NeutronStar | StarKind::BlackHole))), "{left:?}");
    assert!(c.others().any(|(id, _, k)| id == main && k == Kind::Thrown), "what is left is drawn as a thrown body");
}

/// A catalog white dwarf (Sirius B), neutron star and black hole thrown at are each made by the core's function for
/// their kind, carry their light in their override (a black hole none), and stay alive as what they are; the arrival
/// guard watches a rock closing on a planet but never one closing on a black hole.
#[test]
fn catalog_dead_stars_as_targets_are_made_as_their_kind() {
    let mut cat = Catalog::new();
    cat.load_sc(
        "Star \"Sirius\" { RA 6.75 Dec -16.7 Dist 2.64 Class \"A1V\" MassSol 2.06 }
Star \"Sirius B\" { ParentBody \"Sirius\" Class \"DA2\" MassSol 1.018 Radius 5800 Orbit { SemiMajorAxis 20 Period 50 } }
Star \"Pulsar\" { RA 3 Dec 4 Dist 300 Class \"Q\" MassSol 1.4 Radius 12 }
Star \"Hole\" { RA 4 Dec 5 Dist 30 Class \"X\" MassSol 8 Radius 24 }
",
        "t.sc",
    );
    cat.finalize();
    let none = BodyOverrides::default();
    let mut game = Game::new();
    for (name, kind, mass) in [("Sirius B", StarKind::WhiteDwarf, 1.018), ("Pulsar", StarKind::NeutronStar, 1.4), ("Hole", StarKind::BlackHole, 8.0)] {
        let obj = cat.find(name).unwrap();
        let star = super::target::star_spec(&cat, obj);
        assert_eq!(star.map(|s| s.kind), Some(kind), "{name}");
        let target = TargetSpec { star, spin: DVec3::ZERO, ..spec_in(&cat, name, mass * se_core::units::SOLAR_MASS_KG, 1.0e7) };
        let mut w = ThrowWorlds::default();
        // A rock 100,000 km out falling in at 300 km/s: closing.
        w.throw(obj, Some(&target), &rock_at(DVec3::new(0.0, 0.0, 1.0e8), DVec3::new(0.0, 0.0, -3.0e5)), game.rate, UPos::ZERO).unwrap();
        game.lit_frame(&mut w, &cat, &none);
        let c = &mut w.collisions[0];
        assert_eq!(c.target_kind, Some(kind), "{name}");
        assert!(c.target_alive(), "{name}");
        let body = c.main_body().unwrap();
        assert_eq!(StarKind::of(body), Some(kind), "{name}");
        let shown = c.shown(UPos::ZERO);
        let o = c.target_override(&shown);
        assert_eq!(o.star.is_some(), kind != StarKind::BlackHole, "{name}: {:?}", o.star);
        assert_eq!(c.arrival_limit().is_some(), kind != StarKind::BlackHole, "{name}: the guard on a closing rock");
    }
}

/// The stars review's items 1 and 3: a catalog white dwarf is made at its catalog age, so it keeps the catalog's light
/// (Sirius B at 0.23 Gyr: 0.0117 suns against the catalog's 0.0115), not a thrown one's million years (0.58 suns, the
/// jump the review saw), and with no catalog age at the age fitted to its light; a catalog neutron star with no rotation (the turn's rounding leaves Sirius B 3.47e-19 rad/s)
/// gets a thrown one's drawn day, and one that rotates keeps its rotation.
#[test]
fn catalog_white_dwarfs_keep_their_age_and_unspun_neutron_stars_get_a_day() {
    let (sun_w, sun_kg) = (se_core::units::SOLAR_LUMINOSITY_W, se_core::units::SOLAR_MASS_KG);
    let made = |s: &TargetSpec| s.make(&mut se_core::usim::CreationRandom::new(se_core::usim::create::seed_from_name(&s.name))).unwrap();
    let dwarf = |age_s: Option<f64>| TargetSpec {
        star: Some(StarSpec { kind: StarKind::WhiteDwarf, luminosity_w: 0.0115 * sun_w, temperature_k: 25_200.0, age_s }),
        spin: DVec3::ZERO,
        ..spec(5, "Sirius B", 1.018 * sun_kg, 5.8e6)
    };
    let suns = |s: &TargetSpec| made(s).luminosity.map_or(0.0, |l| l.value) / sun_w;
    let at_age = suns(&dwarf(Some(0.23e9 * 31_557_600.0)));
    assert!((at_age / 0.0115 - 1.0).abs() < 0.03, "{at_age} suns");
    // With no catalog age, the age US's fit gives for the catalog's light (core-L item 1): no jump either.
    let fitted = suns(&dwarf(None));
    assert!((fitted / 0.0115 - 1.0).abs() < 0.02, "{fitted} suns");
    // A light no white dwarf of its mass has: a thrown one's age.
    let lit = TargetSpec { star: Some(StarSpec { luminosity_w: 1.0e-7 * sun_w, ..dwarf(None).star.unwrap() }), ..dwarf(None) };
    assert!(suns(&lit) > 0.3, "with no age to fit, a thrown one's");
    let pulsar = |spin: DVec3| TargetSpec {
        star: Some(StarSpec { kind: StarKind::NeutronStar, luminosity_w: 1.0e24, temperature_k: 1.0e5, age_s: None }),
        spin,
        ..spec(6, "Pulsar", 1.4 * sun_kg, 1.2e4)
    };
    let w = made(&pulsar(DVec3::new(0.0, 3.47e-19, 0.0))).angular_velocity.value.length();
    let day_h = std::f64::consts::TAU / w / 3600.0;
    assert!((1.0..500.0).contains(&day_h), "{day_h} h");
    let spun = made(&pulsar(DVec3::new(0.0, 1.0e-3, 0.0))).angular_velocity.value;
    assert_eq!(spun, DVec3::new(0.0, 1.0e-3, 0.0));
}

/// In every other collision a star's sun shines with its star's override light, follows it when it changes, goes back
/// to the catalog's when the override ends, and is taken out when the star is gone.
#[test]
fn a_suns_light_follows_its_star_and_goes_with_it() {
    let cat = system();
    let earth = spec_in(&cat, "Earth", 5.972e24, 6.371e6);
    let sun = cat.find("Sun").unwrap();
    let mut overrides = BodyOverrides::default();
    let mut w = ThrowWorlds::default();
    let mut game = Game::new();
    w.throw(earth.obj, Some(&earth), &rock_at(DVec3::new(0.0, 0.0, 1.0e9), DVec3::ZERO), game.rate, UPos::ZERO).unwrap();
    game.lit_frame(&mut w, &cat, &overrides);
    let given = |w: &mut ThrowWorlds| {
        let c = &mut w.collisions[0];
        let s = c.suns.as_ref().unwrap().first().and_then(|s| Some((s.id?, s.light)));
        s.map(|(id, light)| (light, c.world().body(id).and_then(|b| b.luminosity).map(|l| l.value)))
    };
    let (catalog, _) = given(&mut w).unwrap();
    let base = BodyOverride { pos: UPos::ZERO, orient: DQuat::IDENTITY, radius_m: 7.0e8, shape: DVec3::ONE, shape_frame: DQuat::IDENTITY, mass_kg: 2.0e30, gone: false, temperature_k: None, star: None };
    for l in [StarLight { luminosity_w: 5.0e26, temperature_k: 6000.0 }, StarLight { luminosity_w: 9.0e26, temperature_k: 7000.0 }] {
        overrides.set(sun, BodyOverride { star: Some(l), ..base });
        game.lit_frame(&mut w, &cat, &overrides);
        assert_eq!(given(&mut w), Some(((l.luminosity_w, l.temperature_k), Some(l.luminosity_w))));
    }
    overrides.remove(sun);
    game.lit_frame(&mut w, &cat, &overrides);
    assert_eq!(given(&mut w), Some((catalog, Some(catalog.0))));
    let bodies = w.collisions[0].world().bodies().count();
    overrides.set(sun, BodyOverride { gone: true, ..base });
    game.lit_frame(&mut w, &cat, &overrides);
    assert_eq!(given(&mut w), None, "a gone star's sun is taken out");
    // (It leaves the world in the next frame, as every removed body does.)
    game.lit_frame(&mut w, &cat, &overrides);
    assert_eq!(w.collisions[0].world().bodies().count(), bodies - 1);
    assert!(w.collisions[0].world().bodies().all(|(_, b)| !b.is_light_only_sun()));
    assert!(w.collisions[0].sun_line().contains("lit by 0 suns"), "{}", w.collisions[0].sun_line());
    // The star back (its own collision reset, the review's Sun that died): its sun is made again with the catalog's
    // light, and lights it.
    overrides.remove(sun);
    game.lit_frame(&mut w, &cat, &overrides);
    assert_eq!(given(&mut w), Some((catalog, Some(catalog.0))));
    assert!(w.collisions[0].sun_line().contains("lit by 1 sun ("), "{}", w.collisions[0].sun_line());
    assert_eq!(w.collisions[0].world().bodies().filter(|(_, b)| b.is_light_only_sun()).count(), 1);
    // A collision started while the star is gone gets its sun once the star is back.
    let mars = spec_in(&cat, "Mars", 6.4e23, 3.39e6);
    overrides.set(sun, BodyOverride { gone: true, ..base });
    w.throw(mars.obj, Some(&mars), &rock_at(DVec3::new(0.0, 0.0, 1.0e9), DVec3::ZERO), game.rate, UPos::ZERO).unwrap();
    game.lit_frame(&mut w, &cat, &overrides);
    assert!(w.collisions[1].sun_line().contains("lit by 0 suns"), "{}", w.collisions[1].sun_line());
    overrides.remove(sun);
    game.lit_frame(&mut w, &cat, &overrides);
    assert!(w.collisions[1].sun_line().contains("lit by 1 sun ("), "{}", w.collisions[1].sun_line());
}

/// A sun whose light the world refuses (no light at all) is taken out of the world, not only untracked.
#[test]
fn a_refused_sun_leaves_the_world() {
    let cat = system();
    let earth = spec_in(&cat, "Earth", 5.972e24, 6.371e6);
    let sun = cat.find("Sun").unwrap();
    let mut overrides = BodyOverrides::default();
    let mut w = ThrowWorlds::default();
    let mut game = Game::new();
    w.throw(earth.obj, Some(&earth), &rock_at(DVec3::new(0.0, 0.0, 1.0e9), DVec3::ZERO), game.rate, UPos::ZERO).unwrap();
    game.lit_frame(&mut w, &cat, &overrides);
    let dark = StarLight { luminosity_w: 0.0, temperature_k: 5772.0 };
    let o = BodyOverride { pos: UPos::ZERO, orient: DQuat::IDENTITY, radius_m: 7.0e8, shape: DVec3::ONE, shape_frame: DQuat::IDENTITY, mass_kg: 2.0e30, gone: false, temperature_k: None, star: Some(dark) };
    overrides.set(sun, o);
    game.lit_frame(&mut w, &cat, &overrides);
    assert_eq!(w.collisions[0].suns.as_ref().map(Vec::len), Some(0), "untracked");
    game.lit_frame(&mut w, &cat, &overrides);
    assert!(w.collisions[0].world().bodies().all(|(_, b)| !b.is_light_only_sun()), "and out of the world");
}

/// The suns are the stars the game's own lighting takes: not a black hole, not a rogue planet's centre (one of a
/// binary with a black hole is a sun, the hole is not).
#[test]
fn black_holes_and_rogue_centres_are_not_suns() {
    let mut cat = Catalog::new();
    cat.load_sc(
        "StarBarycenter \"Mix\" { RA 1 Dec 2 Dist 20 }
Star \"Mix A\" { ParentBody \"Mix\" Class \"G2V\" MassSol 1 Orbit { SemiMajorAxis 0.1 Period 0.05 } }
Star \"Mix B\" { ParentBody \"Mix\" Class \"X\" MassSol 5 Radius 15 Orbit { SemiMajorAxis 0.1 Period 0.05 ArgOfPericenter 180 } }
Planet \"Round Mix\" { ParentBody \"Mix\" Radius 6000 Mass 1 Orbit { SemiMajorAxis 2 } }
Star \"Hole\" { RA 4 Dec 5 Dist 30 Class \"X\" MassSol 8 Radius 24 }
Planet \"Round Hole\" { ParentBody \"Hole\" Radius 6000 Mass 1 Orbit { SemiMajorAxis 1 } }
Star \"Rogue\" { RA 7 Dec 8 Dist 3 Class \"Planemo\" MassSol 0.002 }
Planet \"Round Rogue\" { ParentBody \"Rogue\" Radius 2000 Mass 0.1 Orbit { SemiMajorAxis 0.01 } }
",
        "t.sc",
    );
    cat.finalize();
    let none = BodyOverrides::default();
    let names = |planet: &str| system_suns(&cat, cat.find(planet).unwrap(), &none).into_iter().map(|s| s.name).collect::<Vec<_>>();
    assert_eq!(names("Round Mix"), vec!["Mix A".to_string()]);
    assert!(names("Round Hole").is_empty());
    assert!(names("Round Rogue").is_empty());
}

/// Kepler-16 b (no magnetic field: US's table of known bodies does not hold it) sheds the stellar wind's gas puffs for
/// ever. An untouched collision at it, whose one rock misses and is removed, ends by itself all the same, and its phase
/// never says it was hit.
#[test]
fn an_untouched_kepler_16_b_ends_by_itself_although_it_sheds_puffs() {
    let mut cat = Catalog::new();
    cat.load_sc(
        "StarBarycenter \"Kepler-16\" { RA 19.3 Dec 51.7 Dist 75 }
Star \"Kepler-16 A\" { ParentBody \"Kepler-16\" Class \"K7V\" MassSol 0.69 Orbit { SemiMajorAxis 0.224 Period 0.112 Eccentricity 0.16 } }
Star \"Kepler-16 B\" { ParentBody \"Kepler-16\" Class \"M3V\" MassSol 0.2 Orbit { SemiMajorAxis 0.224 Period 0.112 Eccentricity 0.16 ArgOfPericenter 180 } }
Planet \"Kepler-16 b\" { ParentBody \"Kepler-16\" Class \"GasGiant\" Radius 53900 Mass 105.8 Orbit { SemiMajorAxis 0.7048 Eccentricity 0.0069 } }
",
        "t.sc",
    );
    cat.finalize();
    let planet = TargetSpec { surface_temperature_k: 188.0, ..spec_in(&cat, "Kepler-16 b", 6.32e26, 5.39e7) };
    let none = BodyOverrides::default();
    let mut w = ThrowWorlds::default();
    let mut game = Game::at(6.0e4);
    // 928 radii out, leaving at 30 km/s: unbound, and removed once past 1,000 radii (1,000 s a frame: about 130 frames).
    w.throw(planet.obj, Some(&planet), &rock_at(DVec3::new(5.0e10, 0.0, 0.0), DVec3::new(30_000.0, 0.0, 0.0)), game.rate, UPos::ZERO).unwrap();
    // As the game's surface grid gives it a trusted temperature (without a tile the core keeps such a planet out of
    // atmospheric mass loss: B8, `trust_untiled_surface_temperature`).
    w.collisions[0].world().settings_mut().trust_untiled_surface_temperature = true;
    let (mut puffs, mut ends) = (0, Vec::new());
    for _ in 0..400 {
        ends = game.lit_frame(&mut w, &cat, &none);
        let c = &mut w.collisions[0];
        puffs = puffs.max(c.world().bodies().filter(|(_, b)| is_puff(b)).count());
        assert_eq!(c.phase(), Phase::OnItsWay);
        if !ends.is_empty() {
            break;
        }
    }
    assert!(puffs > 0, "no puff was ever shed: the test shows nothing");
    let c = &mut w.collisions[0];
    let left: Vec<_> = c.others().filter(|(_, b, _)| !is_puff(b)).map(|(id, b, k)| (id, k, b.lifetime.map(|l| l.budget))).collect();
    assert_eq!(ends, vec![(planet.obj, End::Done)], "left: {left:?}, thrown {:?}, touched {}", c.thrown, c.touched);
    assert!(c.world().bodies().any(|(_, b)| is_puff(b)), "it ends with puffs still in its world (the old rule waited for them)");
    assert_eq!(w.collisions[0].stats.removed_far, 1);
}
