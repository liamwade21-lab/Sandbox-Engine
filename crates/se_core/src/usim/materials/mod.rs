//! Materials: the 13 materials, buckets, phases, the hydrostatic and density radius, easing, the polytrope and the
//! bucket maths of material transfer (port guide §4 step 6; mat §3, §5.1-§5.9).
//!
//! This file holds the data types and the three systems' entry points; the maths is split by the spec's sub-steps:
//! `table` (the materials, tool-written), `phases` (§5.1, §5.2), `eos` (§5.3), `hydrostatic` (§5.4), `radius`
//! (§5.5, §5.7), `easing` (§5.6), `transfer` (§5.8), `polytrope` (§5.9) and `guard` (FR T1.3's radius/density guard).

mod easing;
mod eos;
mod expansion;
mod guard;
mod hydrostatic;
mod phases;
mod polytrope;
mod radius;
mod table;
#[cfg(test)]
mod table_gen;
mod transfer;

use glam::Vec4;

use crate::usim::atmosphere;
use crate::usim::ids::KillReason;
use crate::usim::world::{Command, CommandBuffer, UsWorld};

pub use table::{
    ARGON, CARBON_DIOXIDE, DEGENERATE_MATTER, HELIUM, HYDROGEN, IRON, METHANE, NITROGEN, OXYGEN, SILICATE,
    SULFUR_DIOXIDE, WATER, AMMONIA,
};

pub(crate) use easing::EASE_SPEED;
pub(crate) use expansion::expansion_system;
#[allow(unused_imports)]
pub(crate) use easing::set_bucket_mass;
pub(crate) use polytrope::core_temperature;
pub(crate) use radius::{radius_from_volume, sphere_radius};
pub(crate) use guard::{guard_density, guard_mass, guard_radius};
pub(crate) use hydrostatic::determine_celestial_type;
pub(crate) use hydrostatic::layer_model_with;
#[cfg(test)]
pub(crate) use hydrostatic::radius_from_composition;
// The maths later tasks call (collisions, fragments, temperature, the other ECS writers): drop the allow as they land.
#[allow(unused_imports)]
pub(crate) use phases::{evaluate_phase_diagram, interior_mass_fraction, surface_mass_cap, vapor_pressure};
pub(crate) use phases::linear_mapping;
#[allow(unused_imports)]
pub(crate) use transfer::{replace_material, transfer_material, transfer_material_to_fragment, MaterialTransfer};

/// `HydrostaticsModel.NumLayers` (mat §5.4, §6).
pub(crate) const NUM_LAYERS: usize = 100;

/// `HydrostaticsModel.InvNumLayers`, the f32 `0.01f` widened (mat §5, §6).
pub(crate) const INV_NUM_LAYERS: f64 = 0.01f32 as f64;

/// `FOURPI_F`: `(double)(float)(4π)`, as the C# writes it (mat §5).
pub(crate) const FOUR_PI_F: f64 = 12.566370964050293;

/// `PhaseEnum` (`PhaseEnum.cs`, a byte).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum PhaseEnum {
    #[default]
    None = 0,
    Gas = 1,
    Liquid = 2,
    Solid = 3,
    All = 4,
}

/// `DOTS.PhaseType` (a byte): the index into `MaterialBucket.Phases`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PhaseType {
    Solid = 0,
    Liquid = 1,
    Gas = 2,
    Plasma = 3,
}

/// `HydrostaticsModel.EosType` (mat §5.3). The 13 materials use only `BirchMurnaghan`, `Vinet` and `Polytropic`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum EosType {
    BirchMurnaghan = 0,
    Vinet = 1,
    HubbardMacFarlaneGas = 2,
    HubbardMacFarlaneIce = 3,
    HubbardMacFarlaneRock = 4,
    Iron = 5,
    Polytropic = 6,
}

/// `CelestialType` (`CelestialType.cs`; mat §5.4 `DetermineCelestialType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CelestialType {
    None,
    Prefab,
    BlackHole,
    Star,
    GasGiant,
    TerrestrialPlanet,
    Planetoid,
}

