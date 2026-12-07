//! The lock-on (the user, 2026-11-07: "when i am flying supersonic, instead of left click punching, it will be to select object,
//! then when you press G ... it will lock on to the planet and while you are holding W to go forward the viltrumite will speed up
//! superfast or slower depending on how far the object is away from him (he cannot select things what will take him 5 minutes of
//! irl time to travel to) and slow down so he can smoothly arrive to planets").
//!
//! In supersonic fast flight the left button selects what's under the cross: the nearest marker within `LOCK_PICK_PX` (the system's
//! bodies always have one), else the port's own pick of the sky (stars, galaxies), handed over as a scripted click. G locks on to the
//! selection (any state; G again lets go), and W then flies him there: the view swings round to it, the speed is the distance left to
//! the stop over `LOCK_TAU_S` (so it falls by e every `LOCK_TAU_S` and he eases in), never over F7's cap (in air, near other bodies),
//! and W takes him straight up to it (the user, 2026-12-07: "immediately speed up the viltrumite to max speed that he can go"). He
//! stops `LOCK_ARRIVE_RADII` from its middle, in a hover. Nothing whose trip would take over `LOCK_REACH_S` can be selected this way or
//! locked on.

use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;

use crate::camera::{CommandQueue, FlyCamera, TravelKind};
use crate::data::SeData;
use crate::messages::Messages;
use crate::mods::ModInput;
use crate::overlay::ScreenMarkers;
use crate::universe::SimTime;

use super::hero::slerp_dir;
use super::{Hero, controls, tune};

/// Frames a pick handed to the port is waited for.
const PICK_WAIT_FRAMES: u8 = 4;

/// The left button selects (not punches): supersonic fast flight, not diving. (By last frame's flow, as the readout's prompt: the
/// button's reader here and the punches in `hero_move` must agree.)
pub fn picks(hero: &Hero) -> bool {
    hero.fast && !hero.dive && controls::supersonic(&hero.flow, hero.flow.speed)
}

/// Where he stops, from the middle: `LOCK_ARRIVE_RADII` of a planet's or a moon's radius, more of a star's (closer, its glare whites
/// out the view), and at least `LOCK_ARRIVE_MIN_M` over the surface.
pub fn arrive_m(obj: ObjectRef, radius: f64) -> f64 {
    let radii = match obj {
        ObjectRef::Body(_) => tune::LOCK_ARRIVE_RADII.0,
        ObjectRef::Star(_) => tune::LOCK_ARRIVE_RADII.1,
        _ => tune::LOCK_ARRIVE_RADII.2,
    };
    (radius * radii).max(radius + tune::LOCK_ARRIVE_MIN_M)
}

/// Where a target is now, and how far from its middle he stops. A barycentre (a point: "Sirius" picked by name is the one between
/// Sirius A and B) stops him by its biggest star, not 2 km from the empty middle 10 AU from either.
pub fn stop_of(eph: &Ephemeris, obj: ObjectRef, jd: f64) -> (UPos, f64) {
    let at = stops_at(eph, obj);
    (eph.position(at, jd), arrive_m(at, eph.radius_m(at)))
}

/// What he stops by: the target, or a barycentre's biggest star (`stop_of`). Never a body in his way (`way`'s `near`).
pub fn stops_at(eph: &Ephemeris, obj: ObjectRef) -> ObjectRef {
    main_star(eph, obj).unwrap_or(obj)
}

/// A barycentre's biggest star, through barycentres under it (a few levels).
fn main_star(eph: &Ephemeris, obj: ObjectRef) -> Option<ObjectRef> {
    let cat = eph.catalog;
    let is_bary = |o: ObjectRef| matches!(o, ObjectRef::Star(i) if cat.stars.get(i as usize).is_some_and(|s| s.barycenter));
    if !is_bary(obj) {
        return None;
    }
    let (mut level, mut best) = (vec![obj], None::<(ObjectRef, f64)>);
    for _ in 0..4 {
        let mut next = Vec::new();
        for &b in &level {
            let ObjectRef::Star(i) = b else { continue };
            // (Children may be filed under any of its names.)
            let mut kids: Vec<ObjectRef> = Vec::new();
            for &k in cat.stars[i as usize].names.iter().flat_map(|n| cat.children_of(n)) {
                if matches!(k, ObjectRef::Star(_)) && k != b && !kids.contains(&k) {
                    kids.push(k);
                }
            }
            for k in kids {
                if is_bary(k) {
                    next.push(k);
                } else if best.is_none_or(|(_, r)| eph.radius_m(k) > r) {
                    best = Some((k, eph.radius_m(k)));
                }
            }
        }
        level = next;
    }
    best.map(|(k, _)| k)
}

