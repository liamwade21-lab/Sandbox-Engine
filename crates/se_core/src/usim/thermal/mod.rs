//! Body temperature, single-point path (port guide §4 step 8; therm §5.1, §5.3, §5.5, §5.6): US's
//! `TemperatureSystem` with its jobs in their order: `HeatCapacityJob`, `DragPowerJob`, the impact map, `HeatingJob`
//! and `SinglePointTempJob`.
//!
//! Tier boundaries: star light arrives in `Temperature::stellar_flux` (`radiation`, therm §5.2) and nova light in
//! `nova_flux` (therm §5.9: `nova_flux` here, summed by `explosion`'s `ExplosionDragSystem`); the atmosphere's
//! greenhouse (`atmosphere`, therm §5.10) and an emitter's `Luminosity` (`radiation`) are read here; brown dwarfs'
//! fusion takes the brown-dwarf isochrone (`stars`, stars §5.8), a realistic star snaps towards its luminosity's
//! temperature (therm §5.6), and explosion shells heat by gas drag (therm §5.4, `drag_power_job`); tidal heating is
//! `tides`'. Grid bodies (therm §5.7, `surface`) take the surface grid's readback instead of the single-point step.

use glam::DVec3;

use crate::usim::config::{math_max, math_min, Settings};
use crate::usim::explosion::ExplosionShell;
use crate::usim::stars::lookup::{mass_age_gives_radius_temp_luminosity, BROWN_DWARFS};
use crate::usim::stars::STAR_MASS_LINE;
use crate::usim::ids::BodyId;
use crate::usim::materials::{
    core_temperature, determine_celestial_type, material, math_clamp, math_max_f32, radius_from_volume, CelestialType,
    EosType, MaterialBucket, MaterialParams, Polytrope, HYDROGEN, INV_NUM_LAYERS, SILICATE, WATER,
};
use crate::usim::quirks::Quirks;
use crate::usim::world::UsWorld;

/// `DOTS.Temperature` (therm §3.1): f32 temperatures, f64 power terms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Temperature {
    /// K.
    pub core: f32,
    /// K, the state variable.
    pub surface: f32,
    pub sea_level: f32,
    pub effective: f32,
    pub equilibrium: f32,
    /// W/m².
    pub stellar_flux: f32,
    pub nova_flux: f32,
    pub specific_heat_capacity: f32,
    pub surface_heat_capacity: f32,
    pub emissivity: f32,
    pub emissivity_factor: f32,
    /// K/s.
    pub heating_rate: f32,
    pub needs_initialization: bool,
    pub authored: bool,
    pub user_owns_surface_heat_capacity: bool,
    /// W.
    pub cmb_power: f64,
    pub fusion_power: f64,
    pub star_power: f64,
    pub supernova_power: f64,
    pub tidal_power: f64,
    pub atmosphere_power: f64,
    pub explosion_power: f64,
    pub ram_pressure_power: f64,
    pub laser_power: f64,
    pub impact_power: f64,
    pub radiated_power: f64,
    pub sensor_luminosity_watts: f64,
}

impl Temperature {
    /// therm §3.1 (`Temperature.cs:63`): `StarPower + SupernovaPower + RamPressurePower`.
    pub fn directional_power(&self) -> f64 {
        self.star_power + self.supernova_power + self.ram_pressure_power
    }

    /// therm §3.1 (`Temperature.cs:65`): `ExplosionPower + CMBPower + FusionPower`.
    pub fn non_directional_power(&self) -> f64 {
        self.explosion_power + self.cmb_power + self.fusion_power
    }

    /// therm §3.1 (`Temperature.cs:67`): `LaserPower + ImpactPower`.
    pub fn localized_power(&self) -> f64 {
        self.laser_power + self.impact_power
    }

    /// therm §3.1 (`Temperature.cs:69`). `AtmospherePower` is in none of the sums.
    pub fn surface_heating_power(&self) -> f64 {
        self.directional_power() + self.non_directional_power() + self.localized_power()
    }

    /// therm §3.1 (`Temperature.cs:71`): `TidalPower`.
    pub fn volume_heating_power(&self) -> f64 {
        self.tidal_power
    }

    /// therm §3.1 (`Temperature.cs:73`).
    pub fn total_heating_power(&self) -> f64 {
        self.surface_heating_power() + self.volume_heating_power()
    }

    /// therm §3.1: `Equilibrium - Effective` (f32).
    pub fn greenhouse_effect(&self) -> f32 {
        self.equilibrium - self.effective
    }
}

