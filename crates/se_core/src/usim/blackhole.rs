//! Black holes (port guide §2 tier 3, §4 step 18; stars §5.7): `BlackHoleSystem` (`BlackHoleSystem.cs:159, :505, :811,
//! :1022`, `PostIntegratorGroup`), called only from `frame`. A body within 1.0001 of its Schwarzschild radius becomes a
//! black hole for good: its radius is pinned to that of its mass every frame, it evaporates (Hawking, negligible above
//! asteroid masses) and its light is 0. What it swallows goes through the ordinary collision mass transfer (`collide`;
//! the gain is undone by the bucket rebuild unless FR T3.6 is on).

use glam::{DMat3, Mat3};

use crate::usim::body::Tags;
use crate::usim::report::ReportEvent;
use crate::usim::stars::schwarzschild_radius;
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// `Equations.Physics.Gravity.BekensteinHawkingLuminosity`'s constant (stars §6, `Equations.cs:305`), W·(m³/s²)².
const HAWKING: f64 = 1586570102306.31;

/// stars §5.7: `BlackHoleSystem.OnUpdate`: `DetermineBlackHolesJob` (only while time runs), then `UpdateBlackHoleJob`
/// and `ClearLuminosityJob` on every frame, paused too (evaporation then takes `delta` 0).
pub(crate) fn black_hole_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    let g = w.config.g;
    if delta > 0.0 {
        determine_black_holes_job(w, g);
    }
    let evaporation = w.config.enable_black_hole_evaporation;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        if b.n_body_member.is_none() || !b.tags.contains(Tags::BLACK_HOLE) {
            continue;
        }
        // `UpdateBlackHoleJob`: `NBodyMember, BlackHole, Radius, Mass, Composition, MaterialBucket` without
        // `GalaxyBlackHole` (the port has no empty bucket buffer apart from none, as `thermal`).
        if !b.tags.contains(Tags::GALAXY_BLACK_HOLE) && !b.material_buckets.is_empty() {
            if evaporation {
                let mass = b.mass.value;
                let rate = (HAWKING / (g * mass).powf(2.0)) / 299792458.0f64.powf(2.0);
                for bucket in b.material_buckets.iter_mut() {
                    bucket.mass_loss_rate = rate * (bucket.mass / mass);
                }
                // stars §5.7: this subtraction is overwritten by the bucket rebuild later in the frame; the lasting
                // loss is `MassLossSystem`'s, from the buckets' rates, once.
                b.mass.value = (mass - rate * delta).max(0.0);
                b.composition.total_mass_lost += rate * delta;
            }
            // `Equations.Physics.Gravity.SchwarzschildRadius` (the `1/c²` form, not detection's).
            b.radius.value = 2.0 * g * b.mass.value * 1.1126500560536185E-17;
        }
        // `ClearLuminosityJob`.
        if let Some(l) = b.luminosity.as_mut() {
            l.value = 0.0;
        }
    }
}

/// stars §5.7: `DetermineBlackHolesJob` over `Mass, Radius, Density, NBodyMember, Temperature` without `BlackHole`:
/// the tag through the `PostIntegratorCommandBufferSystem`, and at once the temperatures 0, the shape a sphere at rest
/// and J2 0.
fn determine_black_holes_job(w: &mut UsWorld, g: f64) {
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        if b.n_body_member.is_none() || b.tags.contains(Tags::BLACK_HOLE) || b.is_light_only_sun() {
            continue;
        }
        let Some(t) = b.temperature.as_mut() else { continue };
        if !(schwarzschild_radius(b.mass.value, g) * 1.0001 >= b.radius.value) {
            continue;
        }
        t.surface = 0.0;
        t.core = 0.0;
        if let Some(d) = b.deformation_state.as_mut() {
            d.deformation = DMat3::IDENTITY;
            d.deformation_rate = DMat3::ZERO;
            d.deformation_acceleration = DMat3::ZERO;
            d.eigenvectors = Mat3::IDENTITY;
        }
        if let Some(a) = b.attractor.as_mut() {
            a.j2value = 0.0;
        }
        w.queue(CommandBuffer::PostIntegrator, Command::EditBody(id, Box::new(|b| b.tags.insert(Tags::BLACK_HOLE))));
        w.report.push(ReportEvent::BecameBlackHole { id });
    }
}

#[cfg(test)]
mod scenes;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod throw;
