//! Mass from the buckets and gas thickness (mat §5.7), and the radius from density (mat §5.5).

use super::guard::guard_mass;
use super::{bucket_mass_sum, material, set_new_radius, EosType, INV_NUM_LAYERS};
use crate::usim::body::{Body, Tags};
use crate::usim::quirks::Quirks;

/// mat §5.5: `Equations.Sphere.Radius(m, ρ) = (m / (4.1887902047863905 ρ))^(1/3)`.
pub(crate) fn sphere_radius(mass: f64, density: f64) -> f64 {
    (mass / (4.1887902047863905 * density)).powf(1.0 / 3.0)
}

/// mat §5.7: `Equations.Sphere.RadiusFromVolume(V) = (3 V / (4π))^0.33333333333`.
pub(crate) fn radius_from_volume(volume: f64) -> f64 {
    (3.0 * volume * (1.0 / (4.0 * std::f64::consts::PI))).powf(0.33333333333)
}

/// mat §5.7: `MassFromCompositionJob` (bodies with buckets, not `GalaxyBlackHole`): a non-empty buffer sets
/// `Mass = Σ buckets`. Returns whether the body gets `DestroyEntity { MassLoss }` (the sum is ≤ 0).
// quirk kept (port guide §6.1): a merge's or an edit's `Mass.value` is overwritten here by the bucket sum.
pub(crate) fn mass_from_composition(b: &mut Body, quirks: &Quirks) -> bool {
    if b.tags.contains(Tags::GALAXY_BLACK_HOLE) || b.material_buckets.is_empty() {
        return false;
    }
    let sum = bucket_mass_sum(&b.material_buckets);
    b.mass.value = guard_mass(sum, b.mass.value, quirks);
    b.mass.value <= 0.0
}

/// mat §5.5: `RadiusFromDensityJob.ComputeSignature`: a hash of the bits of `(M, ρ)`.
pub(crate) fn density_signature(mass: f64, density: f64) -> f64 {
    let m = mass.to_bits();
    let d = (density.to_bits() as i64).wrapping_mul(-7046029254386353131) as u64;
    f64::from_bits(((m ^ d) & 0x7FEFFFFFFFFFFFFF) | 1)
}

/// mat §5.5: `RadiusFromDensityJob.Execute` (bodies without `SimulateRadius` that have a `MassRadiusDensityTarget`,
/// enabled or not): when `(M, ρ)` changed, ease to `(M / (4/3 π ρ))^(1/3)` and rescale the profile.
pub(crate) fn radius_from_density(b: &mut Body) {
    if b.tags.contains(Tags::SIMULATE_RADIUS) {
        return;
    }
    let Some(target) = b.mass_radius_density_target.as_mut() else { return };
    let sig = density_signature(b.mass.value, b.density.value);
    if b.composition.density_signature == sig {
        return;
    }
    b.composition.density_signature = sig;
    let new_radius = sphere_radius(b.mass.value, b.density.value);
    set_new_radius(b.radius.value, new_radius, target);
    // `RescaleProfile`.
    let Some(top) = b.profile_points.last().map(|p| p.radius) else { return };
    if top <= 0.0 || new_radius <= 0.0 {
        return;
    }
    let s = new_radius / top;
    if !((s - 1.0).abs() < 1E-12) {
        for p in &mut b.profile_points {
            p.radius *= s;
        }
        b.composition.moment_of_inertia *= s * s;
    }
}

