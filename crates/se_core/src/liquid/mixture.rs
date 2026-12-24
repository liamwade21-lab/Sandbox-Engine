//! Solvent mixture at the sea surface. The phase solver owns the inventory.
//! Local water properties use correlations. Other solvents use reference states and
//! bounded corresponding-state trends. See docs/ocean-liquid.md for the domains.

use super::{ATM, rheology::Minerals, valid};
use crate::{
    body_params::{AtmosphereParams, OceanParams},
    climate::{CH4, ClimateTables, Completion, H2O, N_ACTIVE, NH3, Species},
    sc::Block,
};

const ETHANE: usize = CH4 + 3;

#[derive(Clone, Copy)]
pub(super) struct Properties {
    pub density: f32,
    pub viscosity: f32,
    pub tension: f32,
    pub ior: f32,
    pub sound: f32,
}

#[derive(Clone, Copy)]
struct Solvent {
    formula: &'static str,
    molar_mass: f32,
    melt: f32,
    boil: f32,
    critical: f32,
    latent: f32,
    temp: f32,
    reference: Properties,
}

const fn solvent(formula: &'static str, mass: f32, phase: [f32; 4], material: [f32; 6]) -> Solvent {
    let [melt, boil, critical, latent] = phase;
    let [temp, density, mpas, mn_m, ior, sound] = material;
    let reference = Properties { density, viscosity: mpas * 0.001, tension: mn_m * 0.001, ior, sound };
    Solvent { formula, molar_mass: mass, melt, boil, critical, latent, temp, reference }
}

// In climate::Volatiles order. Temp in K, latent heat kJ/mol, viscosity mPa s, tension mN/m.
// These are pure component anchors, never world presets. CO2's phase anchor is its triple
// point because it has no normal liquid boiling point. He at this pressure has no solid phase.
#[rustfmt::skip]
const SOLVENTS: [Solvent; N_ACTIVE] = [
    //      species g/mol   melt     boil    crit    latent    T     density   mu     sigma  n       c
    solvent("H2",   2.016,  [13.8,   20.37,  33.15,  0.90],   [20.4,  70.8,   0.013,  1.9,  1.112, 1090.]),
    solvent("He",   4.003,  [0.0,     4.22,   5.2,   0.083],  [4.2,  125.,    0.003,  0.1,  1.027,  180.]),
    solvent("Ne",  20.18,   [24.56,  27.1,   44.49,  1.73],   [27., 1207.,    0.12,   5.0,  1.094,  620.]),
    solvent("Ar",  39.948,  [83.8,   87.3,  150.7,   6.43],   [87., 1395.,    0.27,  11.9,  1.23,   840.]),
    solvent("Kr",  83.80,   [115.8, 119.9,  209.5,   9.03],   [120.,2414.,    0.39,  16.0,  1.30,   708.]),
    solvent("Xe", 131.29,   [161.4, 165.1,  289.7,  12.64],   [165.,2942.,    0.47,  18.8,  1.39,   642.]),
    solvent("O2",  31.998,  [54.36,  90.19, 154.6,   6.82],   [90., 1141.,    0.195, 13.2,  1.22,   906.]),
    solvent("N2",  28.014,  [63.15,  77.36, 126.2,   5.56],   [94.,  717.,    0.10,   5.3,  1.18,   736.]),
    solvent("NH3", 17.031,  [195.4, 239.8,  405.4,  23.35],   [240., 682.,    0.25,  34.0,  1.33,  1650.]),
    solvent("H2O", 18.015,  [273.15,373.15, 647.1,  40.66],   [293., 998.,    1.00,  72.8,  1.334, 1482.]),
    solvent("CO",  28.01,   [68.15,  81.64, 132.9,   6.04],   [82.,  790.,    0.16,   8.9,  1.20,   900.]),
    solvent("CO2", 44.01,   [216.59,216.59, 304.1,  15.33],   [220.,1166.,    0.24,  16.0,  1.26,   980.]),
    solvent("SO2", 64.07,   [197.7, 263.1,  430.6,  24.94],   [263.,1460.,    0.43,  28.0,  1.36,   980.]),
    solvent("Cl2", 70.90,   [172.2, 239.1,  417.0,  20.41],   [239.,1560.,    0.41,  27.0,  1.38,   945.]),
    solvent("H2S", 34.08,   [187.6, 212.9,  373.1,  18.67],   [213., 949.,    0.21,  26.0,  1.37,  1190.]),
    solvent("CH4", 16.043,  [90.69, 111.66, 190.56,  8.19],   [94.,  450.,    0.18,  17.8,  1.287, 1480.]),
    solvent("C2H2",26.04,   [192.4, 192.4,  308.3,  16.7],    [193., 613.,    0.16,  18.9,  1.30,  1090.]),
    solvent("C2H4",28.05,   [103.99,169.4,  282.35, 13.54],   [169., 568.,    0.17,  16.7,  1.32,  1140.]),
    solvent("C2H6",30.07,   [90.37, 184.55, 305.3,  14.72],   [94.,  648.,    1.04,  31.8,  1.389, 1950.]),
    solvent("C3H8",44.10,   [85.53, 231.0,  369.83, 19.0],    [120., 702.,    2.15,  33.0,  1.40,  1850.]),
    solvent("C8H18",114.23, [216.4, 398.8,  568.7,  34.41],   [293., 703.,    0.54,  21.6,  1.398, 1192.]),
];

