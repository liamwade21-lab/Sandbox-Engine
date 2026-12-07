//! One frame and one substep in US's order, and the clock rules (port guide §1.1, §1.2, §4 step 1; arch §3.3,
//! §4.2-§4.5, §5.1-§5.5, §5.8, §7; `data/t01/order.txt`). The only caller of the systems.
//!
//! Every live physics system, in the order it runs. "slot" = a tier-2/3 system, a commented line in
//! `UsWorld::step_frame` that its phase turns into a call. Render, UI and audio systems (`RaycastSystem`,
//! `StellarPropertiesBlobSystem`, `AudioSystem`, `TrailRenderSystem`, `ProjectedPathSystem`, `SelectionSystem`,
//! `GizmosSystem`, `SelectionSystemCommandBufferSystem`, `ElementsSystem`, `ColorSystem`, `TrailNodeSystem`,
//! `RenderSpaceSystem`, `PlanetQuadtreeSystem`, `AppearanceStampSystem`, and the game-ECS list's display systems)
//! are left out, as are dead systems (port guide §1.3). They touch no simulated body's physics; the one physics write
//! among them, `ProjectedPathSystem`'s (`ProjectedPathSystem.cs:2408-2423`), moves the add tool's preview body, a UI
//! preview this port has no use for.
//!
//! | # | US system | module | tier | state |
//! |---|---|---|---|---|
//! | | **InitializationSystemGroup** | | | |
//! | 1 | `ConfigurationSystem` | frame | 1 | built |
//! | 2 | `FrameStartSystemTimer` | frame | 1 | built |
//! | 3 | `ReadECSDataSystem` | — | 1 | not needed: no managed mirror (world.rs) |
//! | 4 | `StellarDeathSystem` | stars | 3 | built (stars §5.6) |
//! | 5 | `TimedExplosionSystem` | explosion | 2 | built (expl §5.2, §5.11) |
//! | | **game ECS `Update`** (arch §4.5) | | | |
//! | 6 | `ReadNBodySystem` → `Simulation.Update` | frame | 1 | built |
//! | 7 | `AutoSpeedSystem` | frame | 1 | stub (the game sets the speed) |
//! | 8 | `UpdateBudgetSystem` | fragment | 1 | built |
//! | 9 | `ParticleTransitionSystem` | particles | 2 | no work: it needs `AllowTransition`, which only a loaded save sets (expl §5.11); the port loads no saves |
//! | 10 | `ParticleLifetimeSystem` | particles | 1 | built |
//! | 11 | `TriggerNovaSystem` | stars | 3 | no work: only the UI's supernova tool makes a `TimedSupernova` |
//! | 12 | `SmoothObliquitySystem` | tides | 2 | no work: it acts only on the UI's smoothed spin and obliquity edits (tidal §5.10), which the port has none of |
//! | 13 | `MagneticJetSystem` | stars | 3 | no work: pulsar jets are particles for the look |
//! | 14 | `RemoveDeadBodiesSystem` | — | 1 | no work: `Kill` and `Destroy` run together in `DestroyEntitySystem` |
//! | | **PreIntegratorGroup** | | | |
//! | 15 | `DestroyEntitySystem` | world | 1 | built |
//! | 16 | `PendingDestructionSystem` | world | 1 | built |
//! | 17 | `WriteECSDataSystem` | world | 1 | built |
//! | 18 | `AtmosphericDragSystem` | atmosphere | 3 | built (therm §5.11) |
//! | 19 | `ForceIntegrationSystem` | spin | 1 | built (rigid and deformable torque jobs) |
//! | 20 | `IntegratorBaseSystem` | frame (+ gravity, hermite) | 1 | built |
//! | | **IntegratorGroup** | | | |
//! | 21 | `PreIntegratorSubstepSystemTimer` | frame | 1 | built |
//! | 22 | `TimestepSystem` (substep) | frame | 1 | built |
//! | 23 | `OrientationIntegratorSystem` (substep) | spin | 1 | built (rigid and deformable jobs) |
//! | 24 | `HermitePredictorSystem` (substep) | hermite | 1 | built |
//! | 25 | `AdaptiveGravitySystem` (substep × iterations) | gravity | 1 | built |
//! | 26 | `HermiteAdaptiveCorrectorSystem` (substep × iterations) | hermite | 1 | built |
//! | 27 | `GravityEffectsSystem` (substep) | gravity | 1 | built |
//! | 28 | `HermiteFinalCorrectorSystem` (substep) | hermite | 1 | built |
//! | 29 | `MathematicalPointSubstepSystem` (substep) | orbit | 1 | not built: never created here |
//! | 30 | `PostIntegratorSubstepSystemTimer` | frame | 1 | built |
//! | | **PostIntegratorGroup** | | | |
//! | 31 | `SimulationPropertiesSystem` | frame | 1 | built (state and radius swap; the system totals are not ported) |
//! | 32 | `ExplosionDragSystem` | explosion (+ thermal's nova flux) | 2 | built (therm §5.9) |
//! | 33 | `BlackHoleSystem` | blackhole | 3 | built (stars §5.7) |
//! | 34 | `GlobalDragSystem` | explosion | 2 | built (`FixedGrid` frame only) |
//! | 35 | `DeformationHeatingSystem` | tides | 2 | built |
//! | 36 | `RadiationSystem` | radiation | 3 | built (therm §5.2) |
//! | 37 | `TidalLockingSystem` | tides | 2 | built |
//! | 38 | `StarSystem` | stars | 3 | built (stars §5.3) |
//! | 39 | `StellarEvolutionSystem` | stars | 3 | built (stars §5.4) |
//! | 40 | `LuminosityTargetSystem` | radiation | 3 | no work: only the UI's luminosity edit on a non-realistic star enables a `LuminosityTarget` (therm §5.8) |
//! | 41 | `TidalEffectSystem` | tides | 2 | built |
//! | 42 | `DeformationSystem` | tides | 2 | built |
//! | 43 | `ExpandExplosionSystem` | explosion | 2 | built (with the supernova light curve) |
//! | 44 | `TemperatureSystem` | thermal | 1 | built (with drag heating, therm §5.4) |
//! | 45 | `BarycenterMaintenanceSystem` | orbit | 1 | not built: never created here |
//! | 46 | `DOTS.AgeSystem` | frame | 1 | built |
//! | 47 | `ExpansionSystem` | materials | 1 | built (mat §5.10: gas fragments grow) |
//! | 48 | `MassRadiusDensityTargetSystem` | materials | 1 | built |
//! | 49 | `CompositionSystem` | materials (+ atmosphere's two jobs) | 1 | built (with `AtmosphereFromCompositionJob` and `AblationMassLossJob`, therm §5.10, §5.12) |
//! | 50 | `PostIntegratorCommandBufferSystem` | world | 1 | built |
//! | 51 | `MassLossSystem` | atmosphere | 3 | built (therm §5.13) |
//! | | **CollisionGroup** | | | |
//! | 52 | `CollisionDetectionSystem` | collide | 1 | built |
//! | 53 | `CollisionMaskSystem` | collide | 1 | built |
//! | 54 | `CollisionDetectionCommandBufferSystem` | world | 1 | built |
//! | 55 | `CollisionPairOverlapSystem` | collide | 1 | built |
//! | 56 | `CollisionPairOverlapCommandBufferSystem` | world | 1 | built |
//! | 57 | `CollisionFrictionSystem` | collide | 1 | built |
//! | 58 | `TransferMassSystem` | collide | 1 | built |
//! | 59 | `CollisionEventsSystem` | collide | 1 | built |
//! | 60 | `CollisionEventsCommandBufferSystem` | world | 1 | built |
//! | 61 | `ImpactEventSystem` | collide | 1 | built |
//! | 62 | `TransferMaterialSystem` | collide | 1 | built |
//! | 63 | `PostCollisionEventsCommandBufferSystem` | world | 1 | built |
//! | | **ungrouped** | | | |
//! | 64 | `DOTS.PolytropeSystem` | materials | 1 | built (gas giants' and stars' layers: tier-1 temperature reads them) |
//! | | **FragmentationGroup** | | | |
//! | 65 | `StellarCollisionSystem` | stars | 3 | built (stars §5.5) |
//! | 66 | `VolatilizationSystem` | fragment | 3 | built (frag §5.9, §5.10; not reproducible, port guide §5.3) |
//! | 67 | `ExplosionFragmentationSystem` | explosion | 2 | built |
//! | 68 | `TotalFragmentationSystem` | fragment | 1 | built |
//! | 69 | `ImpactEventFragmentationSystem` | fragment | 1 | built |
//! | 70 | `SurfaceFragmentationSystem` | shedding | 2 | built |
//! | 71 | `FragmentationCommandBufferSystem` | world | 1 | built |
//! | | **PostFragmentationGroup** | | | |
//! | 72 | `InstantiateFragmentSystem` | fragment | 1 | built |
//! | | **SurfaceSystemGroup** (`order.txt` 104-140; only with `Settings::surface_grid`; S = surface) | | | |
//! | S1 | `SurfaceInitElevationSystem` | surface | 2 | built |
//! | S2 | `SurfaceInitTemperatureSystem` | surface | 2 | built |
//! | S3 | `SurfaceElevationRangeSystem` | surface | 2 | built |
//! | S4 | `SurfaceInitCustomDataSystem` | surface | 2 | built (the game's seed is `SavedData`) |
//! | S5 | `SurfaceSharedDataSystem` (OrderLast) | surface (+ radiation's sources) | 2 | built |
//! | S6 | `SurfaceEjectionHeatSystem` | surface | 2 | built |
//! | S7 | `SurfaceChangeTemperatureSystem` | surface | 2 | built (no UI sends the signal) |
//! | S8 | `SurfaceMaterialTransferSystem` | surface | 2 | built |
//! | S9 | `SurfaceImpactHeatSystem` | surface | 2 | built |
//! | S10 | `SurfaceSteadyStateTemperatureSystem` | surface | 2 | built (no UI sends the signal) |
//! | S11 | `SurfacePaintSystem` | surface | 2 | not built: its shader field is null in US (STF §1) |
//! | S12 | `SurfaceClearFlowSystem` | surface | 2 | built (no UI sends the signal) |
//! | S13 | `SurfaceLaserSystem` | surface | 2 | not built: no laser tool in this game |
//! | S14 | `SurfaceRamPressureSystem` | surface | 2 | built |
//! | S15 | `SurfaceReplaceMaterialSystem` | surface | 2 | built (no UI sends the signal) |
//! | S16 | `SurfaceInstantPhaseChangeSystem` | surface | 2 | built |
//! | S17 | `SurfaceRedistGasSystem` | surface | 2 | built (no UI sends the signal) |
//! | S18 | `SurfaceSimulationConfigurationSystem` (OrderFirst) | surface | 2 | built (the lookup is the table's order) |
//! | S19 | `SurfaceEligibilitySystem` | surface | 2 | built |
//! | S20 | `SurfaceAtlasLayoutSystem` | surface | 2 | built |
//! | S21 | `SurfaceAtlasIndexer` | surface | 2 | built |
//! | S22 | `SurfaceMaterialTrackingSystem` | surface | 2 | built |
//! | S23 | `SurfaceInitMaterialSystem` | surface | 2 | built (no texture source exists here: no work) |
//! | S24 | `SurfaceSimulationPersistenceSystem` | surface | 2 | not built: saving |
//! | S25 | `SurfaceUpdateMaterialsSystem` | surface | 2 | built |
//! | S26 | `SurfaceChangeSeaLevelSystem` | surface | 2 | built |
//! | S27 | `SurfaceAdvanceSimSystem` | surface | 2 | built (render-only kernels marked) |
//! | S28 | `SurfaceCellInspectorSystem` | surface | 2 | not built: UI |
//! | S29 | `SurfaceSimulationDispatchSystem` (OrderFirst) | surface | 2 | built |
//! | S30 | `SurfaceReadbackTemperatureSystem` | surface | 2 | built |
//! | S31 | `SurfaceReadbackSeaLevelSystem` | surface | 2 | built |
//! | S32 | `SurfaceReadbackMaterialSumsSystem` | surface | 2 | built |
//! | S33 | `SurfaceReadbackElevationSystem` | surface | 2 | built |
//! | | **OrderLast** | | | |
//! | 73 | `RequestRemovalSystem` | world | 2 | no work: its only physics request, `StabilizeDeformation`, is the tag `Tags::STABILIZE_DEFORMATION`, which the stabilize job removes itself (removing the disabled component changes nothing else) |
//! | 74 | `FrameEndSystemTimer` (`LateSimulationSystemGroup`) | frame | 1 | built |
//! | 75 | `SignalRemovalSystem` | world (+ surface's signals) | 1 | built |
//! | 76 | `EndSimulationEntityCommandBufferSystem` | world | 2 | built (only `DeformationSystem` queues on it: the clamp's `TotalFragmentation`) |
//!
//! `AdvanceNBodySystem` (LateUpdate, `Simulation.AdvancePhysics`) is single-step bookkeeping with no physics effect
//! (arch §4.2) and is not ported.

