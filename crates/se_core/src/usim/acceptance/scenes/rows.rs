//! The golden scenes' interim rows (`mod.rs`'s table gives each one's evidence): the quantity, the surface source, the
//! bound (the measured value × 1.5, rounded up; where that reaches 1, which `trace::rel` never passes, halfway from the
//! measured value to 1, rounded up) and the cause. A later phase's births row the port makes none of (`ShedBirths`,
//! `VolatileBirths` measured exactly 1) is bound at 1 and pinned there (`check`): no bound could fail it.

use super::super::compare::Q::*;
use super::super::compare::Range::*;
use super::super::compare::What::*;
use super::super::scene::SurfaceSource::{Port, Recorded};
use super::Cause::*;
use super::Row;

pub(super) const R3A: &[Row] = &[
    // Births: golden 3e-2; recorded 3.73e-2 (id sets: median 8.29e-3, the port's own spread 4.29e-2); port 3.73e-2.
    (Births, Recorded, 5.6e-2, OwnIds),
    // BirthCurve: golden 3e-2; recorded 4.39e-2 (id sets: median 2.07e-2, the port's own spread 5.25e-2); port 4.39e-2.
    (BirthCurve, Recorded, 6.6e-2, OwnIds),
    // SolidDeathCurve: golden 3e-2; recorded 5.49e-2 (id sets: median 4.11e-2, the port's own spread 8.85e-2); port 5.49e-2.
    (SolidDeathCurve, Recorded, 8.3e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 9.21e-2 (id sets: median 9.21e-2, the port's own spread 2.01e-1); port 6.48e-1.
    (GasDeathCurve, Recorded, 1.4e-1, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 5.73e-2 (id sets: median 6.17e-2, the port's own spread 8.37e-2); port 5.73e-2.
    (SolidFragmentMass, Recorded, 8.6e-2, OwnIds),
    // GasFragments: golden 3e-2; recorded 9.89e-2 (id sets: median 6.42e-2, the port's own spread 1.87e-1); port 4.41e-1.
    (GasFragments, Recorded, 1.5e-1, OwnIds),
    // GasFragmentMass: golden 3e-2; recorded 8.28e-2 (id sets: median 9.50e-2, the port's own spread 1.47e-1); port 4.73e-1.
    (GasFragmentMass, Recorded, 1.3e-1, OwnIds),
    // MassQuantiles: golden 3e-2; recorded 6.34e-1 (id sets: median 5.85e-1, the port's own spread 7.86e-1); port 7.15e-1.
    (MassQuantiles, Recorded, 9.6e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; recorded 1.42e-1 (id sets: median 1.42e-1, the port's own spread 1.92e-1); port 3.52e-1.
    (SpeedQuantiles, Recorded, 2.2e-1, OwnIds),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.04e-1.
    (Body(0, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // Body(1, Before, Radius): golden 1e-12; recorded 3.45e-4; port 3.45e-4.
    (Body(1, Before, Radius), Recorded, 5.2e-4, Frame0),
    (Body(1, Before, Radius), Port, 5.2e-4, Frame0),
    // Body(1, Before, CoreTemperature): golden 1e-12; recorded 3.14e-4; port 3.14e-4.
    (Body(1, Before, CoreTemperature), Recorded, 4.8e-4, Frame0),
    (Body(1, Before, CoreTemperature), Port, 4.8e-4, Frame0),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 2.99e-1.
    (Body(1, Before, SurfaceTemperature), Port, 4.5e-1, P5Surface),
    // Births: golden 3e-2; port 3.731e-2 (through contact since P7b).
    (Births, Port, 5.6e-2, OwnIds),
    // BirthCurve: golden 3e-2; port 4.395e-2 (through contact since P7b).
    (BirthCurve, Port, 6.6e-2, OwnIds),
    // SolidDeathCurve: golden 3e-2; port 5.486e-2 (through contact since P7b).
    (SolidDeathCurve, Port, 8.3e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; port 6.485e-1 (through contact since P7b).
    (GasDeathCurve, Port, 9.8e-1, OwnIds),
    // SolidFragmentMass: golden 3e-2; port 5.730e-2 (through contact since P7b).
    (SolidFragmentMass, Port, 8.6e-2, OwnIds),
    // GasFragments: golden 3e-2; port 4.412e-1 (through contact since P7b).
    (GasFragments, Port, 6.7e-1, OwnIds),
    // GasFragmentMass: golden 3e-2; port 4.693e-1 (through contact since P7b).
    (GasFragmentMass, Port, 7.1e-1, OwnIds),
    // MassQuantiles: golden 3e-2; port 7.148e-1 (through contact since P7b).
    (MassQuantiles, Port, 8.58e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; port 3.520e-1 (through contact since P7b).
    (SpeedQuantiles, Port, 5.3e-1, OwnIds),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; port 9.924e-1 (through contact since P7b).
    (Body(0, Merge, SurfaceTemperature), Port, 9.962e-1, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; port 9.864e-1 (through contact since P7b).
    (Body(0, After, SurfaceTemperature), Port, 9.932e-1, P5Surface),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; port 9.996e-1 (through contact since P7b).
    (Body(1, Merge, SurfaceTemperature), Port, 9.998e-1, P5Surface),
];

pub(super) const R3B: &[Row] = &[
    // SolidDeathCurve: golden 3e-2; recorded 3.98e-2 (id sets: median 3.98e-2, the port's own spread 5.66e-2); port 3.98e-2.
    (SolidDeathCurve, Recorded, 6.0e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 8.78e-2 (id sets: median 8.78e-2, the port's own spread 1.95e-1); port 5.41e-1.
    (GasDeathCurve, Recorded, 1.4e-1, OwnIds),
    // SolidFragments: golden 3e-2; recorded 5.70e-2 (id sets: median 5.70e-2, the port's own spread 1.06e-1); port 5.70e-2.
    (SolidFragments, Recorded, 8.6e-2, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 4.46e-2 (id sets: median 4.49e-2, the port's own spread 7.75e-2); port 4.44e-2.
    (SolidFragmentMass, Recorded, 6.7e-2, OwnIds),
    // GasFragmentMass: golden 3e-2; recorded 6.08e-2 (id sets: median 6.08e-2, the port's own spread 1.12e-1); port 8.35e-2.
    (GasFragmentMass, Recorded, 9.2e-2, OwnIds),
    // MassQuantiles: golden 3e-2; recorded 4.20e-1 (id sets: median 3.05e-1, the port's own spread 4.11e-1); port 2.83e-1.
    (MassQuantiles, Recorded, 6.3e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; recorded 9.53e-2 (id sets: median 1.17e-1, the port's own spread 1.88e-1); port 1.84e-1.
    (SpeedQuantiles, Recorded, 1.5e-1, OwnIds),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 2.35e-2.
    (Body(0, Before, SurfaceTemperature), Port, 3.6e-2, P5Surface),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 7.92e-3.
    (Body(1, Before, SurfaceTemperature), Port, 1.2e-2, P5Surface),
    // SolidDeathCurve: golden 3e-2; port 3.523e-2 (through contact since P7b).
    (SolidDeathCurve, Port, 5.3e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; port 5.415e-1 (through contact since P7b).
    (GasDeathCurve, Port, 8.2e-1, OwnIds),
    // SolidFragments: golden 3e-2; port 5.836e-2 (through contact since P7b).
    (SolidFragments, Port, 8.8e-2, OwnIds),
    // SolidFragmentMass: golden 3e-2; port 4.548e-2 (through contact since P7b).
    (SolidFragmentMass, Port, 6.9e-2, OwnIds),
    // GasFragments: golden 3e-2; port 2.089e-1 (through contact since P7b).
    (GasFragments, Port, 3.2e-1, P5Surface),
    // GasFragmentMass: golden 3e-2; port 8.449e-2 (through contact since P7b).
    (GasFragmentMass, Port, 1.3e-1, OwnIds),
    // MassQuantiles: golden 3e-2; port 3.145e-1 (through contact since P7b).
    (MassQuantiles, Port, 4.8e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; port 1.902e-1 (through contact since P7b).
    (SpeedQuantiles, Port, 2.9e-1, OwnIds),
    // Momentum: golden 5e0; port 6.625e0 (through contact since P7b).
    (Momentum, Port, 10.0e0, P5Surface),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; port 9.978e-1 (through contact since P7b).
    (Body(0, Merge, SurfaceTemperature), Port, 9.989e-1, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; port 9.853e-1 (through contact since P7b).
    (Body(0, After, SurfaceTemperature), Port, 9.927e-1, P5Surface),
    // Body(1, Merge, Mass): golden 2e-2; port 2.282e-2 (through contact since P7b).
    (Body(1, Merge, Mass), Port, 3.5e-2, P5Surface),
    // Body(1, Merge, Radius): golden 1e-3; port 1.331e-3 (through contact since P7b).
    (Body(1, Merge, Radius), Port, 2.0e-3, P5Surface),
    // Body(1, Merge, Velocity): golden 2e0; port 2.137e0 (through contact since P7b).
    (Body(1, Merge, Velocity), Port, 3.3e0, P5Surface),
    // Body(1, Merge, CoreTemperature): golden 1e-3; port 1.053e-3 (through contact since P7b).
    (Body(1, Merge, CoreTemperature), Port, 1.6e-3, P5Surface),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; port 4.694e-1 (through contact since P7b).
    (Body(1, Merge, SurfaceTemperature), Port, 7.1e-1, P5Surface),
];

pub(super) const R3C: &[Row] = &[
    // SolidDeathCurve: golden 3e-2; recorded 5.776e-2 (id sets: median 5.776e-2, the port's own spread 9.747e-2); port 5.957e-2.
    (SolidDeathCurve, Recorded, 8.7e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 3.243e-1 (id sets: median 2.162e-1, the port's own spread 2.973e-1); port 6.486e-1.
    (GasDeathCurve, Recorded, 4.9e-1, OwnIds),
    // SolidFragments: golden 3e-2; recorded 7.335e-2 (id sets: median 4.890e-2, the port's own spread 1.025e-1); port 7.824e-2.
    (SolidFragments, Recorded, 1.2e-1, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 6.819e-2 (id sets: median 6.400e-2, the port's own spread 8.640e-2); port 7.082e-2.
    (SolidFragmentMass, Recorded, 1.1e-1, OwnIds),
    // GasFragments: golden 3e-2; recorded 4.027e-2 (id sets: median 4.251e-2, the port's own spread 7.048e-2); port 6.488e-2.
    (GasFragments, Recorded, 6.1e-2, OwnIds),
    // GasFragmentMass: golden 3e-2; recorded 9.006e-2 (id sets: median 6.327e-2, the port's own spread 1.294e-1); port 1.902e-1.
    (GasFragmentMass, Recorded, 1.4e-1, OwnIds),
    // MassQuantiles: golden 3e-2; recorded 1.237e-1 (id sets: median 2.111e-1, the port's own spread 4.189e-1); port 3.396e-1.
    (MassQuantiles, Recorded, 1.9e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; recorded 1.479e-1 (id sets: median 1.646e-1, the port's own spread 2.244e-1); port 1.479e-1.
    (SpeedQuantiles, Recorded, 2.3e-1, OwnIds),
    // Momentum: golden 5e0; recorded 5.184e1 (id sets: median 3.635e1, the port's own spread 7.837e1); port 8.806e1.
    (Momentum, Recorded, 7.8e1, OwnIds),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.000e0; port 3.044e-1.
    (Body(0, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // Body(0, Merge, Position): golden 1e2; recorded 1.279e2 (P7a: the atmospheric drag on the fragments in either
    // body's air, therm §5.11; without it 8.56e1).
    (Body(0, Merge, Position), Recorded, 1.92e2, OwnIds),
    // Body(0, After, Mass): golden 1e-3; recorded 3.165e-3 (id sets: median 3.875e-3, the port's own spread 5.132e-3); port 6.224e-3.
    (Body(0, After, Mass), Recorded, 4.8e-3, OwnIds),
    // Body(0, After, Radius): golden 5e-4; recorded 6.658e-4 (id sets: median 8.408e-4, the port's own spread 1.467e-3); port 1.797e-3.
    (Body(0, After, Radius), Recorded, 1.0e-3, OwnIds),
    // Body(0, After, Position): golden 2e4; recorded 6.353e4 (id sets: median 5.904e4, the port's own spread 1.126e5); port 9.445e4.
    (Body(0, After, Position), Recorded, 9.6e4, OwnIds),
    // Body(0, After, Velocity): golden 5e0; recorded 3.529e1 (id sets: median 2.775e1, the port's own spread 4.995e1); port 5.483e1.
    (Body(0, After, Velocity), Recorded, 5.3e1, OwnIds),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.000e0; port 3.173e-2.
    (Body(1, Before, SurfaceTemperature), Port, 4.8e-2, P5Surface),
    // Body(1, Merge, Mass): golden 2e-2; recorded 3.545e-2 (id sets: median 2.357e-2, the port's own spread 6.015e-2); port 2.975e-2.
    (Body(1, Merge, Mass), Recorded, 5.4e-2, OwnIds),
    // Body(1, Merge, Radius): golden 1e-3; recorded 2.760e-3 (id sets: median 1.643e-3, the port's own spread 4.399e-3); port 2.218e-3.
    (Body(1, Merge, Radius), Recorded, 4.2e-3, OwnIds),
    // Body(1, Merge, Position): golden 1e2; recorded 3.162e2 (P7a: the atmospheric drag on the fragments; without it
    // 1.245e2).
    (Body(1, Merge, Position), Recorded, 4.75e2, OwnIds),
    // Body(1, Merge, Velocity): golden 2e0; recorded 2.025e0; port 2.075e0.
    (Body(1, Merge, Velocity), Recorded, 3.1e0, OwnIds),
    // Body(1, Merge, CoreTemperature): golden 1e-3; recorded 2.275e-3 (id sets: median 1.373e-3, the port's own spread 3.645e-3); port 1.798e-3.
    (Body(1, Merge, CoreTemperature), Recorded, 3.5e-3, OwnIds),
    // Body(1, After, Mass): golden 1e-3; recorded 9.194e-2 (id sets: median 6.110e-2, the port's own spread 1.487e-1); port 7.779e-2.
    (Body(1, After, Mass), Recorded, 1.4e-1, OwnIds),
    // Body(1, After, Radius): golden 5e-4; recorded 3.381e-3 (id sets: median 2.143e-3, the port's own spread 5.517e-3); port 2.745e-3.
    (Body(1, After, Radius), Recorded, 5.1e-3, OwnIds),
    // Body(1, After, CoreTemperature): golden 1e-3; recorded 2.820e-3 (id sets: median 1.683e-3, the port's own spread 4.498e-3); port 2.296e-3.
    (Body(1, After, CoreTemperature), Recorded, 4.3e-3, OwnIds),
    // SolidDeathCurve: golden 3e-2; port 5.776e-2 (through contact since P7b).
    (SolidDeathCurve, Port, 8.7e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; port 6.486e-1 (through contact since P7b).
    (GasDeathCurve, Port, 9.8e-1, OwnIds),
    // SolidFragments: golden 3e-2; port 7.824e-2 (through contact since P7b).
    (SolidFragments, Port, 1.2e-1, OwnIds),
    // SolidFragmentMass: golden 3e-2; port 7.513e-2 (through contact since P7b).
    (SolidFragmentMass, Port, 1.2e-1, OwnIds),
    // GasFragments: golden 3e-2; port 5.817e-2 (through contact since P7b).
    (GasFragments, Port, 8.8e-2, OwnIds),
    // GasFragmentMass: golden 3e-2; port 1.960e-1 (through contact since P7b).
    (GasFragmentMass, Port, 3.0e-1, OwnIds),
    // MassQuantiles: golden 3e-2; port 3.278e-1 (through contact since P7b).
    (MassQuantiles, Port, 5.0e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; port 1.478e-1 (through contact since P7b).
    (SpeedQuantiles, Port, 2.3e-1, OwnIds),
    // Momentum: golden 5e0; port 8.629e1 (through contact since P7b).
    (Momentum, Port, 1.3e2, OwnIds),
    // VolatileBirths: golden 3e-2; port 1.000e0 (through contact since P7b).
    (VolatileBirths, Port, 1.0, P5Surface),
    // Body(0, Merge, Position): golden 1e2; port 1.254e2 (through contact since P7b).
    (Body(0, Merge, Position), Port, 1.9e2, OwnIds),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; port 9.980e-1 (through contact since P7b).
    (Body(0, Merge, SurfaceTemperature), Port, 9.990e-1, P5Surface),
    // Body(0, After, Mass): golden 1e-3; port 6.161e-3 (through contact since P7b).
    (Body(0, After, Mass), Port, 9.3e-3, OwnIds),
    // Body(0, After, Radius): golden 5e-4; port 1.778e-3 (through contact since P7b).
    (Body(0, After, Radius), Port, 2.7e-3, OwnIds),
    // Body(0, After, Position): golden 2e4; port 8.755e4 (through contact since P7b).
    (Body(0, After, Position), Port, 1.4e5, OwnIds),
    // Body(0, After, Velocity): golden 5e0; port 5.337e1 (through contact since P7b).
    (Body(0, After, Velocity), Port, 8.1e1, OwnIds),
    // Body(0, After, CoreTemperature): golden 1e-3; port 1.618e-3 (through contact since P7b).
    (Body(0, After, CoreTemperature), Port, 2.5e-3, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; port 9.972e-1 (through contact since P7b).
    (Body(0, After, SurfaceTemperature), Port, 9.986e-1, P5Surface),
    // Body(1, Merge, Velocity): golden 2e0; port 2.121e0 (through contact since P7b).
    (Body(1, Merge, Velocity), Port, 3.2e0, OwnIds),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; port 7.050e-1 (through contact since P7b).
    (Body(1, Merge, SurfaceTemperature), Port, 8.53e-1, P5Surface),
    // Body(1, After, Mass): golden 1e-3; port 1.089e-2 (through contact since P7b).
    (Body(1, After, Mass), Port, 1.7e-2, OwnIds),
    // Body(1, After, SurfaceTemperature): golden 1e-3; port 2.026e-2 (through contact since P7b).
    (Body(1, After, SurfaceTemperature), Port, 3.1e-2, P5Surface),
];

pub(super) const R3E: &[Row] = &[
    // SolidDeathCurve: golden 3e-2; recorded 3.80e-2 (id sets: median 7.28e-2, the port's own spread 1.24e-1); port 3.80e-2.
    (SolidDeathCurve, Recorded, 5.7e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 7.06e-2 (id sets: median 7.06e-2, the port's own spread 9.68e-2); port 6.67e-2.
    (GasDeathCurve, Recorded, 1.1e-1, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 4.02e-2 (id sets: median 4.02e-2, the port's own spread 7.40e-2); port 4.02e-2.
    (SolidFragmentMass, Recorded, 6.1e-2, OwnIds),
    // GasFragments: golden 3e-2; recorded 7.22e-2 (id sets: median 6.67e-2, the port's own spread 7.89e-2); port 8.06e-2.
    (GasFragments, Recorded, 1.1e-1, OwnIds),
    // GasFragmentMass: golden 3e-2; recorded 4.88e-2 (id sets: median 7.43e-2, the port's own spread 1.03e-1); port 4.86e-2.
    (GasFragmentMass, Recorded, 7.4e-2, OwnIds),
    // MassQuantiles: golden 3e-2; recorded 5.08e-1 (id sets: median 5.22e-1, the port's own spread 6.86e-1); port 5.80e-1.
    (MassQuantiles, Recorded, 7.7e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; recorded 1.29e-1 (id sets: median 1.43e-1, the port's own spread 2.21e-1); port 1.29e-1.
    (SpeedQuantiles, Recorded, 2.0e-1, OwnIds),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.04e-1.
    (Body(0, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // SolidDeathCurve: golden 3e-2; port 3.797e-2 (through contact since P7b).
    (SolidDeathCurve, Port, 5.7e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; port 6.667e-2 (through contact since P7b).
    (GasDeathCurve, Port, 1.1e-1, OwnIds),
    // SolidFragmentMass: golden 3e-2; port 4.019e-2 (through contact since P7b).
    (SolidFragmentMass, Port, 6.1e-2, OwnIds),
    // GasFragments: golden 3e-2; port 8.056e-2 (through contact since P7b).
    (GasFragments, Port, 1.3e-1, OwnIds),
    // GasFragmentMass: golden 3e-2; port 4.859e-2 (through contact since P7b).
    (GasFragmentMass, Port, 7.3e-2, OwnIds),
    // MassQuantiles: golden 3e-2; port 5.803e-1 (through contact since P7b).
    (MassQuantiles, Port, 8.8e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; port 1.286e-1 (through contact since P7b).
    (SpeedQuantiles, Port, 2.0e-1, OwnIds),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; port 3.043e-1 (through contact since P7b).
    (Body(0, Merge, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; port 3.032e-1 (through contact since P7b).
    (Body(0, After, SurfaceTemperature), Port, 4.6e-1, P5Surface),
];

// R6b (P7a): R3e's scene recorded again, after the R6a test (other ids, a starting surface of 287 and 225.7 K).
pub(super) const R6B: &[Row] = &[
    // SolidDeathCurve: golden 3e-2; recorded 7.264e-2.
    (SolidDeathCurve, Recorded, 1.09e-1, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 7.759e-2.
    (GasDeathCurve, Recorded, 1.17e-1, OwnIds),
    // SolidFragments: golden 3e-2; recorded 4.734e-2.
    (SolidFragments, Recorded, 7.2e-2, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 5.669e-2.
    (SolidFragmentMass, Recorded, 8.6e-2, OwnIds),
    // GasFragments: golden 3e-2; recorded 5.793e-2.
    (GasFragments, Recorded, 8.7e-2, OwnIds),
    // GasFragmentMass: golden 3e-2; recorded 6.878e-2.
    (GasFragmentMass, Recorded, 1.04e-1, OwnIds),
    // MassQuantiles: golden 3e-2; recorded 5.312e-1.
    (MassQuantiles, Recorded, 8.0e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; recorded 1.127e-1.
    (SpeedQuantiles, Recorded, 1.7e-1, OwnIds),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.000e0; port 3.184e-1.
    (Body(0, Before, SurfaceTemperature), Port, 4.8e-1, P5Surface),
    // SolidDeathCurve: golden 3e-2; port 7.264e-2 (through contact since P7b).
    (SolidDeathCurve, Port, 1.1e-1, OwnIds),
    // GasDeathCurve: golden 3e-2; port 7.759e-2 (through contact since P7b).
    (GasDeathCurve, Port, 1.2e-1, OwnIds),
    // SolidFragments: golden 3e-2; port 4.734e-2 (through contact since P7b).
    (SolidFragments, Port, 7.2e-2, OwnIds),
    // SolidFragmentMass: golden 3e-2; port 5.669e-2 (through contact since P7b).
    (SolidFragmentMass, Port, 8.6e-2, OwnIds),
    // GasFragments: golden 3e-2; port 5.793e-2 (through contact since P7b).
    (GasFragments, Port, 8.7e-2, OwnIds),
    // GasFragmentMass: golden 3e-2; port 6.878e-2 (through contact since P7b).
    (GasFragmentMass, Port, 1.1e-1, OwnIds),
    // MassQuantiles: golden 3e-2; port 6.310e-1 (through contact since P7b).
    (MassQuantiles, Port, 9.5e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; port 1.123e-1 (through contact since P7b).
    (SpeedQuantiles, Port, 1.7e-1, OwnIds),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; port 2.129e-2 (through contact since P7b).
    (Body(0, Merge, SurfaceTemperature), Port, 3.2e-2, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; port 2.145e-2 (through contact since P7b).
    (Body(0, After, SurfaceTemperature), Port, 3.3e-2, P5Surface),
];

pub(super) const R3F: &[Row] = &[
    // GasDeathCurve: golden 3e-2; recorded 5.37e-2 (id sets: median 5.18e-2, the port's own spread 6.61e-2); port 5.34e-1.
    (GasDeathCurve, Recorded, 8.1e-2, OwnIds),
    // GasFragmentMass: golden 3e-2; recorded 3.74e-2 (id sets: median 3.74e-2, the port's own spread 5.01e-2); port 4.98e-1.
    (GasFragmentMass, Recorded, 5.7e-2, OwnIds),
    // MassQuantiles: golden 3e-2; recorded 2.08e-1 (id sets: median 2.54e-1, the port's own spread 3.05e-1); port 3.06e-1.
    (MassQuantiles, Recorded, 3.2e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; recorded 2.00e-1 (id sets: median 1.36e-1, the port's own spread 1.86e-1); port 3.53e-1.
    (SpeedQuantiles, Recorded, 3.0e-1, OwnIds),
    // Momentum: golden 5 m/s; recorded 9.23e0 (id sets: median 7.91e0, the port's own spread 8.39e0); port 2.11e1.
    (Momentum, Recorded, 1.4e1, OwnIds),
    // ShedBirths: golden 3e-2; recorded 1.00e0; port 1.00e0.
    (ShedBirths, Recorded, 1.0, ShedDraws),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.18e-1.
    (Body(1, Before, SurfaceTemperature), Port, 4.8e-1, P5Surface),
    // GasDeathCurve: golden 3e-2; port 5.689e-1 (through contact since P7b).
    (GasDeathCurve, Port, 8.6e-1, OwnIds),
    // GasFragments: golden 3e-2; port 5.723e-1 (through contact since P7b).
    (GasFragments, Port, 8.6e-1, P5Surface),
    // GasFragmentMass: golden 3e-2; port 5.095e-1 (through contact since P7b).
    (GasFragmentMass, Port, 7.7e-1, OwnIds),
    // MassQuantiles: golden 3e-2; port 3.094e-1 (through contact since P7b).
    (MassQuantiles, Port, 4.7e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; port 3.529e-1 (through contact since P7b).
    (SpeedQuantiles, Port, 5.3e-1, OwnIds),
    // Momentum: golden 5e0; port 2.170e1 (through contact since P7b).
    (Momentum, Port, 3.3e1, OwnIds),
    // ShedBirths: golden 3e-2; port 1.000e0 (through contact since P7b).
    (ShedBirths, Port, 1.0, ShedDraws),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; port 9.996e-1 (through contact since P7b).
    (Body(0, Merge, SurfaceTemperature), Port, 9.998e-1, P5Surface),
    // Body(0, After, Mass): golden 1e-3; port 1.780e-3 (through contact since P7b).
    (Body(0, After, Mass), Port, 2.7e-3, P5Surface),
    // Body(0, After, Position): golden 2e4; port 1.095e5 (through contact since P7b).
    (Body(0, After, Position), Port, 1.7e5, P5Surface),
    // Body(0, After, Velocity): golden 5e0; port 3.396e1 (through contact since P7b).
    (Body(0, After, Velocity), Port, 5.1e1, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; port 9.884e-1 (through contact since P7b).
    (Body(0, After, SurfaceTemperature), Port, 9.942e-1, P5Surface),
    // Body(1, Merge, Position): golden 1e2; port 1.055e2 (through contact since P7b).
    (Body(1, Merge, Position), Port, 1.6e2, P5Surface),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; port 9.989e-1 (through contact since P7b).
    (Body(1, Merge, SurfaceTemperature), Port, 9.995e-1, P5Surface),
];

pub(super) const R5: &[Row] = &[
    // SolidDeathCurve: golden 3e-2; recorded 5.34e-2 (id sets: median 5.34e-2, the port's own spread 5.66e-2); port 5.34e-2.
    (SolidDeathCurve, Recorded, 8.1e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; recorded 8.90e-2 (id sets: median 9.42e-2, the port's own spread 1.78e-1); port 5.24e-1.
    (GasDeathCurve, Recorded, 1.4e-1, OwnIds),
    // SolidFragments: golden 3e-2; recorded 5.99e-2 (id sets: median 4.77e-2, the port's own spread 1.06e-1); port 5.99e-2.
    (SolidFragments, Recorded, 9.0e-2, OwnIds),
    // SolidFragmentMass: golden 3e-2; recorded 4.56e-2 (id sets: median 4.16e-2, the port's own spread 7.75e-2); port 4.56e-2.
    (SolidFragmentMass, Recorded, 6.9e-2, OwnIds),
    // GasFragments: golden 3e-2; recorded 6.90e-2 (id sets: median 7.54e-2, the port's own spread 1.32e-1); port 2.44e-1.
    (GasFragments, Recorded, 1.1e-1, OwnIds),
    // GasFragmentMass: golden 3e-2; recorded 7.76e-2 (id sets: median 1.04e-1, the port's own spread 1.12e-1); port 1.43e-1.
    (GasFragmentMass, Recorded, 1.2e-1, OwnIds),
    // MassQuantiles: golden 3e-2; recorded 2.01e-1 (id sets: median 2.42e-1, the port's own spread 4.09e-1); port 3.82e-1.
    (MassQuantiles, Recorded, 3.1e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; recorded 7.59e-2 (id sets: median 1.24e-1, the port's own spread 1.88e-1); port 1.96e-1.
    (SpeedQuantiles, Recorded, 1.2e-1, OwnIds),
    // VolatileBirths: golden 3e-2; recorded 1.00e0 (US's 7 at frame 75, 2.3e13 kg, the port's none: the grid's
    // `ElevationRange`, below).
    (VolatileBirths, Recorded, 1.0, P7Volatiles),
    // Body(0, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 3.04e-1.
    (Body(0, Before, SurfaceTemperature), Port, 4.6e-1, P5Surface),
    // Body(1, Before, SurfaceTemperature): golden 1e-4; recorded 0.00e0; port 7.07e-3.
    (Body(1, Before, SurfaceTemperature), Port, 1.1e-2, P5Surface),
    // Body(1, Merge, Mass): golden 2e-2; recorded 2.09e-2; port 2.09e-2.
    (Body(1, Merge, Mass), Recorded, 3.2e-2, LaunchHistory),
    // Body(1, Merge, Radius): golden 1e-3; recorded 1.25e-3; port 1.25e-3.
    (Body(1, Merge, Radius), Recorded, 1.9e-3, LaunchHistory),
    // SolidDeathCurve: golden 3e-2; port 5.117e-2 (through contact since P7b).
    (SolidDeathCurve, Port, 7.7e-2, OwnIds),
    // GasDeathCurve: golden 3e-2; port 5.236e-1 (through contact since P7b).
    (GasDeathCurve, Port, 7.9e-1, OwnIds),
    // SolidFragments: golden 3e-2; port 5.586e-2 (through contact since P7b).
    (SolidFragments, Port, 8.4e-2, OwnIds),
    // SolidFragmentMass: golden 3e-2; port 4.555e-2 (through contact since P7b).
    (SolidFragmentMass, Port, 6.9e-2, OwnIds),
    // GasFragments: golden 3e-2; port 2.457e-1 (through contact since P7b).
    (GasFragments, Port, 3.7e-1, OwnIds),
    // GasFragmentMass: golden 3e-2; port 1.444e-1 (through contact since P7b).
    (GasFragmentMass, Port, 2.2e-1, OwnIds),
    // MassQuantiles: golden 3e-2; port 3.944e-1 (through contact since P7b).
    (MassQuantiles, Port, 6.0e-1, OwnIds),
    // SpeedQuantiles: golden 3e-2; port 1.992e-1 (through contact since P7b).
    (SpeedQuantiles, Port, 3.0e-1, OwnIds),
    // VolatileBirths: golden 3e-2; port 1.000e0 (through contact since P7b).
    (VolatileBirths, Port, 1.0, P7Volatiles),
    // Body(0, Merge, SurfaceTemperature): golden 1e-3; port 9.978e-1 (through contact since P7b).
    (Body(0, Merge, SurfaceTemperature), Port, 9.989e-1, P5Surface),
    // Body(0, After, SurfaceTemperature): golden 1e-3; port 9.852e-1 (through contact since P7b).
    (Body(0, After, SurfaceTemperature), Port, 9.926e-1, P5Surface),
    // Body(1, Merge, SurfaceTemperature): golden 1e-3; port 6.115e-1 (through contact since P7b).
    (Body(1, Merge, SurfaceTemperature), Port, 9.2e-1, P5Surface),
];

// R8 (P7c): a 1 Msun black hole among the 1,429 pieces of an Earth that broke up while loading, 400 frames. Every
// quantity at golden in both surface sources (`mod.rs`'s table): no interim bound.
pub(super) const R8: &[Row] = &[];
