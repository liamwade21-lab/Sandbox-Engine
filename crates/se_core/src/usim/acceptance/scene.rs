//! Rebuilding a recorded scene from its frame 0 and replaying it frame by frame (golden-traces §2, §3).
//!
//! The rules, each found by an earlier task's review: start from `frames.csv` frame 0, not from the preset; build each
//! starting body with `create::from_known_composition` from its recorded buckets (`comp`), then set what frame 0
//! records (mass, radius, the stale `Density`, place, velocity, spin, core and surface temperature); give a body of
//! US's database what its catalog load gave it (`catalog`: its orientation, its spin-only steady shape and its
//! tuning-factor signal, none for a Solar System object); prime the
//! Hermite intermediates as US's are after its own frame 0 (unprimed, a new body moves by millimetres); step each frame
//! with the recording's frame time, speed and frame rate, unbudgeted, and check its advance and step count.

use std::collections::HashMap;

use glam::DVec3;

use super::trace::{FragmentKind, FragmentStats, SummaryRow, Trace, FRAGMENT_STATS_EVERY};
use crate::usim::body::{Body, BodyKind, Tags};
use crate::usim::config::{OrbitalSafeTimestepMode, Settings, G_LITERAL};
use crate::usim::body::BudgetContext;
use crate::usim::create::{database_to_black_hole, from_known_composition, from_mass_and_radius, known_body, CreationRandom};
use crate::usim::fragment::{fragment_body, instantiate_recorded, BodyOrigin, NewFragment};
use crate::usim::materials::{MaterialBucket, DEGENERATE_MATTER};
use crate::usim::frame::{FrameInput, FrameOutput, SubstepBudget};
use crate::usim::world::CommandBuffer;
use crate::usim::{frame, gravity, shedding, tides};
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::quirks::Quirks;
use crate::usim::report::{ParticleDeath, ReportEvent};
use crate::usim::world::UsWorld;

/// A body's `FragmentKind` by its `FragmentInfo.origin`: the port's later phases' fragments (none yet) are counted
/// apart, as the trimmed recordings count theirs.
fn kind(b: &Body) -> FragmentKind {
    match b.fragment_info.map(|f| f.origin) {
        Some(BodyOrigin::SurfaceFragmentation) => FragmentKind::Shed,
        Some(BodyOrigin::Volatilization) => FragmentKind::Volatile,
        _ => FragmentKind::Built,
    }
}

/// What a starting body of US's database took from its catalog load and a recording does not carry (every golden
/// scene's bodies come from the database, golden-traces §2, and none needed stabilising, `stabilization.csv`): its
/// orientation, its spin-only steady shape (from the catalog spin, before the scene set its own) and its tuning-factor
/// signal (`DatabaseToBody.cs`: a planet's and a moon's, never a Solar System object's, so R3a's Ceres relaxes to the
/// model's radius before contact, golden-traces §2: 392,629 m at frame 0, 393,921 m at frame 59). `create` makes the
/// catalog body as US does, from its row's own mass and radius (the recordings' are the composition's total and a Solar
/// System object's uncompressed radius, which the catalog path never saw); a name the database lacks is a made body,
/// which keeps `from_known_composition`'s (identity orientation, stabilised on its first frame, the signal).
fn catalog(row: &super::trace::BodyRow, b: &mut Body) {
    let Some(k) = known_body(&row.name) else { return };
    let tsurf = row.tsurf.expect("a surface temperature");
    let c = from_mass_and_radius(&row.name, k.mass, k.radius, None, Some(tsurf), &mut CreationRandom::new(12345))
        .unwrap_or_else(|e| panic!("{}: {e}", row.name));
    b.rotation = c.rotation;
    b.deformation_state = c.deformation_state.clone();
    // Its appearance's height maps (`AddBodyAppearance`: its row's `Texture3`), which its tile's `InitializeElevation`
    // reads; the session's random maps of a body without one are not in the recording (none of the golden scenes').
    b.height_maps = c.height_maps;
    for tag in [Tags::STABILIZE_DEFORMATION, Tags::DETERMINE_TUNING_FACTOR] {
        b.tags.set(tag, c.tags.contains(tag));
    }
    let buckets: f64 = row.comp.iter().map(|&(_, kg)| kg).sum();
    if c.tags.contains(Tags::DETERMINE_TUNING_FACTOR) && (buckets - row.mass).abs() > 1e-12 * row.mass {
        // A body caught by frame 0 in mid mass change (R4c's Moon: the ten fragments of frame 0 already took 1.08e22
        // kg from its buckets, its `Mass` follows in frame 1, mat §5.7) had its tuning factor long before, from its
        // catalog mass and radius at its load (mat §5.4). Rebuilt with the signal it would take the factor in frame 1
        // from the lighter body and keep its radius, easing a frame after US's (the recording moves by 8.4 km in
        // frame 2): it gets the catalog load's factor instead.
        let mut c = c;
        let density = crate::usim::world::utilities_density(k.mass, k.radius);
        if let Some(t) = c.temperature.as_mut() {
            // `HeatCapacityJob`'s core temperature of the catalog body (therm §5.3), before `CompositionSystem`.
            t.core = crate::usim::materials::core_temperature(k.radius, density) as f32;
        }
        crate::usim::materials::radius_from_composition(&mut c, G_LITERAL);
        b.composition.tuning_factor = c.composition.tuning_factor;
        b.tags.remove(Tags::DETERMINE_TUNING_FACTOR);
    }
}