/// `Albedo` (therm §3.2), f32, 0..1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Albedo {
    pub value: f32,
}

/// therm §5.5: `HeatingJob.STEFAN_BOLTZMANN`.
const STEFAN_BOLTZMANN: f64 = 5.6704E-08;

/// kg: `TemperatureSystem.cs:486`'s brown-dwarf window starts here (stars §5.8).
const BROWN_DWARF_MASS: f64 = 2.46818E+28;

/// therm §5.5: `HeatingJob.energyHeatingRatio`, the share of an impact's energy that heats the primary.
const ENERGY_HEATING_RATIO: f64 = 0.1;

/// `(double)(float)PI`, as the C# writes it (therm, header).
const PI_F: f64 = 3.1415927410125732;

/// `HeatingJob`'s flags as `TemperatureSystem.OnUpdate` builds them (therm §5.1).
#[derive(Clone, Copy, Debug)]
struct HeatingFlags {
    enable_heating: bool,
    enable_cooling: bool,
    cmb_heating: bool,
    tidal_heating: bool,
    nova_heating: bool,
    star_heating: bool,
    atmosphere_heating: bool,
    fusion_heating: bool,
    ram_pressure_heating: bool,
    gas_drag_heating: bool,
    cmb_temperature_pow4: f64,
}

impl HeatingFlags {
    /// therm §5.1: each source is `Settings.Simulation.X & EnableHeating & EnableSurfaceHeating`.
    fn new(s: &Settings) -> HeatingFlags {
        let enable_heating = s.enable_heating;
        let gate = enable_heating & s.enable_surface_heating;
        HeatingFlags {
            enable_heating,
            enable_cooling: s.cooling_enabled,
            cmb_heating: s.cmb_heating & gate,
            tidal_heating: s.tidal_heating & gate,
            nova_heating: s.supernova_heating & gate,
            star_heating: s.star_heating & gate,
            atmosphere_heating: s.atmosphere_heating & gate,
            fusion_heating: s.fusion_heating & gate,
            ram_pressure_heating: s.ram_pressure_heating & gate,
            gas_drag_heating: s.gas_drag_heating & gate,
            cmb_temperature_pow4: s.cmb_temperature.powf(4.0),
        }
    }
}

/// `Atmosphere { Mass, Emissivity, Layers }` as `HeatingJob` reads it (therm §3.2).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct AtmosphereInput {
    mass: f64,
    emissivity: f64,
    layers: i32,
}

/// What `HeatingJob` reads besides `Temperature` (therm §5.5). An absent component is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct HeatingInputs {
    /// m.
    radius: f64,
    albedo: f32,
    /// `Composition.AblationMassLoss`, kg/s (written by P7's ablation job, therm §5.12; 0 until then).
    ablation_mass_loss: f64,
    /// `lengthsq(v - v_strongestAttractor)` when the body has a strongest attractor and both have a velocity.
    attractor_speed_sq: Option<f64>,
    atmosphere: Option<AtmosphereInput>,
    /// `Luminosity.Value`, W.
    luminosity: Option<f64>,
    /// `TidalEffects.Heating`, W.
    tidal_heating: Option<f64>,
    /// The brown-dwarf isochrone's temperature, when the body is in the brown-dwarf mass window and has an `Age` and
    /// the stellar blob exists.
    brown_dwarf_temperature: Option<f32>,
}

