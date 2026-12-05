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
    /// `ExpansionSystem` (mat §5.10, P4) is not built: gas fragments do not grow, so they overlap the planet less and
    /// die and give their mass back differently.
    Expansion,
    /// Tides and deformation (P4): the bodies' spin before contact.
    Tides,
    /// Volatilization (P7, frag §5.9-§5.10): the hot planet's small volatile fragments.
    Volatiles,
    /// A port with its own entity ids (golden-traces §4): the port's own spread under an index shift is as large.
    OwnIds,
    /// US's own launch-history spread (golden-traces §4's third column): the port meets the other recording of the
    /// same scene at golden.
    LaunchHistory,
    /// The recording's frame 0 lacks a state the port needs (not a phase).
    Frame0,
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
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 6.59e-1.
    (GasDeathCurve, 0.99, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 5.56e-1.
    (GasFragments, 0.84, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 5.45e-1.
    (GasFragmentMass, 0.82, Expansion),
];

const R3B: Rows = &[
    // OWN IDS: golden 3e-2, measured 4.09e-2.
    (SolidDeathCurve, 6.2e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 5.70e-2.
    (SolidFragments, 8.6e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 4.50e-2.
    (SolidFragmentMass, 6.8e-2, OwnIds),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 1.10.
    (GasDeathCurve, 1.65, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 4.77e-1.
    (GasFragments, 0.72, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 4.11e-1.
    (GasFragmentMass, 0.62, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 1e-3, measured 2.76e-3.
    (Body(0, After, Mass), 4.2e-3, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 5e-4, measured 7.99e-4.
    (Body(0, After, Radius), 1.2e-3, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 20 km, measured 48.2 km.
    (Body(0, After, Position), 7.3e4, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 5 m/s, measured 16.5 m/s.
    (Body(0, After, Velocity), 25.0, Expansion),
];

const R3C: Rows = &[
    // TIGHTEN (P7): golden 3e-2, measured 5.25e-1 (1,509 births, recorded 3,178): from frame 230 the recording adds 5
    // volatile fragments of about 1.6e5 kg a frame.
    (Births, 0.79, Volatiles),
    // TIGHTEN (P7): golden 3e-2, measured 5.25e-1.
    (BirthCurve, 0.79, Volatiles),
    // TIGHTEN (P4): golden 3e-2, measured 7.42e-2.
    (SolidDeathCurve, 0.12, Tides),
    // TIGHTEN (P4): golden 3e-2, measured 1.15e-1.
    (SolidFragments, 0.18, Tides),
    // TIGHTEN (P4): golden 3e-2, measured 1.09e-1.
    (SolidFragmentMass, 0.17, Tides),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 6.04e-1.
    (GasDeathCurve, 0.91, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 8.74e-1.
    (GasFragments, 1.32, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 3.79e-1.
    (GasFragmentMass, 0.57, Expansion),
    // TIGHTEN (P4): golden 1e-3, measured 1.25e-3.
    (Body(0, Merge, Radius), 1.9e-3, Tides),
    // TIGHTEN (P4): golden 100 m, measured 3.29 km.
    (Body(0, Merge, Position), 4.9e3, Tides),
    // TIGHTEN (P4): golden 2 m/s, measured 21.0 m/s.
    (Body(0, Merge, Velocity), 32.0, Tides),
    // TIGHTEN (P4): golden 1e-3, measured 1.10e-3.
    (Body(0, Merge, CoreTemperature), 1.7e-3, Tides),
    // TIGHTEN (P4): golden 1e-3, measured 1.13e-2.
    (Body(0, After, Mass), 1.7e-2, Tides),
    // TIGHTEN (P4): golden 5e-4, measured 3.27e-3.
    (Body(0, After, Radius), 4.9e-3, Tides),
    // TIGHTEN (P4): golden 20 km, measured 130 km.
    (Body(0, After, Position), 2.0e5, Tides),
    // TIGHTEN (P4): golden 5 m/s, measured 63.2 m/s.
    (Body(0, After, Velocity), 95.0, Tides),
    // TIGHTEN (P4): golden 1e-3, measured 2.98e-3.
    (Body(0, After, CoreTemperature), 4.5e-3, Tides),
    // TIGHTEN (P4): golden 2e-2, measured 3.59e-1.
    (Body(1, Merge, Mass), 0.54, Tides),
    // TIGHTEN (P4): golden 1e-3, measured 3.36e-2.
    (Body(1, Merge, Radius), 5.1e-2, Tides),
    // TIGHTEN (P4): golden 100 m, measured 14.5 km.
    (Body(1, Merge, Position), 2.2e4, Tides),
    // TIGHTEN (P4): golden 2 m/s, measured 253 m/s.
    (Body(1, Merge, Velocity), 380.0, Tides),
    // TIGHTEN (P4): golden 1e-3, measured 2.81e-2.
    (Body(1, Merge, CoreTemperature), 4.3e-2, Tides),
    // TIGHTEN (P4): golden 1e-3, measured 6.13e-1 (frames 120-121, Mars's last).
    (Body(1, After, Mass), 0.92, Tides),
    // TIGHTEN (P4): golden 5e-4, measured 4.19e-2.
    (Body(1, After, Radius), 6.3e-2, Tides),
    // TIGHTEN (P4): golden 5 m/s, measured 265 m/s.
    (Body(1, After, Velocity), 400.0, Tides),
    // TIGHTEN (P4): golden 1e-3, measured 3.36e-2.
    (Body(1, After, CoreTemperature), 5.1e-2, Tides),
];

const R3E: Rows = &[
    // OWN IDS: golden 3e-2, measured 3.80e-2.
    (SolidDeathCurve, 5.7e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 4.02e-2.
    (SolidFragmentMass, 6.1e-2, OwnIds),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 2.82e-1.
    (GasDeathCurve, 0.43, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 2.50e-1.
    (GasFragments, 0.38, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 7.26e-2.
    (GasFragmentMass, 0.11, Expansion),
];

const R3F: Rows = &[
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 1.41e-1.
    (GasDeathCurve, 0.22, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 1.16e-1.
    (GasFragments, 0.18, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 1.13e-1.
    (GasFragmentMass, 0.17, Expansion),
];

const R5: Rows = &[
    // OWN IDS: golden 3e-2, measured 5.12e-2.
    (SolidDeathCurve, 7.7e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 6.00e-2.
    (SolidFragments, 9.0e-2, OwnIds),
    // OWN IDS: golden 3e-2, measured 4.56e-2.
    (SolidFragmentMass, 6.9e-2, OwnIds),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 1.17.
    (GasDeathCurve, 1.8, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 4.81e-1.
    (GasFragments, 0.73, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 3e-2, measured 3.89e-1.
    (GasFragmentMass, 0.59, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 1e-3, measured 2.20e-3.
    (Body(0, After, Mass), 3.3e-3, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 5e-4, measured 6.50e-4.
    (Body(0, After, Radius), 9.8e-4, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 20 km, measured 39.8 km.
    (Body(0, After, Position), 6.0e4, Expansion),
    // TIGHTEN (ExpansionSystem, mat §5.10): golden 5 m/s, measured 14.7 m/s.
    (Body(0, After, Velocity), 23.0, Expansion),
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
    // 147, and the births between the two recordings' counts (±3 %). OPEN (cause not found): the recording's merged
    // Earth then sheds about 1e24 kg a frame from frame 155 (15 to 41 births a frame of up to 7e22 kg each) and is
    // gone at frame 278; the port's makes no births after frame 160 and keeps 9.16e24 kg to frame 599. Its spin is not
    // the cause (8.6e-7 rad/s in the recording, breakup about 1.3e-3).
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
fn surface_temperature_changes_no_compared_quantity() {
    // The starting bodies' surface temperature comes from US's GPU grid (P5); the port's single-point path heats a 70 m
    // slab instead (R3c's Earth reaches 1.5e5 K where the recording has 300-3,700 K). Fed the recorded value before
    // every frame, R3c (the hottest) runs the same: no compared quantity reads it, so P5 is no cause of any row.
    let t = Trace::load("R3c");
    let plain = run(&t, 599);
    let mut fed = Replay::new(&t);
    fed.feed_surface_temperature = true;
    fed.run_to(599);
    for (a, b) in plain.results.iter().zip(&fed.results) {
        // The statistics as written (their quantiles are NaN without fragments, and NaN is not equal to itself).
        let stats = |r: &super::scene::FrameResult| r.fragments.as_ref().map(|f| f.to_csv());
        assert_eq!((a.births, a.deaths, stats(a)), (b.births, b.deaths, stats(b)), "frame {}", a.frame);
        for (x, y) in a.bodies.iter().zip(&b.bodies) {
            let strip = |s: &Option<super::scene::Snapshot>| s.as_ref().map(|s| (s.mass, s.radius, s.p, s.v, s.w, s.tcore));
            assert_eq!(strip(x), strip(y), "frame {}", a.frame);
        }
    }
}

#[test]
fn r3c_mars_spins_up_before_contact_only_in_the_recording() {
    // The cause of R3c's P4 rows. Tides (P4) spin Mars up before contact: 1.39e-9 rad/s at frame 0, 4.87e-7 at frame
    // 63 in the recording, unchanged in the port. Through the grazing merge, friction can raise a spin by at most 1.2
    // times a substep (coll §5.3, a kept quirk), so the recorded Mars reaches 2.3e-4 rad/s by frame 100 and the port's
    // 9.8e-7: the drag between the bodies, and with it both bodies' paths and the fragments, part from frame 65 on.
    let t = Trace::load("R3c");
    let r = run(&t, 63);
    let port = r.results[63].bodies[1].as_ref().expect("Mars").w.length();
    let rec = t.row(1, 63).expect("Mars").w.length();
    let start = t.row(1, 0).expect("Mars").w.length();
    assert!(rel(port, start) < 1e-12, "the port's Mars keeps its spin: {port:e} against {start:e}");
    assert!(rec > 300.0 * port, "the recorded Mars spins up: {rec:e} against {port:e}");
}