/// How many `DeformationSystem` frames a starting body had run by the recorded frame 0. A collision scene's bodies ran
/// three: the two load frames (each with the frame's whole `DesiredDelta`, though they advance 1e-5 s) and frame 0;
/// after two, R3c's Earth's eigenvalues are the `scene.json` dump's (`0.99884665, 1.000571, 1.0005825` against
/// `0.99884665, 1.00057101, 1.00058234`), after one they are not. R4a's and R4b's frame 0 is the Moon's first frame
/// (the Earth was alone before, so its shape kept the catalog's), and R4c starts in mid-run: one.
fn primed_deformation_frames(t: &Trace) -> usize {
    if t.scene.starts_with("R4") { 1 } else { 3 }
}

/// Where a replay's starting bodies take their surface temperature from (golden-traces §4: US's real planets read
/// theirs from P5's GPU surface grid, therm §5.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SurfaceSource {
    /// The port's own single-point step (therm §5.6), as the game runs with the surface grid off.
    Port,
    /// The recording's: each frame, each starting body's `surface_readback` is its recorded `tsurf` of that frame, as
    /// P5's readback will supply it (US records the value `TemperatureFromSurface` set during the frame, which the
    /// frame's fragments are born with: R3d's Earth's fragments of frame 155 carry its 739,761.875 K of frame 155).
    Recorded,
    /// `Recorded`, and on a frame where a starting body is not recorded (R4a's and R4b's Moon: every 10th frame) its
    /// last recorded `tsurf` (US's grid moves it by hundredths of a kelvin a frame there), not the port's single point.
    RecordedHeld,
}

/// An entity-id set for a replay: `shift` placeholder entities take the lowest indices while the starting bodies are
/// added, then go (the starting bodies' indices rise by `shift`); then `cycles` more placeholders are made and dropped
/// one by one, each bumping the version of the lowest free index. The first collision pair takes that index, so every
/// set gives the pair (whose id seeds the impact fragments, frag §5.0) and the fragments other ids. With `recorded`
/// the starting bodies take their recorded (index, version) instead (`shift` is unused), so every stream seeded from a
/// starting body's id (surface shedding's, frag §5.4) is the recording's; only the pair's and the fragments' ids
/// are the port's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct IdSet {
    pub shift: usize,
    pub cycles: usize,
    pub recorded: bool,
}

/// The id sets the "own IDs" spread is measured over; the first is the port's own (no placeholder). Their first pairs:
/// (2, 1), (0, 2), (2, 2), (0, 4), (0, 3), (0, 6), (0, 5), (0, 7), (0, 8) (index, version) in a two-body scene.
pub(super) const ID_SETS: [IdSet; 9] = [
    IdSet { shift: 0, cycles: 0, recorded: false },
    IdSet { shift: 1, cycles: 0, recorded: false },
    IdSet { shift: 0, cycles: 1, recorded: false },
    IdSet { shift: 2, cycles: 2, recorded: false },
    IdSet { shift: 3, cycles: 1, recorded: false },
    IdSet { shift: 1, cycles: 4, recorded: false },
    IdSet { shift: 5, cycles: 3, recorded: false },
    IdSet { shift: 7, cycles: 5, recorded: false },
    IdSet { shift: 10, cycles: 6, recorded: false },
];

