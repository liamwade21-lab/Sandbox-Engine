//! The golden scenes against the port (golden-traces §2-§4). Each scene runs from its recorded frame 0 twice: with the
//! recorded surface temperature (`SurfaceSource::Recorded`, what P5's grid will supply: held to the golden tolerances)
//! and with the port's own (`SurfaceSource::Port`, the game until P5). Every quantity of §3 and §4 is checked at its
//! golden tolerance or at an interim bound of the scene's table (the module doc of `mod.rs` lists them all). Run with
//! `-- --nocapture` to see the frame table (`compare::report`) and every measured value.

use super::compare::{golden, measure, recorded_contact, report, Checks, Reference, Q, Range, What};
use super::scene::{IdSet, Replay, SurfaceSource, ID_SETS};
use super::trace::{data_dir, num, rel, Trace, REPEAT};

/// Replays `scene` to `last` with `surface`.
fn run(t: &Trace, last: i64, surface: SurfaceSource) -> Replay<'_> {
    run_with(t, last, surface, ID_SETS[0])
}

fn run_with(t: &Trace, last: i64, surface: SurfaceSource, ids: IdSet) -> Replay<'_> {
    let mut r = Replay::with_ids(t, ids);
    r.surface = surface;
    r.run_to(last);
    r
}

fn contact(t: &Trace) -> i64 {
    recorded_contact(t).expect("contact")
}

/// Why a quantity is held at an interim bound (`mod.rs`'s table gives each row's evidence).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    /// P5's surface grid (a `SurfaceSource::Port` row only): it passes the golden tolerance, or is nearer it, with the
    /// recorded surface temperature. A fragment is born at its source's surface temperature plus its impact heat and
    /// grows at the speed of that gas (frag §5.3, mat §5.10); the port's single-point step heats the source to 7e4-1e5
    /// K where US's grid keeps a few hundred to 1,800 K (`gas_fragments_are_born_at_their_sources_surface_temperature`).
    P5Surface,
    /// Surface shedding's few random draws (frag §5.4): a body sheds a handful of fragments of 0.5-1 % of its mass, each
    /// frame's draw seeded from its entity id. R3c's Mars sheds 12-20 over the nine id sets against the recording's 21
    /// (within two Poisson sigmas of their mean), and its merge velocity follows them: both rows are just above the
    /// port's own spread (`own_ids_r3c`, `r3c_mars_sheds_its_surface_in_the_recording`).
    ShedDraws,
    /// P7's volatilization (frag §5.9-§5.10) and mass loss (therm §5.13): the recordings' volatile fragments
    /// (`r3d_drain_is_mass_loss_from_the_hot_surface`).
    P7Volatiles,
    /// A port with its own entity ids (golden-traces §4), a statistical row: over the id sets the median gap to the
    /// recording is inside golden, or not above the port's own spread between id sets (`own_ids_*`).
    OwnIds,
    /// US's own launch-history spread (golden-traces §4's third column): the port meets the other recording of the
    /// same scene at golden (`launch_history_rows_meet_the_other_recording`).
    LaunchHistory,
    /// The recording's frame 0 lacks a state the port needs (not a phase).
    Frame0,
}

use Cause::*;
use Q::*;
use Range::*;
use SurfaceSource::{Port, Recorded};
use What::*;

/// One interim bound: the quantity, the surface source it applies to, the bound (the measured value × 1.5, rounded up),
/// and its cause.
type Row = (What, SurfaceSource, f64, Cause);

/// `scene` replayed to `last` (its recorded contact − 1 when negative) in both surface sources, each checked against
/// its rows of `rows`. A `P5Surface` row must be a `Port` row whose quantity the recorded surface brings nearer the
/// recording; a `Port` row of another cause needs the same `Recorded` row.
fn check(scene: &str, last: i64, rows: &[Row]) {
    let t = Trace::load(scene);
    let last = if last < 0 { contact(&t) - 1 } else { last };
    let recorded = run(&t, last, Recorded);
    let port = run(&t, last, Port);
    for (r, surface) in [(&recorded, Recorded), (&port, Port)] {
        let mut c = Checks::new(r);
        for &(what, _, bound, _) in rows.iter().filter(|row| row.1 == surface) {
            c.interim(what, bound);
        }
        c.assert_all();
    }
    // A port-surface row of another cause is the recorded-surface row's: the surface does not cause it.
    for &(what, _, _, cause) in rows.iter().filter(|row| row.1 == Port && row.3 != P5Surface) {
        assert!(rows.iter().any(|row| row.0 == what && row.1 == Recorded && row.3 == cause), "{scene} {what:?}: {cause:?} for the port surface only");
    }
    let (fed, unfed) = (Checks::new(&recorded), Checks::new(&port));
    for &(what, surface, _, cause) in rows.iter().filter(|row| row.3 == P5Surface) {
        assert_eq!(surface, Port, "{scene} {what:?}: a P5 row is a port-surface row");
        let (a, b) = (fed.measured(what).expect("measured"), unfed.measured(what).expect("measured"));
        assert!(a < b, "{scene} {what:?} ({cause:?}): recorded surface {a:.3e}, port surface {b:.3e}");
    }
}

