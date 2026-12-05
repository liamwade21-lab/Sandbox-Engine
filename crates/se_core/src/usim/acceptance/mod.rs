//! Acceptance (tasks T7, T9): the port against recordings of the real game. Tests only; a clean clone runs them all, as
//! they read only `crates/se_core/tests/usim_data/` (written by the tool test `trim::trim_usim_traces`).
//!
//! - `trace`: the trimmed files and their reader; `trim`: the tool test that writes them;
//! - `scene`: a recorded scene rebuilt from its frame 0 and replayed; `compare`: the comparisons and the frame table;
//! - `scenes`: the golden scenes (golden-traces §2-§4); `selftests`: the game's own self-tests.
//!
//! Run: `cargo test -p se_core usim` runs every test here (each under 10 s in the workspace's debug build, which is
//! `opt-level = 1`; the slowest are the `own_ids_*` tests, nine replays each); the tool test is `#[ignore]`d and needs
//! the decompile. Add `-- --nocapture` for each scene's frame table and every measured value.
//!
//! **How a scene is replayed.** From the recording's frame 0 (`scene.rs` gives the rules), twice: with the recorded
//! surface temperature (`SurfaceSource::Recorded`: each frame the starting bodies' `surface_readback` is the recorded
//! `tsurf`, as P5's GPU readback will supply it, therm §5.7) and with the port's own single-point step
//! (`SurfaceSource::Port`, the game until P5). The recorded-surface run is held to the golden tolerances; a row that
//! fails only with the port's surface, or is nearer golden with the recorded one, is "P5: surface temperature" and shows
//! both numbers. A starting body's tuning-factor signal comes from its name's database table (`scene.rs`
//! `determines_tuning_factor`: US's Solar System objects get none, `DatabaseToBody.cs:876-1010`).
//!
//! **Fragments of later phases are counted apart** (`trace::FragmentKind`): a recording's births of surface shedding
//! (frag §5.4, P4: centre `R − r` from a starting body's) and of volatilization (frag §5.9, P7: equal masses and densities
//! within a frame) are left out of every other fragment row and compared in `ShedBirths` and `VolatileBirths`. R3c has
//! 21 shed and 1,792 volatile births, R3d 308 volatile, R3f 1 shed, R5 7 volatile.
//!
//! **Own ids** (golden-traces §4: "a port with its own IDs"). `scene::ID_SETS` gives nine entity-id sets, each with
//! another (index, version) for the collision pair, whose id seeds the impact fragments (frag §5.0;
//! `id_sets_give_the_collision_pair_other_ids`). Over them the port's births spread (max − min over the median) is
//! 4.35e-2 (R3a), 4.57e-2 (R3b, R5), 6.45e-2 (R3e) and 4.76e-2 (R3f), and its first body's final mass 3.2e-6 (R3a),
//! 8.1e-4 (R3b), 7.9e-4 (R5), 2.3e-11 (R3e), 2.5e-4 (R3f); the game measured one index shift: 1.39 % and 0.027 %
//! (`docs/runtime-findings-2.md` §3). So the port's own spread straddles the ±3 % count tolerance, and the statistical
//! rows go further: an "own ids" row is one whose median gap to the recording over the nine sets is inside golden, or not
//! above the port's own gap between its first set and each other one (`own_ids_*` asserts it; the interim bound below is
//! the first set's value × 1.5). No row passes golden only through the id set it happens to get.
//!
//! # Interim bounds
//!
//! Every quantity of golden-traces §3 and §4 is checked at its golden tolerance ("own IDs" column) except these rows,
//! held at the measured value × 1.5 (`scenes.rs`, one comment each). Ranges: before = frames 1 to contact − 1, merge =
//! contact to 119, after = 120 to 599. Fragment rows (my reading of §4's statistical rows, with its ±3 % count
//! tolerance): the largest gap between the two running totals (births, deaths) or between the two values every 10th
//! frame (alive, mass), over the recorded total or largest value; "solid" and "gas" split at `Density.IsGas`
//! (2000 kg/m³). §3's distributions (`MassQuantiles`, `SpeedQuantiles`: the 10th, 50th and 90th percentile every 10th
//! frame with 20 fragments or more) at ±3 % and its total momentum (`Momentum`: as the barycentre's velocity, at §4's
//! 5 m/s) are my reading too: §4 gives them no tolerance. Surface temperature is checked in every range (§4: rel 1e-4
//! before contact, 1e-3 after); with the recorded surface it is fed, so it only proves the feed.
//!
//! | scene | quantity | golden | measured (recorded surface; port surface) | cause |
//! |---|---|---|---|---|
//! | R3a | Births | 3e-2 | recorded 3.73e-2 (id sets: median 8.29e-3, the port's own spread 4.29e-2); port 3.73e-2 | none: own ids |
//! | R3a | BirthCurve | 3e-2 | recorded 4.39e-2 (id sets: median 2.07e-2, the port's own spread 5.25e-2); port 4.39e-2 | none: own ids |
//! | R3a | SolidDeathCurve | 3e-2 | recorded 5.49e-2 (id sets: median 4.11e-2, the port's own spread 8.85e-2); port 5.49e-2 | none: own ids |
//! | R3a | GasDeathCurve | 3e-2 | recorded 9.21e-2 (id sets: median 9.21e-2, the port's own spread 2.01e-1); port 6.48e-1 | none: own ids; P5: surface temperature |
//! | R3a | SolidFragmentMass | 3e-2 | recorded 5.73e-2 (id sets: median 6.17e-2, the port's own spread 8.37e-2); port 5.73e-2 | none: own ids |
//! | R3a | GasFragments | 3e-2 | recorded 9.89e-2 (id sets: median 6.42e-2, the port's own spread 1.87e-1); port 4.41e-1 | none: own ids; P5: surface temperature |
//! | R3a | GasFragmentMass | 3e-2 | recorded 8.28e-2 (id sets: median 9.50e-2, the port's own spread 1.47e-1); port 4.73e-1 | none: own ids; P5: surface temperature |
//! | R3a | MassQuantiles | 3e-2 | recorded 6.34e-1 (id sets: median 5.85e-1, the port's own spread 7.86e-1); port 7.15e-1 | none: own ids; P5: surface temperature |
//! | R3a | SpeedQuantiles | 3e-2 | recorded 1.42e-1 (id sets: median 1.42e-1, the port's own spread 1.92e-1); port 3.52e-1 | none: own ids; P5: surface temperature |
//! | R3a | 0, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 3.04e-1 | P5: surface temperature |
//! | R3a | 0, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 9.91e-1 | P5: surface temperature |
//! | R3a | 0, After, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 9.78e-1 | P5: surface temperature |
//! | R3a | 1, Before, Radius | 1e-12 | recorded 3.45e-4; port 3.45e-4 | none: frame 0 |
//! | R3a | 1, Before, CoreTemperature | 1e-12 | recorded 3.14e-4; port 3.14e-4 | none: frame 0 |
//! | R3a | 1, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 2.99e-1 | P5: surface temperature |
//! | R3a | 1, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 3.99e-1 | P5: surface temperature |
//! | R3b | SolidDeathCurve | 3e-2 | recorded 3.98e-2 (id sets: median 3.98e-2, the port's own spread 5.66e-2); port 3.98e-2 | none: own ids |
//! | R3b | GasDeathCurve | 3e-2 | recorded 8.78e-2 (id sets: median 8.78e-2, the port's own spread 1.95e-1); port 5.41e-1 | none: own ids; P5: surface temperature |
//! | R3b | SolidFragments | 3e-2 | recorded 5.70e-2 (id sets: median 5.70e-2, the port's own spread 1.06e-1); port 5.70e-2 | none: own ids |
//! | R3b | SolidFragmentMass | 3e-2 | recorded 4.46e-2 (id sets: median 4.49e-2, the port's own spread 7.75e-2); port 4.44e-2 | none: own ids |
//! | R3b | GasFragments | 3e-2 | recorded 2.43e-2; port 2.03e-1 | P5: surface temperature |
//! | R3b | GasFragmentMass | 3e-2 | recorded 6.08e-2 (id sets: median 6.08e-2, the port's own spread 1.12e-1); port 8.35e-2 | none: own ids; P5: surface temperature |
//! | R3b | MassQuantiles | 3e-2 | recorded 4.20e-1 (id sets: median 3.05e-1, the port's own spread 4.11e-1); port 2.83e-1 | none: own ids |
//! | R3b | SpeedQuantiles | 3e-2 | recorded 9.53e-2 (id sets: median 1.17e-1, the port's own spread 1.88e-1); port 1.84e-1 | none: own ids; P5: surface temperature |
//! | R3b | Momentum | 5 m/s | recorded 3.59e0; port 6.53e0 | P5: surface temperature |
//! | R3b | 0, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 2.35e-2 | P5: surface temperature |
//! | R3b | 0, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 9.97e-1 | P5: surface temperature |
//! | R3b | 0, After, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 9.78e-1 | P5: surface temperature |
//! | R3b | 1, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 7.92e-3 | P5: surface temperature |
//! | R3b | 1, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 3.69e-1 | P5: surface temperature |
//! | R3c | Births | 3e-2 | recorded 9.48e-2; port 9.48e-2 | P4: tides, shedding |
//! | R3c | BirthCurve | 3e-2 | recorded 1.08e-1; port 1.08e-1 | P4: tides, shedding |
//! | R3c | SolidDeathCurve | 3e-2 | recorded 5.60e-2; port 5.60e-2 | P4: tides, shedding |
//! | R3c | GasDeathCurve | 3e-2 | recorded 2.70e-1; port 5.41e-1 | P4: tides, shedding; P5: surface temperature |
//! | R3c | SolidFragments | 3e-2 | recorded 1.12e-1; port 1.12e-1 | P4: tides, shedding |
//! | R3c | SolidFragmentMass | 3e-2 | recorded 1.07e-1; port 1.07e-1 | P4: tides, shedding |
//! | R3c | GasFragments | 3e-2 | recorded 1.90e-1; port 2.13e-1 | P4: tides, shedding; P5: surface temperature |
//! | R3c | GasFragmentMass | 3e-2 | recorded 1.37e-1; port 1.16e-1 | P4: tides, shedding |
//! | R3c | MassQuantiles | 3e-2 | recorded 3.04e-1; port 4.18e-1 | P4: tides, shedding; P5: surface temperature |
//! | R3c | SpeedQuantiles | 3e-2 | recorded 1.42e-1; port 1.42e-1 | P4: tides, shedding |
//! | R3c | Momentum | 5 m/s | recorded 3.45e1; port 6.89e1 | P4: tides, shedding; P5: surface temperature |
//! | R3c | ShedBirths | 3e-2 | recorded 1.00e0; port 1.00e0 | P4: tides, shedding |
//! | R3c | VolatileBirths | 3e-2 | recorded 1.00e0; port 1.00e0 | P7: volatilization |
//! | R3c | 0, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 3.04e-1 | P5: surface temperature |
//! | R3c | 0, Merge, Radius | 1e-3 | recorded 1.25e-3; port 1.25e-3 | P4: tides, shedding |
//! | R3c | 0, Merge, Position | 100 m | recorded 3.29e3; port 3.29e3 | P4: tides, shedding |
//! | R3c | 0, Merge, Velocity | 2 m/s | recorded 2.10e1; port 2.10e1 | P4: tides, shedding |
//! | R3c | 0, Merge, CoreTemperature | 1e-3 | recorded 1.10e-3; port 1.10e-3 | P4: tides, shedding |
//! | R3c | 0, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 9.97e-1 | P5: surface temperature |
//! | R3c | 0, After, Mass | 1e-3 | recorded 1.28e-2; port 1.27e-2 | P4: tides, shedding |
//! | R3c | 0, After, Radius | 5e-4 | recorded 3.47e-3; port 3.41e-3 | P4: tides, shedding |
//! | R3c | 0, After, Position | 20000 m | recorded 4.31e4; port 5.70e4 | P4: tides, shedding; P5: surface temperature |
//! | R3c | 0, After, Velocity | 5 m/s | recorded 2.02e1; port 3.94e1 | P4: tides, shedding; P5: surface temperature |
//! | R3c | 0, After, CoreTemperature | 1e-3 | recorded 3.16e-3; port 3.10e-3 | P4: tides, shedding |
//! | R3c | 0, After, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 9.96e-1 | P5: surface temperature |
//! | R3c | 1, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 3.17e-2 | P5: surface temperature |
//! | R3c | 1, Merge, Mass | 2e-2 | recorded 3.59e-1; port 3.59e-1 | P4: tides, shedding |
//! | R3c | 1, Merge, Radius | 1e-3 | recorded 3.36e-2; port 3.36e-2 | P4: tides, shedding |
//! | R3c | 1, Merge, Position | 100 m | recorded 1.44e4; port 1.44e4 | P4: tides, shedding |
//! | R3c | 1, Merge, Velocity | 2 m/s | recorded 2.53e2; port 2.53e2 | P4: tides, shedding |
//! | R3c | 1, Merge, CoreTemperature | 1e-3 | recorded 2.81e-2; port 2.81e-2 | P4: tides, shedding |
//! | R3c | 1, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 7.05e-1 | P5: surface temperature |
//! | R3c | 1, After, Mass | 1e-3 | recorded 6.13e-1; port 6.13e-1 | P4: tides, shedding |
//! | R3c | 1, After, Radius | 5e-4 | recorded 4.18e-2; port 4.18e-2 | P4: tides, shedding |
//! | R3c | 1, After, Velocity | 5 m/s | recorded 2.65e2; port 2.65e2 | P4: tides, shedding |
//! | R3c | 1, After, CoreTemperature | 1e-3 | recorded 3.36e-2; port 3.36e-2 | P4: tides, shedding |
//! | R3c | 1, After, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 7.05e-1 | P5: surface temperature |
//! | R3e | SolidDeathCurve | 3e-2 | recorded 3.80e-2 (id sets: median 7.28e-2, the port's own spread 1.24e-1); port 3.80e-2 | none: own ids |
//! | R3e | GasDeathCurve | 3e-2 | recorded 7.06e-2 (id sets: median 7.06e-2, the port's own spread 9.68e-2); port 6.67e-2 | none: own ids |
//! | R3e | SolidFragmentMass | 3e-2 | recorded 4.02e-2 (id sets: median 4.02e-2, the port's own spread 7.40e-2); port 4.02e-2 | none: own ids |
//! | R3e | GasFragments | 3e-2 | recorded 7.22e-2 (id sets: median 6.67e-2, the port's own spread 7.89e-2); port 8.06e-2 | none: own ids; P5: surface temperature |
//! | R3e | GasFragmentMass | 3e-2 | recorded 4.88e-2 (id sets: median 7.43e-2, the port's own spread 1.03e-1); port 4.86e-2 | none: own ids |
//! | R3e | MassQuantiles | 3e-2 | recorded 5.08e-1 (id sets: median 5.22e-1, the port's own spread 6.86e-1); port 5.80e-1 | none: own ids; P5: surface temperature |
//! | R3e | SpeedQuantiles | 3e-2 | recorded 1.29e-1 (id sets: median 1.43e-1, the port's own spread 2.21e-1); port 1.29e-1 | none: own ids |
//! | R3e | 0, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 3.04e-1 | P5: surface temperature |
//! | R3e | 0, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 3.04e-1 | P5: surface temperature |
//! | R3e | 0, After, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 3.03e-1 | P5: surface temperature |
//! | R3f | GasDeathCurve | 3e-2 | recorded 5.37e-2 (id sets: median 5.18e-2, the port's own spread 6.61e-2); port 5.34e-1 | none: own ids; P5: surface temperature |
//! | R3f | GasFragments | 3e-2 | recorded 2.03e-2; port 5.34e-1 | P5: surface temperature |
//! | R3f | GasFragmentMass | 3e-2 | recorded 3.74e-2 (id sets: median 3.74e-2, the port's own spread 5.01e-2); port 4.98e-1 | none: own ids; P5: surface temperature |
//! | R3f | MassQuantiles | 3e-2 | recorded 2.08e-1 (id sets: median 2.54e-1, the port's own spread 3.05e-1); port 3.06e-1 | none: own ids; P5: surface temperature |
//! | R3f | SpeedQuantiles | 3e-2 | recorded 2.00e-1 (id sets: median 1.36e-1, the port's own spread 1.86e-1); port 3.53e-1 | none: own ids; P5: surface temperature |
//! | R3f | Momentum | 5 m/s | recorded 9.23e0 (id sets: median 7.91e0, the port's own spread 8.39e0); port 2.11e1 | none: own ids; P5: surface temperature |
//! | R3f | ShedBirths | 3e-2 | recorded 1.00e0; port 1.00e0 | P4: tides, shedding |
//! | R3f | 0, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 1.00e0 | P5: surface temperature |
//! | R3f | 0, After, Mass | 1e-3 | recorded 1.46e-4; port 1.74e-3 | P5: surface temperature |
//! | R3f | 0, After, Position | 20000 m | recorded 6.23e3; port 1.12e5 | P5: surface temperature |
//! | R3f | 0, After, Velocity | 5 m/s | recorded 2.58e0; port 3.77e1 | P5: surface temperature |
//! | R3f | 0, After, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 9.86e-1 | P5: surface temperature |
//! | R3f | 1, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 3.18e-1 | P5: surface temperature |
//! | R3f | 1, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 1.31e-2 | P5: surface temperature |
//! | R5 | SolidDeathCurve | 3e-2 | recorded 5.34e-2 (id sets: median 5.34e-2, the port's own spread 5.66e-2); port 5.34e-2 | none: own ids |
//! | R5 | GasDeathCurve | 3e-2 | recorded 8.90e-2 (id sets: median 9.42e-2, the port's own spread 1.78e-1); port 5.24e-1 | none: own ids; P5: surface temperature |
//! | R5 | SolidFragments | 3e-2 | recorded 5.99e-2 (id sets: median 4.77e-2, the port's own spread 1.06e-1); port 5.99e-2 | none: own ids |
//! | R5 | SolidFragmentMass | 3e-2 | recorded 4.56e-2 (id sets: median 4.16e-2, the port's own spread 7.75e-2); port 4.56e-2 | none: own ids |
//! | R5 | GasFragments | 3e-2 | recorded 6.90e-2 (id sets: median 7.54e-2, the port's own spread 1.32e-1); port 2.44e-1 | none: own ids; P5: surface temperature |
//! | R5 | GasFragmentMass | 3e-2 | recorded 7.76e-2 (id sets: median 1.04e-1, the port's own spread 1.12e-1); port 1.43e-1 | none: own ids; P5: surface temperature |
//! | R5 | MassQuantiles | 3e-2 | recorded 2.01e-1 (id sets: median 2.42e-1, the port's own spread 4.09e-1); port 3.82e-1 | none: own ids; P5: surface temperature |
//! | R5 | SpeedQuantiles | 3e-2 | recorded 7.59e-2 (id sets: median 1.24e-1, the port's own spread 1.88e-1); port 1.96e-1 | none: own ids; P5: surface temperature |
//! | R5 | VolatileBirths | 3e-2 | recorded 1.00e0; port 1.00e0 | P7: volatilization |
//! | R5 | 0, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 3.04e-1 | P5: surface temperature |
//! | R5 | 0, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 9.97e-1 | P5: surface temperature |
//! | R5 | 0, After, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 9.78e-1 | P5: surface temperature |
//! | R5 | 1, Before, SurfaceTemperature | 1e-4 | recorded 0.00e0; port 7.07e-3 | P5: surface temperature |
//! | R5 | 1, Merge, Mass | 2e-2 | recorded 2.09e-2; port 2.09e-2 | none: launch history |
//! | R5 | 1, Merge, Radius | 1e-3 | recorded 1.25e-3; port 1.25e-3 | none: launch history |
//! | R5 | 1, Merge, SurfaceTemperature | 1e-3 | recorded 0.00e0; port 6.12e-1 | P5: surface temperature |
//!
//! Evidence for the causes:
//! - **P5: surface temperature.** A fragment is born at `FragmentTemperature` (at most 2,400 K, times at most 2) plus its
//!   source's surface temperature and grows at the speed of that gas (`ExpansionSystem`, mat §5.10). US reads the
//!   surface from P5's GPU grid (R3b's: under 500 K to frame 100); the port's single-point step heats it to 7e4-1e5 K
//!   during a merge, so with the port's surface the gas fragments are born at a median near 9.5e4 K, and with the
//!   recorded one under US's bound (`gas_fragments_are_born_at_their_sources_surface_temperature`). Every P5 row is
//!   nearer golden with the recorded surface (`scenes::check` asserts it); Jupiter's R3f rows pass golden with it.
//!   What P5 must deliver: `Surface.TemperatureSurface.z` into `Body::surface_readback` after each readback, the grid
//!   bodies' impact heat through `SurfaceImpactHeatSystem` (SI §5.5), and the readback's (min, max) for volatilization.
//! - **P4: tides, shedding (R3c).** US's `SurfaceFragmentationSystem` (frag §5.4) sheds 21 fragments, 5.175e22 kg (8 %
//!   of Mars), from Mars between frames 75 and 119, triggered by its deformation and tidal stress
//!   (`MaxEjectionFactor > 1.05`); the port sheds none. The first, of frame 75, is the step in Mars's mass at frame 76
//!   (3.11e21 kg, `r3c_mars_sheds_its_surface_in_the_recording`: its centre `R − r` from Mars's, its density
//!   `0.05 (M + transferredMass) / Sphere.Volume(R)`). Without it the port's Mars keeps that mass and momentum and more
//!   of it goes through the impact: 1,509 impact births against the recording's 1,365 (+10.5 %). Port and recording
//!   already part at frame 65 by 5e-4 of that frame's friction (Earth 3.9e-6 m/s): the tidal spin-up before contact
//!   (`r3c_mars_spins_up_before_contact_only_in_the_recording`) and the bodies' unrecorded orientations; fed both
//!   recorded spins, the port stays 3.2-3.6 km off in Earth's merge position (measured, not kept), so the spins are not
//!   the merge's cause. The oblique merge itself agrees until the shedding: friction was compared with the C#
//!   (`CollisionFrictionSystem.cs:155-232`) line by line, and Mars's mass, set by the off-axis overlap and transfer, is
//!   within 1e-6 of the recording's to frame 73 (4.2e-5 at 74, then the step); the own-id spread of the Earth's merge
//!   position (1.2 km) is a third of the gap. What P4 must deliver: `TidalEffectSystem`
//!   (stress), `DeformationSystem`, `SurfaceFragmentationSystem` (both jobs, with the parent's spin-down) and tidal
//!   spin-up; R3f's one shed Earth fragment (2.1e21 kg) is the same system's.
//! - **P7: volatilization.** R3d: `r3d_drain_is_mass_loss_from_the_hot_surface` (below). R3c's 1,792 volatile births
//!   from frame 120 and R5's 7 (2.3e13 kg) are the same system's.
//! - **None: own ids**: `own_ids_*`, as above. **None: launch history**: the same port run meets R3b's recording at golden
//!   (`launch_history_rows_meet_the_other_recording`). **None: frame 0**: R3a's Ceres eases from the load frames on and
//!   the recording holds neither the ease's start nor its time, so the port's ease starts at frame 1 (both end at
//!   393,921.263233 m; the core temperature is a formula of the radius).
//!
//! Everything else of §3 and §4 is inside its golden tolerance in R3a, R3b, R3c, R3e, R3f and R5: the clock (every
//! advance and substep count), before contact every quantity, the contact frame, the frame the secondary is gone, and
//! the merge of R3a, R3b, R3e and R3f.
//!
//! **R3d** is not a tight reference (golden-traces §2) and is checked qualitatively (`r3d_qualitatively`) and by the
//! cause of its drain, found in T9 (`r3d_drain_is_mass_loss_from_the_hot_surface`): from frame 155 the recorded second
//! Earth loses about 1e24 kg a frame through `MassLossSystem` (therm §5.13, P7), shown as `VolatilizationSystem`'s
//! fragments (frag §5.9, P7): four a frame of `lost / 4`, on the surface, radius-capped at `0.5 R` (so their density is
//! 1,271 kg/m³, not the floor 0.05), at 1.1 times water's thermal speed at the surface temperature. It starts when the
//! GPU grid's mean (P5) goes from 1,583.68 K to 739,761.875 K in frame 155: Earth's loss in that frame is exactly the
//! frame's four volatile fragments plus the impact fragments of frame 154. The port, fed that temperature, has no
//! `MassLossSystem` and keeps 9.16e24 kg. What P7 must deliver: `MassLossSystem` (`ComputeMassLossRateJob`'s Jeans
//! escape, blow-off and per-bucket cap; `ApplyMassLossJob`), `VolatilizationSystem` and its budget, fed by P5's surface
//! temperature.
//!
//! # The game's own self-tests (`runtime/captures/R7/selftests.csv`, 29)
//!
//! | test | here | game's threshold, measured | or waits for |
//! |---|---|---|---|
//! | AngularMomentumConstantTest | no | tol 1e-5, 1.9 % drift (the game fails it) | not a target (port guide §4); also the Solar System scene |
//! | CassiniCollisionTest | no | inline | US's Cassini end-of-mission scene (Saturn, rings, the Sun: P7) |
//! | CategorizationTest | no | inline | the Solar System scene (631 bodies, the Sun: P7) |
//! | CollisionTimeStepTest | no | inline: Earth's `SurfaceGrid.MinSurfaceTemperature` ≥ 1000 K | P5 (the surface grid) |
//! | EarthRadiusTest | `create::tests::earth_and_moon_from_the_catalog` | tol 0.01, 6371010 against 6371000 | |
//! | EarthShrinkTest | `selftests::earth_shrink_test` | inline: alive and a Planetoid | |
//! | EarthVolatilizationTest | no | inline | P7 (volatilization) |
//! | ExplosionCameraTargetTest | no | inline | P4 (explosions); the camera is the game's |
//! | ExplosionFragmentsTest | no | tol 0.01, 5.97228e24 against 5.97219e24 | P4 (explosions) |
//! | ExplosionHeatingTest | no | tol 0.1, 2934.216 against 2917.185 K | P4 (explosions, drag heating) |
//! | GasDiffusionTest | no | tol 1e-6, exact | P5 (surface flow) |
//! | HabitableZoneTest | no | tol 0.01 | P7 (the Sun) |
//! | Kepler451Test | no | inline | US's exoplanet scene (its stars: P7) |
//! | LinearMomentumConstantTest | no | tol 1e-4, rel 1.2e-9 | the Solar System scene (the Sun: P7; its 631 bodies need a loader for US's scene, which no phase plans) |
//! | LiquidDiffusionTest | no | tol 1e-6, exact | P5 (surface flow) |
//! | MaterialTransferTest | `selftests::material_transfer_test` | tol 1e-6, exact (4 materials) | |
//! | ParticleCollisionTest | no | inline | US's random-object generator (`BodyTools.CreateRandomParticle`, `CreateRandomPlanet`), in no phase |
//! | RandomSystemPresetTest | no | inline | US's random-system preset (its stars: P7) |
//! | RealTimeSolarSystemTest | no | inline | US's real-time Solar System scene (P7) |
//! | RocheLimitAnyFragmentationTest | no | inline | P4 (tides, Roche break-up; the R4 traces) |
//! | RocheLimitNoFragmentationTest | no | inline | P4 (tides) |
//! | SaturnJ2Test | no | inline | P4 (deformation, J2); the Solar System scene |
//! | SolarSystemMoonsTest | no | inline | US's major-moons scene (a loader) |
//! | SolarSystemVolatilizationTest | no | inline | P7 (volatilization; the Sun) |
//! | SunMagnitudeTest | no | tol 1e-8, 4.8300000000273933 | P7 (stars) |
//! | SunMassTest | no | tol 0.01, exact | P7 (stars) |
//! | SunRadiusTest | no | tol 0.01, 695500000 | P7 (stars) |
//! | SupernovaTypeIaTest | no | inline | P7 (stars) |
//! | WaterPlanetRadiusTest | `create::tests::water_planet_radius_self_test` | tol 1e-3, 11248365.44 against 11244832.65 | |

mod compare;
mod scene;
mod scenes;
mod selftests;
mod trace;
mod trim;

/// One golden scene: its folder in `tests/usim_data/` and its recording in the decompile's `runtime/captures/`.
pub(super) struct SceneInfo {
    pub name: &'static str,
    pub source: &'static str,
}

/// golden-traces §2: R3a to R3f, and R5's run kept whole.
pub(super) const SCENES: [SceneInfo; 7] = [
    SceneInfo { name: "R3a", source: "R3/R3_1/R3a_earth_ceres_dev" },
    SceneInfo { name: "R3b", source: "R3/R3_1/R3b_earth_moon_10kms_headon" },
    SceneInfo { name: "R3c", source: "R3/R3_2/R3c_earth_mars_45deg_9500" },
    SceneInfo { name: "R3d", source: "R3/R3_2/R3d_earth_earth_20kms" },
    SceneInfo { name: "R3e", source: "R3/R3_3/R3e_asteroid10km_30kms" },
    SceneInfo { name: "R3f", source: "R3/R3_3/R3f_jupiter_earth_60kms" },
    SceneInfo { name: "R5", source: "R5/R5_burst1/R5_earth_moon_10kms" },
];
