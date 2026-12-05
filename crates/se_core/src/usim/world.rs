//! `UsWorld`: one independent US simulation. It owns the body arena, the collision-pair entities (with their
//! `ImpactEvent` and `ImpactFragmentationEvent`), the globals, the quirks, the command buffers and the frame report,
//! and holds US's add, remove and edit paths (arch §5.7, §5.8).
//!
//! **No managed mirror.** US keeps a managed `Body` beside each ECS entity and copies between them
//! (`ReadECSDataSystem` at frame start, `WriteECSDataSystem` in `PreIntegratorGroup`, arch §5.7). The port keeps one
//! store. What behaviour depends on the managed side is kept without a copy of the ECS fields:
//! - user edits reach the bodies only at `write_ecs_data_system`'s place, after US's setters (`edit`);
//! - an added body joins only at `Simulation.Update`'s `TryInitBodies` (`add_body`);
//! - managed-only state (`ParticleComponent`, `BudgetType`, `TimeStepScalar`) is `Body::managed`, and only bodies that
//!   have it are removed by `DestroyEntitySystem`;
//! - managed readers of the mirror (particle decay, expl §5.10) read the ECS value through the setter it came by:
//!   `physics_mass_setter` (the mirror flips `0 < m < m_e` negative and keeps its last value for NaN, FR T1.3).

use glam::{DVec3, Quat};

use crate::usim::body::{Body, Tags};
use crate::usim::collide::{CollisionPair, ImpactEvent};
use crate::usim::config::{
    HermiteIntegration, Settings, Simulation, SimulationConfig, SimulationState, TimeStepPerformance,
    VALIDATE_MASS_RADIUS_DENSITY,
};
use crate::usim::fragment::{Budget, ImpactFragmentationEvent};
use crate::usim::frame::FrameClock;
use crate::usim::ids::{Arena, BodyId, EntityIndices, KillReason, PairId};
use crate::usim::quirks::Quirks;
use crate::usim::report::{FrameReport, ReportEvent};
use crate::usim::surface::{self, SurfaceWorld, TransferredSurfaceMaterial};

/// Bad input at the public edge.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum UsimError {
    #[error("no body {0:?} in this world")]
    NoSuchBody(BodyId),
    #[error("{0} is not finite")]
    NotFinite(&'static str),
    #[error("{0} was rejected: {1}")]
    Rejected(&'static str, &'static str),
}

/// A collision-pair entity (coll §3, frag §3).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PairEntity {
    pub pair: CollisionPair,
    pub impact_event: Option<ImpactEvent>,
    pub impact_fragmentation_event: Option<ImpactFragmentationEvent>,
    /// The `ImpactEventStart` signal, removed by `SignalRemovalSystem`.
    pub impact_event_start: bool,
    /// The `TransferredSurfaceMaterial` buffer (SI §5.7): what this frame's merge moved into a primary with a
    /// `Surface` (`TransferMaterialSystem` clears it each unpaused frame and refills it).
    pub transferred_surface_material: Vec<TransferredSurfaceMaterial>,
}

/// US's entity-command-buffer systems that change the set of entities, in the order they play (`data/t01/order.txt`;
/// arch §4.4). `SelectionSystemCommandBufferSystem` is UI only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandBuffer {
    /// S4.23, before `MassLossSystem`.
    PostIntegrator,
    CollisionDetection,
    CollisionPairOverlap,
    CollisionEvents,
    /// Last in `CollisionGroup`.
    PostCollisionEvents,
    /// Last in `FragmentationGroup`: fragments' entities are created here.
    Fragmentation,
    /// Unity's `EndSimulationEntityCommandBufferSystem`, last in the frame (used by `DeformationSystem`, P4).
    EndSimulation,
}

const COMMAND_BUFFERS: usize = 7;

/// A structural change queued by a system, played when its buffer's system runs.
pub(crate) enum Command {
    /// `CreateEntity` with its components: a new live body (fragments).
    CreateBody(Box<Body>),
    /// `DestroyEntity`, straight away (no `KillReason`).
    DestroyBody(BodyId),
    /// `AddComponent` / `SetComponent` / `RemoveComponent` on a body.
    EditBody(BodyId, Box<dyn FnOnce(&mut Body) + Send + Sync>),
    CreatePair(Box<PairEntity>),
    DestroyPair(PairId),
    EditPair(PairId, Box<dyn FnOnce(&mut PairEntity) + Send + Sync>),
}

