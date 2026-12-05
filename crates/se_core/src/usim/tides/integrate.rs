//! tidal §5.4: `DeformationJob`: the viscous, volume-keeping step of the deformation tensor.

use glam::DMat3;

use super::equations::free_fall_time;
use super::DeformationState;
use crate::usim::collide::equations::sqr;
use crate::usim::config::{math_max, math_min};
use crate::usim::maths::{lerp, max_norm, smoothstep, symmetric, trace};

/// `DeformationJob.maxStableDeltaFactor`.
const MAX_STABLE_DELTA_FACTOR: f64 = 1.0;
/// `DeformationJob.dampingFactor`.
const DAMPING_FACTOR: f64 = 20.0;

/// tidal §5.4: `DeformationJob.Execute` (`DeformationSystem.cs:918-935`) with `Delta = SimulationConfig.DesiredDelta`:
/// a damped oscillator when the frame is short (`SC` 0), the steady shape with the rate zeroed when it is too long
/// (`SC` 1), a blend between.
// quirk kept (port guide §6.2): the trace correction `λ` can only push the trace up, never down.
pub(super) fn deformation_job(def: &mut DeformationState, radius: f64, density: f64, viscosity: f64, g: f64, delta: f64) {
    let tff = free_fall_time(density, g);
    let tacc = 1.0 / max_norm(&def.deformation_acceleration).sqrt();
    let tmax = MAX_STABLE_DELTA_FACTOR * math_min(tff, tacc);
    def.stability_criterion = smoothstep(0.5 * tmax, tmax, delta);
    let h = math_min(delta, tmax);
    let mut gamma = DAMPING_FACTOR * viscosity / (density * radius.powf(2.0));
    gamma = math_min(gamma, 0.5 / h);
    let a = symmetric(&(def.deformation_acceleration - def.deformation_rate * gamma));
    let rate_trial = def.deformation_rate + a * h;
    let tr = trace(&(def.deformation + rate_trial * h));
    let lambda = math_max((1.0 - tr / 3.0) / sqr(h), 0.0);
    let k = 1.0 - def.stability_criterion;
    def.deformation_rate = (def.deformation_rate + (a + DMat3::IDENTITY * lambda) * h) * k;
    def.deformation = lerp(&def.steady_state_deformation, &(def.deformation + def.deformation_rate * h), k);
}
