//! US's globals (arch §3.3, §5.5, §6): `SimulationConfig`, `SimulationState`, `HermiteIntegration`, `StepContext`,
//! `TimeStepPerformance`, the managed settings `ConfigurationSystem` copies from, and the hard-coded constants.

use crate::usim::ids::BodyId;

// ---- G sources (arch §3.3, "G sources"; coll §6.2; frag §5.1) ----------------------------------------------------
//
// `SimulationConfig::g` (= `Settings::gravity()`, copied every frame by `ConfigurationSystem`) is read by most systems
// (arch §3.3's table). These are the literals the others hard-code; each later module uses the one its spec names.

/// The literal `6.6740831E-11`: `SimulationConfig.G`'s default and `NBodyGlobalOptions.GravitationalConstant`; hard-coded
/// in `CollisionPairOverlapSystem` (escape velocity), `CompositionSystem.cs:1044`, `StellarDeathSystem` (Schwarzschild
/// radius), `ParticleTransitionSystem` (max spin rate), `StellarEvolutionSystem`, `Equations` default arguments, and
/// `DeformationSystem`'s fallback when `Config.G == 0` (arch §3.3).
pub const G_LITERAL: f64 = 6.6740831E-11;

/// `HermiteFinalCorrectorSystem` copies `Config.G` once in `OnCreate`, before any scene sets it, so its safe-step maths
/// always uses the default (grav §4.1, arch cross-ticket notes).
// quirk kept (port guide §6.1): `HermiteFinalCorrectorSystem` keeps the `G` from start-up.
pub const G_FINAL_CORRECTOR: f64 = G_LITERAL;

/// `6.67E-11`: impact fragmentation's `vmin` (frag §5.1; coll §6.2's third variant).
// quirk kept (port guide §6.1): `vmin` uses `6.67E-11`, the max crater `6.6740831E-11`.
pub const G_VMIN: f64 = 6.67E-11;

// ---- Clock constants (arch §5.4) ---------------------------------------------------------------------------------

/// Unity's `Time.maximumDeltaTime` (`data/v01/timemanager.txt`): `Time.deltaTime` is clamped to it. Widened it is
/// `0.10000000149011612`.
pub const MAXIMUM_DELTA_TIME: f32 = 0.1;

/// The time the first frames after a load advance (arch §5.4 `targetAdvanceDt`).
pub const FIRST_FRAMES_ADVANCE: f64 = 1E-05;

/// `Tweakables.ValidateMassRadiusDensity`: `true` in every shipped scene (arch §9 question 4, settled).
pub const VALIDATE_MASS_RADIUS_DENSITY: bool = true;

/// `OrbitalSafeTimestepMode` (grav §3.2, §5.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OrbitalSafeTimestepMode {
    #[default]
    FourthOrder,
    SixthOrder,
    EighthOrder,
}

/// `FragmentationFlags` (`FragmentationFlags.cs`), a bit set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FragmentationFlags(pub u8);

impl FragmentationFlags {
    pub const IMPACT: FragmentationFlags = FragmentationFlags(1);
    pub const SPIN: FragmentationFlags = FragmentationFlags(2);
    pub const ROCHE: FragmentationFlags = FragmentationFlags(4);
    pub const TOTAL: FragmentationFlags = FragmentationFlags(8);
    pub const EXPLOSION: FragmentationFlags = FragmentationFlags(0x10);

    pub fn contains(self, other: FragmentationFlags) -> bool {
        self.0 & other.0 == other.0
    }

    /// `ToFlag(flag, on)` (`ConfigurationSystem.cs`).
    fn to_flag(flag: FragmentationFlags, on: bool) -> u8 {
        if on {
            flag.0
        } else {
            0
        }
    }
}

