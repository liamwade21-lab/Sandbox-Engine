//! The collision group's tests: coll §8's worked example (numbers from `data/t03/worked_example.txt`, the output of
//! `tools/t03_worked_example.py`; `tools/v03_worked_example.py` agrees), the quirk switches, and the spec's edge cases.
//! The systems run here in `frame`'s order with the command buffers between; `scenes` runs whole frames.

use glam::DVec3;

use crate::usim::maths::sphere_volume;
use super::impact::{add_impact_energy, EnergyGeometry};
use super::*;
use crate::usim::body::{Body, BodyKind, Tags};
use crate::usim::config::Settings;
use crate::usim::hermite::SubstepState;
use crate::usim::materials::{MaterialBucket, IRON, SILICATE};
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::world::{Command, CommandBuffer, UsWorld};

mod scenes;

pub(super) fn world(quirks: Quirks) -> UsWorld {
    UsWorld::new(Settings::default(), quirks, 600.0)
}

/// A live celestial whose frame ran from `position - velocity * delta` to `position` (its `SubstepState`).
pub(super) fn add_live(w: &mut UsWorld, mass: f64, radius: f64, density: f64, position: DVec3, velocity: DVec3) -> BodyId {
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = mass;
    b.radius.value = radius;
    b.density.value = density;
    b.position.value = position;
    b.velocity.value = velocity;
    let id = w.add_body(b).unwrap();
    w.try_init_bodies();
    set_sweep(w, id, w.state.advance_time);
    id
}

/// Sets a body's `SubstepState` to a straight sweep over the last `delta` seconds ending where it is.
pub(super) fn set_sweep(w: &mut UsWorld, id: BodyId, delta: f64) {
    let b = w.body_mut(id).unwrap();
    let (p, v) = (b.position.value, b.velocity.value);
    b.substep_state = vec![
        SubstepState { position: p - v * delta, ..Default::default() },
        SubstepState { position: p, ..Default::default() },
    ];
}

/// The `CollisionGroup` as `frame` runs it.
pub(super) fn run_collision_group(w: &mut UsWorld) {
    collision_detection_system(w);
    collision_mask_system(w);
    w.play_command_buffer(CommandBuffer::CollisionDetection);
    collision_pair_overlap_system(w);
    w.play_command_buffer(CommandBuffer::CollisionPairOverlap);
    collision_friction_system(w);
    transfer_mass_system(w);
    collision_events_system(w);
    w.play_command_buffer(CommandBuffer::CollisionEvents);
    impact_event_system(w);
    transfer_material_system(w);
    w.play_command_buffer(CommandBuffer::PostCollisionEvents);
}

fn only_pair(w: &UsWorld) -> (PairId, crate::usim::world::PairEntity) {
    let pairs: Vec<_> = w.pairs().map(|(id, p)| (id, p.clone())).collect();
    assert_eq!(pairs.len(), 1, "one pair entity");
    pairs[0].clone()
}

/// coll §8's two bodies: an Earth-like primary at rest at the origin and a 1,000 km rock coming in at 10 km/s.
fn worked_example_world(quirks: Quirks) -> (UsWorld, BodyId, BodyId) {
    let mut w = world(quirks);
    w.state.advance_time = 60.0;
    let p = add_live(&mut w, 5.972e24, 6.371e6, 5513.258739140419, DVec3::ZERO, DVec3::ZERO);
    w.body_mut(p).unwrap().angular_velocity.value = DVec3::new(0.0, 0.0, 7.292e-5);
    let s_mass = 3000.0 * sphere_volume(1.0e6);
    assert_eq!(s_mass, 1.2566370613102534e22);
    let s = add_live(&mut w, s_mass, 1.0e6, 3000.0, DVec3::new(6.9e6, 1.0e6, 0.0), DVec3::new(-1.0e4, 0.0, 0.0));
    w.report.clear();
    (w, p, s)
}