/// Close enough to the stop to call it arrived.
pub fn done_m(arrive: f64) -> f64 {
    (arrive * tune::LOCK_DONE_SHARE).max(1.0)
}

/// The speed the lock asks for with `remaining` metres to the stop.
pub fn lock_speed(remaining: f64) -> f64 {
    remaining.max(0.0) / tune::LOCK_TAU_S
}

/// The speed one step on: with `go` straight up to what the lock asks for or `cap`, whichever is less (`LOCK_RISE_TAU_S`: the most he
/// can go, at once); without, held; over `cap` braked down to it with F7's time constant. Never over what the lock asks for, at once:
/// coming in faster (fast flight has no top), a brake on a time constant passed the stop in a frame or two.
pub fn step_speed(speed: f64, remaining: f64, go: bool, cap: f64, dt: f64) -> f64 {
    let ask = lock_speed(remaining);
    let want = ask.min(cap);
    let v = if speed > want {
        want + (speed - want) * (-dt / tune::CAP_BRAKE_TAU_S).exp()
    } else if go {
        want + (speed - want) * (-dt / tune::LOCK_RISE_TAU_S).exp()
    } else {
        speed
    };
    v.min(ask)
}

/// Fast flight one step on, locked (frame-relative velocity, universe axes): the heading turns towards `aim` at `steer` (1/s); W
/// (`go`) speeds him up by `step_speed`, turning back towards it he slows as he turns; S halves the speed as in fast flight.
#[allow(clippy::too_many_arguments)]
pub fn fly(v: DVec3, aim: DVec3, go: bool, brake: bool, steer: f64, cap: f64, remaining: f64, dt: f64) -> DVec3 {
    let speed = v.length();
    let now = v.try_normalize().unwrap_or(aim);
    let dir = slerp_dir(now, aim, 1.0 - (-steer * dt).exp());
    let mut new_speed = step_speed(speed, remaining, go && !brake, cap, dt);
    if go && now.dot(aim) < 0.0 {
        new_speed = new_speed.min(speed * 0.5f64.powf(dt / tune::BRAKE_HALF_S));
    }
    if brake {
        new_speed *= 0.5f64.powf(dt / tune::S_BRAKE_HALF_S);
    }
    dir * new_speed.min(tune::GUARD_MS)
}

/// Where a trip starts from, for its estimate (`Hero.leaving`, worked out every frame): his speed; how far he is from the middle of
/// the body he's near (infinite with none) and its up there; how far the nearest surface is, out of whose air the cap is
/// `CAP_SPACE_PER_S` of the way to it, so it grows as he leaves; the air over him, where the cap is the air's; his stacks' lift of the
/// cap; and how far the nearest star stays on the way (`LOCK_FIELD_M` among a galaxy's stars, else none).
#[derive(Clone, Copy, Debug)]
pub struct Leaving {
    pub speed: f64,
    pub centre: f64,
    pub up: DVec3,
    pub surface: f64,
    pub air_up: f64,
    pub lift: f64,
    pub field: f64,
}

impl Default for Leaving {
    fn default() -> Self {
        Self { speed: 0.0, centre: f64::INFINITY, up: DVec3::Z, surface: 0.0, air_up: 0.0, lift: 1.0, field: tune::LOCK_FIELD_M }
    }
}

