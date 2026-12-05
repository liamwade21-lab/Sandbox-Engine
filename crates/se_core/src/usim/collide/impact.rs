//! coll §5.6: `ImpactEventSystem`: each frame's impact energy and heating power (`AddImpactEnergyJob`), then every
//! event's shockwave, crater, opening angle and lifetime (`UpdateImpactJob`; frag §5.2 reads its fragment budget).
//! Destroying an event's entity also ends its pair (coll §5.2's fourth way); that goes to `PostCollisionEvents`.

use glam::{DVec3, Quat};

use super::equations::{
    arc_length_from_chord_length, lens_center, lens_has_intersection, lens_radius, surface_point_world_velocity_at,
    FLOAT_PI,
};
use super::{
    has_n_body_member, live_pairs, CollisionPair, ImpactEvent, ImpactState, IMPACT_HEATING_DECAY_RATE,
    IMPACT_HEATING_EXPANSION_ATTENUATION_RATE, IMPACT_SHOCKWAVE_EJECTION_MULTIPLIER, IMPACT_TERMINATION_THRESHOLD,
};
use crate::usim::config::{math_max, math_min};
use crate::usim::fragment::ImpactFragmentationEvent;
use crate::usim::ids::PairId;
use crate::usim::materials::{math_clamp, math_lerp};
use crate::usim::maths::smoothstep;
use crate::usim::spin::{quat_inverse, rotate_f32};
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// The two bodies of an event as `AddImpactEnergyJob` reads them.
pub(super) struct EnergyGeometry {
    pub primary_position: DVec3,
    pub primary_radius: f64,
    pub primary_rotation: Quat,
    pub secondary_position: DVec3,
    pub secondary_radius: f64,
}

/// coll §5.6: `AddImpactEnergyJob.Execute` (`:148`) for one event whose bodies both exist: `½ AverageSpeed²
/// transferredMass` joules this frame, the heating power, the intersection ring, and the fragment budget's share.
pub(super) fn add_impact_energy(
    impact: &mut ImpactEvent,
    fragmentation: Option<&mut ImpactFragmentationEvent>,
    pair: &CollisionPair,
    g: &EnergyGeometry,
    delta: f64,
) {
    let (pp, rp, ps, rs) = (g.primary_position, g.primary_radius, g.secondary_position, g.secondary_radius);
    let energy = 0.5 * impact.average_speed * impact.average_speed * pair.transferred_mass;
    impact.total_contained_energy += energy;
    impact.energy_per_step = energy;
    let crossing_time = 2.0 * rs / impact.average_speed;
    impact.heating_power = impact.total_contained_energy / math_min(impact.age + delta, crossing_time);
    impact.maximal_reached_heating_power = math_max(impact.maximal_reached_heating_power, impact.heating_power);
    // `math.select` evaluates both sides.
    let ring = lens_has_intersection(pp, rp, ps, rs);
    let ring_radius = lens_radius(rp, rs, (pp - ps).length());
    let ring_center = lens_center(pp, rp, ps, rs);
    impact.intersection_ring_radius = if ring { ring_radius } else { 0.0 };
    impact.intersection_ring_center = if ring { ring_center } else { pair.impact_position };
    impact.body_normal = rotate_f32(quat_inverse(g.primary_rotation), pair.impact_normal);
    impact.deep_impact |= (pp - ps).length() < rp;
    if let Some(f) = fragmentation {
        let share = math_clamp(energy / impact.estimated_total_energy, 0.0, 1.0) * f.estimated_total_fragment_volume;
        f.available_fragment_volume += math_max(share, 0.25 * pair.transferred_volume);
    }
}

/// The bodies of an event as `UpdateImpactJob` reads them (the secondary's fields are zero once it is gone).
struct UpdateGeometry {
    primary_position: DVec3,
    primary_velocity: DVec3,
    primary_radius: f64,
    primary_rotation: Quat,
    primary_spin: DVec3,
    /// `NBody.HasComponent(secondary)`.
    secondary_alive: bool,
    secondary_position: DVec3,
    secondary_velocity: DVec3,
    secondary_radius: f64,
}

