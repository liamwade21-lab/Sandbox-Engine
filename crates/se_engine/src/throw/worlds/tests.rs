//! The tests of `worlds.rs`.

use se_core::ephemeris::Ephemeris;
use se_core::usim::{self, CreationRandom, KillReason, RockMix, SubstepBudget};

use super::collision::escapes;
use super::suns::system_suns;
use super::*;
use crate::throw::{BodyOverride, RecordId, StarLight};

pub(super) const JD0: f64 = 2_461_000.5;

pub(super) fn spec(i: u32, name: &str, mass: f64, radius: f64) -> TargetSpec {
    TargetSpec {
        obj: ObjectRef::Body(i),
        name: name.to_string(),
        mass_kg: mass,
        radius_m: radius,
        shape: DVec3::ONE,
        orient: DQuat::from_rotation_x(0.4),
        spin: DVec3::new(0.0, 7.29e-5, 0.0),
        surface_temperature_k: 288.0,
        record: RecordId { name: name.to_string(), radius_km: radius / 1000.0, mass_kg: mass },
        jd: JD0,
        star: None,
    }
}

/// A rock of 50 km radius at `place` from the main body's centre while that is drawn at the origin.
pub(super) fn rock_at(place: DVec3, velocity: DVec3) -> Throw {
    sized_rock(50_000.0, place, velocity)
}

/// A rock of `radius` m at `place` from the main body's centre.
pub(super) fn sized_rock(radius: f64, place: DVec3, velocity: DVec3) -> Throw {
    Throw { make: Make::Rock(RockMix::Rock, radius), place: UPos::from_meters(place), velocity_ms: velocity, surface_temperature_k: 280.0 }
}

/// The game's clock in the tests: 600 s/s (or `rate`) at 60 frames a second, in fixed-frame timing.
pub(super) struct Game {
    pub jd: f64,
    pub rate: f64,
}

impl Game {
    pub fn new() -> Game {
        Game::at(600.0)
    }

    pub fn at(rate: f64) -> Game {
        Game { jd: JD0, rate }
    }

    /// Every collision runs one frame; returns the ends.
    pub fn frame(&mut self, w: &mut ThrowWorlds) -> Vec<(ObjectRef, End)> {
        self.jd += self.rate / 60.0 / 86_400.0;
        let g = GameFrame { jd: self.jd, rate: self.rate, frozen: false, dt: 1.0 / 60.0, real_dt: 1.0 / 60.0, fps: 60.0, wall_ms: None };
        w.iter_mut().filter_map(|c| c.run_frame(&g, SubstepBudget::Unbudgeted).1.map(|e| (c.target, e))).collect()
    }

    /// One frame as the bridge runs it with the catalog `cat`: a collision just started is lit first, and after the
    /// frame the suns are put where their stars are now, with the light `overrides` give them.
    pub fn lit_frame(&mut self, w: &mut ThrowWorlds, cat: &Catalog, overrides: &BodyOverrides) -> Vec<(ObjectRef, End)> {
        let eph = Ephemeris::new(cat);
        w.light(cat, &eph, overrides, self.jd);
        let ends = self.frame(w);
        for c in w.iter_mut() {
            c.place_suns(&eph, self.jd, overrides);
        }
        ends
    }
}

#[test]
fn start_join_and_the_anchor() {
    let mut w = ThrowWorlds::default();
    let earth = spec(3, "Earth", 5.972e24, 6.371e6);
    let far = DVec3::new(-2.0e7, 0.0, 0.0);
    w.throw(earth.obj, Some(&earth), &rock_at(far, DVec3::new(8000.0, 0.0, 0.0)), 600.0, UPos::ZERO).unwrap();
    assert_eq!(w.len(), 1);
    let mut game = Game::new();
    assert!(game.frame(&mut w).is_empty());
    let c = &mut w.collisions[0];
    // The target starts at the world's origin, at rest, turned and spinning as the catalog has it.
    let t = c.main_body().unwrap();
    assert!(t.position.value.length() < 1.0 && t.velocity.value.length() < 1e-3, "{:?}", t.position.value);
    assert!(frames::turn_angle(frames::to_se_turn(t.rotation.value), earth.orient) < 1e-5);
    // Its override is exactly the anchor: the collision is shown in its frame.
    let anchor = UPos::from_meters(DVec3::new(1.496e11, 2.0e9, -3.0e8));
    let shown = c.shown(anchor);
    let o = c.target_override(&shown);
    assert_eq!(o.pos, anchor);
    assert!(!o.gone && (o.radius_m / earth.radius_m - 1.0).abs() < 1e-9, "{}", o.radius_m);
    // The thrown body is where it was put, relative to the target, and is drawn as thrown.
    let others: Vec<_> = c.others().map(|(_, b, k)| (b.position.value, k)).collect();
    assert_eq!(others.len(), 1);
    assert_eq!(others[0].1, Kind::Thrown);
    assert!((others[0].0 - far).length() < 1.0e5, "{}", others[0].0);
    // A second throw at the same target joins its collision.
    let msg = w.throw(earth.obj, None, &rock_at(DVec3::new(0.0, 3.0e7, 0.0), DVec3::ZERO), 600.0, UPos::ZERO).unwrap();
    assert!(msg.contains("joins"), "{msg}");
    assert_eq!(w.len(), 1);
    game.frame(&mut w);
    assert_eq!(w.collisions[0].counts(), [2, 0, 0]);
}

