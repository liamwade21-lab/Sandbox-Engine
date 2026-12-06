//! Particles: gas expansion state, the managed particle component, particle decay (expl §3, §5.10). Gas expansion
//! itself (`ExpansionSystem`, mat §5.10) is `materials::expansion`; a particle made a body (expl §5.11) is `explosion`'s.

use crate::usim::body::{BudgetContext, ParticleType};
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::report::{ParticleDeath, ReportEvent};
use crate::usim::world::{density_setter, physics_mass_setter, UsWorld};

/// `Expansivity` (expl §3.1; mat §3.3), non-celestial bodies only. `Default` is `Body.cs:3359`'s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Expansivity {
    pub value: f32,
    /// m/s.
    pub max_speed: f32,
    pub origin: Option<BodyId>,
    /// K; used instead of `Temperature.Surface` when above 0.
    pub gas_temperature: f32,
}

impl Default for Expansivity {
    fn default() -> Self {
        Expansivity { value: 1.0, max_speed: f32::MAX, origin: None, gas_temperature: 0.0 }
    }
}

/// `ParticleDecayMode` (expl §3.2): only `None` vs not-`None` matters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParticleDecayMode {
    None,
    #[default]
    Budget,
    Temperature,
    Fastest,
}

/// The managed `ParticleComponent` (expl §3.2; frag §3 "Managed side"). Managed-only state: no ECS copy exists.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleComponent {
    pub energy: f64,
    pub start_energy: f64,
    /// `1.0 / start_energy`, cached by the `StartEnergy` setter (+inf for 0).
    pub inverse_start_energy: f64,
    pub ty: ParticleType,
    pub decay_mode: ParticleDecayMode,
    /// kg per material, indexed by `ResourceDB.MaterialIndex`.
    pub materials: Vec<f64>,
    pub allow_transition: bool,
}

impl Default for ParticleComponent {
    fn default() -> Self {
        ParticleComponent {
            energy: 0.0,
            start_energy: 0.0,
            inverse_start_energy: f64::INFINITY,
            ty: ParticleType::None,
            decay_mode: ParticleDecayMode::Budget,
            materials: Vec::new(),
            allow_transition: false,
        }
    }
}

// ---- Particle decay (expl §5.10; `Tweakables`, the serialized `level1` values, frag §6) -------------------------------

/// `Tweakables.MinDecay` (the scene's value; the C# default is 0.01).
const MIN_DECAY: f64 = 0.001;
/// `Tweakables.MaxDecay` (the scene's value; the C# default is 1.0).
const MAX_DECAY: f64 = 0.02;
/// `Tweakables.DecayLowPower`.
const DECAY_LOW_POWER: f64 = 3.0;
/// `Tweakables.DecayHighPower`.
const DECAY_HIGH_POWER: f64 = 4.0;
/// `Tweakables.DecayDensityBias`.
const DECAY_DENSITY_BIAS: f64 = 0.05;

const BUDGET_CONTEXTS: [BudgetContext; 6] = [
    BudgetContext::RingsAndBelts,
    BudgetContext::CollisionFragmentation,
    BudgetContext::RocheFragmentation,
    BudgetContext::ExplosionFragmentation,
    BudgetContext::FrictionFragmentation,
    BudgetContext::VolatileFragmentation,
];

/// `MathS.Clamp01(double)`: NaN passes through.
fn clamp01(value: f64) -> f64 {
    if value < 0.0 {
        0.0
    } else if value > 1.0 {
        1.0
    } else {
        value
    }
}

/// .NET `Math.Max(double, double)`: NaN if either is NaN.
fn cs_math_max(a: f64, b: f64) -> f64 {
    if a > b || a.is_nan() {
        a
    } else {
        b
    }
}

/// `MathS.LerpUnclamped(double from, to, value)` = `(1 − t)·from + t·to`.
fn lerp_unclamped(from: f64, to: f64, value: f64) -> f64 {
    (1.0 - value) * from + value * to
}

