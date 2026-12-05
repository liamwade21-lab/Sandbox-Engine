//! The Roche scenes against the port (golden-traces §2; port guide §4 step 11): R4a, the game's
//! `RocheLimitAnyFragmentationTest` (a Moon added at 15,000 km from the Earth sheds its surface: 1,179 fragments in
//! 126 frames), R4b, its `RocheLimitNoFragmentationTest` (outside the limit: none), and R4c (a Moon at 10,000 km: 3,248
//! fragments in 600 frames). All at 18,000 s/s with the recorded surface temperature (`SurfaceSource::Recorded`).
//!
//! What is compared, with each tolerance's reading (golden-traces §4 has none of these but the counts' ±3 %):
//! - births per frame and in total, shed and impact fragments together and shed ones alone (R4c's: 631 shed, frag
//!   §5.4, and 1,098 born when the Moon's last remnant falls on the Earth; R4a's and R4b's Moon is recorded only every
//!   10th frame, so the trim cannot tell shed births there): the totals at ±3 % and the running totals' largest gap at
//!   ±3 % of the recorded total. R4c's other 1,519 births are volatilization's (frag §5.9, P7: equal masses and
//!   densities within a frame), left out;
//! - the Moon's mass and radius, every frame it is recorded: the largest gap over its starting value, at ±3 % (the
//!   mass it loses is the births' mass);
//! - the Earth untouched: it never sheds (no `SurfaceFragmentation`), and its mass, which the fragments that fall back
//!   raise, within golden-traces §4's "after" 1e-3.
//!
//! Each is a statistical row, as the golden scenes' are (`scenes::own_ids`): the shed fragments' masses and places
//! are drawn from a stream seeded with the Moon's entity id (frag §5.0), so the quantity is taken over the nine id sets
//! (`scene::ID_SETS`), and its median gap to the recording must be inside the bound or not above the port's own spread
//! (its gap between the first id set and each other one).
//!
//! The trimmed copies of R4a and R4b start at the recording's frame 4, the Moon's first (`ROCHE_SCENES`); R4c starts
//! in mid-run with ten fragments already shed, which are not rebuilt (its Moon's recorded buckets have lost their
//! material already, so the Moon's mass is right from frame 1; their absence is small debris that the comparisons of
//! births from frame 1 and of the Moon do not read).

use super::scene::{IdSet, Replay, SurfaceSource, ID_SETS};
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
    let (mut births, mut shed) = (0, 0);
    for f in 1..=t.last_frame() {
        r.run_to(f);
        let res = &r.results[f as usize];
        births += res.births + res.shed_births;
        shed += res.shed_births;
        run.births.push(births);
        run.shed.push(shed);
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
    let (mut births, mut shed) = (0, 0);
    for f in 1..=t.last_frame() {
        let e = t.fragment_events.get(&f).copied().unwrap_or_default();
        births += e.births + e.shed_births;
        shed += e.shed_births;
        run.births.push(births);
        run.shed.push(shed);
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
    MoonMass,
    MoonRadius,
    EarthMass,
}

impl Quantity {
    const ALL: [Quantity; 7] = [
        Quantity::Births,
        Quantity::BirthCurve,
        Quantity::ShedBirths,
        Quantity::ShedCurve,
        Quantity::MoonMass,
        Quantity::MoonRadius,
        Quantity::EarthMass,
    ];

    /// The bound: golden-traces §4's ±3 % for counts (and, read so, for the Moon's mass and radius, which the counts
    /// carry away), its "after" mass tolerance for the Earth.
    fn bound(self) -> f64 {
        if self == Quantity::EarthMass { 1e-3 } else { 0.03 }
    }

    /// `p`'s gap to `q`. Counts: the total's "Rel", or the running totals' largest gap over `q`'s total; the Moon: the
    /// largest gap over `q`'s first value; the Earth's mass: the largest "Rel". Only the frames both know count.
    fn gap(self, p: &Run, q: &Run) -> f64 {
        let curve = |a: &[usize], b: &[usize]| {
            let gap = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
            gap as f64 / (*b.last().unwrap_or(&0)).max(1) as f64
        };
        let total = |a: &[usize], b: &[usize]| rel(*a.last().unwrap_or(&0) as f64, *b.last().unwrap_or(&0) as f64);
        let moon = |k: fn((f64, f64)) -> f64| {
            let first = q.moon.iter().flatten().next().map_or(1.0, |&m| k(m));
            p.moon.iter().zip(&q.moon).filter_map(|(a, b)| Some((k((*a)?) - k((*b)?)).abs() / first)).fold(0.0, f64::max)
        };
        match self {
            Quantity::Births => total(&p.births, &q.births),
            Quantity::BirthCurve => curve(&p.births, &q.births),
            Quantity::ShedBirths => total(&p.shed, &q.shed),
            Quantity::ShedCurve => curve(&p.shed, &q.shed),
            Quantity::MoonMass => moon(|m| m.0),
            Quantity::MoonRadius => moon(|m| m.1),
            Quantity::EarthMass => {
                p.earth_mass.iter().zip(&q.earth_mass).filter_map(|(a, b)| Some(rel((*a)?, (*b)?))).fold(0.0, f64::max)
            }
        }
    }
}

/// The median of `values` (the lower one of an even count).
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[(values.len() - 1) / 2]
}