#[test]
fn refusals_change_nothing() {
    let mut w = ThrowWorlds::default();
    let away = DVec3::new(0.0, 0.0, 5.0e7);
    for i in 0..4 {
        let s = spec(i, &format!("Planet {i}"), 6.0e23 * (i + 1) as f64, 3.0e6 + 1.0e5 * i as f64);
        w.throw(s.obj, Some(&s), &rock_at(away, DVec3::ZERO), 600.0, UPos::ZERO).unwrap();
    }
    let fifth = spec(9, "Fifth", 1.0e24, 4.0e6);
    assert_eq!(w.throw(fifth.obj, Some(&fifth), &rock_at(away, DVec3::ZERO), 600.0, UPos::ZERO), Err(tune::FIFTH_REFUSED.to_string()));
    assert_eq!(w.len(), 4);
    // Touching or inside the target: refused, and no collision is started for it.
    let mut w = ThrowWorlds::default();
    let s = spec(1, "Planet", 6.0e23, 3.0e6);
    let e = w.throw(s.obj, Some(&s), &rock_at(DVec3::new(3.02e6, 0.0, 0.0), DVec3::ZERO), 600.0, UPos::ZERO).unwrap_err();
    assert!(e.contains("touching") && e.contains("back away 31 km"), "{e}");
    // Out of range: the reviewer's place of 1e308 m with a rock at the speed of light, and the rest.
    let c = tune::MAX_SPEED_MS;
    let mut bad = rock_at(DVec3::new(1.0e15, 0.0, 0.0), DVec3::ZERO);
    assert!(w.throw(s.obj, Some(&s), &bad, 600.0, UPos::ZERO).unwrap_err().contains("within"));
    bad = rock_at(away, DVec3::new(c * 1.0001, 0.0, 0.0));
    assert!(w.throw(s.obj, Some(&s), &bad, 600.0, UPos::ZERO).unwrap_err().contains("light"));
    assert!(w.is_empty());
    assert!(check_throw(5.0e4, DVec3::new(1.0e308, 0.0, 0.0), DVec3::new(c, 0.0, 0.0)).unwrap_err().contains("within"));
    assert!(check_throw(f64::NAN, away, DVec3::ZERO).unwrap_err().contains("finite"));
    assert!(check_throw(5.0e4, away, DVec3::new(0.0, f64::INFINITY, 0.0)).unwrap_err().contains("finite"));
    assert!(check_throw(0.0, away, DVec3::ZERO).unwrap_err().contains("diameter"));
    assert!(check_throw(5.0e12 * 1.001, away, DVec3::ZERO).unwrap_err().contains("diameter"));
    assert!(check_throw(5.0e4, away, DVec3::splat(1.0e300)).is_err(), "a speed whose square overflows");
    assert_eq!(check_throw(5.0e12, DVec3::new(0.0, 1.0e14, 0.0), DVec3::new(0.0, 0.0, c)), Ok(()));
    // The panel's heaviest black hole (1e9 solar masses, 2.95e12 m) fits, from a camera 4 of its radii out.
    assert_eq!(check_throw(2.95e12, DVec3::new(0.0, 4.0 * 2.95e12, 0.0), DVec3::ZERO), Ok(()));
}

/// Thrown rocks get their height maps from the collision's creation stream, the one its target was made with,
/// continued: two rocks in a row get the stream's next draws (two of the 16 maps each), and the same throws in a fresh
/// collision get the same maps (runs repeat).
#[test]
fn thrown_rocks_get_the_streams_height_maps() {
    use se_core::usim::surface::HeightMap;
    let earth = spec(3, "Earth", 5.972e24, 6.371e6);
    let throws = [rock_at(DVec3::new(-2.0e7, 0.0, 0.0), DVec3::ZERO), rock_at(DVec3::new(0.0, 3.0e7, 0.0), DVec3::ZERO)];
    let maps_of = |w: &mut ThrowWorlds| {
        let c = &mut w.collisions[0];
        let ids: Vec<BodyId> = c.thrown.iter().map(|t| t.0).collect();
        ids.into_iter().map(|id| c.world().body(id).and_then(|b| b.height_maps).expect("a thrown rock has height maps")).collect::<Vec<_>>()
    };
    let run = || {
        let mut w = ThrowWorlds::default();
        for t in &throws {
            w.throw(earth.obj, Some(&earth), t, 600.0, UPos::ZERO).unwrap();
        }
        maps_of(&mut w)
    };
    let first = run();
    assert_eq!(first.len(), 2);
    for m in &first {
        assert!(m.maps.iter().all(|h| matches!(h, HeightMap::Planet(1..=16))), "{m:?}");
    }
    assert_ne!(first[0], first[1], "each rock takes the stream's next draws");
    assert_eq!(run(), first, "the same throws give the same maps");
    // The stream is the target's, continued: the target made first, then each rock's draws.
    let mut random = CreationRandom::new(usim::create::seed_from_name(&earth.name));
    usim::from_mass_and_radius(&earth.name, earth.mass_kg, earth.radius_m, Some(frames::us_spin(earth.orient, earth.spin)), Some(288.0), &mut random).unwrap();
    for (t, want) in throws.iter().zip(&first) {
        let Make::Rock(mix, radius) = t.make else { unreachable!() };
        let mut rock = usim::rock(radius, mix, true, Some(t.surface_temperature_k)).unwrap();
        usim::create::initialize_appearance(&mut rock, &mut random);
        assert_eq!(rock.height_maps.as_ref(), Some(want));
    }
}

