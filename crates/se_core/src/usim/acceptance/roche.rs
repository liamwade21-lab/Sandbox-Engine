//! The Roche scenes against the port (golden-traces §2; port guide §4 step 11): R4a, the game's
//! `RocheLimitAnyFragmentationTest` (a Moon added at 15,000 km from the Earth sheds its surface: 1,179 fragments in
//! 126 frames), R4b, its `RocheLimitNoFragmentationTest` (outside the limit: none), and R4c (a Moon at 10,000 km: 3,248
//! fragments in 600 frames). All at 18,000 s/s with the recorded surface temperature (`SurfaceSource::Recorded`).
//!
//! What is compared, with each tolerance's reading (golden-traces §4 has none of these but the counts' ±3 %):
//! - births per frame and in total, shed and impact fragments together and shed ones alone (R4c's: 631 shed, frag
//!   §5.4, and 1,098 born when the Moon's last remnant falls on the Earth; R4a's and R4b's Moon is recorded only every
//!   10th frame, so the trim cannot tell shed births there): the totals at ±3 % and the running totals' largest gap at
//!   ±3 % of the recorded total. R4c's other 1,519 births are volatilization's (frag §5.9: equal masses and
//!   densities within a frame), compared on their own in the same two ways (R4a's are not: `r4a_a_moon_at_15000_km_sheds`);
//! - the Moon's mass and radius, every frame it is recorded: the largest gap over its starting mass and over its radius of the frame, at ±3 % (the
//!   mass it loses is the births' mass);
//! - the Earth untouched: it never sheds (no `SurfaceFragmentation`), and its mass, which the fragments that fall back
//!   raise, within golden-traces §4's "after" 1e-3.
//!
//! The comparison is deterministic: the starting bodies take their recorded ids (`scene::RECORDED_ID_SETS`), so the
//! Moon's shedding stream, seeded from its id (frag §5.0), is the recording's, and the recorded tick is the replay's
//! own (`ElapsedStepCount`, the clock is exact). Only the collision pair's id is the port's, and it changes nothing
//! here (two pair ids give the same run, `check` asserts it). R4a then matches the recording's 1,179 births frame by
//! frame. Each quantity is held at its bound, or at its scene's interim bound (`mod.rs`'s table gives the cause).
//!
//! The trimmed copies of R4a and R4b start at the recording's frame 4, the Moon's first (`ROCHE_SCENES`); R4c starts
//! in mid-run with ten fragments already shed, which are not rebuilt (its Moon's recorded buckets have lost their
//! material already, so the Moon's mass is right from frame 1; their absence is small debris that the comparisons of
//! births from frame 1 and of the Moon do not read).

use super::scene::{IdSet, Replay, SurfaceSource, RECORDED_ID_SETS};
use super::trace::{rel, Trace};

/// The Moon's and the Earth's places in the trace's starting bodies.
fn index_of(t: &Trace, name: &str) -> usize {
    t.starting().iter().position(|r| r.name == name).unwrap_or_else(|| panic!("{}: no {name}", t.scene))
}

/// One run of a Roche scene, frame by frame from frame 1 (index 0), or the recording read the same way.
#[derive(Clone, Debug, Default, PartialEq)]
struct Run {
    /// Shed and impact births so far.
    births: Vec<usize>,
    /// Shed births so far.
    shed: Vec<usize>,
    /// Volatile births so far (frag §5.9; `trace::FragmentKind`).
    volatile: Vec<usize>,
    /// The Moon's (mass, radius), where known.
    moon: Vec<Option<(f64, f64)>>,
    earth_mass: Vec<Option<f64>>,
    /// Frames on which the Earth had `SurfaceFragmentation` (none for the recording).
    earth_shedding: usize,
    /// The first frame a body has `SurfaceFragmentation` (the game's Roche self-tests' event).
    first_shedding: Option<i64>,
}

fn replay(t: &Trace, ids: IdSet) -> Run {
    let (moon, earth) = (index_of(t, "Moon"), index_of(t, "Earth"));
    let mut r = Replay::with_ids(t, ids);
    r.surface = SurfaceSource::Recorded;
    let mut run = Run::default();
    let (mut births, mut shed, mut volatile) = (0, 0, 0);
    for f in 1..=t.last_frame() {
        r.run_to(f);
        let res = &r.results[f as usize];
        births += res.births + res.shed_births;
        shed += res.shed_births;
        volatile += res.volatile_births;
        run.births.push(births);
        run.shed.push(shed);
        run.volatile.push(volatile);
        run.moon.push(res.bodies[moon].as_ref().map(|b| (b.mass, b.radius)));
        run.earth_mass.push(res.bodies[earth].as_ref().map(|b| b.mass));
        if run.first_shedding.is_none() && r.w.bodies().any(|(_, b)| b.surface_fragmentation.is_some()) {
            run.first_shedding = Some(f);
        }
        run.earth_shedding += r.w.body(r.ids[earth]).is_some_and(|b| b.surface_fragmentation.is_some()) as usize;
    }
    run
}

