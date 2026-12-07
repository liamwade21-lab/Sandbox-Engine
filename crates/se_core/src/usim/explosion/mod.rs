//! Explosions (port guide §4 step 17; expl = the decompile's `docs/systems/explosions-and-particles.md`, §5.1-§5.9,
//! §5.11, §5.12; architecture-throw.md B6).
//!
//! An explosion is armed the way US's tool arms one: `SetBodyToExplode` makes a `TimedExplosion` (here
//! `UsWorld::edit` with `BodyEdit::SetBodyToExplode`, which makes it at once, as US's managed ECS does). Then, in US's
//! order (`data/t01/order.txt`), each called only from `frame`:
//! - `timed`: `TimedExplosionSystem` (expl §5.2; `InitializationSystemGroup`, OrderLast) counts down and blows the
//!   body up: shock heating, ghosting, `TotalFragmentation` (which `fragment::total_fragmentation_system` turns into
//!   fragments with a radial kick, expl §5.3) and a shell entity carrying the body's mass. A particle target is first
//!   made a celestial (`ConvertParticleToBody`, expl §5.11).
//! - `shell`: `ExplosionDragSystem` (§5.6), `GlobalDragSystem` (§5.12) and `ExpandExplosionSystem` (§5.5), in
//!   `PostIntegratorGroup`; `fragmentation`: `ExplosionFragmentationSystem` (§5.7), in `FragmentationGroup`.
//! - The shell's gas-drag heating (`TemperatureSystem.DragPowerJob`, expl §5.6b, therm §5.4) and the supernova shells'
//!   flux (therm §5.9) are `thermal`'s maths, summed here and in `TemperatureSystem`. A supernova's shell (stars §5.6:
//!   `spawn_nova`, from `stars`' death system) carries a `NovaShell`: its light curve, its progenitor. Particle decay (§5.10) is `particles`; the particles' motion
//!   and expansion (§5.8) are the integrator's and `materials::expansion_system`; destruction (§5.9) is `world`'s.
//!
//! What a frame's explosions did goes into the report (`ReportEvent::Exploded`, `ShellDissipated`, and the shed
//! fragments' `FragmentsBorn`); the shells themselves are `UsWorld::explosion_shells`.

mod fragmentation;
mod shell;
mod timed;
#[cfg(test)]
mod tests;

use glam::DVec3;

use crate::usim::collide::equations::FLOAT_PI;
use crate::usim::ids::BodyId;
use crate::usim::maths::{normalize_safe, sphere_volume};
use crate::usim::report::ReportEvent;
use crate::usim::stars::SupernovaType;
use crate::usim::world::{UsWorld, UsimError};

pub(crate) use fragmentation::explosion_fragmentation_system;
pub(crate) use shell::{expand_explosion_system, explosion_drag_system, global_drag_system};
pub(crate) use timed::timed_explosion_system;

// ---- Constants (expl §6) ------------------------------------------------------------------------------------------

/// `ExplodeTool`'s `MAGNITUDE_DEFAULT`: the tool's energy with `EnergyAuto` is 3 critical energies.
pub const TOOL_MAGNITUDE: f64 = 3.0;
/// `TimedExplosionSystem.cs:136-144`: the shell's inner edge grows at 0.7 of the outer one.
const WAVE_FRONT_RATIO: f64 = 0.7;
/// kg/m³: the shell is destroyed below this density.
const DISSIPATION_LIMIT: f64 = 0.001;

// ---- Components (expl §3) -----------------------------------------------------------------------------------------

/// A shell entity: Unity's `Entity` (`Index`, `Version`), from the same allocator as bodies and pairs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShellId {
    pub index: i32,
    pub version: i32,
}

impl From<(i32, i32)> for ShellId {
    fn from((index, version): (i32, i32)) -> Self {
        ShellId { index, version }
    }
}

impl From<ShellId> for (i32, i32) {
    fn from(id: ShellId) -> Self {
        (id.index, id.version)
    }
}

/// `ExplosionForce` (expl §3.1, `ExplosionForce.cs:6-22`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ExplosionForce {
    /// m.
    pub inner_radius: f64,
    /// m.
    pub outer_radius: f64,
    /// m/s.
    pub expansion_speed: f64,
    /// kg.
    pub mass: f64,
    pub wave_front_ratio: f64,
    /// kg/m³.
    pub dissipation_limit: f64,
    /// s; a supernova's light curve only (`spawn_nova`: `Nova.TimeAtStart`).
    pub start_time: f64,
    /// W; 0 for an explosion (a supernova shell's floor, `spawn_nova`).
    pub progenitor_luminosity: f64,
}

