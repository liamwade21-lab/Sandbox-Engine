//! tidal §5.5, §5.6: `EigenvectorsJob` (the eigenvalue clamp, the Roche and spin break-up trigger, and the shape's axes)
//! and `ComputeJ2Job` (J2 from the shape).

use glam::{DVec3, Quat};

use super::equations::MAX_DEFORMATION;
use super::DeformationState;
use crate::usim::collide::equations::normalize;
use crate::usim::config::{math_max, math_min};
use crate::usim::gravity::{Attractor, SimulatedMode};
use crate::usim::maths::{
    clamp3, cmax, cmin, diagonal, diagonal_matrix, eigen_decomposition, mul, mul_f32, narrow, row, transpose,
};
use crate::usim::spin::math_s_rotate;

/// Which limit of the clamp a shape passed (§5.5): an eigenvalue above `1.5 - 0.001`, or below `0.5 + 0.001`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Clamp {
    pub stretched: bool,
    pub squashed: bool,
}

/// Unity's `math.min(double3, double3.zero)`, per component.
fn min_zero(v: DVec3) -> DVec3 {
    DVec3::new(math_min(v.x, 0.0), math_min(v.y, 0.0), math_min(v.z, 0.0))
}

/// tidal §5.5: `EigenvectorsJob.Execute` (`DeformationSystem.cs:1262-1297`): the eigen-decomposition of `F`; an
/// eigenvalue past 1.499 or below 0.501 is clamped to [0.5, 1.5] (with the rate's diagonal kept only where negative)
/// and the clamp is returned, which orders total fragmentation; the axes and values are stored in f32; with a resolved
/// deformation (`SC` 0) and an orbital parent with a place, the lag angle of the longest axis.
pub(super) fn eigenvectors_job(def: &mut DeformationState, position: DVec3, rotation: Quat, parent_position: Option<DVec3>) -> Option<Clamp> {
    let (q, mut d) = eigen_decomposition(&def.deformation);
    let hi = 1.0 + MAX_DEFORMATION;
    let lo = 1.0 - MAX_DEFORMATION;
    let clamp = Clamp { stretched: cmax(d) > hi - 0.001, squashed: cmin(d) < lo + 0.001 };
    let clamped = clamp.stretched || clamp.squashed;
    if clamped {
        // `math.clamp(D, new float3(lo), new float3(hi))`.
        d = clamp3(d, lo as f32 as f64, hi as f32 as f64);
        def.deformation = mul(&mul(&transpose(&q), &diagonal_matrix(d)), &q);
        def.deformation_rate = diagonal_matrix(min_zero(diagonal(&def.deformation_rate)));
    }
    def.eigenvectors = narrow(&q);
    def.eigenvalues = d.as_vec3();
    if def.stability_criterion == 0.0
        && let Some(parent) = parent_position
    {
        let x = normalize(math_s_rotate(rotation, row(&q, 2)));
        let y = normalize(parent - position);
        let angle = math_max(-1.0, math_min(1.0, x.dot(y))).acos() * 57.295780181884766;
        def.lag_angle = if angle > 90.0 { 180.0 - angle } else { angle };
    }
    clamped.then_some(clamp)
}

/// tidal §5.6: `ComputeJ2Job.Execute` (`DeformationSystem.cs:1609-1623`): with J2 on and simulated, J2 from the shape's
/// inertia in its principal frame (all f32), clamped to ±1; with J2 off, 0; a custom J2 is kept.
// quirk kept (port guide §6.2): J2 is f32 and clamped to ±1.
pub(super) fn compute_j2(attractor: &mut Attractor, def: &DeformationState, mass: f64, radius: f64, moment_of_inertia: f64) {
    if attractor.use_j2 && attractor.j2_mode == SimulatedMode::Simulated {
        let e = def.eigenvectors;
        let ip = mul_f32(&mul_f32(&e, &narrow(&def.inertia_tensor())), &e.transpose());
        let k = moment_of_inertia / (mass * radius * radius);
        let j2 = 0.5 * k * (ip.x_axis.x - 0.5 * (ip.y_axis.y + ip.z_axis.z)) as f64;
        attractor.j2value = math_max(-1.0, math_min(1.0, j2));
    } else if !attractor.use_j2 {
        attractor.j2value = 0.0;
    }
}