/// `scene` over the nine id sets: every quantity's median gap to the recording inside its bound (plus `extra`'s known
/// cause) or not above the port's own spread (`skip`: quantities the recording cannot give); the Earth never sheds.
fn check(scene: &str, skip: &[Quantity], extra: &[(Quantity, f64)]) {
    let t = Trace::load(scene);
    let rec = recording(&t);
    let runs: Vec<Run> = ID_SETS.iter().map(|&ids| replay(&t, ids)).collect();
    let mut failures = Vec::new();
    for q in Quantity::ALL.into_iter().filter(|q| !skip.contains(q)) {
        let gaps: Vec<f64> = runs.iter().map(|r| q.gap(r, &rec)).collect();
        let own = runs[1..].iter().map(|r| q.gap(r, &runs[0])).fold(0.0, f64::max);
        let m = median(gaps.clone());
        let bound = q.bound() + extra.iter().find(|e| e.0 == q).map_or(0.0, |e| e.1);
        eprintln!("{scene} {q:?}: median {m:.3e} (sets {gaps:?}), the port's own spread {own:.3e}, bound {bound:.3e}");
        if !(m <= bound.max(own)) {
            failures.push(format!("{q:?}: median {m:.3e} above {bound:.3e} and the port's own spread {own:.3e}"));
        }
    }
    eprintln!("{scene}: births per id set {:?}, recorded {}", runs.iter().map(|r| r.births.last().copied()).collect::<Vec<_>>(), rec.births.last().unwrap_or(&0));
    assert!(runs.iter().all(|r| r.earth_shedding == 0), "{scene}: the Earth sheds");
    assert!(failures.is_empty(), "{scene}:\n{}", failures.join("\n"));
}

#[test]
fn r4a_a_moon_at_15000_km_sheds() {
    let t = Trace::load("R4a");
    assert_eq!(*recording(&t).births.last().unwrap(), 1179);
    // The trim cannot tell R4a's shed births from impact ones (its Moon is recorded every 10th frame).
    check("R4a", &[Quantity::ShedBirths, Quantity::ShedCurve], &[]);
}

#[test]
fn r4b_a_moon_outside_the_limit_does_not() {
    let t = Trace::load("R4b");
    let rec = recording(&t);
    assert_eq!(*rec.births.last().unwrap(), 0);
    for &ids in &ID_SETS[..3] {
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
    check("R4c", &[], &[(Quantity::EarthMass, debris)]);
}

/// The game's `RocheLimitAnyFragmentationTest` and `RocheLimitNoFragmentationTest` (`runtime/captures/R7/selftests.csv`
/// R7_4, R7_5: both pass in the game): after the Moon is added (15,000 km, or outside the limit) and set orbiting at
/// 18,000 s/s, does any body get `SurfaceFragmentation` within `UniTask.Delay(2000)` (two seconds at the recordings'
/// 60 fps: 120 frames)? They read only that event (FR T2.1), here from the R4a and R4b replays.
#[test]
fn roche_limit_self_tests() {
    let within = |scene: &str| replay(&Trace::load(scene), ID_SETS[0]).first_shedding.filter(|&f| f <= 120);
    assert!(within("R4a").is_some(), "RocheLimitAnyFragmentationTest");
    assert!(within("R4b").is_none(), "RocheLimitNoFragmentationTest");
}