/// A user edit: the managed `Body` property setters `WriteECSDataSystem` copies into the ECS (arch §5.7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BodyEdit {
    Position(DVec3),
    Velocity(DVec3),
    /// `UnityOrientation`, f32.
    Rotation(Quat),
    AngularVelocity(DVec3),
    /// `PhysicsMass`. For a body with a managed composition (`Composition::managed_total_mass`) US writes that total,
    /// not the edited value, and the buckets are untouched (arch §5.7): use `TargetMass` to change such a body's mass.
    PhysicsMass(f64),
    /// `CompositionComponent.TargetMass` (mat §5.6), the UI's mass edit of a composed body: `MassRadiusDensityTarget.
    /// SetMass` and enabled, so the next `MassRadiusDensityTargetSystem` scales every bucket at once. A body without
    /// that component takes it as `PhysicsMass`.
    TargetMass(f64),
    Radius(f64),
    Density(f64),
    SurfaceSoftness(f64),
    /// Celestials only (`Constitution`).
    Viscosity(f64),
    /// Celestials only (`Constitution`).
    Cohesion(f64),
}

/// The electron mass: the `PhysicsMass` setter's threshold (arch §5.7).
const ELECTRON_MASS: f64 = 9.10938291E-31;

/// arch §5.7: the `Body.PhysicsMass` setter (`Body.cs:1160-1199`), with `ValidateMassRadiusDensity` on. `None`: the
/// value is dropped (NaN or ±inf; the old mass stays).
pub(crate) fn physics_mass_setter(value: f64, quirks: &Quirks) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    if quirks.t1_3_mass_setter_floor {
        // FR T1.3 fix: abs, then the catch branch's floor (exact 0 stays massless), then the cap.
        let mut v = value.abs();
        if VALIDATE_MASS_RADIUS_DENSITY && v > 0.0 && v < ELECTRON_MASS {
            v = ELECTRON_MASS;
        }
        if VALIDATE_MASS_RADIUS_DENSITY && v > 3E+52 {
            v = 3E+52;
        }
        return Some(v);
    }
    // arch §5.7 (US): strict `<`, so positive masses below the electron mass turn negative and 0 becomes -0.0.
    let mut v = value;
    if v < ELECTRON_MASS {
        v *= -1.0;
    }
    if VALIDATE_MASS_RADIUS_DENSITY && v > 3E+52 {
        return Some(3E+52);
    }
    Some(v)
}

/// arch §5.7: the `Body.Radius` setter (`Body.cs:1005-1040`). `mass` is the managed `Mass`. `None`: dropped
/// (NaN, ±inf or ≤ 0).
pub(crate) fn radius_setter(value: f64, mass: f64) -> Option<f64> {
    if !VALIDATE_MASS_RADIUS_DENSITY {
        return Some(value);
    }
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    // A body with `Mass <= 0` skips the upper clamp.
    if mass <= 0.0 {
        return Some(value.max(1.61619926E-35));
    }
    Some(value.clamp(1.61619926E-35, 8.70368613E+26))
}

/// arch §5.7: the `Body.Density` setter (`Body.cs:890-920`). `None`: dropped (NaN, ±inf or ≤ 0).
pub(crate) fn density_setter(value: f64) -> Option<f64> {
    if !VALIDATE_MASS_RADIUS_DENSITY {
        return Some(value);
    }
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    Some(value.clamp(3.03E-111, 1.7E+156))
}

/// arch §3.1: `Utilities.Density(mass, radius)` = `mass / (4.1887902047863905 * Math.Pow(radius, 3.0))`.
fn utilities_density(mass: f64, radius: f64) -> f64 {
    mass / (4.1887902047863905 * radius.powf(3.0))
}

fn finite3(v: DVec3, what: &'static str) -> Result<DVec3, UsimError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(UsimError::NotFinite(what))
    }
}

fn finite(v: f64, what: &'static str) -> Result<f64, UsimError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(UsimError::NotFinite(what))
    }
}