impl Leaving {
    /// The cap `gone` metres along the way `toward` a target (unit, universe axes), as `way` flies it: out of the air at least
    /// `LOCK_CLIMB_DEG` steep, then straight at it (over a body in the way at that climb, taken as all along); the nearest surface the
    /// body he leaves, the stars he passes no nearer than `field`.
    fn caps(&self, toward: DVec3) -> impl Fn(f64) -> f64 {
        let climb = tune::LOCK_CLIMB_DEG.to_radians().sin();
        let sin_e = toward.dot(self.up).clamp(-1.0, 1.0);
        let air_m = self.air_up / sin_e.max(climb);
        let (c0, after) = (self.centre, if sin_e < 0.0 { climb } else { sin_e });
        // Out of the air, from the middle; and the radius his surface distance is measured from.
        let c1 = (c0 * c0 + air_m * air_m + 2.0 * c0 * air_m * sin_e.max(climb)).sqrt();
        let ground = c0 - self.surface;
        let me = *self;
        move |gone: f64| {
            let cap = if gone < air_m {
                tune::CAP_AIR_MS
            } else {
                let g = gone - air_m;
                let surface = if c0.is_finite() { (c1 * c1 + g * g + 2.0 * c1 * g * after).sqrt() - ground } else { me.surface + gone };
                super::hero::space_cap(surface.min(me.field))
            };
            (cap * me.lift).min(tune::GUARD_MS)
        }
    }
}

/// How long the trip takes from `distance` (to the target's middle, `toward` it: unit, universe axes), W held all the way: the cap
/// as he leaves where he is, the lock's own speed as he comes in (without other bodies' caps on the way or the target's motion: an
/// estimate). `None` past `LOCK_REACH_S`.
pub fn trip_time(distance: f64, arrive: f64, from: Leaving, toward: DVec3) -> Option<f64> {
    let done = done_m(arrive);
    let dt = 1.0 / 30.0;
    let cap = from.caps(toward);
    let (mut left, mut v, mut t, mut gone) = (distance - arrive, from.speed.max(0.0), 0.0, 0.0);
    while left > done {
        if t > tune::LOCK_REACH_S {
            return None;
        }
        v = step_speed(v, left, true, cap(gone), dt);
        left -= v * dt;
        gone += v * dt;
        t += dt;
    }
    (t <= tune::LOCK_REACH_S).then_some(t)
}

/// The way to a locked target from `pos`.
#[derive(Clone, Copy, Debug)]
pub struct Way {
    /// Where to fly (unit, universe axes): straight at it, or over the horizon of the body he's near while that's in the way.
    pub heading: DVec3,
    /// To its middle, and to the stop.
    pub distance: f64,
    pub remaining: f64,
    pub arrive: f64,
}

/// `arrive`: from `stop_of`. `near`: the body he's near (its middle, its radius with its air), unless that's the target.
pub fn way(target: UPos, arrive: f64, pos: UPos, near: Option<(UPos, f64)>) -> Way {
    let to = target.delta_m(pos);
    let distance = to.length();
    let straight = to.try_normalize().unwrap_or(DVec3::Z);
    let mut heading = straight;
    if let Some((c, r)) = near {
        let to_c = c.delta_m(pos);
        let along = to_c.dot(straight);
        let up = (-to_c).try_normalize().unwrap_or(DVec3::Z);
        let a = tune::LOCK_CLIMB_DEG.to_radians();
        // The line passes through the body (and its air, a little margin) before it gets there: over its horizon first. In its air,
        // at least as steeply whatever the way: a shallow way through the air holds him to the air's cap all along it.
        let blocked = along > 0.0 && along < distance && (to_c - straight * along).length() < r * 1.02;
        let in_air = to_c.length() < r && straight.dot(up) < a.sin();
        if blocked || in_air {
            let flat = (straight - up * straight.dot(up)).try_normalize().unwrap_or_else(|| up.any_orthonormal_vector());
            heading = (flat * a.cos() + up * a.sin()).normalize();
        }
    }
    Way { heading, distance, remaining: distance - arrive, arrive }
}

/// How far, in what reads: m and km, AU, light years.
pub fn format_distance(m: f64) -> String {
    let m = m.max(0.0);
    if m < 1.0e9 {
        super::readout::format_height(m)
    } else if m < 1.0e15 {
        format!("{:.2} AU", m / 1.495_978_707e11)
    } else {
        format!("{:.2} ly", m / 9.460_730_472_580_8e15)
    }
}

/// "12 s", "3 min 20 s".
pub fn format_time(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    if s < 60 { format!("{s} s") } else { format!("{} min {:02} s", s / 60, s % 60) }
}