use crate::usim::config::MAXIMUM_DELTA_TIME;
use crate::usim::world::{sanitize_speed, CommandBuffer, UsWorld};
use crate::usim::{
    atmosphere, blackhole, collide, explosion, fragment, gravity, hermite, materials, orbit, particles, radiation, shedding,
    spin, stars, surface, thermal, tides, world,
};

mod clock;
mod watch;

pub use watch::FiniteFault;
pub(crate) use watch::FiniteWatch;
#[cfg(test)]
pub(crate) use watch::probe;

pub(crate) use clock::*;

/// Test builds only: where `step_frame`'s time goes, part by part (the step-cost test, `acceptance::cost`). Nothing is
/// recorded until `laps::start` on this thread; outside tests the `lap!` lines are empty.
#[cfg(test)]
pub(crate) mod laps {
    use std::cell::RefCell;
    use std::time::Instant;

    #[derive(Default)]
    struct Laps {
        last: Option<Instant>,
        parts: Vec<(&'static str, f64)>,
    }

    thread_local! {
        static LAPS: RefCell<Option<Laps>> = const { RefCell::new(None) };
    }

    /// Starts recording on this thread (from nothing).
    pub(crate) fn start() {
        LAPS.with(|l| *l.borrow_mut() = Some(Laps::default()));
    }