pub(super) fn gas_molar_mass(atmosphere: &Block) -> Option<f32> {
    let (mut sum, mut weight) = (0.0, 0.0);
    for (name, value) in AtmosphereParams::from_block(atmosphere).composition {
        if let Some(x) = valid(value as f32) {
            if let Some(s) = SOLVENTS.iter().find(|s| s.formula.eq_ignore_ascii_case(&name)) {
                weight += x;
                sum += x * s.molar_mass;
            }
        }
    }
    valid(sum / weight)
}

impl Solvent {
    fn with_table(mut self, raw: &Species) -> Self {
        if self.formula.eq_ignore_ascii_case(&raw.name) {
            // Keep pure liquid anchors for transport, but match the phase solver's measured
            // triple points, critical temperatures and latent heats on generated worlds.
            let near = |value: f32, fallback: f32| match value / fallback {
                0.85..=1.15 => value,
                _ => fallback,
            };
            self.molar_mass = near(raw.molar_mass, self.molar_mass);
            self.critical = near(raw.crit_t, self.critical);
            self.latent = near(raw.latent_kj, self.latent);
            if self.melt > 0.0 && self.formula != "H2O" {
                self.melt = near(raw.triple_t, self.melt);
            }
        }
        self
    }

    fn liquid(self, kelvin: f32) -> Properties {
        let t = kelvin.clamp(self.melt, self.critical * 0.995);
        let tau = (self.critical - t) / (self.critical - self.temp);
        let density_ratio = 0.38 + 0.62 * tau.powf(0.40);
        // Log viscosity approximated by a bounded Arrhenius slope. Long hydrocarbons
        // thicken considerably more near their liquidus than volatile gases.
        let activation = self.latent * 1000.0 / 8.314_463 * (0.18 + self.molar_mass.min(90.0) * 0.002);
        let exponent = activation * (1.0 / t - 1.0 / self.temp);
        let p = self.reference;
        Properties {
            density: p.density * density_ratio,
            viscosity: p.viscosity * exponent.clamp(-3.0, 5.0).exp(),
            tension: p.tension * tau.powf(1.25),
            ior: 1.0 + (p.ior - 1.0) * density_ratio,
            sound: p.sound * tau.powf(0.45),
        }
    }

    /// Vapour pressure in atm. Water's two Antoine branches transition over a small overlap.
    fn vapor_pressure(self, t: f32) -> f32 {
        if self.formula == "H2O" {
            let k = t.max(150.0);
            let a = 10.2326 - 1750.286 / (k - 38.1);
            let b = 10.0917 - 1668.21 / (k - 45.1);
            return 10.0f32.powf(a + (b - a) * super::smooth((k - 329.0) / 8.0)) / ATM;
        }
        let p_ref = match self.formula {
            "CO2" => 5.112,
            "C2H2" => 1.27,
            _ => 1.0,
        };
        p_ref * (self.latent * 1000.0 / 8.314_463 * (self.boil.recip() - t.recip())).clamp(-80.0, 25.0).exp()
    }
}