#[test]
fn worked_example_frame_1() {
    let (mut w, p, s) = worked_example_world(Quirks::universe_sandbox());
    // Detection (S outer, P inner; both majors): P is the primary.
    collision_detection_system(&mut w);
    collision_mask_system(&mut w);
    w.play_command_buffer(CommandBuffer::CollisionDetection);
    let (pair_id, pe) = only_pair(&w);
    assert_eq!(pair_id.index, 2, "the pair takes the next entity index after the two bodies");
    assert_eq!((pe.pair.primary, pe.pair.secondary, pe.pair.projected_steps), (Some(p), Some(s), 2));
    assert_eq!(pe.pair.hash, PairKey::Cantor(1), "CantorHash(0, 1)");
    assert_eq!(w.body(p).unwrap().major_collider.unwrap().bounding_sphere_radius, 6371000.0);

    // Overlap: intersecting, not combining; the lens.
    collision_pair_overlap_system(&mut w);
    w.play_command_buffer(CommandBuffer::CollisionPairOverlap);
    let pair = w.pairs.get(pair_id).unwrap().pair;
    assert!(pair.flags.is(CollisionFlags::INTERSECTING) && !pair.flags.is(CollisionFlags::COMBINE));
    assert_eq!(pair.overlap_volume, 3.874975597036479e17);
    assert_eq!(pair.impact_normal.to_array(), [0.9896606206893921f64 as f32, 0.14342907071113586f64 as f32, 0.0]);
    assert_eq!(pair.impact_position, DVec3::new(6305127.814412117, 913786.6095006466, 0.0));

    // Friction waits for the ImpactEvent; the transfer.
    collision_friction_system(&mut w);
    transfer_mass_system(&mut w);
    let pair = w.pairs.get(pair_id).unwrap().pair;
    assert_eq!(pair.transferred_mass, 1.1624926778543078e21);
    assert_eq!(pair.transferred_volume, 2.1105602793915216e17);
    let (bp, bs) = (w.body(p).unwrap(), w.body(s).unwrap());
    assert_eq!(bp.mass.value, 5.973162492677855e24);
    assert_eq!(bp.mass.transferred_mass, 0.0);
    assert_eq!(bp.velocity.value.x, -1.9461929577160149, "vx1");
    assert_eq!((bp.velocity.value.y, bp.velocity.value.z), (0.0, 0.0));
    assert_eq!(bp.angular_velocity.value.z, 7.303989338598416e-05, "wz1");
    assert_eq!(bp.position.value, DVec3::ZERO, "the primary never moves to the barycentre (N3, kept)");
    assert_eq!(bs.mass.value, 1.1403877935248226e22);
    assert_eq!(bs.mass.transferred_mass, 1.1624926778543078e21);
    assert_eq!(bs.velocity.value, DVec3::new(-1.0e4, 0.0, 0.0), "the secondary keeps its velocity");

    // The impact event.
    collision_events_system(&mut w);
    w.play_command_buffer(CommandBuffer::CollisionEvents);
    let pe = w.pairs.get(pair_id).unwrap().clone();
    let e = pe.impact_event.unwrap();
    assert!(pe.impact_event_start);
    assert_eq!((e.primary, e.secondary, e.state), (Some(p), Some(s), ImpactState::Intersecting));
    assert_eq!(e.center_of_mass, DVec3::new(14488.594805495406, 2099.796348622522, 0.0));
    assert_eq!(e.center_of_mass_velocity.x, -22.940069835074908, "comv");
    assert_eq!(e.average_speed, 11564.870188976538);
    assert_eq!(e.estimated_total_energy, 8.403522999425731e29);
    assert_eq!(e.hardness, 1.0);
    assert_eq!(e.shockwave_speed, 9251.89615118123);
    assert_eq!(e.estimated_final_surface_radius, 6156839.423260826);
    assert_eq!(e.max_duration, 1330.935696349068);
    assert_eq!(e.max_crater_radius, 2891142.454248312);
    assert_eq!(e.crater_radius, 762582.5942671369);
    assert_eq!(e.minimal_ejection_velocity, 1112.6877964294306);
    assert_eq!(e.ejection_velocity, 3903.8925814589807);
    assert_eq!(e.shockwave_strength, 5.782435094488269);
    assert!(!e.particle_impact, "the secondary can fragment");
    let f = pe.impact_fragmentation_event.unwrap();
    assert_eq!(f.estimated_total_fragment_volume, 2.2745038576575585e18);
    assert_eq!(f.fragment_volume_range.max_volume, 1.95 * (2.2745038576575585e18 / 1024.0), "MaxFragmentCount 1024");

    // AddImpactEnergyJob alone: the fragment budget's share.
    let (mut e1, mut f1) = (e, f);
    let geometry = EnergyGeometry {
        primary_position: DVec3::ZERO,
        primary_radius: 6.371e6,
        primary_rotation: glam::Quat::IDENTITY,
        secondary_position: DVec3::new(6.9e6, 1.0e6, 0.0),
        secondary_radius: 1.0e6,
    };
    add_impact_energy(&mut e1, Some(&mut f1), &pe.pair, &geometry, 60.0);
    assert_eq!(f1.available_fragment_volume, 2.104103214591952e17);

    // The whole system: energy and heating power (UpdateImpactJob leaves them on an intersecting frame).
    impact_event_system(&mut w);
    let e = w.pairs.get(pair_id).unwrap().impact_event.unwrap();
    assert_eq!(e.energy_per_step, 7.773950216641579e28);
    assert_eq!(e.total_contained_energy, 7.773950216641579e28);
    assert_eq!(e.heating_power, 1.2956583694402633e27);
    assert_eq!(e.crater_radius, 762582.5942671369);
    assert_eq!(e.age, 60.0);
    transfer_material_system(&mut w);
    w.play_command_buffer(CommandBuffer::PostCollisionEvents);
    assert_eq!(w.pairs.get(pair_id).unwrap().pair.transferred_mass, 1.1624926778543078e21, "no buckets: not zeroed");
    assert_eq!(
        w.report.events,
        vec![
            ReportEvent::ContactStarted { primary: p, secondary: s },
            ReportEvent::MassMoved { from: s, to: p, mass: 1.1624926778543078e21 },
            ReportEvent::ImpactStarted {
                primary: p,
                secondary: s,
                estimated_total_energy: 8.403522999425731e29,
                average_speed: 11564.870188976538,
                hardness: 1.0,
                max_crater_radius: 2891142.454248312,
            },
        ]
    );
}