/// `MaterialParams` (mat §3.1): 22 × 4 bytes, the blob record and the GPU `_MaterialData` element (stride 88). As
/// `CreateBlobAsset` leaves it: `heat_capacity`, `molecular_weight`, `eos_type` and `reference_density_liquid` are
/// overwritten from the double fields (mat §3.1).
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct MaterialParams {
    pub liquid_density: f32,
    pub solid_density: f32,
    /// J/kg.
    pub heat_of_fusion: f32,
    /// J/kg.
    pub heat_of_vaporization: f32,
    /// J/(kg K).
    pub specific_gas_constant: f32,
    pub reference_temp: f32,
    pub reference_pressure: f32,
    /// K.
    pub normal_melting_point: f32,
    /// K.
    pub normal_boiling_point: f32,
    /// Pa.
    pub melting_point_pressure: f32,
    pub triple_point_temp: f32,
    pub triple_point_pressure: f32,
    pub critical_point_temp: f32,
    pub critical_point_pressure: f32,
    /// Pa.
    pub reference_high_pressure_point: f32,
    /// K.
    pub reference_high_pressure_melting_temperature: f32,
    pub reference_density_liquid: f32,
    pub snow_gas_threshold: f32,
    /// J/(mol K).
    pub heat_capacity: f32,
    /// g/mol.
    pub molecular_weight: f32,
    pub layer_depth: f32,
    /// `EosType` as an int.
    pub eos_type: i32,
}

/// `MaterialExtended` (mat §3.2), all f64.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialExtended {
    pub eos: EosType,
    pub reference_density_solid: f64,
    pub reference_density_liquid: f64,
    /// `MaterialData.Density`.
    pub reference_density_gas: f64,
    pub bulk_modulus_solid: f64,
    pub bulk_modulus_liquid: f64,
    pub bulk_modulus_derivative: f64,
    pub polytropic_constant: f64,
    pub adiabatic_index: f64,
    /// `HeatCapacity * 1000 / MolecularWeight`, J/(kg K): NaN for Degenerate Matter (0/0).
    pub specific_heat_capacity: f64,
    pub expansivity: f64,
    pub molecular_weight: f64,
    pub proton_number: f64,
    pub kinetic_radius: f64,
    pub greenhouse_emissivity: f64,
    pub greenhouse_exponent: f64,
}

/// One of US's materials: its id (`MaterialData.Hashcode`), its blobs and the fields creation reads (mat §3, §5.11).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// `MaterialData.Hashcode`, the `MaterialID` everywhere.
    pub id: i32,
    pub name: &'static str,
    /// `MaterialFlags.SurfaceSimulated` = `GridsEnabled`.
    pub surface_simulated: bool,
    /// Pa (`CalculateCohesion`, mat §5.11).
    pub cohesion: f64,
    pub params: MaterialParams,
    pub extended: MaterialExtended,
    /// `MaterialData.GPUColorParams` as serialized (rendering-surface.md §3; `MaterialColors.cs`).
    pub colors: MaterialColors,
    /// `MaterialData.GasIOR` (f32): the gas's refractive index, which `RayleighScatteringFactor` reads.
    pub gas_ior: f32,
}

/// `MaterialColors` (`MaterialColors.cs`), the colour record of a material as its asset serializes it: RGBA colours
/// (f32) and three factors. The surface grid's GPU record of the same name is made from it (`surface::records`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialColors {
    /// RGB absorption per kg/m, A the Rayleigh scattering strength.
    pub gas_color: [f32; 4],
    /// RGB absorption per kg/m, A the mean back-scatter distance.
    pub liquid_color: [f32; 4],
    /// RGB albedo, A the gas opacity.
    pub solid_color: [f32; 4],
    /// m: visibility through the liquid.
    pub liquid_back_scatter_distance: f32,
    /// As serialized (0 for every material); US replaces it with `rayleigh_scattering_factor` before the GPU sees it.
    pub rayleigh_scattering_factor: f32,
    pub atmosphere_opacity_factor: f32,
}

