//! frag §5.6: `InstantiateFragmentSystem` (`PostFragmentationGroup`): each new fragment entity gets its managed
//! (particle) body and takes its mass from its source's buckets; the source loses it (the parent's `Mass` follows at
//! the next `CompositionSystem`). A fragment whose source is gone or whose mass is not above 0 is destroyed at once.

use super::{InstantiateFragment, Lifetime};
use crate::usim::body::{Body, BudgetContext, ManagedBody};
use crate::usim::collide::equations::sqr;
use crate::usim::ids::BodyId;
use crate::usim::materials::{materials, transfer_material_to_fragment};
use crate::usim::particles::{ParticleComponent, ParticleDecayMode};
use crate::usim::rng::NRandom;
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// `ParticleCreator.Create`'s `TimeStepScalar` (`ParticleCreator.cs:11`): the managed value only; the entity keeps
/// `SetNbody`'s `double.MaxValue` (arch §3.6).
const PARTICLE_TIME_STEP_SCALAR: f64 = 100.0;

/// frag §5.6: `ParticleComponent.Materials[material] = take`, indexed by the material's place in the table (an id the
/// table does not know is skipped, as `GetMaterialByHash` returning null is).
fn particle_materials(taken: &[(i32, f64)]) -> Vec<f64> {
    let mut out = Vec::new();
    for &(id, mass) in taken {
        let Some(index) = materials().iter().position(|m| m.id == id) else { continue };
        if out.len() <= index {
            out.resize(index + 1, 0.0);
        }
        out[index] = mass;
    }
    out
}

/// frag §5.6: `ParticleCreator.Create`'s eleven or more draws from the main thread's `ThreadSafeRandom`, in its order
/// (`ParticleCreator.cs:12-19`): `StartEnergy = 3600 · Range(0.5, 2)²`, `DoubleData`'s three `Range`s, `Rotation =
/// Quat()` (`Range(0, 360)`, then `OnUnitSphere`'s two, drawn again while 0), `Seed = Range(0, 4)` and `Color2`'s three
/// `Range(0f, 1f)`. Returns `StartEnergy`, the only one physics reads; the others are the particle sprite's display
/// values (turn, wobble, scale, rotation, variant, tint) and are drawn and dropped, so that the next fragment's
/// `StartEnergy` comes from the same place in the stream as US's.
fn particle_creator_draws(r: &mut NRandom) -> f64 {
    let start_energy = 3600.0 * sqr(r.range_f64(0.5, 2.0));
    r.range_f64(-180.0, 180.0);
    r.range_f64(-0.05, 0.05);
    r.range_f64(0.75, 1.25);
    r.range_i32(0, 360);
    r.on_unit_sphere();
    r.range_i32(0, 4);
    for _ in 0..3 {
        r.range_f32(0.0, 1.0);
    }
    start_energy
}

/// frag §5.6: the managed half for one fragment whose source is a managed body: `ParticleCreator.Create`'s draws,
/// `TransferMaterialToFragment`, `BudgetType`, and `Lifetime`. Returns false when the source cannot give it one. The
/// only other draws of a fragment's making (`ColorHelper.RandomBodyColor`, `InstantiateFragmentSystem.cs:402`, and
/// the pool's `DOTSReset`, `Body.cs:2728`) are display only and come from `ColorHelper.Random`, a stream of their own.
fn instantiate(w: &mut UsWorld, id: BodyId, request: InstantiateFragment) -> bool {
    let Some(source) = request.source.filter(|&s| w.live_body(s).is_some_and(|b| b.managed.is_some())) else {
        return false;
    };
    if request.mass <= 0.0 {
        return false;
    }
    // `body.Heat` (its seeding, and 0 K when heating is off) is managed-only state with no ECS effect here.
    let seed = w.settings.random_seed;
    let start_energy = particle_creator_draws(w.budget.thread_safe_random(seed));
    let volatile = request.budget == BudgetContext::VolatileFragmentation;
    let (buckets, taken) = if volatile && w.quirks.t3_3_volatile_fragment_materials {
        // FR T3.3 fix: a volatile fragment keeps the escaped gases it was made with and reads nothing of its source.
        let own = w.body(id).map(|b| b.material_buckets.clone()).unwrap_or_default();
        let taken = own.iter().map(|k| (k.material_id, k.mass)).collect();
        (own, taken)
    } else {
        // `TransferMaterialToFragment`: the source's buckets drain in processing order; volatile fragments copy only.
        // quirk kept (port guide §6.3): a volatile fragment copies the parent's whole material mix.
        let mut buckets = Vec::new();
        let taken = match w.body_mut(source) {
            Some(src) => transfer_material_to_fragment(&mut src.material_buckets, &mut buckets, request.mass, !volatile),
            None => Vec::new(),
        };
        (buckets, taken)
    };
    let Some(b) = w.body_mut(id) else { return false };
    b.material_buckets = buckets;
    finish(b, start_energy, &taken, request.budget);
    true
}

