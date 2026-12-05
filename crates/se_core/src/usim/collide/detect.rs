//! coll §5.1: `CollisionDetectionSystem` (bounding spheres, the swept test, new pair entities) and coll §5.7:
//! `CollisionMaskSystem` (fragments' per-body ignore lists).

use std::collections::HashSet;

use glam::DVec3;

use super::{has_n_body_member, live_pairs, CollisionPair, PairKey};
use crate::usim::body::{Body, Tags};
use crate::usim::ids::BodyId;
use crate::usim::quirks::Quirks;
use crate::usim::world::{Command, CommandBuffer, PairEntity, UsWorld};

/// `projectedStepCount` (`CollisionDetectionSystem.cs:1112`), hard-coded.
const PROJECTED_STEP_COUNT: i32 = 2;

/// coll §5.1: `Equations.CantorHash(p, s)` (`DOTS/Equations.cs:980`): Int32 arithmetic that wraps, then widened.
fn cantor_hash(p: i32, s: i32) -> i64 {
    let lo = if p < s { p } else { s };
    let hi = if p > s { p } else { s };
    let sum = lo.wrapping_add(hi);
    (sum.wrapping_mul(sum.wrapping_add(1)) / 2).wrapping_add(lo) as i64
}

/// coll §5.1 (FR T1.4): the key of the pair `(a, b)` in detection's hashmap.
pub(super) fn pair_key(a: BodyId, b: BodyId, quirks: &Quirks) -> PairKey {
    if quirks.t1_4_cantor_hash_pair_key {
        // FR T1.4 fix (a): the ordered pair of the full ids; no overflow, and a recycled Index is a new key.
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        return PairKey::Ids(lo, hi);
    }
    // coll §5.1 (US): `CantorHash(a.Index, b.Index)`, which overflows past an index sum of 46,340 and ignores Version.
    PairKey::Cantor(cantor_hash(a.index, b.index))
}

/// One side of a `DeterminePrimary` call.
#[derive(Clone, Copy)]
struct Candidate {
    id: BodyId,
    radius: f64,
    mass: f64,
    gas: bool,
    black_hole: bool,
}

/// coll §5.1: `CollisionDetectionJob.DeterminePrimary` (`:827`); FR N1 with its switch.
fn determine_primary(a: Candidate, b: Candidate, quirks: &Quirks) -> BodyId {
    if a.black_hole != b.black_hole {
        return if !a.black_hole { b.id } else { a.id };
    }
    if a.gas != b.gas {
        return if !a.gas { a.id } else { b.id };
    }
    // FR N1 fix: the larger mass is the primary; radius and Index only break an exact mass tie.
    if quirks.n1_primary_by_mass && a.mass != b.mass {
        return if a.mass > b.mass { a.id } else { b.id };
    }
    // coll §5.1 (US): the larger radius (`math.asulong` order); a tie goes to the larger Index.
    let (ua, ub) = (a.radius.to_bits(), b.radius.to_bits());
    if ua <= ub && (ua != ub || a.id.index <= b.id.index) {
        b.id
    } else {
        a.id
    }
}

/// coll §5.1: `Equations.Sphere.Colliding(p, v, r1, r2, horizon)` (`DOTS/Equations.cs:732`).
// quirk kept (port guide §6.1): no `t >= 0` test: a contact in the past counts.
fn colliding(position: DVec3, velocity: DVec3, r1: f64, r2: f64, horizon: f64) -> bool {
    if position.length_squared() == 0.0 {
        return false;
    }
    let reach = r1 + r2;
    let a = velocity.dot(velocity);
    let b = 2.0 * velocity.dot(position);
    let c = position.dot(position) - reach * reach;
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 || a == 0.0 {
        return false;
    }
    let s = disc.sqrt();
    let x = (-b + s) / (2.0 * a);
    let y = (-b - s) / (2.0 * a);
    crate::usim::config::math_min(x, y) < horizon
}

