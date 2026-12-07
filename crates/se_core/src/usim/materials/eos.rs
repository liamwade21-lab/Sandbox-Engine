//! Equations of state (mat §5.3; `HydrostaticsModel.cs:272-528`), f64.

use super::{EosType, MaterialExtended, PhaseEnum};
use crate::usim::config::math_max;

/// Which form of a material's EOS a memo tree is (the solid's and the liquid's take other constants).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Solid,
    Liquid,
    ThomasFermiDirac,
}

/// No node (`Asked::next`).
const NONE: u32 = u32::MAX;

/// One EOS pressure a density search asked for: the density's bits, the pressure, and the asks that followed it (a
/// search's next density depends on which way its last comparison went: at most two).
#[derive(Clone, Copy)]
struct Asked {
    density: u64,
    eos: f64,
    next: [u32; 2],
}

/// The EOS pressures one layer model has already computed (a speed-up only: every value is the one the formula gives,
/// so the model's results are the same to the bit). A density's EOS pressure depends on its material and form alone
/// (the thermal part is added after it), and a model's density searches ask for the same densities over and over:
/// every search of a material starts with the same bracket steps, neighbouring layers walk the same first bisection
/// steps, and as the fixed point converges a layer walks nearly the path it walked the iteration before. Each search
/// is a walk down a tree of the asks made so far by searches of its material and form (a search's densities follow
/// from its starting density and its comparisons alone): an ask whose density bits match a child of the last ask is
/// read back, any other is computed and added.
#[derive(Default)]
pub(crate) struct EosMemo {
    /// Each (material, form) seen (the material by its address in the table) and its tree's root (`Asked::next`
    /// holds the first asks).
    roots: Vec<(usize, Form, u32)>,
    asked: Vec<Asked>,
    /// The running search's last ask.
    at: u32,
}

impl EosMemo {
    /// A new density search in `m`'s `form`.
    fn start(&mut self, m: &MaterialExtended, form: Form) {
        let material = m as *const MaterialExtended as usize;
        self.at = match self.roots.iter().find(|r| r.0 == material && r.1 == form) {
            Some(r) => r.2,
            None => {
                let root = self.push(Asked { density: 0, eos: 0.0, next: [NONE; 2] });
                self.roots.push((material, form, root));
                root
            }
        };
    }

    fn push(&mut self, asked: Asked) -> u32 {
        self.asked.push(asked);
        (self.asked.len() - 1) as u32
    }

    /// The EOS pressure at `density` of the running search's material and form (`eos` computes it).
    fn get(&mut self, density: f64, eos: impl FnOnce() -> f64) -> f64 {
        let bits = density.to_bits();
        let at = self.at as usize;
        let next = self.asked[at].next;
        if let Some(&n) = next.iter().find(|&&n| n != NONE && self.asked[n as usize].density == bits) {
            self.at = n;
            return self.asked[n as usize].eos;
        }
        let value = eos();
        let Some(free) = next.iter().position(|&n| n == NONE) else {
            // Not expected (a comparison goes one of two ways): kept apart from the tree, the search going on from it.
            self.at = self.push(Asked { density: bits, eos: value, next: [NONE; 2] });
            return value;
        };
        let n = self.push(Asked { density: bits, eos: value, next: [NONE; 2] });
        self.asked[at].next[free] = n;
        self.at = n;
        value
    }
}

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

/// mat §5.3: `BisectDensity`: doubling/halving bracket, bisection to `1e-6` of it, never below `ρ0`. Each pressure is
/// `ComputePressure = max(EOS(ρ), 0) + T K α` (the thermal pressure), its EOS part through `memo`.
#[allow(clippy::too_many_arguments)]
fn bisect_density(
    memo: &mut EosMemo,
    (m, form): (&MaterialExtended, Form),
    pressure: f64,
    eos: EosType,
    temperature: f64,
    rho0: f64,
    k: f64,
    k_prime: f64,
    alpha: f64,
) -> f64 {
    let thermal = temperature * k * alpha;
    memo.start(m, form);
    let mut p = |rho: f64| math_max(memo.get(rho, || material_eos(rho, eos, rho0, k, k_prime)), 0.0) + thermal;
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
            // A speed-up, the same to the bit: the result is floored at ρ0, and once the bracket lies at or below it
            // every later midpoint does too, so the floor is the answer (`math_max(x ≤ ρ0, ρ0)` is ρ0).
            if hi <= rho0 {
                return rho0;
            }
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
fn density_from_thomas_fermi_dirac(memo: &mut EosMemo, m: &MaterialExtended, pressure: f64) -> f64 {
    let (rho0, molecular_weight, proton_number) = (m.reference_density_solid, m.molecular_weight, m.proton_number);
    memo.start(m, Form::ThomasFermiDirac);
    let mut p = |rho: f64| memo.get(rho, || thomas_fermi_dirac(rho, molecular_weight, proton_number));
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

/// mat §5.3: `ComputeDensity(p, T, phase, MaterialExtended)`: TFD above `1e14` Pa, else by phase; 0 for others. `m`
/// is the table's (`memo` keys by its address).
pub(crate) fn compute_density(
    memo: &mut EosMemo,
    pressure: f64,
    temperature: f64,
    phase: PhaseEnum,
    m: &MaterialExtended,
) -> f64 {
    if pressure > 100000000000000.0 {
        return density_from_thomas_fermi_dirac(memo, m, pressure);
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
            memo,
            (m, Form::Liquid),
            pressure,
            m.eos,
            temperature,
            m.reference_density_liquid,
            m.bulk_modulus_liquid,
            m.bulk_modulus_derivative,
            m.expansivity,
        ),
        PhaseEnum::Solid => bisect_density(
            memo,
            (m, Form::Solid),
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
        assert_eq!(compute_density(&mut EosMemo::default(), 101325.0, 300.0, PhaseEnum::Solid, &si), si.reference_density_solid);
        // Compressed iron is denser than its reference.
        let fe = material(IRON).unwrap().extended;
        assert!(compute_density(&mut EosMemo::default(), 3.7e11, 5700.0, PhaseEnum::Solid, &fe) > 1.5e4);
        // Gas: (q/K)^(1/γ) ρ_gas with the 0.001 ρ_gas floor.
        let h = material(HYDROGEN).unwrap().extended;
        assert_eq!(compute_density(&mut EosMemo::default(), 0.0, 100.0, PhaseEnum::Gas, &h), 0.001 * 71.0);
        assert_eq!(compute_density(&mut EosMemo::default(), 1e5, 100.0, PhaseEnum::None, &h), 0.0);
        // Thomas-Fermi-Dirac above 1e14 Pa: P(ρ) matches the pressure it was bisected for.
        let rho = compute_density(&mut EosMemo::default(), 1e15, 0.0, PhaseEnum::Solid, &fe);
        let p = thomas_fermi_dirac(rho, fe.molecular_weight, fe.proton_number);
        assert!((p / 1e15 - 1.0).abs() < 1e-4, "{p}");
    }
}
