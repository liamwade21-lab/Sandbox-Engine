//! `TimedExplosionSystem` (expl §5.2, `DOTS/TimedExplosionSystem.cs`) and `ConvertParticleToBody` (expl §5.11,
//! `BodyExtensions.cs:7-69`).

use super::{
    critical_specific_impact_energy, shock_heating, shock_velocity, ExplosionForce, ExplosionShell, TimedExplosion,
    DISSIPATION_LIMIT, WAVE_FRONT_RATIO,
};
use crate::usim::body::{Body, BodyKind, ParticleType};
use crate::usim::collide::equations::max_spin_rate;
use crate::usim::create::from_known_composition;
use crate::usim::fragment::TotalFragmentation;
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::materials::materials;
use crate::usim::report::ReportEvent;
use crate::usim::world::{utilities_density, UsWorld};

/// `HeatComponent.SurfaceTemperature`'s setter cap (K; `HeatComponent.cs:112-136`).
const MAX_SURFACE_TEMPERATURE: f64 = 1.416784E+32;

/// `Simulation.AverageStepPerSecond` (`Simulation.cs:861-879`). Its running average (`_averageStepPerSecond`, an
/// average of real time, expl §9.4) is not traced and not ported, so this is the getter's fallback,
/// `TargetTimeStepPerRealSec`. It only decides which explosions count as "within one real second" for the budget.
fn average_step_per_second(w: &UsWorld) -> f64 {
    w.simulation.target_time_step_per_real_sec
}

/// expl §5.2: `TimedExplosionSystem.OnUpdate` (`InitializationSystemGroup`, OrderLast, every frame, paused too): the
/// budget is `1/n` for the n explosions due within one real second, then each `TimedExplosion` from the last made to the
/// first counts down by `Simulation.TimeDelta` (last frame's advance) and explodes when its time is up.
pub(crate) fn timed_explosion_system(w: &mut UsWorld) {
    if w.explosions.timed.is_empty() {
        return;
    }
    let rate = average_step_per_second(w);
    // `TimeToExplosion = (After − Elapsed) / AverageStepPerSecond`, real seconds.
    let n = w.explosions.timed.iter().filter(|t| (t.explode_after_seconds - t.time_elapsed) / rate < 1.0).count();
    let budget = if n > 0 { 1.0 / n as f64 } else { 1.0 };
    let mut timed = std::mem::take(&mut w.explosions.timed);
    let mut kept = Vec::new();
    while let Some(mut t) = timed.pop() {
        if update_timed_explosion(w, &mut t, budget) {
            kept.push(t);
        }
    }
    // Explosions armed during this frame's systems (none arm any) follow the ones kept, in the order they were made.
    kept.reverse();
    kept.append(&mut w.explosions.timed);
    w.explosions.timed = kept;
}

/// expl §5.2: `UpdateTimedExplosion` (`:55-89`). `true`: the entity lives on (still counting down).
fn update_timed_explosion(w: &mut UsWorld, t: &mut TimedExplosion, budget: f64) -> bool {
    // `TargetBodyId < 0` cannot be: the edge takes a `BodyId`. `TargetBody` is stored when the explosion is armed
    // (`BodyTools.cs:1050`), so a target that is gone since keeps its countdown, and its share of the budget, to the
    // end, where `ExecuteExplosion` returns because the body `IsDead`.
    t.time_elapsed += w.simulation.time_delta;
    if t.time_elapsed < t.explode_after_seconds {
        return true;
    }
    execute_explosion(w, t, budget);
    // `if TargetBody.Particle != null: TargetBody.Kill(Deletion)`: a particle that `ConvertParticleToBody` replaced is
    // already gone; one it left (a cloud) was already given `DestroyEntity { Explosion }` (`ScheduleKill` keeps the first).
    false
}