/// A major collider as the inner loop reads it (`colliders` query: NBodyMember, CanCollide, MajorCollider).
struct Major {
    side: Candidate,
    position: DVec3,
    /// `SubstepState[0].position`; `None` for an empty buffer (skipped).
    start: Option<DVec3>,
    bounding_center: DVec3,
    bounding_radius: f64,
}

/// coll §5.1: `CalculateBoundingSpheresJob` (`:410`), every `NBodyMember` with `MajorCollider`.
fn calculate_bounding_sphere(b: &mut Body) {
    if b.n_body_member.is_none() {
        return;
    }
    let (Some(first), Some(last)) = (b.substep_state.first(), b.substep_state.last()) else { return };
    let (a, z) = (first.position, last.position);
    let radius = b.radius.value;
    if let Some(m) = b.major_collider.as_mut() {
        m.bounding_sphere_center = (z + a) * 0.5;
        m.bounding_sphere_radius = 0.5 * (z - a).length() + radius;
    }
}

/// coll §5.1: `CollisionDetectionSystem.OnUpdate` (`:1097`). New pairs go to the `CollisionDetection` buffer.
pub(crate) fn collision_detection_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 {
        return;
    }
    if !w.config.enable_collision {
        // `EntityManager.DestroyEntity(pairQuery)`: every entity with a `CollisionPair`, its `ImpactEvent` with it. US does
        // it at once; the port queues it on the buffer that plays next, and nothing in between reads or makes a pair.
        for id in live_pairs(w) {
            w.queue(CommandBuffer::CollisionDetection, Command::DestroyPair(id));
        }
        return;
    }
    let inverse_delta = 1.0 / delta;
    let quirks = w.quirks;
    // `FillPairHashmapJob`: the keys of the live pairs (`TryAdd`; only membership is read).
    let existing: HashSet<PairKey> = w.pairs.iter().filter(|(_, p)| !p.pair.removed).map(|(_, p)| p.pair.hash).collect();
    let ids = w.live_ids();
    for &id in &ids {
        if let Some(b) = w.body_mut(id) {
            calculate_bounding_sphere(b);
        }
    }
    let candidate = |id: BodyId, b: &Body, gas: bool| Candidate {
        id,
        radius: b.radius.value,
        mass: b.mass.value,
        gas,
        black_hole: b.tags.contains(Tags::BLACK_HOLE),
    };
    // The inner side: `gasA` is always false for a major (`:806`).
    let majors: Vec<Major> = ids
        .iter()
        .filter_map(|&id| {
            let b = w.live_body(id)?;
            let m = b.major_collider?;
            (b.n_body_member.is_some() && b.tags.contains(Tags::CAN_COLLIDE)).then(|| Major {
                side: candidate(id, b, false),
                position: b.position.value,
                start: b.substep_state.first().map(|s| s.position),
                bounding_center: m.bounding_sphere_center,
                bounding_radius: m.bounding_sphere_radius,
            })
        })
        .collect();
    let mut created = Vec::new();
    // `CollisionDetectionJob` (`:759`): every `CanCollide` + `NBodyMember` body against every major.
    for &e in &ids {
        let Some(be) = w.live_body(e) else { continue };
        if be.n_body_member.is_none() || !be.tags.contains(Tags::CAN_COLLIDE) {
            continue;
        }
        let (Some(first), Some(last)) = (be.substep_state.first(), be.substep_state.last()) else { continue };
        let sweep = (last.position - first.position).length();
        let center = (last.position + first.position) * 0.5;
        let is_major = be.major_collider.is_some();
        let steps = if is_major { PROJECTED_STEP_COUNT } else { 1 };
        // quirk kept (port guide §6.1): the swept radius uses the full sweep times the step count, not half of it.
        let reach = steps as f64 * sweep + be.radius.value;
        // coll §5.1: only a minor outer body can be "gas" (`:775`).
        let outer = candidate(e, be, !is_major && be.density.value < 2000.0);
        for j in &majors {
            let Some(j_start) = j.start else { continue };
            if j.side.id == e {
                continue;
            }
            let rel = be.position.value - j.position;
            let reach2 = reach + j.bounding_radius * steps as f64;
            if be.collision_mask.as_ref().is_some_and(|m| m.contains(&j.side.id)) {
                continue;
            }
            let key = pair_key(j.side.id, e, &quirks);
            if existing.contains(&key) {
                continue;
            }
            let primary = determine_primary(j.side, outer, &quirks);
            // quirk kept (port guide §6.1): minor bodies never meet each other (only majors are inner); a major pair is
            // made once, on the pass where the inner body is the primary.
            if is_major && primary != j.side.id {
                continue;
            }
            if (center - j.bounding_center).length_squared() > reach2 * reach2 {
                continue;
            }
            // quirk kept (port guide §6.1): `:809`'s velocity estimate is the relative position minus the inner body's own
            // displacement, not a relative velocity, so `colliding` is nearly always true; the swept test filters.
            let velocity = (rel - (j.position - j_start)) * inverse_delta;
            if colliding(rel, velocity, be.radius.value, j.side.radius, delta * steps as f64) {
                created.push(CollisionPair {
                    hash: key,
                    primary: Some(primary),
                    secondary: Some(if e == primary { j.side.id } else { e }),
                    projected_steps: steps,
                    ..Default::default()
                });
            }
        }
    }
    for pair in created {
        w.queue(CommandBuffer::CollisionDetection, Command::CreatePair(Box::new(PairEntity { pair, ..Default::default() })));
    }
}

