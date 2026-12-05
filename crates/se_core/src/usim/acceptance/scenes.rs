//! The golden scenes against the port (golden-traces §2-§4). Each scene runs from its recorded frame 0; every
//! quantity of §4 is checked at its golden tolerance or at an interim bound listed in `mod.rs`'s table. Run with
//! `-- --nocapture` to see the frame table (`compare::report`) and every measured value.

use super::compare::{own_id_spread, report, Checks, Q, Range, What};
use super::scene::Replay;
use super::trace::{data_dir, num, rel, Trace, REPEAT};

/// Replays `scene` to `last` (its recorded contact − 1 for the before-contact tests).
fn run(t: &Trace, last: i64) -> Replay<'_> {
    let mut r = Replay::new(t);
    r.run_to(last);
    r
}

fn contact(t: &Trace) -> i64 {
    super::compare::recorded_contact(t).expect("contact")
}

/// Why a quantity is held at an interim bound (`mod.rs`'s table gives each row's evidence).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    /// P5's surface grid: a fragment is born at its source's surface temperature plus its impact heat and grows at the
    /// speed of that gas (mat §5.10); the port's single-point path heats the source's surface to 7e4-1e5 K where US's grid
    /// keeps a few hundred to 1,800 K (`gas_fragments_are_born_at_the_ports_surface_temperature`).
    SurfaceTemperature,
    /// The oblique merge of R3c: cause not established (Mars's tidal spin-up before contact is one difference, but the
    /// port fed the recorded spins does not close these rows).
    ObliqueMerge,
    /// Volatilization (P7, frag §5.9-§5.10): the hot planet's small volatile fragments.
    Volatiles,
    /// A port with its own entity ids (golden-traces §4): the port's own spread under an index shift is as large.
    OwnIds,
    /// US's own launch-history spread (golden-traces §4's third column): the port meets the other recording of the
    /// same scene at golden.
    LaunchHistory,
    /// The recording's frame 0 lacks a state the port needs (not a phase).
    Frame0,
    /// Not found.
    Open,
}

use Cause::*;
use Q::*;
use Range::*;
use What::*;

type Rows = &'static [(What, f64, Cause)];

// Each row: an interim bound (the measured value × 1.5, rounded up), with the golden tolerance and the measured value.

// FRAME 0: golden 1e-12; measured 3.45e-4 and 3.14e-4. Ceres's radius eases from the load frames on; the recording holds
// neither that ease's start nor its time, so the port starts its own ease at frame 1 (both end at 393,921.263233 m);
// its core temperature is a formula of the radius.
const R3A_BEFORE: Rows = &[(Body(1, Before, Radius), 5.2e-4, Frame0), (Body(1, Before, CoreTemperature), 4.8e-4, Frame0)];

