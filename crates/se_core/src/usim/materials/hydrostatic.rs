//! The hydrostatic radius (mat §5.4): `RadiusFromCompositionJob`, the 100-layer model, and `DetermineCelestialType`.

use super::eos::{compute_density, EosMemo};
use super::phases::evaluate_phase_diagram;
use super::{
    cs_compare, material, math_clamp, set_new_radius, CelestialType, EosType, Material, MaterialBucket, PhaseEnum,
    ProfilePoint, FOUR_PI_F, NUM_LAYERS,
};
use crate::usim::body::{Body, Tags};
use crate::usim::config::{math_max, G_LITERAL};

/// `HydrostaticsModel.NumIters` and `MinIters` (mat §5.4, §6).
const NUM_ITERS: usize = 50;
const MIN_ITERS: usize = 10;

/// mat §5.4: `EntityUtil.DetermineCelestialType(M, R, gasLayerHeight, G)` (`EntityUtil.cs:83`).
pub(crate) fn determine_celestial_type(mass: f64, radius: f64, gas_layer_height: f64, g: f64) -> CelestialType {
    // `IsWithinSchwarzschildRadius`: `CalcSchwarzschildRadius(M, G) * 1.0001 >= R`.
    if 2.0 * g * mass / 89875517873681760.0 * 1.0001 >= radius {
        return CelestialType::BlackHole;
    }
    if mass >= 1.4898358999999998E+29 {
        return CelestialType::Star;
    }
    if mass >= 2.46818E+28 {
        return CelestialType::GasGiant;
    }
    if mass < 3.4E+20 {
        return CelestialType::Planetoid;
    }
    // `OpticalDepthOfGasAtmosphere(gas) = saturate(gas / 1e6)`.
    if math_clamp(gas_layer_height / 1000000.0, 0.0, 1.0) == 1.0 || mass > 1.8986E+28 {
        return CelestialType::GasGiant;
    }
    CelestialType::TerrestrialPlanet
}

/// One `SortedBucket` of the job: a bucket heavy enough to get layers.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SortedBucket {
    pub bucket_index: usize,
    pub material: &'static Material,
}

/// The solver's state after the iterations (the job's scratch profiles), centre first.
#[derive(Clone, Debug)]
pub(crate) struct LayerModel {
    pub radius: [f64; NUM_LAYERS],
    pub pressure: [f64; NUM_LAYERS],
    pub temperature: [f64; NUM_LAYERS],
    pub density: [f64; NUM_LAYERS],
    pub phase: [PhaseEnum; NUM_LAYERS],
    /// Per layer: its index into `sorted`.
    pub layer: [usize; NUM_LAYERS],
    pub sorted: Vec<SortedBucket>,
    /// The mass of one layer.
    pub dm: f64,
    /// The iteration the loop stopped at.
    pub iterations: usize,
}