/// `WriteECSDataJob`'s copy of one dirty property (arch §5.7). Values have been through their setters already.
fn apply_edit(b: &mut Body, edit: BodyEdit) {
    match edit {
        BodyEdit::Position(p) => {
            b.position.value = p;
            b.position.previous_value = p;
        }
        BodyEdit::Velocity(v) => {
            b.velocity.value = v;
            b.velocity.previous_value = v;
        }
        BodyEdit::Rotation(q) => b.rotation.value = q,
        BodyEdit::AngularVelocity(w) => b.angular_velocity.value = w,
        BodyEdit::SurfaceSoftness(s) => b.composition.softness = s,
        // arch §5.7: `mass = (Composition != null && !IsGalaxyBlackHole) ? Composition.TotalMass : PhysicsMass`. The
        // managed total is the depots' sum from creation or the last save, so it can be stale; the next
        // `CompositionSystem` puts the bucket sum back (mat §5.7).
        // quirk kept (port guide §6.1): a `PhysicsMass` edit of a composed body writes the managed total for a frame.
        BodyEdit::PhysicsMass(m) => {
            b.mass.value = match b.composition.managed_total_mass {
                Some(total) if !b.tags.contains(Tags::GALAXY_BLACK_HOLE) => total,
                _ => m,
            }
        }
        // mat §5.6: `CompositionComponent.TargetMass` setter (the DOTS branch).
        BodyEdit::TargetMass(m) => {
            let current = b.mass.value;
            if let Some(t) = b.mass_radius_density_target.as_mut() {
                t.set_mass(current, m);
                t.enabled = true;
            }
        }
        BodyEdit::Radius(r) => b.radius.value = r,
        BodyEdit::Density(d) => b.density.value = d,
        BodyEdit::Viscosity(v) => {
            if let Some(c) = b.constitution.as_mut() {
                c.viscosity = v;
            }
        }
        BodyEdit::Cohesion(v) => {
            if let Some(c) = b.constitution.as_mut() {
                c.cohesion = v;
            }
        }
    }
}

/// One Universe Sandbox simulation. `Send` and `Sync` (the queued edits are `Send + Sync` closures); no shared state,
/// no clock, no files.
pub struct UsWorld {
    /// The one index space bodies and pairs share (Unity's entities).
    entities: EntityIndices,
    pub(crate) bodies: Arena<Body, BodyId>,
    pub(crate) pairs: Arena<PairEntity, PairId>,
    pub(crate) settings: Settings,
    pub(crate) simulation: Simulation,
    pub(crate) config: SimulationConfig,
    pub(crate) state: SimulationState,
    pub(crate) hermite: HermiteIntegration,
    pub(crate) budget: Budget,
    pub(crate) quirks: Quirks,
    pub(crate) frame: FrameClock,
    pub(crate) report: FrameReport,
    /// The surface grid's state and the frame's GPU job list (`usim::surface`).
    pub(crate) surface: SurfaceWorld,
    command_buffers: [Vec<Command>; COMMAND_BUFFERS],
    /// User edits waiting for `WriteECSDataSystem`, in the order they were made.
    pending_edits: Vec<(BodyId, BodyEdit)>,
    /// `Simulation._entitiesToInitialize`, in the order they were added.
    pending_bodies: Vec<BodyId>,
}

impl UsWorld {
    /// A world as US is right after a scene load (arch §3.3 "Sim-load hooks"): `SimulationState` and the budget's
    /// `Performance` reset to zero (so the real-time budget starts at one substep), `GravityEnabled` on. `speed` is
    /// `TargetTimeStepPerRealSec` for the first frame (a non-finite or negative one is 0: paused).
    pub fn new(settings: Settings, quirks: Quirks, speed: f64) -> UsWorld {
        let config = SimulationConfig { performance: TimeStepPerformance::default(), ..SimulationConfig::default() };
        let surface = SurfaceWorld::new(settings.surface_resolution, settings.surface_material_slots);
        UsWorld {
            entities: EntityIndices::default(),
            bodies: Arena::default(),
            pairs: Arena::default(),
            settings,
            simulation: Simulation { target_time_step_per_real_sec: sanitize_speed(speed), ..Simulation::default() },
            config,
            state: SimulationState::default(),
            hermite: HermiteIntegration::default(),
            budget: Budget::default(),
            quirks,
            frame: FrameClock::default(),
            report: FrameReport::default(),
            surface,
            command_buffers: Default::default(),
            pending_edits: Vec::new(),
            pending_bodies: Vec::new(),
        }
    }

    // ---- US's add, remove and edit paths (arch §5.7, §5.8) -----------------------------------------------------

