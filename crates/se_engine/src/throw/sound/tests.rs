//! The tests of `sound.rs`.

use bevy::math::DQuat;
use se_core::usim::{RockMix, SubstepBudget, create};

use super::*;
use crate::throw::RecordId;
use crate::throw::worlds::{GameFrame, Make, TargetSpec, Throw};

const EARTH_R: f64 = 6.371e6;

fn rock(radius_m: f64, mix: RockMix) -> Body {
    create::rock(radius_m, mix, true, Some(280.0)).unwrap()
}

/// An impact with this opening angle (degrees) and a crater the size gate passes.
fn impact(opening_deg: f64) -> ImpactEvent {
    ImpactEvent { opening_angle: opening_deg.to_radians(), estimated_final_surface_radius: 1.0e6, ..Default::default() }
}

fn heard(scale: f32, on_screen: bool, collision: u32) -> Heard {
    Heard { scale, on_screen, collision, primary: BodyId { index: 0, version: 1 }, body_radius: EARTH_R, at: UPos::from_meters(DVec3::new(10.0 * EARTH_R, 0.0, 0.0)) }
}

/// One collision, number 0, seeded by `name`.
fn watch(name: &str) -> StepWatch<Listened> {
    let mut w = StepWatch::default();
    w.begin();
    w.observe(ObjectRef::Body(3), 1, || Listened::new(name));
    w.finish();
    w
}

/// The clip for three opening angles: aud §8's R3b frames 60 (4.66°, Scale 0.086: small) and 75 (19.78°, 0.366:
/// medium), and 40° (0.741: large); the class lines are 0.33 and 0.66 (aud §5.3).
#[test]
fn the_clip_by_the_crater_angle() {
    let (earth, moon) = (rock(EARTH_R, RockMix::Rock), rock(1_737_500.0, RockMix::Rock));
    let scale = |deg: f64| heard_scale(&earth, &moon, &impact(deg)).unwrap() as f32;
    assert!((scale(4.66) - 0.0863).abs() < 1e-3 && Clip::of(scale(4.66)) == Clip::Small);
    assert!((scale(19.78) - 0.3663).abs() < 1e-3 && Clip::of(scale(19.78)) == Clip::Medium);
    assert!((scale(40.0) - 0.7407).abs() < 1e-3 && Clip::of(scale(40.0)) == Clip::Large);
    assert_eq!(scale(90.0), 1.0);
    assert_eq!((Clip::of(0.33), Clip::of(0.331), Clip::of(0.66), Clip::of(0.661)), (Clip::Small, Clip::Medium, Clip::Medium, Clip::Large));
}

/// `(1 − d / (100 R))²`: aud §8's camera at 10 Earth radii hears 0.81; at the centre 1, at 50 radii 0.25, and nothing
/// at or beyond 100.
#[test]
fn the_volume_by_distance() {
    assert!((attenuation(10.0 * EARTH_R, EARTH_R) - 0.81).abs() < 1e-6);
    assert_eq!(attenuation(0.0, EARTH_R), 1.0);
    assert!((attenuation(50.0 * EARTH_R, EARTH_R) - 0.25).abs() < 1e-6);
    assert_eq!(attenuation(100.0 * EARTH_R, EARTH_R), 0.0);
    assert_eq!(attenuation(150.0 * EARTH_R, EARTH_R), 0.0);
    assert_eq!(attenuation(1.0, 0.0), 0.0);
}

/// Only two major bodies, an impactor denser than 2,000 kg/m³ (rock and iron, not ice), a struck body not being
/// destroyed, and an opening angle above 0.
#[test]
fn the_density_and_major_body_rules() {
    let earth = rock(EARTH_R, RockMix::Rock);
    assert!(earth.major_collider.is_some());
    let hit = impact(10.0);
    assert!(heard_scale(&earth, &rock(5.0e4, RockMix::Rock), &hit).is_some());
    assert!(heard_scale(&earth, &rock(5.0e4, RockMix::Iron), &hit).is_some());
    let ice = rock(5.0e4, RockMix::Ice);
    assert!(ice.density.value <= GAS_SOLID_DENSITY, "{}", ice.density.value);
    assert!(heard_scale(&earth, &ice, &hit).is_none());
    let mut fragment = rock(5.0e4, RockMix::Rock);
    fragment.major_collider = None;
    assert!(heard_scale(&earth, &fragment, &hit).is_none());
    let mut dying = rock(EARTH_R, RockMix::Rock);
    dying.pending_destruction = Some(se_core::usim::KillReason::None);
    assert!(heard_scale(&dying, &rock(5.0e4, RockMix::Rock), &hit).is_none());
    assert!(heard_scale(&earth, &rock(5.0e4, RockMix::Rock), &impact(0.0)).is_none());
    assert!(heard_scale(&earth, &rock(5.0e4, RockMix::Rock), &impact(f64::NAN)).is_none());
}

