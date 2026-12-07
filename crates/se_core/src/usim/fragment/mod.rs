//! Impact and total fragmentation, fragment instantiation, the body budget (port guide §4 steps 9, 10; frag §5.0-§5.3,
//! §5.5-§5.8, §5.11).
//!
//! This file holds the data types, the tunables the systems read, and the one place a fragment entity is made
//! (`EntityTypeFactory.CreateFragment`, frag §3). The systems are split by the spec's sub-steps: `budget` (§5.11),
//! `total` (§5.5), `impact` (§5.3; the trigger §5.1 and the budget growth §5.2 are the collision group's) and
//! `instantiate` (§5.6). Particle decay, which ends fragments (§5.7), is `particles`.
//!
//! Fragments are made by the creators queueing on `CommandBuffer::Fragmentation`, which `frame` plays after the whole
//! `FragmentationGroup` (total before impact, frag §4): the order of creation fixes the entity ids, and the ids seed
//! the random streams (frag §5.0). Every fragment is the archetype of frag §3: 4th-order Hermite, `Attracted` and
//! `CanCollide` only (it feels gravity, never pulls, and only merges into major bodies, coll §5.1).
//!
//! Tier boundaries (marked where they meet this code): surface shedding (`SurfaceFragmentationSystem`, frag §5.4) is
//! `shedding`'s and explosion fragmentation (expl §5.7) `explosion`'s, both through `fragment_body`; volatilization
//! (frag §5.9-§5.10) is `volatilization`; stellar collisions (stars §5.5) are P7b.

mod budget;
mod impact;
mod instantiate;
mod total;
#[cfg(test)]
mod tests;
mod volatilization;

use glam::{DVec3, Quat};

use crate::usim::body::{Body, BodyKind, BudgetContext};
use crate::usim::ids::BodyId;
use crate::usim::materials::{guard_density, guard_mass, guard_radius, math_lerp};
use crate::usim::particles::Expansivity;
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;
use crate::usim::rng::{DotNetRandom, NRandom};
use crate::usim::thermal::Temperature;
use crate::usim::world::{Command, CommandBuffer, UsWorld};

pub(crate) use budget::update_budget_system;
pub(crate) use impact::impact_event_fragmentation_system;
pub(crate) use instantiate::instantiate_fragment_system;
#[cfg(test)]
pub(crate) use instantiate::instantiate_recorded;
pub(crate) use total::{break_up, total_fragmentation_system};
pub(crate) use volatilization::volatilization_system;

// ---- Tunables (frag §6; `Tweakables` serialized in `level1`, `NBodyOptions` plain C#) ----------------------------------

/// `Tweakables.TemperatureRandomization`.
const TEMPERATURE_RANDOMIZATION: f64 = 0.5;
/// `Tweakables.DensityGroupDivider`.
const DENSITY_GROUP_DIVIDER: f64 = 0.6666;
/// `Tweakables.DensityGroup_1_Lower` / `_Upper`.
const DENSITY_GROUP_1: (f64, f64) = (0.95, 1.0);
/// `Tweakables.DensityGroup_2_Lower` / `_Upper`.
const DENSITY_GROUP_2: (f64, f64) = (0.1, 0.25);
/// `ImpactFragmentationJob.SpinRateFactor`, hard-coded in `OnUpdate`.
const SPIN_RATE_FACTOR: f64 = 1.0;
/// `NBodyOptions.TotalFragmentationBudgetFactor`.
const TOTAL_FRAGMENTATION_BUDGET_FACTOR: f64 = 0.75;
/// `NBodyOptions.TotalFragmentationFragmentDensityFactor`.
const TOTAL_FRAGMENTATION_FRAGMENT_DENSITY_FACTOR: f64 = 0.75;
/// `NBodyOptions.GasFragmentsDensityFactor` (the total-fragmentation job reads this one, not `SimulationConfig`'s).
const GAS_FRAGMENTS_DENSITY_FACTOR: f64 = 0.05;
/// `NBodyOptions.SpinFragmentationRandomVelocityFactor`.
const SPIN_FRAGMENTATION_RANDOM_VELOCITY_FACTOR: f64 = 0.1;
/// `FPSCounter.FPS`'s first value (frag §5.11), the frame rate the budget reads before the caller has passed a good one.
const INITIAL_FPS: f32 = 60.0;

// ---- Data types (frag §3) ----------------------------------------------------------------------------------------------

/// `Equations.Physics.Impact.FragmentVolumeRange` (frag §3). `exponent` is always 0 (uniform).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FragmentVolumeRange {
    pub total_volume: f64,
    pub min_volume: f64,
    pub max_volume: f64,
    pub exponent: f64,
}

impl FragmentVolumeRange {
    /// frag §5.1: `FragmentVolumeRange.Generate(u)`: `lerp(Min, Max, u)` for exponent 0, else the power law.
    pub fn generate(&self, sample: f64) -> f64 {
        if self.exponent == 0.0 {
            return math_lerp(self.min_volume, self.max_volume, sample);
        }
        let e = self.exponent + 1.0;
        ((self.max_volume.powf(e) - self.min_volume.powf(e)) * sample + self.min_volume.powf(e)).powf(1.0 / e)
    }
}

