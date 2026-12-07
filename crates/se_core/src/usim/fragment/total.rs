//! frag §5.5: `TotalFragmentationSystem`: a body tagged `TotalFragmentation` (a black hole inside it, coll §5.2; the
//! deformation clamp, P4; a timed explosion, P4) is replaced by n fragments spread through its volume, and destroyed.
//! The core branch (`InstantiateCore`, an 8th-order attracting core) is dead (frag §2.1) and not ported.

use glam::{DVec3, Quat};

use super::{
    queue_fragments, BodyOrigin, NewFragment, TotalFragmentation, GAS_FRAGMENTS_DENSITY_FACTOR,
    SPIN_FRAGMENTATION_RANDOM_VELOCITY_FACTOR, TOTAL_FRAGMENTATION_BUDGET_FACTOR, TOTAL_FRAGMENTATION_FRAGMENT_DENSITY_FACTOR,
};
use crate::usim::body::{Body, BudgetContext, Tags};
use crate::usim::collide::equations::{normalize, surface_point_world_velocity_at};
use crate::usim::config::{cs_double_to_int, math_max, math_min};
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::materials::{math_lerp, sphere_radius};
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::rng::{job_rng, power_distribution, random_on_unit_sphere, Random};
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// What the job reads of the breaking body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Parent {
    pub id: BodyId,
    pub position: DVec3,
    pub velocity: DVec3,
    pub rotation: Quat,
    pub angular_velocity: DVec3,
    pub mass: f64,
    pub radius: f64,
    pub density: f64,
    pub core_temperature: f32,
    pub surface_temperature: f32,
    pub explosion_speed: f64,
    pub budget_factor: f64,
}

/// frag §5.5: `GenerateFragmentPosition(R, coreR, r)`: a radius from `PowerDistribution(0.3333, lo, s)`, then a
/// direction, so fragments fill the body's volume (the core radius is always 0).
fn generate_fragment_position(rnd: &mut Random, radius: f64, core_radius: f64, fragment_radius: f64) -> DVec3 {
    let s = math_max(radius - fragment_radius, 0.001 * radius);
    let lo = math_min(1.25 * core_radius, 0.999 * s);
    let r = power_distribution(rnd, 0.3333, lo, s);
    random_on_unit_sphere(rnd) * r
}

/// frag §5.5: the requested mass of fragment i of n, `lerp(2m, 0.01m, (float)i / (float)n)` (an f32 parameter).
fn requested_mass(m: f64, i: i32, n: i32) -> f64 {
    math_lerp(2.0 * m, 0.01 * m, ((i as f32) / (n as f32)) as f64)
}

/// frag §5.5: `TotalFragmentationJob.Execute` (`:208-402`) without the dead core branch: the fragments of one body in
/// creation order. `target_fragment_count` is `(int)(0.75 × MaxNonAttracting)`.
pub(super) fn total_fragmentation_job(
    parent: &Parent,
    target_fragment_count: i32,
    rnd: &mut Random,
    quirks: &Quirks,
) -> Vec<NewFragment> {
    let (core_mass, core_radius) = (0.0, 0.0);
    // quirk kept (port guide §6.1): a black-hole trigger leaves `BudgetFactor` 0, so n = 10 (N4's switch is coll's).
    let n = cs_double_to_int(target_fragment_count as f64 * parent.budget_factor).max(10);
    let m = (parent.mass - core_mass) / n as f64;
    let mut d0 = TOTAL_FRAGMENTATION_FRAGMENT_DENSITY_FACTOR * parent.density;
    let gas_all = d0 < 2000.0;
    if gas_all {
        d0 *= GAS_FRAGMENTS_DENSITY_FACTOR;
    }
    let scale = if quirks.t1_6_total_fragmentation_mass_sum {
        // FR T1.6 fix (the mass sum only): the requests scaled so they add up to M - core, with no extra draws.
        // A massless body's requests are all 0 already: no 0/0.
        let sum: f64 = (0..n).map(|i| requested_mass(m, i, n)).sum();
        Some(if sum != 0.0 { (parent.mass - core_mass) / sum } else { 1.0 })
    } else {
        // frag §5.5 (US): the requests add up to M(1.005 + 0.995/n).
        // quirk kept (port guide §6.1) with the switch off: the sum passes M and the buckets truncate the tail (§5.6).
        None
    };
    let omega = parent.angular_velocity.length();
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..n {
        let raw = requested_mass(m, i, n);
        let mi = scale.map_or(raw, |k| raw * k);
        // The placement uses the radius at the pre-gas density.
        let mut ri = sphere_radius(mi, d0);
        let mut di = d0;
        let p = generate_fragment_position(rnd, parent.radius, core_radius, ri);
        // Rigid spin plus a random drift of 0.1 |ω| R.
        let mut v = surface_point_world_velocity_at(p, parent.angular_velocity, parent.radius, parent.rotation, DVec3::ZERO)
            + SPIN_FRAGMENTATION_RANDOM_VELOCITY_FACTOR * random_on_unit_sphere(rnd) * omega * parent.radius;
        if parent.explosion_speed > 0.0 {
            v += parent.explosion_speed * normalize(p) * rnd.next_double_range(0.5, 1.0);
        }
        let t = math_lerp(parent.core_temperature as f64, parent.surface_temperature as f64, p.length() / parent.radius);
        // The second half become gas.
        if !gas_all && (i as f64) > 0.5 * n as f64 {
            di = d0 * GAS_FRAGMENTS_DENSITY_FACTOR;
            ri = sphere_radius(mi, di);
        }
        out.push(NewFragment {
            position: p + parent.position,
            velocity: v + parent.velocity,
            rotation: rnd.next_quaternion_rotation(),
            angular_velocity: DVec3::ZERO,
            mass: mi,
            radius: ri,
            density: di,
            origin: parent.id,
            origin_kind: BodyOrigin::SelfFragmentation,
            softness: 0.0,
            temperature: t,
            max_speed: v.length() as f32,
            budget: BudgetContext::ExplosionFragmentation,
            mask: [Some(parent.id), None],
        });
    }
    out
}

