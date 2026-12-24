//! Ocean chemistry and near-surface material properties. See docs/ocean-liquid.md.
//! This consumes an existing sea. It never assigns oceans or draws from a planetary RNG.

use crate::{catalog::BodyRecord, climate::{ClimateTables, Completion}, proc_surface::ProcSurface, procgen::Rng};

mod mixture;
mod rheology;

#[cfg(test)]
mod tests;

/// Solvent mass fractions, largest first. Dissolved salts and suspended
/// grains are accounted for separately. Keep the list out of contact queries.
pub type Solvents = Box<[(&'static str, f32)]>;

/// SI except for dimensionless fractions and RGB coefficients (inverse metres).
/// Keep one immutable copy on the planet. A local sample needs no catalog lookup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Liquid {
    pub seed: u64,
    pub density_kg_m3: f32,
    /// Apparent dynamic viscosity including suspended minerals and local slush.
    pub viscosity_pa_s: f32,
    pub tension_n_m: f32,
    pub ior: f32,
    pub sound_m_s: f32,
    pub temperature_k: f32,
    pub freeze_k: f32,
    pub boil_k: f32,
    /// Relative ice cover at the surface, fading with depth in the crystal layer.
    pub ice: f32,
    /// Local boiling activity, not a fraction of the ocean lost.
    pub vapor: f32,
    /// Dissolved salt as a mass fraction in the brine (0.035 for seawater).
    pub salinity: f32,
    /// Particle loading relative to turbid coastal water.
    pub turbidity: f32,
    pub air_kg_m3: f32,
    pub pressure_pa: f32,
    /// Characteristic basin scale. Use actual terrain depth when available.
    pub depth_m: f32,
    /// Solvent mass fractions (salts excluded).
    pub water: f32,
    pub hydrocarbon: f32,
    /// RGB samples around 650, 550 and 450 nm, in that order.
    pub absorption: [f32; 3],
    pub scattering: [f32; 3],
}

impl Default for Liquid {
    /// Fresh water at 20 C and one atmosphere.
    fn default() -> Self {
        let p = mixture::brine(293.15, 0.0);
        Self {
            seed: 0, density_kg_m3: p.density, viscosity_pa_s: p.viscosity, tension_n_m: p.tension,
            ior: p.ior, sound_m_s: p.sound, temperature_k: 293.15, freeze_k: 273.15, boil_k: 373.15,
            ice: 0.0, vapor: 0.0, salinity: 0.0, turbidity: 0.0, air_kg_m3: 1.204,
            pressure_pa: ATM, depth_m: 1000.0, water: 1.0, hydrocarbon: 0.0,
            absorption: WATER_ABS, scattering: WATER_SCATTER,
        }
    }
}

const ATM: f32 = 101_325.0;
const WATER_ABS: [f32; 3] = [0.340, 0.0565, 0.0092];
const WATER_SCATTER: [f32; 3] = [0.0007, 0.0015, 0.0033];

fn valid(n: f32) -> Option<f32> {
    (n.is_finite() && n > 0.0).then_some(n)
}

/// Mass for surface physics and external tide sources. The legacy catalog path omits
/// MassKg and MassEarth. Changing its stored mass would also change binary orbits,
/// climate generation and terrain. Preserve resolved masses, including runtime edits,
/// but prefer an explicit mass to an asteroid density estimate or a projected Msini.
pub fn physical_mass_kg(body: &BodyRecord) -> f64 {
    let positive = |m: &f64| m.is_finite() && *m > 0.0;
    let resolved = Some(body.mass_kg).filter(positive).unwrap_or(0.0);
    if body.source == crate::catalog::RUNTIME_SOURCE || body.source == crate::climate::PROCEDURAL_SOURCE {
        return resolved;
    }
    let b = &body.block;
    let declared = b.f64("MassKg").filter(positive)
        .or_else(|| b.f64("MassEarth").map(|m| m * crate::units::EARTH_MASS_KG).filter(positive));
    let Some(kg) = declared else { return resolved };
    if resolved > 0.0 && b.f64_any(&["Mass", "MassSol", "MassJup"]).is_some() { resolved } else { kg }
}

/// Surface gravity in m/s². Leave the existing caller's fallback in control when the
/// catalog has neither a known mass nor a usable radius.
pub fn surface_gravity(body: &BodyRecord, radius_m: f64) -> Option<f32> {
    if !radius_m.is_finite() || radius_m <= 0.0 { return None; }
    valid((crate::units::G * physical_mass_kg(body) / radius_m.powi(2)) as f32)
}

fn smooth(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Liquid {
    /// Called only at system load. Prefer explicit ocean chemistry over a generated volatile
    /// inventory. Inert catalog oceans without composition get water as their carrier.
    pub fn for_body(
        body: &BodyRecord,
        surface: &ProcSurface,
        completion: Option<&Completion>,
        tables: Option<&ClimateTables>,
        pressure_atm: f32,
    ) -> Option<Self> {
        Self::resolve(body, surface, completion, tables, pressure_atm).map(|(liquid, _)| liquid)
    }

    /// Resolve the material and the exact ingredient list in the same pass.
    pub fn resolve(
        body: &BodyRecord,
        surface: &ProcSurface,
        completion: Option<&Completion>,
        tables: Option<&ClimateTables>,
        pressure_atm: f32,
    ) -> Option<(Self, Solvents)> {
        let block = &body.block;
        let ocean = block.sub("Ocean");
        let generated = completion.filter(|c| c.has_ocean);
        if surface.kind.is_giant() || block.bool("NoOcean").unwrap_or(false) || (ocean.is_none() && generated.is_none()) {
            return None;
        }
        let atmosphere = block.sub("Atmosphere").filter(|_| !block.bool("NoAtmosphere").unwrap_or(false));
        let pressure_pa = if block.bool("NoAtmosphere").unwrap_or(false) { 0.0 } else {
            valid(pressure_atm).unwrap_or(0.0).min(100_000.0) * ATM
        };
        let depth = ocean.and_then(|o| o.f64("Depth").or_else(|| o.f64("Height")))
            .or_else(|| block.sub("Surface").and_then(|s| s.f64("BumpOffset")))
            .and_then(|h| valid(h as f32 * 1000.0))
            .or_else(|| generated.and_then(|c| valid(c.ocean_depth_km * 1000.0)))
            .unwrap_or_else(|| (surface.bump_m as f32 * 0.5).max(10.0)).clamp(0.1, 1.0e6);
        let mix = mixture::Mixture::new(ocean, generated, tables);
        let formation = completion.and_then(|c| valid(c.t_surf))
            .or_else(|| valid(surface.temperature_k as f32))
            .unwrap_or_else(|| mix.reference_temperature()).clamp(1.0, 4000.0);
        let temperature = valid(surface.mean_temperature(completion)).unwrap_or(formation).clamp(1., 4000.);
        let air = if pressure_pa == 0.0 { 0.0 } else {
            atmosphere.and_then(|a| a.f64("Density")).and_then(|n| valid(n as f32))
                .or_else(|| completion.and_then(|c| valid(c.density_kg_m3))).unwrap_or_else(|| {
                    let mu = completion.and_then(|c| valid(c.molar_mass))
                        .or_else(|| atmosphere.and_then(mixture::gas_molar_mass)).unwrap_or(28.965);
                    pressure_pa * (mu * 0.001) / (8.314_463 * temperature)
                }).min(2000.0)
        };

        // Independent substreams. Preserve the planet's system and all terrain seeds.
        let seed = surface.seed;
        let rng = Rng::from_name(seed, "ocean");
        let sample = |tag| rng.fork(tag).f64() as f32;
        let g = surface_gravity(body, surface.radius_m).unwrap_or(9.81);
        let relief = (surface.bump_m as f32).max(surface.relief_m as f32).clamp(1.0, 1.0e5);
        let erosion = (relief / (relief + depth)) * (9.81 / g.max(0.1)).powf(0.22).clamp(0.4, 2.0);
        // A different climate mean may cover the sea in ice. It must
        // not reroll salinity or the volatile inventory or move a coast.
        let hot = smooth((formation - 270.0) / 78.0);
        let rocks = completion.map_or(0.5, |c| (c.composition[3] + c.composition[5]).clamp(0.0, 1.0));
        // Dissolution vs dilution and evaporation. Do not override specified chemistry.
        let salt = mix.salt.unwrap_or_else(|| {
            let concentration = (0.25 + 0.75 * rocks) * (0.35 + erosion) * (0.6 + 1.5 * hot);
            (0.002 + 0.095 * sample(1).powi(2) * concentration).min(0.22)
        });
        let salinity = if mix.water() > 0.0 { salt } else { 0.0 };
        let biology = if surface.has_life { 0.35 + 0.65 * sample(2) } else { 0.0 };
        let turbidity = ((0.04 + 0.96 * sample(3).powi(3)) * erosion * (0.25 + 0.75 * rocks)
            + 0.07 * biology + 0.006 * sample(4)).clamp(0.0, 1.0);
        let props = mix.properties(temperature, salinity, pressure_pa);
        let (freeze_k, boil_k) = mix.phase_limits(salinity, pressure_pa);
        let mut result = Self {
            seed, density_kg_m3: props.density, viscosity_pa_s: props.viscosity, tension_n_m: props.tension,
            ior: props.ior, sound_m_s: props.sound, temperature_k: temperature, freeze_k, boil_k, ice: 0.0, vapor: 0.0,
            salinity, turbidity, air_kg_m3: air, pressure_pa, depth_m: depth, water: mix.water(), hydrocarbon: mix.hydrocarbon(),
            absorption: [0.0; 3], scattering: [0.0; 3],
        };
        let grain_scattering = mix.minerals.suspend(&mut result);
        result.optics(biology, sample(5), sample(6), grain_scattering);
        Some((result.at_temperature(temperature), mix.solvents_by_mass()))
    }

    /// Density and dynamic viscosity together set the attenuation of short waves.
    pub fn kinematic_viscosity(self) -> f32 {
        self.viscosity_pa_s / self.density_kg_m3.max(1.0)
    }

    /// Absolute pressure in the shallow, incompressible column occupied by the player.
    pub fn pressure_at(self, depth_m: f32, gravity_m_s2: f32) -> f32 {
        self.pressure_pa + self.density_kg_m3 * depth_m.clamp(0.0, 1.0e6).max(0.0) * gravity_m_s2.clamp(0.0, 1.0e5).max(0.0)
    }

    /// Sample from the planet's original material, not from the preceding frame. No time
    /// accumulation or frame dependence. The smooth phase band represents variation within
    /// a patch (leads, frazil, and partial ice). Leave bulk buoyancy liquid under the ice.
    pub fn at_temperature(mut self, kelvin: f32) -> Self {
        let t = valid(kelvin).unwrap_or(self.temperature_k).clamp(1.0, 4000.0);
        if t != self.temperature_k {
            let old = mixture::brine(self.temperature_k, self.salinity);
            let new = mixture::brine(t, self.salinity);
            let delta = ((t - self.temperature_k) / self.temperature_k.max(1.0)).clamp(-0.45, 0.55);
            let ratio = |water: f32, other: f32| (other + (water - other) * self.water).clamp(0.035, 32.0);
            self.density_kg_m3 *= ratio(new.density / old.density, 1.0 - 0.26 * delta);
            self.sound_m_s *= ratio(new.sound / old.sound, 1.0 - 0.58 * delta);
            self.viscosity_pa_s *= ratio(new.viscosity / old.viscosity, (-4.2 * delta).exp());
            self.tension_n_m *= ratio(new.tension / old.tension, 1.0 - 1.1 * delta);
            self.ior = 1.0 + (self.ior - 1.0) * ratio((new.ior - 1.0) / (old.ior - 1.0), 1.0 - 0.26 * delta);
            self.air_kg_m3 *= (self.temperature_k / t).clamp(0.3, 3.0);
            self.temperature_k = t;
        }
        let width = (self.freeze_k * 0.008).clamp(0.2, 3.0);
        self.set_cover(smooth(0.5 + (self.freeze_k - t) / (2.0 * width)));
        self.vapor = (1.0 - self.ice) * smooth(0.5 + (t - self.boil_k) / (2.0 * width));
        self
    }

    fn optics(&mut self, biology: f32, sediment: f32, dissolved: f32, grain_scattering: f32) {
        // Molecular absorption, coloured dissolved organic matter and suspended grains are
        // independent. Shorter wavelengths scatter more; CDOM preferentially absorbs blue.
        let t = self.turbidity;
        let h = self.hydrocarbon;
        let w = self.water;
        let cdom = w * (0.004 + biology * (0.004 + 0.036 * dissolved) + t * 0.14);
        let slope = 0.013 + 0.006 * dissolved;
        let particles = 0.008 + grain_scattering + 0.008 * biology;
        for (i, nm) in [650.0f32, 550.0, 450.0].into_iter().enumerate() {
            let solvent = WATER_ABS[i] * w + [0.036, 0.018, 0.012][i] * h
                + [0.095, 0.035, 0.024][i] * (1.0 - w - h).max(0.0);
            let mineral = [0.032, 0.045, 0.105][i] * t * (0.6 + sediment);
            let haze = [0.008, 0.041, 0.11][i] * h * (0.2 + dissolved);
            self.absorption[i] = solvent + mineral + haze + cdom * (-slope * (nm - 450.0)).exp();
            let molecular = WATER_SCATTER[i] * (1.0 + self.salinity * 4.0);
            self.scattering[i] = molecular + particles * (550.0 / nm).powf(0.45 + sediment);
        }
    }
}
