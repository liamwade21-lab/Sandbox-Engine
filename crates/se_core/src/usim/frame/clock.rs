//! The clock systems of one frame (arch §3.3, §5.1-§5.6): configuration, the timers, the speed bookkeeping,
//! the frame start of integration, the substep `dt` with the orbit-tree sync, the frame-end state and age.

use crate::usim::config::{cs_double_to_int, math_max, math_min, math_round, FIRST_FRAMES_ADVANCE};
use crate::usim::ids::BodyId;
use crate::usim::world::UsWorld;
use crate::usim::{gravity, hermite, orbit};

// ---- Initialization ----------------------------------------------------------------------------------------------

/// arch §3.3, §5.1: `ConfigurationSystem.OnUpdate`. `DesiredDelta = TargetTimeStepPerRealSec × (double)deltaTime`
/// with last frame's speed. (`Sandbox.Paused` gives 0 in US; the port pauses with speed 0, which gives 0 too.)
pub(crate) fn configuration_system(w: &mut UsWorld) {
    let s = &w.settings;
    let c = &mut w.config;
    c.desired_delta = w.simulation.target_time_step_per_real_sec * w.frame.delta_time as f64;
    c.target_min_fps = s.substep_budget_fps_threshold() as f32;
    c.adaptive = s.adaptive_integration;
    c.timestep_tolerance = s.tolerance;
    c.g = s.gravity();
    c.enable_sim_gravity = s.enable_sim_gravity;
    c.enable_n_body_gravity = s.enable_n_body_gravity();
    c.enable_heating = s.enable_heating;
    c.enable_collision = s.enable_collisions;
    c.enable_volatiles = s.enable_fragments && s.enable_volatiles;
    c.enable_deformation = s.enable_deformation;
    c.enable_fragmentation = s.enable_fragments;
    c.fragmentation_flags = s.fragmentation_flags();
    c.enable_gas_expansion = s.particle_expansion_enabled;
    c.enable_black_hole_evaporation = s.enable_black_hole_evaporation;
    c.tidal_locking_multiplier = s.tidal_locking_multiplier as f32;
    c.unbudgeted_substepping = w.frame.unbudgeted;
    // The `GravityEnabled` tag follows `EnableNBodyGravity`.
    c.gravity_enabled = s.enable_n_body_gravity();
}

/// arch §5.5: `FrameStartSystemTimer`. (US skips the timers while `Sandbox.Paused`; the port never sets it.)
pub(crate) fn frame_start_system_timer(w: &mut UsWorld, now: Option<f64>) {
    if let Some(now) = now {
        w.config.performance.frame_start_time = now;
    }
}

// ---- Game ECS ----------------------------------------------------------------------------------------------------

/// arch §5.1: `ReadNBodySystem` → `Simulation.Update`: `TryInitBodies` (arch §5.8), then `AdvanceEnd` takes last
/// frame's `AdvanceTime` and `AdjustTimeStep` advances the calendar by it. (The paused and `TimeDelta`-setter branches
/// of `AdvanceEnd` never apply: the port pauses with speed 0 and has no `TimeDelta` setter.)
pub(crate) fn read_n_body_system(w: &mut UsWorld) {
    w.try_init_bodies();
    let st = w.state;
    let sim = &mut w.simulation;
    sim.time_delta = 0.0;
    let mut result = false;
    if st.step_count > 0 || st.advance_time == 0.0 {
        result = true;
        sim.time_delta = st.advance_time;
    }
    sim.synced = result;
    if sim.time_delta > 0.0 && sim.time_delta.is_finite() {
        sim.time_passed += sim.time_delta;
    }
}

/// arch §5.9: `AutoSpeedSystem`. Stub: the game sets the speed itself (`FrameInput::speed`).
pub(crate) fn auto_speed_system(_w: &mut UsWorld) {}

// ---- PreIntegratorGroup ------------------------------------------------------------------------------------------

/// arch §5.6: `GravityRadiusSwapJob`: `Radius.value` and `GravityRadius.value` trade places on bodies that have both.
/// US's swap-back job can race with later readers (arch §5.6 caveat); the port swaps synchronously.
fn swap_gravity_radius(w: &mut UsWorld) {
    for id in w.live_ids() {
        if let Some(b) = w.body_mut(id)
            && let Some(g) = b.gravity_radius.as_mut()
        {
            std::mem::swap(&mut b.radius.value, &mut g.value);
        }
    }
}