impl LayerModel {
    fn material(&self, layer: usize) -> &'static Material {
        self.sorted[self.layer[layer]].material
    }

    /// mat §5.4 `IntegrateRadius`.
    fn integrate_radius(&mut self) {
        let mut r = 0.0;
        for i in 0..NUM_LAYERS {
            let rho = self.density[i];
            r = if r != 0.0 {
                r + 1.0 / (FOUR_PI_F * r * r * rho) * self.dm
            } else {
                (3.0 * self.dm / (FOUR_PI_F * rho)).powf(0.3333333333333)
            };
            self.radius[i] = r;
        }
    }

    /// mat §5.4 `IntegratePressure`, with the literal G (`CompositionSystem.cs:1044`).
    // quirk kept (port guide §6.1): the top layer's pressure is its own shell weight, not 0.
    fn integrate_pressure(&mut self) {
        let mut p = 0.0;
        for i in (0..NUM_LAYERS).rev() {
            let m = self.dm * i as f64;
            p += G_LITERAL * m / (FOUR_PI_F * self.radius[i].powf(4.0)) * self.dm;
            self.pressure[i] = p;
        }
    }

    /// mat §5.4 `IntegrateTemperature`: the adiabat from the core, capped at `sqrt(P/P0) Tc`.
    fn integrate_temperature(&mut self, core_temperature: f64) {
        let mut t = core_temperature;
        self.temperature[0] = t;
        for i in 1..NUM_LAYERS {
            let m = &self.material(i).extended;
            let rho = self.density[i];
            // `DensityDependentExpansivity`.
            let alpha = (m.expansivity + 2.12E-08 * (t - 300.0)) * (m.reference_density_liquid / rho).powf(6.0);
            let dr = self.radius[i] - self.radius[i - 1];
            let a = alpha * t / (rho * m.specific_heat_capacity);
            let dpdr = (self.pressure[i] - self.pressure[i - 1]) / dr;
            let dtdr = a * dpdr;
            t += dtdr * dr;
            let upper = (self.pressure[i] / self.pressure[0]).powf(0.5) * core_temperature;
            t = math_clamp(t, 0.0, upper);
            self.temperature[i] = t;
        }
    }

    /// mat §5.4 `CorrectPhases`.
    fn correct_phases(&mut self) {
        for i in 0..NUM_LAYERS {
            self.phase[i] = evaluate_phase_diagram(self.pressure[i], self.temperature[i], &self.material(i).params);
        }
    }

    /// mat §5.4 `CorrectDensities` then `CopyDensities`: new densities (damped after iteration 25), layers re-sorted
    /// by density, descending, with their material.
    fn correct_densities(&mut self, iteration: usize, memo: &mut EosMemo) {
        let mut new = [(0.0, 0usize); NUM_LAYERS];
        for i in 0..NUM_LAYERS {
            let w = (iteration as i32 - (NUM_ITERS / 2) as i32) as f64 / NUM_ITERS as f64;
            let m = &self.material(i).extended;
            let mut d = compute_density(memo, self.pressure[i], self.temperature[i], self.phase[i], m);
            if i > 0 {
                d = math_max(d, 0.05 * self.density[i - 1]);
            }
            if w > 0.0 {
                d = super::math_lerp(d, self.density[i], w);
            }
            new[i] = (d, self.layer[i]);
        }
        // `NativeSlice.Sort` with `other.Density.CompareTo(Density)`. Unity's sort is unstable; this one is stable,
        // which differs only for layers of different materials with exactly equal densities (mat §9 question 4).
        new.sort_by(|a, b| cs_compare(b.0, a.0));
        for i in 0..NUM_LAYERS {
            self.density[i] = new[i].0;
            self.layer[i] = new[i].1;
        }
    }
}

/// mat §5.4: the layers and the fixed-point loop of `RadiusFromCompositionJob`, for buckets of a body of `mass` (the
/// body's current `Mass.value`) at `core_temperature` (`Temperature.Core`, widened). `None` when no bucket reaches
/// `mass / 100`. Ids of no material (impossible: every bucket holds one of the 13) are left out, where the C# would
/// fault.
pub(crate) fn layer_model(buckets: &[MaterialBucket], mass: f64, core_temperature: f64) -> Option<LayerModel> {
    layer_model_with(buckets, mass / NUM_LAYERS as f64, None, core_temperature)
}