#[test]
fn worked_example_frame_k_combines() {
    let (mut w, p, s) = worked_example_world(Quirks::universe_sandbox());
    run_collision_group(&mut w);
    // Frame K, set by hand: S's centre at 5e6 m, still closing at 1e4 m/s: d + rs <= rp.
    let vp = w.body(p).unwrap().velocity.value;
    let bs = w.body_mut(s).unwrap();
    bs.position.value = DVec3::new(5.0e6, 0.0, 0.0);
    bs.velocity.value = vp + DVec3::new(-1.0e4, 0.0, 0.0);
    w.report.clear();
    run_collision_group(&mut w);
    let (_, pe) = only_pair(&w);
    assert!(pe.pair.flags.is(CollisionFlags::COMBINE));
    assert_eq!(pe.pair.transferred_mass, 1.1403877935248226e22, "all that was left");
    let (bp, bs) = (w.body(p).unwrap(), w.body(s).unwrap());
    assert_eq!(bp.mass.value, 5.984566370613103e24);
    assert_eq!(bp.velocity.value.x, -21.00167205014678, "vxk");
    assert_eq!(bp.angular_velocity.value.z, 7.303989338598416e-05, "wzk");
    assert_eq!(bs.mass.value, 0.0);
    assert_eq!(bs.destroy_entity, Some(KillReason::Collision), "removed by the next frame's DestroyEntitySystem");
    assert!(w.report.events.contains(&ReportEvent::Absorbed { primary: p, secondary: s, reason: KillReason::Collision }));
}