impl Material {
    /// `MaterialData.RayleighScatteringFactor` (`MaterialData.cs:235-258`): the serialized private field is never set
    /// (not serialized), so it is `RayleightScatteringFractionPerAtm()`: the fraction of 500 nm light a reference
    /// column of the gas at 293 K and 1 atm scatters, f64, cast to f32.
    pub fn rayleigh_scattering_factor(&self) -> f32 {
        let t = 293.0;
        let mw = self.extended.molecular_weight;
        let rho = 101325.0 * mw / (8.3144621 * t);
        let column = 10098.0;
        let wavelength = 500.0 * 1E-09;
        let mut n = rho / mw;
        n *= 6.02214086E+23;
        let sigma = 32.0 * 3.1415927410125732f64.powf(3.0) / (3.0 * f64::powf(wavelength, 4.0) * (n * n))
            * ((self.gas_ior - 1.0f32) as f64).powf(2.0);
        let k = n * sigma;
        (1.0 - ((0.0 - k) * column).exp()) as f32
    }
}

/// The material with this id (the blob hash maps' `TryGetValue`). Index = `MaterialsByDensityDescending` order.
pub fn material(id: i32) -> Option<&'static Material> {
    table::MATERIALS.iter().find(|m| m.id == id)
}

/// Every material in `MaterialsByDensityDescending` order (mat §3.2).
pub fn materials() -> &'static [Material] {
    &table::MATERIALS
}

/// One `MaterialBucket` buffer entry (mat §3.3).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialBucket {
    /// `MaterialData.Hashcode`.
    pub material_id: i32,
    /// kg.
    pub mass: f64,
    /// kg/s.
    pub mass_loss_rate: f64,
    pub is_locked: bool,
    /// Surface phases: x solid, y liquid, z gas, w plasma.
    pub phases: Vec4,
    /// x solid, y liquid share of the bucket in the hydrostatic layers (z is non-zero until the first hydrostatic run).
    pub interior_phases: Vec4,
}

impl MaterialBucket {
    /// mat §5.6: `MaterialBucket.SetMass(phase, m)`.
    pub fn set_mass(&mut self, phase: PhaseType, new_mass: f64) {
        let i = phase as usize;
        let num = self.mass * self.phases[i] as f64;
        let other = self.mass - num;
        let new_mass = crate::usim::config::math_max(new_mass, 0.0);
        self.mass = other + new_mass;
        if self.mass <= 0.0 {
            self.mass = 0.0;
            self.phases = Vec4::ZERO;
        } else {
            let scale = if other > 0.0 { (other / self.mass) as f32 } else { 0.0 };
            self.phases *= scale;
            self.phases[i] = (new_mass / self.mass) as f32;
        }
    }

    /// mat §5.6: `MaterialBucket.GetMass(phase)`.
    pub fn get_mass(&self, phase: PhaseType) -> f64 {
        self.mass * self.phases[phase as usize] as f64
    }
}

/// mat §5.7: `Mass = Σ buckets` in buffer order (`MassFromCompositionJob`, `ApplyMassRadiusDensityTargetJob`).
pub fn bucket_mass_sum(buckets: &[MaterialBucket]) -> f64 {
    let mut sum = 0.0;
    for b in buckets {
        sum += b.mass;
    }
    sum
}

/// `Composition` (mat §3.3). `Default` is `Body.cs:3104`'s: `Softness = 1`, everything else 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Composition {
    pub softness: f64,
    /// m²/kg.
    pub opacity: f64,
    pub gas_thickness: f64,
    pub moment_of_inertia: f64,
    pub tuning_factor: f64,
    pub total_mass_lost: f64,
    pub ablation_mass_loss: f64,
    pub profile_signature: f64,
    pub density_signature: f64,
    pub detailed_profile: bool,
    /// Not an ECS field: the managed `CompositionComponent.TotalMass` (its depots' total), `None` for a body with no
    /// managed composition (`Body.Composition == null`). Set when the depots are summed (creation, load, save:
    /// `UpdateTotalMass`), never from the buckets while running. `WriteECSDataSystem` writes it into `Mass` when a
    /// `PhysicsMass` edit dirties the mass (arch §5.7), so it can be stale.
    pub managed_total_mass: Option<f64>,
}

impl Default for Composition {
    fn default() -> Self {
        Composition {
            softness: 1.0,
            opacity: 0.0,
            gas_thickness: 0.0,
            moment_of_inertia: 0.0,
            tuning_factor: 0.0,
            total_mass_lost: 0.0,
            ablation_mass_loss: 0.0,
            profile_signature: 0.0,
            density_signature: 0.0,
            detailed_profile: false,
            managed_total_mass: None,
        }
    }
}