/// At most 15 impacts a frame are handed on (on screen first, then the loudest), at most 256 sounds live, and the
/// throttle waits 0.05 to 0.1 s between frames that start sounds.
#[test]
fn fifteen_a_frame_and_256_alive() {
    let mut rngs = watch("Earth");
    let mut m = Mixer::default();
    let mut many: Vec<Heard> = (0..20).map(|i| heard(0.05 * (i + 1) as f32, i % 7 == 0, 0)).collect();
    m.hand_on(1.0, false, &mut many, UPos::ZERO, true, &mut rngs);
    assert_eq!(m.starts.len(), IMPACT_LIMIT);
    // The three on screen first (scales 0.75, 0.40, 0.05), then the loudest of the rest (1.0 down to 0.35); the
    // quietest off screen (0.10 to 0.30) wait.
    let scales: Vec<f32> = m.starts.iter().map(|s| (s.heard.scale * 100.0).round() / 100.0).collect();
    assert_eq!(scales[..4], [0.75, 0.4, 0.05, 1.0], "{scales:?}");
    assert!(m.starts[..3].iter().all(|s| s.heard.on_screen) && scales[14] == 0.35, "{scales:?}");
    for s in m.starts.clone() {
        m.place(&s, Entity::PLACEHOLDER);
    }
    // The next frame, 10 ms on: the throttle holds; 200 ms on it lets them through.
    m.hand_on(0.01, false, &mut many, UPos::ZERO, true, &mut rngs);
    assert!(m.starts.is_empty());
    m.hand_on(0.2, false, &mut many, UPos::ZERO, true, &mut rngs);
    assert_eq!(m.starts.len(), IMPACT_LIMIT);
    // With 250 playing only 6 more start; with 256 none.
    let v = Voice::new(0, &heard(0.5, false, 0), Clip::Medium);
    m.voices.iter_mut().take(250).for_each(|s| *s = Some(v));
    m.hand_on(1.0, false, &mut many, UPos::ZERO, true, &mut rngs);
    assert_eq!(m.starts.len(), 6);
    m.voices.iter_mut().for_each(|s| *s = Some(v));
    m.hand_on(1.0, false, &mut many, UPos::ZERO, true, &mut rngs);
    assert!(m.starts.is_empty());
    // SE's volume at 0: none, as US's Effects volume at 0.
    let mut m = Mixer::default();
    m.hand_on(1.0, false, &mut many, UPos::ZERO, false, &mut rngs);
    assert!(m.starts.is_empty());
    // Beyond 100 radii none is made (US kills it on its first frame), but the throttle counts it.
    let mut far = vec![Heard { at: UPos::from_meters(DVec3::new(101.0 * EARTH_R, 0.0, 0.0)), ..heard(0.5, false, 0) }];
    m.hand_on(1.0, false, &mut far, UPos::ZERO, true, &mut rngs);
    assert!(m.starts.is_empty() && m.last_played == m.clock);
}

