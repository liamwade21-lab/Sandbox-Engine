//! The tidal formulas of `DOTS/Equations.cs` and `OrbitalElementsUtils.cs` (tidal §5.2, §5.8, §5.9), as US writes them:
//! the `(double)` f32 constants are kept exactly (tidal §5, "Constants that look odd").

use glam::{DMat3, DVec3};

use crate::usim::config::math_max;
use crate::usim::maths::{
    clamp3, cmax, cmin, cross_product_matrix, diagonal_matrix, div, eigen_decomposition, frobenius_norm, inverse, lerp,
    max_norm, mul, sphere_volume, trace, transpose,
};

/// `SteadyStateDeformation`'s default iteration count (stabilize and the database, §5.7); the per-frame call uses 10.
pub(crate) const STEADY_STATE_ITERATIONS: i32 = 50;

/// `maxDeformation`, the default of `SteadyStateDeformation` and the eigenvalue clamp's half-width (§5.2, §5.5).
pub(crate) const MAX_DEFORMATION: f64 = 0.5;

/// tidal §5.2: `CohesionThreshold(cohesion, M, R)` = `cohesion R / M` (1/s²).
pub(crate) fn cohesion_threshold(cohesion: f64, mass: f64, radius: f64) -> f64 {
    cohesion * radius / mass
}

/// tidal §5.2: `SelfGravityFunction(F)` = `1 + (3 ‖F - I‖_F)⁴`.
pub(crate) fn self_gravity_function(deformation: &DMat3) -> f64 {
    let n = frobenius_norm(&(*deformation - DMat3::IDENTITY));
    1.0 + (3.0 * n).powf(4.0)
}

/// tidal §5.4, frag §5.4: `Gravity.FreeFallTime(density, G)` = `sqrt((double)(3f π) / (32 G ρ))`.
pub(crate) fn free_fall_time(density: f64, g: f64) -> f64 {
    (9.42477798461914 / (32.0 * g * density)).sqrt()
}

/// tidal §5.2: `CentrifugalForceTensor(ω)` = `-[ω]× [ω]×`.
pub(crate) fn centrifugal_force_tensor(spin: DVec3) -> DMat3 {
    let w = cross_product_matrix(spin);
    -mul(&w, &w)
}

/// tidal §5.2: `ConstrainDeformation(F, maxDeformation)`: eigenvalues outside `1 ± max` are clamped (a huge matrix is
/// scaled down first); otherwise `F` is returned unchanged (not re-symmetrised).
pub(crate) fn constrain_deformation(deformation: &DMat3, max_deformation: f64) -> DMat3 {
    let mut f = *deformation;
    let n = max_norm(&f);
    if n > 1000000.0 {
        f = div(&f, n);
    }
    let (q, d) = eigen_decomposition(&f);
    let hi = 1.0 + max_deformation;
    let lo = 1.0 - max_deformation;
    if cmax(d) > hi || cmin(d) < lo {
        // `math.clamp(D, new float3(lo), new float3(hi))`: the bounds pass through f32 (0.5 and 1.5 are exact).
        let d = clamp3(d, lo as f32 as f64, hi as f32 as f64);
        return mul(&mul(&transpose(&q), &diagonal_matrix(d)), &q);
    }
    f
}

/// tidal §5.2: `SteadyStateDeformation(force, cohesion, M, R, ρ, G, iterations, maxDeformation)`: the hydrostatic
/// shape under `force` (body frame), the identity when cohesion holds the shape.
#[allow(clippy::too_many_arguments)]
pub(crate) fn steady_state_deformation(
    force: &DMat3,
    cohesion: f64,
    mass: f64,
    radius: f64,
    density: f64,
    g: f64,
    iterations: i32,
    max_deformation: f64,
) -> DMat3 {
    if cohesion_threshold(cohesion, mass, radius) > max_norm(force) {
        return DMat3::IDENTITY;
    }
    let c = 1.3333333730697632 * (3.1415927410125732 * density * g);
    let mut s = 1.0;
    let mut x = DMat3::IDENTITY;
    for _ in 0..iterations {
        let candidate = inverse(&x) * s + div(force, self_gravity_function(&x) * c);
        x = lerp(&constrain_deformation(&candidate, max_deformation), &x, 0.5);
        s *= 1.0 / math_max(trace(&x) / 3.0, 0.009999999776482582);
    }
    x
}

/// tidal §5.7: the spin-only steady shape `SteadyStateDeformation(-[ω]×², cohesion, M, R, ρ, G)` (50 iterations), which
/// stabilize and the catalog paths set (`DatabaseToBody.cs:325, 639, 841, 1002`).
pub(crate) fn spin_only_steady_state(spin: DVec3, cohesion: f64, mass: f64, radius: f64, density: f64, g: f64) -> DMat3 {
    let force = centrifugal_force_tensor(spin);
    steady_state_deformation(&force, cohesion, mass, radius, density, g, STEADY_STATE_ITERATIONS, MAX_DEFORMATION)
}

/// tidal §5.8: `OrbitalElementsUtils.OrbitalPeriod(a, M_parent, m, G)` = `2π sqrt(|a³| / (G (M + m)))`, 0 for `a <= 0`.
pub(crate) fn orbital_period(sma: f64, parent_mass: f64, child_mass: f64, g: f64) -> f64 {
    if sma > 0.0 {
        return std::f64::consts::PI * 2.0 * (sma.powf(3.0).abs() / (g * (parent_mass + child_mass))).sqrt();
    }
    0.0
}

/// tidal §5.8: `Gravity.TidalLockingRate(distance, radius, density, n, attractorMass, G)` (`DOTS/Equations.cs:122-130`):
/// a Love number with a fixed rigidity of 3e10 Pa.
// quirk kept (port guide §6.2): the "relative angular velocity" is the mean motion n, not |ω - n|.
pub(crate) fn tidal_locking_rate(distance: f64, radius: f64, density: f64, relative_angular_velocity: f64, attractor_mass: f64, g: f64) -> f64 {
    let num = 1.0;
    let rigidity = 30000000000.0;
    let m = sphere_volume(radius) * density;
    let surface_gravity = g * m / radius.powf(2.0);
    let k2 = 1.5 / (1.0 + 19.0 * rigidity / (2.0 * density * surface_gravity * radius));
    // `Sphere.MomentOfInertia(radius, m)` = `0.4 m r²`.
    let moment_of_inertia = 0.4 * m * radius * radius;
    3.0 * g * attractor_mass.powf(2.0) * k2 * radius.powf(5.0)
        / (relative_angular_velocity.abs() * distance.powf(6.0) * moment_of_inertia * num)
}

/// tidal §5.9: `Gravity.TidalHeating(distance, parentMass, radius, e, period, G)` (`DOTS/Equations.cs:132-137`).
pub(crate) fn tidal_heating(distance: f64, parent_mass: f64, radius: f64, eccentricity: f64, orbital_period: f64, g: f64) -> f64 {
    let num = 0.11;
    let n = 6.2831854820251465 / orbital_period;
    11.5 * num * g * parent_mass.powf(2.0) * radius.powf(5.0) * n * eccentricity.powf(2.0) / distance.powf(6.0)
}

