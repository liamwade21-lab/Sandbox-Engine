//! The managed side of a body while US makes it (BC §3, §5.2, §5.6): the `Body` fields creation writes, the
//! `CompositionComponent` with its depots, and the managed hydrostatic model's two uses (the estimators' radius and
//! `Commit`), the uncompressed radius of small bodies, `UpdateRadius`, `SyncCompositionToBody` and `Initialize`.

use super::estimate::{density, PlanetPrototype, VOLUME_FACTOR};
use super::SurfaceGridSettings;
use crate::usim::config::G_LITERAL;
use crate::usim::materials::{
    core_temperature, layer_model_with, linear_mapping, material, materials, sphere_radius, surface_mass_cap,
    vapor_pressure, Material, MaterialBucket, PhaseEnum, HYDROGEN, INV_NUM_LAYERS, NUM_LAYERS,
};

/// BC §5.6: `UseHydrostaticModelForRadius`'s gate: at or below this interior mass a body takes the uncompressed
/// radius.
pub(super) const HYDROSTATIC_GATE: f64 = 7.349E+22;

/// One `MaterialDepot` (BC §5.2, `MaterialDepot.cs`), with its constructor's phase fractions.
#[derive(Clone, Copy, Debug)]
pub(super) struct Depot {
    pub material: &'static Material,
    pub mass: f64,
    pub surface_solid: f32,
    pub surface_liquid: f32,
    pub interior_solid: f32,
    pub interior_liquid: f32,
    pub used_in_hydrostatics: bool,
}

impl Depot {
    /// `MaterialDepot.SurfaceMass`: a grid material keeps up to 0.1 % of the body's `Mass` at the surface.
    fn surface_mass(&self, body_mass: f64) -> f64 {
        if !self.material.surface_simulated {
            return 0.0;
        }
        self.mass.min(surface_mass_cap(body_mass))
    }

    /// `MaterialDepot.InteriorMass`.
    pub fn interior_mass(&self, body_mass: f64) -> f64 {
        (self.mass - self.surface_mass(body_mass)).max(0.0)
    }

    /// `SurfaceGasFraction` / `InteriorGasFraction`: `Mathf.Clamp01(1 - solid - liquid)`.
    fn gas(solid: f32, liquid: f32) -> f32 {
        (1.0 - solid - liquid).clamp(0.0, 1.0)
    }

    /// BC §5.6 ECS hand-off (`Body.cs:3400-3412`): the depot as a `MaterialBucket`.
    pub fn bucket(&self) -> MaterialBucket {
        MaterialBucket {
            material_id: self.material.id,
            mass: self.mass,
            mass_loss_rate: 0.0,
            is_locked: false,
            phases: glam::Vec4::new(
                self.surface_solid,
                self.surface_liquid,
                Self::gas(self.surface_solid, self.surface_liquid),
                0.0,
            ),
            interior_phases: glam::Vec4::new(
                self.interior_solid,
                self.interior_liquid,
                Self::gas(self.interior_solid, self.interior_liquid),
                0.0,
            ),
        }
    }
}

/// The managed body during creation. `mass`, `radius`, `density` are `Body.Mass`, `Body.Radius`, `Body.Density`;
/// `*_value` are the composition's `UserValueLerp` values (never active during creation, so value = goal).
#[derive(Clone, Debug)]
pub(super) struct Managed {
    pub mass: f64,
    pub radius: f64,
    pub density: f64,
    /// `Composition.Depots` in insertion order (which `DepotList` and the ECS buckets follow).
    pub depots: Vec<Depot>,
    pub total_mass: f64,
    pub total_interior_mass: f64,
    pub mass_value: f64,
    pub radius_value: f64,
    pub density_value: f64,
    pub radius_tuning_factor: f64,
    pub needs_set_tuning_factor: bool,
    /// `Heat.StartingTemperature` once set (`OverrideStartingTemp`).
    pub starting_temperature: Option<f64>,
    /// `Celestial.Cohesion`.
    pub cohesion: f64,
    pub surface_grid: SurfaceGridSettings,
}

/// `Heat.SurfaceTemperature` of a body with no ECS entity yet (`HeatComponent.cs:112-121`): 0.
const NEW_BODY_SURFACE_TEMPERATURE: f64 = 0.0;

impl Managed {
    /// `new Body()` + `Celestial` (BC §3) with `Mass`, `Radius` and `Density` set.
    pub fn new(mass: f64, radius: f64, density: f64) -> Managed {
        Managed {
            mass,
            radius,
            density,
            depots: Vec::new(),
            total_mass: 0.0,
            total_interior_mass: 0.0,
            mass_value: 0.0,
            radius_value: 0.0,
            density_value: 0.0,
            radius_tuning_factor: 1.0,
            needs_set_tuning_factor: false,
            starting_temperature: None,
            cohesion: 0.0,
            surface_grid: SurfaceGridSettings::default(),
        }
    }