/// arch §5.3: `IntegratorBaseSystem.OnUpdate` (frame start of integration).
pub(crate) fn integrator_base_system(w: &mut UsWorld) {
    let adaptive = w.settings.adaptive_integration;
    w.state.step_context.enhanced_orbit_stability = w.settings.enhanced_orbit_stability;
    w.state.step_context.orbital_safe_timestep_mode = w.settings.orbital_safe_timestep_mode;
    w.hermite.iterations = w.settings.max_correction_iterations.max(1);
    // `|| Sandbox.Paused || Sandbox.SystemPause`: the port pauses with speed 0, i.e. `DesiredDelta == 0`.
    let paused = w.config.desired_delta == 0.0;
    let sim_time = w.state.step_context.simulation_time;
    if w.state.step_count == 0 && paused {
        // Last frame advanced nothing: new bodies still get accelerations and orbit parents while paused (arch §7).
        w.state.step_context.timestep = -1.0;
        gravity::gravity_validation(w, true);
        w.state.step_context.initialize(0.0, 0.0, sim_time, 0, adaptive);
        hermite::initialize_bodies(w);
    } else if paused {
        w.state.step_context.initialize(0.0, 0.0, sim_time, 0, adaptive);
        orbit::initialize_mathematical_points(w);
    } else {
        w.state.step_context.timestep = -1.0;
        swap_gravity_radius(w);
        gravity::gravity_validation(w, true);
        hermite::initialize_bodies(w);
        estimate_required_substeps(w);
    }
}

/// arch §5.4: `FindMinSafeTimestep`, scanned serially: the first minimum wins.
fn find_min_safe_timestep(w: &UsWorld) -> (f64, Option<BodyId>) {
    let mut lowest = f64::MAX;
    let mut slow = None;
    // quirk kept (port guide §6.1): `LockPosition` bodies still shrink everyone's `dt` (arch §7).
    for id in w.live_ids() {
        let Some(nb) = w.live_body(id).and_then(|b| b.n_body_member) else { continue };
        if (nb.accumulated_time >= nb.target_timestep || nb.accumulated_time == 0.0) && nb.safe_timestep < lowest {
            lowest = nb.safe_timestep;
            slow = Some(id);
        }
    }
    (lowest, slow)
}

/// arch §5.4: `TimeStepUtilities.EstimateRequiredSteps`, `High` mode.
pub(crate) fn estimate_required_steps(target: f64, safe: f64, min_count: i32, max_count: i32) -> i32 {
    if target <= 0.0 || max_count <= 0 {
        return 0;
    }
    let x = target / safe;
    min_count.max(cs_double_to_int(math_min(x.ceil(), max_count as f64)))
}

/// arch §5.4, §7: `IntegratorBaseSystem.EstimateRequiredSubsteps`: the frame's time target (`1E-05` s on the first
/// frames after a load), the substep budget, `maxSteps`, and the step context for the loop.
pub(crate) fn estimate_required_substeps(w: &mut UsWorld) {
    let (lowest, slow) = find_min_safe_timestep(w);
    let st = &w.state;
    let c = &w.config;
    let target_advance_dt =
        if st.elapsed_step_count <= 1 || st.elapsed_time == 0.0 { FIRST_FRAMES_ADVANCE } else { c.desired_delta };
    let max_step_count = if c.unbudgeted_substepping {
        c.max_substeps
    } else if let Some(n) = w.frame.fixed_max_step_count {
        n.min(c.max_substeps).max(1)
    } else {
        cs_double_to_int(math_round(c.performance.average_estimated_max_steps)).min(c.max_substeps).max(1)
    };
    let adaptive = w.settings.adaptive_integration;
    let safe = if adaptive { lowest } else { f64::MAX };
    let max_steps = estimate_required_steps(target_advance_dt, safe, c.min_substeps, max_step_count);
    let sim_time = w.state.step_context.simulation_time;
    w.state.step_context.initialize(0.0, target_advance_dt, sim_time, max_steps, adaptive);
    w.state.lowest_safe_timestep = lowest;
    w.state.slowest_entity = slow;
}