/// The starting bodies at their recorded ids, the pair's id varied as `ID_SETS` vary it (`cycles`): the spread that is
/// left comes from the impact fragments' streams alone.
pub(super) const RECORDED_ID_SETS: [IdSet; 9] = {
    let mut sets = ID_SETS;
    let mut k = 0;
    while k < sets.len() {
        sets[k] = IdSet { shift: 0, cycles: k, recorded: true };
        k += 1;
    }
    sets
};

/// Adds `bodies` at their recorded (index, version), in rising index order, as Unity's allocator would have handed
/// them out (`BodyId`: the lowest free index, its version bumped on reuse): placeholders hold every lower index, and
/// the index is taken and given back until its next version is the recorded one. The placeholders go once all are in
/// (still waiting to join: dropped at once). Indices `0..n` are in use after each body, so the next free one is `n`.
fn add_at_recorded_ids(w: &mut UsWorld, bodies: Vec<(BodyId, Body)>) -> Vec<BodyId> {
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by_key(|&k| bodies[k].0.index);
    let mut held = Vec::new();
    let mut in_use = 0;
    let mut ids = vec![BodyId { index: -1, version: 0 }; bodies.len()];
    let mut bodies: Vec<Option<(BodyId, Body)>> = bodies.into_iter().map(Some).collect();
    for k in order {
        let (want, body) = bodies[k].take().expect("each body once");
        assert!(want.index >= in_use, "{want:?}: two bodies at one index");
        while in_use < want.index {
            held.push(placeholder(w));
            in_use += 1;
        }
        for _ in 1..want.version {
            let p = placeholder(w);
            drop_placeholder(w, p);
        }
        ids[k] = w.add_body(body).expect("a valid starting body");
        assert_eq!(ids[k], want, "the recorded id");
        in_use += 1;
    }
    for p in held {
        drop_placeholder(w, p);
    }
    ids
}

fn placeholder(w: &mut UsWorld) -> BodyId {
    let mut b = Body::new(BodyKind::Other);
    b.mass.value = 1.0;
    b.radius.value = 1.0;
    w.add_body(b).expect("a placeholder")
}

fn drop_placeholder(w: &mut UsWorld, id: BodyId) {
    w.remove_body(id, KillReason::Deletion).expect("still waiting to join: dropped at once");
}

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
    /// The removals of later phases' fragments (`FragmentKind`), in none of the above.
    pub shed: usize,
    pub volatile: usize,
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
    /// Births of `FragmentKind::Built` bodies.
    pub births: usize,
    /// Of those, the gas bodies (`Density.IsGas`).
    pub gas_births: usize,
    /// Births of later phases' fragments (`FragmentKind`).
    pub shed_births: usize,
    pub volatile_births: usize,
    pub deaths: Deaths,
    /// Every `FRAGMENT_STATS_EVERY`th frame.
    pub fragments: Option<FragmentStats>,
    /// Σ m v over every body in the world (`summary.csv`'s `momX`-`momZ`), kg m/s.
    pub momentum: DVec3,
    /// Σ m over every body in the world (`summary.csv`'s `totalMass`), kg.
    pub total_mass: f64,
}

/// A recorded scene rebuilt in a `UsWorld`.
pub(super) struct Replay<'t> {
    pub trace: &'t Trace,
    pub w: UsWorld,
    /// The starting bodies, in the trace's order.
    pub ids: Vec<BodyId>,
    fps: f32,
    /// Where the starting bodies' surface temperature comes from.
    pub surface: SurfaceSource,
    /// The other bodies' densities and kinds at the end of the last frame (a removed body's are gone with it).
    densities: HashMap<BodyId, (f64, FragmentKind)>,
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