    /// Stops recording: the seconds spent in each part since `start`, in the order first seen.
    pub(crate) fn stop() -> Vec<(&'static str, f64)> {
        LAPS.with(|l| l.borrow_mut().take().map(|l| l.parts).unwrap_or_default())
    }

    /// The time since the last lap (none at a frame's start, `name` = "") goes to `name`.
    pub(super) fn lap(name: &'static str) {
        LAPS.with(|l| {
            let mut l = l.borrow_mut();
            let Some(l) = l.as_mut() else { return };
            let now = Instant::now();
            if let (Some(last), false) = (l.last, name.is_empty()) {
                let s = (now - last).as_secs_f64();
                match l.parts.iter_mut().find(|p| p.0 == name) {
                    Some(p) => p.1 += s,
                    None => l.parts.push((name, s)),
                }
            }
            l.last = Some(now);
        });
    }
}

/// `laps::lap` in test builds, nothing otherwise.
macro_rules! lap {
    ($name:literal) => {
        #[cfg(test)]
        laps::lap($name);
    };
}

/// How many substeps a frame may take (arch §5.4, §5.5).
pub enum SubstepBudget<'a> {
    /// `UnbudgetedSubstepping`: up to `MaxSubsteps` (500). The setting for 1:1 runs (port guide §4).
    Unbudgeted,
    /// A fixed `maxStepCount`, clamped as US clamps the budget's: `max(1, min(n, MaxSubsteps))`.
    Fixed(i32),
    /// US's real-time budget (arch §5.5). The closure is the caller's clock, `realtimeSinceStartupAsDouble` in
    /// seconds; the core reads it at the four timer systems (frame start, before and after the substep loop, frame
    /// end), as US does, and never reads a clock itself. The budget's averages learn only on frames run with
    /// `RealTime` (US's timers run on every unpaused frame; without a clock there is nothing to measure), so a caller
    /// that wants US's budget passes `RealTime` on every frame. A non-finite reading is ignored: that timer does not
    /// update, and if the reading before the substep loop is the bad one, neither does the budget's after it.
    RealTime(&'a mut dyn FnMut() -> f64),
}

/// What one frame needs from outside.
pub struct FrameInput<'a> {
    /// Unity's `Time.deltaTime` (s, f32) before Unity's cap; the core applies the 0.1 s cap. Not above 0 (or NaN) is 0.
    pub delta_time: f32,
    /// Unity's `Time.smoothDeltaTime` (s, f32), which the mass, radius and density easing reads (mat §5.6). Unity does
    /// not cap it; not above 0 (or NaN) is 0. A caller with a fixed frame time passes the same value as `delta_time`.
    pub smooth_delta_time: f32,
    /// `TargetTimeStepPerRealSec` (sim s per real s), as the UI sets it during this frame: `ConfigurationSystem` uses
    /// it from the next frame (arch §4.2). 0 pauses; a non-finite or negative speed is 0.
    pub speed: f64,
    pub budget: SubstepBudget<'a>,
    /// `FPSCounter.FPS` (`1 / average(Time.smoothDeltaTime)`, initial 60), which the body budget reads (frag §5.11).
    pub fps: f32,
    /// `Environment.TickCount` (ms since boot), which seeds volatilization (frag §5.9). The other seeds read
    /// `ElapsedStepCount` (frag §5.0).
    pub tick_count: i32,
}

