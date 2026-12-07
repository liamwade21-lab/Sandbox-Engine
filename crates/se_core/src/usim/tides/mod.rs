//! Tides, the deformation tensor, tidal locking and heating (port guide §4 steps 11 and 12; the decompile's
//! `tidal-rotation-deformation.md`, "tidal").
//!
//! Every celestial carries a deformation tensor `F` (`DeformationState`, body frame, identity = a sphere) that
//! `deformation_system` integrates each frame from self-gravity, the tidal tensor (`tidal_effect_system`, world frame)
//! and the centrifugal tensor of the spin. The antisymmetric part of its acceleration is the torque that despins and
//! locks a body (`AngularAcceleration.Forces`, used one frame late by the orientation integrator, `spin`); an
//! eigenvalue of `F` past 1.499 or below 0.501 orders total fragmentation (the Roche and spin break-up, frag §5.5).
//! `tidal_locking_system` and `deformation_heating_system` take over, by the stability criterion, when a frame is too
//! long to resolve the deformation. Surface shedding, the other Roche and spin break-up, is `shedding`.
//!
//! Files by the spec's sub-steps: `equations` (`DOTS/Equations.cs`, §5.2, §5.8, §5.9's formulas), `tensor` (§5.1),
//! `deformation` (the system; §5.3, §5.7), `integrate` (§5.4), `shape` (§5.5, §5.6), `locking` (§5.8), `heating` (§5.9).
//!
//! **Matrix conventions** (tidal §3): Unity's `double3x3` is column-major, as glam's `DMat3` is: Unity's `m[i][j]`
//! (column i, row j) is `m.col(i)[j]`. `usim::maths` holds the products in Unity's order.
//!
//! **What a drawn body needs** (the game draws it: `throw/frames.rs` `stretch`): `DeformationState::eigenvalues` (f32, ascending, the semi-axes over the
//! body's radius) and `eigenvectors` (f32, row k the unit axis of `eigenvalues[k]`, in the body frame), so the shape in
//! the world frame is `R Eᵀ diag(λ) E` with `R` the body's `Rotation` (`float3x3(q)`, body to world). Both are zero
//! until the body's first `DeformationSystem` frame (US's starting value).
//!
//! `SmoothObliquitySystem` (tidal §5.10) has no work here: it acts only on the UI's smoothed spin and obliquity edits
//! (`Body.smoothSpinRate`, `smoothObliquity`), which this port has none of (`BodyEdit`).

mod deformation;
mod equations;
mod heating;
mod integrate;
mod locking;
mod shape;
mod tensor;
#[cfg(test)]
mod tests;

use glam::{DMat3, Mat3, Vec3};

use crate::usim::maths::{inner_product, inverse, mul};

pub(crate) use equations::{cohesion_threshold, free_fall_time, spin_only_steady_state};
pub(crate) use deformation::deformation_system;
pub(crate) use heating::deformation_heating_system;
pub(crate) use locking::tidal_locking_system;
pub(crate) use tensor::tidal_effect_system;
#[cfg(test)]
pub(crate) use tensor::tidal_tensor;

/// `TidalEffects` (tidal §3; port guide §3.2): every non-fragment body has one (`EntityTypeFactory.nbodyComponents`);
/// only attractors' `stress` is updated, and only bodies with `DeformationState` get `heating`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TidalEffects {
    /// 1/s², world frame: the sum of every other attractor's tidal tensor (§5.1).
    pub stress: DMat3,
    /// m; never written in the live game (tidal §5.11).
    pub roche_lobe_radius: f64,
    /// W (§5.9). The temperature system turns it into `TidalPower`, which reaches only the GPU surface grid and the UI.
    pub heating: f64,
}

impl Default for TidalEffects {
    /// The hand-off's `Stress = zero, RocheLobeRadius = 0, Heating = 0` (`Body.cs:3221-3226`).
    fn default() -> Self {
        TidalEffects { stress: DMat3::ZERO, roche_lobe_radius: 0.0, heating: 0.0 }
    }
}

/// `DeformationState` (tidal §3; port guide §3.2): the shape tensor and its rate, body frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeformationState {
    /// `F`, dimensionless, body frame; identity = a sphere.
    pub deformation: DMat3,
    pub steady_state_deformation: DMat3,
    /// 1/s.
    pub deformation_rate: DMat3,
    /// 1/s².
    pub deformation_acceleration: DMat3,
    /// `SC` in [0, 1]: 0 = the deformation is resolved, 1 = the frame is too long (§5.4).
    pub stability_criterion: f64,
    /// Degrees, display only (§5.5).
    pub lag_angle: f64,
    /// f32; row k is the unit eigenvector of `eigenvalues[k]` (§5.5).
    pub eigenvectors: Mat3,
    /// f32, ascending, after the clamp (§5.5).
    pub eigenvalues: Vec3,
}

impl DeformationState {
    /// The ECS hand-off (`Body.cs:3227-3233`): `Deformation = Celestial.Deformation`, every other field zero.
    pub fn new(deformation: DMat3) -> DeformationState {
        DeformationState {
            deformation,
            steady_state_deformation: DMat3::ZERO,
            deformation_rate: DMat3::ZERO,
            deformation_acceleration: DMat3::ZERO,
            stability_criterion: 0.0,
            lag_angle: 0.0,
            eigenvectors: Mat3::ZERO,
            eigenvalues: Vec3::ZERO,
        }
    }

    /// tidal §3: `InertiaTensor = I <F, F> - F F`, a dimensionless shape tensor (a sphere's is `2I`).
    pub fn inertia_tensor(&self) -> DMat3 {
        let f = &self.deformation;
        DMat3::IDENTITY * inner_product(f, f) - mul(f, f)
    }

    /// tidal §3: `InertiaTensorRate = I 2 <dF, F> - dF F - F dF`.
    pub fn inertia_tensor_rate(&self) -> DMat3 {
        let (f, r) = (&self.deformation, &self.deformation_rate);
        DMat3::IDENTITY * 2.0 * inner_product(r, f) - mul(r, f) - mul(f, r)
    }

    /// tidal §3: `VelocityGradient = dF F⁻¹`.
    pub fn velocity_gradient(&self) -> DMat3 {
        mul(&self.deformation_rate, &inverse(&self.deformation))
    }
}

impl Default for DeformationState {
    /// A new body's: `Celestial.Deformation` starts as the identity (`Celestial.cs:128`).
    fn default() -> Self {
        DeformationState::new(DMat3::IDENTITY)
    }
}