/// While the physics is frozen nothing starts, and a playing sound fades out over five frames and pauses; it plays on
/// when the physics runs again.
#[test]
fn nothing_while_frozen() {
    let mut rngs = watch("Earth");
    let mut m = Mixer::default();
    m.hand_on(1.0, true, &mut vec![heard(0.5, true, 0)], UPos::ZERO, true, &mut rngs);
    assert!(m.starts.is_empty());
    let mut v = Voice::new(0, &heard(0.5, false, 0), Clip::Medium);
    for _ in 0..6 {
        v.step(UPos::ZERO, false, false, 1.0);
    }
    let out = v.step(UPos::ZERO, false, false, 1.0);
    assert!((out.volume.unwrap() - 0.5 * 0.81).abs() < 1e-6, "{out:?}");
    let vols: Vec<Option<f32>> = (0..7).map(|_| v.step(UPos::ZERO, true, false, 1.0).volume).collect();
    // (f32's steps of 0.2 leave a trace of 3e-8 in the fade on the fifth, as in Unity: silent, and paused then.)
    assert!(vols[0].is_none() && v.paused && vols[6].is_some_and(|x| x < 1e-6), "{vols:?}");
    assert!(v.step(UPos::ZERO, false, false, 1.0).volume.is_none() && !v.paused);
    assert!(v.step(UPos::ZERO, false, false, 1.0).volume == Some(0.0));
    assert!(v.step(UPos::ZERO, false, false, 1.0).volume.unwrap() > 0.0);
}

/// A sound whose struck body goes, or whose collision ends, fades out and is dropped; one that plays out, or whose
/// body is beyond 100 radii, ends too.
#[test]
fn a_sound_is_dropped_when_its_body_goes() {
    for (place, why) in [(Place::BodyGone, Ended::BodyGone), (Place::CollisionGone, Ended::CollisionGone)] {
        let mut v = Voice::new(0, &heard(0.5, false, 0), Clip::Medium);
        for _ in 0..8 {
            v.step(UPos::ZERO, false, false, 1.0);
        }
        v.place = place;
        // Five frames of fading out, then dropped.
        let done: Vec<Option<Ended>> = (0..6).map(|_| v.step(UPos::ZERO, false, false, 1.0).done).collect();
        assert_eq!(done, [None, None, None, None, None, Some(why)]);
    }
    let mut v = Voice::new(0, &heard(0.5, false, 0), Clip::Small);
    v.step(UPos::ZERO, false, true, 1.0);
    assert_eq!(v.step(UPos::ZERO, false, true, 1.0).done, Some(Ended::Played));
    let mut v = Voice::new(0, &heard(0.5, false, 0), Clip::Small);
    v.place = Place::At(UPos::from_meters(DVec3::new(0.0, 101.0 * EARTH_R, 0.0)));
    v.step(UPos::ZERO, false, false, 1.0);
    assert_eq!(v.step(UPos::ZERO, false, false, 1.0).done, Some(Ended::OutOfRange));
}

/// The same collision gives the same clips and pitches in every run; another collision other pitches. Pitches lie in
/// 0.8 to 1.2.
#[test]
fn runs_repeat() {
    let run = |name: &str| -> Vec<(Clip, f32)> {
        let mut rngs = watch(name);
        let mut m = Mixer::default();
        let mut out = Vec::new();
        for i in 0..40 {
            let mut h = vec![heard(0.02 * i as f32, false, 0)];
            m.hand_on(0.05, false, &mut h, UPos::ZERO, true, &mut rngs);
            out.extend(m.starts.iter().map(|s| (s.clip, s.pitch)));
        }
        out
    };
    let (a, b, c) = (run("Earth"), run("Earth"), run("Mars"));
    assert!(a.len() > 5 && a.len() < 40, "{}", a.len());
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert!(a.iter().all(|(_, p)| (PITCH.0..=PITCH.1).contains(p)));
    assert!(a.first().is_some_and(|s| s.0 == Clip::Small) && a.last().is_some_and(|s| s.0 == Clip::Large), "{a:?}");
}

/// The watch tells a reset and a new throw at the same target from the old collision, and a held world from a stepped
/// one.
#[test]
fn the_watch_tells_collisions_apart() {
    let mut w: StepWatch<()> = StepWatch::default();
    let earth = ObjectRef::Body(3);
    let look = |w: &mut StepWatch<()>, frames: u64| {
        w.begin();
        let s = w.observe(earth, frames, || ());
        let r = (s.number, s.stepped);
        w.finish();
        r
    };
    assert_eq!(look(&mut w, 1), (0, true));
    assert_eq!(look(&mut w, 2), (0, true));
    assert_eq!(look(&mut w, 2), (0, false));
    assert_eq!(look(&mut w, 1), (1, true));
    w.begin();
    w.finish();
    assert!(w.is_empty());
    assert_eq!(look(&mut w, 0), (2, false));
}