#[test]
fn n2_merge_spin_uses_the_new_inertia() {
    // FR N2: a one-frame combine of a secondary carrying angular momentum. US divides the summed momentum by the
    // pre-merge inertia `0.4 m_P r²`, the fix by `0.4 (m_P + dm) r²`: the spin is lower by the factor m_P / (m_P + dm).
    let run = |quirks: Quirks| {
        let (mut w, p, s) = worked_example_world(quirks);
        let b = w.body_mut(s).unwrap();
        b.position.value = DVec3::new(5.0e6, 1.0e5, 0.0);
        set_sweep(&mut w, s, 60.0);
        run_collision_group(&mut w);
        let pe = only_pair(&w).1;
        assert!(pe.pair.flags.is(CollisionFlags::COMBINE));
        (w.body(p).unwrap().angular_velocity.value.z, w.body(p).unwrap().mass.value)
    };
    let (w_us, m_after) = run(Quirks::universe_sandbox());
    let (w_fix, _) = run(Quirks { n2_merge_spin_inertia: true, ..Quirks::universe_sandbox() });
    let ratio = 5.972e24 / m_after;
    assert!((w_fix / w_us - ratio).abs() < 1e-14, "fix/US = {} vs m_P/(m_P+dm) = {ratio}", w_fix / w_us);
    assert!(w_fix < w_us);
}

#[test]
fn t1_3_guard_on_the_merge_mass() {
    // FR T1.3 (radius/density part): the merge's `Mass` writes keep the last finite value with the guard on. An
    // infinite secondary mass makes `dm` infinite (Unity's `min` drops the NaN), so the primary's new mass is too.
    let run = |quirks: Quirks| {
        let (mut w, p, s) = worked_example_world(quirks);
        w.body_mut(s).unwrap().mass.value = f64::INFINITY;
        run_collision_group(&mut w);
        (w.body(p).unwrap().mass.value, w.body(s).unwrap().mass.value)
    };
    assert_eq!(run(Quirks::universe_sandbox()), (f64::INFINITY, 0.0), "US writes the infinite mass");
    let fix = run(Quirks { t1_3_radius_density_guard: true, ..Quirks::universe_sandbox() });
    assert_eq!(fix, (5.972e24, 0.0), "the guard keeps the primary's last finite mass");
}

/// A body with one silicate bucket of all its mass.
fn with_buckets(w: &mut UsWorld, id: BodyId, material: i32) {
    let b = w.body_mut(id).unwrap();
    b.material_buckets = vec![MaterialBucket { material_id: material, mass: b.mass.value, ..Default::default() }];
}

#[test]
fn material_transfer_moves_buckets_and_zeroes_the_pair() {
    // mat §5.8: the pair's transferred mass leaves the secondary's buckets for the primary's.
    let (mut w, p, s) = worked_example_world(Quirks::universe_sandbox());
    with_buckets(&mut w, p, IRON);
    with_buckets(&mut w, s, SILICATE);
    run_collision_group(&mut w);
    let (_, pe) = only_pair(&w);
    assert_eq!(pe.pair.transferred_mass, 0.0);
    let bp = &w.body(p).unwrap().material_buckets;
    assert_eq!(bp[1].material_id, SILICATE);
    assert_eq!(bp[1].mass, 1.1624926778543078e21);
    assert_eq!(w.body(s).unwrap().material_buckets[0].mass, 1.2566370613102534e22 - 1.1624926778543078e21);
}

