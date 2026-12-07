//! stars §5.6: `StellarDeathSystem` (`StellarDeathSystem.cs:182`, `InitializationSystemGroup`, OrderLast; managed,
//! main thread): evolved and triggered stars die, Type II stars become their remnant once the shell has passed.

use super::lookup::{CHANDRASEKHAR, SOLAR_MASS};
use super::{is_within_schwarzschild_radius, RemnantType, StarType, SupernovaType};
use crate::usim::body::{Body, Tags};
use crate::usim::config::G_LITERAL;
use crate::usim::explosion::{nova_shell_radius, spawn_nova};
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::materials::sphere_radius;
use crate::usim::world::UsWorld;

/// kg: 8 Msun, the Type II line (`StellarDeathSystem.cs:322`).
const TYPE_II_MASS: f64 = 1.59128E+31;
/// kg: 3 Msun, a heavier remnant is a black hole (`:323`).
const NEUTRON_STAR_MAX: f64 = 5.9673E+30;
/// kg/m³: a neutron star remnant's density (`:274`).
const NEUTRON_STAR_DENSITY: f64 = 3E+17;

/// stars §5.6: `StellarFundamentalProperties.CompactRemnantMass` (`:1211`).
pub(crate) fn compact_remnant_mass(m: f64) -> f64 {
    if m <= 2.7847399999999996E+31 {
        return ((m / SOLAR_MASS - 8.0) / 6.0 * 0.5999999999999999 + 1.1) * SOLAR_MASS;
    }
    if m <= 3.9782E+31 {
        return ((m / SOLAR_MASS - 14.0) / 6.0 * 1.3 + 1.7) * SOLAR_MASS;
    }
    if m <= 2.3869199999999998E+32 {
        return ((m / SOLAR_MASS - 20.0) / 100.0 * 12.0 + 3.0) * SOLAR_MASS;
    }
    2.9836499999999997E+31
}

/// stars §5.6: `StellarFundamentalProperties.WhiteDwarfRemnantMass` (`:1185`).
pub(crate) fn white_dwarf_remnant_mass(mut m: f64) -> f64 {
    let mi = [1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.5, 8.0].map(|x: f64| x * SOLAR_MASS);
    let mf = [0.541, 0.557, 0.563, 0.595, 0.632, 0.678, 0.778, 0.874, 0.973, 1.08].map(|x: f64| x * SOLAR_MASS);
    if m < mi[0] {
        m = mi[0];
    }
    for k in 1..10 {
        if m <= mi[k] {
            return mf[k - 1] + (m - mi[k - 1]) / (mi[k] - mi[k - 1]) * (mf[k] - mf[k - 1]);
        }
    }
    mf[9]
}

/// What `StellarDeathSystem` does to one star this frame.
#[derive(Clone, Copy)]
enum Death {
    Devolve { triggered: bool },
    FinishTransition,
}

/// stars §5.6: `StellarDeathSystem.OnUpdate`: every body with a `StellarState` (black holes too) in rising index
/// order, then the queue. It runs while paused too (no time check); `Synced` is always true here.
pub(crate) fn stellar_death_system(w: &mut UsWorld) {
    let dt = w.simulation.time_delta;
    let mut queue = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let mass = b.mass.value;
        let black_hole = b.tags.contains(Tags::BLACK_HOLE);
        let celestial = b.managed.as_ref().filter(|_| b.kind == crate::usim::body::BodyKind::Celestial).map(|m| m.celestial_star);
        let Some(state) = b.stellar_state.as_mut() else { continue };
        if !state.initialized {
            // The managed `Celestial` of a live body (a fragment past the line has none: `continue`).
            let Some(c) = celestial else { continue };
            state.realistic = c.realistic;
            state.ty = c.star_type;
            state.initialized = true;
        }
        let (mut die, mut triggered) = (false, false);
        if state.supernova_triggered {
            state.supernova_countdown -= dt;
            if state.supernova_countdown <= 0.0 {
                state.supernova_triggered = false;
                die = true;
                triggered = true;
            }
        }
        let mut finish = false;
        if !die && !black_hole {
            if state.supernova_in_transition {
                finish = true;
            } else if state.realistic {
                if state.ty == StarType::WhiteDwarf && mass > CHANDRASEKHAR {
                    die = true;
                } else if state.evolved {
                    die = true;
                }
            }
        }
        if (die || finish) && celestial.is_some() {
            queue.push((id, if finish { Death::FinishTransition } else { Death::Devolve { triggered } }));
        }
    }
    for (id, death) in queue {
        match death {
            Death::FinishTransition => finish_supernova_transition(w, id),
            Death::Devolve { triggered } => devolve(w, id, triggered),
        }
    }
}