fn earth() -> TargetSpec {
    let record = RecordId { name: "Earth".into(), radius_km: EARTH_R / 1000.0, mass_kg: 5.972e24 };
    TargetSpec {
        obj: ObjectRef::Body(3),
        name: "Earth".into(),
        mass_kg: 5.972e24,
        radius_m: EARTH_R,
        shape: DVec3::ONE,
        orient: DQuat::IDENTITY,
        spin: DVec3::ZERO,
        surface_temperature_k: 288.0,
        record,
        jd: 2_461_000.5,
        star: None,
    }
}

/// A rock of `radius_m` and `mix` thrown at Earth at 20 km/s from 400 km over its ground; the frames run (at 60 s a
/// frame) until US hears it or 60 frames pass: the frame of the first impact and of the first heard, and the first heard.
fn hit(radius_m: f64, mix: RockMix) -> (Option<u64>, Option<u64>, Option<Heard>, Option<f64>) {
    let mut w = ThrowWorlds::default();
    let spec = earth();
    let start = DVec3::new(-(EARTH_R + radius_m + 4.0e5), 0.0, 0.0);
    let t = Throw { make: Make::Rock(mix, radius_m), place: UPos::from_meters(start), velocity_ms: DVec3::new(2.0e4, 0.0, 0.0), surface_temperature_k: 280.0 };
    w.throw(spec.obj, Some(&spec), &t, 60.0, UPos::ZERO).unwrap();
    let view = View { pos: UPos::from_meters(DVec3::new(0.0, 0.0, 3.0 * EARTH_R)), rot: DQuat::IDENTITY, tan_half: (1.0, 0.6) };
    let (mut started, mut first_power, mut out) = (None, None, Vec::new());
    for f in 1..=60u64 {
        let g = GameFrame { jd: 2_461_000.5 + f as f64 * 60.0 / 86_400.0, rate: 60.0, frozen: false, dt: 1.0 / 60.0, real_dt: 1.0 / 60.0, fps: 60.0, wall_ms: None };
        let c = w.iter_mut().next().unwrap();
        c.run_frame(&g, SubstepBudget::Unbudgeted);
        let shown = c.shown(UPos::ZERO);
        let world = c.world();
        for e in &world.report().events {
            if let se_core::usim::ReportEvent::ImpactStarted { primary, secondary, estimated_total_energy, .. } = *e {
                started = started.or(Some(f));
                first_power = first_power.or(crate::throw::shake::impact(world, primary, secondary, estimated_total_energy, &shown).map(|i| i.0));
            }
        }
        collect(world, 0, &shown, &view, &mut out);
        if let Some(h) = out.first() {
            return (started, Some(f), Some(*h), first_power);
        }
    }
    (started, None, None, first_power)
}

/// In a real collision: a 100 km rock into Earth at 20 km/s is heard (the small clip: a rock that size opens a narrow
/// crater) from the frame its impact starts; the shake finds the same impact and its power; an ice ball of the same
/// size hits but is silent, as in US.
#[test]
fn a_real_impact_is_heard_from_its_first_frame() {
    let (started, heard_at, h, power) = hit(5.0e4, RockMix::Rock);
    let h = h.expect("the rock is heard");
    assert!(started.is_some() && heard_at == started, "{started:?} {heard_at:?}");
    assert_eq!(Clip::of(h.scale), Clip::Small, "{}", h.scale);
    assert!((h.body_radius / EARTH_R - 1.0).abs() < 0.01 && h.at.delta_m(UPos::ZERO).length() < 1.0e5, "{h:?}");
    // About 3.3e26 J over about 75 s (a crater 608 km across, a shock at 16 km/s).
    assert!(power.is_some_and(|p| (1e24..1e25).contains(&p)), "{power:?}");
    let (started, heard_at, _, _) = hit(5.0e4, RockMix::Ice);
    assert!(started.is_some() && heard_at.is_none(), "{started:?} {heard_at:?}");
}