/// therm §5.1: `TemperatureSystem.OnUpdate`. Runs every frame, paused or not (no pause check, therm §4).
pub(crate) fn temperature_system(w: &mut UsWorld) {
    // `CreateBlackbodyBlob` and `SensorLuminosityJob` are rendering and UI only: not ported.
    let delta = w.state.advance_time;
    let flags = HeatingFlags::new(&w.settings);
    let g = w.config.g;
    let quirks = w.quirks;
    // therm §5.1 `BuildImpactMultiHashMapJob`: every `ImpactEvent`, keyed by its primary. US's parallel multi-map has
    // no fixed order; the port sums in rising pair index order.
    // `DragPowerJob`'s explosions: every shell (`ExplosionForce + Position + Velocity`), after this frame's growth.
    let shells: Vec<ExplosionShell> = w.explosions.shells.iter().map(|(_, s)| *s).collect();
    let impacts: Vec<(BodyId, f64)> = w
        .pairs
        .iter()
        .filter_map(|(_, p)| p.impact_event.as_ref())
        .filter_map(|e| Some((e.primary?, e.energy_per_step)))
        .collect();
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let attractor_speed_sq = b
            .orbital_info
            .strongest_attractor
            .and_then(|a| w.live_body(a))
            .map(|a| (b.velocity.value - a.velocity.value).length_squared());
        let Some(b) = w.body_mut(id) else { continue };
        // Every job's query has `NBodyMember` and `Temperature`.
        if b.n_body_member.is_none() {
            continue;
        }
        let surface_readback = b.surface_readback;
        // `TemperatureFromSurface` needs `Surface` and `SurfaceCleanup` and no `RadiationSource`; the grid's mean
        // surface temperature once a readback has arrived. (`SinglePointTempJob` is `WithNone<Surface>` only.)
        let emitter = b.tags.contains(crate::usim::body::Tags::RADIATION_SOURCE);
        let grid = b.surface.map(|s| {
            (b.surface_cleanup.is_some() && !emitter && s.readback_received).then_some(s.temperature_surface.z)
        });
        // therm §5.6: `StellarState { Initialized, Realistic }` with a `Luminosity` above 0 allow the star snap.
        let star_snap = b.stellar_state.is_some_and(|s| s.initialized && s.realistic) && b.luminosity.is_some_and(|l| l.value > 0.0);
        // stars §5.8, therm §5.5: a brown dwarf's (`2.46818e28 <= M < 1.4898359e29`, an `Age`) isochrone temperature;
        // the stellar blob exists from the first frame.
        let brown_dwarf_temperature = (b.mass.value >= BROWN_DWARF_MASS && b.mass.value < STAR_MASS_LINE).then(|| {
            mass_age_gives_radius_temp_luminosity(b.age.value, b.mass.value, &BROWN_DWARFS).temperature as f32
        });
        let Some(t) = b.temperature.as_mut() else { continue };
        // `HeatCapacityJob` needs a `MaterialBucket` buffer. The port has no "empty buffer" apart from "no buffer":
        // a body whose buffer is empty is skipped here, where US would give it the 500 J/(kg K) and slab defaults.
        if !b.material_buckets.is_empty() {
            heat_capacity_job(t, &b.material_buckets, b.mass.value, b.radius.value, b.density.value, b.polytrope.as_deref(), g);
        }
        drag_power_job(t, &shells, b.position.value, b.velocity.value, b.radius.value, flags.gas_drag_heating);
        let inputs = HeatingInputs {
            radius: b.radius.value,
            albedo: b.albedo.value,
            ablation_mass_loss: b.composition.ablation_mass_loss,
            attractor_speed_sq,
            // `Atmosphere { Mass, Emissivity, Layers }` (the greenhouse factor): last frame's, as `CompositionSystem`
            // rebuilds it later in the frame (therm §4).
            atmosphere: b.atmosphere.map(|a| AtmosphereInput { mass: a.mass, emissivity: a.emissivity, layers: a.layers }),
            // `Luminosity.Value` of emitters (therm §3.2, stars §5.8).
            luminosity: b.luminosity.map(|l| l.value),
            // `TidalEffects.Heating` (tidal §5.9, `DeformationHeatingSystem`, earlier in the frame).
            tidal_heating: b.tidal_effects.map(|t| t.heating),
            brown_dwarf_temperature,
        };
        let energies = impacts.iter().filter(|(primary, _)| *primary == id).map(|&(_, e)| e);
        heating_job(t, &inputs, energies, &flags, delta, &quirks);
        match (surface_readback, grid) {
            // The acceptance harness's recorded surface temperature (`Body::surface_readback`).
            (Some(recorded), _) => t.surface = recorded,
            // therm §5.7: `TemperatureFromSurface`: a grid body takes the GPU's mean once a readback has arrived, and
            // until then keeps its temperature (`SinglePointTempJob` is `WithNone<Surface>`).
            (None, Some(mean)) => {
                if let Some(mean) = mean {
                    t.surface = mean;
                }
            }
            (None, None) => single_point_temp_job(t, delta, star_snap, &quirks),
        }
        // `UpdateLuminosityJob` (therm §5.8) runs only on bodies with `Luminosity` and no `RadiationSource`: none.
    }
}

/// One of the three slab materials (always in the table).
fn slab_material(id: i32) -> &'static MaterialParams {
    &material(id).expect("the material table holds Water, Hydrogen and Silicate").params
}

