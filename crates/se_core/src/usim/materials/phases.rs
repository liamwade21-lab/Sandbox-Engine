//! The physics phase diagram (mat §5.1), vapour pressure and surface phases (mat §5.2), and the surface/interior split
//! of a bucket (`MaterialBucket.SurfaceMassCap`, `InteriorMassFraction`).

use glam::{Vec3, Vec4};

use super::{material, math_max_f32, MaterialBucket, MaterialParams, PhaseEnum, INV_NUM_LAYERS};
use crate::usim::config::{math_max, math_min};
use crate::usim::surface::SurfaceMaterial;

/// One standard atmosphere, Pa.
const ATM: f64 = 101325.0;

/// mat §5.1: `Equations.LinearMapping` (no clamp): `(v - f0) / (f1 - f0) * (t1 - t0) + t0`.
pub(crate) fn linear_mapping(from0: f64, from1: f64, to0: f64, to1: f64, value: f64) -> f64 {
    (value - from0) / (from1 - from0) * (to1 - to0) + to0
}

/// mat §5.1: `HydrostaticsModel.EvaluatePhaseDiagram(p, T, MaterialParams)`, the one physics uses (no supercritical
/// branch).
// quirk kept (port guide §6.1): the physics phase diagram has no supercritical branch.
pub(crate) fn evaluate_phase_diagram(pressure: f64, temperature: f64, mat: &MaterialParams) -> PhaseEnum {
    let tc = mat.critical_point_temp as f64;
    let pc = mat.critical_point_pressure as f64;
    let ttp = mat.triple_point_temp as f64;
    let ptp = mat.triple_point_pressure as f64;
    let tb = mat.normal_boiling_point as f64;
    let tm = mat.normal_melting_point as f64;
    let pm = mat.melting_point_pressure as f64;
    let php = mat.reference_high_pressure_point as f64;
    let thp = mat.reference_high_pressure_melting_temperature as f64;
    if pressure < ptp {
        let sublimation = linear_mapping(ptp, ATM, ttp, tb, pressure);
        return if temperature < sublimation { PhaseEnum::Solid } else { PhaseEnum::Gas };
    }
    if ptp > ATM {
        let melt = linear_mapping(ptp, pm, ttp, tm, pressure);
        let boil = linear_mapping(ptp, pc, ttp, tc, pressure);
        if temperature < melt {
            return PhaseEnum::Solid;
        }
        if temperature < boil {
            return PhaseEnum::Liquid;
        }
        return PhaseEnum::Gas;
    }
    if pressure < ATM {
        let melt = linear_mapping(ptp, ATM, ttp, tm, pressure);
        let boil = linear_mapping(ptp, ATM, ttp, tb, pressure);
        if temperature < melt {
            return PhaseEnum::Solid;
        }
        if temperature < boil {
            return PhaseEnum::Liquid;
        }
        return PhaseEnum::Gas;
    }
    let melt_p = if temperature < tm {
        linear_mapping(ttp, tm, ptp, pm, temperature)
    } else if temperature < thp {
        linear_mapping(tm, thp, pm, php, temperature)
    } else {
        (temperature / thp - 1.0).exp() * php
    };
    let boil_t = linear_mapping(ATM, pc, tb, tc, pressure);
    if pressure > melt_p {
        return PhaseEnum::Solid;
    }
    if temperature < boil_t {
        return PhaseEnum::Liquid;
    }
    PhaseEnum::Gas
}

/// mat §5.2: `Equations.VaporPressure(this MaterialParams, T)`, f32 except the mapping (f64, then cast).
pub(crate) fn vapor_pressure(mat: &MaterialParams, temperature: f32) -> f32 {
    let tc = mat.critical_point_temp;
    let pc = mat.critical_point_pressure;
    let ttp = mat.triple_point_temp;
    let ptp = mat.triple_point_pressure;
    let tb = mat.normal_boiling_point;
    let atm = 101325f32;
    let y = if temperature < math_max_f32(ttp, tb) {
        linear_mapping(ttp as f64, tb as f64, ptp as f64, atm as f64, temperature as f64) as f32
    } else {
        let t0 = math_max_f32(ttp, tb);
        let p0 = math_max_f32(ptp, atm);
        linear_mapping(t0 as f64, tc as f64, p0 as f64, pc as f64, temperature as f64) as f32
    };
    math_max_f32(0.0, y)
}

/// mat §5.2: `UpdateMaterialPhaseJob.AtmosphereMass`: a full atmosphere's mass at this surface pressure.
fn atmosphere_mass(surface_pressure: f64, surface_gravity: f64, planet_radius: f64) -> f64 {
    let mass =
        math_max(std::f64::consts::PI * 4.0 * planet_radius * planet_radius * surface_pressure / surface_gravity, 0.0);
    if surface_gravity > 0.0 {
        mass
    } else {
        0.0
    }
}

