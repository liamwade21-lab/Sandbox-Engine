//! tidal §5.2-§5.7: `DeformationSystem`, its five jobs chained (`DeformationSystem.cs:1896-1916`): stabilize (§5.7),
//! force, torque and precession (§5.3, here), the integration (§5.4, `integrate`) when time advanced, the eigenvalue
//! clamp that orders total fragmentation (§5.5, `shape`) and J2 from the shape (§5.6, `shape`).

use glam::{DMat3, DVec3, Quat};

use super::equations::{
    centrifugal_force_tensor, cohesion_threshold, self_gravity_function, spin_only_steady_state, steady_state_deformation,
    MAX_DEFORMATION,
};
use super::integrate::deformation_job;
use super::shape::{compute_j2, eigenvectors_job, Clamp};
use super::DeformationState;
use crate::usim::body::Tags;
use crate::usim::config::{FragmentationFlags, G_LITERAL};
use crate::usim::fragment::TotalFragmentation;
use crate::usim::maths::{anti_symmetric, axial_vector, float3x3_from_quat, inverse, max_norm, mul, mul_vec, transpose, widen};
use crate::usim::report::ReportEvent;
use crate::usim::spin::{math_s_rotate, quat_inverse, AngularAcceleration};
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// `ComputeForceJob`'s constants (`DeformationSystem.cs:1928-1935`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ForceJob {
    /// `SimulationConfig.G`, or `6.6740831E-11` when it is 0.
    pub g: f64,
    /// `(double)SimulationConfig.TidalLockingMultiplier` (an f32 field).
    pub locking_mult: f64,
    /// `EnableSimGravity ? 1 : 0`.
    pub self_gravity_mult: f64,
    /// `EnableNBodyGravity ? 1 : 0`.
    pub tidal_mult: f64,
}

/// What `ComputeForceJob` reads of one body besides its `DeformationState`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ForceInput {
    pub mass: f64,
    pub radius: f64,
    pub density: f64,
    pub rotation: Quat,
    /// rad/s, body frame.
    pub spin: DVec3,
    pub cohesion: f64,
    /// `TidalEffects.Stress`, world frame.
    pub stress: DMat3,
    /// Has `LockDeformation`.
    pub locked: bool,
}

/// tidal §5.3: `ComputeForceJob.ThresholdAcceleration`: below 1e-30 (in |a|²) an acceleration is zero; NaN passes.
fn threshold(a: DVec3) -> DVec3 {
    if !(a.length_squared() < 1E-30) { a } else { DVec3::ZERO }
}

/// tidal §5.3: `ComputeForceJob.Execute` (`DeformationSystem.cs:533-569`): the steady shape under tides and spin, the
/// deformation acceleration `F (self-gravity + external)`, and the body's `AngularAcceleration` (torque and precession),
/// which the orientation integrator adds on the next frame's first substep.
// quirk kept (port guide §6.2): the torque is used directly as an angular acceleration (no inertia).
pub(super) fn compute_force(job: &ForceJob, def: &mut DeformationState, b: &ForceInput) -> AngularAcceleration {
    let f = def.deformation;
    // `((-1.333.. * SGM) * (π ρ G)) * F`, then `* f(F)`: two roundings per element, in that order.
    let s = -1.3333333730697632 * job.self_gravity_mult * (3.1415927410125732 * b.density * job.g);
    let self_gravity = f * s * self_gravity_function(&f);
    let rinv = widen(&float3x3_from_quat(quat_inverse(b.rotation)));
    let tidal = mul(&mul(&rinv, &(b.stress * job.tidal_mult)), &transpose(&rinv));
    let mut external = tidal + centrifugal_force_tensor(b.spin);
    def.steady_state_deformation =
        steady_state_deformation(&external, b.cohesion, b.mass, b.radius, b.density, job.g, 10, MAX_DEFORMATION);
    if cohesion_threshold(b.cohesion, b.mass, b.radius) > max_norm(&external) {
        external = DMat3::ZERO;
    }
    def.deformation_acceleration = mul(&def.deformation, &(self_gravity + external));
    let acc = axial_vector(&anti_symmetric(&def.deformation_acceleration));
    let forces = if b.locked { DVec3::ZERO } else { threshold(acc) * job.locking_mult };
    let r = widen(&float3x3_from_quat(b.rotation));
    let iw = mul(&mul(&r, &def.inertia_tensor()), &transpose(&r));
    let ww = math_s_rotate(b.rotation, b.spin);
    let acc2 = -mul_vec(&inverse(&iw), ww.cross(mul_vec(&iw, ww)));
    let precession = math_s_rotate(quat_inverse(b.rotation), threshold(acc2));
    AngularAcceleration { precession, forces }
}