#[test]
fn reset_restores() {
    let mut w = ThrowWorlds::default();
    let mut overrides = BodyOverrides::default();
    let (a, b) = (spec(1, "Mars", 6.42e23, 3.39e6), spec(2, "Venus", 4.87e24, 6.05e6));
    for s in [&a, &b] {
        w.throw(s.obj, Some(s), &rock_at(DVec3::new(0.0, 4.0e7, 0.0), DVec3::ZERO), 600.0, UPos::ZERO).unwrap();
    }
    Game::new().frame(&mut w);
    for c in w.iter_mut() {
        let shown = c.shown(UPos::ZERO);
        let o = c.target_override(&shown);
        overrides.set(c.target, o);
    }
    assert_eq!(w.reset(Some(a.obj), &mut overrides), vec!["Mars".to_string()]);
    assert!(overrides.get(a.obj).is_none() && overrides.get(b.obj).is_some());
    assert!(!w.contains(a.obj) && w.contains(b.obj));
    assert_eq!(w.reset(None, &mut overrides), vec!["Venus".to_string()]);
    assert!(overrides.is_empty() && w.is_empty());
}

/// What is gone for good: unbound, moving away, and over 1,000 radii away; all three.
#[test]
fn the_removal_rule() {
    let (gm, radius) = (6.674e-11 * 5.972e24, 6.371e6);
    let out = DVec3::new(7.0e9, 0.0, 0.0);
    // Thrown at Earth from 7,000,000 km at 30 km/s: unbound and far, but on its way in.
    assert!(!escapes(out, DVec3::new(-30_000.0, 0.0, 0.0), gm, radius));
    assert!(escapes(out, DVec3::new(30_000.0, 0.0, 0.0), gm, radius));
    // Moving away but bound, or unbound and moving away but within 1,000 radii: kept.
    assert!(!escapes(out, DVec3::new(100.0, 0.0, 0.0), gm, radius));
    assert!(!escapes(out * 0.9, DVec3::new(30_000.0, 0.0, 0.0), gm, radius));
    // Passing by, square to the line: not moving away yet.
    assert!(!escapes(out, DVec3::new(0.0, 30_000.0, 0.0), gm, radius));
}

/// A rock aimed at its target from beyond 1,000 radii stays; a miss leaving it is removed, and the collision then
/// ends by itself.
#[test]
fn a_miss_is_removed_and_its_collision_ends() {
    let earth = spec(3, "Earth", 5.972e24, 6.371e6);
    let mut w = ThrowWorlds::default();
    let mut game = Game::new();
    w.throw(earth.obj, Some(&earth), &rock_at(DVec3::new(7.0e9, 0.0, 0.0), DVec3::new(-30_000.0, 0.0, 0.0)), 600.0, UPos::ZERO).unwrap();
    for _ in 0..30 {
        assert!(game.frame(&mut w).is_empty());
    }
    assert_eq!((w.collisions[0].counts(), w.collisions[0].stats.removed_far), ([1, 0, 0], 0));
    let mut w = ThrowWorlds::default();
    w.throw(earth.obj, Some(&earth), &rock_at(DVec3::new(6.5e9, 0.0, 0.0), DVec3::new(30_000.0, 0.0, 0.0)), 600.0, UPos::ZERO).unwrap();
    let mut ends = Vec::new();
    for _ in 0..10 {
        ends.extend(game.frame(&mut w));
        if !ends.is_empty() {
            break;
        }
    }
    assert_eq!(ends, vec![(earth.obj, End::Done)]);
    assert_eq!(w.collisions[0].stats.removed_far, 1);
}

/// A body turned non-finite ends its collision with one line naming it and its last throw; the reset that follows
/// puts the target back.
#[test]
fn the_safety_net() {
    let earth = spec(3, "Earth", 5.972e24, 6.371e6);
    let mut w = ThrowWorlds::default();
    let mut game = Game::new();
    w.throw(earth.obj, Some(&earth), &rock_at(DVec3::new(2.0e7, 0.0, 0.0), DVec3::ZERO), 600.0, UPos::ZERO).unwrap();
    game.frame(&mut w);
    let mut overrides = BodyOverrides::default();
    let shown = w.collisions[0].shown(UPos::ZERO);
    overrides.set(earth.obj, w.collisions[0].target_override(&shown));
    w.poison(earth.obj).unwrap();
    let ends: Vec<_> = (0..5).map(|_| game.frame(&mut w)).find(|e| !e.is_empty()).unwrap_or_default();
    let [(obj, End::Broken(line))] = ends.as_slice() else { panic!("{ends:?}") };
    assert!(line.contains("Earth's collision ends") && line.contains("a rock of 100 km at 0 km/s"), "{line}");
    w.reset(Some(*obj), &mut overrides);
    assert!(w.is_empty() && overrides.is_empty());
}