/// mat §5.2: `UpdateMaterialPhaseJob.ComputePhases`: the gas share is a full atmosphere at the vapour pressure,
/// capped at the bucket's mass.
pub(crate) fn compute_phases(
    mat: &MaterialParams,
    temperature: f32,
    surface_gravity: f64,
    radius: f64,
    b: &mut MaterialBucket,
) {
    let mass = b.mass;
    if mass <= 0.0 {
        b.phases = Vec4::ZERO;
        return;
    }
    let pv = vapor_pressure(mat, temperature);
    let gas = (math_min(atmosphere_mass(pv as f64, surface_gravity, radius), mass) / mass) as f32;
    let condensed = 1.0 - gas;
    let below_triple = temperature < mat.triple_point_temp;
    let below_critical = temperature < mat.critical_point_temp;
    b.phases = Vec4::new(
        if below_triple { condensed } else { 0.0 },
        if !below_triple && below_critical { condensed } else { 0.0 },
        if below_triple || below_critical { gas } else { 1.0 },
        0.0,
    );
}

/// mat §5.2: `UpdateMaterialPhaseJob.Execute`: each bucket of a known material that the surface grid tracks takes
/// the grid's fractions (until settled); one the grid does not simulate (no `Surface`, or a material that is not
/// `SurfaceSimulated`) gets `ComputePhases` at the surface temperature and `g = G M / R²`; any other is left alone.
/// `surface_materials` is the body's `SurfaceMaterial` buffer, `has_surface` whether it has a `Surface`.
pub(crate) fn update_material_phase(
    buckets: &mut [MaterialBucket],
    surface_temperature: f32,
    mass: f64,
    radius: f64,
    g: f64,
    surface_materials: Option<&[SurfaceMaterial]>,
    has_surface: bool,
) {
    let surface_gravity = g * mass / (radius * radius);
    for b in buckets.iter_mut() {
        let Some(m) = material(b.material_id) else { continue };
        if let Some((fractions, settled)) = surface_materials.and_then(|s| tracked_fractions(s, b.material_id)) {
            if !settled {
                b.phases = Vec4::new(fractions.x, fractions.y, fractions.z, 0.0);
            }
        } else if !has_surface || !m.surface_simulated {
            compute_phases(&m.params, surface_temperature, surface_gravity, radius, b);
        }
    }
}

/// mat §5.2: `UpdateMaterialPhaseJob.TryGetTrackedFractions`: the first entry of the material with `Mass > 0`, its
/// fractions and whether it is settled (`SyncedMass == -1`).
fn tracked_fractions(surface_materials: &[SurfaceMaterial], material_id: i32) -> Option<(Vec3, bool)> {
    surface_materials
        .iter()
        .find(|s| s.material_id == material_id && s.mass > 0.0)
        .map(|s| (s.fractions, s.synced_mass == -1.0))
}

/// mat §5.2: `MaterialBucket.SurfaceMassCap(M) = 0.1 * InvNumLayers * M`.
pub(crate) fn surface_mass_cap(body_mass: f64) -> f64 {
    0.1 * INV_NUM_LAYERS * body_mass
}