/// coll §5.7: `CollisionMaskJob.CheckMask` (`:178`): whether a mask entry goes.
// The negated comparisons are C#'s, NaN rule included.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn check_mask(w: &UsWorld, entity: BodyId, position: DVec3, velocity: DVec3, radius: f64, origin: Option<BodyId>) -> bool {
    if !has_n_body_member(w, Some(entity)) {
        return true;
    }
    // A mask against a body other than the origin lasts while the origin lives.
    if Some(entity) != origin && has_n_body_member(w, origin) {
        return false;
    }
    let Some(m) = w.live_body(entity) else { return true };
    let dsq = (position - m.position.value).length_squared();
    let closing = (m.velocity.value - velocity).dot(m.position.value - position);
    let touch = radius + m.radius.value;
    let deep = m.radius.value - 2.0 * radius;
    if !(closing < 0.0) || !(dsq < deep * deep) {
        return dsq > touch * touch;
    }
    true
}

/// coll §5.7: `CollisionMaskSystem.OnUpdate` (`:431`): expired entries go (`RemoveAtSwapBack`); an emptied buffer is
/// removed at `PostCollisionEvents`.
pub(crate) fn collision_mask_system(w: &mut UsWorld) {
    if w.state.advance_time <= 0.0 {
        return;
    }
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if b.n_body_member.is_none() {
            continue;
        }
        let (Some(mask), Some(info)) = (b.collision_mask.as_ref(), b.fragment_info) else { continue };
        let (position, velocity, radius) = (b.position.value, b.velocity.value, b.radius.value);
        let mut mask = mask.clone();
        let mut i = 0;
        while i < mask.len() {
            if check_mask(w, mask[i], position, velocity, radius, info.origin_entity) {
                mask.swap_remove(i);
            } else {
                i += 1;
            }
        }
        let emptied = mask.is_empty();
        if let Some(b) = w.body_mut(id) {
            b.collision_mask = Some(mask);
        }
        if emptied {
            w.queue(CommandBuffer::PostCollisionEvents, Command::EditBody(id, Box::new(|b| b.collision_mask = None)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cantor_hash_t1_4_worked_example() {
        // FR T1.4 (tools/t22_cantor.py): the Int32 overflow and the clash.
        assert_eq!(cantor_hash(100, 1500), 1280900);
        assert_eq!(cantor_hash(23170, 23171), -1073693167);
        assert_eq!(cantor_hash(30000, 30000), -347423648);
        assert_eq!(cantor_hash(22056, 58209), -1073669995);
        assert_eq!(cantor_hash(0, 46342), -1073669995);
        assert_eq!(cantor_hash(1500, 100), cantor_hash(100, 1500), "symmetric");
        // The fix: the two clashing pairs get different keys, and a recycled Index with a new Version is a new pair.
        let fix = Quirks { t1_4_cantor_hash_pair_key: true, ..Quirks::universe_sandbox() };
        let id = |index, version| BodyId { index, version };
        assert_ne!(pair_key(id(22056, 1), id(58209, 1), &fix), pair_key(id(0, 1), id(46342, 1), &fix));
        assert_eq!(pair_key(id(5, 1), id(3, 1), &fix), pair_key(id(3, 1), id(5, 1), &fix));
        assert_ne!(pair_key(id(3, 1), id(5, 1), &fix), pair_key(id(3, 3), id(5, 1), &fix));
        let us = Quirks::universe_sandbox();
        assert_eq!(pair_key(id(22056, 1), id(58209, 1), &us), pair_key(id(0, 1), id(46342, 1), &us), "US clashes");
        assert_eq!(pair_key(id(3, 1), id(5, 1), &us), pair_key(id(3, 3), id(5, 1), &us), "US ignores Version");
    }

    #[test]
    fn worked_example_colliding_roots() {
        // coll §8: the velocity estimate (1.15e5, 1.667e4, 0) gives roots (-123.4 s, 3.43 s): it collides within 120 s.
        let rel = DVec3::new(6.9e6, 1.0e6, 0.0);
        let v = DVec3::new(115000.0, 16666.666666666668, 0.0);
        assert!(colliding(rel, v, 1.0e6, 6.371e6, 120.0));
        assert!(!colliding(DVec3::ZERO, v, 1.0, 1.0, 120.0), "coincident centres never pair");
        assert!(!colliding(rel, DVec3::ZERO, 1.0, 1.0, 120.0), "a == 0");
    }

    #[test]
    fn primary_by_radius_and_n1_by_mass() {
        // FR N1's ice ball: 15,000 km of water (larger, lighter) against Earth.
        let earth = Candidate { id: BodyId { index: 0, version: 1 }, radius: 6.371e6, mass: 5.972e24, gas: false, black_hole: false };
        let r = 7.5e6;
        let ice = Candidate { id: BodyId { index: 1, version: 1 }, radius: r, mass: 1000.0 * 4.18879 * r * r * r, gas: false, black_hole: false };
        assert!(ice.mass < earth.mass);
        let us = Quirks::universe_sandbox();
        let fix = Quirks { n1_primary_by_mass: true, ..Quirks::universe_sandbox() };
        assert_eq!(determine_primary(earth, ice, &us), ice.id, "US: the larger radius swallows Earth");
        assert_eq!(determine_primary(ice, earth, &us), ice.id);
        assert_eq!(determine_primary(earth, ice, &fix), earth.id, "N1 fix: the heavier body is the primary");
        assert_eq!(determine_primary(ice, earth, &fix), earth.id);
        // A radius tie goes to the larger Index; black holes and the gas rule come first in both.
        let twin = Candidate { id: BodyId { index: 2, version: 1 }, ..earth };
        assert_eq!(determine_primary(earth, twin, &us), twin.id);
        assert_eq!(determine_primary(twin, earth, &fix), twin.id, "an exact mass tie falls back to radius and Index");
        let hole = Candidate { radius: 1.0, mass: 1.0, black_hole: true, ..twin };
        assert_eq!(determine_primary(earth, hole, &fix), hole.id);
        let gas = Candidate { gas: true, mass: 1e30, ..twin };
        assert_eq!(determine_primary(earth, gas, &fix), earth.id);
    }
}