    /// BC §5.2: `CompositionComponent.AddMass(material, mass)`: a new depot only for a positive mass.
    pub fn add_mass(&mut self, id: i32, mass: f64) {
        if let Some(d) = self.depots.iter_mut().find(|d| d.material.id == id) {
            d.mass = if d.mass + mass > 0.0 { d.mass + mass } else { 0.0 };
        } else if mass > 0.0 {
            let material = material(id).expect("creation adds only the table's materials");
            self.depots.push(Depot {
                material,
                mass,
                surface_solid: 0.0,
                surface_liquid: 1.0,
                interior_solid: 0.0,
                interior_liquid: 1.0,
                used_in_hydrostatics: false,
            });
        }
    }

    /// BC §5.2: `AddMassFromCompositionFractions`: fraction `i` is `MaterialsByDensityDescending[i]`'s.
    pub fn add_mass_from_fractions(&mut self, fractions: &[f64], planet_mass: f64) {
        for (f, m) in fractions.iter().zip(materials()) {
            self.add_mass(m.id, f * planet_mass);
        }
    }

    /// BC §5.2: `UpdateTotalMass` (no material is `Hidden`); it also sets `Mass.Value`.
    pub fn update_total_mass(&mut self) {
        self.total_mass = 0.0;
        self.total_interior_mass = 0.0;
        for d in &self.depots {
            self.total_mass += d.mass;
            self.total_interior_mass += d.interior_mass(self.mass);
        }
        self.mass_value = self.total_mass;
    }

    /// BC §5.2: `PlanetPrototype.SetComposition`: the depots become `fraction × Body.Mass` each.
    pub fn set_composition(&mut self, proto: &PlanetPrototype) {
        self.depots.clear();
        for &(id, f) in &proto.abundances {
            self.add_mass(id, f * self.mass);
        }
        self.update_total_mass();
    }

    /// BC §5.2: `CompositionComponent.SetMass(m, sync: false)`: every depot scaled (an empty total shares equally).
    pub fn set_mass(&mut self, new_mass: f64) {
        if new_mass <= 0.0 {
            for d in &mut self.depots {
                d.mass = 0.0;
            }
            return;
        }
        if self.depots.is_empty() {
            return;
        }
        if self.total_mass == 0.0 {
            let share = new_mass / (self.depots.len() as f64).max(1.0);
            for d in &mut self.depots {
                d.mass = share;
            }
        } else {
            let scale = new_mass / self.total_mass;
            for d in &mut self.depots {
                d.mass *= scale;
            }
        }
        self.update_total_mass();
    }

    /// BC §5.2: `HydrostaticsModel.CalculateRadiusFromMassAndComposition(body, syncToBody)`: the managed model on the
    /// depots' interior masses (`CreateLayers`), the job's mass `TotalInteriorMass` and core temperature
    /// `CoreTemperature(Radius(TotalInteriorMass, Body.Density), Body.Density)`; 0 when no depot gets layers. With
    /// `sync` it commits (`Commit`).
    pub fn model_radius(&mut self, sync: bool) -> f64 {
        let cutoff = INV_NUM_LAYERS * self.total_interior_mass;
        let mut kept = 0.0;
        let interior: Vec<MaterialBucket> = self
            .depots
            .iter_mut()
            .map(|d| {
                let m = d.interior_mass(self.mass);
                d.used_in_hydrostatics = !(m < cutoff);
                if d.used_in_hydrostatics {
                    kept += m;
                }
                MaterialBucket { material_id: d.material.id, mass: m, ..Default::default() }
            })
            .collect();
        if kept == 0.0 {
            return 0.0;
        }
        let core = core_temperature(sphere_radius(self.total_interior_mass, self.density), self.density);
        let Some(model) = layer_model_with(&interior, cutoff, Some(self.total_interior_mass), core) else {
            return 0.0;
        };
        let top = model.radius[NUM_LAYERS - 1];
        if sync {
            let depot_of: Vec<usize> = model.sorted.iter().map(|s| s.bucket_index).collect();
            self.commit(top, &model.phase, &model.layer, &depot_of);
        }
        top
    }

