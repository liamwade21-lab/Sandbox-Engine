//! Making a body the way US's own creation path makes one (the decompile's `body-creation.md`, "BC"; port guide
//! §9.5): a managed body is filled in (mass, radius, composition, spin, temperature, BC §5.1-§5.4), initialised
//! (`Body.Initialize`, BC §5.6.1) and handed to the ECS (BC §5.6.2), which is the [`Body`] returned, ready for
//! [`UsWorld::add_body`](crate::usim::UsWorld::add_body). The caller sets position and velocity afterwards.
//!
//! Four entry points: [`rock`] (a rock of a given size), [`from_mass_and_radius`] (a catalog body: the collision's
//! target), [`from_known_composition`] (bucket masses known: the golden-trace harness) and [`from_mass_and_mix`]
//! (US's `MakeBodyCompositionMass` / `MakeBodyMass`, the game's self-tests), which refuse stars and black holes. Those
//! are `stellar`'s (BC §5.7): [`create_star`] (a thrown star by mass), [`database_to_star`] (a catalog star as the
//! target), [`create_white_dwarf`], [`create_neutron_star`], [`database_to_black_hole`]; fragments are the
//! fragmentation task's.
//!
//! Every entry point takes `surface_temperature`: `Some(t)` is a `StartingTemperature` (the ECS `Temperature` starts
//! at `Surface = t`, `Authored`, and does not snap); `None` is US's own start for that path: a catalog planet
//! (`from_mass_and_radius` with a planet's name or a name US does not know) gets its row's temperature or
//! `MathS.Random.Range(290f, 300f)`; every other body is left with `NeedsInitialization` and snaps to its radiative
//! equilibrium on its first frame (therm §3.1). US's random draws never depend on the parameter.
//!
//! Files: `managed` (the managed body, its composition and the managed hydrostatic model), `estimate` (seeds,
//! prototypes, `PropertyEstimate`, the estimators), `known` and the tool-written `known_bodies` (US's database
//! rows), `orientation` (axis and spin), `launch` (BC §5.8).

mod appearance;
mod estimate;
mod known;
mod known_bodies;
#[cfg(test)]
mod known_bodies_gen;
pub mod launch;
mod managed;
mod orientation;
mod stellar;
#[cfg(test)]
mod stellar_tests;
#[cfg(test)]
mod tests;

use glam::DVec3;

pub use appearance::initialize_appearance;
pub(crate) use appearance::PendingAppearance;
pub use estimate::seed_from_name;
pub use known::{known_body, KnownBody, KnownKind};
pub use stellar::{
    create_neutron_star, create_star, create_white_dwarf, database_to_black_hole, database_to_star, fit_compact_star_age,
    DEFAULT_STAR_AGE, REALISTIC_STAR_LIMIT,
};

use appearance::Look;
use estimate::{
    density, estimate_albedo, estimate_composition_and_mass_from_radius, estimate_composition_and_radius_from_mass,
    estimate_composition_from_mass_and_radius, estimate_rotation_period, PlanetPrototype, PlanetTypeHint,
};
use managed::Managed;
use orientation::{angular_velocity_from_period, orientation_from_axis, SpinState};

use crate::usim::atmosphere::MagneticField;
use crate::usim::body::{Body, BodyKind, Tags};
use crate::usim::radiation::Luminosity;
use crate::usim::config::G_LITERAL;
use crate::usim::materials::{
    determine_celestial_type, material, sphere_radius, CelestialType, Constitution, IRON, SILICATE, WATER,
};
use crate::usim::rng::DotNetRandom;
use crate::usim::thermal::{Albedo, Temperature};
use crate::usim::tides::{spin_only_steady_state, DeformationState};
use crate::usim::world::UsimError;

/// A rock's material (the spec's "Making bodies").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RockMix {
    /// US's Terrestrial prototype (Silicate 0.75, Iron 0.25, BC §5.2) randomised once by `Randomize` with
    /// `System.Random(SeedFromName("Rock"))`: Silicate 0.6614706, Iron 0.3385294, the same on every call. (The bare
    /// 0.75 / 0.25 puts the iron's edge exactly on a layer boundary of the 100-layer model, where rounding decides the
    /// layer and the mass jumps by up to 1 % between nearly equal radii; US's prototypes are always randomised.)
    Rock,
    /// Pure iron.
    Iron,
    /// Pure water (ice at a new body's temperatures).
    Ice,
}