/// A rock bigger than the target swallows it: the target stays on its orbit while it lives, whatever its world place,
/// and the survivor carries on from where it was drawn. A rock thrown at the survivor then starts where it is aimed.
#[test]
fn the_main_body_stays_on_its_orbit_through_a_takeover() {
    let moon = spec(4, "Moon", 7.35e22, 1.737e6);
    let mut w = ThrowWorlds::default();
    let mut game = Game::new();
    let big = Throw {
        make: Make::Rock(RockMix::Iron, 4.0e6),
        place: UPos::from_meters(DVec3::new(6.0e6, 0.0, 0.0)),
        velocity_ms: DVec3::new(-2000.0, 0.0, 0.0),
        surface_temperature_k: 280.0,
    };
    w.throw(moon.obj, Some(&moon), &big, 600.0, UPos::ZERO).unwrap();
    let anchor = UPos::from_meters(DVec3::new(3.8e8, 1.0e7, 0.0));
    let mut drawn: Option<(UPos, BodyId)> = None;
    let mut moved = 0.0f64;
    for frame in 0..3000 {
        assert!(game.frame(&mut w).is_empty());
        let c = &mut w.collisions[0];
        let shown = c.shown(anchor);
        if c.target_alive() {
            // The target is drawn at its orbit's place exactly, however far the impact moved it in its world.
            assert_eq!(c.target_override(&shown).pos, anchor);
            moved = moved.max(shown.main_m.length());
            let heaviest = c.others().max_by(|a, b| a.1.mass.value.total_cmp(&b.1.mass.value)).map(|(id, b, _)| (shown.to_se(b.position.value), id));
            drawn = heaviest;
            continue;
        }
        // The frame after the takeover: the survivor is drawn where it was the frame before, give or take its own
        // motion over a frame.
        let (before, heir) = drawn.expect("a survivor");
        let main = c.main;
        assert_eq!(main, heir, "frame {frame}");
        let v = c.main_body().unwrap().velocity.value.length();
        let jump = shown.centre.delta_m(before).length();
        // The survivor accelerates during the frame (about 0.3 m/s² near a Moon's mass), so its 10 s of motion at the
        // frame's end speed is a bound only with a margin: 1 % and 100 m.
        assert!(jump <= v * 10.0 * 1.01 + 100.0, "frame {frame}: the survivor jumped {jump} m (moving {v} m/s)");
        let gone = c.target_override(&shown);
        assert!(gone.gone && gone.pos == anchor, "a gone target stays at its orbit's place");
        assert!(moved > 0.0);
        // A rock thrown at the survivor starts where it was put.
        let aim = w.aim(moon.obj, anchor).unwrap();
        let at = aim.centre.offset_m(DVec3::new(0.0, 5.0e7, 0.0));
        let t = Throw { place: at, ..rock_at(DVec3::ZERO, DVec3::ZERO) };
        w.throw(moon.obj, None, &t, 600.0, anchor).unwrap();
        game.frame(&mut w);
        let c = &mut w.collisions[0];
        let shown = c.shown(anchor);
        let p = c.others().find(|(id, _, k)| *k == Kind::Thrown && *id != main).map(|(_, b, _)| shown.to_se(b.position.value)).unwrap();
        assert!(p.delta_m(at).length() < 1.0e5, "{} m from where it was put", p.delta_m(at).length());
        return;
    }
    panic!("the Moon was never swallowed");
}

/// One instant and one frame (the reviewer's starts 57 km off at 1,000x and 43,654 km off at 100,000x): the target is
/// drawn a frame's orbital motion away from its catalog place, and a throw worked out from what is drawn, given from
/// `frame_centre`, reaches the world as exactly the start relative to the main body: for a first throw and for one
/// joining, at any time speed.
#[test]
fn the_start_relative_to_the_main_body_is_what_the_world_gets() {
    let earth = spec(3, "Earth", 5.972e24, 6.371e6);
    for rate in [1.0, 1.0e3, 1.0e5, 1.0e7] {
        let mut w = ThrowWorlds::default();
        let anchor = UPos::from_meters(DVec3::new(1.496e11, -2.0e9, 3.0e8));
        let start = DVec3::new(1.2e7, 2.3e7, 5.5e7);
        let centre = w.frame_centre(earth.obj, anchor);
        let first = Throw { place: centre.offset_m(start), ..rock_at(DVec3::ZERO, DVec3::new(0.0, 0.0, -1.0e4)) };
        w.throw(earth.obj, Some(&earth), &first, rate, anchor).unwrap();
        let at = |w: &mut ThrowWorlds, i: usize| {
            let c = &mut w.collisions[0];
            let main = c.main_body().unwrap().position.value;
            let id = c.thrown[i].0;
            c.world().body(id).unwrap().position.value - main
        };
        assert!((at(&mut w, 0) - start).length() < 1e-3, "{rate}: {}", (at(&mut w, 0) - start).length());
        // A frame later the catalog place has moved on by a frame of 30 km/s at this speed; a second throw joins.
        Game::new().frame(&mut w);
        let anchor = anchor.offset_m(DVec3::new(3.0e4 * rate / 60.0, 0.0, 0.0));
        let second = DVec3::new(-3.0e7, 1.0e6, 2.0e7);
        let centre = w.frame_centre(earth.obj, anchor);
        let t = Throw { place: centre.offset_m(second), ..rock_at(DVec3::ZERO, DVec3::ZERO) };
        w.throw(earth.obj, None, &t, rate, anchor).unwrap();
        assert!((at(&mut w, 1) - second).length() < 1e-3, "{rate}: {}", (at(&mut w, 1) - second).length());
    }
}