/// `Constitution` (mat §3.3; tidal §3), celestials only. `Default` has `SolidFraction = 1` (`Body.cs:3203`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constitution {
    pub solid_fraction: f64,
    /// Pa·s.
    pub viscosity: f64,
    /// Pa.
    pub cohesion: f64,
}

impl Default for Constitution {
    fn default() -> Self {
        Constitution { solid_fraction: 1.0, viscosity: 0.0, cohesion: 0.0 }
    }
}

/// `MassRadiusDensityTarget` (mat §3.3, §5.6), an enableable component: the goals are eased in **real** time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MassRadiusDensityTarget {
    pub mass_start: f64,
    pub mass_goal: f64,
    pub radius_start: f64,
    pub radius_goal: f64,
    pub density_start: f64,
    pub density_goal: f64,
    pub atmosphere_mass_goal: f64,
    pub mass_time: f32,
    pub radius_time: f32,
    pub density_time: f32,
    pub mass_active: bool,
    pub radius_active: bool,
    pub density_active: bool,
    pub atmosphere_active: bool,
    /// The component's enabled bit.
    pub enabled: bool,
}

impl MassRadiusDensityTarget {
    /// mat §5.6: `MassRadiusDensityTarget.SetMass` (the caller enables the component).
    pub fn set_mass(&mut self, current: f64, goal: f64) {
        self.mass_start = current;
        self.mass_goal = goal;
        self.mass_time = 0.0;
        self.mass_active = true;
    }

    /// mat §5.6: `MassRadiusDensityTarget.SetRadius`.
    pub fn set_radius(&mut self, current: f64, goal: f64) {
        self.radius_start = current;
        self.radius_goal = goal;
        self.radius_time = 0.0;
        self.radius_active = true;
    }

    /// mat §5.6: `MassRadiusDensityTarget.SetDensity`.
    pub fn set_density(&mut self, current: f64, goal: f64) {
        self.density_start = current;
        self.density_goal = goal;
        self.density_time = 0.0;
        self.density_active = true;
    }
}

/// mat §5.4: `CompositionSystem.SetNewRadius`: the radius eases from `current` to `goal`, and the target is enabled.
pub(crate) fn set_new_radius(current: f64, goal: f64, target: &mut MassRadiusDensityTarget) {
    target.set_radius(current, goal);
    target.enabled = true;
}

/// One `ProfilePoint` buffer entry (mat §3.3, §5.4): a hydrostatic layer, centre first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProfilePoint {
    pub radius: f64,
    pub mass: f64,
    pub pressure: f64,
    pub density: f64,
    pub temperature: f64,
    pub material_id: i32,
    pub phase: PhaseEnum,
}

/// `Polytrope` (mat §3.3, §5.9) with its `PolytropeLayer` buffer, which `PolytropeSystem` adds on its first update.
/// Every celestial that is not a black hole carries one (`Body.cs:3255`); all-zero until the system fills it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Polytrope {
    /// kg/m³.
    pub average_density: f64,
    pub total_mass: f64,
    pub moment_of_inertia: f64,
    pub layers_dirty: bool,
    /// m.
    pub atmosphere_height: f64,
    pub atmosphere_scale_height: f64,
    pub atmosphere_mass: f64,
    pub atmosphere_density: f64,
    pub atmosphere_speed_of_sound: f64,
    /// The `PolytropeLayer` buffer, centre first.
    pub layers: Vec<PolytropeLayer>,
}

/// One `PolytropeLayer` buffer entry (mat §3.3): f32 values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PolytropeLayer {
    pub radius: f32,
    pub density: f32,
    pub pressure: f32,
    pub temperature: f32,
    pub material_id: i32,
    pub phase: PhaseEnum,
}

// ---- Unity.Mathematics / C# semantics used here ----------------------------------------------------------------

/// Unity.Mathematics `math.max(float, float)`: `y` unless `y` is NaN or `x > y`.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub(crate) fn math_max_f32(x: f32, y: f32) -> f32 {
    if !y.is_nan() && !(x > y) {
        y
    } else {
        x
    }
}