impl RockMix {
    /// BC §5.2: the mix as a prototype (Terrestrial's order: Silicate, then Iron).
    fn prototype(self) -> PlanetPrototype {
        match self {
            RockMix::Rock => {
                let mut p = PlanetPrototype::from_hint(PlanetTypeHint::Terrestrial);
                p.randomize(&mut DotNetRandom::new(seed_from_name("Rock")));
                p
            }
            RockMix::Iron => PlanetPrototype { abundances: vec![(IRON, 1.0)] },
            RockMix::Ice => PlanetPrototype { abundances: vec![(WATER, 1.0)] },
        }
    }
}

/// What [`from_mass_and_mix`] makes from a mass (BC §5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MassMix {
    /// `MakeBodyCompositionMass(mat, M)` (Iron, Ice) or `MakeBodyComposition(sim, M, 0, 0, rock, iron)` (the Rock mix).
    Rock(RockMix),
    /// `MakeBodyMass(M)`: `EstimateCompositionAndRadiusFromMass`, the hint's prototype randomised by the name.
    Estimated,
}

/// A spin given by the caller (BC §5.1): the axis in US's world frame and the period (s, negative = retrograde).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spin {
    pub axis: DVec3,
    pub rotation_period_s: f64,
}

/// US's session-wide random streams that catalog creation draws from where a row lacks a value (BC §5.1, §7):
/// `PropertyEstimate.Random` (albedo, spin) and `MathS.Random` (the elevation ratio, a planet's 290-300 K). Keep one
/// per session: the n-th body gets the n-th draws. `planet_appearance` is `PlanetAppearance.Random`, which a rocky
/// body's height maps are drawn from (fresh-rock.md §2.1; [`initialize_appearance`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreationRandom {
    pub property_estimate: DotNetRandom,
    pub maths: DotNetRandom,
    pub planet_appearance: DotNetRandom,
}

impl CreationRandom {
    /// After `ThreadSafeRandom.Seed = seed` (12345 in the golden captures): `Reseed` makes every stream
    /// `new System.Random(seed)` (`ThreadSafeRandom.cs:54-63`). US treats a seed of 0 as unset (a clock value).
    pub fn new(seed: i32) -> CreationRandom {
        CreationRandom {
            property_estimate: DotNetRandom::new(seed),
            maths: DotNetRandom::new(seed),
            planet_appearance: DotNetRandom::new(seed),
        }
    }

    /// Before any reseed: `PropertyEstimate.Random = new System.Random(42)` (`PropertyEstimate.cs:6`), and
    /// `MathS.Random = new System.Random()` (`MathS.cs:44`) and `PlanetAppearance.Random = new System.Random()`
    /// (`PlanetAppearance.cs:274`), which .NET seeds from `Environment.TickCount`: passed in.
    pub fn unseeded(tick_count: i32) -> CreationRandom {
        CreationRandom {
            property_estimate: DotNetRandom::new(42),
            maths: DotNetRandom::new(tick_count),
            planet_appearance: DotNetRandom::new(tick_count),
        }
    }
}

/// `SurfaceGridComponent`'s creation fields (BC §3), kept on the managed body for the surface tile (`surface`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceGridSettings {
    /// f32; 0 (the default) makes the elevation range `max(0 × R, 1) = 1 m`.
    pub elevation_to_radius_ratio: f32,
    /// In elevation ranges; -1 until `MakeRandomOcean`.
    pub starting_sea_level: f32,
    pub override_starting_sea_level: bool,
}

impl Default for SurfaceGridSettings {
    /// BC §3: `SurfaceGridComponent.cs:41, 162-164`.
    fn default() -> Self {
        SurfaceGridSettings { elevation_to_radius_ratio: 0.0, starting_sea_level: -1.0, override_starting_sea_level: false }
    }
}

