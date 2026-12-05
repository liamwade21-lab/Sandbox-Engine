//! Rebuilding a recorded scene from its frame 0 and replaying it frame by frame (golden-traces §2, §3).
//!
//! The rules, each found by an earlier task's review: start from `frames.csv` frame 0, not from the preset; build each
//! starting body with `create::from_known_composition` from its recorded buckets (`comp`), then set what frame 0
//! records (mass, radius, the stale `Density`, place, velocity, spin, core and surface temperature); keep the
//! composition's tuning-factor signal except where the recording shows the body relaxing (R3a's Ceres); prime the
//! Hermite intermediates as US's are after its own frame 0 (unprimed, a new body moves by millimetres); step each frame
//! with the recording's frame time, speed and frame rate, unbudgeted, and check its advance and step count.

use std::collections::HashMap;

use glam::DVec3;

use super::trace::{FragmentStats, SummaryRow, Trace, FRAGMENT_STATS_EVERY};
use crate::usim::body::{Body, BodyKind, Tags};
use crate::usim::config::{OrbitalSafeTimestepMode, Settings, G_LITERAL};
use crate::usim::create::from_known_composition;
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::gravity;
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::quirks::Quirks;
use crate::usim::report::{ParticleDeath, ReportEvent};
use crate::usim::world::UsWorld;

/// Starting bodies loaded out of equilibrium, which US gave no tuning-factor signal: their radius relaxes to the
/// model's before contact (golden-traces §2; R3a's Ceres grows from 392,629 m at frame 0 to 393,921 m at frame 59).
const NO_SIGNAL: [(&str, &str); 1] = [("R3a", "Ceres")];

/// A starting body's state at the end of a frame.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Snapshot {
    pub mass: f64,
    pub radius: f64,
    pub density: f64,
    pub p: DVec3,
    pub v: DVec3,
    pub w: DVec3,
    pub tcore: f32,
    pub tsurf: f32,
}

impl Snapshot {
    fn of(b: &Body) -> Snapshot {
        let t = b.temperature.unwrap_or_default();
        Snapshot {
            mass: b.mass.value,
            radius: b.radius.value,
            density: b.density.value,
            p: b.position.value,
            v: b.velocity.value,
            w: b.angular_velocity.value,
            tcore: t.core,
            tsurf: t.surface,
        }
    }
}

/// The other bodies' removals in one frame, by cause.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Deaths {
    /// Merged back into a starting body or another fragment (`KillReason::Collision`).
    pub merged: usize,
    /// Ended by `ParticleLifetimeSystem` (`KillReason::Timeout`), split by `ParticleDeath` below.
    pub timeout: usize,
    pub decayed: usize,
    pub no_material: usize,
    pub no_mass: usize,
    /// Any other reason.
    pub other: usize,
    /// Of all those, the gas bodies (`Density.IsGas` at their last frame).
    pub gas: usize,
}

impl Deaths {
    pub(super) fn total(&self) -> usize {
        self.merged + self.timeout + self.other
    }
}

/// What the port did in one frame.
#[derive(Clone, Debug)]
pub(super) struct FrameResult {
    pub frame: i64,
    pub advance: f64,
    pub step_count: i32,
    /// The starting bodies, in the trace's order; `None` once gone.
    pub bodies: Vec<Option<Snapshot>>,
    pub births: usize,
    /// Of those, the gas bodies (`Density.IsGas`).
    pub gas_births: usize,
    pub deaths: Deaths,
    /// Every `FRAGMENT_STATS_EVERY`th frame.
    pub fragments: Option<FragmentStats>,
}

