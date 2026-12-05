//! Collisions: detection, overlap, friction, mass transfer, impact events and energy, material transfer (port guide §4
//! step 7; coll §5.1-§5.7, mat §5.8).
//!
//! US has no bounce: a collision is a gradual merge. Each frame the primary takes the part of the secondary that
//! overlaps it, with that part's momentum and spin; a secondary with nothing left is removed (`KillReason.Collision`).
//! The group runs once per frame with `delta = AdvanceTime`, in `frame`'s order, with the command buffers between.
//!
//! This file holds the data types, the `Tweakables` the group reads, and the systems' entry points. The systems are
//! split by the spec's sub-steps: `detect` (§5.1, §5.7), `overlap` (§5.2), `friction` (§5.3), `transfer` (§5.4 and
//! mat §5.8), `events` (§5.5) and `impact` (§5.6); `equations` holds the `Equations`, `Utilities` and `MathS` maths
//! they share (fragmentation calls it too).

mod detect;
pub(crate) mod equations;
mod events;
mod friction;
mod impact;
mod overlap;
mod transfer;
#[cfg(test)]
mod tests;

use glam::{DVec3, Vec3};

use crate::usim::body::Body;
use crate::usim::ids::{BodyId, KillReason, PairId};
use crate::usim::world::{Command, CommandBuffer, UsWorld};

pub(crate) use detect::{collision_detection_system, collision_mask_system};
pub(crate) use events::collision_events_system;
pub(crate) use friction::collision_friction_system;
pub(crate) use impact::impact_event_system;
pub(crate) use overlap::collision_pair_overlap_system;
pub(crate) use transfer::{transfer_mass_system, transfer_material_system};

// ---- Tweakables (coll §6.3; `Tweakables.cs:91-107`, doubles; the level1 values equal the C# defaults) ----------------

/// `Tweakables.ShockwaveNominalSpeed` (m/s).
const SHOCKWAVE_NOMINAL_SPEED: f64 = 2000.0;
/// `Tweakables.ImpactBudgetMultiplier`.
const IMPACT_BUDGET_MULTIPLIER: f64 = 1.0;
/// `Tweakables.ImpactShockwaveEjectionMultiplier`.
const IMPACT_SHOCKWAVE_EJECTION_MULTIPLIER: f64 = 0.2;
/// `Tweakables.ImpactHeatingExpansionAttenuationRate`.
const IMPACT_HEATING_EXPANSION_ATTENUATION_RATE: f64 = 4.0;
/// `Tweakables.ImpactHeatingDecayRate`.
const IMPACT_HEATING_DECAY_RATE: f64 = 0.5;
/// `Tweakables.ImpactTerminationThreshold`.
const IMPACT_TERMINATION_THRESHOLD: f64 = 0.001;

// ---- Data types (coll §3) --------------------------------------------------------------------------------------------

/// `MajorCollider` (coll §3): on every celestial; presence is the tag, the sphere is rebuilt every frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MajorCollider {
    pub bounding_sphere_center: DVec3,
    pub bounding_sphere_radius: f64,
}

/// `CollisionFlags` (`CollisionFlags.cs`, a byte bit set).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CollisionFlags(pub u8);

impl CollisionFlags {
    pub const INTERSECTING: CollisionFlags = CollisionFlags(1);
    pub const COMBINE: CollisionFlags = CollisionFlags(2);
    pub const IMPACT: CollisionFlags = CollisionFlags(4);
    pub const COMPLEX: CollisionFlags = CollisionFlags(8);

    /// `CollisionPair.Is(mask)`: any bit of `mask`.
    pub fn is(self, mask: CollisionFlags) -> bool {
        self.0 & mask.0 != 0
    }

    pub fn set(&mut self, mask: CollisionFlags) {
        self.0 |= mask.0;
    }

    pub fn unset(&mut self, mask: CollisionFlags) {
        self.0 &= !mask.0;
    }

    /// The `Intersecting` / `Combine` property setters.
    pub fn set_to(&mut self, mask: CollisionFlags, on: bool) {
        if on {
            self.set(mask);
        } else {
            self.unset(mask);
        }
    }
}