/// The managed settings `ConfigurationSystem` copies into `SimulationConfig` every frame (`Settings.Simulation.*`,
/// `Simulation.*`; defaults from their `[DefaultValue]`s, arch §6).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub adaptive_integration: bool,
    /// `Simulation.Tolerance`.
    pub tolerance: f64,
    /// `Simulation.savedGravity` (the scenario's G).
    pub saved_gravity: f64,
    /// `NBodyGlobalOptions.GravitationalConstant`.
    pub gravitational_constant: f64,
    pub enable_gravity: bool,
    pub enable_sim_gravity: bool,
    pub saved_n_body_gravity: bool,
    pub enable_collisions: bool,
    pub enable_fragments: bool,
    pub enable_volatiles: bool,
    pub enable_heating: bool,
    pub enable_deformation: bool,
    pub enable_collision_fragments: bool,
    pub enable_spin_fragmentation: bool,
    pub enable_roche_fragmentation: bool,
    pub enable_total_body_fragmentation: bool,
    pub enable_surface_fragmentation: bool,
    pub particle_expansion_enabled: bool,
    pub enable_black_hole_evaporation: bool,
    /// `EnableSupernovae` (stars §6, `SimulationSettings.cs:395`, default true): gates `Nova.Spawn`. Off, a Type Ia
    /// star is still deleted and a Type II stays in transition at full mass for good.
    pub enable_supernovae: bool,
    pub tidal_locking_multiplier: f64,
    /// s; `SubstepBudgetFPSThreshold = 1 / it`.
    pub physics_breakout_time: f64,
    pub enhanced_orbit_stability: bool,
    pub orbital_safe_timestep_mode: OrbitalSafeTimestepMode,
    pub max_correction_iterations: i32,
    /// `Settings.Global.MaxAttracting` (int): 64 with quality Auto on more than 4 cores (arch §6).
    pub max_attracting: i32,
    /// `Settings.Global.MaxNonAttracting` (int): 2048, the player default (Auto quality, frag §6).
    pub max_non_attracting: i32,
    /// `Preferences.BudgetTargetFPS` (f32, default 60): below it the budget shrinks in proportion (frag §5.11).
    pub budget_target_fps: f32,
    /// `Preferences.BudgetEnableReduction` (default true).
    pub budget_enable_reduction: bool,
    /// `Simulation.EnableBudgetReduction` (default true).
    pub enable_budget_reduction: bool,
    // The `Settings.Simulation` switches `TemperatureSystem` reads besides `EnableHeating` (therm §6).
    pub cooling_enabled: bool,
    pub enable_surface_heating: bool,
    pub star_heating: bool,
    pub supernova_heating: bool,
    pub fusion_heating: bool,
    pub atmosphere_heating: bool,
    pub tidal_heating: bool,
    /// Gates `ExplosionPower` (`DragPowerJob`, P4), ANDed with `enable_heating` and `enable_surface_heating` as US does
    /// (`TemperatureSystem.cs:~2840`).
    pub gas_drag_heating: bool,
    pub ram_pressure_heating: bool,
    pub cmb_heating: bool,
    /// `ApplyUniversalDrag` (expl §5.12; off), `DensityOfSpace` (kg/m³) and `DragCoefficient`: `GlobalDragSystem`.
    pub apply_universal_drag: bool,
    pub density_of_space: f64,
    pub drag_coefficient: f64,
    /// K (`_cmbTemperature`).
    pub cmb_temperature: f64,
    /// `VolatileSpeedMultiplier` (frag §5.9; default 1, range ±200): the volatile fragments' launch speed factor.
    pub volatile_speed_multiplier: f64,
    /// US's `ThreadSafeRandom.Seed` (`ThreadSafeRandom.cs:22-39`), which seeds the world's `ThreadSafeRandom` stream
    /// (each fragment's `StartEnergy`, frag §5.6) when it is first drawn from. The golden captures set 12345; in play US
    /// takes it from the clock (`DateTime.Now.Millisecond` + the thread id), so the caller passes its own clock's value.
    /// 0 is an ordinary seed here (US reads its clock for 0). It takes effect only until the first fragment is
    /// instantiated: the stream is made from it at its first draw and kept, so a change after that (`settings_mut`)
    /// changes nothing.
    pub random_seed: i32,
    // ---- The surface grid (SI §6, STF §6; `usim::surface`) -----------------------------------------------------
    /// Runs the surface grid's systems (this port's switch, B5). Off (the default): no body gets a `Surface`, the GPU
    /// job list stays empty and every body takes the single-point temperature step, as US does with the surface
    /// simulation unavailable. The game turns it on for a world whose atlas it could make. It cannot be turned off
    /// once a body has a `Surface` (`UsWorld::set_surface_grid`).
    pub surface_grid: bool,
    /// The port's own rule for a world without the surface grid (B8, "A world without the surface map"; not US's
    /// behaviour either way, so not a quirk): a body US would give a surface tile (`surface::would_have_tile`) but
    /// that has none reads its surface temperature from the single-point step, which in a merge gives about
    /// 100,000 K where US's grid keeps a few hundred. With `false` (the default) such a body takes no part in
    /// atmospheric mass loss (therm §5.13) or volatilization (frag §5.9): its surface temperature is not trusted.
    /// Everything else runs as it does. `true` lets it take part (the acceptance's replays fed the recorded surface
    /// temperature set it). A body with a tile, and one US gives none (fragments, stars, black holes), is never
    /// affected.
    pub trust_untiled_surface_temperature: bool,
    /// `AutomataResolution`: the atlas height in texels, a power of two from 16 to 2048
    /// (`surface::is_allowed_atlas_resolution`; US's own rule gives 256 to 2048; the atlas is twice as wide). The game
    /// picks it by US's rule (`surface::determine_best_atlas_size`). Read when
    /// the world is made (another value is US's default, 2048, with a warning); changed with
    /// `UsWorld::set_surface_resolution` until a body has a tile.
    pub surface_resolution: i32,
    /// `Preferences.MaterialSlots` (4; not above 0 means 4); read when the world is made.
    pub surface_material_slots: i32,
    /// `EnableHeatFlow` (lateral heat flow, HeatingFlags bit 1).
    pub enable_heat_flow: bool,
    /// `HeatFlowCapacity` (s/m², f32).
    pub heat_flow_capacity: f32,
    pub enable_diffusion: bool,
    pub enable_gas_flow: bool,
    pub enable_liquid_flow: bool,
    pub enable_geostrophic_wind: bool,
    pub enable_spin_liquid_flow_effects: bool,
    pub enable_spin_gas_flow_effects: bool,
    pub enable_tidal_liquid_flow_effects: bool,
    pub enable_tidal_gas_flow_effects: bool,
    pub enable_phases: bool,
    pub enable_silicate_flow: bool,
    pub silicate_melt_intensity: f32,
    /// Render settings that reach `PerObjectData.surfaceNormalStrength`.
    pub enable_surface_occlusion: bool,
    pub surface_occlusion_elevation_scale: f32,
    pub surface_occlusion_normal_intensity: f32,
    pub surface_occlusion_albedo_normals_flattening_strength: f32,
    /// `LowDensityImpactRadiusThreshold` (SI §5.7).
    pub low_density_impact_radius_threshold: f32,
    /// `Tweakables.craterDepth` (SI §6: serialized 2.0).
    pub crater_depth: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            adaptive_integration: true,
            tolerance: 1.0,
            saved_gravity: G_LITERAL,
            gravitational_constant: G_LITERAL,
            enable_gravity: true,
            enable_sim_gravity: true,
            saved_n_body_gravity: true,
            enable_collisions: true,
            enable_fragments: true,
            enable_volatiles: true,
            enable_heating: true,
            enable_deformation: true,
            enable_collision_fragments: true,
            enable_spin_fragmentation: true,
            enable_roche_fragmentation: true,
            enable_total_body_fragmentation: true,
            enable_surface_fragmentation: true,
            particle_expansion_enabled: true,
            enable_black_hole_evaporation: true,
            enable_supernovae: true,
            tidal_locking_multiplier: 1.0,
            physics_breakout_time: 0.0333,
            enhanced_orbit_stability: true,
            orbital_safe_timestep_mode: OrbitalSafeTimestepMode::FourthOrder,
            max_correction_iterations: 3,
            max_attracting: 64,
            max_non_attracting: 2048,
            budget_target_fps: 60.0,
            budget_enable_reduction: true,
            enable_budget_reduction: true,
            cooling_enabled: true,
            enable_surface_heating: true,
            star_heating: true,
            supernova_heating: true,
            fusion_heating: true,
            atmosphere_heating: true,
            tidal_heating: true,
            gas_drag_heating: true,
            ram_pressure_heating: true,
            cmb_heating: true,
            // `SimulationSettings.cs:929-931, 974-986`.
            apply_universal_drag: false,
            density_of_space: 0.1,
            drag_coefficient: 0.47,
            cmb_temperature: 2.72548,
            volatile_speed_multiplier: 1.0,
            random_seed: 12345,
            surface_grid: false,
            trust_untiled_surface_temperature: false,
            // `DetermineBestAtlasSize` on a card with more than 6051 MB (SI §3.1).
            surface_resolution: 2048,
            surface_material_slots: 4,
            // `SimulationSettings` defaults (STF §6, SI §6).
            enable_heat_flow: true,
            heat_flow_capacity: 2.08E-07,
            enable_diffusion: true,
            enable_gas_flow: true,
            enable_liquid_flow: true,
            enable_geostrophic_wind: true,
            enable_spin_liquid_flow_effects: true,
            enable_spin_gas_flow_effects: true,
            enable_tidal_liquid_flow_effects: true,
            enable_tidal_gas_flow_effects: true,
            enable_phases: true,
            enable_silicate_flow: false,
            silicate_melt_intensity: 1.0,
            enable_surface_occlusion: true,
            surface_occlusion_elevation_scale: 1.0,
            surface_occlusion_normal_intensity: 1.0,
            surface_occlusion_albedo_normals_flattening_strength: 1.0,
            low_density_impact_radius_threshold: 0.33,
            crater_depth: 2.0,
        }
    }
}