/// A recorded scene rebuilt in a `UsWorld`.
pub(super) struct Replay<'t> {
    pub trace: &'t Trace,
    pub w: UsWorld,
    /// The starting bodies, in the trace's order.
    pub ids: Vec<BodyId>,
    fps: f32,
    /// A diagnostic stand-in for P5's surface grid: before each frame, the starting bodies take the recording's surface
    /// temperature of the frame before (US computes it on the GPU grid; the port's single-point path heats a 70 m slab).
    pub feed_surface_temperature: bool,
    /// The other bodies' densities at the end of the last frame (a removed body's is gone with it).
    densities: HashMap<BodyId, f64>,
    /// Index = frame; `results[0]` is the rebuilt frame 0.
    pub results: Vec<FrameResult>,
}

/// The port's `Settings` from the recorded ones (`scene.csv`), checking that the switches the port has no setting for
/// are as the port always runs.
fn settings(t: &Trace) -> Settings {
    for (key, value) in [
        ("SimulationConfig.G", G_LITERAL),
        ("SimulationConfig.TimestepTolerance", 1.0),
        ("SimulationConfig.MaxSubsteps", 500.0),
        ("SimulationConfig.MinSubsteps", 1.0),
        ("HermiteIntegration.iterations", 3.0),
        ("HermiteIntegration.tolerance", 1E-14),
    ] {
        assert_eq!(t.value_f64(key), value, "{}: {key}", t.scene);
    }
    for key in ["settings.EnablePhases", "SimulationConfig.UnbudgetedSubstepping", "DOTS.ConfigurationSystem.ForceUnbudgetedSubstepping"] {
        assert!(t.value_bool(key), "{}: {key} is off, which the port does not model", t.scene);
    }
    assert_eq!(t.value("settings.OrbitalSafeTimestepMode"), "FourthOrder", "{}", t.scene);
    let b = |key: &str| t.value_bool(&format!("settings.{key}"));
    let f = |key: &str| t.value_f64(&format!("settings.{key}"));
    Settings {
        adaptive_integration: t.value_bool("simulation.AdaptiveIntegration"),
        tolerance: t.value_f64("simulation.Tolerance"),
        saved_gravity: t.value_f64("simulation.savedGravity"),
        gravitational_constant: t.value_f64("NBodyGlobalOptions.gravitationalConstant"),
        enable_gravity: b("EnableGravity"),
        enable_sim_gravity: b("EnableSimGravity"),
        saved_n_body_gravity: b("SavedNBodyGravity"),
        enable_collisions: b("EnableCollisions"),
        enable_fragments: b("EnableFragments"),
        enable_volatiles: b("EnableVolatiles"),
        enable_heating: b("EnableHeating"),
        enable_deformation: b("EnableDeformation"),
        enable_collision_fragments: b("EnableCollisionFragments"),
        enable_spin_fragmentation: b("EnableSpinFragmentation"),
        enable_roche_fragmentation: b("EnableRocheFragmentation"),
        enable_total_body_fragmentation: b("EnableTotalBodyFragmentation"),
        enable_surface_fragmentation: b("EnableSurfaceFragmentation"),
        particle_expansion_enabled: b("ParticleExpansionEnabled"),
        enable_black_hole_evaporation: b("EnableBlackHoleEvaporation"),
        tidal_locking_multiplier: f("TidalLockingMultiplier"),
        physics_breakout_time: f("PhysicsBreakoutTime"),
        enhanced_orbit_stability: b("EnhancedOrbitStability"),
        orbital_safe_timestep_mode: OrbitalSafeTimestepMode::FourthOrder,
        max_correction_iterations: f("MaxCorrectionIterations") as i32,
        enable_budget_reduction: t.value_bool("simulation.EnableBudgetReduction"),
        cooling_enabled: b("CoolingEnabled"),
        enable_surface_heating: b("EnableSurfaceHeating"),
        star_heating: b("StarHeating"),
        supernova_heating: b("SupernovaHeating"),
        fusion_heating: b("FusionHeating"),
        atmosphere_heating: b("AtmosphereHeating"),
        tidal_heating: b("TidalHeating"),
        gas_drag_heating: b("GasDragHeating"),
        ram_pressure_heating: b("RamPressureHeating"),
        cmb_heating: b("CMBHeating"),
        cmb_temperature: f("CMBTemperature"),
        // `Settings.Global` and `Preferences`: not in the dump; the player defaults, which the recorded budget
        // (`MaxNonAttracting` 2047.99988 = 2048 at the recorded frame rate) confirms.
        ..Settings::default()
    }
}