/// The reviewer's ten quick clicks while paused put ten rocks at one spot: now a start touching or inside any body of
/// the collision (a thrown one still waiting to join included) is refused and changes nothing; one clear of them joins.
#[test]
fn nothing_starts_touching_another_body_of_the_collision() {
    let earth = spec(3, "Earth", 5.972e24, 6.371e6);
    let mut w = ThrowWorlds::default();
    let spot = DVec3::new(0.0, 0.0, 6.0e7);
    w.throw(earth.obj, Some(&earth), &rock_at(spot, DVec3::new(0.0, 0.0, -1.0e4)), 0.0, UPos::ZERO).unwrap();
    for _ in 0..9 {
        let e = w.throw(earth.obj, None, &rock_at(spot, DVec3::new(0.0, 0.0, -1.0e4)), 0.0, UPos::ZERO).unwrap_err();
        assert!(e.contains("another body of Earth's collision") && e.contains("back away 101 km"), "{e}");
    }
    assert_eq!(w.collisions[0].thrown.len(), 1);
    let clear = spot + DVec3::new(1.0e5 + 1.0, 0.0, 0.0);
    w.throw(earth.obj, None, &rock_at(clear, DVec3::ZERO), 0.0, UPos::ZERO).unwrap();
    assert_eq!(w.collisions[0].thrown.len(), 2);
}

/// The arrival guard in a real world: the reviewer's Moon-sized rock at 30 km/s head on at Earth, which stepped through
/// it from 100,000x, hits at every speed up to 10,000,000x; the world lags while the guard holds and is level again
/// within a few frames of the contact.
#[test]
fn a_fast_rock_hits_at_every_time_speed() {
    let earth = spec(3, "Earth", 5.972e24, 6.371e6);
    for rate in [1.0e3, 1.0e5, 1.0e7] {
        let mut w = ThrowWorlds::default();
        let rock = sized_rock(1.7375e6, DVec3::new(0.0, 0.0, 6.0e7), DVec3::new(0.0, 0.0, -3.0e4));
        w.throw(earth.obj, Some(&earth), &rock, rate, UPos::ZERO).unwrap();
        let mut jd = JD0;
        let (mut touched, mut held, mut frames_after) = (false, false, 0);
        for _ in 0..2000 {
            jd += rate / 60.0 / 86_400.0;
            let g = GameFrame { jd, rate, frozen: false, dt: 1.0 / 60.0, real_dt: 1.0 / 60.0, fps: 60.0, wall_ms: None };
            let c = &mut w.collisions[0];
            let (_, end) = c.run_frame(&g, SubstepBudget::Unbudgeted);
            assert!(end.is_none(), "{rate}: {end:?}");
            held |= c.guard_since.is_some();
            touched |= c.touched;
            if touched {
                frames_after += 1;
                if frames_after > 2 && c.clock.lag_s().abs() < 1.0e-3 * rate {
                    break;
                }
            }
        }
        assert!(touched, "{rate}: the rock never touched Earth");
        assert!(held || rate < 1.0e5, "{rate}: the guard never held");
        let c = &w.collisions[0];
        assert!(c.clock.lag_s().abs() < 1.0e-3 * rate, "{rate}: still {} s behind {frames_after} frames after the contact", c.clock.lag_s());
    }
}

/// The test system: the Sun with four planets, a binary star with a planet round the pair, and a brown dwarf with a
/// planet of its own.
pub(super) fn system() -> Catalog {
    let mut c = Catalog::new();
    c.load_sc(
        "Star \"Sun\" { RA 1 Dec 2 Dist 10 Class \"G2V\" MassSol 1 }
Planet \"Mercury\" { ParentBody \"Sun\" Radius 2440 Mass 0.055 Orbit { SemiMajorAxis 0.387 Eccentricity 0.2 } }
Planet \"Venus\" { ParentBody \"Sun\" Radius 6052 Mass 0.815 Orbit { SemiMajorAxis 0.723 Eccentricity 0.007 } }
Planet \"Earth\" { ParentBody \"Sun\" Radius 6371 Mass 1 Orbit { SemiMajorAxis 1 Eccentricity 0.0167 } }
Planet \"Mars\" { ParentBody \"Sun\" Radius 3390 Mass 0.107 Orbit { SemiMajorAxis 1.524 Eccentricity 0.093 } }
StarBarycenter \"Pair\" { RA 5 Dec -20 Dist 12 }
Star \"Pair A\" { ParentBody \"Pair\" Class \"G2V\" MassSol 1 Orbit { SemiMajorAxis 0.1 Period 0.05 Eccentricity 0.2 } }
Star \"Pair B\" { ParentBody \"Pair\" Class \"K5V\" MassSol 0.7 Orbit { SemiMajorAxis 0.14 Period 0.05 Eccentricity 0.2 ArgOfPericenter 180 } }
Planet \"Tatooine\" { ParentBody \"Pair\" Radius 5000 Mass 0.5 Orbit { SemiMajorAxis 2 Eccentricity 0 } }
Star \"Dim\" { RA 9 Dec 30 Dist 8 Class \"L5\" MassSol 0.05 }
Planet \"Cold\" { ParentBody \"Dim\" Radius 3000 Mass 0.1 Orbit { SemiMajorAxis 0.02 Eccentricity 0 } }
",
        "t.sc",
    );
    c.finalize();
    c
}

/// `name`'s spec in [`system`], made as a planet of that mass and radius (`tests_stars.rs` makes real stars).
pub(super) fn spec_in(cat: &Catalog, name: &str, mass: f64, radius: f64) -> TargetSpec {
    TargetSpec { obj: cat.find(name).unwrap(), ..spec(0, name, mass, radius) }
}