/// The query (`:108-119`) with the order `tf`: the motion and size components, `Constitution`, `Temperature`,
/// `NBodyMember` and `CanFragment`. A body without `CanFragment` keeps the tag and never breaks.
fn parent(id: BodyId, b: &Body, tf: TotalFragmentation) -> Option<Parent> {
    let t = b.temperature?;
    b.constitution?;
    b.n_body_member?;
    if !b.tags.contains(Tags::CAN_FRAGMENT) {
        return None;
    }
    Some(Parent {
        id,
        position: b.position.value,
        velocity: b.velocity.value,
        rotation: b.rotation.value,
        angular_velocity: b.angular_velocity.value,
        mass: b.mass.value,
        radius: b.radius.value,
        density: b.density.value,
        core_temperature: t.core,
        surface_temperature: t.surface,
        explosion_speed: tf.explosion_speed,
        budget_factor: tf.budget_factor,
    })
}

/// frag §5.5: `TotalFragmentationSystem.OnUpdate` (`:665-687`): no gate but `AdvanceTime > 0` (the triggers check
/// `EnableFragments` and `Total`). Bodies in rising index order, each seeded from itself; its fragments, then the
/// removal of `TotalFragmentation` and `Attractor` and `DestroyEntity { Explosion }`, go on the `Fragmentation` buffer.
pub(crate) fn total_fragmentation_system(w: &mut UsWorld) {
    if w.state.advance_time <= 0.0 {
        return;
    }
    for id in w.live_ids() {
        let Some(tf) = w.live_body(id).and_then(|b| b.total_fragmentation) else { continue };
        break_up(w, id, tf);
    }
}

/// `TotalFragmentationJob` for one body under the order `tf` (`:208-402`), seeded from the body and the frame, with
/// the removals of `TotalFragmentationSystem.OnUpdate`. False (nothing done) when the body is not one the job's query
/// takes. Also FR T2.1's whole-body shedding (`shedding.rs`), which breaks a body up as its shape clamp would.
pub(crate) fn break_up(w: &mut UsWorld, id: BodyId, tf: TotalFragmentation) -> bool {
    let Some(parent) = w.live_body(id).and_then(|b| parent(id, b, tf)) else { return false };
    let quirks = w.quirks;
    let ticks = w.state.elapsed_step_count as i32;
    let target = cs_double_to_int(TOTAL_FRAGMENTATION_BUDGET_FACTOR * w.settings.max_non_attracting as f64);
    let mut rnd = job_rng(id.index, id.version, ticks, quirks.t1_8_rng_seed_zero);
    let fragments = total_fragmentation_job(&parent, target, &mut rnd, &quirks);
    queue_fragments(w, &fragments);
    let end = Box::new(|b: &mut Body| {
        b.total_fragmentation = None;
        b.attractor = None;
        b.destroy_entity = Some(KillReason::Explosion);
    });
    w.queue(CommandBuffer::Fragmentation, Command::EditBody(id, end));
    w.report.push(ReportEvent::BreakUp { id });
    true
}