/// The managed particle body and `Lifetime` `instantiate` gives a fragment with `start_energy` and the masses `taken`.
fn finish(b: &mut Body, start_energy: f64, taken: &[(i32, f64)], budget: BudgetContext) {
    let particle = ParticleComponent {
        energy: start_energy,
        start_energy,
        inverse_start_energy: 1.0 / start_energy,
        decay_mode: ParticleDecayMode::Budget,
        materials: particle_materials(taken),
        allow_transition: false,
        ..Default::default()
    };
    b.managed = Some(Box::new(ManagedBody {
        time_step_scalar: PARTICLE_TIME_STEP_SCALAR,
        budget_type: budget,
        particle: Some(particle),
        surface_grid: Default::default(),
        is_ghost: false,
        celestial_star: Default::default(),
    }));
    b.lifetime = Some(Lifetime { energy: start_energy, start_energy, budget });
}

/// The acceptance harness's: a fragment instantiated before a recording's frame 0 (R8's), finished as `instantiate`
/// finishes one, `ParticleCreator.Create`'s draws included, with its recorded buckets as the masses taken.
#[cfg(test)]
pub(crate) fn instantiate_recorded(w: &mut UsWorld, b: &mut Body, budget: BudgetContext) {
    let seed = w.settings.random_seed;
    let start_energy = particle_creator_draws(w.budget.thread_safe_random(seed));
    let taken: Vec<(i32, f64)> = b.material_buckets.iter().map(|k| (k.material_id, k.mass)).collect();
    finish(b, start_energy, &taken, budget);
}

/// frag §5.6: `InstantiateFragmentSystem.OnUpdate` (`:363-458`): skipped while `AdvanceTime <= 0` (the fragments wait).
/// Fragments in rising index order (the chunk order, observed as ascending Index at run time); the managed body joins
/// the simulation's list at the next `Simulation.Update` (`AddBody`), where the budget counts it. Then every fragment
/// loses `InstantiateFragment`, and the ones never instantiated are destroyed straight away
/// (`EntityManager.DestroyEntity`, no kill reason).
pub(crate) fn instantiate_fragment_system(w: &mut UsWorld) {
    if w.state.advance_time <= 0.0 {
        return;
    }
    let ids: Vec<(BodyId, InstantiateFragment)> = w
        .live_ids()
        .into_iter()
        .filter_map(|id| w.live_body(id).and_then(|b| b.instantiate_fragment).map(|f| (id, f)))
        .collect();
    for &(id, request) in &ids {
        if instantiate(w, id, request)
            && let Some(f) = w.body_mut(id).and_then(|b| b.instantiate_fragment.as_mut())
        {
            // `memberId = body.entityId`: any non-zero id.
            f.member_id = 1;
        }
    }
    for &(id, _) in &ids {
        let Some(b) = w.body_mut(id) else { continue };
        let instantiated = b.instantiate_fragment.is_some_and(|f| f.member_id != 0);
        b.instantiate_fragment = None;
        if !instantiated {
            w.queue(CommandBuffer::Fragmentation, Command::DestroyBody(id));
        }
    }
    // US destroys these entities at once inside this system (`EntityManager.DestroyEntity(nativeList)`,
    // `InstantiateFragmentSystem.cs:454`), not through a command-buffer system, so they are played here, not by `frame`.
    // The `Fragmentation` buffer has played already this frame and holds nothing else.
    w.play_command_buffer(CommandBuffer::Fragmentation);
}