impl ExplosionForce {
    /// expl §3.1: `Density` = `Mass / (Volume(Outer) − Volume(Inner))`, `Equations.Sphere.Volume` (the truncated third).
    pub fn density(&self) -> f64 {
        self.mass / (sphere_volume(self.outer_radius) - sphere_volume(self.inner_radius))
    }

    /// expl §5.4: `ExplosionMethods.Affects`: a body of `radius` at `pos` overlaps the shell centred at `center`
    /// (touching counts).
    pub(crate) fn affects(&self, center: DVec3, pos: DVec3, radius: f64) -> bool {
        let d2 = (pos - center).length_squared();
        let a = (self.inner_radius - radius).max(0.0);
        let b = self.outer_radius + radius;
        d2 >= a * a && d2 <= b * b
    }

    /// expl §5.4: `ExplosionMethods.FlowVelocity`: the gas's velocity relative to the body.
    pub(crate) fn flow_velocity(&self, center: DVec3, center_velocity: DVec3, pos: DVec3, vel: DVec3) -> DVec3 {
        normalize_safe(pos - center) * self.expansion_speed - (vel - center_velocity)
    }

    /// expl §5.4: `ExplosionMethods.TotalPower` (W), what `TemperatureSystem.DragPowerJob` sums (expl §5.6b).
    // therm §5.4 (`DragPowerJob`, `Temperature.ExplosionPower`) sums it over every shell that `affects` a body.
    pub(crate) fn total_power(&self, center: DVec3, center_velocity: DVec3, pos: DVec3, vel: DVec3, radius: f64) -> f64 {
        1E-06 * 0.5 * self.density() * (FLOAT_PI * radius * radius)
            * self.flow_velocity(center, center_velocity, pos, vel).length().powf(3.0)
    }
}

/// A shell entity's components (`TimedExplosionSystem.cs:136-144`): `Position`, `Velocity`, `ExplosionForce`, and a
/// supernova shell's (`Nova.cs:110-138`) `Luminosity` and `RadiationSource` with its managed `Nova` group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExplosionShell {
    /// m, the centre; drifts with `velocity` (no gravity).
    pub position: DVec3,
    /// m/s, the exploded body's at the explosion.
    pub velocity: DVec3,
    pub force: ExplosionForce,
    /// A supernova's shell: `None` for an explosion's.
    pub nova: Option<NovaShell>,
}

/// A supernova shell's `Luminosity` (an emitter's light, with `RadiationSource`) and what its managed `Nova` group
/// (`Nova.cs`) holds that the physics reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NovaShell {
    /// W: `Luminosity.Value`, the light curve's each frame (`ExpandExplosionSystem`).
    pub luminosity: f64,
    /// `Nova.Progenitor`: the star that went (a Type II's body waits for this shell to pass its old radius).
    pub progenitor: BodyId,
    pub kind: SupernovaType,
    /// kg: `Nova.TotalCloudMass`, the ejected mass (cosmetic: no body carries it).
    pub total_cloud_mass: f64,
}

/// `ExplosionFragmentation` (expl §3.1, `DOTS/ExplosionFragmentation.cs:7-11`): on a body that sheds in a shell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExplosionFragmentation {
    /// kg.
    pub available_mass: f64,
    /// kg; 0 means "draw one".
    pub next_fragment_mass: f64,
    pub explosion_id: ShellId,
}

/// `TimedExplosion` (expl §3.2, `TimedExplosion.cs:5-17`): the managed countdown entity `SetBodyToExplode` makes.
/// `GridResolution` and `Budget` are never read (expl §2.2) and are left out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimedExplosion {
    pub target_body_id: BodyId,
    /// s of simulated time.
    pub time_elapsed: f64,
    pub explode_after_seconds: f64,
    /// m/s; replaced by the auto speed at the explosion when `auto_velocity`.
    pub explosion_velocity: f64,
    pub auto_velocity: bool,
}

/// The world's explosion state: the managed `TimedExplosion` entities in the order they were made, and the shells.
#[derive(Default)]
pub(crate) struct ExplosionWorld {
    pub timed: Vec<TimedExplosion>,
    pub shells: crate::usim::ids::Arena<ExplosionShell, ShellId>,
}

// ---- Arming (expl §5.1, `GiantArmy.Mathematics/Mathematics/Equations.cs`) -----------------------------------------

