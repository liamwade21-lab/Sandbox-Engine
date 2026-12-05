//! coll §5.2: `CollisionPairOverlapSystem`: the overlap volume, the `Intersecting` and `Combine` flags, and the end of a
//! pair. Structural changes go to the `CollisionPairOverlap` buffer.

use glam::DVec3;

use super::equations::{escape_velocity, lens_volume, normalize, sphere_area};
use super::{has_n_body_member, live_pairs, CollisionFlags, ImpactEvent, ImpactState};
use crate::usim::body::Tags;
use crate::usim::config::{math_max, FragmentationFlags, G_LITERAL};
use crate::usim::fragment::TotalFragmentation;
use crate::usim::ids::PairId;
use crate::usim::maths::sphere_volume;
use crate::usim::report::ReportEvent;
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// coll §5.2: `OverlapVolumeJob.EndCollision` (`:233`).
fn end_collision(impact: &mut ImpactEvent) {
    impact.state = ImpactState::PureExpansion;
    impact.energy_per_step = 0.0;
    impact.intersection_ring_radius = 0.0;
}

/// coll §5.2: the pair ends: with an `ImpactEvent` the event starts to decay and only the `CollisionPair` goes; without
/// one the entity goes.
fn end_pair(w: &mut UsWorld, id: PairId) {
    let Some(pe) = w.pairs.get_mut(id) else { return };
    if let Some(impact) = pe.impact_event.as_mut() {
        end_collision(impact);
        w.queue(CommandBuffer::CollisionPairOverlap, Command::EditPair(id, Box::new(|p| p.pair.removed = true)));
    } else {
        w.queue(CommandBuffer::CollisionPairOverlap, Command::DestroyPair(id));
    }
}

/// coll §5.2: `ClosestDistanceDuringStep` (`:499`): the closest approach over the next `dt` on straight lines (NaN for
/// zero relative velocity).
fn closest_distance_during_step(pos_a: DVec3, vel_a: DVec3, pos_b: DVec3, vel_b: DVec3, dt: f64) -> f64 {
    let dv = vel_b - vel_a;
    let dp = pos_b - pos_a;
    if dv.dot(dp) > 0.0 {
        return dp.length();
    }
    let proj = dv * ((-dp).dot(dv) / dv.dot(dv));
    let step = dv * dt;
    // `math.select(a, b, c)` is `c ? b : a`.
    if proj.length_squared() > step.length_squared() {
        (step + dp).length()
    } else {
        (proj + dp).length()
    }
}

/// coll §5.2: `CollisionPairOverlapSystem.OnUpdate` (`:472`) and `OverlapVolumeJob.Execute` (`:146`), pair by pair.
pub(crate) fn collision_pair_overlap_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 || !w.config.enable_collision {
        return;
    }
    let enable_total_fragmentation =
        w.config.enable_fragmentation && w.config.fragmentation_flags.contains(FragmentationFlags::TOTAL);
    let n4_budget_factor = w.quirks.n4_black_hole_budget_factor;
    for id in live_pairs(w) {
        let Some(pair) = w.pairs.get(id).map(|p| p.pair) else { continue };
        if !has_n_body_member(w, pair.primary) {
            w.queue(CommandBuffer::CollisionPairOverlap, Command::DestroyPair(id));
            continue;
        }
        if !has_n_body_member(w, pair.secondary) {
            end_pair(w, id);
            continue;
        }
        let (Some(pid), Some(sid)) = (pair.primary, pair.secondary) else { continue };
        let (Some(p), Some(s)) = (w.live_body(pid), w.live_body(sid)) else { continue };
        let (pp, rp, vp, mp) = (p.position.value, p.radius.value, p.velocity.value, p.mass.value);
        let (ps, rs, vs) = (s.position.value, s.radius.value, s.velocity.value);
        let primary_is_black_hole = p.tags.contains(Tags::BLACK_HOLE);
        let relv = vs - vp;
        let rel = ps - pp;
        let d = rel.length_squared().sqrt();
        let intersecting = d <= rp + rs;
        let mut combine = d + rs <= rp;
        // quirk kept (port guide §6.1): Combine also fires on the next frame's predicted closest approach, so a body
        // can be swallowed before it touches, and a grazing pass between two frames is missed.
        if !combine {
            combine = closest_distance_during_step(pp, vp, ps, vs, delta) + rs <= rp;
        }
        let Some(pe) = w.pairs.get_mut(id) else { continue };
        let was_touching = pe.pair.flags.is(CollisionFlags(CollisionFlags::INTERSECTING.0 | CollisionFlags::COMBINE.0));
        pe.pair.flags.set_to(CollisionFlags::INTERSECTING, intersecting);
        pe.pair.flags.set_to(CollisionFlags::COMBINE, combine);
        if combine || intersecting {
            let primary_inside_secondary = d + rp <= rs;
            let mut total_fragmentation = false;
            if combine {
                pe.pair.overlap_volume = sphere_volume(rs);
            } else if primary_inside_secondary {
                // quirk kept (port guide §6.1): `+=` (it accumulates frame after frame) and the literal G.
                let speed = math_max((vp - vs).length(), escape_velocity(mp, rp, G_LITERAL));
                pe.pair.overlap_volume += sphere_area(rp) * speed * delta;
                total_fragmentation = enable_total_fragmentation && primary_is_black_hole;
            } else {
                pe.pair.overlap_volume = math_max(0.0, lens_volume(rp, rs, d));
            }
            // quirk kept (port guide §6.1): the normal is f32 (`float3`).
            pe.pair.impact_normal = normalize(ps - pp).as_vec3();
            pe.pair.impact_position = pp + pe.pair.impact_normal.as_dvec3() * rp;
            if total_fragmentation {
                // FR N4 fix: `BudgetFactor = 1`, as the other two triggers set it; US leaves it at 0 (10 pieces).
                let budget_factor = if n4_budget_factor { 1.0 } else { 0.0 };
                let tf = TotalFragmentation { expected_core_fraction: 0.0, explosion_speed: 0.0, budget_factor };
                w.queue(
                    CommandBuffer::CollisionPairOverlap,
                    Command::EditBody(sid, Box::new(move |b| b.total_fragmentation = Some(tf))),
                );
            }
            if !was_touching {
                w.report.push(ReportEvent::ContactStarted { primary: pid, secondary: sid });
            }
            continue;
        }
        pe.pair.overlap_volume = 0.0;
        // Apart and moving apart: the pair ends. Approaching but not touching: it is kept.
        if relv.dot(rel) > 0.0 {
            end_pair(w, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worked_example_closest_distance() {
        // coll §8 frame 1 (data/t03/worked_example.txt): 6378871.373526825 m; frame K: 4.4e6 m.
        let (pp, vp) = (DVec3::ZERO, DVec3::ZERO);
        let d = closest_distance_during_step(pp, vp, DVec3::new(6.9e6, 1.0e6, 0.0), DVec3::new(-1.0e4, 0.0, 0.0), 60.0);
        assert_eq!(d, 6378871.373526825);
        let d = closest_distance_during_step(pp, vp, DVec3::new(5.0e6, 0.0, 0.0), DVec3::new(-1.0e4, 0.0, 0.0), 60.0);
        assert_eq!(d, 4400000.0);
        // coll §7: zero relative velocity gives NaN, so Combine stays false.
        assert!(closest_distance_during_step(pp, vp, DVec3::X, vp, 60.0).is_nan());
        // Separating: the current distance.
        assert_eq!(closest_distance_during_step(pp, vp, DVec3::X * 3.0, DVec3::X, 60.0), 3.0);
    }
}