/// tidal §5.7: `StabilizeDeformationJob.Execute` (`DeformationSystem.cs:164-173`): the spin-only steady shape (50
/// iterations), at rest. It consumes `StabilizeDeformation` (the caller removes the tag; `RequestRemovalSystem`'s
/// removal of the disabled component at the frame's end changes nothing more).
pub(super) fn stabilize(def: &mut DeformationState, spin: DVec3, cohesion: f64, mass: f64, radius: f64, density: f64, g: f64) {
    def.steady_state_deformation = spin_only_steady_state(spin, cohesion, mass, radius, density, g);
    def.deformation = def.steady_state_deformation;
    def.deformation_rate = DMat3::ZERO;
    def.deformation_acceleration = DMat3::ZERO;
}

/// tidal §5.2-§5.7: `DeformationSystem.OnUpdate` (`DeformationSystem.cs:1896-1916`), with `EnableDeformation`. Each job
/// reads only its own body (the eigen job also its orbital parent's place, which nothing here moves), so running the
/// five jobs body by body in rising index order is the chain US runs job by job. The clamp's `TotalFragmentation` goes
/// to the end-of-frame buffer (`EndSimulationEntityCommandBufferSystem`), so the break-up happens in the next frame's
/// `FragmentationGroup` (frag §4).
pub(crate) fn deformation_system(w: &mut UsWorld) {
    if !w.config.enable_deformation {
        return;
    }
    // `ConstructJobs` (`:1918-1948`): every job's G falls back to the literal when the config's is 0.
    let g = if w.config.g != 0.0 { w.config.g } else { G_LITERAL };
    let job = ForceJob {
        g,
        locking_mult: w.config.tidal_locking_multiplier as f64,
        self_gravity_mult: if w.config.enable_sim_gravity { 1.0 } else { 0.0 },
        tidal_mult: if w.config.enable_n_body_gravity { 1.0 } else { 0.0 },
    };
    let advance = w.state.advance_time;
    let delta = w.config.desired_delta;
    // `:1903-1904`.
    let enable_total = w.config.enable_fragmentation
        && w.config.fragmentation_flags.contains(FragmentationFlags::TOTAL)
        && advance > 0.0;
    let mut clamped: Vec<(crate::usim::ids::BodyId, Clamp)> = Vec::new();
    for id in w.live_ids() {
        // `PositionLookup.TryGetComponent(orbit.orbitalParent)`.
        let parent_position = w
            .live_body(id)
            .and_then(|b| b.orbital_info.orbital_parent)
            .and_then(|p| w.live_body(p))
            .map(|p| p.position.value);
        let Some(b) = w.body_mut(id) else { continue };
        let Some(def) = b.deformation_state.as_deref_mut() else { continue };
        let simulated = b.n_body_member.is_some();
        let black_hole = b.tags.contains(Tags::BLACK_HOLE);
        let fragmenting = b.total_fragmentation.is_some();
        let (mass, radius, density) = (b.mass.value, b.radius.value, b.density.value);
        if let Some(c) = b.constitution.filter(|_| simulated) {
            // `StabilizeDeformationJob`: `StabilizeDeformation` enabled.
            if b.tags.contains(Tags::STABILIZE_DEFORMATION) {
                stabilize(def, b.angular_velocity.value, c.cohesion, mass, radius, density, g);
                b.tags.remove(Tags::STABILIZE_DEFORMATION);
            }
            if let Some(t) = b.tidal_effects.filter(|_| !black_hole) {
                // `ComputeForceJob`: none `BlackHole`.
                let input = ForceInput {
                    mass,
                    radius,
                    density,
                    rotation: b.rotation.value,
                    spin: b.angular_velocity.value,
                    cohesion: c.cohesion,
                    stress: t.stress,
                    locked: b.tags.contains(Tags::LOCK_DEFORMATION),
                };
                b.angular_acceleration = compute_force(&job, def, &input);
                // `DeformationJob` only when time advanced; none `LockDeformation`, `TotalFragmentation`.
                if advance > 0.0 && !b.tags.contains(Tags::LOCK_DEFORMATION) && !fragmenting {
                    deformation_job(def, radius, density, c.viscosity, g, delta);
                }
            }
        }
        // `EigenvectorsJob`: every body with a `DeformationState` (locked and fragmenting ones too).
        if let Some(clamp) = eigenvectors_job(def, b.position.value, b.rotation.value, parent_position) {
            clamped.push((id, clamp));
        }
        // `ComputeJ2Job`: none `TotalFragmentation`, `BlackHole`.
        if simulated && !black_hole && !fragmenting {
            let moment_of_inertia = b.composition.moment_of_inertia;
            if let Some(a) = b.attractor.as_mut() {
                compute_j2(a, def, mass, radius, moment_of_inertia);
            }
        }
    }
    for (id, clamp) in clamped {
        w.report.push(ReportEvent::DeformationClamped { id, stretched: clamp.stretched, squashed: clamp.squashed });
        if enable_total {
            // quirk kept (port guide §6.2): re-added every frame the clamp persists; ignores `CanFragment` and
            // `EnableRocheFragmentation`.
            let order = TotalFragmentation { expected_core_fraction: 0.0, explosion_speed: 0.0, budget_factor: 1.0 };
            w.queue(CommandBuffer::EndSimulation, Command::EditBody(id, Box::new(move |b| b.total_fragmentation = Some(order))));
        }
    }
}