/// `ImpactFragmentationEvent` (frag §3), on the pair entity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImpactFragmentationEvent {
    /// m³; the budget, starts at 0.
    pub available_fragment_volume: f64,
    /// Never written or read (frag §2.1).
    pub fragment_limit_factor: f64,
    pub estimated_total_fragment_volume: f64,
    pub fragment_volume_range: FragmentVolumeRange,
    /// m³; 0 means "draw one".
    pub next_fragment_volume: f64,
}

/// `BodyOrigin` (`NBody/BodyOrigin.cs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BodyOrigin {
    #[default]
    Default,
    SurfaceFragmentation,
    SelfFragmentation,
    FrictionFragmentation,
    ImpactFragmentation,
    Volatilization,
}

/// `FragmentInfo` (frag §3). `generation` is always 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FragmentInfo {
    pub origin_entity: Option<BodyId>,
    pub origin: BodyOrigin,
    pub generation: i32,
}

/// `InstantiateFragment` (frag §3): removed once `InstantiateFragmentSystem` gives the fragment a managed body.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InstantiateFragment {
    pub source: Option<BodyId>,
    /// kg.
    pub mass: f64,
    pub budget: BudgetContext,
    /// `body.entityId` once instantiated; 0 (never instantiated) gets the entity destroyed.
    pub member_id: i32,
}

/// `TotalFragmentation` (frag §3; expl §3.1). `expected_core_fraction` is 0 from every producer (arch §4.4).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TotalFragmentation {
    pub expected_core_fraction: f64,
    /// m/s.
    pub explosion_speed: f64,
    pub budget_factor: f64,
}

/// `Lifetime` (frag §3; expl §3.1): written by `InstantiateFragmentSystem`, never decayed (its system is dead).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lifetime {
    pub energy: f64,
    pub start_energy: f64,
    pub budget: BudgetContext,
}

/// `Budget` (`Budget.cs`; frag §5.11): one per world here (US's is a static). Its settings are `config::Settings`'
/// (`max_attracting`, `max_non_attracting`, `budget_target_fps`, `budget_enable_reduction`, `enable_budget_reduction`).
#[derive(Clone, Debug, PartialEq)]
pub struct Budget {
    pub reduction: f64,
    /// `Settings.Global.MaxAttracting × Reduction`.
    pub max_attracting: f64,
    /// `Settings.Global.MaxNonAttracting × Reduction`: the impact mean volume reads it (coll §5.5).
    pub max_non_attracting: f64,
    /// `Simulation.NonAttracting` as `UpdateStatistics` counted it this frame.
    pub non_attracting: i32,
    pub smooth_budget_non_attracting: f32,
    pub budget_smoothing_param: f32,
    /// Per `BudgetContext`, in enum order.
    pub fractions: [f32; 6],
    pub fraction_sum: f32,
    /// Initialised managed bodies per `Body.BudgetType` (`Budget.Add` / `Subtract`), in enum order.
    pub counts: [i32; 6],
    /// The frame rate `Budget.Update` last read: the caller's `FrameInput::fps` when it is finite and above 0, else the
    /// last such value (`FPSCounter.FPS` starts at 60 and is never NaN or 0 in US).
    pub fps: f32,
    /// The main thread's `ThreadSafeRandom` (`NRandom`), which draws each fragment's `StartEnergy` (frag §5.6); `None`
    /// until its first draw, when `ThreadSafeRandom.Initialize` makes it from `Settings::random_seed`. It lives here
    /// because it is the world's only managed fragmentation state besides the budget.
    pub thread_safe_random: Option<NRandom>,
    /// `Vector3D`'s static `System.Random` (`Vector3D.cs:12`), which places volatile fragments (frag §5.9): seeded by
    /// `ThreadSafeRandom.Seed` (`Vector3D.Seed`, `ThreadSafeRandom.cs:66`), so made from `Settings::random_seed` at its
    /// first use, as `thread_safe_random` is.
    pub vector3d_random: Option<DotNetRandom>,
}

impl Default for Budget {
    fn default() -> Self {
        Budget {
            reduction: 1.0,
            max_attracting: 64.0,
            max_non_attracting: 2048.0,
            non_attracting: 0,
            smooth_budget_non_attracting: 0.0,
            budget_smoothing_param: 0.02,
            // `Budget.Reset`: every fraction 1, `UpdateDivisor` sums them.
            fractions: [1.0; 6],
            fraction_sum: 6.0,
            counts: [0; 6],
            fps: INITIAL_FPS,
            thread_safe_random: None,
            vector3d_random: None,
        }
    }
}