    /// BC §5.2: `HydrostaticsModel.Commit` (what creation reads of it): the radius × tuning factor, the density, and
    /// each layered depot's interior phase fractions from its layers (`TotalInteriorMass / 100` each).
    fn commit(&mut self, top: f64, phase: &[PhaseEnum; NUM_LAYERS], layer: &[usize; NUM_LAYERS], depot_of: &[usize]) {
        self.mass_value = self.total_mass;
        if self.needs_set_tuning_factor {
            self.radius_tuning_factor = self.radius / top;
            self.needs_set_tuning_factor = false;
        }
        // `UserChangedComposition` is false during creation: `Radius.SetValueIfNotActive`, so `TargetRadius` (the
        // goal, before the ECS exists) is this value too.
        self.radius_value = top * self.radius_tuning_factor;
        self.density_value = density(self.total_mass, self.radius_value);
        let dm = self.total_interior_mass / NUM_LAYERS as f64;
        // `depotPhaseMasses`: x gas, y liquid, z solid (`phaseProfile[i] - 1`).
        let mut phase_masses = vec![[0.0f64; 3]; depot_of.len()];
        for l in 0..NUM_LAYERS {
            let slot = match phase[l] {
                PhaseEnum::Gas => 0,
                PhaseEnum::Liquid => 1,
                PhaseEnum::Solid => 2,
                // `PhaseEnum - 1` is outside the double3 for None and All: the layer solver never gives them.
                PhaseEnum::None | PhaseEnum::All => continue,
            };
            phase_masses[layer[l]][slot] += dm;
        }
        for (k, &d) in depot_of.iter().enumerate() {
            let [gas, liquid, solid] = phase_masses[k];
            let sum = gas + liquid + solid;
            let depot = &mut self.depots[d];
            depot.interior_solid = ((solid / sum) as f32).clamp(0.0, 1.0);
            depot.interior_liquid = ((liquid / sum) as f32).clamp(0.0, 1.0);
            // quirk kept (BC §5.2, `HydrostaticsModel.cs:795-805`): with no gas layers, fractions strictly between 0
            // and 1 are nudged up by one f32 step (`MathS.NextUp`).
            if gas == 0.0 {
                if depot.interior_solid > 0.0 && depot.interior_solid < 1.0 {
                    depot.interior_solid = next_up(depot.interior_solid);
                }
                if depot.interior_liquid > 0.0 && depot.interior_liquid < 1.0 {
                    depot.interior_liquid = next_up(depot.interior_liquid);
                }
            }
        }
    }

    /// BC §5.2: `HydrostaticEquilibriumRadius(forceRecompute: true)`: `UpdateComposition((float)SurfaceTemperature)`,
    /// then the committed model radius (`TargetRadius`).
    pub fn hydrostatic_equilibrium_radius(&mut self) -> f64 {
        self.update_composition(NEW_BODY_SURFACE_TEMPERATURE as f32);
        self.model_radius(true);
        self.radius_value
    }

    /// BC §5.6.1: `CalculateUncompressedRadialProfile`'s top radius, `cbrt(Σ InteriorMass_i / ReferenceDensitySolid_i
    /// / 4.18879...)` over the depots at or above the 1 % cutoff in `MaterialsByDensityDescending` order; those
    /// depots become all solid inside. `None` when no depot qualifies.
    fn uncompressed_radius(&mut self) -> Option<f64> {
        let cutoff = INV_NUM_LAYERS * self.total_interior_mass;
        let mut volume = 0.0;
        let mut top = None;
        for m in materials() {
            let body_mass = self.mass;
            let Some(d) = self.depots.iter_mut().find(|d| d.material.id == m.id) else { continue };
            let interior = d.interior_mass(body_mass);
            if interior < cutoff {
                continue;
            }
            volume += interior / m.extended.reference_density_solid;
            top = Some((volume / VOLUME_FACTOR).powf(1.0 / 3.0));
            d.interior_solid = 1.0;
            d.interior_liquid = 0.0;
        }
        top
    }

    /// BC §5.6.1: `UpdateComposition(T, applyVolatility)` during creation: the totals, each depot's surface phases
    /// at `T` (no volatile loss: the simulation is not running), and the cohesion (`CohesionMode` is `Simulated`).
    pub fn update_composition(&mut self, temperature: f32) {
        self.update_total_mass();
        let gravity = G_LITERAL * self.mass / (self.radius * self.radius);
        for i in 0..self.depots.len() {
            if self.depots[i].mass != 0.0 {
                self.update_phases(i, temperature, gravity);
            }
        }
        self.calculate_cohesion();
    }