/// What the ECS hand-off reads besides the composition: a code-made body's defaults are none of these (BC §5.3).
#[derive(Clone, Copy, Debug, Default)]
struct Extras {
    spin: SpinState,
    albedo: f64,
    age: f64,
    /// A catalog row's `MeanMolecularWeightDryAir`, `DegreesOfFreedom` and `MagneticField` (0 = the defaults).
    gas: (f64, f64),
    magnetic_field: f64,
    /// The appearance `AddBodyAppearance` gives (or none: a plain path's).
    look: Look,
}

impl Extras {
    /// BC §5.1: an axis (or none: the orientation stays identity) and the `RotationPeriod` setter.
    fn set_spin(&mut self, axis: Option<DVec3>, period: f64) {
        if let Some(axis) = axis {
            self.spin.rotation = orientation_from_axis(axis);
        }
        self.spin.angular_velocity = angular_velocity_from_period(period);
    }

    /// therm §3.2: a catalog row's atmosphere gas and magnetic field (`DatabaseToBody.cs:553-569`, `:742-751`).
    fn set_atmosphere(&mut self, k: &KnownBody) {
        self.gas = (k.mean_molecular_weight_dry_air, k.degrees_of_freedom);
        self.magnetic_field = k.magnetic_field;
    }
}

/// The public edge: a finite value above 0.
fn positive(value: f64, what: &'static str) -> Result<f64, UsimError> {
    if !value.is_finite() {
        return Err(UsimError::NotFinite(what));
    }
    if value <= 0.0 {
        return Err(UsimError::Rejected(what, "not above 0"));
    }
    Ok(value)
}

/// The public edge: a starting temperature is finite and not negative (US's setter ignores NaN).
fn starting_temperature(t: Option<f32>) -> Result<Option<f64>, UsimError> {
    match t {
        Some(t) if !t.is_finite() => Err(UsimError::NotFinite("surface temperature")),
        Some(t) if t < 0.0 => Err(UsimError::Rejected("surface temperature", "below 0 K")),
        t => Ok(t.map(f64::from)),
    }
}

/// Stars and black holes are made by `stellar`'s paths (BC §5.7): refused here (mat §5.4's thresholds).
fn not_stellar(mass: f64, radius: f64) -> Result<(), UsimError> {
    match determine_celestial_type(mass, radius, 0.0, G_LITERAL) {
        CelestialType::Star | CelestialType::BlackHole => {
            Err(UsimError::Rejected("mass", "stars and black holes: create_star, database_to_star, database_to_black_hole"))
        }
        _ => Ok(()),
    }
}

/// A rock of `radius_m` (the spec's "Making bodies"; BC §5.2, §8.1 column C): the mass a hydrostatic body of that
/// radius and mix has (`EstimateCompositionAndMassFromRadius`'s loop), then `Body.Initialize`. With `keep_radius`
/// the tuning factor is set from the radius (`NeedsSetTuningFactor`, as catalog moons have it), so the model's
/// radius equals `radius_m` and nothing eases; without it a small body starts at its uncompressed radius and eases
/// to the model's (BC §5.6). Spin, albedo, age and the elevation ratio are a code-made body's: 0. Its appearance is
/// the plain path's (no textures): its two random height maps come from [`initialize_appearance`] with the session's
/// stream (this function has none).
pub fn rock(radius_m: f64, mix: RockMix, keep_radius: bool, surface_temperature: Option<f32>) -> Result<Body, UsimError> {
    let radius = positive(radius_m, "radius")?;
    let temperature = starting_temperature(surface_temperature)?;
    let mut m = Managed::new(0.0, radius, 0.0);
    estimate_composition_and_mass_from_radius(&mut m, &mix.prototype());
    not_stellar(m.mass, m.radius)?;
    m.needs_set_tuning_factor = keep_radius;
    m.starting_temperature = temperature;
    m.initialize();
    hand_off(m, Extras::default())
}