/// Unity.Mathematics `math.min(float, float)`: `y` unless `y` is NaN or `x < y`.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub(crate) fn math_min_f32(x: f32, y: f32) -> f32 {
    if !y.is_nan() && !(x < y) {
        y
    } else {
        x
    }
}

/// Unity.Mathematics `math.clamp(double x, a, b)` = `max(a, min(b, x))`.
pub(crate) fn math_clamp(x: f64, a: f64, b: f64) -> f64 {
    crate::usim::config::math_max(a, crate::usim::config::math_min(b, x))
}

/// Unity.Mathematics `math.saturate(float)`.
pub(crate) fn math_saturate_f32(x: f32) -> f32 {
    math_max_f32(0.0, math_min_f32(1.0, x))
}

/// Unity.Mathematics `math.lerp(double x, double y, double s)` = `x + s * (y - x)`.
pub(crate) fn math_lerp(x: f64, y: f64, s: f64) -> f64 {
    x + s * (y - x)
}

/// C#'s `double.CompareTo`, used by the descending sorts (`other.X.CompareTo(X)`): NaN sorts below every number.
pub(crate) fn cs_compare(a: f64, b: f64) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if a < b {
        Ordering::Less
    } else if a > b {
        Ordering::Greater
    } else if a == b || (a.is_nan() && b.is_nan()) {
        Ordering::Equal
    } else if a.is_nan() {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

// ---- Systems ---------------------------------------------------------------------------------------------------

/// mat §5.6: `MassRadiusDensityTargetSystem` (before `CompositionSystem`; runs while paused too). Each enabled target
/// sets the mass at once and eases radius and density over `UserInterpolationSpeedInSeconds` of real time.
pub(crate) fn mass_radius_density_target_system(w: &mut UsWorld) {
    // US reads `Time.smoothDeltaTime`.
    let delta = w.frame.smooth_delta_time;
    let quirks = w.quirks;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let Some(target) = b.mass_radius_density_target.as_mut() else { continue };
        if !target.enabled {
            continue;
        }
        easing::apply_mass_radius_density_target(
            target,
            &mut b.radius.value,
            &mut b.density.value,
            &mut b.material_buckets,
            delta,
            EASE_SPEED,
            &quirks,
        );
    }
}

/// mat §5.1-§5.7: `CompositionSystem`, its jobs in schedule order (mat §4 item 4), body by body (no job reads another
/// body, so this equals job by job). Bodies whose buckets sum to ≤ 0 get `DestroyEntity { MassLoss }` through the
/// `PostIntegrator` buffer.
pub(crate) fn composition_system(w: &mut UsWorld) {
    let g = w.config.g;
    let quirks = w.quirks;
    let mut destroyed = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        // A sun that only shines has no `Composition` or buckets: no job's query has it.
        if b.is_light_only_sun() {
            continue;
        }
        // `UpdateMaterialPhaseJob` (mat §5.2).
        if let Some(t) = b.temperature {
            phases::update_material_phase(
                &mut b.material_buckets,
                t.surface,
                b.mass.value,
                b.radius.value,
                g,
                b.surface_materials.as_deref(),
                b.surface.is_some(),
            );
        }
        // `AtmosphereFromCompositionJob` (therm §5.10): this frame's surface temperature.
        if let (Some(atm), Some(t)) = (b.atmosphere.as_mut(), b.temperature)
            && b.n_body_member.is_some()
        {
            atmosphere::atmosphere_from_composition_job(atm, &b.material_buckets, b.mass.value, b.radius.value, t.surface, g);
        }
        hydrostatic::radius_from_composition(b, g);
        if radius::mass_from_composition(b, &quirks) {
            destroyed.push(id);
        }
        radius::radius_from_density(b);
        radius::gas_thickness(b);
    }
    // `AblationMassLossJob` (therm §5.12), after the chain's other jobs have run over every body: it reads the strongest
    // attractor's atmosphere of this frame.
    atmosphere::ablation_mass_loss_job(w);
    for id in destroyed {
        // `commands.AddComponent(DestroyEntity { MassLoss })`: sets the value if the body already has one.
        let kill = Box::new(|b: &mut crate::usim::body::Body| b.destroy_entity = Some(KillReason::MassLoss));
        w.queue(CommandBuffer::PostIntegrator, Command::EditBody(id, kill));
    }
}

