//! tidal §5.1: `TidalEffectSystem`: the tidal tensor every attractor raises on every attracting body.

use glam::{DMat3, DVec3};

use crate::usim::gravity::{attractors, AttractorState};
use crate::usim::ids::BodyId;
use crate::usim::maths::{div, outer_product};
use crate::usim::world::UsWorld;

/// tidal §5.1: `TidalEffectJob.Execute` (`TidalEffectSystem.cs:167-202`) for a body at `position` of `radius`: the sum
/// over every other attractor, in rising index order, of `-GM (I / r³ - 3 r rᵀ / r⁵)` (1/s², world frame), with the
/// distance of overlapping bodies clamped to touching. A source at the same place is skipped.
pub(crate) fn tidal_tensor(id: Option<BodyId>, position: DVec3, radius: f64, sources: &[AttractorState], g: f64) -> DMat3 {
    let mut t = DMat3::ZERO;
    for s in sources {
        if Some(s.id) == id {
            continue;
        }
        let mut d = s.position - position;
        let mut r2 = d.length_squared();
        if r2 == 0.0 {
            continue;
        }
        let rsum = s.radius + radius;
        if r2 < rsum * rsum {
            // `math.normalize(d) * rsum`.
            d = d * (1.0 / d.dot(d).sqrt()) * rsum;
            r2 = d.length_squared();
        }
        let r3 = d.length() * r2;
        let gm = g * s.mass * s.sign;
        t += (div(&DMat3::IDENTITY, r3) - outer_product(d, d) * (3.0 / (r2 * r3))) * (0.0 - gm);
    }
    t
}

/// tidal §5.1: `TidalEffectSystem.OnUpdate` (`:423-441`): every frame time is asked for (`DesiredDelta != 0`; a pause
/// asks for none), every simulated body with an `Attractor` and `TidalEffects` takes its `Stress` from every attractor.
/// A non-attracting body's `Stress` keeps its last value.
pub(crate) fn tidal_effect_system(w: &mut UsWorld) {
    if w.config.desired_delta == 0.0 {
        return;
    }
    let g = w.config.g;
    let sources = attractors(w);
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        if b.n_body_member.is_none() || b.attractor.is_none() {
            continue;
        }
        let stress = tidal_tensor(Some(id), b.position.value, b.radius.value, &sources, g);
        if let Some(t) = b.tidal_effects.as_mut() {
            t.stress = stress;
        }
    }
}