/// What one frame did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameOutput {
    /// `SimulationState.AdvanceTime`: sim seconds really covered (time the budget could not cover is dropped).
    pub advance_time: f64,
    /// `SimulationState.StepCount`: substeps that advanced time.
    pub step_count: i32,
}

/// This frame's inputs, for the systems.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FrameClock {
    /// `Time.deltaTime` after Unity's cap.
    pub delta_time: f32,
    /// `Time.smoothDeltaTime`, uncapped.
    pub smooth_delta_time: f32,
    pub fps: f32,
    pub tick_count: i32,
    /// `ConfigurationSystem.ForceUnbudgetedSubstepping`.
    pub unbudgeted: bool,
    /// `SubstepBudget::Fixed`.
    pub fixed_max_step_count: Option<i32>,
}

impl UsWorld {
    /// One Unity frame of US's physics (port guide §1.1), in `data/t01/order.txt`'s order.
    pub fn step_frame(&mut self, input: FrameInput<'_>) -> FrameOutput {
        let FrameInput { delta_time, smooth_delta_time, speed, budget, fps, tick_count } = input;
        self.report.clear();
        // arch §5.4: Unity clamps `Time.deltaTime` to `Time.maximumDeltaTime`.
        let delta_time = if delta_time > 0.0 { delta_time.min(MAXIMUM_DELTA_TIME) } else { 0.0 };
        let smooth_delta_time = if smooth_delta_time > 0.0 { smooth_delta_time } else { 0.0 };
        let (unbudgeted, fixed_max_step_count, mut clock) = match budget {
            SubstepBudget::Unbudgeted => (true, None, None),
            SubstepBudget::Fixed(n) => (false, Some(n), None),
            SubstepBudget::RealTime(c) => (false, None, Some(c)),
        };
        self.frame = FrameClock { delta_time, smooth_delta_time, fps, tick_count, unbudgeted, fixed_max_step_count };
        // A non-finite reading of the caller's clock is no reading: it must not poison the budget's averages for good.
        let mut now = || clock.as_mut().map(|c| (*c)()).filter(|t| t.is_finite());

        lap!("");
        self.watch_frame_start();
        // InitializationSystemGroup
        configuration_system(self);
        frame_start_system_timer(self, now());
        stars::stellar_death_system(self);
        explosion::timed_explosion_system(self);

        // Game ECS `Update` (arch §4.5)
        read_n_body_system(self);
        // The UI's speed change this frame: `ConfigurationSystem` reads it next frame (arch §4.2).
        self.simulation.target_time_step_per_real_sec = sanitize_speed(speed);
        auto_speed_system(self);
        fragment::update_budget_system(self);
        // `ParticleTransitionSystem`: no work (expl §5.11: only a loaded save sets `AllowTransition`).
        particles::particle_lifetime_system(self);
        lap!("start of frame");
        self.watch_point("start of frame");
        // `TriggerNovaSystem`: no work (only the UI's supernova tool makes a `TimedSupernova`).
        // `SmoothObliquitySystem`: no work (tidal §5.10: only the UI's smoothed spin and obliquity edits).
        // `MagneticJetSystem`: no work (pulsar jets are particles for the look).

        // PreIntegratorGroup
        world::destroy_entity_system(self);
        world::pending_destruction_system(self);
        world::write_ecs_data_system(self);
        lap!("pre: destroy, write ECS data");
        self.watch_point("pre: destroy, write ECS data");
        atmosphere::atmospheric_drag_system(self);
        lap!("pre: atmospheric drag");
        self.watch_point("pre: atmospheric drag");
        spin::force_integration_system(self);
        lap!("pre: force integration (torques)");
        self.watch_point("pre: force integration (torques)");
        integrator_base_system(self);
        lap!("pre: integrator base");
        self.watch_point("pre: integrator base");

        // IntegratorGroup
        let budget_started = pre_integrator_substep_system_timer(self, now());
        // arch §4.3: the substep list runs `maxSteps` times; idle substeps (no time left) do nothing.
        for _ in 0..self.state.step_context.max_steps {
            timestep_system(self);
            lap!("substeps: timestep");
            spin::orientation_integrator_system(self);
            lap!("substeps: orientation integrator");
            hermite::hermite_predictor_system(self);
            lap!("substeps: hermite predictor");
            for _ in 0..self.hermite.iterations {
                gravity::adaptive_gravity_system(self);
                lap!("substeps: adaptive gravity");
                hermite::hermite_adaptive_corrector_system(self);
                lap!("substeps: adaptive corrector");
            }
            gravity::gravity_effects_system(self);
            lap!("substeps: gravity effects");
            hermite::hermite_final_corrector_system(self);
            orbit::mathematical_point_substep_system(self);
            self.state.step_context.steps_scheduled += 1;
            lap!("substeps: final corrector");
        }
        post_integrator_substep_system_timer(self, now().filter(|_| budget_started));
        self.watch_point("substeps (integrator)");

        // PostIntegratorGroup
        simulation_properties_system(self);
        lap!("post: simulation properties");
        explosion::explosion_drag_system(self);
        blackhole::black_hole_system(self);
        explosion::global_drag_system(self);
        lap!("post: explosions, black holes");
        self.watch_point("post: explosions, black holes");
        tides::deformation_heating_system(self);
        lap!("post: deformation heating");
        radiation::radiation_system(self);
        lap!("post: radiation");
        self.watch_point("post: deformation heating, radiation");
        tides::tidal_locking_system(self);
        lap!("post: tidal locking");
        stars::star_system(self);
        stars::stellar_evolution_system(self);
        lap!("post: stars");
        self.watch_point("post: tidal locking, stars");
        // `LuminosityTargetSystem`: no work (therm §5.8: only the UI's luminosity edit enables a `LuminosityTarget`).
        tides::tidal_effect_system(self);
        lap!("post: tidal effect");
        tides::deformation_system(self);
        lap!("post: deformation");
        self.watch_point("post: tides, deformation");
        explosion::expand_explosion_system(self);
        lap!("post: expand explosion");
        thermal::temperature_system(self);
        lap!("post: temperature");
        self.watch_point("post: temperature");
        orbit::barycenter_maintenance_system(self);
        age_system(self);
        materials::expansion_system(self);
        lap!("post: age, expansion");
        self.watch_point("post: age, expansion");
        materials::mass_radius_density_target_system(self);
        lap!("post: mass/radius/density easing");
        self.watch_point("post: mass/radius/density easing");
        materials::composition_system(self);
        lap!("post: composition");
        self.watch_point("post: composition");
        self.play_command_buffer(CommandBuffer::PostIntegrator);
        lap!("post: post-integrator command buffer");
        self.watch_point("post: post-integrator command buffer");
        atmosphere::mass_loss_system(self);
        lap!("post: mass loss");
        self.watch_point("post: mass loss");

        // CollisionGroup
        collide::collision_detection_system(self);
        lap!("collision detection");
        collide::collision_mask_system(self);
        lap!("collision mask");
        self.play_command_buffer(CommandBuffer::CollisionDetection);
        lap!("collision detection command buffer");
        // Bounding spheres, collision masks and pairs only.
        self.watch_point_unchanged("collision detection");
        collide::collision_pair_overlap_system(self);
        self.play_command_buffer(CommandBuffer::CollisionPairOverlap);
        lap!("collision pair overlap");
        collide::collision_friction_system(self);
        lap!("collision friction");
        collide::transfer_mass_system(self);
        lap!("transfer mass");
        collide::collision_events_system(self);
        self.play_command_buffer(CommandBuffer::CollisionEvents);
        lap!("collision events");
        collide::impact_event_system(self);
        lap!("impact events");
        collide::transfer_material_system(self);
        self.play_command_buffer(CommandBuffer::PostCollisionEvents);
        lap!("transfer material");
        self.watch_point("collision overlap, transfer, events");

        // Ungrouped
        materials::polytrope_system(self);
        lap!("polytropes");
        // Polytrope layers only.
        self.watch_point_unchanged("polytropes");

        // FragmentationGroup
        stars::stellar_collision_system(self);
        lap!("stellar collisions");
        self.watch_point("stellar collisions");
        fragment::volatilization_system(self);
        lap!("volatilization");
        self.watch_point("volatilization");
        explosion::explosion_fragmentation_system(self);
        fragment::total_fragmentation_system(self);
        lap!("explosion, total fragmentation");
        fragment::impact_event_fragmentation_system(self);
        lap!("impact fragmentation");
        self.watch_point("explosion, total and impact fragmentation");
        shedding::surface_fragmentation_system(self);
        lap!("shedding");
        self.play_command_buffer(CommandBuffer::Fragmentation);

        // PostFragmentationGroup
        fragment::instantiate_fragment_system(self);
        lap!("fragmentation command buffer, instantiating fragments");
        self.watch_point("shedding, instantiating fragments");

        // SurfaceSystemGroup (SI §4, STF §4): only with the surface grid on (`Settings::surface_grid`).
        let surface_grid = surface::surface_grid_on(self);
        if surface_grid {
            // SurfaceInitGroup
            surface::surface_init_elevation_system(self);
            surface::surface_init_temperature_system(self);
            surface::surface_elevation_range_system(self);
            surface::surface_init_custom_data_system(self);
            surface::surface_shared_data_system(self);
            lap!("surface init group");
            // SurfaceReactiveGroup
            surface::surface_ejection_heat_system(self);
            surface::surface_change_temperature_system(self);
            surface::surface_material_transfer_system(self);
            surface::surface_impact_heat_system(self);
            surface::surface_steady_state_temperature_system(self);
            surface::surface_paint_system(self);
            surface::surface_clear_flow_system(self);
            surface::surface_laser_system(self);
            surface::surface_ram_pressure_system(self);
            surface::surface_replace_material_system(self);
            surface::surface_instant_phase_change_system(self);
            surface::surface_redist_gas_system(self);
            lap!("surface reactive group");
            // SurfaceSimulationGroup
            surface::surface_simulation_configuration_system(self);
            surface::surface_eligibility_system(self);
            surface::surface_atlas_layout_system(self);
            surface::surface_atlas_indexer(self);
            surface::surface_material_tracking_system(self);
            surface::surface_init_material_system(self);
            surface::surface_simulation_persistence_system(self);
            surface::surface_update_materials_system(self);
            surface::surface_change_sea_level_system(self);
            surface::surface_advance_sim_system(self);
            surface::surface_cell_inspector_system(self);
            lap!("surface simulation group");
            // SurfaceReadbackGroup
            surface::surface_simulation_dispatch_system(self);
            surface::surface_readback_temperature_system(self);
            surface::surface_readback_sea_level_system(self);
            surface::surface_readback_material_sums_system(self);
            surface::surface_readback_elevation_system(self);
            lap!("surface readback group");
        }

        // OrderLast, LateSimulationSystemGroup, end of frame
        // `RequestRemovalSystem`: no work (the stabilize job removes `StabilizeDeformation` itself).
        frame_end_system_timer(self, now());
        world::signal_removal_system(self);
        if surface_grid {
            // `SignalRemovalSystem`'s surface signals (`InitializeSurface`, the user edits).
            surface::surface_signal_removal(self);
        }
        self.play_command_buffer(CommandBuffer::EndSimulation);
        lap!("end of frame");
        self.watch_point("surface group, end of frame");

        FrameOutput { advance_time: self.state.advance_time, step_count: self.state.step_count }
    }
}

#[cfg(test)]
mod tests;