/// `CollisionPair.hash`: the key detection's hashmap dedupes pairs by (coll §5.1; FR T1.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PairKey {
    /// US: `CantorHash(index_a, index_b)`, Int32 arithmetic that wraps, widened to `long`; the Version is ignored.
    Cantor(i64),
    /// FR T1.4's fix: the ordered pair of the full ids (Index and Version), the lower first.
    Ids(BodyId, BodyId),
}

impl Default for PairKey {
    fn default() -> Self {
        PairKey::Cantor(0)
    }
}

/// `CollisionPair` (coll §3), on the pair entity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CollisionPair {
    /// The body that absorbs (the larger radius, coll §5.1; the larger mass with FR N1's fix).
    pub primary: Option<BodyId>,
    pub secondary: Option<BodyId>,
    pub hash: PairKey,
    /// f32: `(float3)normalize(pos_s - pos_p)`.
    pub impact_normal: Vec3,
    pub impact_position: DVec3,
    pub overlap_volume: f64,
    pub transferred_mass: f64,
    pub transferred_volume: f64,
    pub projected_steps: i32,
    pub flags: CollisionFlags,
    /// The entity's `CollisionPair` was removed (`RemoveComponent<CollisionPair>`, coll §5.2): the entity holds only its
    /// `ImpactEvent`, which decays until `ImpactEventSystem` destroys it. No query of a `CollisionPair` sees it.
    pub removed: bool,
}

/// `ImpactState` (a byte).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImpactState {
    #[default]
    Intersecting,
    PureExpansion,
    Decay,
}

/// `ImpactEvent` (coll §3, §5.5; frag §3), on the pair entity. Doubles except the three f32 normals.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImpactEvent {
    /// The body that absorbs (the pair's primary).
    pub primary: Option<BodyId>,
    pub secondary: Option<BodyId>,
    pub shockwave_speed: f64,
    pub total_contained_energy: f64,
    pub impactor_mass: f64,
    pub energy_per_step: f64,
    pub heating_power: f64,
    pub maximal_reached_heating_power: f64,
    pub hardness: f64,
    pub shockwave_strength: f64,
    pub estimated_final_surface_radius: f64,
    pub crater_radius: f64,
    pub max_crater_radius: f64,
    pub max_duration: f64,
    pub age: f64,
    pub estimated_total_energy: f64,
    pub body_normal_initial: Vec3,
    pub body_normal: Vec3,
    pub average_speed: f64,
    pub center_of_mass: DVec3,
    pub center_of_mass_velocity: DVec3,
    pub ejection_velocity: f64,
    pub initial_ejection_velocity: f64,
    pub minimal_ejection_velocity: f64,
    pub deep_impact: bool,
    pub particle_impact: bool,
    pub opening_angle: f64,
    pub main_shockwave_radius: f64,
    pub secondary_shockwave_radius: f64,
    pub intersection_ring_center: DVec3,
    pub intersection_ring_radius: f64,
    pub world_normal_initial: Vec3,
    pub state: ImpactState,
}

// ---- What the systems share ------------------------------------------------------------------------------------------

/// The pair entities that still have their `CollisionPair`, in rising index order (the port's chunk order).
fn live_pairs(w: &UsWorld) -> Vec<PairId> {
    w.pairs.iter().filter(|(_, p)| !p.pair.removed).map(|(id, _)| id).collect()
}

/// A body in the simulation with `NBodyMember` (`memberLookup.HasComponent`; `Entity.Null` has none).
fn has_n_body_member(w: &UsWorld, id: Option<BodyId>) -> bool {
    id.and_then(|id| w.live_body(id)).is_some_and(|b| b.n_body_member.is_some())
}

/// Both bodies of a pair, when they exist (`EntityExists` / a lookup that finds them).
fn pair_bodies(w: &UsWorld, pair: &CollisionPair) -> Option<(BodyId, BodyId)> {
    let (p, s) = (pair.primary?, pair.secondary?);
    (w.live_body(p).is_some() && w.live_body(s).is_some()).then_some((p, s))
}

/// `commands.AddComponent(body, DestroyEntity { reason })`, played at `buffer` (an existing one takes the new reason).
fn queue_destroy_entity(w: &mut UsWorld, buffer: CommandBuffer, id: BodyId, reason: KillReason) {
    let kill = Box::new(move |b: &mut Body| b.destroy_entity = Some(reason));
    w.queue(buffer, Command::EditBody(id, kill));
}