/// therm §5.3: `HeatCapacityJob.Execute`: the mass-weighted specific heat, the slab heat capacity and the core
/// temperature.
fn heat_capacity_job(
    t: &mut Temperature,
    buckets: &[MaterialBucket],
    mass: f64,
    radius: f64,
    density: f64,
    polytrope: Option<&Polytrope>,
    g: f64,
) {
    let mut total_mass = 0.0;
    let mut gas_volume = 0.0;
    let mut heat_sum = 0.0;
    for bucket in buckets {
        let Some(m) = material(bucket.material_id) else { continue };
        let p = &m.params;
        // quirk kept (port guide §6.1): Degenerate Matter's heat capacity is 0 / 0 = NaN (f32), and so is the sum.
        heat_sum += (p.heat_capacity * 1000.0f32 / p.molecular_weight) as f64 * bucket.mass;
        total_mass += bucket.mass;
        let polytropic = p.eos_type == EosType::Polytropic as i32;
        let big_enough = bucket.mass >= INV_NUM_LAYERS * mass;
        gas_volume += if polytropic && big_enough { bucket.mass / p.reference_density_liquid as f64 } else { 0.0 };
    }
    t.specific_heat_capacity = (if total_mass > 0.0 { heat_sum / total_mass } else { 500.0 }) as f32;
    let celestial_type = determine_celestial_type(mass, radius, radius_from_volume(gas_volume), g);
    // quirk kept (port guide §6.1): the slab is a fixed "ocean" material, not the body's composition.
    let (slab, depth, rho) = match celestial_type {
        CelestialType::Star => (slab_material(HYDROGEN), 0.01 * radius, density),
        CelestialType::GasGiant => {
            let h = slab_material(HYDROGEN);
            match polytrope {
                // Every celestial has one (all zero until `PolytropeSystem` fills it: depth 0, and the floor wins).
                Some(p) => (h, p.atmosphere_height, p.atmosphere_density),
                None => (h, 1000.0, h.liquid_density as f64),
            }
        }
        CelestialType::TerrestrialPlanet | CelestialType::Planetoid => {
            let w = slab_material(WATER);
            (w, math_min(70.0, radius), w.liquid_density as f64)
        }
        _ => {
            let s = slab_material(SILICATE);
            (s, math_min(10.0, radius), s.solid_density as f64)
        }
    };
    if !t.user_owns_surface_heat_capacity {
        t.surface_heat_capacity =
            (depth * slab.heat_capacity as f64 * rho * 1000.0 / slab.molecular_weight as f64) as f32;
        if celestial_type == CelestialType::GasGiant {
            t.surface_heat_capacity = math_max_f32(t.surface_heat_capacity, 100000000.0);
        }
    }
    let star_or_giant = matches!(celestial_type, CelestialType::Star | CelestialType::GasGiant);
    match polytrope.and_then(|p| p.layers.first()) {
        Some(core) if star_or_giant => t.core = core.temperature,
        // quirk kept (port guide §6.1): `Core` is a radius and density formula, not a heat budget.
        _ => t.core = core_temperature(radius, density) as f32,
    }
}

/// therm §5.4: `DragPowerJob.Execute` (`:1273`): `ExplosionPower` is rebuilt every frame from the explosion shells
/// that touch the body, `1e-6 · ½ ρ_shell π_f r² |flow|³` each (`ExplosionForce::total_power`), only with
/// `GasDragHeating` (and `EnableHeating`, `EnableSurfaceHeating`). Shells in rising entity order.
fn drag_power_job(t: &mut Temperature, shells: &[ExplosionShell], pos: DVec3, vel: DVec3, radius: f64, gas_drag_heating: bool) {
    t.explosion_power = 0.0;
    if !gas_drag_heating {
        return;
    }
    for s in shells {
        if s.force.affects(s.position, pos, radius) {
            t.explosion_power += s.force.total_power(s.position, s.velocity, pos, vel, radius);
        }
    }
}

/// therm §5.9: one supernova shell's contribution to a body's `NovaFlux` (`ExplosionDragSystem.cs:229-232`): W/m²,
/// `(float)(L / (4π d² + 1e-6))` for a body whose centre is outside the shell centre's `r` (`d² > r²`), else 0.
pub(crate) fn nova_flux(luminosity: f64, centre: DVec3, pos: DVec3, radius: f64) -> f32 {
    let d2 = (pos - centre).length_squared();
    if d2 > radius * radius {
        (luminosity / (std::f64::consts::PI * 4.0 * d2 + 1E-06)) as f32
    } else {
        0.0
    }
}