/// mat §5.2: `MaterialBucket.InteriorMassFraction(m, M, grids)`.
// Read by the atmosphere (P7) and surface (P5) tasks; drop the allow when the first lands.
#[allow(dead_code)]
pub(crate) fn interior_mass_fraction(bucket_mass: f64, body_mass: f64, grids_enabled: bool) -> f32 {
    if bucket_mass <= 0.0 {
        return 0.0;
    }
    if !grids_enabled {
        return 1.0;
    }
    let surface = math_min(bucket_mass, surface_mass_cap(body_mass));
    math_max(0.0, 1.0 - surface / bucket_mass) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::materials::{IRON, WATER};

    fn params(id: i32) -> MaterialParams {
        material(id).unwrap().params
    }

    #[test]
    fn iron_melt_curve_at_depth() {
        // mat §8: iron layers 18-32 are liquid: T 3661-4580 K at P 1.56e11-2.44e11 Pa (`tools/t08_hydrostatic_example.py`,
        // full digits of layers 17, 18 and 32 from that oracle), because Iron's melt curve lin(1811, 5200, 0, 3.0e11, T)
        // passes above the layer pressure there; layer 17 (4644.7 K, 2.514e11 Pa) is solid.
        let fe = params(IRON);
        assert_eq!(evaluate_phase_diagram(244404782728.69333, 4579.705237185481, &fe), PhaseEnum::Liquid);
        assert_eq!(evaluate_phase_diagram(156152053827.9606, 3660.635833977979, &fe), PhaseEnum::Liquid);
        assert_eq!(evaluate_phase_diagram(251_400_000_000.0, 4644.714254098054, &fe), PhaseEnum::Solid);
    }

    #[test]
    fn phase_diagram_branches() {
        // mat §5.1 for Water: below the triple point pressure, between it and 1 atm, and above 1 atm.
        let w = params(WATER);
        assert_eq!(evaluate_phase_diagram(100.0, 200.0, &w), PhaseEnum::Solid);
        assert_eq!(evaluate_phase_diagram(100.0, 300.0, &w), PhaseEnum::Gas);
        assert_eq!(evaluate_phase_diagram(50_000.0, 300.0, &w), PhaseEnum::Liquid);
        assert_eq!(evaluate_phase_diagram(101325.0, 288.0, &w), PhaseEnum::Liquid);
        assert_eq!(evaluate_phase_diagram(101325.0, 400.0, &w), PhaseEnum::Gas);
        // No supercritical branch: far above Tc and Pc it is Gas (or Solid at a crushing pressure).
        assert_eq!(evaluate_phase_diagram(1e8, 2000.0, &w), PhaseEnum::Gas);
    }

    #[test]
    fn earth_water_surface_phases() {
        // mat §5.2 for an Earth with 1.4e21 kg of water at 288 K: pv = (f32) lin(273.16, 373.13, 611.657, 101325, 288)
        // = 15561.998 Pa (the straight line to 1 atm at Tb lies well above water's real curve); the full atmosphere
        // 4πR²pv/g (g = G M / R²) is far below the bucket, so gas = (f32)(atm/M) = 5.7737e-4. Values from an
        // independent f32/f64 recomputation of the C# (`UpdateMaterialPhaseJob.ComputePhases`).
        let w = params(WATER);
        let pv = vapor_pressure(&w, 288.0);
        assert_eq!(pv, 15561.998f32);
        let mut b = MaterialBucket { material_id: WATER, mass: 1.4e21, ..Default::default() };
        let (m, r, g) = (5.97219e24, 6371010.0, 6.6740831e-11);
        update_material_phase(std::slice::from_mut(&mut b), 288.0, m, r, g, None, false);
        let sg = g * m / (r * r);
        let atm = std::f64::consts::PI * 4.0 * r * r * (pv as f64) / sg;
        let gas = (atm / 1.4e21) as f32;
        assert_eq!(b.phases, Vec4::new(0.0, 1.0 - gas, gas, 0.0));
        assert!((gas as f64 / 0.0005773711855328497 - 1.0).abs() < 1e-6, "{gas}");
        // Above the critical point every bucket is gas.
        update_material_phase(std::slice::from_mut(&mut b), 700.0, m, r, g, None, false);
        assert_eq!(b.phases, Vec4::new(0.0, 0.0, 1.0, 0.0));
    }

    #[test]
    fn surface_grid_branches_of_the_phase_job() {
        // mat §5.2: a material the grid tracks takes the grid's fractions while not settled and is left alone once
        // settled; a SurfaceSimulated material on a body with a Surface but not tracked is left alone; a material
        // that is not SurfaceSimulated (Iron) still gets ComputePhases.
        let (m, r, g) = (5.97219e24, 6371010.0, 6.6740831e-11);
        let old = Vec4::new(0.25, 0.25, 0.5, 0.0);
        let bucket = |id| MaterialBucket { material_id: id, mass: 1.4e21, phases: old, ..Default::default() };
        let tracked = |synced_mass| SurfaceMaterial {
            material_id: WATER,
            mass: 1e18,
            synced_mass,
            fractions: Vec3::new(0.1, 0.7, 0.2),
            ..Default::default()
        };
        let mut b = [bucket(WATER), bucket(IRON)];
        update_material_phase(&mut b, 288.0, m, r, g, Some(&[tracked(0.0)]), true);
        assert_eq!(b[0].phases, Vec4::new(0.1, 0.7, 0.2, 0.0), "tracked: the grid's fractions");
        assert_eq!(b[1].phases, Vec4::new(1.0, 0.0, 0.0, 0.0), "Iron is not SurfaceSimulated: solid at 288 K");
        let mut b = [bucket(WATER)];
        update_material_phase(&mut b, 288.0, m, r, g, Some(&[tracked(-1.0)]), true);
        assert_eq!(b[0].phases, old, "settled: left alone");
        update_material_phase(&mut b, 288.0, m, r, g, Some(&[]), true);
        assert_eq!(b[0].phases, old, "surface-simulated, not tracked: left alone");
        update_material_phase(&mut b, 288.0, m, r, g, Some(&[]), false);
        assert_ne!(b[0].phases, old, "no Surface: ComputePhases");
    }

    #[test]
    fn surface_split() {
        // mat §5.2: SurfaceMassCap(M) = 0.1 * (double)0.01f * M; interior share of a grid material.
        assert_eq!(surface_mass_cap(1e24), 0.1 * 0.009999999776482582 * 1e24);
        assert_eq!(interior_mass_fraction(0.0, 1e24, true), 0.0);
        assert_eq!(interior_mass_fraction(1e20, 1e24, false), 1.0);
        assert_eq!(interior_mass_fraction(1e20, 1e24, true), 0.0, "below the cap it is all surface");
        let cap = surface_mass_cap(1e24);
        assert_eq!(interior_mass_fraction(1e22, 1e24, true), (1.0 - cap / 1e22) as f32);
    }
}