// ---- IntegratorGroup ---------------------------------------------------------------------------------------------

/// arch §5.5: `PreIntegratorSubstepSystemTimer`: starts the real-time budget. Says whether it did (it needs a reading).
pub(crate) fn pre_integrator_substep_system_timer(w: &mut UsWorld, now: Option<f64>) -> bool {
    let Some(now) = now else { return false };
    let frame_len = 1f32 / w.config.target_min_fps;
    let p = &mut w.config.performance;
    let outside = p.frame_start_time - p.frame_end_time;
    let sofar = now - p.frame_start_time;
    let budget_time = math_max(1.0, (frame_len as f64 - (outside + sofar)) * 1000.0);
    p.start(now, budget_time);
    true
}

/// arch §5.5: `PostIntegratorSubstepSystemTimer`: stops the budget and updates its averages.
pub(crate) fn post_integrator_substep_system_timer(w: &mut UsWorld, now: Option<f64>) {
    if let Some(now) = now {
        let steps = w.state.step_context.step_index;
        w.config.performance.stop(now, steps);
    }
}

/// arch §5.2: `TimestepSystem` (`UpdateTimestepJob.Execute`): one global `dt`, the smallest pending per-body step,
/// then the orbit-tree sync and `StepContext.Advance`. The bodies are those with `NBodyMember` (and `OrbitalInfo`,
/// which every body has), in rising index order.
pub(crate) fn timestep_system(w: &mut UsWorld) {
    let ctx = w.state.step_context;
    if ctx.remaining_time <= 0.0 {
        w.state.step_context.timestep = 0.0;
        return;
    }
    // `NBodyMember + OrbitalInfo`: not a sun that only shines (it has no `OrbitalInfo`).
    let entities: Vec<BodyId> = w
        .live_ids()
        .into_iter()
        .filter(|&id| w.live_body(id).is_some_and(|b| b.n_body_member.is_some() && !b.is_light_only_sun()))
        .collect();
    let mut m = f64::MAX;
    if ctx.adaptive {
        for &id in &entities {
            let Some(b) = w.live_body(id).and_then(|b| b.n_body_member) else { continue };
            if (b.accumulated_time >= b.target_timestep || b.accumulated_time == 0.0) && b.safe_timestep < m {
                m = b.safe_timestep;
            } else if b.target_timestep - b.accumulated_time < m && b.target_timestep > 0.0 {
                m = b.target_timestep - b.accumulated_time;
            }
        }
    }
    let timestep = math_min(ctx.remaining_time, m);
    if entities.len() > 1 {
        synchronize_orbit_tree_timesteps(w, &entities, timestep);
    }
    w.state.step_context.advance(timestep);
}

/// arch §5.2: `SynchronizeOrbitTreeTimesteps`: a parent or attractor whose step does not end at this substep is made
/// to end now when a child's does. The scan restarts from the first body after any change.
fn synchronize_orbit_tree_timesteps(w: &mut UsWorld, entities: &[BodyId], timestep: f64) {
    let mut num: isize = 0;
    while (num as usize) < entities.len() {
        let e = entities[num as usize];
        let Some(b) = w.live_body(e) else {
            num += 1;
            continue;
        };
        let (Some(nb), o) = (b.n_body_member, b.orbital_info) else {
            num += 1;
            continue;
        };
        let rem = nb.target_timestep - (nb.accumulated_time + timestep);
        let mut f1 = false;
        let mut f2 = false;
        if rem <= 0.0 && o.orbital_parent.is_some() {
            f1 = set_orbit_parent_timestep_limit_recursive(w, e, timestep);
        }
        if rem <= 0.0 && o.strongest_attractor.is_some() && o.strongest_attractor != o.orbital_parent {
            f2 = set_strongest_attractor_timestep_limit_recursive(w, e, timestep);
        }
        num = if f1 | f2 { -1 } else { num };
        num += 1;
    }
}