/// A body of known mass and radius (BC §5.1: `DatabaseToPlanet`'s mass-and-radius branch; the collision's target).
/// A `name` US's database has with a composition of its own ([`known_body`]) takes that row: its composition (as its
/// table adds it), age, albedo, elevation ratio and spin. Any other name gets the type hint from radius and density,
/// the prototype randomised by `SeedFromName(name)` and `EstimateCompositionFromMassAndRadius`, with
/// `PropertyEstimate`'s albedo and spin and `MathS.Random`'s elevation ratio from `random`. A planet's, a moon's and
/// an unknown name's radius is kept: `NeedsSetTuningFactor` is set before the composition is first applied, as
/// `DatabaseToMoon` does it, so a body below the 7.349e22 kg gate keeps `radius_m` too (US's `DatabaseToPlanet` sets
/// it after `ForceUpdate`, so its small planets take the uncompressed radius). A Solar System object never gets it
/// (`DatabaseToSolarSystemObject`, `DatabaseToBody.cs:876-1010`): below the gate it takes the uncompressed radius and
/// eases to the model's, as R3a's Ceres does. `spin` replaces the row's or estimated spin. Every catalog path sets the
/// spin-only steady shape (`catalog_deformation`), so the body is not stabilised on its first frame.
/// With `surface_temperature: None` a planet (or an unknown name) starts at its row's temperature or 290-300 K; a
/// moon or SSO snaps (US gives a moon `(3.846e26 / (2.85e-6 a²))^¼` from its parent planet's semi-major axis `a`,
/// which the decoded tables do not carry, so a game that wants it passes it). A known row's height map is its
/// `Texture3` (Earth: `earth_height` at mix 1); a rocky body with no `Texture1` (a moon, an SSO, an unknown name) also
/// gets `Randomize`'s draws from `random.planet_appearance` ([`initialize_appearance`], done here).
pub fn from_mass_and_radius(
    name: &str,
    mass_kg: f64,
    radius_m: f64,
    spin: Option<Spin>,
    surface_temperature: Option<f32>,
    random: &mut CreationRandom,
) -> Result<Body, UsimError> {
    let mass = positive(mass_kg, "mass")?;
    let radius = positive(radius_m, "radius")?;
    let temperature = starting_temperature(surface_temperature)?;
    not_stellar(mass, radius)?;
    let mut m = Managed::new(mass, radius, 0.0);
    let mut extras = Extras::default();
    let given = spin.map(|s| (Some(s.axis), s.rotation_period_s));
    // The (mass, radius, density) the catalog path's `SteadyStateDeformation` reads (`catalog_deformation`).
    let known = known_body(name);
    if let Some(k) = known {
        extras.look = Look::catalog(k);
    }
    let shape_at = match known {
        Some(k) if k.kind == KnownKind::Planet => {
            extras.age = k.age;
            extras.set_atmosphere(k);
            k.add_composition(&mut m);
            m.needs_set_tuning_factor = true;
            m.force_update();
            m.density = density(m.mass, m.radius);
            extras.albedo = if k.albedo <= 0.0 { estimate_albedo(&mut random.property_estimate) } else { k.albedo };
            m.surface_grid.elevation_to_radius_ratio = elevation_ratio(k.elevation_to_radius_ratio, random);
            let (axis, period) = given.unwrap_or_else(|| k.spin(m.density, &mut random.property_estimate));
            extras.set_spin(axis, period);
            m.starting_temperature = Some(planet_starting_temperature(k.temperature, random));
            (m.mass, m.radius, m.density)
        }
        Some(k) => {
            // `DatabaseToMoon` (BC §5.1) and `DatabaseToSolarSystemObject` (BC §5.4): density, age, spin, then (moons)
            // the 0.5 albedo fallback, the elevation ratio, the composition. SSOs set no albedo.
            m.density = density(m.mass, m.radius);
            extras.age = k.age;
            extras.set_atmosphere(k);
            if k.kind == KnownKind::SolarSystemObject {
                m.surface_grid.elevation_to_radius_ratio = elevation_ratio(k.elevation_to_radius_ratio, random);
            }
            let (axis, period) = given.unwrap_or_else(|| k.spin(m.density, &mut random.property_estimate));
            extras.set_spin(axis, period);
            if k.kind == KnownKind::Moon {
                extras.albedo = if k.albedo <= 0.0 { 0.5 } else { k.albedo };
                m.surface_grid.elevation_to_radius_ratio = elevation_ratio(k.elevation_to_radius_ratio, random);
            }
            k.add_composition(&mut m);
            // `DatabaseToMoon` sets `NeedsSetTuningFactor` (`:798`); `DatabaseToSolarSystemObject` never does.
            m.needs_set_tuning_factor = k.kind == KnownKind::Moon;
            (m.mass, m.radius, m.density)
        }
        None => {
            estimate_composition_from_mass_and_radius(&mut m, name);
            m.needs_set_tuning_factor = true;
            m.force_update();
            m.density = density(m.mass, m.radius);
            extras.albedo = estimate_albedo(&mut random.property_estimate);
            m.surface_grid.elevation_to_radius_ratio = elevation_ratio(0.0, random);
            let (axis, period) =
                given.unwrap_or_else(|| (Some(DVec3::Y), estimate_rotation_period(m.density, &mut random.property_estimate)));
            extras.set_spin(axis, period);
            m.starting_temperature = Some(planet_starting_temperature(0.0, random));
            (m.mass, m.radius, m.density)
        }
    };
    // The caller's temperature replaces the path's own; the path's draws are made all the same.
    if temperature.is_some() {
        m.starting_temperature = temperature;
    }
    m.initialize();
    let mut b = hand_off(m, extras)?;
    catalog_deformation(&mut b, shape_at);
    initialize_appearance(&mut b, random);
    Ok(b)
}