    /// BC §5.6.1: `MaterialDepot.UpdatePhases(T)` (`Settings.EnablePhases` is on by default): the surface share's
    /// condensed part, solid below the triple point and liquid below the critical point.
    fn update_phases(&mut self, i: usize, temperature: f32, gravity: f64) {
        let body_mass = self.mass;
        let radius = self.radius;
        let d = &mut self.depots[i];
        if d.used_in_hydrostatics {
            return;
        }
        let p = &d.material.params;
        let surface = d.surface_mass(body_mass);
        let atmosphere = compute_atmosphere_mass(vapor_pressure(p, temperature) as f64, gravity, radius)
            .clamp(0.0, surface);
        let condensed = if surface > 0.0 { ((surface - atmosphere) / surface) as f32 } else { 0.0 };
        (d.surface_solid, d.surface_liquid) = if temperature < p.triple_point_temp {
            (condensed, 0.0)
        } else if temperature < p.critical_point_temp {
            (0.0, condensed)
        } else {
            (0.0, 0.0)
        };
    }

    /// mat §5.11: `CalculateCohesion`: each depot's cohesion, scaled down from its melting to its boiling point at
    /// `Heat.SurfaceTemperature` (0 during creation), mass-weighted over `Body.Mass`.
    fn calculate_cohesion(&mut self) {
        let mut sum = 0.0;
        for d in &self.depots {
            let p = &d.material.params;
            let f = linear_mapping(
                p.normal_melting_point as f64,
                p.normal_boiling_point as f64,
                1.0,
                0.0,
                NEW_BODY_SURFACE_TEMPERATURE,
            )
            .clamp(0.0, 1.0);
            sum += d.material.cohesion * f * d.mass;
        }
        self.cohesion = sum / self.mass;
    }

    /// BC §5.6.1: `UpdateRadius(force)`. Above the gate it only flags the model (nothing consumes the flag); at or
    /// below it the uncompressed radius × the tuning factor (set from `Body.Radius` when `NeedsSetTuningFactor`).
    fn update_radius(&mut self) {
        self.update_total_mass();
        if self.total_interior_mass > HYDROSTATIC_GATE {
            return;
        }
        if let Some(top) = self.uncompressed_radius() {
            if self.needs_set_tuning_factor {
                self.radius_tuning_factor = self.radius / top;
            }
            let r = top * self.radius_tuning_factor;
            if r > 0.0 {
                self.radius_value = r;
            }
        }
        self.mass_value = self.total_mass;
        if self.radius_value > 0.0 {
            self.density_value = density(self.total_mass, self.radius_value);
        }
    }

    /// BC §5.6.1: `SyncCompositionToBody`: mass and radius follow the composition only when they differ by 0.01 %
    /// or more; the density always.
    fn sync_to_body(&mut self) {
        if self.radius_value == 0.0 && self.radius != 0.0 {
            self.radius_value = self.radius;
        }
        if self.density_value == 0.0 {
            self.density_value = self.density;
        }
        if self.mass_value == 0.0 {
            self.mass_value = self.mass;
        }
        if (self.mass - self.mass_value).abs() >= self.mass * 0.0001 {
            self.mass = self.mass_value;
        }
        if (self.radius - self.radius_value).abs() >= self.radius * 0.0001 {
            self.radius = self.radius_value;
        }
        self.density = self.density_value;
    }

    /// BC §5.1: `CompositionComponent.ForceUpdate`.
    pub fn force_update(&mut self) {
        self.update_radius();
        self.sync_to_body();
    }

    /// BC §5.6.1: `CompositionComponent.Initialize` (from `Body.Initialize`). `SwitchStarType` is P7's.
    pub fn initialize(&mut self) {
        self.total_mass = self.mass;
        self.total_interior_mass = self.mass;
        if self.depots.is_empty() {
            self.add_mass(HYDROGEN, self.mass);
        }
        let t = self.starting_temperature.unwrap_or(NEW_BODY_SURFACE_TEMPERATURE);
        self.update_composition(t as f32);
        self.update_radius();
        self.sync_to_body();
    }
}

/// BC §5.6.1: `SurfaceAtmosphereUtils.ComputeAtmosphereMass`.
fn compute_atmosphere_mass(surface_pressure: f64, surface_gravity: f64, planet_radius: f64) -> f64 {
    let m = std::f64::consts::PI * 4.0 * planet_radius.powf(2.0) * surface_pressure / surface_gravity;
    if m <= 0.0 || surface_gravity <= 0.0 {
        0.0
    } else {
        m
    }
}

/// `MathS.NextUp(float)`.
fn next_up(v: f32) -> f32 {
    if v.is_nan() || v == f32::INFINITY {
        return v;
    }
    if v == 0.0 {
        return f32::from_bits(1);
    }
    let bits = v.to_bits() as i32;
    f32::from_bits(if v > 0.0 { bits + 1 } else { bits - 1 } as u32)
}
