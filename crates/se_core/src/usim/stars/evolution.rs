//! stars §5.4: `StellarEvolutionSystem` (`StellarEvolutionSystem.cs:176`): a realistic star's radius and luminosity
//! from the tables, eased after a collision, the radius slewed at the sound speed.

use super::lookup::{mass_age_gives_radius_temp_luminosity, Table, YEAR};
use super::{extended_isochrone_fraction, StarType, StellarState};
use crate::usim::body::Tags;
use crate::usim::config::G_LITERAL;
use crate::usim::world::UsWorld;

/// stars §5.4: `AgeJustOnIsochrone = pow(10.0, 10.09999) * 31557600.0`.
fn age_just_on_isochrone() -> f64 {
    10.0f64.powf(10.09999) * YEAR
}

/// `4πσ` (stars §6).
const FOUR_PI_SIGMA: f64 = 7.125634793166225E-07;

/// `math.sign(double)`: −1, 0 or 1 (0 for 0 and NaN).
fn math_sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// stars §5.4: `SmoothTransition(newIso, current, lastIso)` (`:288`): the shown value and whether it has arrived.
pub(super) fn smooth_transition(new_iso: f64, current: f64, last_iso: f64) -> (f64, bool) {
    let d = new_iso - last_iso;
    let off = current - new_iso;
    if off.abs() < (2.0 * d).abs() {
        return (new_iso, true);
    }
    if (d > 0.0) == (off > 0.0) {
        if off.abs() > 20.0 * d.abs() {
            return (current, false);
        }
        return (current + d / 2.0, false);
    }
    (current + 2.0 * d, false)
}

/// stars §5.4: `TryEvolveOnExtendedIsochrone` (`:260`): a star past the last isochrone of at most 0.98995918 Msun
/// brightens (up to 3×) instead of dying, its radius from the brightened luminosity (no rate limit, no tuning factor).
fn try_evolve_on_extended_isochrone(
    age: f64,
    mass: f64,
    surface_temperature: f64,
    gravity: f64,
    table: &Table,
    radius: &mut f64,
    luminosity: &mut f64,
) -> bool {
    let Some(f) = extended_isochrone_fraction(age, mass) else { return false };
    if f >= 1.0 {
        return false;
    }
    let r = mass_age_gives_radius_temp_luminosity(age_just_on_isochrone(), mass, table);
    // `math.lerp(1.0, 3.0, f)`.
    *luminosity = r.luminosity * (1.0 + f * (3.0 - 1.0));
    let t2 = r.temperature * r.temperature;
    let r_sb = (r.luminosity / (FOUR_PI_SIGMA * t2 * t2)).sqrt();
    let s2 = surface_temperature * surface_temperature;
    let r_now = (*luminosity / (FOUR_PI_SIGMA * s2 * s2)).sqrt();
    let nr = if r_sb > 0.0 { r_now * (r.radius / r_sb) } else { r.radius };
    if nr.is_nan() || nr.is_infinite() || nr <= 0.0 {
        return false;
    }
    *radius = if gravity == G_LITERAL { nr } else { nr * (G_LITERAL / gravity) };
    true
}

/// stars §5.4: `StellarEvolutionSystem.OnUpdate` (only while time runs) and `StellarEvolutionJob.Execute` over `Mass,
/// Age, Composition, Temperature, NBodyMember, RadiationSource, StellarState, Radius, Luminosity` without `BlackHole`.
/// `AgeSystem` runs later in the frame, so the age is the one from before this frame's advance.
pub(crate) fn stellar_evolution_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 {
        return;
    }
    let gravity = w.config.g;
    let quirks = w.quirks;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        if b.n_body_member.is_none() || !b.tags.contains(Tags::RADIATION_SOURCE) || b.tags.contains(Tags::BLACK_HOLE) {
            continue;
        }
        let (Some(star), Some(temperature), Some(luminosity)) = (b.stellar_state.as_mut(), b.temperature, b.luminosity.as_mut())
        else {
            continue;
        };
        if !star.initialized || !star.realistic {
            continue;
        }
        let table = Table::of(star.ty, &quirks);
        let (age, mass) = (b.age.value, b.mass.value);
        let r = mass_age_gives_radius_temp_luminosity(age, mass, &table);
        let tf = if b.composition.tuning_factor > 0.0 { b.composition.tuning_factor } else { 1.0 };
        let mut new_r = r.radius * tf;
        let mut new_l = r.luminosity;
        // quirk kept (port guide §6.3): the table tops out near 12 Msun, so a realistic star above it is evolved on
        // its first frame and dies at the next `StellarDeathSystem`.
        star.evolved = r.evolved;
        if r.evolved {
            if star.ty == StarType::Regular
                && try_evolve_on_extended_isochrone(
                    age,
                    mass,
                    temperature.surface as f64,
                    gravity,
                    &table,
                    &mut b.radius.value,
                    &mut luminosity.value,
                )
            {
                star.evolved = false;
            }
            continue;
        }
        smooth(star, r.luminosity, r.radius * tf, &mut new_l, &mut new_r, luminosity.value, b.radius.value);
        let mut target = new_r;
        if gravity != G_LITERAL {
            target = new_r * (G_LITERAL / gravity);
        }
        let mu = match b.atmosphere {
            Some(a) if a.mean_molecular_weight_dry_air > 0.0 => a.mean_molecular_weight_dry_air,
            _ => 43.5,
        };
        let c2 = 11640.24694 * (temperature.surface as f64) / mu;
        let step = (if c2 > 0.0 && !c2.is_infinite() { c2.sqrt() } else { 0.0 }) * delta;
        let dx = target - b.radius.value;
        if step > dx.abs() {
            b.radius.value = target;
        } else {
            b.radius.value += step * math_sign(dx);
        }
        // The luminosity is not rate limited.
        luminosity.value = new_l;
    }
}

/// stars §5.4: the collision easing of `StellarEvolutionJob` (`:209-251`): `AffectedByCollision` arms it with the
/// table's values; armed, the shown values step towards the table's (`smooth_transition`).
fn smooth(star: &mut StellarState, table_l: f64, table_r: f64, new_l: &mut f64, new_r: &mut f64, current_l: f64, current_r: f64) {
    if star.affected_by_collision {
        if !star.smooth_luminosity {
            star.smooth_luminosity = true;
            star.smooth_luminosity_last_output = *new_l;
        }
        if !star.smooth_radius {
            star.smooth_radius = true;
            star.smooth_radius_last_output = *new_r;
        }
    }
    if star.smooth_luminosity {
        let (v, done) = smooth_transition(*new_l, current_l, star.smooth_luminosity_last_output);
        *new_l = v;
        star.smooth_luminosity_last_output = table_l;
        if done {
            star.smooth_luminosity = false;
        }
    }
    if star.smooth_radius {
        let (v, done) = smooth_transition(*new_r, current_r, star.smooth_radius_last_output);
        *new_r = v;
        star.smooth_radius_last_output = table_r;
        if done {
            star.smooth_radius = false;
        }
    }
}