#[test]
fn t3_6_material_transfer_visits_every_pair() {
    // FR T3.6, collision half: a black-hole primary's pair has no ImpactEvent, so US never moves its buckets (the
    // bucket rebuild then undoes the merge's mass); the fix moves them as for any pair.
    let run = |quirks: Quirks| {
        let (mut w, p, s) = worked_example_world(quirks);
        w.body_mut(p).unwrap().tags.insert(Tags::BLACK_HOLE);
        with_buckets(&mut w, p, IRON);
        with_buckets(&mut w, s, SILICATE);
        run_collision_group(&mut w);
        let (_, pe) = only_pair(&w);
        assert!(pe.impact_event.is_none(), "black-hole pairs get no impact event in either");
        (pe.pair.transferred_mass, w.body(p).unwrap().material_buckets.len())
    };
    assert_eq!(run(Quirks::universe_sandbox()), (1.1624926778543078e21, 1), "US: buckets untouched");
    assert_eq!(run(Quirks { t3_6_black_hole_mass_gain: true, ..Quirks::universe_sandbox() }), (0.0, 2), "fix: moved");
}

#[test]
fn n4_black_hole_inside_sets_the_budget_factor() {
    // FR N4: a black hole wholly inside a planet tags it `TotalFragmentation`; US leaves `BudgetFactor` at 0 (10
    // pieces), the fix sets 1.
    let run = |quirks: Quirks| {
        let mut w = world(quirks);
        w.state.advance_time = 60.0;
        w.config.fragmentation_flags = crate::usim::config::FragmentationFlags::TOTAL;
        let hole = add_live(&mut w, 1.0e31, 1.5e4, 1.0e18, DVec3::new(1.0e6, 0.0, 0.0), DVec3::new(-1.0e4, 0.0, 0.0));
        w.body_mut(hole).unwrap().tags.insert(Tags::BLACK_HOLE);
        let earth = add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO);
        run_collision_group(&mut w);
        let (_, pe) = only_pair(&w);
        assert_eq!(pe.pair.primary, Some(hole), "the black hole wins");
        w.body(earth).unwrap().total_fragmentation.unwrap().budget_factor
    };
    assert_eq!(run(Quirks::universe_sandbox()), 0.0);
    assert_eq!(run(Quirks { n4_black_hole_budget_factor: true, ..Quirks::universe_sandbox() }), 1.0);
}

#[test]
fn t1_5_max_fragment_count_floor() {
    // FR T1.5: with `MaxNonAttracting` small the count truncates to 0 and the range is infinite; the guard floors it at
    // 10 (tools/t22_maxfrag.py: n = 10 gives Min = Vtot/10 × 0.05).
    let run = |quirks: Quirks| {
        let (mut w, _, _) = worked_example_world(quirks);
        w.budget.max_non_attracting = 1.0;
        run_collision_group(&mut w);
        only_pair(&w).1.impact_fragmentation_event.unwrap().fragment_volume_range
    };
    assert_eq!(run(Quirks::universe_sandbox()).min_volume, f64::INFINITY);
    let fixed = run(Quirks { t1_5_max_fragment_count_guard: true, ..Quirks::universe_sandbox() });
    assert_eq!(fixed.min_volume, 0.05 * (2.2745038576575585e18 / 10.0));
}

#[test]
fn t1_4_recycled_index_pairs_at_once() {
    // FR T1.4 (ii): a pair of a dead body whose index came back blocks the new body's pair for a frame in US (same
    // Cantor key); with the fix the new pair is made at once.
    let run = |quirks: Quirks| {
        let (mut w, p, s) = worked_example_world(quirks);
        run_collision_group(&mut w);
        // The stale pair now names a dead secondary of the same index with an older version.
        let id = only_pair(&w).0;
        let stale = BodyId { index: s.index, version: s.version - 1 };
        w.pairs.get_mut(id).unwrap().pair.secondary = Some(stale);
        w.pairs.get_mut(id).unwrap().pair.hash = super::detect::pair_key(p, stale, &quirks);
        collision_detection_system(&mut w);
        w.play_command_buffer(CommandBuffer::CollisionDetection);
        w.pairs().count()
    };
    assert_eq!(run(Quirks::universe_sandbox()), 1, "US: the stale key blocks it");
    assert_eq!(run(Quirks { t1_4_cantor_hash_pair_key: true, ..Quirks::universe_sandbox() }), 2, "fix: made at once");
}