/// expl §5.1: `Equations.Physics.Impact.CriticalSpecificImpactEnergy(R, rho)` (J/kg), `:330`.
pub fn critical_specific_impact_energy(radius: f64, density: f64) -> f64 {
    let x = 100.0 * radius;
    let num = 0.001 * density;
    let num2 = 90000000.0 * x.powf(-0.36) + 0.5 * num * x.powf(1.36);
    0.0001 * num2
}

/// expl §5.1: `Equations.Physics.Explosion.ShockVelocity(E, R, rho, beta)` (m/s), `:425`; US's default beta is 0.75.
pub fn shock_velocity(energy: f64, radius: f64, density: f64, beta: f64) -> f64 {
    0.4 * (beta.powf(5.0) * energy / (density * radius * radius * radius)).sqrt()
}

/// expl §5.1: `Equations.Physics.Explosion.ExplosionEnergy(v, R, rho, beta)` (J), `:430`, the inverse of
/// `shock_velocity`.
pub fn explosion_energy(velocity: f64, radius: f64, density: f64, beta: f64) -> f64 {
    6.25 * velocity * velocity * beta.powf(-5.0) * density * radius * radius * radius
}

/// expl §5.1: `Equations.Physics.Explosion.ShockHeating(v)` (K), `:435`.
pub fn shock_heating(velocity: f64) -> f64 {
    2000.0 * (velocity / 20000.0).powf(2.0)
}

/// expl §5.1: `ExplodeTool.Stop` (`ExplodeTool.cs:119-143`) for a body that is not a star or a black hole: the speed
/// the tool arms it with, from `energy` J (`None`: `EnergyAuto`, `TOOL_MAGNITUDE`·M·Q*), with beta 0.75; `None` when
/// that speed is under 1e-4 of the surface escape velocity (the tool then does nothing). Arm the explosion with
/// `BodyEdit::SetBodyToExplode`. A star or black hole goes to US's `SetBodyToSupernova` instead (the UI's supernova
/// tool: not ported, stars §2.2).
pub fn explode_tool_velocity(
    mass: f64,
    radius: f64,
    density: f64,
    escape_velocity_from_surface: f64,
    energy: Option<f64>,
) -> Option<f64> {
    let e = energy.unwrap_or_else(|| TOOL_MAGNITUDE * mass * critical_specific_impact_energy(radius, density));
    let v = shock_velocity(e, radius, density, 0.75);
    (!(v < 0.0001 * escape_velocity_from_surface)).then_some(v)
}

/// expl §5.1: `BodyTools.SetBodyToExplode(body, explodeAfterSeconds, explosionVelocity)` (`BodyTools.cs:1044`): a
/// `TimedExplosion` entity at once; a velocity of −1 (US's default) is the auto speed. Non-finite numbers are refused
/// at this edge.
pub(crate) fn set_body_to_explode(
    w: &mut UsWorld,
    id: BodyId,
    explode_after_seconds: f64,
    explosion_velocity: f64,
) -> Result<(), UsimError> {
    if !explode_after_seconds.is_finite() {
        return Err(UsimError::NotFinite("explode after seconds"));
    }
    if !explosion_velocity.is_finite() {
        return Err(UsimError::NotFinite("explosion velocity"));
    }
    w.explosions.timed.push(TimedExplosion {
        target_body_id: id,
        time_elapsed: 0.0,
        explode_after_seconds,
        explosion_velocity,
        auto_velocity: explosion_velocity == -1.0,
    });
    Ok(())
}

// ---- Supernovae (stars §5.6; expl §5.5; `Nova.cs`) ------------------------------------------------------------

/// m/s: `SupernovaRemnantExpansionRate(0)` (`StellarFundamentalProperties.cs:1228`), `Nova.Age` being 0 at the spawn:
/// `29979245.8 · (1 − InverseLerp(1.18341e10, 9.46728e11, 0))`.
const NOVA_EXPANSION_SPEED: f64 = 29979245.8;
/// `Nova.CreateForceEntity`'s shell: `DissipationLimit`, `WaveFrontRatio`, and the shell's share of the star's mass.
const NOVA_DISSIPATION_LIMIT: f64 = 1E-20;
const NOVA_WAVE_FRONT_RATIO: f64 = 0.01;
const NOVA_KINETIC_ENERGY_FRACTION: f64 = 1E-08;