/// `Body.IsDead`: killed (it has its `DestroyEntity`) or on its way out.
fn is_dead(b: &Body) -> bool {
    b.destroy_entity.is_some() || b.pending_destruction.is_some()
}

/// `Body.Kill(reason)`: the first reason stays (arch §5.8).
fn kill(b: &mut Body, reason: KillReason) {
    if b.destroy_entity.is_none() {
        b.destroy_entity = Some(reason);
    }
}

/// The managed setters `Composition.TargetMass`, `TargetRadius`, `TargetDensity` (mat §5.6, the DOTS branch): the
/// `MassRadiusDensityTarget` is set and enabled; `MassRadiusDensityTargetSystem` applies it later this frame.
fn set_targets(b: &mut Body, mass: Option<f64>, radius: Option<f64>, density: Option<f64>) {
    let (m, r, d) = (b.mass.value, b.radius.value, b.density.value);
    let Some(t) = b.mass_radius_density_target.as_mut() else { return };
    if let Some(goal) = mass {
        t.set_mass(m, goal);
    }
    if let Some(goal) = radius {
        t.set_radius(r, goal);
    }
    if let Some(goal) = density {
        t.set_density(d, goal);
    }
    t.enabled = true;
}

/// The `Celestial.StarType` setter: `SwitchStarType` (the managed table, nothing of the physics) and `SyncStellarState`
/// (the ECS copy takes the managed `Realistic` and `Type`, `Initialized`).
fn set_star_type(b: &mut Body, ty: StarType) {
    let Some(m) = b.managed.as_mut() else { return };
    m.celestial_star.star_type = ty;
    let realistic = m.celestial_star.realistic;
    if let Some(s) = b.stellar_state.as_mut() {
        s.realistic = realistic;
        s.ty = ty;
        s.initialized = true;
    }
}

/// The `Celestial.Realistic` setter with `SyncStellarState`.
fn set_realistic(b: &mut Body, realistic: bool) {
    let Some(m) = b.managed.as_mut() else { return };
    m.celestial_star.realistic = realistic;
    let ty = m.celestial_star.star_type;
    if let Some(s) = b.stellar_state.as_mut() {
        s.realistic = realistic;
        s.ty = ty;
        s.initialized = true;
    }
}

/// stars §5.6: `Devolve(body, triggered)` (`:287`).
fn devolve(w: &mut UsWorld, id: BodyId, triggered: bool) {
    let g = w.config.g;
    let quirks = w.quirks;
    let enable_supernovae = w.settings.enable_supernovae;
    let Some(b) = w.body_mut(id) else { return };
    if is_dead(b) {
        return;
    }
    // `Celestial.Luminosity`: the ECS `Luminosity` when the body has one (a managed body's own is 0 here).
    let l_before = b.luminosity.map_or(0.0, |l| l.value);
    let mut ejected = b.mass.value;
    let kind = deal_with_evolved_object(b, triggered, g);
    set_realistic(b, false);
    // `Composition.SimulateRadius = false`: the radius now follows the mass and density.
    b.tags.remove(Tags::SIMULATE_RADIUS);
    let Some(kind) = kind else { return };
    let r = b.radius.value;
    if !r.is_finite() || r <= 0.0 {
        // US logs an error and returns: a Type II then stays in transition for good (stars §5.6).
        return;
    }
    if kind == SupernovaType::TypeII {
        ejected -= b.managed.as_ref().map_or(0.0, |m| m.celestial_star.super_nova_remnant_mass);
    }
    let l_after = b.luminosity.map_or(0.0, |l| l.value);
    let luminosity = if quirks.t3_5_nova_luminosity_floor && kind == SupernovaType::TypeIa {
        // FR T3.5 (b) fix, Type Ia only (the body is deleted): the dying star's own light is the floor.
        l_before
    } else {
        // quirk kept (port guide §6.3): `l_before − l_after` is 0, so `ProgenitorLuminosity` is 1 W.
        l_before - l_after
    };
    if enable_supernovae {
        spawn_nova(w, id, ejected, luminosity, kind);
    }
    // quirk kept (port guide §6.3): with supernovae off a Type Ia is deleted all the same and a Type II never becomes
    // its remnant (no shell passes its old radius); the ejected mass is never created either way.
}