#[test]
fn no_contact_makes_no_pair() {
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 60.0;
    add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO);
    add_live(&mut w, 7.3e22, 1.7e6, 3300.0, DVec3::new(3.8e8, 0.0, 0.0), DVec3::new(0.0, 1.0e3, 0.0));
    w.report.clear();
    run_collision_group(&mut w);
    assert_eq!(w.pairs().count(), 0);
    assert!(w.report.events.is_empty());
}

#[test]
fn approaching_pair_is_kept_until_it_separates() {
    // coll §5.2: a pair made by the swept test while the bodies are still apart is kept while they approach and
    // destroyed (no ImpactEvent) once apart and separating: a grazing pass that never overlaps moves nothing.
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 60.0;
    add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO);
    let s = add_live(&mut w, 1.0e20, 1.0e5, 3000.0, DVec3::new(7.5e6, 6.6e6, 0.0), DVec3::new(-1.0e4, 0.0, 0.0));
    run_collision_group(&mut w);
    let (_, pe) = only_pair(&w);
    assert!(!pe.pair.flags.is(CollisionFlags::INTERSECTING) && pe.pair.overlap_volume == 0.0);
    // Past closest approach (closest 6.6e6 > rp + rs) and moving apart: the pair goes.
    w.body_mut(s).unwrap().position.value = DVec3::new(-1.0e6, 6.6e6, 0.0);
    set_sweep(&mut w, s, 60.0);
    run_collision_group(&mut w);
    assert_eq!(w.pairs().count(), 0);
    assert_eq!(w.body(s).unwrap().mass.value, 1.0e20, "nothing moved");
}

#[test]
fn inside_from_the_first_frame_combines_at_once() {
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 60.0;
    let p = add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO);
    let s = add_live(&mut w, 1.0e20, 1.0e5, 3000.0, DVec3::new(1.0e6, 0.0, 0.0), DVec3::new(0.0, 10.0, 0.0));
    run_collision_group(&mut w);
    assert_eq!(w.body(s).unwrap().mass.value, 0.0);
    assert_eq!(w.body(p).unwrap().mass.value, 5.972e24 + 1.0e20);
    assert_eq!(w.body(s).unwrap().destroy_entity, Some(KillReason::Collision));
}

#[test]
fn equal_bodies_the_larger_index_is_primary() {
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 60.0;
    let a = add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::new(-6.0e6, 0.0, 0.0), DVec3::new(1.0e4, 0.0, 0.0));
    let b = add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::new(6.0e6, 0.0, 0.0), DVec3::new(-1.0e4, 0.0, 0.0));
    run_collision_group(&mut w);
    let (_, pe) = only_pair(&w);
    assert_eq!((pe.pair.primary, pe.pair.secondary), (Some(b), Some(a)));
    let (ma, mb) = (w.body(a).unwrap().mass.value, w.body(b).unwrap().mass.value);
    assert!(ma < 5.972e24 && mb > 5.972e24 && (ma + mb - 2.0 * 5.972e24).abs() <= 2.0 * 5.972e24 * 1e-15);
    // Head-on and symmetric: the merged velocity stays finite.
    assert!(w.body(b).unwrap().velocity.value.is_finite() && w.body(b).unwrap().angular_velocity.value.is_finite());
}

#[test]
fn momentumless_secondary_gives_mass_without_momentum() {
    let (mut w, p, s) = worked_example_world(Quirks::universe_sandbox());
    w.body_mut(s).unwrap().tags.insert(Tags::MOMENTUMLESS);
    run_collision_group(&mut w);
    let bp = w.body(p).unwrap();
    assert_eq!(bp.mass.value, 5.973162492677855e24);
    assert_eq!(bp.velocity.value, DVec3::ZERO, "no momentum");
    let inertia = 0.4 * 5.972e24 * 6.371e6 * 6.371e6;
    assert_eq!(bp.angular_velocity.value.z, 7.292e-5 * inertia / inertia, "nor angular momentum");
}