const R3A: &[Row] = &[
    // Births: golden 3e-2; recorded 3.73e-2 (id sets: median 8.29e-3, the port's own spread 4.29e-2); port 3.73e-2.
    (Births, Recorded, 5.6e-2, OwnIds),
    (Births, Port, 5.6e-2, OwnIds),
    // BirthCurve: golden 3e-2; recorded 4.39e-2 (id sets: median 2.07e-2, the port's own spread 5.25e-2); port 4.39e-2.
    (BirthCurve, Recorded, 6.6e-2, OwnIds),
    (BirthCurve, Port, 6.6e-2, OwnIds),
    // SolidDeathCurve: golden 3e-2; recorded 5.49e-2 (id sets: median 4.11e-2, the port's own spread 8.85e-2); port 5.49e-2.
    (SolidDeathCurve, Recorded, 8.3e-2, OwnIds),
    (SolidDeathCurve, Port, 8.3e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 9.21e-2 (id sets: median 9.21e-2, the port's own spread 2.01e-1); port 6.48e-1.
    (GasDeathCurve, Recorded, 1.4e-1, OwnIds),
    (GasDeathCurve, Port, 9.8e-1, P5Surface),
    // SolidFragmentMass: golden 3e-2; recorded 5.73e-2 (id sets: median 6.17e-2, the port's own spread 8.37e-2); port 5.73e-2.
    (SolidFragmentMass, Recorded, 8.6e-2, OwnIds),
    (SolidFragmentMass, Port, 8.6e-2, OwnIds),
    // GasFragments: golden 3e-2; recorded 9.89e-2 (id sets: median 6.42e-2, the port's own spread 1.87e-1); port 4.41e-1.
    (GasFragments, Recorded, 1.5e-1, OwnIds),
    (GasFragments, Port, 6.7e-1, P5Surface),
    // GasFragmentMass: golden 3e-2; recorded 8.28e-2 (id sets: median 9.50e-2, the port's own spread 1.47e-1); port 4.73e-1.
    (GasFragmentMass, Recorded, 1.3e-1, OwnIds),
    (GasFragmentMass, Port, 7.1e-1, P5Surface),
    // MassQuantiles: golden 3e-2; recorded 6.34e-1 (id sets: median 5.85e-1, the port's own spread 7.86e-1); port 7.15e-1.
    (MassQuantiles, Recorded, 9.6e-1, OwnIds),
    (MassQuantiles, Port, 1.1e0, P5Surface),
    // SpeedQuantiles: golden 3e-2; recorded 1.42e-1 (id sets: median 1.42e-1, the port's own spread 1.92e-1); port 3.52e-1.
    (SpeedQuantiles, Recorded, 2.2e-1, OwnIds),
    (SpeedQuantiles, Port, 5.3e-1, P5Surface),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.04e-1.
    (Body(0, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 9.91e-1.
    (Body(0, Merge, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 9.78e-1.
    (Body(0, After, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(1, Before, Radius): golden 1e-12; recorded 3.45e-4; port 3.45e-4.
    (Body(1, Before, Radius), Recorded, 5.2e-4, Frame0),
    (Body(1, Before, Radius), Port, 5.2e-4, Frame0),
    // Body(1, Before, CoreTemperature): golden 1e-12; recorded 3.14e-4; port 3.14e-4.
    (Body(1, Before, CoreTemperature), Recorded, 4.8e-4, Frame0),
    (Body(1, Before, CoreTemperature), Port, 4.8e-4, Frame0),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 2.99e-1.
    (Body(1, Before, SurfaceTemperature), Port, 4.5e-1, P5Surface),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 3.99e-1.
    (Body(1, Merge, SurfaceTemperature), Port, 6.0e-1, P5Surface),
];

const R3B: &[Row] = &[
    // SolidDeathCurve: golden 3e-2; recorded 3.98e-2 (id sets: median 3.98e-2, the port's own spread 5.66e-2); port 3.98e-2.
    (SolidDeathCurve, Recorded, 6.0e-2, OwnIds),
    (SolidDeathCurve, Port, 6.0e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 8.78e-2 (id sets: median 8.78e-2, the port's own spread 1.95e-1); port 5.41e-1.
    (GasDeathCurve, Recorded, 1.4e-1, OwnIds),
    (GasDeathCurve, Port, 8.2e-1, P5Surface),
    // SolidFragments: golden 3e-2; recorded 5.70e-2 (id sets: median 5.70e-2, the port's own spread 1.06e-1); port 5.70e-2.
    (SolidFragments, Recorded, 8.6e-2, OwnIds),
    (SolidFragments, Port, 8.6e-2, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 4.46e-2 (id sets: median 4.49e-2, the port's own spread 7.75e-2); port 4.44e-2.
    (SolidFragmentMass, Recorded, 6.7e-2, OwnIds),
    (SolidFragmentMass, Port, 6.7e-2, OwnIds),
    // GasFragments: golden 3e-2; recorded 2.43e-2; port 2.03e-1.
    (GasFragments, Port, 3.1e-1, P5Surface),
    // GasFragmentMass: golden 3e-2; recorded 6.08e-2 (id sets: median 6.08e-2, the port's own spread 1.12e-1); port 8.35e-2.
    (GasFragmentMass, Recorded, 9.2e-2, OwnIds),
    (GasFragmentMass, Port, 1.3e-1, P5Surface),
    // MassQuantiles: golden 3e-2; recorded 4.20e-1 (id sets: median 3.05e-1, the port's own spread 4.11e-1); port 2.83e-1.
    (MassQuantiles, Recorded, 6.3e-1, OwnIds),
    (MassQuantiles, Port, 4.3e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; recorded 9.53e-2 (id sets: median 1.17e-1, the port's own spread 1.88e-1); port 1.84e-1.
    (SpeedQuantiles, Recorded, 1.5e-1, OwnIds),
    (SpeedQuantiles, Port, 2.8e-1, P5Surface),
    // Momentum: golden 5 m/s; recorded 3.59e0; port 6.53e0.
    (Momentum, Port, 9.9e0, P5Surface),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 2.35e-2.
    (Body(0, Before, SurfaceTemperature), Port, 3.6e-2, P5Surface),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 9.97e-1.
    (Body(0, Merge, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 9.78e-1.
    (Body(0, After, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 7.92e-3.
    (Body(1, Before, SurfaceTemperature), Port, 1.2e-2, P5Surface),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 3.69e-1.
    (Body(1, Merge, SurfaceTemperature), Port, 5.6e-1, P5Surface),
];

const R3C: &[Row] = &[
    // Births: golden 3e-2; recorded 5.208e-2 (id sets: median 4.143e-2, the port's own spread 4.236e-2); port 5.142e-2.
    (Births, Recorded, 7.9e-2, OwnIds),
    (Births, Port, 7.8e-2, OwnIds),
    // BirthCurve: golden 3e-2; recorded 5.788e-2 (id sets: median 4.322e-2, the port's own spread 4.444e-2); port 5.568e-2.
    (BirthCurve, Recorded, 8.7e-2, OwnIds),
    (BirthCurve, Port, 8.4e-2, OwnIds),
    // SolidDeathCurve: golden 3e-2; recorded 5.957e-2 (id sets: median 5.776e-2, the port's own spread 1.030e-1); port 6.318e-2.
    (SolidDeathCurve, Recorded, 9.0e-2, OwnIds),
    (SolidDeathCurve, Port, 9.5e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 2.703e-1 (id sets: median 2.432e-1, the port's own spread 7.333e-1); port 5.676e-1.
    (GasDeathCurve, Recorded, 4.1e-1, OwnIds),
    (GasDeathCurve, Port, 8.6e-1, P5Surface),
    // SolidFragments: golden 3e-2; recorded 5.990e-2 (id sets: median 5.134e-2, the port's own spread 6.713e-2); port 5.623e-2.
    (SolidFragments, Recorded, 9.0e-2, OwnIds),
    (SolidFragments, Port, 8.5e-2, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 6.488e-2 (id sets: median 6.488e-2, the port's own spread 7.127e-2); port 6.088e-2.
    (SolidFragmentMass, Recorded, 9.8e-2, OwnIds),
    (SolidFragmentMass, Port, 9.2e-2, OwnIds),
    // GasFragments: golden 3e-2; recorded 1.454e-1 (id sets: median 6.488e-2, the port's own spread 1.574e-1); port 1.700e-1.
    (GasFragments, Recorded, 2.2e-1, OwnIds),
    (GasFragments, Port, 2.6e-1, P5Surface),
    // GasFragmentMass: golden 3e-2; recorded 9.746e-2 (id sets: median 7.166e-2, the port's own spread 1.558e-1); port 1.430e-1.
    (GasFragmentMass, Recorded, 1.5e-1, OwnIds),
    (GasFragmentMass, Port, 2.2e-1, P5Surface),
    // MassQuantiles: golden 3e-2; recorded 3.043e-1 (id sets: median 2.203e-1, the port's own spread 4.316e-1); port 4.589e-1.
    (MassQuantiles, Recorded, 4.6e-1, OwnIds),
    (MassQuantiles, Port, 6.9e-1, P5Surface),
    // SpeedQuantiles: golden 3e-2; recorded 1.422e-1 (id sets: median 1.649e-1, the port's own spread 3.403e-1); port 1.422e-1.
    (SpeedQuantiles, Recorded, 2.2e-1, OwnIds),
    (SpeedQuantiles, Port, 2.2e-1, OwnIds),
    // Momentum: golden 5 m/s; recorded 3.508e1 (id sets: median 3.634e1, the port's own spread 5.893e1); port 6.221e1.
    (Momentum, Recorded, 5.3e1, OwnIds),
    (Momentum, Port, 9.4e1, P5Surface),
    // ShedBirths: golden 3e-2; recorded 2.857e-1 (id sets: median 2.857e-1, the port's own spread 2.500e-1); port 2.857e-1.
    (ShedBirths, Recorded, 4.3e-1, ShedDraws),
    (ShedBirths, Port, 4.3e-1, ShedDraws),
    // VolatileBirths: golden 3e-2; recorded 1.000e0; port 1.000e0.
    (VolatileBirths, Recorded, 1.5e0, P7Volatiles),
    (VolatileBirths, Port, 1.5e0, P7Volatiles),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.044e-1.
    (Body(0, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // Body(0, Merge, Position): golden 100 m; recorded 4.489e3 (id sets: median 1.790e3, the port's own spread 6.747e3); port 4.517e3.
    (Body(0, Merge, Position), Recorded, 6.8e3, OwnIds),
    (Body(0, Merge, Position), Port, 6.8e3, OwnIds),
    // Body(0, Merge, Velocity): golden 2 m/s; recorded 2.460e1 (id sets: median 1.574e1, the port's own spread 2.614e1); port 2.461e1.
    (Body(0, Merge, Velocity), Recorded, 3.7e1, OwnIds),
    (Body(0, Merge, Velocity), Port, 3.7e1, OwnIds),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 9.969e-1.
    (Body(0, Merge, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(0, After, Mass): golden 1e-3; recorded 7.675e-3 (id sets: median 4.762e-3, the port's own spread 8.121e-3); port 6.938e-3.
    (Body(0, After, Mass), Recorded, 1.2e-2, OwnIds),
    (Body(0, After, Mass), Port, 1.1e-2, OwnIds),
    // Body(0, After, Radius): golden 5e-4; recorded 2.169e-3 (id sets: median 1.175e-3, the port's own spread 2.306e-3); port 1.912e-3.
    (Body(0, After, Radius), Recorded, 3.3e-3, OwnIds),
    (Body(0, After, Radius), Port, 2.9e-3, OwnIds),
    // Body(0, After, Position): golden 20000 m; recorded 4.841e4 (id sets: median 4.841e4, the port's own spread 1.330e5); port 3.206e4.
    (Body(0, After, Position), Recorded, 7.3e4, OwnIds),
    (Body(0, After, Position), Port, 4.9e4, OwnIds),
    // Body(0, After, Velocity): golden 5 m/s; recorded 1.960e1 (id sets: median 2.259e1, the port's own spread 4.877e1); port 3.509e1.
    (Body(0, After, Velocity), Recorded, 3.0e1, OwnIds),
    (Body(0, After, Velocity), Port, 5.3e1, P5Surface),
    // Body(0, After, CoreTemperature): golden 1e-3; recorded 1.974e-3 (id sets: median 1.069e-3, the port's own spread 2.099e-3); port 1.728e-3.
    (Body(0, After, CoreTemperature), Recorded, 3.0e-3, OwnIds),
    (Body(0, After, CoreTemperature), Port, 2.6e-3, OwnIds),
    // Body(0, After, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 9.957e-1.
    (Body(0, After, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.173e-2.
    (Body(1, Before, SurfaceTemperature), Port, 4.8e-2, P5Surface),
    // Body(1, Merge, Mass): golden 2e-2; recorded 2.185e-1 (id sets: median 1.681e-1, the port's own spread 2.080e-1); port 2.255e-1.
    (Body(1, Merge, Mass), Recorded, 3.3e-1, OwnIds),
    (Body(1, Merge, Mass), Port, 3.4e-1, OwnIds),
    // Body(1, Merge, Radius): golden 1e-3; recorded 1.884e-2 (id sets: median 1.435e-2, the port's own spread 1.791e-2); port 1.980e-2.
    (Body(1, Merge, Radius), Recorded, 2.9e-2, OwnIds),
    (Body(1, Merge, Radius), Port, 3.0e-2, OwnIds),
    // Body(1, Merge, Position): golden 100 m; recorded 3.891e3 (id sets: median 3.891e3, the port's own spread 5.654e3); port 3.882e3.
    (Body(1, Merge, Position), Recorded, 5.9e3, OwnIds),
    (Body(1, Merge, Position), Port, 5.9e3, OwnIds),
    // Body(1, Merge, Velocity): golden 2 m/s; recorded 5.463e1 (id sets: median 5.463e1, the port's own spread 5.229e1); port 5.482e1.
    (Body(1, Merge, Velocity), Recorded, 8.2e1, ShedDraws),
    (Body(1, Merge, Velocity), Port, 8.3e1, ShedDraws),
    // Body(1, Merge, CoreTemperature): golden 1e-3; recorded 1.574e-2 (id sets: median 1.199e-2, the port's own spread 1.498e-2); port 1.659e-2.
    (Body(1, Merge, CoreTemperature), Recorded, 2.4e-2, OwnIds),
    (Body(1, Merge, CoreTemperature), Port, 2.5e-2, OwnIds),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 7.050e-1.
    (Body(1, Merge, SurfaceTemperature), Port, 1.1e0, P5Surface),
    // Body(1, After, Mass): golden 1e-3; recorded 4.306e-1 (id sets: median 3.484e-1, the port's own spread 4.190e-1); port 4.397e-1.
    (Body(1, After, Mass), Recorded, 6.5e-1, OwnIds),
    (Body(1, After, Mass), Port, 6.6e-1, OwnIds),
    // Body(1, After, Radius): golden 5e-4; recorded 2.339e-2 (id sets: median 1.692e-2, the port's own spread 2.286e-2); port 2.426e-2.
    (Body(1, After, Radius), Recorded, 3.6e-2, OwnIds),
    (Body(1, After, Radius), Port, 3.7e-2, OwnIds),
    // Body(1, After, Velocity): golden 5 m/s; recorded 5.103e1 (id sets: median 5.103e1, the port's own spread 5.589e1); port 5.116e1.
    (Body(1, After, Velocity), Recorded, 7.7e1, OwnIds),
    (Body(1, After, Velocity), Port, 7.7e1, OwnIds),
    // Body(1, After, CoreTemperature): golden 1e-3; recorded 1.865e-2 (id sets: median 1.390e-2, the port's own spread 1.831e-2); port 1.935e-2.
    (Body(1, After, CoreTemperature), Recorded, 2.8e-2, OwnIds),
    (Body(1, After, CoreTemperature), Port, 3.0e-2, OwnIds),
    // Body(1, After, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 7.050e-1.
    (Body(1, After, SurfaceTemperature), Port, 1.1e0, P5Surface),
];

const R3E: &[Row] = &[
    // SolidDeathCurve: golden 3e-2; recorded 3.80e-2 (id sets: median 7.28e-2, the port's own spread 1.24e-1); port 3.80e-2.
    (SolidDeathCurve, Recorded, 5.7e-2, OwnIds),
    (SolidDeathCurve, Port, 5.7e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 7.06e-2 (id sets: median 7.06e-2, the port's own spread 9.68e-2); port 6.67e-2.
    (GasDeathCurve, Recorded, 1.1e-1, OwnIds),
    (GasDeathCurve, Port, 1.1e-1, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 4.02e-2 (id sets: median 4.02e-2, the port's own spread 7.40e-2); port 4.02e-2.
    (SolidFragmentMass, Recorded, 6.1e-2, OwnIds),
    (SolidFragmentMass, Port, 6.1e-2, OwnIds),
    // GasFragments: golden 3e-2; recorded 7.22e-2 (id sets: median 6.67e-2, the port's own spread 7.89e-2); port 8.06e-2.
    (GasFragments, Recorded, 1.1e-1, OwnIds),
    (GasFragments, Port, 1.3e-1, P5Surface),
    // GasFragmentMass: golden 3e-2; recorded 4.88e-2 (id sets: median 7.43e-2, the port's own spread 1.03e-1); port 4.86e-2.
    (GasFragmentMass, Recorded, 7.4e-2, OwnIds),
    (GasFragmentMass, Port, 7.3e-2, OwnIds),
    // MassQuantiles: golden 3e-2; recorded 5.08e-1 (id sets: median 5.22e-1, the port's own spread 6.86e-1); port 5.80e-1.
    (MassQuantiles, Recorded, 7.7e-1, OwnIds),
    (MassQuantiles, Port, 8.8e-1, P5Surface),
    // SpeedQuantiles: golden 3e-2; recorded 1.29e-1 (id sets: median 1.43e-1, the port's own spread 2.21e-1); port 1.29e-1.
    (SpeedQuantiles, Recorded, 2.0e-1, OwnIds),
    (SpeedQuantiles, Port, 2.0e-1, OwnIds),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.04e-1.
    (Body(0, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 3.04e-1.
    (Body(0, Merge, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 3.03e-1.
    (Body(0, After, SurfaceTemperature), Port, 4.6e-1, P5Surface),
];

const R3F: &[Row] = &[
    // GasDeathCurve: golden 3e-2; recorded 5.37e-2 (id sets: median 5.18e-2, the port's own spread 6.61e-2); port 5.34e-1.
    (GasDeathCurve, Recorded, 8.1e-2, OwnIds),
    (GasDeathCurve, Port, 8.1e-1, P5Surface),
    // GasFragments: golden 3e-2; recorded 2.03e-2; port 5.34e-1.
    (GasFragments, Port, 8.1e-1, P5Surface),
    // GasFragmentMass: golden 3e-2; recorded 3.74e-2 (id sets: median 3.74e-2, the port's own spread 5.01e-2); port 4.98e-1.
    (GasFragmentMass, Recorded, 5.7e-2, OwnIds),
    (GasFragmentMass, Port, 7.5e-1, P5Surface),
    // MassQuantiles: golden 3e-2; recorded 2.08e-1 (id sets: median 2.54e-1, the port's own spread 3.05e-1); port 3.06e-1.
    (MassQuantiles, Recorded, 3.2e-1, OwnIds),
    (MassQuantiles, Port, 4.6e-1, P5Surface),
    // SpeedQuantiles: golden 3e-2; recorded 2.00e-1 (id sets: median 1.36e-1, the port's own spread 1.86e-1); port 3.53e-1.
    (SpeedQuantiles, Recorded, 3.0e-1, OwnIds),
    (SpeedQuantiles, Port, 5.3e-1, P5Surface),
    // Momentum: golden 5 m/s; recorded 9.23e0 (id sets: median 7.91e0, the port's own spread 8.39e0); port 2.11e1.
    (Momentum, Recorded, 1.4e1, OwnIds),
    (Momentum, Port, 3.2e1, P5Surface),
    // ShedBirths: golden 3e-2; recorded 1.00e0; port 1.00e0.
    (ShedBirths, Recorded, 1.5e0, ShedDraws),
    (ShedBirths, Port, 1.5e0, ShedDraws),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 1.00e0.
    (Body(0, Merge, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(0, After, Mass): golden 1e-3; recorded 1.46e-4; port 1.74e-3.
    (Body(0, After, Mass), Port, 2.7e-3, P5Surface),
    // Body(0, After, Position): golden 20000 m; recorded 6.23e3; port 1.12e5.
    (Body(0, After, Position), Port, 1.7e5, P5Surface),
    // Body(0, After, Velocity): golden 5 m/s; recorded 2.58e0; port 3.77e1.
    (Body(0, After, Velocity), Port, 5.7e1, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 9.86e-1.
    (Body(0, After, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.18e-1.
    (Body(1, Before, SurfaceTemperature), Port, 4.8e-1, P5Surface),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 1.31e-2.
    (Body(1, Merge, SurfaceTemperature), Port, 2.0e-2, P5Surface),
];

const R5: &[Row] = &[
    // SolidDeathCurve: golden 3e-2; recorded 5.34e-2 (id sets: median 5.34e-2, the port's own spread 5.66e-2); port 5.34e-2.
    (SolidDeathCurve, Recorded, 8.1e-2, OwnIds),
    (SolidDeathCurve, Port, 8.1e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 8.90e-2 (id sets: median 9.42e-2, the port's own spread 1.78e-1); port 5.24e-1.
    (GasDeathCurve, Recorded, 1.4e-1, OwnIds),
    (GasDeathCurve, Port, 7.9e-1, P5Surface),
    // SolidFragments: golden 3e-2; recorded 5.99e-2 (id sets: median 4.77e-2, the port's own spread 1.06e-1); port 5.99e-2.
    (SolidFragments, Recorded, 9.0e-2, OwnIds),
    (SolidFragments, Port, 9.0e-2, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 4.56e-2 (id sets: median 4.16e-2, the port's own spread 7.75e-2); port 4.56e-2.
    (SolidFragmentMass, Recorded, 6.9e-2, OwnIds),
    (SolidFragmentMass, Port, 6.9e-2, OwnIds),
    // GasFragments: golden 3e-2; recorded 6.90e-2 (id sets: median 7.54e-2, the port's own spread 1.32e-1); port 2.44e-1.
    (GasFragments, Recorded, 1.1e-1, OwnIds),
    (GasFragments, Port, 3.7e-1, P5Surface),
    // GasFragmentMass: golden 3e-2; recorded 7.76e-2 (id sets: median 1.04e-1, the port's own spread 1.12e-1); port 1.43e-1.
    (GasFragmentMass, Recorded, 1.2e-1, OwnIds),
    (GasFragmentMass, Port, 2.2e-1, P5Surface),
    // MassQuantiles: golden 3e-2; recorded 2.01e-1 (id sets: median 2.42e-1, the port's own spread 4.09e-1); port 3.82e-1.
    (MassQuantiles, Recorded, 3.1e-1, OwnIds),
    (MassQuantiles, Port, 5.8e-1, P5Surface),
    // SpeedQuantiles: golden 3e-2; recorded 7.59e-2 (id sets: median 1.24e-1, the port's own spread 1.88e-1); port 1.96e-1.
    (SpeedQuantiles, Recorded, 1.2e-1, OwnIds),
    (SpeedQuantiles, Port, 3.0e-1, P5Surface),
    // VolatileBirths: golden 3e-2; recorded 1.00e0; port 1.00e0.
    (VolatileBirths, Recorded, 1.5e0, P7Volatiles),
    (VolatileBirths, Port, 1.5e0, P7Volatiles),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.04e-1.
    (Body(0, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 9.97e-1.
    (Body(0, Merge, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 9.78e-1.
    (Body(0, After, SurfaceTemperature), Port, 1.5e0, P5Surface),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 7.07e-3.
    (Body(1, Before, SurfaceTemperature), Port, 1.1e-2, P5Surface),
    // Body(1, Merge, Mass): golden 2e-2; recorded 2.09e-2; port 2.09e-2.
    (Body(1, Merge, Mass), Recorded, 3.2e-2, LaunchHistory),
    (Body(1, Merge, Mass), Port, 3.2e-2, LaunchHistory),
    // Body(1, Merge, Radius): golden 1e-3; recorded 1.25e-3; port 1.25e-3.
    (Body(1, Merge, Radius), Recorded, 1.9e-3, LaunchHistory),
    (Body(1, Merge, Radius), Port, 1.9e-3, LaunchHistory),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; recorded 0.00e0; port 6.12e-1.
    (Body(1, Merge, SurfaceTemperature), Port, 9.2e-1, P5Surface),
];

/// The rows of `rows` a run to contact − 1 measures (the starting bodies' before-contact rows).
fn before_rows(rows: &[Row]) -> Vec<Row> {
    rows.iter().copied().filter(|row| matches!(row.0, Body(_, Before, _))).collect()
}

/// Before contact: every scene, both surface sources (golden-traces §4: positions 1e-6 m, velocities 1e-9 m/s, mass,
/// radius, density and core temperature 1e-12 relative, surface temperature 1e-4, the clock exact).
#[test]
fn before_contact() {
    for (scene, rows) in [("R3a", R3A), ("R3b", R3B), ("R3c", R3C), ("R3d", R3D_BEFORE), ("R3e", R3E), ("R3f", R3F), ("R5", R5)] {
        check(scene, -1, &before_rows(rows));
    }
}

#[test]
fn r3a_whole() {
    check("R3a", 599, R3A);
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
fn r3e_whole() {
    check("R3e", 599, R3E);
}

#[test]
fn r3f_whole() {
    check("R3f", 599, R3F);
}

#[test]
fn r5_whole() {
    check("R5", 599, R5);
}

/// The median of `values` (the lower one of an even count).
fn median(values: &[f64]) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    v[(v.len() - 1) / 2]
}

/// (max − min) / median.
fn spread(values: &[f64]) -> f64 {
    let (lo, hi) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    (hi - lo) / median(values)
}

/// `scene`'s OWN IDS rows over the id sets (golden-traces §4, "a port with its own IDs"), recorded surface: each row's
/// median gap to the recording must be inside golden, or not above the port's own spread (its gap to itself between the
/// first id set and each other one). Prints the spread golden-traces §4 compares with the game's own (an index shift:
/// births 1.39 %, Earth's final mass 0.027 %, `docs/runtime-findings-2.md` §3).
fn own_ids(scene: &str, rows: &[Row]) {
    let t = Trace::load(scene);
    let c = contact(&t);
    let runs: Vec<Replay> = ID_SETS.iter().map(|&ids| run_with(&t, 599, Recorded, ids)).collect();
    let births: Vec<f64> = runs.iter().map(|r| r.results[1..].iter().map(|f| f.births).sum::<usize>() as f64).collect();
    let primary: Vec<f64> = runs.iter().map(|r| r.results[599].bodies[0].as_ref().map_or(f64::NAN, |b| b.mass)).collect();
    eprintln!(
        "{scene}: over {} id sets the port's births spread {:.2e} ({births:?}), its first body's final mass {:.2e}",
        runs.len(),
        spread(&births),
        spread(&primary)
    );
    for &(what, _, _, _) in rows.iter().filter(|row| row.3 == OwnIds && row.1 == Recorded) {
        let gaps: Vec<f64> = runs.iter().map(|r| measure(r, Reference::Recording(&t), c, what).expect("measured")).collect();
        let own = runs[1..].iter().map(|r| measure(r, Reference::Port(&runs[0]), c, what).expect("measured")).fold(0.0, f64::max);
        let (m, g) = (median(&gaps), golden(what));
        eprintln!("{scene} {what:?}: to the recording median {m:.3e} (min {:.3e}, max {:.3e}); the port's own spread {own:.3e}; golden {g:.0e}", gaps.iter().copied().fold(f64::INFINITY, f64::min), gaps.iter().copied().fold(0.0, f64::max));
        assert!(m <= g.max(own), "{scene} {what:?}: median {m:.3e} above golden {g:.0e} and the port's own spread {own:.3e}");
    }
}

#[test]
fn own_ids_r3a() {
    own_ids("R3a", R3A);
}

#[test]
fn own_ids_r3b() {
    own_ids("R3b", R3B);
}

#[test]
fn own_ids_r3e() {
    own_ids("R3e", R3E);
}

#[test]
fn own_ids_r3f() {
    own_ids("R3f", R3F);
}

#[test]
fn own_ids_r3c() {
    own_ids("R3c", R3C);
    // The two `ShedDraws` rows: the recording's 21 shed fragments against the port's over the nine id sets, a handful
    // of draws each (frag §5.4): within two Poisson sigmas of their mean.
    let t = Trace::load("R3c");
    let counts: Vec<f64> = ID_SETS.iter().map(|&ids| run_with(&t, 125, Recorded, ids).results.iter().map(|f| f.shed_births).sum::<usize>() as f64).collect();
    let mean = counts.iter().sum::<f64>() / counts.len() as f64;
    let recorded: usize = t.fragment_events.values().map(|e| e.shed_births).sum();
    eprintln!("R3c: shed fragments over the id sets {counts:?} (mean {mean:.1}), recorded {recorded}");
    assert!((recorded as f64 - mean).abs() <= 2.0 * mean.sqrt(), "{recorded} against {counts:?}");
}

#[test]
fn own_ids_r5() {
    own_ids("R5", R5);
}

#[test]
fn id_sets_give_the_collision_pair_other_ids() {
    // `IdSet`'s promise: every set gives the first collision pair, whose id seeds the impact fragments' stream (frag
    // §5.0), another (index, version).
    let t = Trace::load("R3b");
    let pairs: Vec<(i32, i32)> = ID_SETS
        .iter()
        .map(|&ids| {
            let r = run_with(&t, contact(&t), Recorded, ids);
            let (id, _) = r.w.pairs.iter().next().expect("the collision pair");
            (id.index, id.version)
        })
        .collect();
    for (i, a) in pairs.iter().enumerate() {
        assert!(!pairs[i + 1..].contains(a), "{pairs:?}");
    }
}

#[test]
fn launch_history_rows_meet_the_other_recording() {
    // R5's LAUNCH HISTORY rows: the port's R5 run is its R3b run but for the starting surface temperature, and against
    // R3b's recording the same quantities are inside the golden tolerances; US's own two recordings differ by up to
    // 1.6e-2 (mass) and 1e-3 (radius) there (golden-traces §4, third column).
    let t = Trace::load("R3b");
    let r = run(&t, 599, Recorded);
    let c = Checks::new(&r);
    for &(what, _, _, cause) in R5.iter().filter(|row| row.3 == LaunchHistory) {
        let measured = c.measured(what).expect("measured");
        assert!(measured <= golden(what), "R3b {what:?} ({cause:?}): {measured:.3e}");
    }
}

/// R3d before contact (its after-contact rows are `r3d_*`'s).
const R3D_BEFORE: &[Row] = &[
    // P5 (surface temperature): golden 1e-4; port 3.04e-1 and 3.04e-1 (the recording starts at 287 K and holds it).
    (Body(0, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    (Body(1, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
];

#[test]
fn r3d_qualitatively() {
    // R3d is not a tight reference (golden-traces §2: recorded again it made 1,348 fragments instead of 1,599 and the
    // second Earth emptied at frame 164 instead of 278). Checked with the recorded surface: contact at frame 60, the
    // 500-substep cap from frame 105 to frame 146, the first Earth drained into the second by frame 147, and the births
    // of impact fragmentation within the two recordings' own difference (15.7 %, which §4 gives instead of ±3 % for
    // R3d) of this recording's 1,291 (its other 308 births are volatile fragments,
    // `r3d_drain_is_mass_loss_from_the_hot_surface`): the port makes 1,334 (+3.3 %).
    let t = Trace::load("R3d");
    let r = run(&t, 599, Recorded);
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
    let recorded: usize = t.fragment_events.values().map(|e| e.births).sum();
    assert_eq!(recorded, 1291);
    assert!(rel(births as f64, recorded as f64) <= 0.157, "{births} against {recorded}");
}

#[test]
fn r3d_drain_is_mass_loss_from_the_hot_surface() {
    // The cause of R3d's drain, P7's (therm §5.13, frag §5.9). From frame 155 the recorded second Earth loses about
    // 1e24 kg a frame and is all but gone by frame 170 (then it halves each frame to frame 278). That loss is
    // `MassLossSystem`'s (`ApplyMassLossJob` lowers `Mass` by the buckets' `MassLossRate · delta`,
    // `DOTS/MassLossSystem.cs:713-730`), at a rate `ComputeMassLossRateJob` takes from `Temperature.Surface`
    // (`MassLossSystem.cs:216`): in frame 155 the GPU grid's mean (P5, therm §5.7) leaves its held 1,583.68 K for
    // 739,761.875 K, the hydrodynamic blow-off branch wins, and the rate is capped at each bucket's gas fraction of its
    // mass per frame. `VolatilizationSystem` shows that loss as its fragments (`VolatilizationSystem.cs:233-249`):
    // `lost / n` each, on the surface, at 1.1 times the thermal speed of the lightest escaping gas at that temperature.
    let t = Trace::load("R3d");
    let earth = 1;
    let tsurf = |f| t.row(earth, f).and_then(|r| r.tsurf).expect("recorded");
    assert_eq!((tsurf(154), tsurf(155)), (1583.68054, 739761.875));
    // The frame's volatile fragments: four of 2.5544530348786763e23 kg (events.csv), none of that size before.
    let events = |f| t.fragment_events.get(&f).copied().unwrap_or_default();
    assert_eq!(events(155).volatile_births, 4);
    assert!(rel(events(155).volatile_birth_mass, 4.0 * 2.5544530348786763e23) < 1e-12);
    assert!((136..155).all(|f| events(f).volatile_birth_mass < 1e21));
    // The Earth's loss in frame 155 is exactly those four plus frame 154's impact fragments (made then, instantiated
    // in 155).
    let change = t.masschange.iter().find(|m| m.frame == 155 && m.index == 160).expect("the Earth's mass change").change;
    let fragments = events(154).birth_mass + events(155).volatile_birth_mass;
    assert!(rel(-change, fragments) < 1e-12, "{change:e} against {fragments:e}");
    // One of them (events.csv and frames.csv, frame 155, entity 1334/21): its radius is the cap `0.5 R` and its density
    // `m / Utilities.Volume(r)` (frag §5.9), its centre on the Earth's surface, its speed relative to the Earth
    // `1.1 sqrt(2 k T / m_water)` at the recorded surface temperature.
    let (m, r, rho, distance, speed) =
        (2.5544530348786763e23, 3633636.7405685927, 1271.1148386042078, 7267273.481137185, 28744.200820153208);
    let radius = t.row(earth, 155).expect("recorded").radius;
    assert!((r - 0.5 * radius).abs() < 1e-9 * radius);
    assert!((distance - radius).abs() < 1e-9 * radius);
    assert!(rel(rho, m / (4.1887902047863905 * r * r * r)) < 1e-12);
    let water = crate::usim::materials::material(crate::usim::materials::WATER).expect("water").params.molecular_weight as f64;
    let thermal = (2.7612976E-23 * tsurf(155) as f64 / (water * 1.66053886E-27)).sqrt();
    assert!(rel(speed, 1.1 * thermal) < 1e-6, "{speed} against {}", 1.1 * thermal);
    // The port with the recorded surface has neither system (frame/mod.rs: slots of P7) and keeps the Earth.
    let port = run(&t, 170, Recorded);
    let mass = |f: usize| port.results[f].bodies[earth].as_ref().expect("the port's Earth").mass;
    let recorded = |f| t.row(earth, f).expect("recorded").mass;
    assert!(rel(mass(154), recorded(154)) < 5e-3, "{} against {}", mass(154), recorded(154));
    assert!(mass(170) > 9e24 && recorded(170) < 1e24, "{} against {}", mass(170), recorded(170));
}

#[test]
fn r3c_mars_sheds_its_surface_in_the_recording() {
    // What R3c's OBLIQUE MERGE rows turn on. US's `SurfaceFragmentationSystem` (frag §5.4) sheds 21 fragments,
    // 5.175e22 kg, from Mars between frames 75 and 119 (8 % of its mass), triggered by its `DeformationState` and
    // tidal stress (`MaxEjectionFactor > 1.05`, `SurfaceFragmentationSystem.cs:1500-1508`); before the port had tides
    // its Mars shed none, kept that mass and its momentum, put more of it into the impact (1,509 impact births against
    // 1,365, +10.5 %), and the merge parted. Each shed fragment's mass and place are drawn (`ShedDraws`), so the port's
    // count differs from the recording's by id set. The first one (events.csv and frames.csv, frame 75,
    // entity 208/1) has every mark of the shedding: its centre `R − r` from Mars's, its density
    // `0.05 (M + transferredMass) / Sphere.Volume(R)` (a gas fragment of the pre-merge density), its temperature Mars's
    // surface. It is the step in Mars's mass at frame 76, when it is instantiated.
    let t = Trace::load("R3c");
    let mars = 1;
    let (m, r, rho, distance) = (3.1117507782954797e21, 1551003.0121822336, 199.10321536121697, 1824805.4418574988);
    let radius = t.row(mars, 75).expect("recorded").radius;
    assert!((distance - (radius - r)).abs() < 1e-6 * radius);
    let pre_merge = t.row(mars, 0).expect("recorded").mass;
    assert!(rel(rho, 0.05 * pre_merge / crate::usim::maths::sphere_volume(radius)) < 1e-12);
    let shed: Vec<(i64, usize, f64)> = t.fragment_events.iter().filter(|(_, e)| e.shed_births > 0).map(|(&f, e)| (f, e.shed_births, e.shed_birth_mass)).collect();
    assert_eq!(shed.first().map(|s| s.0), Some(75));
    assert_eq!(shed.iter().map(|s| s.1).sum::<usize>(), 21);
    assert!(rel(shed.iter().map(|s| s.2).sum::<f64>(), 5.175e22) < 1e-3);
    assert!(rel(shed[0].2, m) < 1e-12);
    // The port's Mars sheds too, from the same trigger (`shedding`'s tests check each fragment's marks).
    let port = run(&t, 125, Recorded);
    let shed: Vec<&crate::usim::body::Body> = port
        .w
        .bodies()
        .map(|(_, b)| b)
        .filter(|b| b.fragment_info.is_some_and(|f| f.origin == crate::usim::fragment::BodyOrigin::SurfaceFragmentation))
        .collect();
    let born: usize = port.results.iter().map(|f| f.shed_births).sum();
    assert!(born >= 10, "the port's Mars sheds: {born}");
    let from_mars = Some(port.ids[mars]);
    assert!(shed.iter().all(|b| b.fragment_info.is_some_and(|f| f.origin_entity == from_mars)), "all from Mars");
}

#[test]
fn r3c_tides_spin_mars_up_before_contact() {
    // Tides spin R3c's Mars up 350-fold before contact (1.39e-9 rad/s at frame 0, 4.87e-7 at frame 63 in the
    // recording), the Earth too: the bulge each raises on the other lags the line of centres as they close (tidal
    // §5.3), the torque reaching the spin a frame late (§4). The port follows from the catalog shapes and orientations
    // (`scene::catalog`) and three primed deformation frames: within 2.4e-4 of the recorded spin (`Q::Spin`).
    let t = Trace::load("R3c");
    let r = run(&t, 63, Recorded);
    let port = r.results[63].bodies[1].as_ref().expect("Mars").w;
    let rec = t.row(1, 63).expect("Mars").w;
    let start = t.row(1, 0).expect("Mars").w.length();
    assert!(rec.length() > 300.0 * start && port.length() > 300.0 * start, "{:e} {:e} against {start:e}", rec.length(), port.length());
    assert!((port - rec).length() < 5e-4 * rec.length(), "{port} against {rec}");
    let c = Checks::new(&r);
    for k in 0..2 {
        let spin = c.measured(Body(k, Before, Spin)).expect("measured");
        assert!(spin <= 5e-4, "body {k}: {spin:e}");
    }
}

#[test]
fn gas_fragments_are_born_at_their_sources_surface_temperature() {
    // The cause of the P5 rows. A fragment's birth temperature, the one `ExpansionSystem` grows it by
    // (`Expansivity.GasTemperature`, mat §5.10), is `FragmentTemperature` (at most 2,400 K) times at most 2, plus its
    // source's surface temperature times at most 1.25 (frag §5.3). US reads that surface from P5's GPU grid: R3b's
    // recorded Earth and Moon stay under 500 K to frame 100, so US's gas is born under about 5,400 K. With the recorded
    // surface the port's gas fragments are too; with its own single-point step the Earth's surface reaches about 8e4 K
    // during the merge and its gas fragments are born at a median near 9.5e4 K, growing about 7 times as fast.
    let t = Trace::load("R3b");
    let recorded_surface = (0..=100)
        .flat_map(|f| [0, 1].map(|k| t.row(k, f).and_then(|r| r.tsurf).unwrap_or(0.0)))
        .fold(0.0f32, f32::max);
    assert!(recorded_surface < 500.0, "{recorded_surface}");
    let us_bound = 2.0 * 2400.0 + 1.25 * recorded_surface;
    for surface in [Recorded, Port] {
        let r = run(&t, 100, surface);
        let mut born: Vec<f32> = r
            .w
            .bodies()
            .filter(|(_, b)| b.density.is_gas())
            .filter_map(|(_, b)| b.expansivity.map(|e| e.gas_temperature))
            .collect();
        born.sort_by(f32::total_cmp);
        let median = born[born.len() / 2];
        eprintln!("R3b frame 100, {surface:?} surface: {} gas fragments born at a median {median:.0} K (US under {us_bound:.0} K)", born.len());
        match surface {
            Recorded => assert!(median <= us_bound, "{median} K"),
            Port => assert!(median > 10.0 * us_bound, "{median} K"),
        }
    }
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
fn r3f_earth_sheds_by_a_draw() {
    // R3f's `ShedBirths` row (`ShedDraws`): the recording's Earth sheds one fragment (2.1e21 kg) while Jupiter takes
    // it apart; the port's Earth gets the same trigger (`SurfaceFragmentation`, frag §5.4) for frames on end, but no
    // frame's budget beats its fresh draw of a fragment's mass, which happens in US once.
    let t = Trace::load("R3f");
    let mut r = Replay::with_ids(&t, ID_SETS[0]);
    r.surface = Recorded;
    let mut shedding = 0;
    for f in 1..=t.last_frame() {
        r.run_to(f);
        shedding += r.w.body(r.ids[1]).is_some_and(|b| b.surface_fragmentation.is_some()) as usize;
    }
    let recorded: usize = t.fragment_events.values().map(|e| e.shed_births).sum();
    eprintln!("R3f: the port's Earth shedding on {shedding} frames; recorded shed births {recorded}");
    assert_eq!(recorded, 1);
    assert!(shedding >= 3, "{shedding}");
}