/// A rock far off at rest, a month from falling in: the collision runs on with nothing touching its target.
fn far_rock() -> Throw {
    rock_at(DVec3::new(0.0, 0.0, 1.0e9), DVec3::ZERO)
}

/// Each sun of the collision with its star: the world body, how far it is from the main body (world m) and where its
/// star is from the target's catalog place at `jd` (m), which must agree.
fn sun_places(c: &mut Collision, cat: &Catalog, jd: f64) -> Vec<(ObjectRef, BodyId, DVec3, DVec3)> {
    let eph = Ephemeris::new(cat);
    let main = c.main_body().unwrap().position.value;
    let target = c.target;
    let lit: Vec<(ObjectRef, BodyId)> = c.suns.iter().flatten().filter_map(|s| Some((s.star, s.id?))).collect();
    lit.into_iter()
        .map(|(star, id)| {
            let b = c.world().body(id).unwrap();
            assert!(b.is_light_only_sun(), "{id:?}");
            (star, id, b.position.value - main, eph.position(star, jd).delta_m(eph.position(target, jd)))
        })
        .collect()
}

/// The suns are there from a collision's first frame and after a reset, and after every frame each is where its star is
/// from the main body to a metre (the world never moves one by itself), at every time speed.
#[test]
fn the_suns_follow_their_stars_at_every_speed() {
    let cat = system();
    let earth = spec_in(&cat, "Earth", 5.972e24, 6.371e6);
    let none = BodyOverrides::default();
    for rate in [1.0, 1.0e3, 1.0e4, 1.0e5] {
        let mut w = ThrowWorlds::default();
        let mut game = Game::at(rate);
        for start in 0..2 {
            w.throw(earth.obj, Some(&earth), &far_rock(), rate, UPos::ZERO).unwrap();
            assert!(game.lit_frame(&mut w, &cat, &none).is_empty());
            let eph = Ephemeris::new(&cat);
            for frame in 0..40 {
                let c = &mut w.collisions[0];
                let places = sun_places(c, &cat, game.jd);
                let [(star, id, got, want)] = places.as_slice() else { panic!("{rate}: {} suns", places.len()) };
                assert_eq!(*star, cat.find("Sun").unwrap());
                assert!((*got - *want).length() < 1.0, "{rate}, start {start}, frame {frame}: {} m off", (*got - *want).length());
                assert!((want.length() / se_core::units::METERS_PER_AU - 1.0).abs() < 0.02, "{}", want.length());
                assert_eq!(c.label(*id), "Sun");
                // The world itself never moves a sun over a frame: it stays where it was put.
                let (id, put) = (*id, c.world().body(*id).unwrap().position.value);
                assert!(game.frame(&mut w).is_empty());
                let c = &mut w.collisions[0];
                assert_eq!(c.world().body(id).unwrap().position.value, put, "{rate}: the world moved the sun");
                c.place_suns(&eph, game.jd, &none);
            }
            // A thrown body, its target and its sun: the sun is in none of the collision's lists.
            let c = &mut w.collisions[0];
            assert_eq!(c.counts(), [1, 0, 0]);
            assert_eq!(c.others_round().len(), 1);
            assert_eq!(c.phase(), Phase::OnItsWay);
            assert_eq!(c.world().bodies().count(), 3);
            let mut overrides = BodyOverrides::default();
            w.reset(None, &mut overrides);
        }
    }
}

/// A planet round a binary gets both stars as suns, each where its star is; one round a brown dwarf gets none (US takes
/// a body below its star line out of the light), and its collision runs all the same.
#[test]
fn two_suns_in_a_binary_and_none_from_a_brown_dwarf() {
    let cat = system();
    let none = BodyOverrides::default();
    let (tatooine, cold) = (spec_in(&cat, "Tatooine", 3.0e24, 5.0e6), spec_in(&cat, "Cold", 6.0e23, 3.0e6));
    let mut w = ThrowWorlds::default();
    let mut game = Game::at(1.0e4);
    for s in [&tatooine, &cold] {
        w.throw(s.obj, Some(s), &far_rock(), game.rate, UPos::ZERO).unwrap();
    }
    for _ in 0..30 {
        assert!(game.lit_frame(&mut w, &cat, &none).is_empty());
    }
    let places = sun_places(&mut w.collisions[0], &cat, game.jd);
    let stars: Vec<ObjectRef> = places.iter().map(|p| p.0).collect();
    assert_eq!(stars, vec![cat.find("Pair A").unwrap(), cat.find("Pair B").unwrap()]);
    for (_, _, got, want) in &places {
        assert!((*got - *want).length() < 1.0, "{} m off", (*got - *want).length());
    }
    // Two stars, not one placed twice: they are a fifth of an AU apart.
    assert!((places[0].3 - places[1].3).length() > 0.1 * se_core::units::METERS_PER_AU);
    let c = &mut w.collisions[1];
    assert_eq!(c.suns.as_ref().map(Vec::len), Some(0));
    assert_eq!(c.world().bodies().count(), 2);
    assert!(c.sun_line().contains("lit by 0 suns"), "{}", c.sun_line());
    // What was asked of the catalog: the brown dwarf, a star the core then refuses.
    let dim = system_suns(&cat, cold.obj, &none);
    assert_eq!(dim.len(), 1);
    assert!(dim[0].mass_kg <= usim::create::STAR_MASS_LINE);
}