/// mat §5.4, BC §5.2: the layers and the fixed point, with what US's two copies of the model differ in. A bucket below
/// `cutoff` gets no layers. The shell mass of the integration is `job_mass / 100`, or, with `None`, the kept buckets'
/// total / 100, the same mass the layers are assigned by. The per-frame job (`RadiusFromCompositionJob`) is
/// `layer_model`; the managed `HydrostaticsModel` (`CreateLayers`, `ComputeRadiusJob`) passes its interior masses,
/// `(double)0.01f × TotalInteriorMass` and `Some(TotalInteriorMass)`, so its shells hold the dropped depots' mass too.
pub(crate) fn layer_model_with(
    buckets: &[MaterialBucket],
    cutoff: f64,
    job_mass: Option<f64>,
    core_temperature: f64,
) -> Option<LayerModel> {
    let mut total = 0.0;
    let mut sorted = Vec::new();
    for (j, b) in buckets.iter().enumerate() {
        if b.mass < cutoff {
            continue;
        }
        let Some(m) = material(b.material_id) else { continue };
        total += b.mass;
        sorted.push(SortedBucket { bucket_index: j, material: m });
    }
    if sorted.is_empty() {
        return None;
    }
    let assign_dm = total / NUM_LAYERS as f64;
    let dm = match job_mass {
        Some(m) => m / NUM_LAYERS as f64,
        None => assign_dm,
    };
    // `SortedBucket.CompareTo`: ReferenceDensitySolid descending (the 13 values all differ, so no ties).
    sorted.sort_by(|a, b| {
        cs_compare(b.material.extended.reference_density_solid, a.material.extended.reference_density_solid)
    });
    let mut model = LayerModel {
        radius: [0.0; NUM_LAYERS],
        pressure: [0.0; NUM_LAYERS],
        temperature: [0.0; NUM_LAYERS],
        density: [0.0; NUM_LAYERS],
        phase: [PhaseEnum::None; NUM_LAYERS],
        layer: [0; NUM_LAYERS],
        sorted,
        dm,
        iterations: 0,
    };
    let mut acc = 0.0;
    let mut k = 0;
    for l in 0..NUM_LAYERS {
        model.layer[l] = k;
        let bucket_mass = buckets[model.sorted[k].bucket_index].mass;
        acc += assign_dm;
        if acc > bucket_mass {
            acc -= bucket_mass;
            // The 100th layer may step past the last bucket; no later layer reads it.
            k = (k + 1).min(model.sorted.len() - 1);
        }
    }
    for l in 0..NUM_LAYERS {
        let m = model.material(l).extended;
        model.density[l] = m.reference_density_solid;
        model.phase[l] = if m.eos == EosType::Polytropic { PhaseEnum::Liquid } else { PhaseEnum::Solid };
    }
    let mut last = 0.0;
    let mut memo = EosMemo::default();
    for it in 0..NUM_ITERS {
        model.iterations = it;
        model.integrate_radius();
        model.integrate_pressure();
        model.integrate_temperature(core_temperature);
        model.correct_phases();
        model.correct_densities(it, &mut memo);
        if it >= MIN_ITERS {
            let r = model.radius[NUM_LAYERS - 1];
            if (r - last).abs() < 0.01 * r {
                break;
            }
            last = r;
        }
    }
    Some(model)
}

/// mat §5.4: `Shell.MomentOfInertia(ri, ro, m) = 0.4 m (ro⁵ - ri⁵) / (ro³ - ri³)`.
pub(crate) fn shell_moment_of_inertia(inner: f64, outer: f64, mass: f64) -> f64 {
    0.4 * mass * (outer.powf(5.0) - inner.powf(5.0)) / (outer.powf(3.0) - inner.powf(3.0))
}

/// mat §5.4: the bucket signature `sig = M; sig = sig * 1000003 + id * 31 + mass` per bucket.
pub(crate) fn profile_signature(mass: f64, buckets: &[MaterialBucket]) -> f64 {
    let mut sig = mass;
    for b in buckets {
        sig = sig * 1000003.0 + b.material_id as f64 * 31.0 + b.mass;
    }
    sig
}