    /// arch §5.8: `Simulation.AddBody`. The body waits in `_entitiesToInitialize` and joins at the next frame's
    /// `Simulation.Update` (`TryInitBodies`), so it is in that frame's gravity validation and initialisation. Its
    /// mass, radius and density go through US's setters (arch §5.7); a density of 0 becomes
    /// `Utilities.Density(mass, radius)` when it joins (arch §3.1, `Body.cs:3058-3061`), so edits made while it waits
    /// count. Fragments are ECS-spawned (a command buffer), never added here.
    pub fn add_body(&mut self, mut body: Body) -> Result<BodyId, UsimError> {
        if body.managed.is_none() {
            return Err(UsimError::Rejected("body", "a fragment is made by a command buffer, not add_body"));
        }
        body.position.value = finite3(body.position.value, "position")?;
        body.velocity.value = finite3(body.velocity.value, "velocity")?;
        body.angular_velocity.value = finite3(body.angular_velocity.value, "angular velocity")?;
        if !body.rotation.value.is_finite() {
            return Err(UsimError::NotFinite("rotation"));
        }
        body.mass.value = physics_mass_setter(body.mass.value, &self.quirks).ok_or(UsimError::NotFinite("mass"))?;
        body.radius.value = radius_setter(body.radius.value, body.mass.value)
            .ok_or(UsimError::Rejected("radius", "not finite or not above 0"))?;
        if body.density.value != 0.0 {
            body.density.value =
                density_setter(body.density.value).ok_or(UsimError::Rejected("density", "not finite or not above 0"))?;
        }
        // `InitializeDOTS` leaves `previousValue` at 0 (`Body.cs:3066-3077`); copying the value instead changes
        // nothing, as `initialize_bodies` sets `previousValue` before any system reads it.
        body.position.previous_value = body.position.value;
        body.velocity.previous_value = body.velocity.value;
        body.pending = true;
        let id = self.bodies.insert(&mut self.entities, body);
        self.pending_bodies.push(id);
        Ok(id)
    }

    /// arch §5.8: `Body.ScheduleKill(reason)` adds `DestroyEntity { reason }` once; the next frame's
    /// `DestroyEntitySystem` removes the body (before that frame's integration). A body still waiting to join is
    /// dropped at once (`Simulation.RemoveBody` before `TryInitBodies`), with no report.
    pub fn remove_body(&mut self, id: BodyId, reason: KillReason) -> Result<(), UsimError> {
        let body = self.bodies.get_mut(id).ok_or(UsimError::NoSuchBody(id))?;
        if body.pending {
            self.bodies.remove(&mut self.entities, id);
            self.pending_bodies.retain(|&p| p != id);
            return Ok(());
        }
        if body.destroy_entity.is_none() {
            body.destroy_entity = Some(reason);
        }
        Ok(())
    }

    /// arch §5.7: a user edit through the managed `Body` setter, copied into the body by the next frame's
    /// `WriteECSDataSystem` (`PreIntegratorGroup`). A body still waiting to join takes it at once. Values a US setter
    /// drops (non-finite, or a radius or density ≤ 0) are an `Err`.
    pub fn edit(&mut self, id: BodyId, edit: BodyEdit) -> Result<(), UsimError> {
        let quirks = self.quirks;
        let body = self.bodies.get(id).ok_or(UsimError::NoSuchBody(id))?;
        let resolved = match edit {
            BodyEdit::Position(p) => BodyEdit::Position(finite3(p, "position")?),
            BodyEdit::Velocity(v) => BodyEdit::Velocity(finite3(v, "velocity")?),
            BodyEdit::AngularVelocity(w) => BodyEdit::AngularVelocity(finite3(w, "angular velocity")?),
            BodyEdit::Rotation(q) => {
                if !q.is_finite() {
                    return Err(UsimError::NotFinite("rotation"));
                }
                BodyEdit::Rotation(q)
            }
            BodyEdit::PhysicsMass(m) => {
                BodyEdit::PhysicsMass(physics_mass_setter(m, &quirks).ok_or(UsimError::NotFinite("mass"))?)
            }
            // mat §5.6: the `TargetMass` setter has no check of its own; a non-finite value is refused at this edge.
            BodyEdit::TargetMass(m) if body.mass_radius_density_target.is_some() => {
                BodyEdit::TargetMass(finite(m, "target mass")?)
            }
            BodyEdit::TargetMass(m) => {
                BodyEdit::PhysicsMass(physics_mass_setter(m, &quirks).ok_or(UsimError::NotFinite("mass"))?)
            }
            BodyEdit::Radius(r) => {
                // The setter reads the managed `Mass`, which an earlier edit this frame may have set.
                let mass = self
                    .pending_edits
                    .iter()
                    .rev()
                    .find_map(|&(i, e)| match e {
                        BodyEdit::PhysicsMass(m) if i == id => Some(m),
                        _ => None,
                    })
                    .unwrap_or(body.mass.value);
                BodyEdit::Radius(radius_setter(r, mass).ok_or(UsimError::Rejected("radius", "not finite or not above 0"))?)
            }
            BodyEdit::Density(d) => {
                BodyEdit::Density(density_setter(d).ok_or(UsimError::Rejected("density", "not finite or not above 0"))?)
            }
            BodyEdit::SurfaceSoftness(s) => BodyEdit::SurfaceSoftness(finite(s, "surface softness")?),
            BodyEdit::Viscosity(v) => BodyEdit::Viscosity(finite(v, "viscosity")?),
            BodyEdit::Cohesion(v) => BodyEdit::Cohesion(finite(v, "cohesion")?),
        };
        if body.pending {
            if let Some(b) = self.bodies.get_mut(id) {
                apply_edit(b, resolved);
            }
        } else {
            self.pending_edits.push((id, resolved));
        }
        Ok(())
    }

