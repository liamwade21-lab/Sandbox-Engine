//! stars §5.5: `StellarCollisionSystem` (`StellarCollisionSystem.cs:122, :414, :441`), first in the fragmentation
//! group: each impact event either triggers a supernova (a deep overlap with a body above 10 % of the star's mass) or
//! makes the star ease to its new table values.

use glam::DVec3;

use super::extended_isochrone_fraction;
use crate::usim::body::Tags;
use crate::usim::config::FragmentationFlags;
use crate::usim::ids::BodyId;
use crate::usim::maths::sphere_volume;
use crate::usim::world::UsWorld;

/// stars §5.5: `Equations.Sphere.Lens.Volume(r1, r2, d)` (`DOTS/Equations.cs:598`): the two-cap formula with the f32
/// π and `math.pow(x, 2.0)`, 0 when the spheres do not touch.
// quirk kept (port guide §6.3): valid for a partial overlap only; one sphere inside the other can give a negative
// volume, and coincident centres divide by 0.
pub(crate) fn lens_volume(r1: f64, r2: f64, d: f64) -> f64 {
    if d >= r1 + r2 {
        return 0.0;
    }
    3.1415927410125732 * (r1 + r2 - d).powf(2.0) * (d * d + 2.0 * d * r2 - 3.0 * r2 * r2 + 2.0 * d * r1 + 6.0 * r2 * r1 - 3.0 * r1 * r1)
        / (12.0 * d)
}

/// The two bodies of an impact event as `StellarCollisionJob` reads them: whether each is a black hole or a star.
struct Side {
    id: BodyId,
    black_hole: bool,
    star: bool,
    position: DVec3,
    radius: f64,
    mass: f64,
    age: f64,
}

/// stars §5.5: `StellarCollisionSystem.OnUpdate` (gates: time runs, `EnableFragmentation`, the `Impact` fragmentation
/// flag and an `ImpactEvent` somewhere): `ResetAffectedJob`, then `StellarCollisionJob` over every impact event (live
/// or ended, rising entity order). With FR T3.7 the reset runs on every running frame.
pub(crate) fn stellar_collision_system(w: &mut UsWorld) {
    let running = w.state.advance_time > 0.0;
    let gates = running && w.config.enable_fragmentation && w.config.fragmentation_flags.contains(FragmentationFlags::IMPACT);
    let events: Vec<(Option<BodyId>, Option<BodyId>)> =
        w.pairs.iter().filter_map(|(_, p)| p.impact_event.as_ref()).map(|e| (e.primary, e.secondary)).collect();
    let runs = gates && !events.is_empty();
    // FR T3.7 fix: the reset on every running frame, outside the fragmentation gate.
    // quirk kept (port guide §6.3) with the switch off: the flag is reset only when the system runs (it is sticky).
    let reset = if w.quirks.t3_7_affected_by_collision { running } else { runs };
    if reset {
        for id in w.live_ids() {
            let Some(b) = w.body_mut(id) else { continue };
            if b.n_body_member.is_some() && b.tags.contains(Tags::RADIATION_SOURCE) {
                if let Some(s) = b.stellar_state.as_mut() {
                    s.affected_by_collision = false;
                }
            }
        }
    }
    if !runs {
        return;
    }
    for (primary, secondary) in events {
        stellar_collision_job(w, primary, secondary);
    }
}

/// stars §5.5: `StellarCollisionJob.Execute` (`:414`) for one impact event.
fn stellar_collision_job(w: &mut UsWorld, primary: Option<BodyId>, secondary: Option<BodyId>) {
    let side = |id: Option<BodyId>| {
        let id = id?;
        let b = w.live_body(id)?;
        let black_hole = b.tags.contains(Tags::BLACK_HOLE);
        Some(Side {
            id,
            black_hole,
            star: !black_hole && b.stellar_state.is_some(),
            position: b.position.value,
            radius: b.radius.value,
            mass: b.mass.value,
            age: b.age.value,
        })
    };
    // `Position, Radius, Mass` on both: a destroyed secondary skips the event.
    let (Some(p), Some(s)) = (side(primary), side(secondary)) else { return };
    if !(p.star || s.star) {
        return;
    }
    if p.star {
        let (other_is_star, other_is_bh) = (s.star, s.black_hole);
        handle_collision(w, &p, &s, other_is_star, other_is_bh);
    } else {
        handle_collision(w, &s, &p, false, p.black_hole);
    }
}

/// stars §5.5: `HandleCollision` (`:441`).
fn handle_collision(w: &mut UsWorld, star: &Side, other: &Side, other_is_star: bool, other_is_bh: bool) {
    let d = (star.position - other.position).length();
    let lens = lens_volume(star.radius, other.radius, d);
    let v_s = sphere_volume(star.radius);
    let v_o = sphere_volume(other.radius);
    let violent = lens > 0.1 * (v_s + v_o) && other.mass > 0.1 * star.mass;
    // Old low-mass stars do not explode (every body has an `Age`).
    let protected = extended_isochrone_fraction(star.age, star.mass).is_some_and(|f| f < 1.0);
    let mut flag = |id: BodyId, explode: bool| {
        if let Some(st) = w.body_mut(id).and_then(|b| b.stellar_state.as_mut()) {
            if explode {
                // `Realistic` is cleared in the ECS only; the managed `Celestial` keeps its own until `Devolve`.
                st.supernova_triggered = true;
                st.realistic = false;
            } else {
                st.affected_by_collision = true;
            }
        }
    };
    let explode = !protected && violent && !other_is_bh;
    flag(star.id, explode);
    if other_is_star {
        flag(other.id, explode);
    }
}