#[test]
fn lock_position_primary_still_merges() {
    // Nothing in the collision group reads `LockPosition`: the locked body merges as any other.
    let (mut w, p, _) = worked_example_world(Quirks::universe_sandbox());
    w.body_mut(p).unwrap().tags.insert(Tags::LOCK_POSITION);
    run_collision_group(&mut w);
    assert_eq!(w.body(p).unwrap().mass.value, 5.973162492677855e24);
    assert!(w.body(p).unwrap().velocity.value.is_finite());
}

#[test]
fn fragment_mask_blocks_its_origin_until_clear() {
    // coll §5.1, §5.7: a fragment (minor, 4th order) masked against the major it came from makes no pair while it
    // touches it moving out; once clear the entry goes and the buffer is removed at PostCollisionEvents.
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 60.0;
    let earth = add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO);
    let mut f = Body::new(BodyKind::Fragment);
    f.mass.value = 1.0e15;
    f.radius.value = 5.0e3;
    f.density.value = 3000.0;
    f.position.value = DVec3::new(6.37e6, 0.0, 0.0);
    f.velocity.value = DVec3::new(100.0, 0.0, 0.0);
    f.collision_mask = Some(vec![earth]);
    f.fragment_info.as_mut().unwrap().origin_entity = Some(earth);
    w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(f)));
    w.play_command_buffer(CommandBuffer::Fragmentation);
    let frag = w.live_ids()[1];
    set_sweep(&mut w, frag, 60.0);
    assert!(w.body(frag).unwrap().tags.contains(Tags::HERMITE_4TH_ORDER));
    run_collision_group(&mut w);
    assert_eq!(w.pairs().count(), 0, "masked");
    assert_eq!(w.body(frag).unwrap().collision_mask, Some(vec![earth]), "still touching: kept");
    w.body_mut(frag).unwrap().position.value = DVec3::new(6.5e6, 0.0, 0.0);
    set_sweep(&mut w, frag, 60.0);
    run_collision_group(&mut w);
    assert_eq!(w.body(frag).unwrap().collision_mask, None, "clear: the entry and the buffer go");
    // Unmasked and falling back in: it pairs (a minor outer body), Earth the primary.
    w.body_mut(frag).unwrap().velocity.value = DVec3::new(-3000.0, 0.0, 0.0);
    w.body_mut(frag).unwrap().position.value = DVec3::new(6.37e6, 0.0, 0.0);
    set_sweep(&mut w, frag, 60.0);
    run_collision_group(&mut w);
    let (_, pe) = only_pair(&w);
    assert_eq!((pe.pair.primary, pe.pair.projected_steps), (Some(earth), 1));
}

#[test]
fn collisions_off_destroys_every_pair() {
    let (mut w, _, _) = worked_example_world(Quirks::universe_sandbox());
    run_collision_group(&mut w);
    assert_eq!(w.pairs().count(), 1);
    w.config.enable_collision = false;
    run_collision_group(&mut w);
    // The entity itself, not only its `CollisionPair`: `pairs()` hands out live pairs only.
    assert_eq!(w.pairs.iter().count(), 0, "the pair and its ImpactEvent");
}

#[test]
fn paused_does_nothing() {
    let (mut w, p, _) = worked_example_world(Quirks::universe_sandbox());
    w.state.advance_time = 0.0;
    run_collision_group(&mut w);
    assert_eq!(w.pairs().count(), 0);
    assert_eq!(w.body(p).unwrap().mass.value, 5.972e24);
}