    // ---- Read access ---------------------------------------------------------------------------------------------

    /// A body of this world, including one still waiting to join (`Body::is_pending`).
    pub fn body(&self, id: BodyId) -> Option<&Body> {
        self.bodies.get(id)
    }

    /// Every body in rising index order, including ones still waiting to join.
    pub fn bodies(&self) -> impl Iterator<Item = (BodyId, &Body)> {
        self.bodies.iter()
    }

    /// Every live collision pair in rising index order. Pair entities US has already stripped of their `CollisionPair`
    /// (`removed`, kept while their `ImpactEvent` lives on) are left out.
    pub fn pairs(&self) -> impl Iterator<Item = (PairId, &PairEntity)> {
        self.pairs.iter().filter(|(_, p)| !p.pair.removed)
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The settings `ConfigurationSystem` copies at the start of each frame.
    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    pub fn quirks(&self) -> &Quirks {
        &self.quirks
    }

    pub fn config(&self) -> &SimulationConfig {
        &self.config
    }

    pub fn state(&self) -> &SimulationState {
        &self.state
    }

    pub fn simulation(&self) -> &Simulation {
        &self.simulation
    }

    /// What happened in the last frame.
    pub fn report(&self) -> &FrameReport {
        &self.report
    }

    // ---- For the systems -----------------------------------------------------------------------------------------

    /// Ids of the bodies in the simulation (not waiting to join), in rising index order.
    pub(crate) fn live_ids(&self) -> Vec<BodyId> {
        self.bodies.iter().filter(|(_, b)| !b.pending).map(|(id, _)| id).collect()
    }

    /// A body in the simulation; `None` for a stale id or a body still waiting to join (it has no entity yet).
    pub(crate) fn live_body(&self, id: BodyId) -> Option<&Body> {
        self.bodies.get(id).filter(|b| !b.pending)
    }

    pub(crate) fn body_mut(&mut self, id: BodyId) -> Option<&mut Body> {
        self.bodies.get_mut(id).filter(|b| !b.pending)
    }

    /// Queues a structural change on `buffer`; it plays when that buffer's system runs.
    pub(crate) fn queue(&mut self, buffer: CommandBuffer, command: Command) {
        self.command_buffers[buffer as usize].push(command);
    }

    /// Plays `buffer` in queue order. Commands on entities that are gone are skipped.
    pub(crate) fn play_command_buffer(&mut self, buffer: CommandBuffer) {
        let commands = std::mem::take(&mut self.command_buffers[buffer as usize]);
        for command in commands {
            match command {
                Command::CreateBody(body) => {
                    let mut body = *body;
                    body.pending = false;
                    let id = self.bodies.insert(&mut self.entities, body);
                    self.report.push(ReportEvent::BodyAdded { id });
                }
                Command::DestroyBody(id) => {
                    if self.bodies.remove(&mut self.entities, id).is_some() {
                        self.report.push(ReportEvent::BodyRemoved { id, reason: KillReason::None });
                    }
                }
                Command::EditBody(id, f) => {
                    if let Some(b) = self.body_mut(id) {
                        f(b);
                    }
                }
                Command::CreatePair(pair) => {
                    self.pairs.insert(&mut self.entities, *pair);
                }
                Command::DestroyPair(id) => {
                    self.pairs.remove(&mut self.entities, id);
                }
                Command::EditPair(id, f) => {
                    if let Some(p) = self.pairs.get_mut(id) {
                        f(p);
                    }
                }
            }
        }
    }

    /// arch §5.1, §5.8: `Simulation.Update`'s `TryInitBodies`: every added body joins, in the order it was added. A
    /// density still 0 becomes `Utilities.Density(Mass, Radius)` through the setter (`Body.cs:3058-3061`); a dropped
    /// value leaves it at 0, as US's setter does.
    pub(crate) fn try_init_bodies(&mut self) {
        let surface_grid = self.settings.surface_grid;
        let g = self.settings.gravity();
        for id in std::mem::take(&mut self.pending_bodies) {
            if let Some(b) = self.bodies.get_mut(id) {
                if b.density.value == 0.0
                    && let Some(d) = density_setter(utilities_density(b.mass.value, b.radius.value))
                {
                    b.density.value = d;
                }
                // `Body.cs:3258`: the ECS entity is made here, with its `Surface` when the grid runs (SI §5.1).
                if surface_grid {
                    surface::on_entity_created(b, g);
                }
                b.pending = false;
                self.report.push(ReportEvent::BodyAdded { id });
            }
        }
    }
}

impl Body {
    /// Added but not yet in the simulation (it joins at the next frame's `Simulation.Update`).
    pub fn is_pending(&self) -> bool {
        self.pending
    }
}

/// `TargetTimeStepPerRealSec` as the port takes it: a non-finite or negative speed is 0 (paused).
pub(crate) fn sanitize_speed(speed: f64) -> f64 {
    if speed.is_finite() && speed > 0.0 {
        speed
    } else {
        0.0
    }
}

// ---- Systems of arch §5.7, §5.8 ----------------------------------------------------------------------------------

/// arch §5.8: `DestroyEntitySystem` (first in `PreIntegratorGroup`): for each body with `DestroyEntity` and a managed
/// body, `Body.Kill(reason)`, `Simulation.RemoveBody`, `Body.Destroy`, whose `OnDestroy` adds `PendingDestruction`.
pub(crate) fn destroy_entity_system(w: &mut UsWorld) {
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let Some(reason) = b.destroy_entity else { continue };
        if b.managed.is_none() {
            continue;
        }
        b.pending_destruction = Some(reason);
        w.report.push(ReportEvent::BodyRemoved { id, reason });
    }
}