/// therm §5.5: `HeatingJob.MultiLayerEmissivityFactor`, the N-layer greenhouse factor (C#'s unchecked ints).
fn multi_layer_emissivity_factor(emissivity: f64, num_layers: i32) -> f64 {
    let n = num_layers.max(1);
    let num = n.wrapping_mul(2).wrapping_sub(2) as f64 - n.wrapping_sub(2) as f64 * emissivity;
    let den = n.wrapping_mul(2) as f64 - n.wrapping_sub(1) as f64 * emissivity;
    num / den
}

/// therm §5.5: `HeatingJob.AbsorbedRadiationPower`.
fn absorbed_radiation_power(total_flux: f64, albedo: f64, radius: f64) -> f64 {
    let a = math_clamp(albedo, 0.0, 0.949999988079071);
    total_flux * PI_F * radius * radius * (1.0 - a)
}

/// therm §5.5, §7, FR T1.9: `HeatingJob`'s `T³` and `T⁴`, f32 products widened. With the fix, a product that overflows
/// f32 is taken in f64 instead, so every body below about 4.29e9 K is unchanged.
fn t3_t4(surface: f32, quirks: &Quirks) -> (f64, f64) {
    let t3 = surface * surface * surface;
    let t4 = t3 * surface;
    if quirks.t1_9_t4_overflow {
        // FR T1.9 fix: f64 only where the f32 value is not finite.
        let s = surface as f64;
        let t3 = if t3.is_finite() { t3 as f64 } else { s * s * s };
        let t4 = if t4.is_finite() { t4 as f64 } else { s * s * s * s };
        return (t3, t4);
    }
    // therm §5.5 (US): f32 overflow to +inf above about 4.29e9 K (T⁴) and 6.98e12 K (T³), kept.
    (t3 as f64, t4 as f64)
}