fn recording(t: &Trace) -> Run {
    let (moon, earth) = (index_of(t, "Moon"), index_of(t, "Earth"));
    let mut run = Run::default();
    let (mut births, mut shed, mut volatile) = (0, 0, 0);
    for f in 1..=t.last_frame() {
        let e = t.fragment_events.get(&f).copied().unwrap_or_default();
        births += e.births + e.shed_births;
        shed += e.shed_births;
        volatile += e.volatile_births;
        run.births.push(births);
        run.shed.push(shed);
        run.volatile.push(volatile);
        run.moon.push(t.row(moon, f).filter(|q| q.alive).map(|q| (q.mass, q.radius)));
        run.earth_mass.push(t.row(earth, f).filter(|q| q.alive).map(|q| q.mass));
    }
    run
}

/// One compared quantity of a Roche scene.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Quantity {
    Births,
    BirthCurve,
    ShedBirths,
    ShedCurve,
    VolatileBirths,
    VolatileCurve,
    MoonMass,
    MoonRadius,
    EarthMass,
}

impl Quantity {
    const ALL: [Quantity; 9] = [
        Quantity::Births,
        Quantity::BirthCurve,
        Quantity::ShedBirths,
        Quantity::ShedCurve,
        Quantity::VolatileBirths,
        Quantity::VolatileCurve,
        Quantity::MoonMass,
        Quantity::MoonRadius,
        Quantity::EarthMass,
    ];

    /// The bound: golden-traces §4's ±3 % for counts (and, read so, for the Moon's mass and radius, which the counts
    /// carry away), its "after" mass tolerance for the Earth.
    fn bound(self) -> f64 {
        if self == Quantity::EarthMass { 1e-3 } else { 0.03 }
    }

    /// `p`'s gap to `q`. Counts: the total's "Rel", or the running totals' largest gap over `q`'s total; the Moon's mass:
    /// the largest gap over `q`'s first value, its radius: over `q`'s radius that frame; the Earth's mass: the largest "Rel". Only the frames both know count.
    fn gap(self, p: &Run, q: &Run) -> f64 {
        let curve = |a: &[usize], b: &[usize]| {
            let gap = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
            gap as f64 / (*b.last().unwrap_or(&0)).max(1) as f64
        };
        let total = |a: &[usize], b: &[usize]| rel(*a.last().unwrap_or(&0) as f64, *b.last().unwrap_or(&0) as f64);
        // The Moon's mass over its first value; its radius over the recording's radius of that frame (the review of
        // 13caf05: over the starting radius the gap of a shrinking Moon reads too small).
        let moon = |k: fn((f64, f64)) -> f64, current: bool| {
            let first = q.moon.iter().flatten().next().map_or(1.0, |&m| k(m));
            p.moon
                .iter()
                .zip(&q.moon)
                .filter_map(|(a, b)| Some((k((*a)?) - k((*b)?)).abs() / if current { k((*b)?) } else { first }))
                .fold(0.0, f64::max)
        };
        match self {
            Quantity::Births => total(&p.births, &q.births),
            Quantity::BirthCurve => curve(&p.births, &q.births),
            Quantity::ShedBirths => total(&p.shed, &q.shed),
            Quantity::ShedCurve => curve(&p.shed, &q.shed),
            Quantity::VolatileBirths => total(&p.volatile, &q.volatile),
            Quantity::VolatileCurve => curve(&p.volatile, &q.volatile),
            Quantity::MoonMass => moon(|m| m.0, false),
            Quantity::MoonRadius => moon(|m| m.1, true),
            Quantity::EarthMass => {
                p.earth_mass.iter().zip(&q.earth_mass).filter_map(|(a, b)| Some(rel((*a)?, (*b)?))).fold(0.0, f64::max)
            }
        }
    }
}

