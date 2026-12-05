//! coll §5.4: `TransferMassSystem`, the merge itself (pairs sorted by `m_P + m_S`, one after another), and mat §5.8:
//! `TransferMaterialSystem`, the bucket move that makes the merge's mass last.

use super::equations::{max_spin_rate, moment_of_inertia, normalize, utilities_mass};
use super::{live_pairs, pair_bodies, queue_destroy_entity, CollisionFlags};
use crate::usim::body::Tags;
use crate::usim::config::math_max;
use crate::usim::ids::{BodyId, KillReason, PairId};
use crate::usim::materials::{cs_compare, guard_mass, math_clamp, transfer_material};
use crate::usim::maths::sphere_volume;
use crate::usim::report::ReportEvent;
use crate::usim::spin::{math_s_rotate, quat_inverse};
use crate::usim::surface::TransferredSurfaceMaterial;
use crate::usim::world::{CommandBuffer, UsWorld};

/// coll §5.4: `CollisionPairComparer` under `SortListJob`: ascending by `m_P + m_S` at sort time (`double.CompareTo`;
/// a missing body counts as NaN, which sorts first). Unity's list sort is unstable; the port sorts stably on rising
/// index [assumed equal for the small lists of a throw: Unity's introsort uses insertion sort below 16 elements].
fn sorted_by_mass_sum(w: &UsWorld, pairs: Vec<PairId>) -> Vec<PairId> {
    let mass = |id: Option<BodyId>| id.and_then(|b| w.live_body(b)).map_or(f64::NAN, |b| b.mass.value);
    let mut keyed: Vec<(f64, PairId)> = pairs
        .into_iter()
        .filter_map(|id| w.pairs.get(id).map(|p| (mass(p.pair.primary) + mass(p.pair.secondary), id)))
        .collect();
    keyed.sort_by(|a, b| cs_compare(a.0, b.0));
    keyed.into_iter().map(|(_, id)| id).collect()
}

/// coll §5.4: `TransferMassSystem.OnUpdate` (`:860`) and `TransferMassJobSorted.Execute` (`:338`). Each pair reads the
/// masses the pairs before it left. The unsorted `TransferMassJob` is never scheduled (port guide §1.3).
// quirk kept (port guide §6.1, FR N3): the primary's position never moves toward the mass it swallows; the secondary
// keeps its velocity, spin and radius; and the `Mass.value` written here is replaced by the bucket sum next frame.
pub(crate) fn transfer_mass_system(w: &mut UsWorld) {
    if w.state.advance_time <= 0.0 {
        return;
    }
    let g = w.config.g;
    let quirks = w.quirks;
    for id in sorted_by_mass_sum(w, live_pairs(w)) {
        let Some(pair) = w.pairs.get(id).map(|p| p.pair) else { continue };
        let combine = pair.flags.is(CollisionFlags::COMBINE);
        if pair.overlap_volume <= 0.0 && !combine {
            if let Some(pe) = w.pairs.get_mut(id) {
                pe.pair.transferred_mass = 0.0;
                pe.pair.transferred_volume = 0.0;
            }
            continue;
        }
        let Some((pid, sid)) = pair_bodies(w, &pair) else { continue };
        let (Some(p), Some(s)) = (w.live_body(pid), w.live_body(sid)) else { continue };
        let (mp_old, tp, pp, rp, vp, qp, wp) =
            (p.mass.value, p.mass.transferred_mass, p.position.value, p.radius.value, p.velocity.value, p.rotation.value, p.angular_velocity.value);
        let (ms, ts, ps, rs, vs, qs, ws) =
            (s.mass.value, s.mass.transferred_mass, s.position.value, s.radius.value, s.velocity.value, s.rotation.value, s.angular_velocity.value);
        // A `Momentumless` secondary gives mass but no momentum or angular momentum.
        let mom = if s.tags.contains(Tags::MOMENTUMLESS) { 0.0 } else { 1.0 };
        let mp_full = mp_old + tp;
        let rho_p = mp_full / sphere_volume(rp);
        if mp_old <= 0.0 {
            continue;
        }
        let ms_full = ms + ts;
        let rho_s = ms_full / sphere_volume(rs);
        let inside = rho_s * pair.overlap_volume;
        // quirk kept (port guide §6.1): `Utilities.Mass` here and `Sphere.Volume` above differ by 1e-10.
        let outside = utilities_mass(rs, rho_s) - inside;
        let dm = if combine { ms } else { math_clamp(ms - outside, 0.0, ms) };
        let momentum = vp * mp_old + vs * dm * mom;
        let slice_spin = math_s_rotate(qs, ws * moment_of_inertia(rs, dm)) + (ps - pp).cross(vs - vp) * dm;
        let spin_momentum = wp * moment_of_inertia(rp, mp_full) + math_s_rotate(quat_inverse(qp), slice_spin * mom);
        let mp = mp_old + dm;
        let ms_new = math_max(0.0, ms - dm);
        let vp_new = momentum / mp;
        let inertia_mass = if quirks.n2_merge_spin_inertia {
            // FR N2 fix: the post-merge moment of inertia (the new mass; the new radius is not known here).
            mp_full + dm
        } else {
            // coll §5.4 (US): the pre-merge moment of inertia (old mass, old radius).
            mp_full
        };
        let mut wp_new = spin_momentum / moment_of_inertia(rp, inertia_mass);
        // The cap reads the new mass and the old density.
        let cap = 4.0 * max_spin_rate(rp, mp, rho_p, g);
        if wp_new.length() > cap {
            wp_new = normalize(wp_new) * math_max(cap, wp.length());
        }
        if let Some(s) = w.body_mut(sid) {
            s.mass.value = guard_mass(ms_new, ms, &quirks);
            s.mass.transferred_mass = ts + dm;
        }
        if let Some(p) = w.body_mut(pid) {
            // The primary's `transferredMass` is unchanged.
            p.mass.value = guard_mass(mp, mp_old, &quirks);
            p.velocity.value = vp_new;
            p.angular_velocity.value = wp_new;
        }
        let rho_mix = (rho_p * mp_full + rho_s * ms_full) / (mp_full + ms_full);
        if let Some(pe) = w.pairs.get_mut(id) {
            pe.pair.transferred_volume = dm / rho_mix;
            pe.pair.transferred_mass = dm;
        }
        if dm > 0.0 {
            w.report.push(ReportEvent::MassMoved { from: sid, to: pid, mass: dm });
        }
        if ms_new <= 0.0 {
            // US queues `DestroyEntity` again for a secondary an earlier pair already emptied (harmless); the report is
            // ours: only the pair that took the last of it says it was absorbed.
            queue_destroy_entity(w, CommandBuffer::PostCollisionEvents, sid, KillReason::Collision);
            if ms > 0.0 {
                w.report.push(ReportEvent::Absorbed { primary: pid, secondary: sid, reason: KillReason::Collision });
            }
        }
    }
}