/// The step state of `child` and of the body `pick` names from its `OrbitalInfo`, if both exist (US's
/// `TryGetComponent`: a stale id or a body not yet joined has no components).
fn limit_pair(
    w: &UsWorld,
    child: BodyId,
    pick: fn(&crate::usim::orbit::OrbitalInfo) -> Option<BodyId>,
) -> Option<(f64, f64, BodyId, crate::usim::orbit::OrbitalInfo, f64, f64)> {
    let c = w.live_body(child)?;
    let cnb = c.n_body_member?;
    let p_id = pick(&c.orbital_info)?;
    let p = w.live_body(p_id)?;
    let pnb = p.n_body_member?;
    Some((cnb.target_timestep, cnb.accumulated_time, p_id, p.orbital_info, pnb.target_timestep, pnb.accumulated_time))
}

fn close_step_now(w: &mut UsWorld, id: BodyId) {
    if let Some(nb) = w.body_mut(id).and_then(|b| b.n_body_member.as_mut()) {
        nb.target_timestep = 0.0;
    }
}

/// arch §5.2: `SetOrbitParentTimestepLimitRecursive`.
fn set_orbit_parent_timestep_limit_recursive(w: &mut UsWorld, child: BodyId, timestep: f64) -> bool {
    let Some((ct, ca, parent, p_info, pt, pa)) = limit_pair(w, child, |o| o.orbital_parent) else { return false };
    let dx = ct - (ca + timestep);
    let dy = pt - (pa + timestep);
    if dy > 0.0 && dx <= 0.0 && p_info.orbital_parent != Some(child) {
        close_step_now(w, parent);
        if p_info.orbital_parent.is_some() {
            set_orbit_parent_timestep_limit_recursive(w, parent, timestep);
        }
        return true;
    }
    false
}

/// arch §5.2: `SetStrongestAttractorTimestepLimitRecursive` (no test against the attractor's own parent).
fn set_strongest_attractor_timestep_limit_recursive(w: &mut UsWorld, child: BodyId, timestep: f64) -> bool {
    let Some((ct, ca, attractor, a_info, at, aa)) = limit_pair(w, child, |o| o.strongest_attractor) else {
        return false;
    };
    let dx = ct - (ca + timestep);
    let dy = at - (aa + timestep);
    if dy > 0.0 && dx <= 0.0 {
        close_step_now(w, attractor);
        if a_info.strongest_attractor.is_some() && a_info.strongest_attractor != a_info.orbital_parent {
            set_strongest_attractor_timestep_limit_recursive(w, attractor, timestep);
        }
        return true;
    }
    false
}

// ---- PostIntegratorGroup -----------------------------------------------------------------------------------------

/// arch §5.4, §5.6: `SimulationPropertiesSystem`: the radius swap back (when running), then `SimulationStateJob`
/// writes the frame's results, every frame including paused ones. Leftover time is not carried: the next frame's
/// context starts from `DesiredDelta` again.
pub(crate) fn simulation_properties_system(w: &mut UsWorld) {
    if w.config.desired_delta != 0.0 {
        swap_gravity_radius(w);
    }
    let ctx = w.state.step_context;
    w.state.step_count = ctx.step_index;
    w.state.elapsed_step_count += ctx.step_index as i64;
    w.state.advance_time = ctx.advanced_time;
    w.state.elapsed_time = ctx.simulation_time;
}

/// `DOTS.AgeSystem` (`DOTS/AgeSystem.cs:320`): `age += AdvanceTime` when time advanced, on bodies with `NBodyMember`
/// (`[WithAll(NBodyMember)]`, `:21`): a suspended body does not age.
pub(crate) fn age_system(w: &mut UsWorld) {
    let advance_time = w.state.advance_time;
    if advance_time <= 0.0 {
        return;
    }
    for id in w.live_ids() {
        if let Some(b) = w.body_mut(id)
            && b.n_body_member.is_some()
            && !b.is_light_only_sun()
        {
            b.age.value += advance_time;
        }
    }
}

// ---- End of frame ------------------------------------------------------------------------------------------------

/// arch §5.5: `FrameEndSystemTimer` (`LateSimulationSystemGroup`).
pub(crate) fn frame_end_system_timer(w: &mut UsWorld, now: Option<f64>) {
    if let Some(now) = now {
        w.config.performance.frame_end_time = now;
    }
}

