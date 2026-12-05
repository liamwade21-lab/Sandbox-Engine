//! Equations of state (mat §5.3; `HydrostaticsModel.cs:272-528`), f64.

use super::{EosType, MaterialExtended, PhaseEnum};
use crate::usim::config::math_max;

/// mat §5.3: `BirchMurnaghanEos`.
fn birch_murnaghan(density: f64, reference_density: f64, k: f64, k_prime: f64) -> f64 {
    let x = density / reference_density;
    1.5 * k * (x.powf(2.333333) - x.powf(1.666667)) * (1.0 + 0.75 * (k_prime - 4.0) * (x.powf(0.666667) - 1.0))
}

/// mat §5.3: `VinetEos`.
fn vinet(density: f64, reference_density: f64, k: f64, k_prime: f64) -> f64 {
    let x = density / reference_density;
    let n = x.powf(-0.333333);
    3.0 * k * x.powf(0.6666667) * (1.0 - n) * (1.5 * (k_prime - 1.0) * (1.0 - n)).exp()
}

/// mat §5.3: `PolytropicEos` as a solid/liquid EOS: `K * x^K'`.
fn polytropic(density: f64, reference_density: f64, k: f64, gamma: f64) -> f64 {
    k * (density / reference_density).powf(gamma)
}

/// mat §5.3: `ThomasFermiDiracEos`.
fn thomas_fermi_dirac(density: f64, molecular_weight: f64, proton_number: f64) -> f64 {
    let r = (2690.0 * molecular_weight / proton_number).powf(1.0 / 3.0);
    let a = 5160000000000.0 / r.powf(5.0);
    let b = a * r * (0.40726 * proton_number.powf(2.0 / 3.0) + 0.20732);
    let c = a * r * r * 0.01407;
    2782000000000.0 + c * density + b * density.powf(1.3333333333333333) + a * density.powf(1.6666666666666667)
}

/// mat §5.3: `MaterialEos`. The HubbardMacFarlane forms (`HydrostaticsModel.cs:285-304`) belong to no material of the
/// table, so they fall into the `_ => 0` arm with `Iron`, which the C# has no formula for either.
fn material_eos(density: f64, eos: EosType, reference_density: f64, k: f64, k_prime: f64) -> f64 {
    match eos {
        EosType::BirchMurnaghan => birch_murnaghan(density, reference_density, k, k_prime),
        EosType::Vinet => vinet(density, reference_density, k, k_prime),
        EosType::Polytropic => polytropic(density, reference_density, k, k_prime),
        _ => 0.0,
    }
}

/// mat §5.3: `ComputePressure = max(EOS(ρ), 0) + T K α` (the thermal pressure).
fn compute_pressure(density: f64, eos: EosType, temperature: f64, rho0: f64, k: f64, k_prime: f64, alpha: f64) -> f64 {
    let p = material_eos(density, eos, rho0, k, k_prime);
    let thermal = temperature * k * alpha;
    math_max(p, 0.0) + thermal
}