/// A starting body from its frame-0 row (golden-traces §2). R8's black hole (all its buckets `Degenerate Matter`) is
/// made by `DatabaseToBlackHole` (BC §5.7) with its recorded buckets (its `Mass` is 1.5e21 kg above their sum on frames
/// 0-2, golden-traces §2) and temperatures.
fn starting_body(t: &Trace, k: usize) -> Body {
    let row = t.starting()[k];
    let tsurf = row.tsurf.unwrap_or_else(|| panic!("{}: {} has no surface temperature", t.scene, row.name));
    let black_hole = !row.comp.is_empty() && row.comp.iter().all(|&(id, _)| id == DEGENERATE_MATTER);
    let mut b = if black_hole {
        let mut b = database_to_black_hole(row.mass).unwrap_or_else(|e| panic!("{}: {}: {e}", t.scene, row.name));
        b.material_buckets = row.comp.iter().map(|&(material_id, mass)| MaterialBucket { material_id, mass, ..Default::default() }).collect();
        let temperature = b.temperature.as_mut().expect("a black hole has a temperature");
        temperature.surface = tsurf;
        temperature.needs_initialization = false;
        b
    } else {
        from_known_composition(row.mass, row.radius, &row.comp, None, Some(tsurf))
            .unwrap_or_else(|e| panic!("{}: {}: {e}", t.scene, row.name))
    };
    b.mass.value = row.mass;
    b.radius.value = row.radius;
    // US's `Density` stays at its load value (golden-traces §4).
    b.density.value = row.density;
    b.position.value = row.p;
    b.velocity.value = row.v;
    b.angular_velocity.value = row.w;
    let temperature = b.temperature.as_mut().expect("a celestial has a temperature");
    temperature.core = row.tcore.unwrap_or_else(|| panic!("{}: {} has no core temperature", t.scene, row.name));
    catalog(row, &mut b);
    b
}

/// R8's pieces of frame 0 (`Trace::initial`): the 1,429 pieces of the Earth's total break-up during loading (frag
/// §5.5: `SelfFragmentation`, budget `ExplosionFragmentation`), each rebuilt as `TotalFragmentationJob` and
/// `InstantiateFragmentSystem` made it, with its recorded mass, radius, density, place, velocity, spin, temperatures
/// and buckets. Not recorded, so the port's: the turn (identity), the source (gone: no id, so no collision mask) and
/// `MaxSpeed` (the speed from the pieces' barycentre, standing in for the Earth's velocity).
fn initial_fragments(w: &mut UsWorld, t: &Trace) -> Vec<(BodyId, Body)> {
    let rows = &t.initial;
    let total: f64 = rows.iter().map(|r| r.mass).sum();
    let barycentre = rows.iter().map(|r| r.v * r.mass).sum::<DVec3>() / total;
    let gone = BodyId { index: -1, version: 0 };
    let quirks = w.quirks;
    rows.iter()
        .map(|row| {
            let new = NewFragment {
                position: row.p,
                velocity: row.v,
                rotation: glam::Quat::IDENTITY,
                angular_velocity: row.w,
                mass: row.mass,
                radius: row.radius,
                density: row.density,
                origin: gone,
                origin_kind: BodyOrigin::SelfFragmentation,
                softness: 0.0,
                temperature: row.tsurf.map_or(f64::NAN, f64::from),
                max_speed: (row.v - barycentre).length() as f32,
                budget: BudgetContext::ExplosionFragmentation,
                mask: [None, None],
            };
            let mut b = fragment_body(&new, &quirks);
            b.instantiate_fragment = None;
            b.material_buckets = row.comp.iter().map(|&(material_id, mass)| MaterialBucket { material_id, mass, ..Default::default() }).collect();
            if let (Some(t), Some(core)) = (b.temperature.as_mut(), row.tcore) {
                t.core = core;
            }
            instantiate_recorded(w, &mut b, BudgetContext::ExplosionFragmentation);
            (BodyId { index: row.index, version: row.version }, b)
        })
        .collect()
}