/// Water and salt. Density is the surface-pressure UNESCO polynomial near ambient,
/// continued with a saturation-density scaling for hot oceans. Use bounded correlations
/// outside their experimental range rather than letting a polynomial turn back on itself.
pub(super) fn brine(kelvin: f32, salt: f32) -> Properties {
    let t = (kelvin - 273.15).clamp(-14.0, 180.0);
    let s = salt * 1000.0;
    let c = t.min(40.0);
    let pure = 999.842_6 + c * (0.067_939_52 + c * (-0.009_095_29 + c * (0.000_100_168_5 + c * (-1.120_083e-6 + c * 6.536_332e-9))));
    let a = 0.824_493 + c * (-0.004_089_9 + c * (7.643_8e-5 + c * (-8.246_7e-7 + c * 5.387_5e-9)));
    let b = -0.005_724_66 + c * (0.000_102_27 - 1.654_6e-6 * c);
    let mut density = pure + s * (a + b * s.sqrt() + 4.831_4e-4 * s);
    if kelvin > 313.15 {
        let sat = |k: f32| {
            let x = (1.0 - k / 647.096).max(0.0001).cbrt();
            1.0 + 1.992_740_6 * x + 1.099_653_4 * x.powi(2) - 0.510_839_3 * x.powi(5)
                - 1.754_935 * x.powi(16) - 45.517_036 * x.powi(43)
        };
        density *= sat(kelvin) / sat(313.15);
    }
    let a = 1.541 + t * (0.01998 - 9.52e-5 * t);
    let b = 7.974 + t * (-0.07561 + 4.724e-4 * t);
    let viscosity = (4.2844e-5 + 1.0 / (0.157 * (t + 64.993).powi(2) - 91.296)) * (1.0 + salt * (a + b * salt));
    let tau = (1.0 - kelvin.max(250.0) / 647.096).max(0.005);
    let tension = 0.2358 * tau.powf(1.256) * (1.0 - 0.625 * tau)
        * (1.0 + (0.000226 * c + 0.00946) * (1.0 + 0.0331 * s).ln());
    // Mackenzie at zero depth. Quan & Fry at 550 nm.
    let sound = 1448.96 + c * (4.591 + c * (-0.05304 + 0.0002374 * c)) + (1.34 - 0.01025 * c) * (s - 35.0);
    let nm = 550.0f32;
    let ior = 1.31405 + (0.000_177_9 + c * (-1.05e-6 + 1.6e-8 * c)) * s - 2.02e-6 * c * c
        + (15.868 + 0.01155 * s - 0.00423 * c) / nm - 4382.0 / nm.powi(2) + 1.1455e6 / nm.powi(3);
    Properties { density, viscosity, tension, ior, sound }
}

pub(super) struct Mixture {
    solvents: [Solvent; N_ACTIVE],
    mass: [f32; N_ACTIVE],
    mole: [f32; N_ACTIVE],
    pub salt: Option<f32>,
    pub minerals: Minerals,
}

impl Mixture {
    pub fn new(ocean: Option<&Block>, generated: Option<&Completion>, tables: Option<&ClimateTables>) -> Self {
        let mut solvents = SOLVENTS;
        if let Some(t) = tables {
            for (s, raw) in solvents.iter_mut().zip(&t.species) {
                *s = s.with_table(raw);
            }
        }
        let mut mass = [0.0; N_ACTIVE];
        let mut dissolved = 0.0;
        let mut minerals = Minerals::default();
        if let Some(o) = ocean {
            for (name, value) in OceanParams::from_block(o).composition {
                let Some(n) = valid(value as f32) else { continue };
                if let Some(i) = solvents.iter().position(|s| s.formula.eq_ignore_ascii_case(&name)) {
                    mass[i] += n.min(1.0e20);
                } else if ["NaCl", "MgCl2", "MgSO4", "KCl", "CaCl2", "Na2SO4"].iter().any(|salt| salt.eq_ignore_ascii_case(&name)) {
                    dissolved += n.min(1.0e20);
                } else if name.eq_ignore_ascii_case("SiO2") {
                    minerals.quartz += n.min(1.0e20);
                } else if name.eq_ignore_ascii_case("CaCO3") {
                    minerals.calcite += n.min(1.0e20);
                }
            }
        }
        let explicit = mass.iter().any(|x| *x > 0.0);
        if !explicit {
            if let Some(c) = generated {
                for (slot, quantity) in mass.iter_mut().zip(c.volatiles.liquid) {
                    *slot = valid(quantity).unwrap_or(0.0).min(1.0e20);
                }
            }
        }
        if !mass.iter().any(|x| *x > 0.0) {
            mass[H2O] = (100.0 - dissolved - minerals.quartz - minerals.calcite).max(1.0);
        }
        let salt = if dissolved > 0.0 {
            Some((dissolved / (mass[H2O] + dissolved)).min(0.232))
        } else {
            explicit.then_some(0.0)
        };
        let total = mass.iter().sum::<f32>();
        let salinity = salt.unwrap_or(0.0);
        let carrier = total + mass[H2O] * salinity / (1.0 - salinity);
        minerals.quartz = (minerals.quartz / carrier).min(1.0e5);
        minerals.calcite = (minerals.calcite / carrier).min(1.0e5);
        for w in &mut mass {
            *w /= total;
        }
        let mut mole: [f32; N_ACTIVE] = std::array::from_fn(|i| mass[i] / solvents[i].molar_mass);
        let count = mole.iter().sum::<f32>();
        for x in &mut mole {
            *x /= count;
        }
        Self { solvents, mass, mole, salt, minerals }
    }

    pub fn solvents_by_mass(&self) -> super::Solvents {
        let mut list: Vec<_> = self.solvents.iter().zip(self.mass)
            .filter(|(_, mass)| *mass > 0.0)
            .map(|(solvent, mass)| (solvent.formula, mass))
            .collect();
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        list.into_boxed_slice()
    }