/// therm §5.5: `HeatingJob.Execute`: every power term, the equilibrium and effective temperatures, the linearised
/// implicit heating rate and the one-time initialisation. `impact_energies`: `EnergyPerStep` of every `ImpactEvent`
/// whose primary is this body.
fn heating_job(
    t: &mut Temperature,
    inp: &HeatingInputs,
    impact_energies: impl IntoIterator<Item = f64>,
    flags: &HeatingFlags,
    delta: f64,
    quirks: &Quirks,
) {
    let r2 = inp.radius * inp.radius;
    let a = std::f64::consts::PI * 4.0 * r2;
    let (t3, t4) = t3_t4(t.surface, quirks);
    let atm = inp.atmosphere.unwrap_or_default();
    let has_atm = inp.atmosphere.is_some();
    t.emissivity_factor =
        (if has_atm && atm.mass > 0.0 { multi_layer_emissivity_factor(atm.emissivity, atm.layers) } else { 0.0 }) as f32;
    let ef = t.emissivity_factor;
    t.atmosphere_power =
        if has_atm && flags.atmosphere_heating { ef as f64 * STEFAN_BOLTZMANN * t4 * a } else { 0.0 };
    t.cmb_power = if flags.cmb_heating { STEFAN_BOLTZMANN * a * flags.cmb_temperature_pow4 } else { 0.0 };
    // Every body has an `Albedo`.
    t.star_power = if flags.star_heating {
        absorbed_radiation_power(t.stellar_flux as f64, inp.albedo as f64, inp.radius)
    } else {
        0.0
    };
    t.supernova_power =
        if flags.nova_heating { absorbed_radiation_power(t.nova_flux as f64, inp.albedo as f64, inp.radius) } else { 0.0 };
    t.fusion_power = match inp.luminosity {
        Some(l) if flags.fusion_heating => l,
        _ => 0.0,
    };
    t.tidal_power = match inp.tidal_heating {
        Some(h) if flags.tidal_heating => h,
        _ => 0.0,
    };
    t.ram_pressure_power = 0.0;
    let mut brown_dwarf = 0.0f32;
    if let Some(tbd) = inp.brown_dwarf_temperature {
        brown_dwarf = tbd;
        // quirk kept (port guide §6.3): brown-dwarf fusion ignores `FusionHeating`.
        if flags.enable_heating {
            t.fusion_power = (1.0f32 - ef) as f64 * STEFAN_BOLTZMANN * tbd.powf(4.0) as f64 * a;
        }
    }
    if let Some(v2) = inp.attractor_speed_sq
        && flags.ram_pressure_heating
        && inp.ablation_mass_loss > 0.0
    {
        let fall_off = ((0.0f32 - t.surface) as f64 / 500.0).exp();
        t.ram_pressure_power = 0.5 * inp.ablation_mass_loss * v2 * fall_off;
    }
    t.impact_power = 0.0;
    // quirk kept (port guide §6.1): only the primary gets impact heat; the secondary gets nothing.
    for energy_per_step in impact_energies {
        t.impact_power += if delta > 0.0 { ENERGY_HEATING_RATIO * energy_per_step / delta } else { 0.0 };
    }
    // The thermal balance.
    let has_c = t.surface_heat_capacity > 0.0;
    let c = (if has_c { t.surface_heat_capacity } else { 1.0f32 }) as f64;
    let one_minus_ef = (1.0f32 - ef) as f64;
    let k = one_minus_ef * STEFAN_BOLTZMANN / c;
    let damp = 1.0 / (1.0 + 4.0 * k * t3 * delta);
    // quirk kept (port guide §6.1): `TidalPower` and `AtmospherePower` are left out of `q_in`.
    let q_in = t.surface_heating_power() / a;
    let q_out = k * c * t4 * (flags.enable_cooling as i32) as f64;
    t.radiated_power = if flags.enable_heating { q_out * a } else { 0.0 };
    let equilibrium = (if q_in >= 0.0 { (q_in / (one_minus_ef * STEFAN_BOLTZMANN)).powf(0.25) } else { 0.0 }) as f32;
    t.equilibrium = if flags.enable_heating { equilibrium } else { t.surface };
    let effective = (if q_in >= 0.0 { math_max((q_in / STEFAN_BOLTZMANN).powf(0.25), 0.0) } else { 0.0 }) as f32;
    t.effective = if flags.enable_heating { effective } else { t.surface };
    if brown_dwarf > 0.0 && flags.enable_heating {
        t.effective = brown_dwarf;
    }
    t.heating_rate = (if flags.enable_heating && has_c { (q_in - q_out) * damp / c } else { 0.0 }) as f32;
    // quirk kept (therm §7): the initialisation snap runs on a paused frame too (`delta` 0): a pending body takes its
    // equilibrium temperature even while the simulation stands still.
    if t.needs_initialization {
        match inp.luminosity {
            Some(l) if l > 0.0 => {
                t.surface = (l / (a * STEFAN_BOLTZMANN)).powf(0.25) as f32;
                t.needs_initialization = false;
            }
            _ if brown_dwarf > 0.0 => {
                t.surface = brown_dwarf;
                t.needs_initialization = false;
            }
            _ if flags.enable_heating && q_in > 0.0 => {
                let grey = math_max(one_minus_ef, 0.01);
                t.surface = (q_in / (grey * STEFAN_BOLTZMANN)).powf(0.25) as f32;
                t.needs_initialization = false;
            }
            // Otherwise it stays pending.
            _ => {}
        }
    }
    // Consumed once: it was summed into `q_in` above.
    // quirk kept (therm §7): on a paused frame (`delta` 0) the laser power is used up all the same, without heating.
    t.laser_power = 0.0;
}

/// therm §5.6: `SinglePointTempJob.Execute` (f32): the step with the −80 % floor, the overshoot clamp and the
/// realistic-star snap. `star_snap`: the body has an initialised realistic `StellarState` and `Luminosity > 0`.
// The fix's `!(delta > 0)` is FR's `delta > 0 ? … : 0` with NaN as "not running".
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn single_point_temp_job(t: &mut Temperature, delta: f64, star_snap: bool, quirks: &Quirks) {
    let mut dt = if quirks.t1_9_t4_overflow && !(delta > 0.0) {
        // FR T1.9 fix: no step while paused, so an f32-overflowed `HeatingRate` (±inf × 0) gives no NaN.
        0.0
    } else {
        // therm §5.6 (US).
        (t.heating_rate as f64 * delta) as f32
    };
    if t.surface + dt < 0.0 {
        dt = -0.8 * t.surface;
    }
    let cross_down = t.surface > t.equilibrium && t.surface + dt < t.equilibrium;
    let cross_up = t.surface < t.equilibrium && t.surface + dt > t.equilibrium;
    if cross_down | cross_up {
        dt = 0.8 * (t.equilibrium - t.surface);
    }
    let diff = t.equilibrium - t.surface;
    if star_snap && !t.authored && diff.abs() > 1.0 && dt.abs() < diff.abs() * 0.01 && delta > 0.0 {
        dt = 0.8 * diff;
    }
    t.surface += dt;
}

#[cfg(test)]
mod tests;