/// mat §5.3: `BisectDensity`: doubling/halving bracket, bisection to `1e-6` of it, never below `ρ0`.
fn bisect_density(pressure: f64, eos: EosType, temperature: f64, rho0: f64, k: f64, k_prime: f64, alpha: f64) -> f64 {
    let p = |rho: f64| compute_pressure(rho, eos, temperature, rho0, k, k_prime, alpha);
    let mut hi = rho0;
    while hi < 1000000.0 * rho0 {
        hi *= 2.0;
        if p(hi) > pressure {
            break;
        }
    }
    let mut lo = rho0;
    while lo > 1E-06 * rho0 {
        lo *= 0.5;
        if p(lo) < pressure {
            break;
        }
    }
    let tol = 1E-06 * (hi - lo);
    while hi - lo > tol {
        let mid = 0.5 * (lo + hi);
        if p(mid) > pressure {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    math_max(0.5 * (lo + hi), rho0)
}

/// mat §5.3: `DensityFromPolytropicEos` (the gas phase).
fn density_from_polytropic_eos(pressure: f64, polytropic_constant: f64, adiabatic_index: f64, rho_gas: f64) -> f64 {
    math_max((pressure / polytropic_constant).powf(1.0 / adiabatic_index) * rho_gas, 0.001 * rho_gas)
}

/// mat §5.3: `DensityFromThomasFermiDiracEos`: the same bracket from `ReferenceDensitySolid`, no floor at the end.
fn density_from_thomas_fermi_dirac(pressure: f64, rho0: f64, molecular_weight: f64, proton_number: f64) -> f64 {
    let p = |rho: f64| thomas_fermi_dirac(rho, molecular_weight, proton_number);
    let mut hi = rho0;
    while hi < 1000000.0 * rho0 {
        hi *= 2.0;
        if p(hi) > pressure {
            break;
        }
    }
    let mut lo = rho0;
    while lo > 1E-06 * rho0 {
        lo *= 0.5;
        if p(lo) < pressure {
            break;
        }
    }
    let tol = 1E-06 * (hi - lo);
    while hi - lo > tol {
        let mid = 0.5 * (lo + hi);
        if p(mid) > pressure {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    0.5 * (lo + hi)
}

/// mat §5.3: `ComputeDensity(p, T, phase, MaterialExtended)`: TFD above `1e14` Pa, else by phase; 0 for others.
pub(crate) fn compute_density(pressure: f64, temperature: f64, phase: PhaseEnum, m: &MaterialExtended) -> f64 {
    if pressure > 100000000000000.0 {
        return density_from_thomas_fermi_dirac(
            pressure,
            m.reference_density_solid,
            m.molecular_weight,
            m.proton_number,
        );
    }
    match phase {
        PhaseEnum::Gas => {
            let thermal = temperature * m.bulk_modulus_liquid * m.expansivity;
            density_from_polytropic_eos(
                math_max(pressure - thermal, 0.0),
                m.polytropic_constant,
                m.adiabatic_index,
                m.reference_density_gas,
            )
        }
        PhaseEnum::Liquid => bisect_density(
            pressure,
            m.eos,
            temperature,
            m.reference_density_liquid,
            m.bulk_modulus_liquid,
            m.bulk_modulus_derivative,
            m.expansivity,
        ),
        PhaseEnum::Solid => bisect_density(
            pressure,
            m.eos,
            temperature,
            m.reference_density_solid,
            m.bulk_modulus_solid,
            m.bulk_modulus_derivative,
            m.expansivity,
        ),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::materials::{material, HYDROGEN, IRON, SILICATE};

    #[test]
    fn density_floors_and_branches() {
        // mat §5.3: a solid never drops below its reference density; at 1 atm and 300 K Silicate sits on its floor
        // (mat §8: "silicate at the top 3726 kg/m3 (its reference density floor)").
        let si = material(SILICATE).unwrap().extended;
        assert_eq!(compute_density(101325.0, 300.0, PhaseEnum::Solid, &si), si.reference_density_solid);
        // Compressed iron is denser than its reference.
        let fe = material(IRON).unwrap().extended;
        assert!(compute_density(3.7e11, 5700.0, PhaseEnum::Solid, &fe) > 1.5e4);
        // Gas: (q/K)^(1/γ) ρ_gas with the 0.001 ρ_gas floor.
        let h = material(HYDROGEN).unwrap().extended;
        assert_eq!(compute_density(0.0, 100.0, PhaseEnum::Gas, &h), 0.001 * 71.0);
        assert_eq!(compute_density(1e5, 100.0, PhaseEnum::None, &h), 0.0);
        // Thomas-Fermi-Dirac above 1e14 Pa: P(ρ) matches the pressure it was bisected for.
        let rho = compute_density(1e15, 0.0, PhaseEnum::Solid, &fe);
        let p = thomas_fermi_dirac(rho, fe.molecular_weight, fe.proton_number);
        assert!((p / 1e15 - 1.0).abs() < 1e-4, "{p}");
    }
}
