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
//! | 4 | `StellarDeathSystem` | stars | 3 | slot (P7) |
//! | 5 | `TimedExplosionSystem` | explosion | 2 | slot (P4) |
//! | | **game ECS `Update`** (arch §4.5) | | | |
//! | 6 | `ReadNBodySystem` → `Simulation.Update` | frame | 1 | built |
//! | 7 | `AutoSpeedSystem` | frame | 1 | stub (the game sets the speed) |
//! | 8 | `UpdateBudgetSystem` | fragment | 1 | built |
//! | 9 | `ParticleTransitionSystem` | particles | 2 | slot (P4) |
//! | 10 | `ParticleLifetimeSystem` | particles | 1 | built |
//! | 11 | `TriggerNovaSystem` | stars | 3 | slot (P7) |
//! | 12 | `SmoothObliquitySystem` | tides | 2 | slot (P4) |
//! | 13 | `MagneticJetSystem` | stars | 3 | slot (P7) |
//! | 14 | `RemoveDeadBodiesSystem` | — | 1 | no work: `Kill` and `Destroy` run together in `DestroyEntitySystem` |
//! | | **PreIntegratorGroup** | | | |
//! | 15 | `DestroyEntitySystem` | world | 1 | built |
//! | 16 | `PendingDestructionSystem` | world | 1 | built |
//! | 17 | `WriteECSDataSystem` | world | 1 | built |
//! | 18 | `AtmosphericDragSystem` | atmosphere | 3 | slot (P7) |
//! | 19 | `ForceIntegrationSystem` | spin | 1 | built (rigid bodies; P4 adds the deformable torque job) |
//! | 20 | `IntegratorBaseSystem` | frame (+ gravity, hermite) | 1 | built |
//! | | **IntegratorGroup** | | | |
//! | 21 | `PreIntegratorSubstepSystemTimer` | frame | 1 | built |
//! | 22 | `TimestepSystem` (substep) | frame | 1 | built |
//! | 23 | `OrientationIntegratorSystem` (substep) | spin | 1 | built (rigid bodies; P4 adds the deformable job) |
//! | 24 | `HermitePredictorSystem` (substep) | hermite | 1 | built |
//! | 25 | `AdaptiveGravitySystem` (substep × iterations) | gravity | 1 | built |
//! | 26 | `HermiteAdaptiveCorrectorSystem` (substep × iterations) | hermite | 1 | built |
//! | 27 | `GravityEffectsSystem` (substep) | gravity | 1 | built |
//! | 28 | `HermiteFinalCorrectorSystem` (substep) | hermite | 1 | built |
//! | 29 | `MathematicalPointSubstepSystem` (substep) | orbit | 1 | not built: never created here |
//! | 30 | `PostIntegratorSubstepSystemTimer` | frame | 1 | built |
//! | | **PostIntegratorGroup** | | | |
//! | 31 | `SimulationPropertiesSystem` | frame | 1 | built (state and radius swap; the system totals are not ported) |
//! | 32 | `ExplosionDragSystem` | explosion | 2 | slot (P4) |
//! | 33 | `BlackHoleSystem` | blackhole | 3 | slot (P7) |
//! | 34 | `GlobalDragSystem` | explosion | 2 | slot (P4) |
//! | 35 | `DeformationHeatingSystem` | tides | 2 | slot (P4) |
//! | 36 | `RadiationSystem` | radiation | 3 | slot (P7) |
//! | 37 | `TidalLockingSystem` | tides | 2 | slot (P4) |
//! | 38 | `StarSystem` | stars | 3 | slot (P7) |
//! | 39 | `StellarEvolutionSystem` | stars | 3 | slot (P7) |
//! | 40 | `LuminosityTargetSystem` | stars | 3 | slot (P7) |
//! | 41 | `TidalEffectSystem` | tides | 2 | slot (P4) |
//! | 42 | `DeformationSystem` | tides | 2 | slot (P4) |
//! | 43 | `ExpandExplosionSystem` | explosion | 2 | slot (P4) |
//! | 44 | `TemperatureSystem` | thermal | 1 | built |
//! | 45 | `BarycenterMaintenanceSystem` | orbit | 1 | not built: never created here |
//! | 46 | `DOTS.AgeSystem` | frame | 1 | built |
//! | 47 | `ExpansionSystem` | explosion | 2 | slot (P4) |
//! | 48 | `MassRadiusDensityTargetSystem` | materials | 1 | built |
//! | 49 | `CompositionSystem` | materials | 1 | built |
//! | 50 | `PostIntegratorCommandBufferSystem` | world | 1 | built |
//! | 51 | `MassLossSystem` | atmosphere | 3 | slot (P7) |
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
//! | 65 | `StellarCollisionSystem` | stars | 3 | slot (P7) |
//! | 66 | `VolatilizationSystem` | atmosphere | 3 | slot (P7) |
//! | 67 | `ExplosionFragmentationSystem` | explosion | 2 | slot (P4) |
//! | 68 | `TotalFragmentationSystem` | fragment | 1 | built |
//! | 69 | `ImpactEventFragmentationSystem` | fragment | 1 | built |
//! | 70 | `SurfaceFragmentationSystem` | shedding | 2 | slot (P4) |
//! | 71 | `FragmentationCommandBufferSystem` | world | 1 | built |
//! | | **PostFragmentationGroup** | | | |
//! | 72 | `InstantiateFragmentSystem` | fragment | 1 | built |
//! | | **SurfaceSystemGroup** (Init, Reactive, Simulation, Readback; members in `order.txt`) | surface | 2 | slot (P5) |
//! | | **OrderLast** | | | |
//! | 73 | `RequestRemovalSystem` | world | 2 | slot (P4: its only physics request is `StabilizeDeformation`) |
//! | 74 | `FrameEndSystemTimer` (`LateSimulationSystemGroup`) | frame | 1 | built |
//! | 75 | `SignalRemovalSystem` | world | 1 | built |
//! | 76 | `EndSimulationEntityCommandBufferSystem` | world | 2 | built (only P4's `DeformationSystem` queues on it) |
//!
//! `AdvanceNBodySystem` (LateUpdate, `Simulation.AdvancePhysics`) is single-step bookkeeping with no physics effect
//! (arch §4.2) and is not ported.