/// mat §5.4: `RadiusFromCompositionJob.Execute` for one body. Runs for bodies with a `ProfilePoint` buffer (not
/// fragments, not `Expansivity` bodies), a `Temperature` and a `MassRadiusDensityTarget` (enabled or not).
pub(crate) fn radius_from_composition(b: &mut Body, g: f64) {
    if b.fragment_info.is_some() || b.expansivity.is_some() {
        return;
    }
    let Some(temperature) = b.temperature else { return };
    let Some(target) = b.mass_radius_density_target.as_mut() else { return };
    let composition = &mut b.composition;
    let mass = b.mass.value;
    let radius = b.radius.value;
    let ty = determine_celestial_type(mass, radius, composition.gas_thickness, g);
    if !matches!(ty, CelestialType::TerrestrialPlanet | CelestialType::Planetoid | CelestialType::GasGiant) {
        b.profile_points.clear();
        return;
    }
    let sig = profile_signature(mass, &b.material_buckets);
    if !b.profile_points.is_empty() && composition.profile_signature == sig {
        return;
    }
    composition.profile_signature = sig;
    let Some(model) = layer_model(&b.material_buckets, mass, temperature.core as f64) else {
        b.profile_points.clear();
        return;
    };
    let buckets = &mut b.material_buckets;
    for bucket in buckets.iter_mut() {
        bucket.interior_phases = glam::Vec4::ZERO;
    }
    let profile = &mut b.profile_points;
    profile.clear();
    profile.push(ProfilePoint {
        radius: 0.0,
        mass: 0.0,
        pressure: model.pressure[0],
        density: model.density[0],
        temperature: model.temperature[0],
        material_id: buckets[model.sorted[model.layer[0]].bucket_index].material_id,
        phase: model.phase[0],
    });
    let simulate = b.tags.contains(Tags::SIMULATE_RADIUS);
    let mut f = 1.0;
    if !simulate || b.tags.contains(Tags::DETERMINE_TUNING_FACTOR) {
        if radius > 0.0 && model.radius[NUM_LAYERS - 1] > 0.0 {
            f = radius / model.radius[NUM_LAYERS - 1];
        }
        if simulate {
            composition.tuning_factor = f;
        }
    } else if composition.tuning_factor > 0.0 {
        f = composition.tuning_factor;
    }
    let dm = model.dm;
    let mut r_prev = 0.0;
    let mut inertia = 0.0;
    let mut m_acc = 0.0;
    for l in 0..NUM_LAYERS {
        let bucket = &mut buckets[model.sorted[model.layer[l]].bucket_index];
        m_acc += dm;
        match model.phase[l] {
            PhaseEnum::Solid => {
                bucket.interior_phases.x = clamp01(bucket.interior_phases.x + (dm / bucket.mass) as f32);
            }
            PhaseEnum::Liquid => {
                bucket.interior_phases.y = clamp01(bucket.interior_phases.y + (dm / bucket.mass) as f32);
            }
            _ => {}
        }
        let last = l == NUM_LAYERS - 1;
        if last
            || model.phase[l] != model.phase[l + 1]
            || model.layer[l] != model.layer[l + 1]
            || composition.detailed_profile
        {
            profile.push(ProfilePoint {
                radius: model.radius[l] * f,
                mass: m_acc,
                pressure: model.pressure[l],
                density: model.density[l],
                temperature: if last { temperature.surface as f64 } else { model.temperature[l] },
                material_id: bucket.material_id,
                phase: model.phase[l],
            });
            m_acc = 0.0;
        }
        let r = model.radius[l] * f;
        if r_prev < r {
            inertia += shell_moment_of_inertia(r_prev, r, dm);
        }
        r_prev = r;
    }
    if simulate {
        let goal = profile[profile.len() - 1].radius;
        set_new_radius(radius, goal, target);
    }
    composition.moment_of_inertia = inertia;
}