/// expl §5.9: `PostUpdate.DestroyEntity` from `ParticleLifetimeSystem`, reported with its cause.
fn queue_kill(w: &mut UsWorld, id: BodyId, cause: ParticleDeath) {
    // `PostUpdate.DestroyEntity(body)` → `Body.ScheduleKill(Timeout)`: adds `DestroyEntity` once, at once, so this
    // frame's `DestroyEntitySystem` removes the body before the integration.
    if let Some(b) = w.body_mut(id)
        && b.destroy_entity.is_none()
    {
        b.destroy_entity = Some(KillReason::Timeout);
    }
    w.report.push(ReportEvent::ParticleDied { id, cause });
}

/// expl §5.10, frag §5.7: the managed `ParticleLifetimeSystem` (game ECS, `dt = Simulation.TimeDelta`, while `Synced`),
/// over every body with a `ParticleComponent` (fragments once instantiated): a body with no mass or (untyped) no
/// material dies; one whose budget context is at least half full loses lifetime energy and dies when it runs out.
/// The supernova shock-front kill is dead (`SuperNovaPost` is never posted, expl §5.10), and `body.IsDead` is never
/// true here (US's `Kill` and `Destroy` run together in `DestroyEntitySystem`).
pub(crate) fn particle_lifetime_system(w: &mut UsWorld) {
    if !w.simulation.synced {
        return;
    }
    // `CalculateDecayFactors`: the f32 budget widened.
    let mut decay_powers = [0.0f64; 6];
    let mut budgets = [0.0f32; 6];
    for ctx in BUDGET_CONTEXTS {
        let b = w.budget.budget(ctx) as f64;
        decay_powers[ctx as usize] = b.powf(if b < 1.0 { DECAY_LOW_POWER } else { DECAY_HIGH_POWER });
        budgets[ctx as usize] = w.budget.budget(ctx);
    }
    let dt = w.simulation.time_delta;
    let quirks = w.quirks;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        // `Suspended`: no `NBodyMember`.
        if b.n_body_member.is_none() {
            continue;
        }
        let (mass, density) = (b.mass.value, b.density.value);
        let Some(m) = b.managed.as_deref_mut() else { continue };
        let budget_type = m.budget_type;
        let Some(p) = m.particle.as_mut() else { continue };
        // The managed mirror's `Mass` and `Density`, as their setters took the ECS values (arch §5.7, FR T1.3). A
        // value the setter drops keeps the mirror's last one: for a NaN mass a particle's positive mass at creation,
        // for a dropped density the ECS value is used.
        let mirror_mass = physics_mass_setter(mass, &quirks).unwrap_or(1.0);
        let mirror_density = density_setter(density).unwrap_or(density);
        if mirror_mass <= 0.0 {
            queue_kill(w, id, ParticleDeath::NoMass);
            continue;
        }
        if p.decay_mode == ParticleDecayMode::None {
            continue;
        }
        // quirk kept (port guide §6.1, intended): a fragment without material dies about one frame after it was made.
        if p.ty == ParticleType::None && p.materials.is_empty() {
            queue_kill(w, id, ParticleDeath::NoMaterial);
            continue;
        }
        // `!(b < 0.5)`: a NaN budget decays too.
        let half_full = !((budgets[budget_type as usize] as f64) < 0.5);
        if half_full && budget_type != BudgetContext::RingsAndBelts {
            let f = clamp01(p.energy * p.inverse_start_energy);
            let mut rate = lerp_unclamped(MIN_DECAY, MAX_DECAY, decay_powers[budget_type as usize] * (1.0 - f));
            rate *= cs_math_max(2000.0 / mirror_density, 1.0).powf(DECAY_DENSITY_BIAS);
            p.energy -= rate * dt;
            let dead = if quirks.t1_10_start_energy_zero {
                // FR T1.10 fix, inside the decay branch: `!(E > 0)` also ends a NaN energy (StartEnergy 0, Energy 0).
                !(p.energy > 0.0)
            } else {
                // expl §5.10 (US): `E <= 0`.
                // quirk kept (port guide §6.1) with the switch off: StartEnergy 0 and Energy 0 give NaN, and it never dies.
                p.energy <= 0.0
            };
            if dead {
                queue_kill(w, id, ParticleDeath::Decayed);
            }
        }
    }
}
