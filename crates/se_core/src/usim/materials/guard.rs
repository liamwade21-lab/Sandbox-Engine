//! FR T1.3, radius/density part: US's ECS jobs write `Mass`, `Radius` and `Density` with no check (the aspect's
//! `Assert.IsFinite` is empty, arch §5.7). With `Quirks::t1_3_radius_density_guard` each writer applies the managed
//! `Body` setters' rule instead and keeps the last good value. Every ECS writer calls these at its write.

use crate::usim::quirks::Quirks;

/// The `Body.Radius` setter's limits (arch §5.7): the Planck length and `8.70368613E+26` m.
const RADIUS_MIN: f64 = 1.61619926E-35;
const RADIUS_MAX: f64 = 8.70368613E+26;
/// The `Body.Density` setter's limits (arch §5.7), kg/m³.
const DENSITY_MIN: f64 = 3.03E-111;
const DENSITY_MAX: f64 = 1.7E+156;

/// FR T1.3: the radius an ECS writer stores, given the one it computed and the one it replaces.
pub(crate) fn guard_radius(new: f64, previous: f64, quirks: &Quirks) -> f64 {
    if !quirks.t1_3_radius_density_guard {
        // arch §5.7 (US): written unchecked.
        return new;
    }
    // FR T1.3 fix: a non-finite or non-positive radius keeps the last value; then the setter's clamp.
    let r = if new.is_finite() && new > 0.0 { new } else { previous };
    r.clamp(RADIUS_MIN, RADIUS_MAX)
}

/// FR T1.3: the density an ECS writer stores.
pub(crate) fn guard_density(new: f64, previous: f64, quirks: &Quirks) -> f64 {
    if !quirks.t1_3_radius_density_guard {
        // arch §5.7 (US): written unchecked.
        return new;
    }
    // FR T1.3 fix: as the radius, with the density setter's clamp.
    let rho = if new.is_finite() && new > 0.0 { new } else { previous };
    rho.clamp(DENSITY_MIN, DENSITY_MAX)
}

/// FR T1.3: the mass an ECS writer stores. `m <= 0` keeps its US meaning (`MassFromComposition` destroys the body).
pub(crate) fn guard_mass(new: f64, previous: f64, quirks: &Quirks) -> f64 {
    if !quirks.t1_3_radius_density_guard {
        // arch §5.7 (US): written unchecked.
        return new;
    }
    // FR T1.3 fix: only a non-finite mass keeps the last value.
    if new.is_finite() {
        new
    } else {
        previous
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t1_3_guard_keeps_the_last_good_value() {
        // FR T1.3 "Fix": NaN/inf/<= 0 keep the previous value, then the Body setters' clamps; off, US writes as is.
        let us = Quirks::universe_sandbox();
        let fix = Quirks { t1_3_radius_density_guard: true, ..Quirks::universe_sandbox() };
        assert!(guard_radius(f64::NAN, 5.0, &us).is_nan());
        assert_eq!(guard_radius(0.0, 5.0, &us), 0.0);
        assert_eq!(guard_radius(f64::NAN, 5.0, &fix), 5.0);
        assert_eq!(guard_radius(-1.0, 5.0, &fix), 5.0);
        assert_eq!(guard_radius(f64::INFINITY, 5.0, &fix), 5.0);
        assert_eq!(guard_radius(1e30, 5.0, &fix), 8.70368613E+26);
        assert_eq!(guard_radius(7.0, 5.0, &fix), 7.0);
        assert_eq!(guard_density(0.0, 3000.0, &us), 0.0);
        assert_eq!(guard_density(0.0, 3000.0, &fix), 3000.0);
        assert_eq!(guard_density(1e200, 3000.0, &fix), 1.7E+156);
        assert!(guard_mass(f64::NAN, 1e20, &us).is_nan());
        assert_eq!(guard_mass(f64::NAN, 1e20, &fix), 1e20);
        assert_eq!(guard_mass(-1.0, 1e20, &fix), -1.0, "m <= 0 still destroys the body");
    }
}
