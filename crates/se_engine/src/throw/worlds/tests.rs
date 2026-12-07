//! The tests of `worlds.rs`.

use super::*;

const JD0: f64 = 2_461_000.5;

fn spec(i: u32, name: &str, mass: f64, radius: f64) -> TargetSpec {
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
    }
}

/// A rock of 50 km radius at `place` from the main body's centre while that is drawn at the origin.
fn rock_at(place: DVec3, velocity: DVec3) -> Throw {
    Throw { mix: RockMix::Rock, radius_m: 50_000.0, place: UPos::from_meters(place), velocity_ms: velocity, surface_temperature_k: 280.0 }
}

/// The game's clock in the tests: 600 s/s at 60 frames a second, in fixed-frame timing.
struct Game {
    jd: f64,
}

impl Game {
    fn new() -> Game {
        Game { jd: JD0 }
    }

    /// Every collision runs one frame; returns the ends.
    fn frame(&mut self, w: &mut ThrowWorlds) -> Vec<(ObjectRef, End)> {
        self.jd += 10.0 / 86_400.0;
        let g = GameFrame { jd: self.jd, rate: 600.0, frozen: false, dt: 1.0 / 60.0, real_dt: 1.0 / 60.0, fps: 60.0, wall_ms: None };
        w.iter_mut().filter_map(|c| c.run_frame(&g, SubstepBudget::Unbudgeted).1.map(|e| (c.target, e))).collect()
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
    let mut bad = rock_at(DVec3::new(1.0e14, 0.0, 0.0), DVec3::ZERO);
    assert!(w.throw(s.obj, Some(&s), &bad, 600.0, UPos::ZERO).unwrap_err().contains("within"));
    bad = rock_at(away, DVec3::new(c * 1.0001, 0.0, 0.0));
    assert!(w.throw(s.obj, Some(&s), &bad, 600.0, UPos::ZERO).unwrap_err().contains("light"));
    assert!(w.is_empty());
    assert!(check_throw(5.0e4, DVec3::new(1.0e308, 0.0, 0.0), DVec3::new(c, 0.0, 0.0)).unwrap_err().contains("within"));
    assert!(check_throw(f64::NAN, away, DVec3::ZERO).unwrap_err().contains("finite"));
    assert!(check_throw(5.0e4, away, DVec3::new(0.0, f64::INFINITY, 0.0)).unwrap_err().contains("finite"));
    assert!(check_throw(0.0, away, DVec3::ZERO).unwrap_err().contains("diameter"));
    assert!(check_throw(5.0e11 * 1.001, away, DVec3::ZERO).unwrap_err().contains("diameter"));
    assert!(check_throw(5.0e4, away, DVec3::splat(1.0e300)).is_err(), "a speed whose square overflows");
    assert_eq!(check_throw(5.0e11, DVec3::new(0.0, 1.0e13, 0.0), DVec3::new(0.0, 0.0, c)), Ok(()));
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
        mix: RockMix::Iron,
        radius_m: 4.0e6,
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
        let rock = Throw { radius_m: 1.7375e6, ..rock_at(DVec3::new(0.0, 0.0, 6.0e7), DVec3::new(0.0, 0.0, -3.0e4)) };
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