/// expl §5.2: `ExecuteExplosion` (`:91-147`).
fn execute_explosion(w: &mut UsWorld, t: &mut TimedExplosion, budget: f64) {
    let mut id = t.target_body_id;
    // `IsDead`: the target is gone (US's `Kill` and `Destroy` run together, `DestroyEntitySystem`).
    let Some(b) = w.body(id) else { return };
    let ghost = b.managed.as_ref().is_some_and(|m| m.is_ghost);
    // A sun that only shines is never converted, killed or exploded (B8): `UsWorld::edit` refuses to arm one.
    if ghost || b.is_light_only_sun() || particle_type(b) == Some(ParticleType::Nova) {
        return;
    }
    // `Celestial == null || Composition == null`: the managed `CompositionComponent` is what a made body has
    // (`Composition::managed_total_mass`).
    if b.kind != BodyKind::Celestial || b.composition.managed_total_mass.is_none() {
        match convert_particle_to_body(w, id) {
            Some(new_id) => id = new_id,
            None => schedule_kill(w, id, KillReason::Explosion),
        }
    }
    let Some(b) = w.bodies.get_mut(id) else { return };
    let Some(temperature) = b.temperature.as_mut() else { return };
    let (mass, radius, density) = (b.mass.value, b.radius.value, b.density.value);
    let energy = mass * critical_specific_impact_energy(radius, density);
    // quirk kept (port guide §6.2): the auto path uses 1·M·Q* with beta 1, the tool 3·M·Q* with beta 0.75 (expl §5.1).
    if t.auto_velocity {
        t.explosion_velocity = shock_velocity(energy, radius, density, 1.0);
    }
    if let Some(m) = b.managed.as_deref_mut() {
        m.is_ghost = true;
    }
    let heating = shock_heating(t.explosion_velocity);
    // `SurfaceGrid.AverageSeaLevelTemperature = (float)(T + dT)`: the managed grid's value, which no physics of the
    // port reads. The `SurfaceTemperature` setter clamps and writes the ECS `Temperature.Surface` at once (expl §5.3).
    let heated = (temperature.surface as f64 + heating).clamp(0.0, MAX_SURFACE_TEMPERATURE);
    temperature.surface = heated as f32;
    // `dotsEntity != Entity.Null`: a body still waiting to join has no ECS entity yet: heated and ghosted only.
    let mut shell = None;
    if !b.is_pending() {
        b.total_fragmentation = Some(TotalFragmentation {
            explosion_speed: t.explosion_velocity,
            expected_core_fraction: 0.0,
            budget_factor: budget,
        });
        let new_shell = ExplosionShell {
            position: b.position.value,
            velocity: b.velocity.value,
            force: ExplosionForce {
                inner_radius: 0.0,
                outer_radius: radius,
                mass,
                expansion_speed: t.explosion_velocity,
                dissipation_limit: DISSIPATION_LIMIT,
                wave_front_ratio: WAVE_FRONT_RATIO,
                ..Default::default()
            },
            nova: None,
        };
        shell = Some(w.create_shell(new_shell));
    }
    w.report.push(ReportEvent::Exploded { id, shell, explosion_velocity: t.explosion_velocity, shock_heating: heating });
}

/// `Body.Particle.Type`, for a managed particle.
fn particle_type(b: &Body) -> Option<ParticleType> {
    b.managed.as_ref().and_then(|m| m.particle.as_ref()).map(|p| p.ty)
}

/// expl §5.9: `Body.ScheduleKill(reason)`: `DestroyEntity` once (a body that already has one keeps its reason).
fn schedule_kill(w: &mut UsWorld, id: BodyId, reason: KillReason) {
    if let Some(b) = w.bodies.get_mut(id)
        && b.destroy_entity.is_none()
    {
        b.destroy_entity = Some(reason);
    }
}

/// expl §5.11: `ConvertParticleToBody` (`BodyExtensions.cs:7-69`): a particle (not a nova or a cloud) becomes a
/// celestial of its place, motion, size, mass and materials, made and initialised at once (`AddBody`, then
/// `Initialize`, which makes its ECS entity), and the particle goes (`Kill(Protocol)`, `RemoveBody`, `Destroy`).
/// `None`: not converted (no particle, or a nova or a cloud).
fn convert_particle_to_body(w: &mut UsWorld, id: BodyId) -> Option<BodyId> {
    let b = w.body(id)?;
    let p = b.managed.as_ref()?.particle.as_ref()?;
    if matches!(p.ty, ParticleType::Nova | ParticleType::Cloud) {
        return None;
    }
    let (mass, radius) = (b.mass.value, b.radius.value);
    // `body2.Density`: what its `Radius` and `Mass` setters left, `Utilities.Density(M, R)`.
    let density = utilities_density(mass, radius);
    let mut spin = b.angular_velocity.value;
    // `MaxSpinRate(R, M, ρ, 6.6740831E-11)`: the literal G, not the simulation's.
    let cap = max_spin_rate(radius, mass, density, 6.6740831E-11);
    if spin.length() > cap {
        spin = spin.normalize() * cap;
    }
    // `body.Mass / Σ materials`: with no materials k = inf and nothing is added.
    let total: f64 = p.materials.iter().sum();
    let k = mass / total;
    let buckets: Vec<(i32, f64)> = p
        .materials
        .iter()
        .enumerate()
        .filter(|&(_, &m)| m != 0.0)
        .filter_map(|(i, &m)| materials().get(i).map(|mat| (mat.id, m * k)))
        .collect();
    let surface_temperature = b.temperature.map(|t| t.surface);
    let (position, velocity, rotation) = (b.position.value, b.velocity.value, b.rotation.value);
    // `Body.Name` is display only.
    let mut b2 = from_known_composition(mass, radius, &buckets, None, surface_temperature).ok()?;
    b2.position.value = position;
    b2.velocity.value = velocity;
    b2.rotation.value = rotation;
    b2.angular_velocity.value = spin;
    let new_id = w.add_body(b2).ok()?;
    w.init_body_now(new_id);
    if let Some(old) = w.bodies.get_mut(id) {
        old.pending_destruction = Some(KillReason::Protocol);
    }
    w.report.push(ReportEvent::BodyRemoved { id, reason: KillReason::Protocol });
    Some(new_id)
}