/// arch §5.8: `PendingDestructionSystem` destroys every entity with `PendingDestruction` (its own buffer, played at once).
pub(crate) fn pending_destruction_system(w: &mut UsWorld) {
    for id in w.live_ids() {
        if w.live_body(id).is_some_and(|b| b.pending_destruction.is_some()) {
            w.bodies.remove(&mut w.entities, id);
        }
    }
}

/// arch §5.7: `WriteECSDataSystem`: the user's edits since the last frame reach the bodies, in the order made.
pub(crate) fn write_ecs_data_system(w: &mut UsWorld) {
    for (id, edit) in std::mem::take(&mut w.pending_edits) {
        if let Some(b) = w.body_mut(id) {
            apply_edit(b, edit);
        }
    }
}

/// arch §4.4 S10: `SignalRemovalSystem` (OrderLast): one-frame signals are removed (`DetermineTuningFactor`, `ImpactEventStart`).
pub(crate) fn signal_removal_system(w: &mut UsWorld) {
    for id in w.live_ids() {
        if let Some(b) = w.body_mut(id) {
            b.tags.remove(Tags::DETERMINE_TUNING_FACTOR);
        }
    }
    for id in w.pairs.ids() {
        if let Some(p) = w.pairs.get_mut(id) {
            p.impact_event_start = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::body::BodyKind;

    fn world() -> UsWorld {
        UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0)
    }

    fn planet(mass: f64, radius: f64) -> Body {
        let mut b = Body::new(BodyKind::Celestial);
        b.mass.value = mass;
        b.radius.value = radius;
        b
    }

    #[test]
    fn world_is_send_and_sync() {
        // A compile-time check: this does not build if `UsWorld` loses either (the game may share a world by `&`).
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<UsWorld>();
    }

    #[test]
    fn mass_setter_us_and_t1_3_fix() {
        // FR T1.3 worked example (tools/t22_mass_setter.py), validation on.
        let us = Quirks::universe_sandbox();
        let fix = Quirks { t1_3_mass_setter_floor: true, ..Quirks::universe_sandbox() };
        let cases: [(f64, f64, f64); 6] = [
            (-5.0, 5.0, 5.0),
            (1e-40, -1e-40, 9.10938291e-31),
            (5e-31, -5e-31, 9.10938291e-31),
            (1e-30, 1e-30, 1e-30),
            (4e52, 3e52, 3e52),
            (2e20, 2e20, 2e20),
        ];
        for (input, original, fixed) in cases {
            assert_eq!(physics_mass_setter(input, &us), Some(original), "US, {input}");
            assert_eq!(physics_mass_setter(input, &fix), Some(fixed), "fix, {input}");
        }
        let zero_us = physics_mass_setter(0.0, &us).unwrap();
        assert!(zero_us == 0.0 && zero_us.is_sign_negative(), "0 becomes -0.0 in US");
        let zero_fix = physics_mass_setter(0.0, &fix).unwrap();
        assert!(zero_fix == 0.0 && zero_fix.is_sign_positive(), "the fix keeps exact 0 massless");
        assert_eq!(physics_mass_setter(f64::NAN, &us), None);
        assert_eq!(physics_mass_setter(f64::INFINITY, &fix), None);
    }

    #[test]
    fn radius_and_density_setters() {
        assert_eq!(radius_setter(0.0, 1.0), None);
        assert_eq!(radius_setter(f64::NAN, 1.0), None);
        assert_eq!(radius_setter(1e30, 1.0), Some(8.70368613E+26));
        assert_eq!(radius_setter(1e30, 0.0), Some(1e30), "Mass <= 0 skips the upper clamp");
        assert_eq!(radius_setter(1e-40, 1.0), Some(1.61619926E-35));
        assert_eq!(density_setter(-1.0), None);
        assert_eq!(density_setter(1e200), Some(1.7E+156));
        assert_eq!(density_setter(1e-200), Some(3.03E-111));
    }

    #[test]
    fn add_body_waits_for_the_next_frame() {
        let mut w = world();
        let id = w.add_body(planet(5.97e24, 6.371e6)).unwrap();
        assert!(w.body(id).unwrap().is_pending());
        assert!(w.live_ids().is_empty(), "no system sees it before Simulation.Update");
        w.try_init_bodies();
        assert!(!w.body(id).unwrap().is_pending());
        assert_eq!(w.live_ids(), vec![id]);
        assert_eq!(w.report.events, vec![ReportEvent::BodyAdded { id }]);
    }

    #[test]
    fn add_body_density_from_mass_and_radius() {
        let mut w = world();
        let id = w.add_body(planet(5.97e24, 6.371e6)).unwrap();
        assert_eq!(w.body(id).unwrap().density.value, 0.0, "computed when the body joins (Body.cs:3058-3061)");
        // An edit made while it waits is seen by that density.
        w.edit(id, BodyEdit::Radius(7.0e6)).unwrap();
        w.try_init_bodies();
        let expected = 5.97e24 / (4.1887902047863905 * 7.0e6f64.powf(3.0));
        assert_eq!(w.body(id).unwrap().density.value, expected);
        // A set density goes through the setter instead.
        let mut b = planet(1.0, 1.0);
        b.density.value = 1e200;
        let id2 = w.add_body(b).unwrap();
        assert_eq!(w.body(id2).unwrap().density.value, 1.7E+156);
    }

    #[test]
    fn add_body_rejects_bad_input() {
        let mut w = world();
        let mut b = planet(1.0, 1.0);
        b.position.value.x = f64::NAN;
        assert_eq!(w.add_body(b), Err(UsimError::NotFinite("position")));
        assert!(matches!(w.add_body(planet(1.0, 0.0)), Err(UsimError::Rejected("radius", _))));
        assert!(matches!(w.add_body(Body::new(BodyKind::Fragment)), Err(UsimError::Rejected("body", _))));
        // The mass goes through the setter: a tiny positive mass turns negative in US.
        let id = w.add_body(planet(5e-31, 1.0)).unwrap();
        assert_eq!(w.body(id).unwrap().mass.value, -5e-31);
    }

    #[test]
    fn remove_body_paths() {
        let mut w = world();
        let pending = w.add_body(planet(1.0, 1.0)).unwrap();
        w.remove_body(pending, KillReason::Deletion).unwrap();
        assert!(w.body(pending).is_none(), "a body still waiting to join is dropped at once");
        assert!(w.pending_bodies.is_empty());

        let id = w.add_body(planet(1.0, 1.0)).unwrap();
        w.try_init_bodies();
        w.remove_body(id, KillReason::Deletion).unwrap();
        w.remove_body(id, KillReason::Collision).unwrap();
        assert_eq!(w.body(id).unwrap().destroy_entity, Some(KillReason::Deletion), "ScheduleKill adds it once");
        w.report.clear();
        destroy_entity_system(&mut w);
        pending_destruction_system(&mut w);
        assert!(w.body(id).is_none());
        assert_eq!(w.report.events, vec![ReportEvent::BodyRemoved { id, reason: KillReason::Deletion }]);
        assert_eq!(w.remove_body(id, KillReason::Deletion), Err(UsimError::NoSuchBody(id)));
        let again = w.add_body(planet(1.0, 1.0)).unwrap();
        assert_eq!((again.index, again.version), (id.index, id.version + 1));
    }

    #[test]
    fn destroy_needs_a_managed_body() {
        // arch §5.8: `DestroyEntitySystem` finds the body through `EntityRegister`; a fragment not yet instantiated has
        // none, so its `DestroyEntity` waits.
        let mut w = world();
        let mut f = Body::new(BodyKind::Fragment);
        f.destroy_entity = Some(KillReason::Timeout);
        w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(f)));
        w.play_command_buffer(CommandBuffer::Fragmentation);
        let id = w.live_ids()[0];
        destroy_entity_system(&mut w);
        pending_destruction_system(&mut w);
        assert!(w.live_body(id).is_some());
    }

    #[test]
    fn edits_wait_for_write_ecs_data() {
        let mut w = world();
        let id = w.add_body(planet(1e20, 1e5)).unwrap();
        w.try_init_bodies();
        let p = DVec3::new(1.0, 2.0, 3.0);
        w.edit(id, BodyEdit::Position(p)).unwrap();
        w.edit(id, BodyEdit::PhysicsMass(5e-31)).unwrap();
        w.edit(id, BodyEdit::Radius(1e30)).unwrap();
        assert_eq!(w.body(id).unwrap().position.value, DVec3::ZERO, "not before WriteECSDataSystem");
        write_ecs_data_system(&mut w);
        let b = w.body(id).unwrap();
        assert_eq!((b.position.value, b.position.previous_value), (p, p));
        assert_eq!(b.mass.value, -5e-31);
        assert_eq!(b.radius.value, 1e30, "the radius setter saw the edited (negative) mass: no upper clamp");
        assert_eq!(w.edit(id, BodyEdit::Density(0.0)), Err(UsimError::Rejected("density", "not finite or not above 0")));
        assert_eq!(w.edit(id, BodyEdit::Velocity(DVec3::NAN)), Err(UsimError::NotFinite("velocity")));
    }

    #[test]
    fn edit_mass_with_t1_3_fix() {
        let mut w = UsWorld::new(Settings::default(), Quirks { t1_3_mass_setter_floor: true, ..Quirks::default() }, 600.0);
        let id = w.add_body(planet(1e20, 1e5)).unwrap();
        w.try_init_bodies();
        w.edit(id, BodyEdit::PhysicsMass(5e-31)).unwrap();
        write_ecs_data_system(&mut w);
        assert_eq!(w.body(id).unwrap().mass.value, 9.10938291e-31);
    }

    #[test]
    fn command_buffers_play_in_queue_order() {
        let mut w = world();
        let id = w.add_body(planet(1.0, 1.0)).unwrap();
        w.try_init_bodies();
        w.queue(CommandBuffer::CollisionDetection, Command::EditBody(id, Box::new(|b| b.composition.softness = 1.0)));
        w.queue(CommandBuffer::CollisionDetection, Command::EditBody(id, Box::new(|b| b.composition.softness += 1.0)));
        w.play_command_buffer(CommandBuffer::PostCollisionEvents);
        assert_eq!(w.body(id).unwrap().composition.softness, 1.0, "another buffer plays nothing of it");
        w.play_command_buffer(CommandBuffer::CollisionDetection);
        assert_eq!(w.body(id).unwrap().composition.softness, 2.0);
        // A destroyed entity's later commands are skipped.
        w.queue(CommandBuffer::Fragmentation, Command::DestroyBody(id));
        w.queue(CommandBuffer::Fragmentation, Command::EditBody(id, Box::new(|b| b.composition.softness = 9.0)));
        w.play_command_buffer(CommandBuffer::Fragmentation);
        assert!(w.body(id).is_none());
    }

    #[test]
    fn signals_are_removed() {
        let mut w = world();
        let mut b = planet(1.0, 1.0);
        b.tags.insert(Tags::DETERMINE_TUNING_FACTOR);
        let id = w.add_body(b).unwrap();
        w.try_init_bodies();
        w.queue(
            CommandBuffer::CollisionEvents,
            Command::CreatePair(Box::new(PairEntity { impact_event_start: true, ..Default::default() })),
        );
        w.play_command_buffer(CommandBuffer::CollisionEvents);
        // Pairs and bodies share one index space (Unity's entities): the pair is entity 1, after the body.
        assert_eq!(w.pairs().map(|(p, _)| (p.index, p.version)).collect::<Vec<_>>(), vec![(1, 1)]);
        signal_removal_system(&mut w);
        assert!(!w.body(id).unwrap().tags.contains(Tags::DETERMINE_TUNING_FACTOR));
        assert!(w.pairs().all(|(_, p)| !p.impact_event_start));
    }
}