/// mat §5.8: `TransferMaterialSystem.OnUpdate` (`:173`) and `TransferMaterialJobSorted.Execute` (`:38`): each pair's
/// `transferredMass` leaves the secondary's buckets for the primary's, pairs sorted as in `TransferMassSystem`; a
/// secondary with no bucket left gets `DestroyEntity { Collision }`. FR T3.6's collision half with its switch.
pub(crate) fn transfer_material_system(w: &mut UsWorld) {
    if w.state.advance_time <= 0.0 {
        return;
    }
    let quirks = w.quirks;
    let pairs: Vec<PairId> = live_pairs(w)
        .into_iter()
        .filter(|&id| {
            // FR T3.6 fix: every `CollisionPair`, the `TransferredSurfaceMaterial` buffer optional.
            // US: the query needs that buffer, which only `CreateImpactJob` adds, with the `ImpactEvent`: black-hole
            // pairs and pairs whose event has ended are skipped, and their mass change is undone next frame.
            // quirk kept (port guide §6.1) with the switch off: the merge's `Mass.value` is overwritten by the bucket sum.
            quirks.t3_6_black_hole_mass_gain || w.pairs.get(id).is_some_and(|p| p.impact_event.is_some())
        })
        .collect();
    // P7 (stars §5.7): the black-hole half of FR T3.6 joins here (the hole's buckets take the victim's materials).
    for id in sorted_by_mass_sum(w, pairs) {
        // SI §5.7: the pair's `TransferredSurfaceMaterial` buffer is cleared here every frame and filled below.
        let Some(pair) = w.pairs.get_mut(id).map(|p| {
            p.transferred_surface_material.clear();
            p.pair
        }) else {
            continue;
        };
        if pair.transferred_mass <= 0.0 {
            continue;
        }
        let Some((pid, sid)) = pair_bodies(w, &pair) else { continue };
        // A body without a bucket buffer is skipped; the port has no empty buffer apart from none (as `thermal`).
        let buffers = |id| w.live_body(id).is_some_and(|b| !b.material_buckets.is_empty());
        if !buffers(sid) || !buffers(pid) {
            continue;
        }
        let Some(s) = w.body_mut(sid) else { continue };
        let mut secondary = std::mem::take(&mut s.material_buckets);
        let secondary_mass = s.mass.value;
        // SI §5.7: `surfaces.HasComponent(primary)`: a primary with a `Surface` lists the surface-simulated materials.
        let moved = w.body_mut(pid).and_then(|p| {
            let has_surface = p.surface.is_some();
            transfer_material(&mut secondary, &mut p.material_buckets, pair.transferred_mass, has_surface)
        });
        if let Some(s) = w.body_mut(sid) {
            s.material_buckets = secondary;
        }
        let Some(moved) = moved else { continue };
        if moved.secondary_emptied {
            queue_destroy_entity(w, CommandBuffer::PostCollisionEvents, sid, KillReason::Collision);
            // Reported once: `TransferMassSystem` already reported a secondary it took to zero mass.
            if secondary_mass > 0.0 {
                w.report.push(ReportEvent::Absorbed { primary: pid, secondary: sid, reason: KillReason::Collision });
            }
        }
        if let Some(pe) = w.pairs.get_mut(id) {
            pe.transferred_surface_material = moved
                .surface_material
                .iter()
                .map(|&(material_id, mass)| TransferredSurfaceMaterial { material_id, mass })
                .collect();
            pe.pair.transferred_mass = 0.0;
        }
    }
}