/// A star that is a collision's own target is the full body it is there, never also a sun in its own world; in every
/// other world it shines with the light its override gives it. (The targets here are planet-sized stand-ins under the
/// stars' names, so only the suns are tested; `tests_stars.rs` throws at real stars.) A gone star lights nothing.
#[test]
fn a_star_thrown_at_is_no_sun_of_its_own_world() {
    let cat = system();
    let none = BodyOverrides::default();
    // (Named apart from the stars, which US's own table of bodies knows by name.)
    let stand_in = |name: &str| TargetSpec { name: format!("{name} stand-in"), ..spec_in(&cat, name, 5.972e24, 6.371e6) };
    let (sun, pair_a, earth) = (stand_in("Sun"), stand_in("Pair A"), spec_in(&cat, "Earth", 5.972e24, 6.371e6));
    let mut w = ThrowWorlds::default();
    let mut game = Game::new();
    for s in [&sun, &pair_a] {
        w.throw(s.obj, Some(s), &far_rock(), game.rate, UPos::ZERO).unwrap();
    }
    game.lit_frame(&mut w, &cat, &none);
    let lit = |c: &Collision| c.suns.iter().flatten().map(|s| s.star).collect::<Vec<_>>();
    assert_eq!(lit(&w.collisions[0]), vec![]);
    assert_eq!(lit(&w.collisions[1]), vec![cat.find("Pair B").unwrap()]);
    assert_eq!(w.collisions[0].world().bodies().filter(|(_, b)| b.is_light_only_sun()).count(), 0);
    // The Sun changed by its own collision: Earth's world takes its light from the override.
    let mut overrides = BodyOverrides::default();
    let light = StarLight { luminosity_w: 7.5e26, temperature_k: 6100.0 };
    let o = BodyOverride { pos: UPos::ZERO, orient: DQuat::IDENTITY, radius_m: 7.0e8, shape: DVec3::ONE, shape_frame: DQuat::IDENTITY, mass_kg: 2.0e30, gone: false, temperature_k: None, star: Some(light) };
    overrides.set(sun.obj, o);
    w.throw(earth.obj, Some(&earth), &far_rock(), game.rate, UPos::ZERO).unwrap();
    game.lit_frame(&mut w, &cat, &overrides);
    let c = &mut w.collisions[2];
    let id = c.suns.as_ref().unwrap()[0].id.unwrap();
    assert_eq!(c.world().body(id).unwrap().luminosity.map(|l| l.value), Some(light.luminosity_w));
    let made = system_suns(&cat, earth.obj, &overrides);
    assert_eq!(made[0].light, (light.luminosity_w, light.temperature_k));
    // Without an override, the catalog's light; a gone star is marked gone (it lights nothing until it is back).
    let plain = system_suns(&cat, earth.obj, &none);
    assert!((plain[0].light.0 / se_core::units::SOLAR_LUMINOSITY_W - 1.0).abs() < 0.2, "{:?}", plain[0].light);
    assert_eq!(plain[0].light, plain[0].catalog);
    assert!(!plain[0].gone);
    overrides.set(sun.obj, BodyOverride { gone: true, star: None, ..o });
    assert!(system_suns(&cat, earth.obj, &overrides).iter().all(|s| s.gone));
}

/// A sun is no body of the collision: when the main body leaves the world without an heir, the heaviest body left
/// carries on, never the (far heavier) sun; a sun far beyond the removal distance with the main body moving away from
/// it is never removed, and with only suns left besides the target the collision ends by itself.
#[test]
fn a_sun_is_no_body_of_the_collision() {
    let cat = system();
    let none = BodyOverrides::default();
    let earth = spec_in(&cat, "Earth", 5.972e24, 6.371e6);
    // A takeover by deletion: the heir is the rock.
    let mut w = ThrowWorlds::default();
    let mut game = Game::new();
    w.throw(earth.obj, Some(&earth), &far_rock(), game.rate, UPos::ZERO).unwrap();
    game.lit_frame(&mut w, &cat, &none);
    let c = &mut w.collisions[0];
    let rock = c.thrown[0].0;
    let main = c.main;
    c.world().remove_body(main, KillReason::Deletion).unwrap();
    assert!(game.lit_frame(&mut w, &cat, &none).is_empty());
    assert_eq!(w.collisions[0].main, rock, "the main body went to the sun");
    // A miss leaving Earth, Earth moving away from the Sun faster than it holds it: the rock is removed, the sun stays,
    // and the collision ends by itself.
    let mut w = ThrowWorlds::default();
    let mut game = Game::new();
    // (It crosses 1,000 Earth radii, 6.371e9 m, in about 24 frames.)
    w.throw(earth.obj, Some(&earth), &rock_at(DVec3::new(6.3e9, 0.0, 0.0), DVec3::new(300_000.0, 0.0, 0.0)), 600.0, UPos::ZERO).unwrap();
    assert!(game.lit_frame(&mut w, &cat, &none).is_empty());
    let c = &mut w.collisions[0];
    let sun = c.suns.as_ref().unwrap()[0].id.unwrap();
    let away = -c.world().body(sun).unwrap().position.value.normalize() * 60_000.0;
    let (main, rock) = (c.main, c.thrown[0].0);
    let rock_velocity = c.world().body(rock).unwrap().velocity.value;
    c.world().edit(main, BodyEdit::Velocity(away)).unwrap();
    c.world().edit(rock, BodyEdit::Velocity(rock_velocity + away)).unwrap();
    let mut ends = Vec::new();
    for _ in 0..40 {
        ends.extend(game.lit_frame(&mut w, &cat, &none));
        if !ends.is_empty() {
            break;
        }
        let c = &mut w.collisions[0];
        assert!(c.world().body(sun).is_some(), "the sun was removed");
        assert!(c.others().all(|(id, _, _)| id != sun) && c.others_round().len() <= 1);
    }
    assert_eq!(ends, vec![(earth.obj, End::Done)]);
    assert_eq!(w.collisions[0].stats.removed_far, 1);
    assert!(w.collisions[0].world().body(sun).is_some());
}