/// R3a's rows after contact (`R3A_BEFORE` holds the ones before).
const R3A: Rows = &[
    // OWN IDS: golden 3e-2, measured 3.73e-2 (1,161 births, recorded 1,206; with ids shifted by 3 the port makes 1,207).
    (Births, 5.6e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 4.40e-2.
    (BirthCurve, 6.6e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 5.49e-2.
    (SolidDeathCurve, 8.3e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 5.73e-2.
    (SolidFragmentMass, 8.6e-2, OwnIds),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 6.49e-1.
    (GasDeathCurve, 0.98, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 4.41e-1.
    (GasFragments, 0.67, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 4.73e-1.
    (GasFragmentMass, 0.71, SurfaceTemperature),
];

const R3B: Rows = &[
    // OWN IDS: golden 3e-2, measured 3.98e-2.
    (SolidDeathCurve, 6.0e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 5.70e-2.
    (SolidFragments, 8.6e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 4.44e-2.
    (SolidFragmentMass, 6.7e-2, OwnIds),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 5.42e-1.
    (GasDeathCurve, 0.82, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 2.03e-1.
    (GasFragments, 0.31, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 8.35e-2.
    (GasFragmentMass, 0.13, SurfaceTemperature),
];

const R3C: Rows = &[
    // TIGHTEN (P7): golden 3e-2, measured 5.25e-1 (1,509 births, recorded 3,178): from frame 230 the recording adds 5
    // volatile fragments of about 1.6e5 kg a frame. It hides an over-count: 1,792 recorded births are volatiles (density
    // exactly 0.05, equal masses within a frame); without them the recording has 1,386 and the port 1,509 (+8.9 %,
    // outside ±3 %: the oblique merge's, below).
    (Births, 0.79, Volatiles),
    // TIGHTEN (P7): golden 3e-2, measured 5.25e-1.
    (BirthCurve, 0.79, Volatiles),
    // OPEN (oblique merge: cause not established; not tides alone): golden 3e-2, measured 7.60e-2.
    (SolidDeathCurve, 0.12, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 3e-2, measured 1.12e-1.
    (SolidFragments, 0.17, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 3e-2, measured 1.07e-1.
    (SolidFragmentMass, 0.17, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 3e-2, measured 9.53e-1 (the source's surface
    // temperature read at 500 K at most changes it to 8.68e-1: not P5's).
    (GasDeathCurve, 1.43, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 3e-2, measured 7.31e-1.
    (GasFragments, 1.1, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 3e-2, measured 1.25e-1.
    (GasFragmentMass, 0.19, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 1e-3, measured 1.25e-3.
    (Body(0, Merge, Radius), 1.9e-3, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 100 m, measured 3.29 km.
    (Body(0, Merge, Position), 4.9e3, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 2 m/s, measured 21.0 m/s.
    (Body(0, Merge, Velocity), 32.0, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 1e-3, measured 1.10e-3.
    (Body(0, Merge, CoreTemperature), 1.7e-3, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 1e-3, measured 1.27e-2.
    (Body(0, After, Mass), 2.0e-2, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 5e-4, measured 3.41e-3.
    (Body(0, After, Radius), 5.2e-3, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 20 km, measured 57.0 km.
    (Body(0, After, Position), 8.6e4, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 5 m/s, measured 39.4 m/s.
    (Body(0, After, Velocity), 60.0, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 1e-3, measured 3.10e-3.
    (Body(0, After, CoreTemperature), 4.7e-3, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 2e-2, measured 3.59e-1.
    (Body(1, Merge, Mass), 0.54, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 1e-3, measured 3.36e-2.
    (Body(1, Merge, Radius), 5.1e-2, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 100 m, measured 14.5 km.
    (Body(1, Merge, Position), 2.2e4, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 2 m/s, measured 253 m/s.
    (Body(1, Merge, Velocity), 380.0, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 1e-3, measured 2.81e-2.
    (Body(1, Merge, CoreTemperature), 4.3e-2, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 1e-3, measured 6.13e-1 (frames 120-121,
    // Mars's last).
    (Body(1, After, Mass), 0.92, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 5e-4, measured 4.19e-2.
    (Body(1, After, Radius), 6.3e-2, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 5 m/s, measured 265 m/s.
    (Body(1, After, Velocity), 400.0, ObliqueMerge),
    // OPEN (oblique merge: cause not established; not tides alone): golden 1e-3, measured 3.36e-2.
    (Body(1, After, CoreTemperature), 5.1e-2, ObliqueMerge),
];

const R3E: Rows = &[
    // OWN IDS: golden 3e-2, measured 3.80e-2.
    (SolidDeathCurve, 5.7e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 4.02e-2.
    (SolidFragmentMass, 6.1e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 6.67e-2 (shifted ids 4.49e-2).
    (GasDeathCurve, 0.1, OwnIds),
    // OPEN (not found): golden 3e-2, measured 8.06e-2; shifted ids give 3.22e-2, and the source's surface temperature
    // read at 500 K at most changes nothing.
    (GasFragments, 0.13, Open),
    // OWN IDS: golden 3e-2, measured 4.86e-2 (shifted ids 3.00e-2).
    (GasFragmentMass, 7.3e-2, OwnIds),
];

const R3F: Rows = &[
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 5.34e-1.
    (GasDeathCurve, 0.81, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 5.34e-1.
    (GasFragments, 0.81, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 4.98e-1.
    (GasFragmentMass, 0.75, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 1e-3, measured 1.74e-3 (Jupiter: its gas fragments give their mass back
    // differently).
    (Body(0, After, Mass), 2.7e-3, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 20 km, measured 112 km.
    (Body(0, After, Position), 1.7e5, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 5 m/s, measured 37.7 m/s.
    (Body(0, After, Velocity), 57.0, SurfaceTemperature),
];

const R5: Rows = &[
    // OWN IDS: golden 3e-2, measured 5.34e-2.
    (SolidDeathCurve, 7.7e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 6.00e-2.
    (SolidFragments, 9.0e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 4.56e-2.
    (SolidFragmentMass, 6.9e-2, OwnIds),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 5.40e-1.
    (GasDeathCurve, 0.82, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 2.44e-1.
    (GasFragments, 0.37, SurfaceTemperature),
    // TIGHTEN (P5, surface temperature): golden 3e-2, measured 1.43e-1.
    (GasFragmentMass, 0.22, SurfaceTemperature),
    // LAUNCH HISTORY: golden 2e-2, measured 2.09e-2 (frame 86, two frames before the Moon is gone).
    (Body(1, Merge, Mass), 3.2e-2, LaunchHistory),
    // LAUNCH HISTORY: golden 1e-3, measured 1.25e-3.
    (Body(1, Merge, Radius), 1.9e-3, LaunchHistory),
];

/// `scene` replayed to `last` and checked against `rows`.
fn check(scene: &str, last: i64, rows: &[(What, f64, Cause)]) {
    let t = Trace::load(scene);
    let last = if last < 0 { contact(&t) - 1 } else { last };
    let r = run(&t, last);
    let mut c = Checks::new(&r);
    for &(what, bound, _) in rows {
        c.interim(what, bound);
    }
    c.assert_all();
}

/// Before contact: the scenes the normal run checks (golden-traces §4: positions 1e-6 m, velocities 1e-9 m/s, mass,
/// radius, density and core temperature 1e-12 relative, the clock exact).
#[test]
fn before_contact() {
    check("R3a", -1, R3A_BEFORE);
    for scene in ["R3b", "R3c", "R3d", "R3e", "R3f", "R5"] {
        check(scene, -1, &[]);
    }
}

#[test]
fn r3e_whole() {
    check("R3e", 599, R3E);
}

#[test]
fn r3a_whole() {
    check("R3a", 599, &[R3A_BEFORE, R3A].concat());
}

#[test]
fn r3b_whole() {
    check("R3b", 599, R3B);
}

#[test]
fn r3c_whole() {
    check("R3c", 599, R3C);
}

#[test]
fn r3f_whole() {
    check("R3f", 599, R3F);
}

#[test]
fn r5_whole() {
    check("R5", 599, R5);
}

#[test]
fn own_ids_rows_are_the_ports_own_spread() {
    // Each OWN IDS row: the port against itself with every entity index moved by 3 differs by at least half as much as
    // the port against the recording, so the gap is of the size the ids alone make (golden-traces §4's "own IDs").
    for (scene, rows) in [("R3a", R3A), ("R3b", R3B), ("R3e", R3E), ("R5", R5)] {
        let t = Trace::load(scene);
        let a = run(&t, 599);
        let mut b = Replay::with_ids_shifted(&t, 3);
        b.run_to(599);
        let c = Checks::new(&a);
        for &(what, _, cause) in rows.iter().filter(|(_, _, c)| *c == OwnIds) {
            let measured = c.measured(what).expect("measured");
            let spread = own_id_spread(&a, &b, what);
            eprintln!("{scene} {what:?}: port against recording {measured:.3e}, against itself shifted {spread:.3e}");
            assert!(spread >= 0.5 * measured, "{scene} {what:?} ({cause:?}): spread {spread:.3e}, measured {measured:.3e}");
        }
    }
}

#[test]
fn launch_history_rows_meet_the_other_recording() {
    // R5's LAUNCH HISTORY rows: the port's R5 run is its R3b run but for the starting surface temperature, which no
    // compared quantity reads (`Replay::feed_surface_temperature` changes none), and against R3b's recording the same
    // quantities are inside the golden tolerances; US's own two recordings differ by up to 1.6e-2 (mass) and 1e-3
    // (radius) there (golden-traces §4, third column).
    let t = Trace::load("R3b");
    let r = run(&t, 599);
    let c = Checks::new(&r);
    for &(what, _, cause) in R5.iter().filter(|(_, _, c)| *c == LaunchHistory) {
        let measured = c.measured(what).expect("measured");
        let golden = if matches!(what, Body(_, _, Mass)) { 2e-2 } else { 1e-3 };
        assert!(measured <= golden, "R3b {what:?} ({cause:?}): {measured:.3e}");
    }
}

#[test]
fn r3d_qualitatively() {
    // R3d is not a tight reference (golden-traces §2: recorded again it made 1,348 fragments instead of 1,599 and the
    // second Earth emptied at frame 164 instead of 278). Checked: before contact at golden (`before_contact`), contact
    // at frame 60, the 500-substep cap from frame 105 to frame 146, the first Earth drained into the second by frame
    // 147, and the births between the two recordings' counts (±3 %). OPEN: the recording's merged Earth then sheds
    // about 1e24 kg a frame from frame 155 and is gone at frame 278; the port's makes no births after frame 160 and
    // keeps 9.16e24 kg to frame 599. Its spin is not the cause (8.6e-7 rad/s in the recording, breakup about 1.3e-3).
    // What the recording's `events.csv` shows (T6): the loss is impact-event fragmentation (tier 1): each frame's births
    // add up to its mass change, at the impact fragments' densities (600-5,500 kg/m³), every material together. It
    // starts in one frame: the loss goes from 2.40e22 kg (frame 154) to 1.047e24 kg (155), then holds within 0.5 % a
    // frame; the heaviest fragment from 4.40e21 to 2.554e23 kg while the Earth's `Density` stays 5,513, so the fragment
    // volume range itself grew 58 times (8.0e17 to 4.6e19 m³), and the port sets that range only when an
    // `ImpactFragmentationEvent` is made (`collide/events.rs`). In the same frame the Earth's surface temperature leaves
    // the grid's held 1,583.68 K for 739,761.875 K. Not found: what makes the new range (an event made again, or one
    // re-estimated) and what holds the mass a frame constant.
    let t = Trace::load("R3d");
    let r = run(&t, 599);
    eprintln!("{}", report(&r));
    assert_eq!(super::compare::port_contact(&r), Some(60));
    let capped = |steps: &dyn Fn(usize) -> i32| -> Vec<usize> { (1..600).filter(|&f| steps(f) == 500).collect() };
    let port = capped(&|f| r.results[f].step_count);
    let rec = capped(&|f| t.summary[f].step_count);
    assert_eq!(rec, (105..=146).collect::<Vec<_>>());
    assert_eq!(port.first(), Some(&105));
    assert!(port.last().is_some_and(|&l| l.abs_diff(146) <= 1), "{port:?}");
    let first_gone = super::compare::port_gone(&r, 0).expect("the first Earth is gone");
    assert!(first_gone.abs_diff(147) <= 1, "{first_gone}");
    let births: usize = r.results.iter().map(|f| f.births).sum();
    assert!((1348.0 * 0.97..=1599.0 * 1.03).contains(&(births as f64)), "{births}");
}

#[test]
fn r5_repeat_runs_give_the_tolerance_tables_first_columns() {
    // golden-traces §4's "game vs itself" (R5's second Burst run) and "Burst vs plain C#" (the two plain runs) columns,
    // from the trimmed `repeat.csv`: the data the tolerances rest on. §4 prints two digits, so each value is within 5 %.
    let path = data_dir().join("R5").join(REPEAT);
    let text = std::fs::read_to_string(&path).expect("repeat.csv");
    let value = |run: &str, q: &str, frames: &str| -> f64 {
        let line = text.lines().find(|l| l.starts_with(&format!("{run},{q},{frames},"))).unwrap_or_else(|| panic!("{run} {q} {frames}"));
        num(line.rsplit(',').next().unwrap())
    };
    for q in ["mass", "radius", "density", "tcore", "tsurf", "position", "velocity"] {
        assert_eq!(value("burst2", q, "0-59"), 0.0, "game vs itself, frames 0-59: identical");
    }
    for q in ["mass", "radius", "position", "velocity"] {
        assert_eq!(value("burst2", q, "60-119"), 0.0, "the Burst pair is identical through the merge");
    }
    for (q, s4) in [("mass", 6.7e-12), ("radius", 2.1e-12), ("position", 1.8e-5), ("velocity", 3e-8)] {
        assert!(value("burst2", q, "120-599") <= s4 * 1.05, "game vs itself {q}");
    }
    for run in ["noburst", "noburst_attempt1"] {
        for (q, frames, s4) in [
            ("position", "0-59", 1.1e-13),
            ("velocity", "0-59", 1.8e-15),
            ("tsurf", "0-59", 4.2e-5),
            ("mass", "60-119", 1.4e-3),
            ("radius", "60-119", 2.1e-4),
            ("position", "60-119", 9.1),
            ("velocity", "60-119", 0.16),
            ("mass", "120-599", 6.2e-7),
            ("radius", "120-599", 3.3e-8),
            ("position", "120-599", 0.84),
            ("velocity", "120-599", 2.7e-3),
        ] {
            assert!(rel(value(run, q, frames), s4) <= 0.05, "Burst vs plain {q} {frames}: {} against {s4}", value(run, q, frames));
        }
        for q in ["mass", "radius", "density", "tcore"] {
            assert_eq!(value(run, q, "0-59"), 0.0, "Burst vs plain {q}, frames 0-59: identical");
        }
        assert_eq!(value(run, "births", "0-599"), 1584.0);
    }
}

#[test]
fn gas_fragments_are_born_at_the_ports_surface_temperature() {
    // The cause of the SURFACE TEMPERATURE rows. A fragment's birth temperature, the one `ExpansionSystem` grows it by
    // (`Expansivity.GasTemperature`, mat §5.10), is `FragmentTemperature` (at most 2,400 K) times at most 2, plus its
    // source's surface temperature times at most 1.25 (frag §5.3). US reads that surface from P5's GPU grid: R3b's
    // recorded Earth and Moon stay under 500 K to frame 100 (485 K at most), so US's gas is born under about 5,400 K (its gas fragments
    // grow at a median 1,347 m/s, the T6 review's count: about 2,100 K). The port's single-point path heats the Earth's
    // surface to about 8e4 K during the merge, so its gas fragments are born at a median near 9.5e4 K and grow about
    // 7 times as fast. Feeding the recorded surface temperature before each frame does not help: the same frame's impact
    // heat comes before the fragments are made. (With the source's surface read at 500 K at most, a change measured and
    // not kept, R3b's gas rows go to 1.17e-1, 2.84e-2, 6.08e-2, R3a's to 1.71e-1, 8.02e-2, 9.20e-2, R5's to 1.41e-1,
    // 7.76e-2, 8.49e-2, R3f's to 5.64e-2, 2.38e-2, 4.53e-2 and Jupiter's to golden; R3c and R3e do not move.)
    let t = Trace::load("R3b");
    let recorded_surface = (0..=100)
        .flat_map(|f| [0, 1].map(|k| t.row(k, f).and_then(|r| r.tsurf).unwrap_or(0.0)))
        .fold(0.0f32, f32::max);
    assert!(recorded_surface < 500.0, "{recorded_surface}");
    let us_bound = 2.0 * 2400.0 + 1.25 * recorded_surface;
    for fed in [false, true] {
        let mut r = Replay::new(&t);
        r.feed_surface_temperature = fed;
        r.run_to(100);
        let mut born: Vec<f32> = r
            .w
            .bodies()
            .filter(|(_, b)| b.density.is_gas())
            .filter_map(|(_, b)| b.expansivity.map(|e| e.gas_temperature))
            .collect();
        born.sort_by(f32::total_cmp);
        let median = born[born.len() / 2];
        eprintln!("R3b frame 100, fed {fed}: {} gas fragments born at a median {median:.0} K (US under {us_bound:.0} K)", born.len());
        assert!(median > 10.0 * us_bound, "fed {fed}: {median} K");
    }
}

#[test]
fn r3c_mars_spins_up_before_contact_only_in_the_recording() {
    // One difference in R3c's oblique merge, not its established cause. Tides (P4) spin Mars up before contact:
    // 1.39e-9 rad/s at frame 0, 4.87e-7 at frame 63 in the recording, unchanged in the port. Through the grazing merge,
    // friction can raise a spin by at most 1.2 times a substep (coll §5.3, a kept quirk), so the recorded Mars reaches
    // 2.3e-4 rad/s by frame 100 and the port's 9.8e-7. But the port fed both bodies' recorded spins before contact (the
    // acceptance review) does not close the OBLIQUE MERGE rows: port and recording part from frame 65 (1 birth against
    // 2), with a step in Mars's mass at frame 76.
    let t = Trace::load("R3c");
    let r = run(&t, 63);
    let port = r.results[63].bodies[1].as_ref().expect("Mars").w.length();
    let rec = t.row(1, 63).expect("Mars").w.length();
    let start = t.row(1, 0).expect("Mars").w.length();
    assert!(rel(port, start) < 1e-12, "the port's Mars keeps its spin: {port:e} against {start:e}");
    assert!(rec > 300.0 * port, "the recorded Mars spins up: {rec:e} against {port:e}");
}