/// tidal §5.7, BC §5.1: the catalog paths' `Celestial.Deformation = SteadyStateDeformation(CentrifugalForceTensor(ω),
/// Cohesion, M, R, ρ, 6.6740831E-11)` (`DatabaseToBody.cs:639, 841, 1002`), with the mass, radius and density the
/// body has at that point of its path (`at`: before `Body.Initialize`, so a Solar System object's catalog radius, not
/// its uncompressed one) and its spin and cohesion (fixed by its composition at creation). The setter clears
/// `NeedsStabilization`, so the body gets no `StabilizeDeformation` (`Body.cs:3239-3247`).
fn catalog_deformation(b: &mut Body, at: (f64, f64, f64)) {
    let cohesion = b.constitution.map_or(0.0, |c| c.cohesion);
    let (mass, radius, density) = at;
    let f = spin_only_steady_state(b.angular_velocity.value, cohesion, mass, radius, density, G_LITERAL);
    b.deformation_state = Some(Box::new(DeformationState::new(f)));
    b.tags.remove(Tags::STABILIZE_DEFORMATION);
}

/// BC §5.1 (`DatabaseToBody.cs:640-647`): a catalog planet's `StartingTemperature`, the row's if above 0, else
/// `MathS.Random.Range(290f, 300f)` (f32).
fn planet_starting_temperature(row: f64, random: &mut CreationRandom) -> f64 {
    if row > 0.0 {
        row
    } else {
        random.maths.range_f32(290.0, 300.0) as f64
    }
}

/// BC §5.1: a row's `ElevationToRadiusRatio`, or `MathS.Random.Range(0.001f, 0.003f)` when it is 0.
fn elevation_ratio(row: f32, random: &mut CreationRandom) -> f32 {
    if row == 0.0 {
        random.maths.range_f32(0.001, 0.003)
    } else {
        row
    }
}

/// A body whose bucket masses are known (BC §5.2 `SetKnownComposition` with the radius known; the golden-trace
/// harness rebuilds a recording's bodies with it): the depots are `buckets` (material id, kg) in the given order (a
/// recording's bucket order; `SetKnownComposition` adds them in `MaterialsByDensityDescending` order, which a caller
/// gets by passing them so), and the radius is kept as a loaded save keeps it (`NeedsSetTuningFactor`, BC §3).
/// Albedo and age are 0, as for a code-made body, and it has no appearance (`height_maps: None`: a recorded body's
/// comes with its save): set them on the returned body if needed.
pub fn from_known_composition(
    mass_kg: f64,
    radius_m: f64,
    buckets: &[(i32, f64)],
    spin: Option<Spin>,
    surface_temperature: Option<f32>,
) -> Result<Body, UsimError> {
    let mass = positive(mass_kg, "mass")?;
    let radius = positive(radius_m, "radius")?;
    let temperature = starting_temperature(surface_temperature)?;
    not_stellar(mass, radius)?;
    let mut m = Managed::new(mass, radius, density(mass, radius));
    for &(id, kg) in buckets {
        if material(id).is_none() {
            return Err(UsimError::Rejected("buckets", "a material id that is not one of US's"));
        }
        if !kg.is_finite() {
            return Err(UsimError::NotFinite("bucket mass"));
        }
        m.add_mass(id, kg);
    }
    m.needs_set_tuning_factor = true;
    let mut extras = Extras::default();
    if let Some(s) = spin {
        extras.set_spin(Some(s.axis), s.rotation_period_s);
    }
    m.starting_temperature = temperature;
    m.initialize();
    let mut b = hand_off(m, extras)?;
    b.height_maps = None;
    b.appearance_pending = None;
    Ok(b)
}