impl Settings {
    /// `SimulationSettings.EnableNBodyGravity` getter.
    pub fn enable_n_body_gravity(&self) -> bool {
        self.enable_gravity && self.saved_n_body_gravity
    }

    /// `Simulation.Gravity` for the active simulation (arch §3.3 "G sources"). The one-frame `G = 0` when N-body gravity
    /// is switched back on (arch §9 question 7) is not modelled.
    pub fn gravity(&self) -> f64 {
        if self.enable_gravity && self.enable_sim_gravity {
            if !self.enable_n_body_gravity() {
                return self.saved_gravity;
            }
            return self.gravitational_constant;
        }
        0.0
    }

    /// `SubstepBudgetFPSThreshold` getter.
    pub fn substep_budget_fps_threshold(&self) -> f64 {
        1.0 / self.physics_breakout_time
    }

    /// `FragmentationFlags` as `ConfigurationSystem.OnUpdate` builds them.
    pub fn fragmentation_flags(&self) -> FragmentationFlags {
        FragmentationFlags(
            FragmentationFlags::to_flag(FragmentationFlags::IMPACT, self.enable_collision_fragments)
                | FragmentationFlags::to_flag(FragmentationFlags::SPIN, self.enable_spin_fragmentation)
                | FragmentationFlags::to_flag(FragmentationFlags::ROCHE, self.enable_roche_fragmentation)
                | FragmentationFlags::to_flag(FragmentationFlags::TOTAL, self.enable_total_body_fragmentation)
                | FragmentationFlags::to_flag(FragmentationFlags::EXPLOSION, self.enable_surface_fragmentation),
        )
    }
}

