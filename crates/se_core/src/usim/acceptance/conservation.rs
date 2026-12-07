//! Mass and momentum through a whole collision with fragments and gravity on (spec Verification 5), R3a and R3b from
//! their recorded frame 0 to their last frame (recorded surface), under both sets. Measured, over the world's every body:
//!
//! | scene, set | total mass, |ΔM| / M | total momentum, |ΔP| / |P₀| | of it: births | one-sided gravity | left |
//! |---|---|---|---|---|---|
//! | R3a, US's | 9.0e-16 | 0.428 | 0.275 | 0.689 | 0.013 |
//! | R3a, game's | 1.3e-15 | 0.413 | 0.229 | 0.630 | 0.012 |
//! | R3b, US's | 1.1e-14 | 0.275 | 0.299 | 0.566 | 0.0066 |
//! | R3b, game's | 2.8e-15 | 0.250 | 0.285 | 0.526 | 0.0061 |
//!
//! (P₀: 6.69e24 kg m/s for R3a, 5.74e26 for R3b; the columns are vector sums, so they need not add up as lengths.)
//!
//! - **Mass is conserved to rounding** under both sets: a fragment's mass is taken from its source's buckets
//!   (`InstantiateFragmentSystem`, frag §5.6), a merge moves buckets (mat §5.8), and in these scenes nothing is removed
//!   with mass left (no particle times out, nothing leaves by mass loss). The spec's 1e-6 holds, by 1e8.
//! - **Momentum is not, by two of US's own rules, which the fix set keeps:**
//!   - *births*, Σ m (v − v_source) over every fragment born: a fragment leaves its source with no recoil on it (frag
//!     §5.3; FR T1.7, the recoil, was not built: alone it about doubles the error, FR's own finding). Volatile
//!     fragments are the same in US (no recoil, frag §5.10); FR T3.3's fix gives them their recoil above its floor.
//!   - *one-sided gravity*, Σ m a Δt over the bodies that do not attract (the fragments, `Attracted` without
//!     `Attractor`): the target and the impactor pull every fragment and no fragment pulls back (grav §5, the sum is
//!     over attractors only).
//!   Together they account for the whole change but 0.6 % to 1.3 % of P₀ (the merges' and friction's own rounding and
//!   the averaged pull over a frame's single fragment step). The spec's "momentum to 1e-6 under the fixes" cannot
//!   hold: no fix in the set gives a fragment's pull or a birth's recoil back.

use std::collections::HashMap;

use glam::DVec3;

use super::scene::{Replay, SurfaceSource, ID_SETS};
use super::trace::Trace;
use crate::usim::frame::SubstepBudget;
use crate::usim::ids::BodyId;
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;

/// A whole run's books, each as a fraction of frame 0's total (mass, or the momentum's length).
#[derive(Debug, Default)]
struct Books {
    /// |ΔM| / M.
    mass: f64,
    /// |ΔP| / |P₀|.
    momentum: f64,
    /// Mass removed with a body (by `DestroyEntity`, whatever the reason) / M.
    removed: f64,
    /// |Σ m (v − v_source)| over births / |P₀|.
    births: f64,
    /// |Σ m a Δt| over the bodies that do not attract / |P₀|.
    one_sided: f64,
    /// |ΔP − births − one-sided| / |P₀|.
    left: f64,
}

/// Every live body's mass and momentum, and the sums.
fn totals(r: &Replay) -> (f64, DVec3, HashMap<BodyId, f64>) {
    let mut each = HashMap::new();
    let (mut m, mut p) = (0.0, DVec3::ZERO);
    for (id, b) in r.w.bodies().filter(|(_, b)| !b.is_pending()) {
        m += b.mass.value;
        p += b.velocity.value * b.mass.value;
        each.insert(id, b.mass.value);
    }
    (m, p, each)
}

/// The pull of the attractors on each body that does not attract, m a.
fn pulls(r: &Replay) -> HashMap<BodyId, DVec3> {
    r.w.bodies()
        .filter(|(_, b)| !b.is_pending() && b.attractor.is_none())
        .map(|(id, b)| (id, b.acceleration.value * b.mass.value))
        .collect()
}

fn books(scene: &str, quirks: Quirks) -> Books {
    let t = Trace::load(scene);
    let mut r = Replay::with_quirks(&t, ID_SETS[0], quirks);
    r.surface = SurfaceSource::Recorded;
    r.w.settings_mut().trust_untiled_surface_temperature = true;
    let (m0, p0, _) = totals(&r);
    let (mut removed, mut births, mut one_sided) = (0.0, DVec3::ZERO, DVec3::ZERO);
    for f in 1..=t.last_frame() {
        let (_, _, before) = totals(&r);
        let start = pulls(&r);
        let out = r.step(f, SubstepBudget::Unbudgeted);
        for (id, end) in pulls(&r) {
            one_sided += (start.get(&id).copied().unwrap_or(end) + end) * 0.5 * out.advance_time;
        }
        for e in &r.w.report().events {
            match *e {
                ReportEvent::BodyAdded { id } => {
                    let Some(b) = r.w.body(id) else { continue };
                    if let Some(src) = b.fragment_info.and_then(|i| i.origin_entity).and_then(|s| r.w.body(s)) {
                        births += (b.velocity.value - src.velocity.value) * b.mass.value;
                    }
                }
                ReportEvent::BodyRemoved { id, .. } => removed += before.get(&id).copied().unwrap_or(0.0),
                _ => {}
            }
        }
    }
    let (m1, p1, _) = totals(&r);
    let p = p0.length();
    let books = Books {
        mass: (m1 - m0).abs() / m0,
        momentum: (p1 - p0).length() / p,
        removed: removed / m0,
        births: births.length() / p,
        one_sided: one_sided.length() / p,
        left: (p1 - p0 - births - one_sided).length() / p,
    };
    eprintln!("{scene}, {}: {books:?}", if quirks == Quirks::game() { "game's set" } else { "US's set" });
    books
}

/// The table's bounds for one scene: mass to 1e-13, nothing removed with mass, the momentum's change at most its
/// measured value × 1.5 for each set (`momentum`, US's then the game's), and the two rules leaving at most 2 % of P₀.
fn check(scene: &str, momentum: [f64; 2]) {
    for (quirks, bound) in [Quirks::universe_sandbox(), Quirks::game()].into_iter().zip(momentum) {
        let b = books(scene, quirks);
        assert!(b.mass < 1e-13 && b.removed == 0.0, "{scene}: {b:?}");
        assert!(b.momentum > 0.1 && b.momentum < 1.5 * bound, "{scene}: {b:?}");
        // Each rule is a large part of it (measured 0.23-0.30 and 0.53-0.69 of P₀), and the two leave at most 2 %.
        assert!(b.births > 0.1 && b.one_sided > 0.1, "{scene}: {b:?}");
        assert!(b.left < 0.02, "{scene}: births and one-sided gravity leave {b:?}");
    }
}

#[test]
fn r3a_conserves_mass_and_loses_momentum_to_births_and_one_sided_gravity() {
    check("R3a", [0.428, 0.413]);
}

#[test]
fn r3b_conserves_mass_and_loses_momentum_to_births_and_one_sided_gravity() {
    check("R3b", [0.275, 0.250]);
}