impl<'t> Replay<'t> {
    /// The scene at its recorded frame 0, primed, with the port's surface temperature and the entity-id set `ids`
    /// (`ID_SETS[0]` is the port's own). US seeds its random streams from entity ids (the impact
    /// fragments' from the collision pair's, frag §5.0), so the id sets show how much a result owes to the ids alone
    /// (golden-traces §4: "a port with its own IDs").
    pub(super) fn with_ids(trace: &'t Trace, ids: IdSet) -> Replay<'t> {
        Replay::with_quirks(trace, ids, Quirks::universe_sandbox())
    }

    /// `with_ids` under `quirks`.
    pub(super) fn with_quirks(trace: &'t Trace, ids: IdSet, quirks: Quirks) -> Replay<'t> {
        Replay::at_speed(trace, ids, quirks, trace.summary[0].target_speed)
    }

    /// `with_quirks`, the scene set running at `speed` (sim s per real s) from its frame 0: frame 0's advance and the
    /// shape's priming steps are `speed` times frame 0's frame time (the recorded ones at the recorded speed).
    pub(super) fn at_speed(trace: &'t Trace, ids: IdSet, quirks: Quirks, speed: f64) -> Replay<'t> {
        let s0: &SummaryRow = &trace.summary[0];
        assert!(trace.summary.iter().all(|r| r.unbudgeted), "{}: a budgeted frame", trace.scene);
        let advance = if speed == s0.target_speed { s0.advance } else { speed * s0.unity_delta_time as f64 };
        let mut w = UsWorld::new(settings(trace), quirks, speed);
        let n = trace.starting().len();
        let fragments = initial_fragments(&mut w, trace);
        let starting: Vec<BodyId> = if ids.recorded {
            let rows = trace.starting();
            let mut bodies: Vec<(BodyId, Body)> = (0..rows.len())
                .map(|k| (BodyId { index: rows[k].index, version: rows[k].version }, starting_body(trace, k)))
                .collect();
            bodies.extend(fragments);
            add_at_recorded_ids(&mut w, bodies)[..n].to_vec()
        } else {
            let placeholders: Vec<BodyId> = (0..ids.shift).map(|_| placeholder(&mut w)).collect();
            let starting = (0..n).map(|k| w.add_body(starting_body(trace, k)).expect("a valid starting body")).collect();
            for (_, b) in fragments {
                w.add_body(b).expect("a valid piece");
            }
            for id in placeholders {
                drop_placeholder(&mut w, id);
            }
            starting
        };
        for _ in 0..ids.cycles {
            let id = placeholder(&mut w);
            drop_placeholder(&mut w, id);
        }
        let ids = starting;
        // US's clock after frame 0: 3 substeps taken (two of 1E-05 s in the load frames, then frame 0's).
        w.state.step_count = s0.step_count;
        w.state.advance_time = advance;
        w.state.elapsed_step_count = s0.step;
        w.state.elapsed_time = s0.simtime;
        w.state.step_context.simulation_time = s0.simtime;
        // The Hermite intermediates as US's final corrector leaves them after frame 0: the state's own a and j.
        w.try_init_bodies();
        gravity::gravity_validation(&mut w, true);
        for id in w.live_ids() {
            let b = w.body_mut(id).expect("joined");
            b.acceleration.intermediate_value = b.acceleration.value;
            b.jerk.intermediate_value = b.jerk.value;
        }
        // The shape's steps before the recorded frame 0 (`primed_deformation_frames`), each a `TidalEffectSystem` and
        // a `DeformationSystem` with `DesiredDelta` = frame 0's advance: the last one's torque is what the first
        // substep of frame 1 adds (tidal §4). Unprimed, every starting body's tidal spin-up lags the recording's by a
        // frame (half of it at frame 1).
        w.frame.delta_time = s0.unity_delta_time;
        frame::configuration_system(&mut w);
        w.config.desired_delta = advance;
        for _ in 0..primed_deformation_frames(trace) {
            tides::tidal_effect_system(&mut w);
            tides::deformation_system(&mut w);
        }
        // Frame 0's `ObserveDeformation` (frag §5.4): a starting body whose surface already gives way has
        // `SurfaceFragmentation` and sheds from frame 1, as R4c's Moon does (ten shed births at frame 1).
        shedding::surface_fragmentation_system(&mut w);
        w.play_command_buffer(CommandBuffer::Fragmentation);
        let fps: f32 = trace.value("FPSCounter.FPS").parse().expect("an f32 frame rate");
        let mut replay = Replay { trace, w, ids, fps, surface: SurfaceSource::Port, densities: HashMap::new(), results: Vec::new() };
        let first = replay.result(0, advance, s0.step_count, Default::default(), [0; 4]);
        replay.results.push(first);
        replay
    }

    fn result(&mut self, frame: i64, advance: f64, step_count: i32, deaths: Deaths, births: [usize; 4]) -> FrameResult {
        self.densities = self
            .w
            .bodies()
            .filter(|(id, b)| !b.is_pending() && !self.ids.contains(id))
            .map(|(id, b)| (id, (b.density.value, kind(b))))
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
                .map(|(_, b)| (b.mass.value, b.density.value, b.position.value, b.velocity.value, kind(b)));
            FragmentStats::new(frame, others, primary)
        });
        FrameResult {
            frame,
            advance,
            step_count,
            bodies: self.ids.iter().map(|&id| self.w.body(id).map(Snapshot::of)).collect(),
            births: births[0],
            gas_births: births[1],
            shed_births: births[2],
            volatile_births: births[3],
            deaths,
            fragments,
            momentum: self.w.bodies().filter(|(_, b)| !b.is_pending()).map(|(_, b)| b.velocity.value * b.mass.value).sum(),
            total_mass: self.w.bodies().filter(|(_, b)| !b.is_pending()).map(|(_, b)| b.mass.value).sum(),
        }
    }

    /// The world's step of the recording's `frame` (its frame time, speed and frame rate) with `budget`, the starting
    /// bodies fed their recorded surface temperature first with `SurfaceSource::Recorded` or `RecordedHeld`; no result
    /// is kept (`run_to` keeps them).
    pub(super) fn step(&mut self, frame: i64, budget: SubstepBudget<'_>) -> FrameOutput {
        if self.surface != SurfaceSource::Port {
            let held = self.surface == SurfaceSource::RecordedHeld;
            for (k, &id) in self.ids.iter().enumerate() {
                let row = if held { (0..=frame).rev().find_map(|f| self.trace.row(k, f)) } else { self.trace.row(k, frame) };
                let tsurf = row.filter(|r| r.alive).and_then(|r| r.tsurf);
                if let Some(b) = self.w.body_mut(id) {
                    b.surface_readback = tsurf;
                }
            }
        }
        let rec = &self.trace.summary[frame as usize];
        self.w.step_frame(FrameInput {
            delta_time: rec.unity_delta_time,
            smooth_delta_time: rec.unity_delta_time,
            speed: rec.target_speed,
            budget,
            fps: self.fps,
            tick_count: 0,
        })
    }

    /// Steps the recording's frames up to `last` (at most its last frame).
    pub(super) fn run_to(&mut self, last: i64) {
        let last = last.min(self.trace.last_frame());
        // The fed replay's starting bodies have no tile but their recorded surface temperature (a grid's), which is
        // trustworthy; the port-surface replay's single-point temperature is not (`trust_untiled_surface_temperature`).
        self.w.settings_mut().trust_untiled_surface_temperature = self.surface != SurfaceSource::Port;
        while (self.results.len() as i64) <= last {
            let frame = self.results.len() as i64;
            let out = self.step(frame, SubstepBudget::Unbudgeted);
            let (mut deaths, mut births) = (Deaths::default(), [0; 4]);
            for e in &self.w.report().events {
                match *e {
                    ReportEvent::BodyAdded { id } if !self.ids.contains(&id) => match self.w.body(id).map(|b| (kind(b), b)) {
                        Some((FragmentKind::Shed, _)) => births[2] += 1,
                        Some((FragmentKind::Volatile, _)) => births[3] += 1,
                        b => {
                            births[0] += 1;
                            births[1] += b.is_some_and(|(_, b)| b.density.is_gas()) as usize;
                        }
                    },
                    ReportEvent::BodyRemoved { id, .. } if self.densities.get(&id).is_some_and(|d| d.1 == FragmentKind::Shed) => {
                        deaths.shed += 1
                    }
                    ReportEvent::BodyRemoved { id, .. } if self.densities.get(&id).is_some_and(|d| d.1 == FragmentKind::Volatile) => {
                        deaths.volatile += 1
                    }
                    ReportEvent::BodyRemoved { id, reason } if !self.ids.contains(&id) => {
                        match reason {
                            KillReason::Collision => deaths.merged += 1,
                            KillReason::Timeout => deaths.timeout += 1,
                            _ => deaths.other += 1,
                        }
                        // A body born and gone in the same frame has no density of the last frame: it counts as solid.
                        deaths.gas += self.densities.get(&id).is_some_and(|d| d.0 < 2000.0) as usize;
                    }
                    ReportEvent::ParticleDied { id, cause } if !self.ids.contains(&id) => match cause {
                        ParticleDeath::Decayed => deaths.decayed += 1,
                        ParticleDeath::NoMaterial => deaths.no_material += 1,
                        ParticleDeath::NoMass => deaths.no_mass += 1,
                    },
                    _ => {}
                }
            }
            let result = self.result(frame, out.advance_time, out.step_count, deaths, births);
            self.results.push(result);
        }
    }
}