/// A starting body from its frame-0 row (golden-traces §2).
fn starting_body(t: &Trace, k: usize) -> Body {
    let row = t.starting()[k];
    let tsurf = row.tsurf.unwrap_or_else(|| panic!("{}: {} has no surface temperature", t.scene, row.name));
    let mut b = from_known_composition(row.mass, row.radius, &row.comp, None, Some(tsurf))
        .unwrap_or_else(|e| panic!("{}: {}: {e}", t.scene, row.name));
    b.mass.value = row.mass;
    b.radius.value = row.radius;
    // US's `Density` stays at its load value (golden-traces §4).
    b.density.value = row.density;
    b.position.value = row.p;
    b.velocity.value = row.v;
    b.angular_velocity.value = row.w;
    let temperature = b.temperature.as_mut().expect("a celestial has a temperature");
    temperature.core = row.tcore.unwrap_or_else(|| panic!("{}: {} has no core temperature", t.scene, row.name));
    if NO_SIGNAL.contains(&(t.scene.as_str(), row.name.as_str())) {
        b.tags.remove(Tags::DETERMINE_TUNING_FACTOR);
    }
    b
}

impl<'t> Replay<'t> {
    /// The scene at its recorded frame 0, primed.
    pub(super) fn new(trace: &'t Trace) -> Replay<'t> {
        Replay::with_ids_shifted(trace, 0)
    }

    /// The same, with every entity index moved: `shift` placeholder entities take the lowest indices while the starting
    /// bodies are added, then go, so the starting bodies' indices rise by `shift` and the first fragments take the
    /// freed ones. US seeds its random streams from entity ids, so this shows how much a result owes to the ids alone
    /// (golden-traces §4: "a port with its own IDs").
    pub(super) fn with_ids_shifted(trace: &'t Trace, shift: usize) -> Replay<'t> {
        let s0: &SummaryRow = &trace.summary[0];
        assert!(trace.summary.iter().all(|r| r.unbudgeted), "{}: a budgeted frame", trace.scene);
        let mut w = UsWorld::new(settings(trace), Quirks::universe_sandbox(), s0.target_speed);
        let placeholders: Vec<BodyId> = (0..shift)
            .map(|_| {
                let mut b = Body::new(BodyKind::Other);
                b.mass.value = 1.0;
                b.radius.value = 1.0;
                w.add_body(b).expect("a placeholder")
            })
            .collect();
        let ids: Vec<BodyId> = (0..trace.starting().len())
            .map(|k| w.add_body(starting_body(trace, k)).expect("a valid starting body"))
            .collect();
        for id in placeholders {
            w.remove_body(id, KillReason::Deletion).expect("still waiting to join: dropped at once");
        }
        // US's clock after frame 0: 3 substeps taken (two of 1E-05 s in the load frames, then frame 0's).
        w.state.step_count = s0.step_count;
        w.state.advance_time = s0.advance;
        w.state.elapsed_step_count = s0.step;
        w.state.elapsed_time = s0.simtime;
        w.state.step_context.simulation_time = s0.simtime;
        // The Hermite intermediates as US's final corrector leaves them after frame 0: the state's own a and j.
        w.try_init_bodies();
        gravity::gravity_validation(&mut w, true);
        for &id in &ids {
            let b = w.body_mut(id).expect("joined");
            b.acceleration.intermediate_value = b.acceleration.value;
            b.jerk.intermediate_value = b.jerk.value;
        }
        let fps: f32 = trace.value("FPSCounter.FPS").parse().expect("an f32 frame rate");
        let mut replay = Replay { trace, w, ids, fps, feed_surface_temperature: false, densities: HashMap::new(), results: Vec::new() };
        let first = replay.result(0, s0.advance, s0.step_count, Default::default(), (0, 0));
        replay.results.push(first);
        replay
    }

    fn result(&mut self, frame: i64, advance: f64, step_count: i32, deaths: Deaths, births: (usize, usize)) -> FrameResult {
        self.densities = self
            .w
            .bodies()
            .filter(|(id, b)| !b.is_pending() && !self.ids.contains(id))
            .map(|(id, b)| (id, b.density.value))
            .collect();
        let fragments = (frame % FRAGMENT_STATS_EVERY == 0).then(|| {
            let primary = self
                .ids
                .iter()
                .filter_map(|&id| self.w.body(id))
                .max_by(|a, b| a.mass.value.total_cmp(&b.mass.value))
                .map(|b| (b.position.value, b.velocity.value));
            let others = self
                .w
                .bodies()
                .filter(|(id, b)| !b.is_pending() && !self.ids.contains(id))
                .map(|(_, b)| (b.mass.value, b.density.value, b.position.value, b.velocity.value));
            FragmentStats::new(frame, others, primary)
        });
        FrameResult {
            frame,
            advance,
            step_count,
            bodies: self.ids.iter().map(|&id| self.w.body(id).map(Snapshot::of)).collect(),
            births: births.0,
            gas_births: births.1,
            deaths,
            fragments,
        }
    }

    /// Steps the recording's frames up to `last` (at most its last frame).
    pub(super) fn run_to(&mut self, last: i64) {
        let last = last.min(self.trace.last_frame());
        while (self.results.len() as i64) <= last {
            let frame = self.results.len() as i64;
            if self.feed_surface_temperature {
                for (k, &id) in self.ids.iter().enumerate() {
                    let tsurf = self.trace.row(k, frame - 1).and_then(|r| r.tsurf);
                    if let (Some(t), Some(b)) = (tsurf, self.w.body_mut(id)) {
                        b.temperature.as_mut().expect("a celestial has a temperature").surface = t;
                    }
                }
            }
            let rec = &self.trace.summary[frame as usize];
            let out = self.w.step_frame(FrameInput {
                delta_time: rec.unity_delta_time,
                smooth_delta_time: rec.unity_delta_time,
                speed: rec.target_speed,
                budget: SubstepBudget::Unbudgeted,
                fps: self.fps,
                tick_count: 0,
            });
            let (mut deaths, mut births, mut gas_births) = (Deaths::default(), 0, 0);
            for e in &self.w.report().events {
                match *e {
                    ReportEvent::BodyAdded { id } if !self.ids.contains(&id) => {
                        births += 1;
                        gas_births += self.w.body(id).is_some_and(|b| b.density.is_gas()) as usize;
                    }
                    ReportEvent::BodyRemoved { id, reason } if !self.ids.contains(&id) => {
                        match reason {
                            KillReason::Collision => deaths.merged += 1,
                            KillReason::Timeout => deaths.timeout += 1,
                            _ => deaths.other += 1,
                        }
                        // A body born and gone in the same frame has no density of the last frame: it counts as solid.
                        deaths.gas += self.densities.get(&id).is_some_and(|&d| d < 2000.0) as usize;
                    }
                    ReportEvent::ParticleDied { id, cause } if !self.ids.contains(&id) => match cause {
                        ParticleDeath::Decayed => deaths.decayed += 1,
                        ParticleDeath::NoMaterial => deaths.no_material += 1,
                        ParticleDeath::NoMass => deaths.no_mass += 1,
                    },
                    _ => {}
                }
            }
            let result = self.result(frame, out.advance_time, out.step_count, deaths, (births, gas_births));
            self.results.push(result);
        }
    }
}