/// The managed `Simulation`'s clock state (arch §5.1).
#[derive(Clone, Debug, PartialEq)]
pub struct Simulation {
    /// `TargetTimeStepPerRealSec`: sim seconds per real second. `ConfigurationSystem` reads last frame's value.
    pub target_time_step_per_real_sec: f64,
    /// `simTimeDelta` (`Simulation.TimeDelta`): last frame's `AdvanceTime`, as `AdvanceEnd` took it.
    pub time_delta: f64,
    /// `TimePassed`: the calendar, advanced one frame after the physics.
    pub time_passed: f64,
    /// `Synced`: `AdvanceEnd`'s result this frame (particle decay runs only while synced, expl §5.10).
    pub synced: bool,
}

impl Default for Simulation {
    fn default() -> Self {
        // arch §5.9: one day per real second.
        Simulation { target_time_step_per_real_sec: 86400.0, time_delta: 0.0, time_passed: 0.0, synced: false }
    }
}

/// `TimeStepData.TimeStepPerformance` (arch §5.5). `Default` is the all-zero struct `Reset()` leaves after a load.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimeStepPerformance {
    pub advance_realtime_taken: f64,
    pub average_advance_realtime_taken: f64,
    pub advance_step_realtime_taken: f64,
    pub average_step_realtime_taken: f64,
    pub budget_max_time_ms: f64,
    pub budget_utilization: f64,
    pub average_budget_utilization: f64,
    pub estimated_max_steps: i32,
    pub average_estimated_max_steps: f64,
    pub average_steps_taken: f64,
    pub scheduler_start_time: f64,
    pub scheduler_end_time: f64,
    pub frame_start_time: f64,
    pub frame_end_time: f64,
}

impl TimeStepPerformance {
    /// The constructor `new(maxTimeMS)` (arch §5.5 table).
    pub fn new(max_time_ms: f64) -> Self {
        TimeStepPerformance {
            advance_realtime_taken: 0.1,
            average_advance_realtime_taken: 0.1,
            advance_step_realtime_taken: 0.1,
            average_step_realtime_taken: 0.1,
            budget_max_time_ms: max_time_ms,
            budget_utilization: 0.1,
            average_budget_utilization: 0.1,
            estimated_max_steps: 1,
            average_estimated_max_steps: 1.0,
            average_steps_taken: 1.0,
            scheduler_start_time: 0.0,
            scheduler_end_time: 0.0,
            frame_start_time: 0.0,
            frame_end_time: 0.0,
        }
    }