use crate::usim::config::MAXIMUM_DELTA_TIME;
use crate::usim::world::{sanitize_speed, CommandBuffer, UsWorld};
use crate::usim::{collide, fragment, gravity, hermite, materials, orbit, particles, spin, thermal, world};

mod clock;

pub(crate) use clock::*;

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

        // InitializationSystemGroup
        configuration_system(self);
        frame_start_system_timer(self, now());
        // stellar_death_system(self);                    // stars §5.6 (P7)
        // timed_explosion_system(self);                  // expl §5.2 (P4)

        // Game ECS `Update` (arch §4.5)
        read_n_body_system(self);
        // The UI's speed change this frame: `ConfigurationSystem` reads it next frame (arch §4.2).
        self.simulation.target_time_step_per_real_sec = sanitize_speed(speed);
        auto_speed_system(self);
        fragment::update_budget_system(self);
        // particle_transition_system(self);              // expl §5.11 (P4)
        particles::particle_lifetime_system(self);
        // trigger_nova_system(self);                     // stars §5.6 (P7)
        // smooth_obliquity_system(self);                 // tidal §5.10 (P4)
        // magnetic_jet_system(self);                     // stars (P7)

        // PreIntegratorGroup
        world::destroy_entity_system(self);
        world::pending_destruction_system(self);
        world::write_ecs_data_system(self);
        // atmospheric_drag_system(self);                 // therm §5.11 (P7)
        spin::force_integration_system(self);
        integrator_base_system(self);

        // IntegratorGroup
        let budget_started = pre_integrator_substep_system_timer(self, now());
        // arch §4.3: the substep list runs `maxSteps` times; idle substeps (no time left) do nothing.
        for _ in 0..self.state.step_context.max_steps {
            timestep_system(self);
            spin::orientation_integrator_system(self);
            hermite::hermite_predictor_system(self);
            for _ in 0..self.hermite.iterations {
                gravity::adaptive_gravity_system(self);
                hermite::hermite_adaptive_corrector_system(self);
            }
            gravity::gravity_effects_system(self);
            hermite::hermite_final_corrector_system(self);
            orbit::mathematical_point_substep_system(self);
            self.state.step_context.steps_scheduled += 1;
        }
        post_integrator_substep_system_timer(self, now().filter(|_| budget_started));

        // PostIntegratorGroup
        simulation_properties_system(self);
        // explosion_drag_system(self);                   // expl §5.6, therm §5.9 (P4)
        // black_hole_system(self);                       // stars §5.7 (P7)
        // global_drag_system(self);                      // therm §5.14, expl §5.12 (P4)
        // deformation_heating_system(self);              // tidal §5.9 (P4)
        // radiation_system(self);                        // therm §5.2 (P7)
        // tidal_locking_system(self);                    // tidal §5.8 (P4)
        // star_system(self);                             // stars §5.3 (P7)
        // stellar_evolution_system(self);                // stars §5.4 (P7)
        // luminosity_target_system(self);                // stars §5.8, therm §5.8 (P7)
        // tidal_effect_system(self);                     // tidal §5.1 (P4)
        // deformation_system(self);                      // tidal §5.2-§5.7 (P4)
        // expand_explosion_system(self);                 // expl §5.5 (P4)
        thermal::temperature_system(self);
        orbit::barycenter_maintenance_system(self);
        age_system(self);
        // expansion_system(self);                        // mat §5.10 (P4)
        materials::mass_radius_density_target_system(self);
        materials::composition_system(self);
        self.play_command_buffer(CommandBuffer::PostIntegrator);
        // mass_loss_system(self);                        // therm §5.13 (P7)

        // CollisionGroup
        collide::collision_detection_system(self);
        collide::collision_mask_system(self);
        self.play_command_buffer(CommandBuffer::CollisionDetection);
        collide::collision_pair_overlap_system(self);
        self.play_command_buffer(CommandBuffer::CollisionPairOverlap);
        collide::collision_friction_system(self);
        collide::transfer_mass_system(self);
        collide::collision_events_system(self);
        self.play_command_buffer(CommandBuffer::CollisionEvents);
        collide::impact_event_system(self);
        collide::transfer_material_system(self);
        self.play_command_buffer(CommandBuffer::PostCollisionEvents);

        // Ungrouped
        materials::polytrope_system(self);

        // FragmentationGroup
        // stellar_collision_system(self);                // stars §5.5 (P7)
        // volatilization_system(self);                   // frag §5.9, §5.10 (P7)
        // explosion_fragmentation_system(self);          // expl §5.7 (P4)
        fragment::total_fragmentation_system(self);
        fragment::impact_event_fragmentation_system(self);
        // surface_fragmentation_system(self);            // frag §5.4 (P4)
        self.play_command_buffer(CommandBuffer::Fragmentation);

        // PostFragmentationGroup
        fragment::instantiate_fragment_system(self);

        // SurfaceSystemGroup
        // surface_system_group(self);                    // SI §4, STF §4: Init, Reactive, Simulation, Readback (P5)

        // OrderLast, LateSimulationSystemGroup, end of frame
        // request_removal_system(self);                  // `StabilizeDeformation` (P4)
        frame_end_system_timer(self, now());
        world::signal_removal_system(self);
        self.play_command_buffer(CommandBuffer::EndSimulation);

        FrameOutput { advance_time: self.state.advance_time, step_count: self.state.step_count }
    }
}

#[cfg(test)]
mod tests;