/// mat §5.9: `DOTS.PolytropeSystem` (ungrouped, after `CollisionGroup`): `PolytropeJob`, then `AssignLayerMaterialsJob`.
pub(crate) fn polytrope_system(w: &mut UsWorld) {
    let g = w.config.g;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let (mass, radius, gas_thickness) = (b.mass.value, b.radius.value, b.composition.gas_thickness);
        let Some(p) = b.polytrope.as_deref_mut() else { continue };
        polytrope::polytrope_job(p, mass, radius, gas_thickness, g);
        polytrope::assign_layer_materials(p, &b.material_buckets, mass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::body::{Body, BodyKind, Tags};
    use crate::usim::config::Settings;
    use crate::usim::quirks::Quirks;
    use crate::usim::world::{write_ecs_data_system, BodyEdit};

    fn world() -> UsWorld {
        let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
        w.frame.delta_time = 1.0 / 60.0;
        w
    }

    /// A rocky planet as creation leaves it: buckets, the managed total, mass = Σ buckets.
    fn planet(iron: f64, silicate: f64) -> Body {
        let mut b = Body::new(BodyKind::Celestial);
        b.material_buckets = vec![
            MaterialBucket { material_id: IRON, mass: iron, ..Default::default() },
            MaterialBucket { material_id: SILICATE, mass: silicate, ..Default::default() },
        ];
        b.mass.value = iron + silicate;
        b.composition.managed_total_mass = Some(iron + silicate);
        b.radius.value = 6.0e6;
        b
    }

    fn live(w: &mut UsWorld, b: Body) -> crate::usim::ids::BodyId {
        let id = w.add_body(b).unwrap();
        w.try_init_bodies();
        id
    }

    #[test]
    fn physics_mass_edit_of_a_composed_body() {
        // arch §5.7: `WriteECSDataSystem` writes `Composition.TotalMass` (the depots' total, here from creation) for a
        // body with a managed composition, not the edited value, and leaves the buckets; the next `CompositionSystem`
        // puts the bucket sum back (mat §5.7). After a merge the buckets hold more than the managed total.
        let mut w = world();
        let id = live(&mut w, planet(1.5e24, 4.5e24));
        w.body_mut(id).unwrap().material_buckets[1].mass = 4.6e24;
        w.edit(id, BodyEdit::PhysicsMass(1e20)).unwrap();
        write_ecs_data_system(&mut w);
        let b = w.body(id).unwrap();
        assert_eq!(b.mass.value, 6.0e24, "the stale managed total, not 1e20");
        assert_eq!(bucket_mass_sum(&b.material_buckets), 1.5e24 + 4.6e24, "buckets untouched");
        composition_system(&mut w);
        assert_eq!(w.body(id).unwrap().mass.value, 1.5e24 + 4.6e24);
        // A body with no managed composition takes the edited value.
        let mut bare = Body::new(BodyKind::Celestial);
        bare.mass.value = 1e20;
        bare.radius.value = 1e5;
        let bare = live(&mut w, bare);
        w.edit(bare, BodyEdit::PhysicsMass(2e20)).unwrap();
        write_ecs_data_system(&mut w);
        assert_eq!(w.body(bare).unwrap().mass.value, 2e20);
    }

    #[test]
    fn target_mass_edit_scales_the_buckets() {
        // mat §5.6: `TargetMass` → `SetMass` and enable; the easing system scales every bucket in one frame and
        // `CompositionSystem` makes it the mass.
        let mut w = world();
        let id = live(&mut w, planet(1.5e24, 4.5e24));
        w.edit(id, BodyEdit::TargetMass(3.0e24)).unwrap();
        assert!(!w.body(id).unwrap().mass_radius_density_target.unwrap().enabled, "not before WriteECSDataSystem");
        write_ecs_data_system(&mut w);
        let t = w.body(id).unwrap().mass_radius_density_target.unwrap();
        assert!(t.enabled && t.mass_active);
        assert_eq!((t.mass_start, t.mass_goal), (6.0e24, 3.0e24));
        mass_radius_density_target_system(&mut w);
        let b = w.body(id).unwrap();
        assert_eq!((b.material_buckets[0].mass, b.material_buckets[1].mass), (1.5e24 * 0.5, 4.5e24 * 0.5));
        assert_eq!(b.mass.value, 6.0e24, "Mass follows at CompositionSystem");
        composition_system(&mut w);
        assert_eq!(w.body(id).unwrap().mass.value, 3.0e24);
        assert!(w.edit(id, BodyEdit::TargetMass(f64::NAN)).is_err());
        // A body without the component (a managed non-celestial, non-particle body) takes it as `PhysicsMass`.
        let mut other = Body::new(BodyKind::Other);
        other.mass.value = 1.0;
        other.radius.value = 1.0;
        let other = live(&mut w, other);
        w.edit(other, BodyEdit::TargetMass(5e-31)).unwrap();
        write_ecs_data_system(&mut w);
        assert_eq!(w.body(other).unwrap().mass.value, -5e-31, "through US's PhysicsMass setter");
    }

    #[test]
    fn mass_lags_and_empty_bodies_die() {
        // mat §4 item 4: within `CompositionSystem` the hydrostatic job reads the previous `Mass.value`, then the mass
        // becomes Σ buckets. A sum ≤ 0 queues `DestroyEntity { MassLoss }` on the PostIntegrator buffer (mat §7).
        let mut w = world();
        let mut b = planet(0.325 * 5.97219e24, 0.675 * 5.97219e24);
        b.tags.insert(Tags::SIMULATE_RADIUS);
        let id = live(&mut w, b);
        let old = w.body(id).unwrap().mass.value;
        for bucket in &mut w.body_mut(id).unwrap().material_buckets {
            bucket.mass *= 0.9;
        }
        composition_system(&mut w);
        let b = w.body(id).unwrap();
        assert_eq!(b.composition.profile_signature, hydrostatic::profile_signature(old, &b.material_buckets));
        assert_eq!(b.mass.value, bucket_mass_sum(&b.material_buckets));
        assert!(b.mass_radius_density_target.unwrap().radius_active, "the new hydrostatic radius eases in");
        assert!(!b.profile_points.is_empty());
        for bucket in &mut w.body_mut(id).unwrap().material_buckets {
            bucket.mass = 0.0;
        }
        composition_system(&mut w);
        assert_eq!(w.body(id).unwrap().destroy_entity, None, "the command plays with the PostIntegrator buffer");
        w.play_command_buffer(CommandBuffer::PostIntegrator);
        assert_eq!(w.body(id).unwrap().destroy_entity, Some(KillReason::MassLoss));
    }

    #[test]
    fn frames_set_the_tuning_factor_once() {
        // mat §5.4, §7: a body loaded with `DetermineTuningFactor` keeps its radius (goal = R[99] × R / R[99]); the
        // signal goes at the end of the frame, and the profile is not redone while nothing changes.
        let mut w = world();
        let mut b = planet(0.325 * 5.97219e24, 0.675 * 5.97219e24);
        b.radius.value = 6371010.0;
        b.tags.insert(Tags::SIMULATE_RADIUS | Tags::DETERMINE_TUNING_FACTOR);
        b.temperature.as_mut().unwrap().core = 5694.589;
        b.temperature.as_mut().unwrap().surface = 288.0;
        let id = w.add_body(b).unwrap();
        let input = || crate::usim::frame::FrameInput {
            delta_time: 1.0 / 60.0,
            smooth_delta_time: 1.0 / 60.0,
            speed: 0.0,
            budget: crate::usim::frame::SubstepBudget::Unbudgeted,
            fps: 60.0,
            tick_count: 0,
        };
        w.step_frame(input());
        let b = w.body(id).unwrap();
        assert!((b.composition.tuning_factor / 1.0187931364849385 - 1.0).abs() < 1e-6);
        assert!(!b.tags.contains(Tags::DETERMINE_TUNING_FACTOR));
        for _ in 0..60 {
            w.step_frame(input());
        }
        let b = w.body(id).unwrap();
        assert!((b.radius.value / 6371010.0 - 1.0).abs() < 1e-15, "{}", b.radius.value);
        assert!(!b.mass_radius_density_target.unwrap().enabled);
    }
}