/// A selection the port's sky pick is making for him: the one before it, frames left to wait.
#[derive(Clone, Copy, Debug)]
pub struct PickWait {
    pub before: Option<ObjectRef>,
    pub frames: u8,
}

/// Whether he can go to `obj` from where he is: its trip time, or why not.
fn reach(hero: &Hero, eph: &Ephemeris, jd: f64, obj: ObjectRef) -> Result<f64, String> {
    let (at, arrive) = stop_of(eph, obj, jd);
    let d = at.delta_m(hero.world.0);
    let to = d.length();
    if to - arrive <= done_m(arrive) {
        return Err("already there".into());
    }
    trip_time(to, arrive, hero.leaving, d / to).ok_or_else(|| format!("over {} away", format_time(tune::LOCK_REACH_S)))
}

/// The left button in supersonic flight, the waits for the port's pick, G, and the notes `hero_move` leaves. Before `hero_move`.
#[allow(clippy::too_many_arguments)]
pub(super) fn lock_keys(
    input: Res<ModInput>,
    mut hero: ResMut<Hero>,
    mut cam: ResMut<FlyCamera>,
    markers: Res<ScreenMarkers>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut script: ResMut<CommandQueue>,
    data: Res<SeData>,
    sim: Res<SimTime>,
    mut msg: ResMut<Messages>,
) {
    let hero = &mut *hero;
    if let Some(note) = hero.note.take() {
        msg.show(note);
    }
    let eph = Ephemeris::new(&data.catalog);
    let name = |o: ObjectRef| data.catalog.display_name(o).to_string();
    let travelling = cam.travel.as_ref().is_some_and(|t| matches!(t.kind, TravelKind::Goto | TravelKind::Land));
    // The port's pick made a selection: too far, and it's undone.
    if let Some(mut wait) = hero.pick_wait.take() {
        if cam.selected != wait.before {
            if let Some(obj) = cam.selected {
                match reach(hero, &eph, sim.jd, obj) {
                    Ok(t) => msg.show(format!("{}: {} away. G: lock on", name(obj), format_time(t))),
                    Err(why) => {
                        info!("viltrumite: {} picked in the sky, too far: {why}", name(obj));
                        msg.show(format!("{} is too far: {why}", name(obj)));
                        cam.selected = wait.before;
                    }
                }
            }
        } else if wait.frames > 0 {
            wait.frames -= 1;
            hero.pick_wait = Some(wait);
        }
    }
    if input.left_pressed && picks(hero) && !travelling {
        let Ok(window) = windows.single() else { return };
        let centre = Vec2::new(window.width(), window.height()) * 0.5;
        let px = tune::LOCK_PICK_PX * (window.height() / 1080.0).max(0.5);
        let best = markers.items.iter().map(|m| (m.obj, m.screen.distance(centre))).filter(|(_, d)| *d < px).min_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((obj, _)) => match reach(hero, &eph, sim.jd, obj) {
                Ok(t) => {
                    cam.selected = Some(obj);
                    msg.show(format!("{}: {} away. G: lock on", name(obj), format_time(t)));
                    info!("viltrumite: selected {} under the cross ({:.0} s away)", name(obj), t);
                }
                Err(why) => {
                    info!("viltrumite: {} under the cross, too far: {why}", name(obj));
                    msg.show(format!("{} is too far: {why}", name(obj)));
                }
            },
            None => {
                // Stars and galaxies: the port's own pick, through the ray of the cross.
                hero.pick_wait = Some(PickWait { before: cam.selected, frames: PICK_WAIT_FRAMES });
                script.click = Some(centre);
            }
        }
    }
    if input.g_pressed && !input.shift && !input.ctrl && !input.alt && !travelling {
        // G again (or with nothing else selected) lets go; with something else selected, locks on to that.
        let release = hero.lock.filter(|&l| cam.selected.is_none_or(|s| s == l));
        match (release, cam.selected) {
            (Some(l), _) => {
                hero.lock = None;
                msg.show(format!("Lock on {} released", name(l)));
            }
            (None, Some(obj)) => match reach(hero, &eph, sim.jd, obj) {
                Ok(t) => {
                    hero.lock = Some(obj);
                    msg.show(format!("Locked on {}: {}. Hold W to fly there", name(obj), format_time(t)));
                    info!("viltrumite: locked on {} ({:.0} s)", name(obj), t);
                }
                Err(why) => {
                    info!("viltrumite: can't lock on {}: {why}", name(obj));
                    msg.show(format!("Can't lock on {}: {why}", name(obj)));
                }
            },
            (None, None) => msg.show("Nothing selected: in supersonic flight the left button selects what's under the cross".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EARTH_R: f64 = 6.371e6;
    /// Straight up from where he is, and level.
    const UP: DVec3 = DVec3::Z;
    const LEVEL: DVec3 = DVec3::X;

    /// In space 1,000 km over Earth at the barrier's speed.
    fn over_earth() -> Leaving {
        Leaving { speed: 340.0, centre: EARTH_R + 1.0e6, up: UP, surface: 1.0e6, air_up: 0.0, lift: 1.0, field: tune::LOCK_FIELD_M }
    }

    /// `h` metres over Earth, standing still, `air` metres of air over him.
    fn over_ground(h: f64, air: f64) -> Leaving {
        Leaving { speed: 0.0, centre: EARTH_R + h, surface: h, air_up: air, ..over_earth() }
    }

    #[test]
    fn a_barycentre_stops_him_by_its_biggest_star() {
        let mut c = se_core::catalog::Catalog::new();
        c.load_sc(
            r#"
StarBarycenter "Sirius" { RA 6 45 08.9 Dec -16 42 58 Dist 2.637 }
Star "Sirius B" { ParentBody "Sirius" Class "DA2" MassSol 1.02 Orbit { SemiMajorAxis 13.3 Period 50.1 Eccentricity 0.59 } }
Star "Sirius A" { ParentBody "Sirius" Class "A1V" MassSol 2.06 Orbit { SemiMajorAxis 6.6 Period 50.1 Eccentricity 0.59 } }
"#,
            "test.sc",
        );
        c.finalize();
        let eph = Ephemeris::new(&c);
        let (bary, a, b) = (c.find("Sirius").unwrap(), c.find("Sirius A").unwrap(), c.find("Sirius B").unwrap());
        assert!(eph.radius_m(bary) == 0.0 && eph.radius_m(a) > eph.radius_m(b), "{} {}", eph.radius_m(a), eph.radius_m(b));
        assert_eq!(main_star(&eph, bary), Some(a));
        assert_eq!(main_star(&eph, a), None);
        let jd = 2_461_000.5;
        let (at, arrive) = stop_of(&eph, bary, jd);
        assert!(at.delta_m(eph.position(a, jd)).length() < 1.0);
        assert!((arrive - arrive_m(a, eph.radius_m(a))).abs() < 1e-6 && arrive > 1e9, "{arrive}");
        // A star of its own stops him as before.
        assert_eq!(stop_of(&eph, b, jd).1, arrive_m(b, eph.radius_m(b)));
    }

    #[test]
    fn the_speed_is_the_distance_left_over_its_time_and_w_goes_straight_to_it() {
        assert!((lock_speed(6.0e6) - 6.0e6 / tune::LOCK_TAU_S).abs() < 1e-6);
        assert_eq!(lock_speed(-5.0), 0.0);
        // No top of its own: far off it asks for more than light's.
        assert!(lock_speed(1e30) > 1e29);
        // W: from a hover up to the most he can go within a third of a second (the user's "immediately").
        let mut v = 0.0;
        for _ in 0..20 {
            v = step_speed(v, 1e20, true, 30_000.0, 1.0 / 60.0);
        }
        assert!(v > 30_000.0 * 0.98 && v <= 30_000.0, "{v}");
        assert!(step_speed(1e9, 3.0, true, f64::INFINITY, 0.01) < 1e9);
        // Let go of W: held, unless that's more than it asks for here.
        assert_eq!(step_speed(5_000.0, 1e20, false, f64::INFINITY, 0.1), 5_000.0);
        // F7's cap still holds.
        assert!(step_speed(1e6, 1e20, true, 30_000.0, 1.0) < 30_100.0);
    }

    #[test]
    fn he_eases_in_and_arrives_without_passing_it_when_it_said() {
        // Earth to the Moon from orbit: a few seconds, the last of them easing in.
        let (d, arrive) = (3.84e8, arrive_m(ObjectRef::Body(0), 1.737e6));
        let from = over_earth();
        let t = trip_time(d, arrive, from, UP).expect("the Moon is in reach");
        assert!((4.0..12.0).contains(&t), "{t}");
        // Flown at 60 frames a second under the same caps: there when it said, never past the stop.
        let (mut left, mut v, mut gone, mut most, mut took) = (d - arrive, from.speed, 0.0, 0.0f64, 0.0);
        let dt = 1.0 / 60.0;
        let cap = from.caps(UP);
        while left > done_m(arrive) {
            v = step_speed(v, left, true, cap(gone), dt);
            left -= v * dt;
            gone += v * dt;
            took += dt;
            most = most.max(v);
            assert!(left > 0.0, "passed the stop");
            assert!(took < 60.0, "never got there");
        }
        assert!((took - t).abs() < 0.5, "took {took} s, said {t} s");
        // Going faster than light on the way.
        assert!(most > 3.0e8, "{most}");
    }

    #[test]
    fn far_things_are_quicker_and_the_air_and_the_stars_hold_him() {
        let ly = 9.4607e15;
        let star = arrive_m(ObjectRef::Star(0), 6.96e8);
        let from = over_earth();
        // The old top (ten million times light's) took over 4 minutes to 80 light years and refused 100.
        let near = trip_time(4.37 * ly, star, from, UP).expect("Alpha Centauri");
        assert!(near < 30.0, "Alpha Centauri {near}");
        assert!(trip_time(80.0 * ly, star, from, UP).is_some_and(|t| t < 50.0), "80 light years");
        // Among the stars the cap holds him to about 6 light years a second: Betelgeuse a couple of minutes; Deneb and Andromeda over
        // five (the user: "unless it is super far away"). Out of the galaxies nothing holds him but the start and the end.
        let betelgeuse = trip_time(640.0 * ly, star, from, UP).expect("Betelgeuse");
        assert!((90.0..200.0).contains(&betelgeuse), "Betelgeuse {betelgeuse}");
        assert!(trip_time(2_600.0 * ly, star, from, UP).is_none(), "Deneb");
        let andromeda = arrive_m(ObjectRef::Galaxy(0), 1e21);
        assert!(trip_time(2.5e6 * ly, andromeda, from, UP).is_none(), "Andromeda");
        let between = Leaving { centre: f64::INFINITY, surface: 1e21, field: f64::INFINITY, ..from };
        assert!(trip_time(2.5e6 * ly, andromeda, between, LEVEL).is_some_and(|t| t < 30.0), "Andromeda from between the galaxies");
        // Flying flat out far from everything (fast flight has no top): only the easing in is left, never an instant trip (the old
        // estimate read seconds for anything once he was past its top, and the old brake passed the stop).
        let deep = Leaving { speed: 1e20, centre: f64::INFINITY, surface: ly, ..from };
        let fast = trip_time(4.37 * ly, star, deep, LEVEL).expect("Alpha Centauri, flying flat out");
        assert!(fast > 10.0 && fast < near, "{fast} flat out, {near} from orbit");
        let mut v = 1e20;
        let mut left = 4.37 * ly - star;
        for _ in 0..60 * 30 {
            v = step_speed(v, left, true, 1e21, 1.0 / 60.0);
            left -= v / 60.0;
            assert!(left > 0.0, "passed the stop");
        }
        // In the air the air's cap holds until he's out: Earth's 212 km, at 55 degrees for a target low in the sky (`way` climbs at
        // least that), is about 9 s at 30 km/s; straight up 7 s (and out of it, overhead the cap grows faster); a stack shortens it.
        let (d, moon) = (3.84e8, arrive_m(ObjectRef::Body(0), 1.737e6));
        let ground = over_ground(3.0, 212e3);
        let (up, out) = (trip_time(d, moon, ground, LEVEL).unwrap(), trip_time(d, moon, over_ground(212e3, 0.0), LEVEL).unwrap());
        assert!((7.5..10.5).contains(&(up - out)), "{up} from the ground, {out} from the air's top");
        let overhead = trip_time(d, moon, ground, UP).unwrap();
        assert!((2.0..6.0).contains(&(up - overhead)), "{up} low, {overhead} overhead");
        assert!(trip_time(d, moon, Leaving { lift: 1.5, ..ground }, LEVEL).unwrap() < up - 2.0);
        // The reach still holds: a way through air nearly forever is refused.
        assert!(trip_time(d, moon, Leaving { air_up: 1.0e10, ..ground }, LEVEL).is_none());
    }

    #[test]
    fn a_target_low_in_the_sky_takes_longer_to_leave_for() {
        // Out of the air, flying level his height grows slowly at first, and with it the cap (the checker's run: 2x a second, not 20x).
        let (d, star) = (8.6 * 9.4607e15, arrive_m(ObjectRef::Star(0), 1.19e9));
        let from = over_ground(212e3, 0.0);
        let (level, overhead) = (trip_time(d, star, from, LEVEL).unwrap(), trip_time(d, star, from, UP).unwrap());
        let half = trip_time(d, star, from, (LEVEL + UP).normalize()).unwrap();
        assert!(level > overhead + 1.0 && half > overhead && half < level, "{level} level, {half} at 45, {overhead} overhead");
        // Below his horizon `way` climbs over the planet: counted as that climb, between the two.
        let below = trip_time(d, star, from, (LEVEL - UP * 0.2).normalize()).unwrap();
        assert!(below < level && below > overhead, "{below}");
    }

    #[test]
    fn a_body_in_the_way_is_climbed_over() {
        let r = 6.371e6;
        let c = UPos::ZERO;
        // Standing on top of it, the target straight through it: up over the horizon.
        let pos = c.offset_m(DVec3::Z * (r + 1_000.0));
        let target = c.offset_m(DVec3::NEG_Z * 4.0e8);
        let w = way(target, arrive_m(ObjectRef::Body(0), 1.7e6), pos, Some((c, r)));
        let climb = w.heading.dot(DVec3::Z).asin().to_degrees();
        assert!((climb - tune::LOCK_CLIMB_DEG).abs() < 1.0, "{climb}");
        // A target over the horizon: straight at it.
        let target = c.offset_m(DVec3::new(4.0e8, 0.0, 2.0e8));
        let w = way(target, arrive_m(ObjectRef::Body(0), 1.7e6), pos, Some((c, r)));
        assert!(w.heading.dot(target.delta_m(pos).normalize()) > 0.9999);
        assert!((w.remaining - (w.distance - arrive_m(ObjectRef::Body(0), 1.7e6))).abs() < 1e-6);
        // In its air (the radius given with it), a target low over the horizon: out of the air steeply first. Overhead: straight.
        let air_r = r + 200e3;
        let target = c.offset_m(DVec3::new(4.0e8, 0.0, 4.0e8 * 10f64.to_radians().tan()));
        let w = way(target, arrive_m(ObjectRef::Body(0), 1.7e6), pos, Some((c, air_r)));
        let climb = w.heading.dot(DVec3::Z).asin().to_degrees();
        assert!((climb - tune::LOCK_CLIMB_DEG).abs() < 1.0, "{climb}");
        assert!(w.heading.y.abs() < 1e-9 && w.heading.x > 0.0, "towards it: {}", w.heading);
        let target = c.offset_m(DVec3::Z * 4.0e8);
        let w = way(target, arrive_m(ObjectRef::Body(0), 1.7e6), pos, Some((c, air_r)));
        assert!(w.heading.dot(DVec3::Z) > 0.9999);
        // Over its air: straight at the low one.
        let high = c.offset_m(DVec3::Z * (air_r + 1_000.0));
        let target = c.offset_m(DVec3::new(4.0e8, 0.0, 4.0e8 * 10f64.to_radians().tan() + air_r));
        let w = way(target, arrive_m(ObjectRef::Body(0), 1.7e6), high, Some((c, air_r)));
        assert!(w.heading.dot(target.delta_m(high).normalize()) > 0.9999);
    }

    #[test]
    fn times_read_plainly() {
        assert_eq!(format_time(12.4), "12 s");
        assert_eq!(format_time(200.0), "3 min 20 s");
        assert_eq!(format_distance(3.2e6), "3200 km");
        assert_eq!(format_distance(4.5e12), "30.08 AU");
        assert_eq!(format_distance(4.13e16), "4.37 ly");
    }
}