impl Budget {
    /// frag §5.6: the main thread's `ThreadSafeRandom`, made from `seed` (`ThreadSafeRandom.Seed`) at its first use
    /// (`ThreadSafeRandom.Initialize`, `ThreadSafeRandom.cs:88-99`).
    pub(crate) fn thread_safe_random(&mut self, seed: i32) -> &mut NRandom {
        self.thread_safe_random.get_or_insert_with(|| NRandom::new(seed))
    }

    /// frag §5.9: `Vector3D`'s static generator, made from `seed` (`ThreadSafeRandom.Seed`) at its first use.
    pub(crate) fn vector3d_random(&mut self, seed: i32) -> &mut DotNetRandom {
        self.vector3d_random.get_or_insert_with(|| DotNetRandom::new(seed))
    }
}

// ---- Making a fragment (`EntityTypeFactory.CreateFragment` and the creators' `SetComponent`s, frag §3) ----------------

/// What a creator gives one new fragment: `CreateFragment`'s arguments and the components the creator sets after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NewFragment {
    pub position: DVec3,
    pub velocity: DVec3,
    pub rotation: Quat,
    pub angular_velocity: DVec3,
    pub mass: f64,
    pub radius: f64,
    pub density: f64,
    /// `FragmentInfo.originEntity`, `Expansivity.Origin` and `InstantiateFragment.source` (always the same body).
    pub origin: BodyId,
    pub origin_kind: BodyOrigin,
    /// `Composition.Softness` (1 for impact fragments, 0 for total-fragmentation ones).
    pub softness: f64,
    /// The double temperature before the creator's float cast.
    pub temperature: f64,
    /// `Expansivity.MaxSpeed`.
    pub max_speed: f32,
    pub budget: BudgetContext,
    /// The `CollisionMask` entries; `Entity.Null` (total fragmentation's dead core) is left out, as
    /// `CollisionMaskSystem` drops it on its first pass before anything reads it.
    pub mask: [Option<BodyId>; 2],
}

/// frag §3: the fragment archetype with `SetNbody`'s values (FR T1.3's guard on its mass, radius and density writes;
/// a new entity's previous value is the component's 0) and the creator's `Composition`, `Expansivity`, `Temperature`,
/// `InstantiateFragment` and `CollisionMask`. Colours, `ViewFlags` and `Selectable` are display only.
pub(crate) fn fragment_body(f: &NewFragment, quirks: &Quirks) -> Body {
    let mut b = Body::new(BodyKind::Fragment);
    b.position.value = f.position;
    b.velocity.value = f.velocity;
    b.rotation.value = f.rotation;
    b.angular_velocity.value = f.angular_velocity;
    b.mass.value = guard_mass(f.mass, 0.0, quirks);
    b.radius.value = guard_radius(f.radius, 0.0, quirks);
    b.density.value = guard_density(f.density, 0.0, quirks);
    b.fragment_info = Some(FragmentInfo { origin_entity: Some(f.origin), origin: f.origin_kind, generation: 1 });
    b.composition.softness = f.softness;
    b.composition.opacity = 0.0;
    // `Tf = isfinite(T) ? (float)T : 0`; a non-finite T asks the temperature system to initialise it.
    let finite = f.temperature.is_finite();
    let tf = if finite { f.temperature as f32 } else { 0.0 };
    b.expansivity = Some(Expansivity { value: 1.0, max_speed: f.max_speed, origin: Some(f.origin), gas_temperature: tf });
    b.temperature = Some(Temperature { surface: tf, needs_initialization: !finite, ..Default::default() });
    b.instantiate_fragment =
        Some(InstantiateFragment { source: Some(f.origin), mass: f.mass, budget: f.budget, member_id: 0 });
    b.collision_mask = Some(f.mask.iter().flatten().copied().collect());
    b
}

/// Queues the fragments one creator made for one source on the `Fragmentation` buffer, in order, and reports them.
fn queue_fragments(w: &mut UsWorld, fragments: &[NewFragment]) {
    let quirks = w.quirks;
    queue_bodies(w, fragments.iter().map(|f| fragment_body(f, &quirks)).collect());
}

/// Queues fragment bodies (`fragment_body`'s, finished by their creator) on the `Fragmentation` buffer, in order, and
/// reports them by source (`InstantiateFragment.source`) with their `InstantiateFragment.mass`.
fn queue_bodies(w: &mut UsWorld, bodies: Vec<Body>) {
    // (source, count, Σ mass) in order of first appearance.
    let mut born: Vec<(BodyId, u32, f64)> = Vec::new();
    for b in bodies {
        let Some(InstantiateFragment { source: Some(origin), mass, .. }) = b.instantiate_fragment else { continue };
        w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(b)));
        match born.iter_mut().find(|(s, _, _)| *s == origin) {
            Some(entry) => {
                entry.1 += 1;
                entry.2 += mass;
            }
            None => born.push((origin, 1, mass)),
        }
    }
    for (source, count, mass) in born {
        w.report.push(ReportEvent::FragmentsBorn { source, count, mass });
    }
}