    pub fn water(&self) -> f32 {
        self.mass[H2O]
    }

    pub fn hydrocarbon(&self) -> f32 {
        self.mass[CH4..].iter().sum::<f32>().min(1.0)
    }

    pub fn reference_temperature(&self) -> f32 {
        self.solvents.iter().zip(self.mass).map(|(s, w)| s.temp * w).sum()
    }

    pub fn properties(&self, t: f32, salt: f32, pressure_pa: f32) -> Properties {
        let (mut mass, mut volume, mut compressibility) = (0.0, 0.0, 0.0);
        let (mut log_viscosity, mut polarizability, mut tension) = (0.0, 0.0, 0.0);
        for (i, s) in self.solvents.iter().enumerate() {
            if self.mass[i] == 0.0 {
                continue;
            }
            let (m, p) = if i == H2O {
                (self.mass[i] / (1.0 - salt), brine(t, salt))
            } else {
                (self.mass[i], s.liquid(t))
            };
            let v = m / p.density;
            mass += m;
            volume += v;
            compressibility += v / (p.density * p.sound.powi(2));
            log_viscosity += self.mole[i] * p.viscosity.ln();
            polarizability += v * (p.ior.powi(2) - 1.0) / (p.ior.powi(2) + 2.0);
            tension += v * p.tension;
        }
        // Volume additivity, Wood's isentropic compressibility, Lorentz-Lorenz mixing.
        let modulus = volume / compressibility;
        let compression = (1.0 + (pressure_pa - ATM) / modulus).clamp(0.98, 1.16);
        let density = mass / volume * compression;
        let l = (polarizability / volume * compression).clamp(0.0, 0.45);
        Properties {
            density,
            viscosity: log_viscosity.exp(),
            tension: tension / volume,
            ior: ((1.0 + 2.0 * l) / (1.0 - l)).sqrt(),
            sound: (modulus / density).sqrt(),
        }
    }

    pub fn phase_limits(&self, salt: f32, pressure_pa: f32) -> (f32, f32) {
        let mut freeze = 0.0;
        let mut critical = 0.0;
        for (i, s) in self.solvents.iter().enumerate() {
            freeze += self.mass[i] * s.melt;
            critical += self.mole[i] * s.critical;
        }

        // Two common nonideal binary liquidus depressions. The curve passes through both
        // pure components and the eutectic; unrelated species only dilute that correction.
        let aq = self.water() + self.mass[NH3];
        if aq > 0.0 {
            let x = self.mass[NH3] / aq;
            let liquidus = if x <= 0.326 {
                let q = x / 0.326;
                273.15 - 97.15 * (0.34 * q + 0.66 * q * q)
            } else {
                176.0 + (self.solvents[NH3].melt - 176.0) * (x - 0.326) / 0.674
            };
            freeze += aq * liquidus - self.water() * self.solvents[H2O].melt - self.mass[NH3] * self.solvents[NH3].melt;
            let s = 1000.0 * salt;
            let depression = s * (0.0575 - 0.001_710_523 * s.sqrt() + 0.000_215_499_6 * s);
            freeze -= self.water() * (depression + 7.5e-8 * (pressure_pa - ATM).clamp(0.0, 2.0e8));
        }
        let alkane = self.mole[CH4] + self.mole[ETHANE];
        if alkane > 0.0 {
            let x = self.mole[CH4] / alkane;
            let liquidus = if x <= 0.644 {
                71.15 + (self.solvents[ETHANE].melt - 71.15) * (1.0 - x / 0.644)
            } else {
                71.15 + (self.solvents[CH4].melt - 71.15) * (x - 0.644) / 0.356
            };
            freeze += (self.mass[CH4] + self.mass[ETHANE]) * liquidus
                - self.mass[CH4] * self.solvents[CH4].melt - self.mass[ETHANE] * self.solvents[ETHANE].melt;
        }
        // Surface bubble point in a closed inventory. Raoult's law with salt activity;
        // the material can still be drawn when a catalog specifies an unstable liquid.
        let (mut lo, mut hi) = (0.001, critical);
        let water_activity = (1.0 + 1.9 * 18.015 / 58.44 * salt / (1.0 - salt)).recip();
        for _ in 0..22 {
            let mid = (lo + hi) * 0.5;
            let mut p = 0.0;
            for (i, s) in self.solvents.iter().enumerate() {
                if self.mole[i] > 0.0 {
                    let a = if i == H2O { water_activity } else { 1.0 };
                    p += self.mole[i] * a * s.vapor_pressure(mid);
                }
            }
            if p * ATM < pressure_pa {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (freeze.max(0.0), hi)
    }
}