    /// arch §5.5 `Start`.
    pub fn start(&mut self, time: f64, budget_time: f64) {
        self.scheduler_start_time = time;
        self.budget_max_time_ms = budget_time;
    }

    /// arch §5.5 `Stop`.
    pub fn stop(&mut self, end_time: f64, steps_taken: i32) {
        self.scheduler_end_time = end_time;
        self.advance_realtime_taken = (self.scheduler_end_time - self.scheduler_start_time) * 1000.0;
        self.advance_step_realtime_taken = self.advance_realtime_taken / steps_taken.max(1) as f64;
        self.average_advance_realtime_taken = self.average_advance_realtime_taken * 0.9 + self.advance_realtime_taken * 0.1;
        self.average_step_realtime_taken = self.average_step_realtime_taken * 0.9 + self.advance_step_realtime_taken * 0.1;
        self.average_steps_taken = self.average_steps_taken * 0.9 + steps_taken as f64 * 0.1;
        self.estimated_max_steps = cs_double_to_int(self.budget_max_time_ms / self.average_step_realtime_taken).max(1);
        self.average_estimated_max_steps = self.average_estimated_max_steps * 0.9 + self.estimated_max_steps as f64 * 0.1;
        self.budget_utilization = self.average_advance_realtime_taken / self.budget_max_time_ms;
        self.average_budget_utilization = self.average_budget_utilization * 0.9 + self.budget_utilization * 0.1;
    }
}

// ---- C# and Unity.Mathematics semantics where Rust's differ -------------------------------------------------------

/// C#'s `(int)` of a double: truncation; NaN and out-of-range give `int.MinValue` (x64 `cvttsd2si`), where Rust's
/// `as` saturates.
pub fn cs_double_to_int(x: f64) -> i32 {
    if x.is_nan() || x >= 2147483648.0 || x < -2147483648.0 {
        i32::MIN
    } else {
        x as i32
    }
}

/// Unity.Mathematics `math.min(double, double)` (`data/v07/unimath/math.cs:5418`): `y` unless `y` is NaN or `x < y`.
// The negated comparison is the NaN rule itself.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn math_min(x: f64, y: f64) -> f64 {
    if !y.is_nan() && !(x < y) {
        y
    } else {
        x
    }
}

/// Unity.Mathematics `math.max(double, double)` (`math.cs:5550`): `y` unless `y` is NaN or `x > y`.
// The negated comparison is the NaN rule itself.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn math_max(x: f64, y: f64) -> f64 {
    if !y.is_nan() && !(x > y) {
        y
    } else {
        x
    }
}

/// Unity.Mathematics `math.round(double)` = `Math.Round`: half to even (arch §5.4).
pub fn math_round(x: f64) -> f64 {
    x.round_ties_even()
}

/// `SimulationConfig` (arch §3.3). `Default` is `ConfigurationSystem.OnCreate`'s values.
#[derive(Clone, Debug, PartialEq)]
pub struct SimulationConfig {
    pub g: f64,
    pub timestep_tolerance: f64,
    pub desired_delta: f64,
    pub gas_fragments_density_factor: f64,
    pub friction_coefficient: f64,
    pub normal_tangential_friction_ratio: f64,
    pub enable_sim_gravity: bool,
    pub enable_n_body_gravity: bool,
    pub enable_collision: bool,
    pub enable_fragmentation: bool,
    pub enable_volatiles: bool,
    pub enable_heating: bool,
    pub enable_deformation: bool,
    pub fragmentation_flags: FragmentationFlags,
    pub enable_gas_expansion: bool,
    pub enable_black_hole_evaporation: bool,
    pub adaptive: bool,
    pub min_substeps: i32,
    pub max_substeps: i32,
    pub target_min_fps: f32,
    pub unbudgeted_substepping: bool,
    pub tidal_locking_multiplier: f32,
    pub performance: TimeStepPerformance,
    /// The `GravityEnabled` tag on the config entity (arch §3.3).
    pub gravity_enabled: bool,
}