/// coll §5.6 (frag §5.2): `UpdateImpactJob.Execute` (`:506`) for one event whose primary is an `NBodyMember`. Returns
/// whether the entity is destroyed.
fn update_impact(
    impact: &mut ImpactEvent,
    fragmentation: Option<&mut ImpactFragmentationEvent>,
    g: &UpdateGeometry,
    delta: f64,
) -> bool {
    let (pp, rp) = (g.primary_position, g.primary_radius);
    let mut inward = 0.0;
    if impact.state == ImpactState::Intersecting {
        // quirk kept (port guide §6.1): `SurfacePointWorldVelocity` gets the scalar `rs − rp` broadcast to a vector
        // (NaN when the radii are equal).
        let surface = surface_point_world_velocity_at(
            DVec3::splat(g.secondary_radius - rp),
            g.primary_spin,
            rp,
            g.primary_rotation,
            g.primary_velocity,
        );
        inward = (g.secondary_velocity - surface).length() * delta;
    }
    let shock_step = impact.shockwave_speed * delta;
    if impact.age > 0.0 {
        impact.main_shockwave_radius = math_max(impact.main_shockwave_radius + shock_step, impact.intersection_ring_radius);
        impact.secondary_shockwave_radius =
            math_max(impact.secondary_shockwave_radius + shock_step - inward, impact.intersection_ring_radius);
    } else {
        impact.main_shockwave_radius = impact.intersection_ring_radius;
        impact.secondary_shockwave_radius = 0.0;
    }
    let mut opening =
        if impact.opening_angle < FLOAT_PI { shock_step / (rp * (impact.opening_angle / 2.0).cos()) } else { 0.0 };
    opening = math_min(opening, FLOAT_PI - impact.opening_angle);
    if let Some(f) = fragmentation {
        let ejected =
            impact.total_contained_energy * opening / impact.estimated_total_energy * f.estimated_total_fragment_volume;
        f.available_fragment_volume += IMPACT_SHOCKWAVE_EJECTION_MULTIPLIER * ejected;
    }
    let ring_angle = 0.5 * arc_length_from_chord_length(rp, 2.0 * impact.intersection_ring_radius);
    impact.opening_angle = math_clamp(impact.opening_angle + opening, ring_angle / rp, FLOAT_PI);
    let arc = impact.opening_angle * rp;
    impact.ejection_velocity =
        math_lerp(impact.initial_ejection_velocity, impact.minimal_ejection_velocity, arc / impact.estimated_final_surface_radius);
    let step = math_min(shock_step, 0.5 * rp);
    let grown = math_lerp(
        impact.main_shockwave_radius,
        impact.max_crater_radius,
        smoothstep(0.0, impact.max_duration, impact.age),
    );
    impact.crater_radius = math_max(impact.crater_radius, grown);
    let threshold = IMPACT_TERMINATION_THRESHOLD * impact.maximal_reached_heating_power;
    let mut destroy = false;
    if impact.state == ImpactState::Intersecting
        && (!g.secondary_alive || !lens_has_intersection(pp, rp, g.secondary_position, g.secondary_radius))
    {
        impact.state = ImpactState::PureExpansion;
    } else if impact.state == ImpactState::PureExpansion {
        let attenuation = IMPACT_HEATING_EXPANSION_ATTENUATION_RATE * step / impact.estimated_final_surface_radius;
        let k = if !impact.particle_impact { 1.0 } else { 4.0 };
        impact.heating_power *= ((0.0 - k) * attenuation).exp();
        impact.shockwave_strength *= (0.0 - attenuation).exp();
        destroy |= impact.age > impact.max_duration && impact.heating_power < threshold;
        if impact.opening_angle >= FLOAT_PI {
            impact.state = ImpactState::Decay;
            destroy |= impact.particle_impact;
        }
    } else {
        destroy |= impact.state != ImpactState::Intersecting && impact.age >= impact.max_duration;
        if !destroy && impact.state == ImpactState::Decay {
            let decay = IMPACT_HEATING_DECAY_RATE * step / arc;
            impact.heating_power *= (0.0 - decay).exp();
            destroy |= impact.age > delta && impact.heating_power < threshold;
        }
    }
    impact.age += delta;
    destroy
}

/// coll §5.6: `AddImpactEnergyJob` over the pairs with a `CollisionPair` and an `ImpactEvent`.
fn add_impact_energy_at(w: &mut UsWorld, id: PairId, delta: f64) {
    let Some(pe) = w.pairs.get(id) else { return };
    let Some(impact) = pe.impact_event else { return };
    let (Some(p), Some(s)) =
        (impact.primary.and_then(|b| w.live_body(b)), impact.secondary.and_then(|b| w.live_body(b)))
    else {
        return;
    };
    let geometry = EnergyGeometry {
        primary_position: p.position.value,
        primary_radius: p.radius.value,
        primary_rotation: p.rotation.value,
        secondary_position: s.position.value,
        secondary_radius: s.radius.value,
    };
    let Some(pe) = w.pairs.get_mut(id) else { return };
    let pair = pe.pair;
    if let Some(impact) = pe.impact_event.as_mut() {
        add_impact_energy(impact, pe.impact_fragmentation_event.as_mut(), &pair, &geometry, delta);
    }
}

/// coll §5.6: `UpdateImpactJob` over every entity with an `ImpactEvent` (with or without its `CollisionPair`).
fn update_impact_at(w: &mut UsWorld, id: PairId, delta: f64) {
    let Some(impact) = w.pairs.get(id).and_then(|p| p.impact_event) else { return };
    let primary = impact.primary.filter(|_| has_n_body_member(w, impact.primary)).and_then(|b| w.live_body(b));
    let Some(p) = primary else {
        w.queue(CommandBuffer::PostCollisionEvents, Command::DestroyPair(id));
        return;
    };
    let secondary = impact.secondary.filter(|_| has_n_body_member(w, impact.secondary)).and_then(|b| w.live_body(b));
    let geometry = UpdateGeometry {
        primary_position: p.position.value,
        primary_velocity: p.velocity.value,
        primary_radius: p.radius.value,
        primary_rotation: p.rotation.value,
        primary_spin: p.angular_velocity.value,
        secondary_alive: secondary.is_some(),
        secondary_position: secondary.map_or(DVec3::ZERO, |s| s.position.value),
        secondary_velocity: secondary.map_or(DVec3::ZERO, |s| s.velocity.value),
        secondary_radius: secondary.map_or(0.0, |s| s.radius.value),
    };
    let Some(pe) = w.pairs.get_mut(id) else { return };
    let Some(impact) = pe.impact_event.as_mut() else { return };
    if update_impact(impact, pe.impact_fragmentation_event.as_mut(), &geometry, delta) {
        w.queue(CommandBuffer::PostCollisionEvents, Command::DestroyPair(id));
    }
}

/// coll §5.6: `ImpactEventSystem.OnUpdate` (`:985`): returns while paused (`Tweakables.Instance` always exists here).
/// Its first loop makes the visual effects and honours `PauseOnCollision`: the game's side, not physics.
pub(crate) fn impact_event_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 {
        return;
    }
    for id in live_pairs(w) {
        add_impact_energy_at(w, id, delta);
    }
    for id in w.pairs.ids() {
        update_impact_at(w, id, delta);
    }
}