/// mat §5.7: `GasThicknessJob`: the radius of a sphere of the polytropic (H, He) buckets of at least
/// `InvNumLayers × M` at their (f32) liquid reference density.
pub(crate) fn gas_thickness(b: &mut Body) {
    let mut volume = 0.0;
    for bucket in &b.material_buckets {
        let Some(m) = material(bucket.material_id) else { continue };
        let polytropic = m.params.eos_type == EosType::Polytropic as i32;
        let big_enough = bucket.mass >= INV_NUM_LAYERS * b.mass.value;
        volume += if polytropic && big_enough { bucket.mass / m.params.reference_density_liquid as f64 } else { 0.0 };
    }
    b.composition.gas_thickness = radius_from_volume(volume);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::body::BodyKind;
    use crate::usim::materials::{MaterialBucket, ProfilePoint, HELIUM, HYDROGEN, IRON, SILICATE};

    fn rel(a: f64, b: f64) -> f64 {
        ((a - b) / b).abs()
    }

    #[test]
    fn mass_is_the_bucket_sum() {
        // mat §5.7: Mass = Σ buckets; an empty buffer leaves it; a sum ≤ 0 destroys the body (KillReason.MassLoss).
        let q = Quirks::universe_sandbox();
        let mut b = Body::new(BodyKind::Celestial);
        b.mass.value = 7.0;
        assert!(!mass_from_composition(&mut b, &q));
        assert_eq!(b.mass.value, 7.0, "an empty buffer leaves the mass alone");
        b.material_buckets = vec![
            MaterialBucket { material_id: IRON, mass: 1.5e24, ..Default::default() },
            MaterialBucket { material_id: SILICATE, mass: 4.5e24, ..Default::default() },
        ];
        assert!(!mass_from_composition(&mut b, &q));
        assert_eq!(b.mass.value, 1.5e24 + 4.5e24);
        b.tags.insert(Tags::GALAXY_BLACK_HOLE);
        b.material_buckets[0].mass = 0.0;
        assert!(!mass_from_composition(&mut b, &q), "a galaxy black hole is skipped");
        b.tags.remove(Tags::GALAXY_BLACK_HOLE);
        b.material_buckets[1].mass = 0.0;
        assert!(mass_from_composition(&mut b, &q));
        assert_eq!(b.mass.value, 0.0);
    }

    #[test]
    fn mass_guard_t1_3() {
        // FR T1.3: a NaN bucket sum is written as is by US; with the guard the last mass stays.
        let mut b = Body::new(BodyKind::Celestial);
        b.mass.value = 6e24;
        b.material_buckets = vec![MaterialBucket { material_id: IRON, mass: f64::NAN, ..Default::default() }];
        let fix = Quirks { t1_3_radius_density_guard: true, ..Quirks::universe_sandbox() };
        assert!(!mass_from_composition(&mut b, &fix));
        assert_eq!(b.mass.value, 6e24);
        assert!(!mass_from_composition(&mut b, &Quirks::universe_sandbox()));
        assert!(b.mass.value.is_nan());
    }

    #[test]
    fn radius_from_density_eases_once_per_change() {
        // mat §5.5: Earth's mass at its mean density gives back its radius: (M / (4.18879 ρ))^(1/3) with
        // ρ = M / (4.1887902047863905 R³) is R to the last bits.
        let mut b = Body::new(BodyKind::Celestial);
        b.mass.value = 5.97219e24;
        b.radius.value = 6.0e6;
        b.density.value = 5.97219e24 / (4.1887902047863905 * 6371010.0f64.powf(3.0));
        b.profile_points = vec![ProfilePoint::default(), ProfilePoint { radius: 3.0e6, ..Default::default() }];
        b.composition.moment_of_inertia = 1.0;
        radius_from_density(&mut b);
        let t = b.mass_radius_density_target.unwrap();
        assert!(t.enabled && t.radius_active);
        assert_eq!(t.radius_start, 6.0e6);
        assert!(rel(t.radius_goal, 6371010.0) < 1e-14, "{}", t.radius_goal);
        let s = t.radius_goal / 3.0e6;
        assert_eq!(b.profile_points[1].radius, 3.0e6 * s, "the profile is rescaled to the new radius");
        assert_eq!(b.composition.moment_of_inertia, s * s);
        // Same (M, ρ): the signature matches, nothing happens.
        b.mass_radius_density_target.as_mut().unwrap().radius_active = false;
        radius_from_density(&mut b);
        assert!(!b.mass_radius_density_target.unwrap().radius_active);
        // SimulateRadius bodies are left to the hydrostatic job.
        b.density.value *= 2.0;
        b.tags.insert(Tags::SIMULATE_RADIUS);
        radius_from_density(&mut b);
        assert!(!b.mass_radius_density_target.unwrap().radius_active);
    }

    #[test]
    fn signature_bits() {
        // mat §5.5: ((bits(M) ^ bits(ρ) × -7046029254386353131) & 0x7FEFFFFFFFFFFFFF) | 1; odd and finite.
        let s = density_signature(1.0, 1.0);
        let expected = (1.0f64.to_bits() ^ (1.0f64.to_bits() as i64).wrapping_mul(-7046029254386353131) as u64)
            & 0x7FEFFFFFFFFFFFFF
            | 1;
        assert_eq!(s.to_bits(), expected);
        assert!(s.is_finite());
        assert_ne!(density_signature(1.0, 2.0), s);
    }

    #[test]
    fn gas_thickness_counts_heavy_polytropic_buckets() {
        // mat §5.7: V = Σ m / (f32) referenceDensityLiquid over H and He buckets ≥ (double)0.01f × M.
        let mut b = Body::new(BodyKind::Celestial);
        b.mass.value = 1.9e27;
        b.material_buckets = vec![
            MaterialBucket { material_id: HYDROGEN, mass: 1.5e27, ..Default::default() },
            MaterialBucket { material_id: HELIUM, mass: 1.0e25, ..Default::default() },
            MaterialBucket { material_id: SILICATE, mass: 3.9e26, ..Default::default() },
        ];
        gas_thickness(&mut b);
        let v = 1.5e27 / 68.67284998f32 as f64;
        assert_eq!(
            b.composition.gas_thickness,
            radius_from_volume(v),
            "He is under 1 % and silicate is not polytropic"
        );
        assert!(b.composition.gas_thickness > 1e6);
    }
}