impl Default for SimulationConfig {
    fn default() -> Self {
        SimulationConfig {
            g: G_LITERAL,
            timestep_tolerance: 1.0,
            desired_delta: 0.0,
            gas_fragments_density_factor: 0.05,
            friction_coefficient: 50.0,
            normal_tangential_friction_ratio: 0.02,
            enable_sim_gravity: false,
            enable_n_body_gravity: false,
            enable_collision: true,
            enable_fragmentation: true,
            enable_volatiles: false,
            enable_heating: false,
            enable_deformation: false,
            fragmentation_flags: FragmentationFlags::default(),
            enable_gas_expansion: false,
            enable_black_hole_evaporation: false,
            adaptive: true,
            min_substeps: 1,
            max_substeps: 500,
            target_min_fps: 30.0,
            unbudgeted_substepping: false,
            tidal_locking_multiplier: 1.0,
            performance: TimeStepPerformance::new(33.0),
            gravity_enabled: true,
        }
    }
}

/// `StepContext` (`DOTS/StepContext.cs`, arch §3.3), shared by every substep job.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepContext {
    pub timestep: f64,
    pub advanced_time: f64,
    pub simulation_time: f64,
    pub remaining_time: f64,
    pub requested_time: f64,
    pub step_index: i32,
    pub max_steps: i32,
    pub remaining_steps: i32,
    pub steps_scheduled: i32,
    pub scheduler_finished: bool,
    pub adaptive: bool,
    pub enhanced_orbit_stability: bool,
    pub orbital_safe_timestep_mode: OrbitalSafeTimestepMode,
}

impl StepContext {
    /// arch §3.3 `Initialize`.
    pub fn initialize(&mut self, ts: f64, requested: f64, sim_time: f64, max_steps: i32, adaptive: bool) {
        self.timestep = ts;
        self.advanced_time = 0.0;
        self.simulation_time = sim_time;
        self.remaining_time = requested;
        self.requested_time = requested;
        self.step_index = 0;
        self.max_steps = max_steps;
        self.remaining_steps = max_steps;
        self.scheduler_finished = false;
        self.adaptive = adaptive;
        self.steps_scheduled = 0;
    }

    /// arch §3.3 `Advance`.
    pub fn advance(&mut self, ts: f64) {
        self.timestep = ts;
        self.advanced_time += ts;
        self.simulation_time += ts;
        self.remaining_time -= ts;
        self.step_index += 1;
        self.remaining_steps = self.max_steps - self.step_index;
    }
}

/// `SimulationState` (arch §3.3). `Default` is `Reset()`'s state after a load.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SimulationState {
    pub step_count: i32,
    pub elapsed_step_count: i64,
    pub elapsed_time: f64,
    pub advance_time: f64,
    pub lowest_safe_timestep: f64,
    pub slowest_entity: Option<BodyId>,
    pub step_context: StepContext,
}

/// `HermiteIntegration` (arch §3.3; grav §3.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HermiteIntegration {
    /// Overwritten every frame with `max(1, Settings.MaxCorrectionIterations)`.
    pub iterations: i32,
    pub tolerance: f64,
}

impl Default for HermiteIntegration {
    fn default() -> Self {
        HermiteIntegration { iterations: 3, tolerance: 1E-14 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_min_fps_and_frame_len() {
        // arch §3.4: TargetMinFPS = (float)(1/0.0333) = 30.030029296875f; frameLen = 1f/it = 0.0333000011742115.
        let fps = Settings::default().substep_budget_fps_threshold() as f32;
        assert_eq!(fps, 30.030029296875f32);
        assert_eq!((1f32 / fps) as f64, 0.0333000011742115);
    }

    #[test]
    fn cap_value() {
        // arch §5.4: Time.maximumDeltaTime widened.
        assert_eq!(MAXIMUM_DELTA_TIME as f64, 0.10000000149011612);
    }

    #[test]
    fn cs_int_cast() {
        assert_eq!(cs_double_to_int(39.9), 39);
        assert_eq!(cs_double_to_int(-1.5), -1);
        assert_eq!(cs_double_to_int(f64::INFINITY), i32::MIN);
        assert_eq!(cs_double_to_int(f64::NAN), i32::MIN);
    }

    #[test]
    fn gravity_sources() {
        let mut s = Settings::default();
        assert_eq!(s.gravity(), G_LITERAL);
        s.saved_gravity = 2.0 * G_LITERAL;
        assert_eq!(s.gravity(), G_LITERAL, "a scenario's G reaches physics only with N-body gravity off");
        s.saved_n_body_gravity = false;
        assert_eq!(s.gravity(), 2.0 * G_LITERAL);
        s.enable_sim_gravity = false;
        assert_eq!(s.gravity(), 0.0);
    }
}
