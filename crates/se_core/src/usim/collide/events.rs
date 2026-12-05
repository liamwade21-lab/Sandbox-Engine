//! coll §5.5: `CollisionEventsSystem`: the first frame a pair moves mass, its entity gets an `ImpactEvent` (with the
//! `ImpactEventStart` signal) and, when the primary can fragment and the secondary attracts, an
//! `ImpactFragmentationEvent` (frag §5.1). Both go through the `CollisionEvents` buffer.

use super::equations::{
    estimated_crater_diameter, estimated_crater_radius, fragment_distribution, lens_radius, normalize, shockwave_speed,
    surface_gravity_acceleration, total_fragment_volume, utilities_scale, velocity_to_reach_altitude,
};
use super::{live_pairs, pair_bodies, ImpactEvent, ImpactState, IMPACT_BUDGET_MULTIPLIER, SHOCKWAVE_NOMINAL_SPEED};
use crate::usim::body::Tags;
use crate::usim::config::{cs_double_to_int, math_max, math_min, G_VMIN};
use crate::usim::fragment::ImpactFragmentationEvent;
use crate::usim::materials::math_lerp;
use crate::usim::maths::sphere_volume;
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::spin::{quat_inverse, rotate_f32};
use crate::usim::world::{Command, CommandBuffer, PairEntity, UsWorld};

/// `Constants.Particles.HARDNESS_DENSITY_WINDOW` (`Constants.cs:972`): `Vector2(1500f, 2000f)`.
const HARDNESS_DENSITY_WINDOW: (f32, f32) = (1500.0, 2000.0);

/// coll §5.5: `OnUpdate`'s `MaxFragmentCount` (`:510-511`); FR T1.5's guard with its switch.
fn max_fragment_count(w: &UsWorld, quirks: &Quirks) -> i32 {
    let events = w.pairs.iter().filter(|(_, p)| p.impact_event.is_some() && p.impact_fragmentation_event.is_some()).count();
    let n = (events as i32).max(1);
    let count = cs_double_to_int(0.5 * IMPACT_BUDGET_MULTIPLIER * w.budget.max_non_attracting / n as f64);
    if quirks.t1_5_max_fragment_count_guard {
        // FR T1.5 fix: at least 10 (the dead NBody path's floor), so 0 gives no infinite range and no NaN volume.
        return count.max(10);
    }
    // coll §5.5 (US): no floor.
    // quirk kept (port guide §6.1) with the switch off: `MaxFragmentCount` 0 gives NaN volumes and no fragments.
    count
}