#[test]
fn coincident_centres_never_pair_and_zero_relative_velocity_stays_finite() {
    // coll §7: coincident centres: `colliding` is false. Zero relative velocity in Overlap: the closest distance is
    // NaN, Combine stays false, nothing panics.
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 60.0;
    add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO);
    add_live(&mut w, 1.0e20, 1.0e5, 3000.0, DVec3::ZERO, DVec3::ZERO);
    run_collision_group(&mut w);
    assert_eq!(w.pairs().count(), 0);
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 60.0;
    let p = add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::new(10.0, 0.0, 0.0));
    let s = add_live(&mut w, 1.0e20, 1.0e6, 3000.0, DVec3::new(6.5e6, 0.0, 0.0), DVec3::new(10.0, 0.0, 0.0));
    w.body_mut(s).unwrap().substep_state[0].position.x -= 1.0e5;
    run_collision_group(&mut w);
    let (_, pe) = only_pair(&w);
    assert!(pe.pair.flags.is(CollisionFlags::INTERSECTING) && !pe.pair.flags.is(CollisionFlags::COMBINE));
    assert!(w.body(p).unwrap().velocity.value.is_finite() && w.body(s).unwrap().mass.value.is_finite());
}

#[test]
fn friction_acts_from_the_second_frame() {
    // coll §5.3: friction needs the ImpactEvent, added after the first transfer: from frame 2 a dense grazing
    // secondary is dragged; a still body gains no spin (the 1.2 |ω| clamp).
    let (mut w, p, s) = worked_example_world(Quirks::universe_sandbox());
    run_collision_group(&mut w);
    let vs1 = w.body(s).unwrap().velocity.value;
    let wp1 = w.body(p).unwrap().angular_velocity.value;
    let bs = w.body_mut(s).unwrap();
    bs.position.value += bs.velocity.value * 10.0;
    set_sweep(&mut w, s, 60.0);
    run_collision_group(&mut w);
    let bs = w.body(s).unwrap();
    assert_ne!(bs.velocity.value, vs1, "dragged");
    assert!(bs.velocity.value.is_finite());
    assert_eq!(bs.angular_velocity.value, DVec3::ZERO, "a still body cannot be spun up");
    assert!(w.body(p).unwrap().angular_velocity.value.length() <= 1.2 * wp1.length() * (1.0 + 1e-12));
}

#[test]
fn absorbed_is_reported_once_when_two_pairs_share_a_secondary() {
    // A rock inside two overlapping planets is the secondary of two pairs in one frame. The first pair takes all of
    // it; the second moves 0 kg. US queues `DestroyEntity` from both (harmless); the report says `Absorbed` once, for
    // the pair that took it, and the rock is removed with `KillReason::Collision`.
    let mut w = world(Quirks::universe_sandbox());
    w.state.advance_time = 60.0;
    let a = add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::ZERO, DVec3::ZERO);
    let b = add_live(&mut w, 5.972e24, 6.371e6, 5513.0, DVec3::new(2.0e6, 0.0, 0.0), DVec3::ZERO);
    let rock = add_live(&mut w, 3000.0 * sphere_volume(1.0e4), 1.0e4, 3000.0, DVec3::new(1.0e6, 0.0, 0.0), DVec3::ZERO);
    w.report.clear();
    run_collision_group(&mut w);
    let absorbed: Vec<_> = w
        .report
        .events
        .iter()
        .filter_map(|e| match *e {
            ReportEvent::Absorbed { primary, secondary, reason } if secondary == rock => Some((primary, reason)),
            _ => None,
        })
        .collect();
    assert_eq!(absorbed.len(), 1, "{absorbed:?}");
    assert!(absorbed[0].0 == a || absorbed[0].0 == b);
    assert_eq!(absorbed[0].1, KillReason::Collision);
    let moved: f64 = w
        .report
        .events
        .iter()
        .filter_map(|e| match *e {
            ReportEvent::MassMoved { from, mass, .. } if from == rock => Some(mass),
            _ => None,
        })
        .sum();
    assert_eq!(moved, 3000.0 * sphere_volume(1.0e4), "all of it, once");
    assert_eq!(w.body(rock).unwrap().destroy_entity, Some(KillReason::Collision));
}
