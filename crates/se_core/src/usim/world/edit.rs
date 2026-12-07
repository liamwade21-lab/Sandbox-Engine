//! US's edit path (arch §5.7): `BodyEdit`, the managed `Body` setters it goes through, and `WriteECSDataJob`'s copy
//! into the body.

use glam::{DVec3, Quat};

use super::UsimError;
use crate::usim::body::{Body, Tags};
use crate::usim::config::VALIDATE_MASS_RADIUS_DENSITY;
use crate::usim::quirks::Quirks;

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
    /// expl §5.1: `BodyTools.SetBodyToExplode(body, explodeAfterSeconds, explosionVelocity)`, what US's explode tool
    /// does (its speed: `explosion::explode_tool_velocity`): a `TimedExplosion` made at once, which
    /// `TimedExplosionSystem` counts down in simulated seconds from the next frame. A velocity of −1 (US's default)
    /// is the auto speed, `ShockVelocity(M·Q*, R, ρ, 1)`.
    SetBodyToExplode { explode_after_seconds: f64, explosion_velocity: f64 },
    /// The place of a sun that only shines (`create::light_only_sun`; light-only-suns.md §5.6), written at once: no
    /// system keeps its history, so the game writes it after each step, at that frame's end time, and the next frame's
    /// radiation reads it. `Err` on any other body.
    LightOnlySunPosition(DVec3),
    /// The light of a sun that only shines (B8; the game's: a star changed in one collision shines with its new light
    /// in the others): its `Luminosity` (W, above 0), written at once. `temperature_k` (finite, not below 0) is
    /// checked as `create::light_only_sun` checks it and kept by the caller: no system reads an emitter's temperature.
    /// `Err` on any other body. A light-only sun takes no other edit (each is an `Err`).
    LightOnlySunLight { luminosity_w: f64, temperature_k: f64 },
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
pub(crate) fn utilities_density(mass: f64, radius: f64) -> f64 {
    mass / (4.1887902047863905 * radius.powf(3.0))
}

pub(super) fn finite3(v: DVec3, what: &'static str) -> Result<DVec3, UsimError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(UsimError::NotFinite(what))
    }
}

pub(super) fn finite(v: f64, what: &'static str) -> Result<f64, UsimError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(UsimError::NotFinite(what))
    }
}

/// `WriteECSDataJob`'s copy of one dirty property (arch §5.7). Values have been through their setters already.
pub(super) fn apply_edit(b: &mut Body, edit: BodyEdit) {
    match edit {
        BodyEdit::Position(p) | BodyEdit::LightOnlySunPosition(p) => {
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
        BodyEdit::LightOnlySunLight { luminosity_w, .. } => {
            if let Some(l) = b.luminosity.as_mut() {
                l.value = luminosity_w;
            }
        }
        // Never queued: `UsWorld::edit` makes the `TimedExplosion` at once, as US's managed ECS does.
        BodyEdit::SetBodyToExplode { .. } => {}
    }
}