/// `MathS.Clamp01(float)`: NaN passes through.
fn clamp01(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else if v > 1.0 {
        1.0
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::body::BodyKind;
    use crate::usim::materials::{IRON, SILICATE};

    const M_EARTH: f64 = 5.97219E+24;
    const R_EARTH: f64 = 6371010.0;

    fn earth_buckets() -> Vec<MaterialBucket> {
        vec![
            MaterialBucket { material_id: IRON, mass: 0.325 * M_EARTH, ..Default::default() },
            MaterialBucket { material_id: SILICATE, mass: 0.675 * M_EARTH, ..Default::default() },
        ]
    }

    /// mat §8's core temperature: `CoreTemperature(6371010, M / (4/3 π R³))`, as `tools/t08_hydrostatic_example.py`.
    fn earth_core_temperature() -> f64 {
        let rho = M_EARTH / (4.0 / 3.0 * std::f64::consts::PI * R_EARTH.powf(3.0));
        5700.0 * (R_EARTH * 0.001 / 6378.0).powf(0.91) * (rho / 5513.0).powf(0.65)
    }

    fn rel(a: f64, b: f64) -> f64 {
        ((a - b) / b).abs()
    }

    #[test]
    fn earth_worked_example() {
        // mat §8 and port guide §4 step 6. Full digits from `tools/t08_hydrostatic_example.py` (plain f64, the spec's
        // inputs; printed with repr): it stops at 11, R[99] = 6253487.358563676 m, P0 = 377884800271.98645 Pa,
        // rho0 = 16034.354639695594 kg/m³, T[99] = 324.39952075035865 K, TuningFactor = 1.0187931364849385.
        let tc = earth_core_temperature();
        assert!(rel(tc, 5694.589042381273) < 1e-15, "{tc}");
        let m = layer_model(&earth_buckets(), M_EARTH, tc).unwrap();
        assert_eq!(m.iterations, 11);
        let r99 = m.radius[NUM_LAYERS - 1];
        assert!(rel(r99, 6253487.358563676) < 1e-12, "{r99}");
        assert!(rel(m.pressure[0], 377884800271.98645) < 1e-12, "{}", m.pressure[0]);
        assert!(rel(m.density[0], 16034.354639695594) < 1e-12, "{}", m.density[0]);
        assert!(rel(m.temperature[NUM_LAYERS - 1], 324.39952075035865) < 1e-12);
        assert!(rel(m.density[NUM_LAYERS - 1], 3725.9819821667006) < 1e-15, "the silicate floor");
        assert!(rel(R_EARTH / r99, 1.0187931364849385) < 1e-12);
        assert!(rel(m.pressure[NUM_LAYERS - 1], 1226295275.9280207) < 1e-12, "the top shell's own weight");
        // Iron gets layers 0-32 (32.5 layers' worth), Silicate 33-99; iron layers 18-32 are liquid.
        for l in 0..NUM_LAYERS {
            let id = m.sorted[m.layer[l]].material.id;
            assert_eq!(id, if l <= 32 { IRON } else { SILICATE }, "layer {l}");
            let liquid = (18..=32).contains(&l);
            assert_eq!(m.phase[l], if liquid { PhaseEnum::Liquid } else { PhaseEnum::Solid }, "layer {l}");
        }
        assert!(rel(m.temperature[18], 4579.705237185481) < 1e-12);
        assert!(rel(m.temperature[32], 3660.635833977979) < 1e-12);
    }

    fn earth_body() -> Body {
        let mut b = Body::new(BodyKind::Celestial);
        b.tags.insert(Tags::SIMULATE_RADIUS | Tags::DETERMINE_TUNING_FACTOR);
        b.material_buckets = earth_buckets();
        b.mass.value = M_EARTH;
        b.radius.value = R_EARTH;
        let t = b.temperature.as_mut().unwrap();
        t.core = earth_core_temperature() as f32;
        t.surface = 288.0;
        b
    }

    #[test]
    fn job_sets_tuning_factor_profile_and_goal() {
        // mat §5.4 and §8: a catalog Earth loaded with its real radius gets TuningFactor = 6371010 / R[99] = 1.01879
        // (f32 core temperature here, as `Temperature.Core` is: 1e-6 against the f64 oracle).
        let mut b = earth_body();
        radius_from_composition(&mut b, G_LITERAL);
        assert!(rel(b.composition.tuning_factor, 1.0187931364849385) < 1e-6);
        let t = b.mass_radius_density_target.unwrap();
        assert!(t.enabled && t.radius_active && t.radius_time == 0.0);
        assert_eq!(t.radius_start, R_EARTH);
        assert!(rel(t.radius_goal, R_EARTH) < 1e-15, "R[99] * (R / R[99])");
        // Profile: centre, then one point per run of (phase, material): solid iron, liquid iron, silicate.
        let p = &b.profile_points;
        assert_eq!(p.len(), 4);
        assert_eq!((p[0].radius, p[0].mass), (0.0, 0.0));
        assert_eq!((p[1].material_id, p[1].phase), (IRON, PhaseEnum::Solid));
        assert_eq!((p[2].material_id, p[2].phase), (IRON, PhaseEnum::Liquid));
        assert_eq!((p[3].material_id, p[3].phase, p[3].temperature), (SILICATE, PhaseEnum::Solid, 288.0));
        let dm = 0.01 * M_EARTH;
        assert!(rel(p[1].mass, 18.0 * dm) < 1e-12 && rel(p[2].mass, 15.0 * dm) < 1e-12);
        // Interior phases: 18 solid and 15 liquid iron layers of the 32.5-layer bucket; 67 solid silicate layers of 67.5.
        let fe = b.material_buckets[0].interior_phases;
        assert!((fe.x - 18.0 / 32.5).abs() < 1e-6 && (fe.y - 15.0 / 32.5).abs() < 1e-6 && fe.z == 0.0);
        assert!((b.material_buckets[1].interior_phases.x - 67.0 / 67.5).abs() < 1e-5);
        assert!(
            b.composition.moment_of_inertia > 0.0
                && b.composition.moment_of_inertia < 0.4 * M_EARTH * R_EARTH * R_EARTH
        );
        // Same buckets and mass: the signature matches and nothing is redone.
        b.mass_radius_density_target.as_mut().unwrap().radius_active = false;
        b.tags.remove(Tags::DETERMINE_TUNING_FACTOR);
        radius_from_composition(&mut b, G_LITERAL);
        assert!(!b.mass_radius_density_target.unwrap().radius_active);
    }

    #[test]
    fn losing_mass_keeps_the_tuning_factor() {
        // mat §8: with 10 % of the mass removed proportionally, the goal is the new model radius × 1.01879.
        let mut b = earth_body();
        radius_from_composition(&mut b, G_LITERAL);
        let tf = b.composition.tuning_factor;
        b.tags.remove(Tags::DETERMINE_TUNING_FACTOR);
        for bucket in &mut b.material_buckets {
            bucket.mass *= 0.9;
        }
        radius_from_composition(&mut b, G_LITERAL);
        assert_eq!(b.composition.tuning_factor, tf);
        let core = b.temperature.unwrap().core as f64;
        // The layer threshold reads the old `Mass.value` (mat §4 item 4); both buckets still pass it.
        let model = layer_model(&b.material_buckets, M_EARTH, core).unwrap();
        let goal = b.mass_radius_density_target.unwrap().radius_goal;
        assert_eq!(goal, model.radius[NUM_LAYERS - 1] * tf);
        assert!(goal < R_EARTH);
    }

    #[test]
    fn celestial_types() {
        // mat §5.4 `DetermineCelestialType` thresholds.
        let g = G_LITERAL;
        assert_eq!(determine_celestial_type(M_EARTH, R_EARTH, 0.0, g), CelestialType::TerrestrialPlanet);
        assert_eq!(determine_celestial_type(1e20, 1e5, 0.0, g), CelestialType::Planetoid);
        assert_eq!(determine_celestial_type(1.9e27, 7e7, 0.0, g), CelestialType::TerrestrialPlanet);
        assert_eq!(determine_celestial_type(1.9e27, 7e7, 1e6, g), CelestialType::GasGiant);
        assert_eq!(determine_celestial_type(1.9e28, 7e7, 0.0, g), CelestialType::GasGiant);
        assert_eq!(determine_celestial_type(2e30, 7e8, 0.0, g), CelestialType::Star);
        assert_eq!(determine_celestial_type(2e30, 1e3, 0.0, g), CelestialType::BlackHole);
    }

    #[test]
    fn managed_model_keeps_dropped_depots_in_its_shells() {
        // BC §5.2, `HydrostaticsModel.cs:532-589, 700-711`: 1e23 kg of 0.5 % iron and 99.5 % silicate, both all
        // interior (neither has grids). The 1 % cutoff drops the iron, but the managed job's shells hold
        // TotalInteriorMass / 100, the per-frame job's the kept mass / 100. Values from my own line-by-line
        // recomputation of the C# in plain f64 (t08's phase and density functions, `CreateLayers` and
        // `ComputeRadiusJob` as written): core temperature `CoreTemperature(Radius(1e23, 1000), 1000)`
        // = 911.331133479411; managed R[99] = 1865432.7756369258 m (stops at 11); per-frame 1862352.6228369088 m.
        let m = 1e23;
        let buckets = [
            MaterialBucket { material_id: IRON, mass: 0.005 * m, ..Default::default() },
            MaterialBucket { material_id: SILICATE, mass: 0.995 * m, ..Default::default() },
        ];
        let tc = crate::usim::materials::core_temperature(
            crate::usim::materials::sphere_radius(m, 1000.0),
            1000.0,
        );
        assert!(rel(tc, 911.331133479411) < 1e-14, "{tc}");
        let managed = layer_model_with(&buckets, crate::usim::materials::INV_NUM_LAYERS * m, Some(m), tc).unwrap();
        assert_eq!(managed.sorted.len(), 1, "the iron is below the cutoff");
        assert_eq!(managed.iterations, 11);
        assert!(rel(managed.radius[NUM_LAYERS - 1], 1865432.7756369258) < 1e-12, "{}", managed.radius[NUM_LAYERS - 1]);
        let per_frame = layer_model(&buckets, m, tc).unwrap();
        assert!(rel(per_frame.radius[NUM_LAYERS - 1], 1862352.6228369088) < 1e-12);
    }

    #[test]
    fn no_heavy_bucket_no_profile() {
        // mat §7: every bucket below M/100 gives no profile and leaves the radius alone.
        let mut b = earth_body();
        b.material_buckets = vec![MaterialBucket { material_id: IRON, mass: 1e20, ..Default::default() }];
        b.profile_points.push(ProfilePoint::default());
        radius_from_composition(&mut b, G_LITERAL);
        assert!(b.profile_points.is_empty());
        assert!(!b.mass_radius_density_target.unwrap().radius_active);
    }
}
