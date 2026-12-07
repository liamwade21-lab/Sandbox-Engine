//! Star light and what it heats, and radiation pressure (port guide §2 tier 3, §4 step 18; therm §5.2, §5.8; stars
//! §5.8): `RadiationSystem`, the emitters every other reader of star light takes (the surface grid's radiative sources,
//! STF §5.1; the stellar wind, therm §5.13), and the `Luminosity` component.
//!
//! Luminosity hand-offs (stars §5.8): an emitter's `Luminosity` is its light here and its own `FusionPower` in
//! `thermal` (therm §5.5). `UpdateLuminosityJob` (therm §5.8) never has work (no body has a `Luminosity` without
//! `RadiationSource`); `LuminosityTargetSystem` acts only on a non-realistic star whose luminosity the user typed in
//! (an enabled `LuminosityTarget`), which nothing here can do.

use glam::DVec3;

use crate::usim::ids::BodyId;
use crate::usim::maths::normalize;
use crate::usim::world::UsWorld;

/// `Luminosity` (therm §3.2): W, f64.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Luminosity {
    pub value: f64,
}

/// `(double)(float)(4π)`, `RadiationJob`'s flux constant (therm §5.2).
const FOUR_PI_F: f64 = 12.566370964050293;

/// `(double)(float)π`, the receiver's cross-section (therm §5.2).
const PI_F: f64 = 3.1415927410125732;

/// The speed of light, m/s (therm §6).
const SPEED_OF_LIGHT: f64 = 299792458.0;

/// One emitter of the query `Position + Luminosity + RadiationSource` with `NBodyMember`, with the `Mass` and `Radius`
/// the stellar wind reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Emitter {
    pub id: BodyId,
    pub position: DVec3,
    pub luminosity: f64,
    pub mass: f64,
    pub radius: f64,
}

/// One light source of `RadiationSystem`'s query, `Position + Luminosity + RadiationSource` with `Any{NBodyMember,
/// ExplosionForce}` (`DOTS/RadiationSystem.cs:399-411`): an emitting body, or a supernova's shell (`body` `None`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Light {
    pub body: Option<BodyId>,
    pub position: DVec3,
    pub luminosity: f64,
}

/// The light sources in chunk order: the bodies in rising index order, then the supernova shells (their own archetype)
/// in rising entity order.
pub(crate) fn lights(w: &UsWorld) -> Vec<Light> {
    let bodies = emitters(w).into_iter().map(|e| Light { body: Some(e.id), position: e.position, luminosity: e.luminosity });
    let shells = w
        .explosions
        .shells
        .iter()
        .filter_map(|(_, s)| s.nova.map(|n| Light { body: None, position: s.position, luminosity: n.luminosity }));
    bodies.chain(shells).collect()
}

/// The emitting bodies in chunk order (the port's rising index order): the stellar wind's star query (`NBodyMember`;
/// no shell).
pub(crate) fn emitters(w: &UsWorld) -> Vec<Emitter> {
    w.live_ids()
        .into_iter()
        .filter_map(|id| {
            let b = w.live_body(id)?;
            let l = b.luminosity?;
            (b.tags.contains(crate::usim::body::Tags::RADIATION_SOURCE) && b.n_body_member.is_some()).then_some(
                Emitter { id, position: b.position.value, luminosity: l.value, mass: b.mass.value, radius: b.radius.value },
            )
        })
        .collect()
}

/// therm §5.2: `RadiationSystem.OnUpdate` with `RadiationJob.Execute` (`RadiationSystem.cs:166-187`): every receiver
/// (an `NBodyMember` with `Temperature`, without `RadiationSource`) gets the emitters' flux at its centre as
/// `StellarFlux` and their radiation pressure added to its `Force`.
pub(crate) fn radiation_system(w: &mut UsWorld) {
    let emitters = lights(w);
    let fix_pi = w.quirks.t3_1_radiation_pressure_pi;
    let fix_paused = w.quirks.t3_4_radiation_paused;
    let nova_once = w.quirks.t3_2_nova_flux_reset;
    if emitters.is_empty() && !fix_paused {
        // therm §7 (US): `RequireForUpdate(emitters)`: with no emitter the system does not run, and every receiver
        // keeps its last `StellarFlux`.
        // quirk kept (port guide §6.3): `StellarFlux` keeps its value with no star.
        return;
    }
    // FR T3.4 fix: the system runs with no emitter (writing 0) and adds the force only on a running frame.
    let push = !fix_paused || w.state.advance_time > 0.0;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        if b.n_body_member.is_none() || b.tags.contains(crate::usim::body::Tags::RADIATION_SOURCE) {
            continue;
        }
        let Some(t) = b.temperature.as_mut() else { continue };
        let (mass, r) = (b.mass.value, b.radius.value);
        let area = if b.composition.opacity > 0.0 { b.composition.opacity * mass } else { PI_F * r * r };
        let mut flux = 0.0;
        let mut f = DVec3::ZERO;
        for e in emitters.iter().filter(|e| e.body != Some(id)) {
            let x = b.position.value - e.position;
            let d2 = x.length_squared();
            if !(nova_once && e.body.is_none()) {
                flux += e.luminosity / (FOUR_PI_F * d2);
            }
            // FR T3.2 fix: a supernova shell's light is counted once, in `NovaFlux`; it still pushes.
            // quirk kept (port guide §6.3) with the switch off: the shell's light is in `StellarFlux` too.
            let spread = if fix_pi {
                // FR T3.1 fix: the full sphere, `F = StellarFlux · area / c`.
                FOUR_PI_F * d2 + 0.01
            } else {
                // therm §5.2 (US).
                // quirk kept (port guide §6.3): radiation pressure divides by `4d²`, not `4πd²`.
                4.0 * d2 + 0.01
            };
            f += e.luminosity / spread * area * normalize(x) / SPEED_OF_LIGHT;
        }
        // quirk kept (port guide §6.3): the force piles up while paused (`ForceIntegrationSystem` neither applies nor
        // clears `Force` then), and is applied in full on the first running frame.
        if push {
            b.force.value += f;
        }
        t.stellar_flux = flux as f32;
    }
}

/// STF §5.1: `UpdateRadiationSourcesJob` (`SurfaceSharedDataSystem.cs:1049-1080`) with its fallback (`:1427-1431`):
/// every light source (supernova shells too, `:1316-1326`) whose luminosity beats `cutoff · d²` at some surface body's centre, as (position, luminosity), in
/// emitter order; if none does, the one nearest to any surface body. `surfaces`: the centres of every body with a
/// `Surface`.
pub(crate) fn radiation_sources(w: &UsWorld, surfaces: &[DVec3], cutoff: f64) -> Vec<(DVec3, f64)> {
    let mut list = Vec::new();
    let mut closest: Option<((DVec3, f64), f64)> = None;
    'emitter: for e in lights(w) {
        let mut nearest = f64::MAX;
        for p in surfaces {
            let d2 = e.position.distance_squared(*p);
            if e.luminosity > cutoff * d2 {
                list.push((e.position, e.luminosity));
                continue 'emitter;
            }
            nearest = crate::usim::config::math_min(nearest, d2);
        }
        if nearest < closest.map_or(f64::MAX, |(_, d2)| d2) {
            closest = Some(((e.position, e.luminosity), nearest));
        }
    }
    if list.is_empty()
        && let Some((source, _)) = closest
    {
        list.push(source);
    }
    list
}

#[cfg(test)]
pub(crate) mod tests;