/// stars §5.6: `DealWithEvolvedObject(body, triggered)` (`:320`): the supernova's type, or `None` for a white dwarf.
fn deal_with_evolved_object(b: &mut Body, triggered: bool, g: f64) -> Option<SupernovaType> {
    // `Celestial.PresentType == BlackHole` (`DetermineStateSystem`: within the Schwarzschild radius, or a black hole
    // already). US tests its `InitialMass`; the port its mass now (only a triggered black hole gets here).
    if b.tags.contains(Tags::BLACK_HOLE) || is_within_schwarzschild_radius(b.mass.value, b.radius.value, g) {
        kill(b, KillReason::Nova);
        return Some(SupernovaType::TypeII);
    }
    let mass = b.mass.value;
    if mass >= TYPE_II_MASS {
        let remnant = compact_remnant_mass(mass);
        let radius = b.radius.value;
        if let Some(s) = b.stellar_state.as_mut() {
            s.supernova_in_transition = true;
        }
        if let Some(m) = b.managed.as_mut() {
            let c = &mut m.celestial_star;
            c.super_nova_remnant_mass = remnant;
            c.super_nova_remnant_original_radius = radius;
            c.super_nova_remnant_type = if remnant <= NEUTRON_STAR_MAX { RemnantType::Star } else { RemnantType::BlackHole };
        }
        return Some(SupernovaType::TypeII);
    }
    let white_dwarf = b.managed.as_ref().is_some_and(|m| m.celestial_star.star_type == StarType::WhiteDwarf);
    // quirk kept (port guide §6.3): a non-short-circuit `|`; a triggered star under 8 Msun is deleted.
    if (white_dwarf && mass > CHANDRASEKHAR) | triggered {
        kill(b, KillReason::Nova);
        return Some(SupernovaType::TypeIa);
    }
    set_targets(b, Some(white_dwarf_remnant_mass(mass)), None, None);
    b.age.value = 0.0;
    set_star_type(b, StarType::WhiteDwarf);
    None
}

/// stars §5.6: `FinishSupernovaTransition(body)` (`:254`), every frame while `SupernovaInTransition`: once the shell
/// of its nova has passed its old surface, the body takes its remnant's mass, radius and density.
fn finish_supernova_transition(w: &mut UsWorld, id: BodyId) {
    let shell = nova_shell_radius(w, id).unwrap_or(0.0);
    let Some(b) = w.body_mut(id) else { return };
    let Some(c) = b.managed.as_ref().map(|m| m.celestial_star) else { return };
    if shell <= c.super_nova_remnant_original_radius {
        return;
    }
    let remnant = c.super_nova_remnant_mass;
    set_targets(b, Some(remnant), None, None);
    b.age.value = c.super_nova_remnant_age;
    match c.super_nova_remnant_type {
        RemnantType::Star => {
            set_star_type(b, StarType::NeutronStar);
            // `Utilities.Radius(m, ρ)`.
            set_targets(b, None, Some(sphere_radius(remnant, NEUTRON_STAR_DENSITY)), Some(NEUTRON_STAR_DENSITY));
        }
        RemnantType::BlackHole => {
            // The literal G, whatever the simulation's (stars §7).
            let radius = 2.0 * G_LITERAL * remnant / 89875517873681760.0;
            let density = remnant / (4.1887902047863905 * radius.powf(3.0));
            set_targets(b, None, Some(radius), Some(density));
        }
    }
    if let Some(s) = b.stellar_state.as_mut() {
        s.supernova_in_transition = false;
    }
    // quirk kept (port guide §6.4, N7): the remnant keeps the dying star's `Luminosity` (it is not realistic, so
    // nothing looks its light up again; a black hole's is cleared by `BlackHoleSystem`).
}