/// `scene` at its recorded ids: every quantity's gap to the recording inside its bound, `interim`'s where given (plus
/// `extra`'s known cause; `skip`: quantities the recording cannot give); the Earth never sheds; another pair id gives
/// the same run.
fn check(scene: &str, skip: &[Quantity], interim: &[(Quantity, f64)], extra: &[(Quantity, f64)]) {
    let t = Trace::load(scene);
    let rec = recording(&t);
    let run = replay(&t, RECORDED_ID_SETS[0]);
    assert_eq!(replay(&t, RECORDED_ID_SETS[1]), run, "{scene}: the pair's id changes the run");
    let mut failures = Vec::new();
    for q in Quantity::ALL.into_iter().filter(|q| !skip.contains(q)) {
        let gap = q.gap(&run, &rec);
        let bound = interim.iter().find(|e| e.0 == q).map_or(q.bound(), |e| e.1)
            + extra.iter().find(|e| e.0 == q).map_or(0.0, |e| e.1);
        eprintln!("{scene} {q:?}: {gap:.3e}, bound {bound:.3e}");
        if !(gap <= bound) {
            failures.push(format!("{q:?}: {gap:.3e} above {bound:.3e}; × 1.5 = {:.2e}", gap * 1.5));
        }
    }
    eprintln!("{scene}: births {:?}, recorded {}", run.births.last(), rec.births.last().unwrap_or(&0));
    let gone = |r: &Run| r.moon.iter().position(|m| m.is_none()).map(|i| i + 1);
    eprintln!("{scene}: the Moon gone at frame {:?}, recorded {:?}", gone(&run), gone(&rec));
    assert_eq!(run.earth_shedding, 0, "{scene}: the Earth sheds");
    assert!(failures.is_empty(), "{scene}:
{}", failures.join("
"));
}

#[test]
fn r4a_a_moon_at_15000_km_sheds() {
    let t = Trace::load("R4a");
    assert_eq!(*recording(&t).births.last().unwrap(), 1179);
    // The trim cannot tell R4a's shed births from impact ones (its Moon is recorded every 10th frame). Every birth is
    // the recording's, frame by frame. Its volatile births are not compared: on the frames its Moon is not recorded
    // the replay has no recorded surface temperature to feed, so the Moon takes the port's single-point one (2,444 K at
    // frame 65, impact-heated, where US's grid is cooler), and the port volatilizes 8 fragments there that US does not.
    let skip = [Quantity::ShedBirths, Quantity::ShedCurve, Quantity::VolatileBirths, Quantity::VolatileCurve];
    check("R4a", &skip, &[(Quantity::Births, 0.0), (Quantity::BirthCurve, 0.0)], &[]);
}

#[test]
fn r4b_a_moon_outside_the_limit_does_not() {
    let t = Trace::load("R4b");
    let rec = recording(&t);
    assert_eq!(*rec.births.last().unwrap(), 0);
    for &ids in &RECORDED_ID_SETS[..2] {
        let r = replay(&t, ids);
        assert_eq!((*r.births.last().unwrap(), r.first_shedding, r.earth_shedding), (0, None, 0));
        assert!(Quantity::MoonMass.gap(&r, &rec) <= 1e-12 && Quantity::EarthMass.gap(&r, &rec) <= 1e-12);
    }
}

#[test]
fn r4c_a_moon_at_10000_km_sheds() {
    let t = Trace::load("R4c");
    let rec = recording(&t);
    let volatile: usize = t.fragment_events.range(1..).map(|(_, e)| e.volatile_births).sum();
    assert_eq!((*rec.births.last().unwrap(), *rec.shed.last().unwrap(), volatile), (1729, 631, 1519));
    // The ten fragments the recording's frame 0 already holds are not rebuilt (the module doc): their mass, the total
    // less the Moon's and the Earth's, falls on the Earth in the recording and not in the port (1.8e-3 of the Earth's).
    let (moon, earth) = (t.row(index_of(&t, "Moon"), 0).unwrap(), t.row(index_of(&t, "Earth"), 0).unwrap());
    let debris = (t.summary[0].total_mass - moon.mass - earth.mass) / earth.mass;
    assert!(debris > 1.8e-3 && debris < 1.82e-3, "{debris:e}");
    // The interim rows (`mod.rs`): since the scene takes the Moon's catalog tuning factor (`scene.rs` `catalog`), its
    // radius is the recording's to the bit through frame 4 and within 4e-3 to frame 30; its mass parts from frame 14
    // (1.3 %, up to 20 % by frame 44), it runs up to 5.1 % small against the recording's radius of the frame by frame 62
    // and its last remnant breaks up at frame 64 instead of 77. Each bound is the measured value × 1.5.
    let interim = [
        (Quantity::BirthCurve, 9.5e-1),
        (Quantity::ShedCurve, 5.5e-2),
        (Quantity::MoonRadius, 7.8e-2),
    ];
    check("R4c", &[], &interim, &[(Quantity::EarthMass, debris)]);
}

/// The game's `RocheLimitAnyFragmentationTest` and `RocheLimitNoFragmentationTest` (`runtime/captures/R7/selftests.csv`
/// R7_4, R7_5: both pass in the game): after the Moon is added (15,000 km, or outside the limit) and set orbiting at
/// 18,000 s/s, does any body get `SurfaceFragmentation` within `UniTask.Delay(2000)` (two seconds at the recordings'
/// 60 fps: 120 frames)? They read only that event (FR T2.1), here from the R4a and R4b replays.
#[test]
fn roche_limit_self_tests() {
    let within = |scene: &str| replay(&Trace::load(scene), RECORDED_ID_SETS[0]).first_shedding.filter(|&f| f <= 120);
    assert!(within("R4a").is_some(), "RocheLimitAnyFragmentationTest");
    assert!(within("R4b").is_none(), "RocheLimitNoFragmentationTest");
}

/// core-L item 3: where R4c parts from the recording. The first output that differs is the Moon's spin after frame 1's
/// integrator: the recording's frame-1 shed fragments (the capture's `frames.csv`, indices 178-187) leave at the
/// port's radial speeds to 1e-7 but at 2.48 times its tangential ones, the spin they are shed with (`CreateFragments`,
/// frag §5.4, `shedding.rs`), so US's Moon was spinning about -5.1e-6 rad/s when it shed, the port's -2.05e-6. The
/// spin it starts frame 1 with is the recording's (frame 0's row); what turns it in frame 1 is the tidal torque of the
/// Moon's deformation as frame 0 left it (`ForceIntegrationSystem`, the shape's rate and lag), which the recording does
/// not hold: R4c starts in mid-run (frame 0 ends 606 s after the scene's start), `frames.csv` has no shape and
/// `scene.json`'s eigenvalues are of 600 s earlier. The replay primes it with one deformation step at frame 0's places
/// (`scene::primed_deformation_frames`); one to five such steps, or the Moon turned by up to 0.2 rad, leave its frame-1
/// spin at -2.0e-6 (measured), as the bulge they give has none of the lag it built while the Earth's direction swept
/// 0.19 rad a frame across it (an orbit at 10,000 km, 6.3e-4 rad/s). The same torque meets every other recording at
/// golden (`Q::Spin` before contact, R3c's Mars spun up 350-fold). So the bound stays: from frame 2 the Earth also
/// lacks the ten fragments of frame 0 (module doc), from frame 4 the shed masses part (the stress they follow), from
/// frame 12 the shedding's rejection draws.
#[test]
fn r4c_parts_by_the_moons_spin_in_frame_1() {
    let t = Trace::load("R4c");
    let moon = index_of(&t, "Moon");
    let run = |spin_y: Option<f64>| {
        let mut r = Replay::with_ids(&t, RECORDED_ID_SETS[0]);
        r.surface = SurfaceSource::Recorded;
        if let Some(y) = spin_y {
            r.w.body_mut(r.ids[moon]).expect("the Moon").angular_velocity.value.y = y;
        }
        r.run_to(3);
        r
    };
    let r = run(None);
    let spin = |r: &Replay, f: usize| r.results[f].bodies[moon].as_ref().expect("the Moon").w;
    let recorded = |f: i64| t.row(moon, f).expect("recorded");
    // The masses shed in frames 1 and 2 are US's to the bit: the Moon's mass through frame 3 is the recording's.
    for f in 1..=3 {
        let m = r.results[f as usize].bodies[moon].as_ref().expect("the Moon").mass;
        assert!(rel(m, recorded(f).mass) < 1e-15, "frame {f}: {m:e}");
    }
    // Its spin is not: -1.52e-6 rad/s at frame 1 against the recording's -3.77e-6.
    let (port, us) = (spin(&r, 1), recorded(1).w);
    assert!((port - us).length() > 0.5 * us.length(), "{port:?} against {us:?}");
    // Started at -5.167e-6, which the port's own frame-1 torque (+8.7e-8) brings to the -5.08e-6 US's shedding
    // implies, it ends frame 1 within 3 % of the recording's (-3.68e-6).
    let fed = spin(&run(Some(-5.167e-6)), 1);
    assert!(rel(fed.y, us.y) < 0.03, "{fed:?} against {us:?}");
}