/// A body of a mass and a mix (BC §5.3: `MakeBodyCompositionMass`, `MakeBodyComposition`, `MakeBodyMass`): made at
/// `radius(M, 2800)`, then `Body.Initialize` (a small body takes its uncompressed radius) and, in its first frames,
/// the model's radius. `name` seeds `MassMix::Estimated` only. Spin, albedo, age and elevation ratio are 0. Its
/// sub-type is `Auto`, so its [`initialize_appearance`] makes one draw more than a rock's (draw 11).
pub fn from_mass_and_mix(name: &str, mass_kg: f64, mix: MassMix, surface_temperature: Option<f32>) -> Result<Body, UsimError> {
    let mass = positive(mass_kg, "mass")?;
    let temperature = starting_temperature(surface_temperature)?;
    let radius = sphere_radius(mass, 2800.0);
    not_stellar(mass, radius)?;
    let mut m = Managed::new(mass, radius, 2800.0);
    match mix {
        MassMix::Rock(RockMix::Rock) => {
            // `MakeBodyComposition(sim, M, h 0, water 0, rock, iron)` with the Rock mix: the zero shares add no depot.
            let p = RockMix::Rock.prototype();
            let (rock, iron) = (p.abundances[0].1, p.abundances[1].1);
            let sum = 0.0 + 0.0 + rock + iron;
            m.add_mass(IRON, mass * (iron / sum));
            m.add_mass(SILICATE, mass * (rock / sum));
        }
        MassMix::Rock(RockMix::Iron) => m.add_mass(IRON, mass),
        MassMix::Rock(RockMix::Ice) => m.add_mass(WATER, mass),
        MassMix::Estimated => estimate_composition_and_radius_from_mass(&mut m, name),
    }
    m.starting_temperature = temperature;
    m.initialize();
    hand_off(m, Extras { look: Look::code_made(), ..Extras::default() })
}

/// `StarSystem`'s line (`StarSystem.cs:135, :436`): a body of this mass or less loses its `Luminosity` and
/// `RadiationSource` (light-only-suns.md §5.4).
pub use crate::usim::stars::STAR_MASS_LINE;

/// A sun that only shines (light-only-suns.md §3.1; port guide §9.6; B8): `Position`, `Luminosity`,
/// `RadiationSource`, `NBodyMember` with its safe step at `f64::MAX`, `Mass` and `Radius`, and no other component: it
/// pulls on nothing (no `Attractor`), feels no gravity and never moves by itself (no `Attracted`, no Hermite tag),
/// collides with nothing (no `CanCollide`) and does not evolve (no `StellarState`). It lights and heats the other
/// bodies (therm §5.2, the surface grid's sources) and blows their atmospheres (therm §5.13). Add it with
/// `UsWorld::add_body`; move it with `BodyEdit::LightOnlySunPosition`. `Err` for a mass not above
/// [`STAR_MASS_LINE`] (US would take its light away in its first frame), a radius or luminosity not above 0, a
/// temperature below 0 or anything not finite. `temperature_k` is the star's (for the caller's drawing): no system
/// reads an emitter's temperature (light-only-suns.md §5.4), so the body carries none.
pub fn light_only_sun(
    mass_kg: f64,
    radius_m: f64,
    luminosity_w: f64,
    temperature_k: f64,
    position: DVec3,
) -> Result<Body, UsimError> {
    let mass = positive(mass_kg, "mass")?;
    if mass <= STAR_MASS_LINE {
        return Err(UsimError::Rejected("mass", "a sun must be above US's star line, 1.4898359e29 kg"));
    }
    let radius = positive(radius_m, "radius")?;
    let luminosity = positive(luminosity_w, "luminosity")?;
    if !temperature_k.is_finite() {
        return Err(UsimError::NotFinite("temperature"));
    }
    if temperature_k < 0.0 {
        return Err(UsimError::Rejected("temperature", "below 0 K"));
    }
    if !position.is_finite() {
        return Err(UsimError::NotFinite("position"));
    }
    let mut b = Body::new(BodyKind::LightOnlySun);
    b.mass.value = mass;
    b.radius.value = radius;
    b.position.value = position;
    b.position.previous_value = position;
    b.luminosity = Some(Luminosity { value: luminosity });
    Ok(b)
}