/// coll §5.5: `CollisionEventsSystem.OnUpdate` (`:502`) and `CreateImpactJob.Execute` (`:161`), for every pair with a
/// `CollisionPair` and no `ImpactEvent`, in rising index order.
pub(crate) fn collision_events_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    let g = w.config.g;
    if delta <= 0.0 || !w.config.enable_collision {
        return;
    }
    let quirks = w.quirks;
    let max_fragment_count = max_fragment_count(w, &quirks);
    for id in live_pairs(w) {
        let Some(pe) = w.pairs.get(id) else { continue };
        if pe.impact_event.is_some() {
            continue;
        }
        let pair = pe.pair;
        let Some((pid, sid)) = pair_bodies(w, &pair) else { continue };
        let (Some(p), Some(s)) = (w.live_body(pid), w.live_body(sid)) else { continue };
        if pair.transferred_mass <= 0.0 || p.tags.contains(Tags::BLACK_HOLE) || s.tags.contains(Tags::BLACK_HOLE) {
            continue;
        }
        let (vp, pp, rp, qp) = (p.velocity.value, p.position.value, p.radius.value, p.rotation.value);
        let (vs, ps, rs, rho_s) = (s.velocity.value, s.position.value, s.radius.value, s.density.value);
        let secondary_fragments = s.tags.contains(Tags::CAN_FRAGMENT);
        let fragmentation = p.tags.contains(Tags::CAN_FRAGMENT) && s.attractor.is_some();
        // The masses before this frame's transfer; the primary's velocity is already the merged one.
        let mp = p.mass.value - pair.transferred_mass;
        let ms = s.mass.value + pair.transferred_mass;
        if ms <= 0.0 {
            continue;
        }
        let body_normal = rotate_f32(quat_inverse(qp), pair.impact_normal);
        let center_of_mass = (pp * mp + ps * ms) / (mp + ms);
        let center_of_mass_velocity = (vp * mp + vs * ms) / (mp + ms);
        let surface_g = surface_gravity_acceleration(mp, rp, g);
        let speed = (vs - vp).length();
        let average_speed = speed + 0.5 * (surface_g * rs).sqrt();
        let energy = 0.5 * ms * average_speed * average_speed;
        // quirk kept (port guide §6.1): the hardness reads the stale `Density`; 0 below 1500 kg/m³ with no
        // `CanFragment` gives no crater, surface heat or influence.
        let mut hardness =
            utilities_scale(rho_s, HARDNESS_DENSITY_WINDOW.0 as f64, HARDNESS_DENSITY_WINDOW.1 as f64, 0.0, 1.0);
        if secondary_fragments {
            hardness = math_max(hardness, 0.5);
        }
        let shock = shockwave_speed(average_speed, 1.0 - hardness);
        let surface_radius = 0.5 * estimated_crater_diameter(energy);
        let max_duration = 2.0 * surface_radius / shock;
        let max_crater = estimated_crater_radius(mp, rp, ms, rs, average_speed);
        let crater = if delta > max_duration { max_crater } else { lens_radius(rp, rs, (pp - ps).length()) };
        let start = math_min(0.5 * (g * mp / (rp * rp) * surface_radius).sqrt(), average_speed);
        // quirk kept (port guide §6.1): the ejection lerp is unclamped and `vmin` uses `6.67E-11`.
        let ejection = math_lerp(start, average_speed, ms / mp);
        let minimal = math_max(velocity_to_reach_altitude(mp, rp, rp + 0.01 * rp, G_VMIN), 0.1 * speed);
        let ejection = math_max(ejection, minimal);
        let impact = ImpactEvent {
            primary: Some(pid),
            secondary: Some(sid),
            state: ImpactState::Intersecting,
            body_normal_initial: body_normal,
            body_normal,
            world_normal_initial: normalize(ps - pp).as_vec3(),
            average_speed,
            impactor_mass: ms,
            deep_impact: false,
            particle_impact: !secondary_fragments,
            center_of_mass,
            center_of_mass_velocity,
            estimated_total_energy: energy,
            hardness,
            shockwave_strength: average_speed / SHOCKWAVE_NOMINAL_SPEED * hardness,
            shockwave_speed: shock,
            estimated_final_surface_radius: surface_radius,
            crater_radius: crater,
            max_crater_radius: max_crater,
            max_duration,
            ejection_velocity: ejection,
            initial_ejection_velocity: ejection,
            minimal_ejection_velocity: minimal,
            ..Default::default()
        };
        // frag §5.1: the fragment budget, from the raw `speed`.
        let fragment_event = fragmentation.then(|| {
            let volume = math_max(total_fragment_volume(rp, mp, ms, speed), 0.25 * sphere_volume(rs));
            ImpactFragmentationEvent {
                fragment_volume_range: fragment_distribution(volume, max_fragment_count),
                estimated_total_fragment_volume: volume,
                available_fragment_volume: 0.0,
                ..Default::default()
            }
        });
        w.report.push(ReportEvent::ImpactStarted {
            primary: pid,
            secondary: sid,
            estimated_total_energy: energy,
            average_speed,
            hardness,
            max_crater_radius: max_crater,
        });
        // `AddComponent<ImpactEvent>`, `AddComponent<ImpactEventStart>`, `AddBuffer<TransferredSurfaceMaterial>` (the
        // buffer is `PairEntity::transferred_surface_material`, there from the start: its presence is the
        // `ImpactEvent`'s), and the optional `ImpactFragmentationEvent`.
        let add = Box::new(move |pe: &mut PairEntity| {
            pe.impact_event = Some(impact);
            pe.impact_event_start = true;
            pe.impact_fragmentation_event = fragment_event;
        });
        w.queue(CommandBuffer::CollisionEvents, Command::EditPair(id, add));
    }
}