/// Four collisions in one system: each is lit by the system's sun, each where it is from its own target.
#[test]
fn four_collisions_each_lit() {
    let cat = system();
    let none = BodyOverrides::default();
    let mut w = ThrowWorlds::default();
    let mut game = Game::at(1.0e5);
    for name in ["Mercury", "Venus", "Earth", "Mars"] {
        let s = spec_in(&cat, name, 5.0e23, 3.0e6);
        w.throw(s.obj, Some(&s), &far_rock(), game.rate, UPos::ZERO).unwrap();
    }
    for _ in 0..20 {
        assert!(game.lit_frame(&mut w, &cat, &none).is_empty());
    }
    let jd = game.jd;
    let au: Vec<f64> = w
        .iter_mut()
        .map(|c| {
            let [(_, _, got, want)] = sun_places(c, &cat, jd)[..] else { panic!() };
            assert!((got - want).length() < 1.0);
            got.length() / se_core::units::METERS_PER_AU
        })
        .collect();
    assert!(au.windows(2).all(|p| p[0] < p[1]), "{au:?}");
}

/// What the suns are for: over a simulated day Earth's world (without the surface grid here: the single-point
/// temperature) warms a little under its sun, where without one it cools; at 1,000x neither moves (measured: the start's
/// 288 K at 10,000x became 288.016 K lit and 287.937 K unlit).
#[test]
fn the_suns_keep_a_planet_warm() {
    let cat = system();
    let none = BodyOverrides::default();
    let earth = spec_in(&cat, "Earth", 5.972e24, 6.371e6);
    for rate in [1.0e4, 1.0e5] {
        let day = |suns: bool| {
            let mut w = ThrowWorlds { suns, ..ThrowWorlds::default() };
            let mut game = Game::at(rate);
            w.throw(earth.obj, Some(&earth), &far_rock(), rate, UPos::ZERO).unwrap();
            for _ in 0..(86_400.0 / (rate / 60.0)) as usize {
                assert!(game.lit_frame(&mut w, &cat, &none).is_empty());
            }
            assert_eq!(w.collisions[0].suns.as_ref().map(Vec::len), Some(usize::from(suns)));
            w.collisions[0].main_body().unwrap().temperature.unwrap().surface
        };
        let (lit, unlit) = (day(true), day(false));
        assert!(lit >= earth.surface_temperature_k && unlit < earth.surface_temperature_k - 0.05, "{rate}: lit {lit} K, unlit {unlit} K");
    }
}

/// Two collisions stepped side by side (`ThrowWorlds::run_frames`, on Bevy's compute pool) are the same, bit for bit,
/// as the same two stepped one after another: every body of both worlds and every frame's output, through both contacts
/// and their fragments.
#[test]
fn worlds_stepped_side_by_side_are_worlds_stepped_in_turn() {
    let world = || {
        let mut w = ThrowWorlds::default();
        for (target, rock) in [
            (spec(3, "Earth", 5.972e24, 6.371e6), sized_rock(1.0e5, DVec3::new(0.0, 0.0, 9.0e6), DVec3::new(0.0, 0.0, -1.0e4))),
            (spec(4, "Mars", 6.42e23, 3.39e6), sized_rock(1.0e5, DVec3::new(6.0e6, 0.0, 0.0), DVec3::new(-8.0e3, 0.0, 0.0))),
        ] {
            w.throw(target.obj, Some(&target), &rock, 600.0, UPos::ZERO).unwrap();
        }
        w
    };
    let bodies = |w: &mut ThrowWorlds| -> Vec<String> { w.iter_mut().flat_map(|c| c.world().bodies().map(|(id, b)| format!("{id:?} {b:?}")).collect::<Vec<_>>()).collect() };
    let (mut in_turn, mut side_by_side) = (world(), world());
    let mut jd = JD0;
    for frame in 0..60 {
        jd += 600.0 / 60.0 / 86_400.0;
        let g = GameFrame { jd, rate: 600.0, frozen: false, dt: 1.0 / 60.0, real_dt: 1.0 / 60.0, fps: 60.0, wall_ms: None };
        let one: Vec<_> = in_turn.iter_mut().map(|c| Some(c.run_frame(&g, SubstepBudget::Unbudgeted))).collect();
        let both = side_by_side.run_frames(&[true, true], &g, None);
        assert_eq!(one, both, "frame {frame}");
        assert!(bodies(&mut in_turn) == bodies(&mut side_by_side), "frame {frame}: the worlds differ");
    }
    let fragments = |w: &mut ThrowWorlds| w.iter_mut().map(|c| c.counts()).collect::<Vec<_>>();
    let counts = fragments(&mut side_by_side);
    assert!(counts.iter().all(|c| c[1] > 0), "both rocks hit and broke up: {counts:?}");
}