/// BC §5.6.2: the ECS hand-off (`Body.cs:3039-3450`) of a managed body after `Initialize`.
fn hand_off(m: Managed, extras: Extras) -> Result<Body, UsimError> {
    for (v, what) in [(m.mass, "mass"), (m.radius, "radius"), (m.density, "density")] {
        if !v.is_finite() || v <= 0.0 {
            return Err(UsimError::NotFinite(what));
        }
    }
    if m.depots.iter().any(|d| !d.mass.is_finite()) || !m.cohesion.is_finite() {
        return Err(UsimError::NotFinite("composition"));
    }
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = m.mass;
    b.radius.value = m.radius;
    b.age.value = extras.age;
    // `if (Density == 0.0) Density = Utilities.Density(Mass, Radius)`; it then stays as US computed it here.
    b.density.value = m.density;
    b.rotation.value = extras.spin.rotation;
    b.angular_velocity.value = extras.spin.angular_velocity;
    b.albedo = Albedo { value: extras.albedo as f32 };
    // therm §3.2: `WriteAtmosphereJob` copies the `Celestial`'s gas in (a catalog 0 is the default, 43.5 and 7), and
    // `MagneticField { FluxDensity = Celestial.MagneticField }` (`Body.cs:3209`).
    if let Some(atm) = b.atmosphere.as_mut() {
        let (mmw, dof) = extras.gas;
        if mmw != 0.0 {
            atm.mean_molecular_weight_dry_air = mmw;
        }
        if dof != 0.0 {
            atm.degrees_of_freedom = dof;
        }
    }
    b.magnetic_field = Some(MagneticField { flux_density: extras.magnetic_field });
    if let Some(t) = m.starting_temperature {
        // `OverrideStartingTemp`: `Surface = (float)StartingTemperature`, `Effective` and `Equilibrium` from the new
        // managed body (0), `Authored`, and no `NeedsInitialization`, so it does not snap.
        b.temperature = Some(Temperature { surface: t as f32, authored: true, ..Default::default() });
    }
    // `RadiusFollowsComposition` (`simulateRadius` defaults true; not a prefab).
    b.tags.insert(Tags::SIMULATE_RADIUS);
    if m.needs_set_tuning_factor {
        b.tags.insert(Tags::DETERMINE_TUNING_FACTOR);
    }
    // `Constitution { SolidFraction 1, Viscosity: Celestial.Viscosity (1e13 by default), Cohesion }`.
    b.constitution = Some(Constitution { solid_fraction: 1.0, viscosity: 10000000000000.0, cohesion: m.cohesion });
    // `Attractor { useJ2 = J2Enabled, j2value = J2 }`: `J2Enabled` is false for a new body and the `J2` getter then
    // gives 0, whatever the row's J2 (`Body.cs:1316-1365`).
    if let Some(a) = b.attractor.as_mut() {
        a.use_j2 = false;
        a.j2value = 0.0;
    }
    b.material_buckets = m.depots.iter().map(|d| d.bucket()).collect();
    b.composition.managed_total_mass = Some(m.total_mass);
    // BC §5.9, seeding.md: the `Surface` component (elevation range from `surface_grid` and the radius, `PendingSeaLevel`
    // from the starting sea level) is attached when the body's entity is made (`UsWorld::add_body`, then
    // `surface::on_entity_created` at `TryInitBodies`), as `Body.cs:3258` does, and only with `Settings::surface_grid`.
    if let Some(managed) = b.managed.as_mut() {
        managed.surface_grid = m.surface_grid;
    }
    // `AddBodyAppearance`, then `Body.Initialize`'s `AppearanceComponent.Initialize` (fresh-rock.md §2).
    appearance::give(&mut b, &m, extras.look);
    Ok(b)
}