/// stars §5.6: `Nova.Spawn(star, mass, luminosity, type)` (`Nova.cs:87`) with `CreateForceEntity` (`:110`): the shell
/// entity at the star's place and velocity, made at once (the managed `EntityManager`), `OuterRadius` the star's radius,
/// `Mass` 1e-8 of the star's, expanding at c/10, `ProgenitorLuminosity = StartTime`'s light floor `max(luminosity, 1)`.
/// The ejected `mass` is only `Nova.TotalCloudMass`: no body carries it (stars §5.6). `Nova.Initialize`'s 20 to 60
/// `Nova` particles are suspended managed bodies (no `NBodyMember`) that only `NovaRenderer` moves and draws: not
/// made here; the game draws its own from `ReportEvent::Supernova`. `None`: the star is gone.
pub(crate) fn spawn_nova(w: &mut UsWorld, star: BodyId, mass: f64, luminosity: f64, kind: SupernovaType) -> Option<ShellId> {
    let b = w.bodies.get(star)?;
    let (position, velocity, radius, star_mass) = (b.position.value, b.velocity.value, b.radius.value, b.mass.value);
    let time_at_start = w.simulation.time_passed;
    // `Math.Max(ProgenitorLuminosity, 1.0)` (a NaN stays NaN).
    let floor = if luminosity.is_nan() { luminosity } else { luminosity.max(1.0) };
    let shell = ExplosionShell {
        position,
        velocity,
        force: ExplosionForce {
            inner_radius: 0.0,
            outer_radius: radius,
            mass: NOVA_KINETIC_ENERGY_FRACTION * star_mass,
            expansion_speed: NOVA_EXPANSION_SPEED,
            dissipation_limit: NOVA_DISSIPATION_LIMIT,
            wave_front_ratio: NOVA_WAVE_FRONT_RATIO,
            start_time: time_at_start,
            progenitor_luminosity: floor,
        },
        nova: Some(NovaShell { luminosity: floor, progenitor: star, kind, total_cloud_mass: mass }),
    };
    let id = w.create_shell(shell);
    w.report.push(ReportEvent::Supernova {
        id: star,
        kind,
        shell: id,
        position,
        velocity,
        progenitor_radius: radius,
        total_cloud_mass: mass,
    });
    Some(id)
}

/// stars §5.6: `Nova.ShellRadius` of the nova whose progenitor is `star` (`FinishSupernovaTransition`): its shell's
/// `OuterRadius` while the shell lives, else `Nova.Radius`, which only a loaded save sets (0 here: `None`).
pub(crate) fn nova_shell_radius(w: &UsWorld, star: BodyId) -> Option<f64> {
    w.explosions.shells.iter().find(|(_, s)| s.nova.is_some_and(|n| n.progenitor == star)).map(|(_, s)| s.force.outer_radius)
}

/// stars §5.6, expl §5.5: `ExpandExplosionSystem.EvaluateSupernovaLuminosity(t)` (`:162-193`, the blob `:402-410`): W,
/// `t` s after the explosion. log10 erg/s against days, linear between the points found by a binary search
/// (`days <= times[mid]` goes left), the end values outside; `10^(v − 6.99)`.
pub fn evaluate_supernova_luminosity(t: f64) -> f64 {
    const TIMES: [f64; 14] = [0.0, 0.2, 1.1, 5.1, 11.1, 18.7, 30.1, 60.1, 100.1, 299.9, 500.0, 3000.0, 8500.0, 10000000.0];
    const VALUES: [f64; 14] = [
        35.0,
        39.9102137583,
        41.3665494443,
        42.5822775084,
        43.0555795162,
        43.1946550413,
        43.0155678948,
        42.3545646763,
        41.9502069251,
        40.9652674423,
        40.0,
        35.0,
        30.0,
        20.0,
    ];
    let days = t / 86400.0;
    let v = if days <= TIMES[0] {
        VALUES[0]
    } else if days >= TIMES[13] {
        VALUES[13]
    } else {
        let (mut lo, mut hi) = (0usize, 13usize);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if days <= TIMES[mid] {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let f = (days - TIMES[lo]) / (TIMES[hi] - TIMES[lo]);
        VALUES[lo] + f * (VALUES[hi] - VALUES[lo])
    };
    10.0f64.powf(v - 6.99)
}

impl UsWorld {
    /// The live explosion shells in rising entity-index order (expl §5.4-§5.6), for the look.
    pub fn explosion_shells(&self) -> impl Iterator<Item = (ShellId, &ExplosionShell)> {
        self.explosions.shells.iter()
    }

    /// The armed explosions still counting down, in the order they were armed.
    pub fn timed_explosions(&self) -> &[TimedExplosion] {
        &self.explosions.timed
    }
}
