//! Stars, white dwarfs, neutron stars and black holes (BC §5.7; the spec's "Making bodies"; stars §5.2's lookup):
//! each by US's own creation path, with an `Err` outside what BC §5.7 found safe.

use glam::DVec3;

use super::estimate::{density, seed_from_name};
use super::managed::Managed;
use super::{hand_off, positive, Extras, Spin};
use crate::usim::body::{Body, Tags};
use crate::usim::config::G_LITERAL;
use crate::usim::materials::{DEGENERATE_MATTER, HELIUM, HYDROGEN};
use crate::usim::quirks::Quirks;
use crate::usim::radiation::Luminosity;
use crate::usim::rng::DotNetRandom;
use crate::usim::stars::lookup::{
    adjust_property_fixed_mass, managed_mass_age_gives_radius_temp_luminosity, mass_age_gives_radius_temp_luminosity,
    Lookup, Table, CHANDRASEKHAR, FIT_LUMINOSITY, FIT_RADIUS, FIT_TEMPERATURE, SOLAR_LUMINOSITY, SOLAR_MASS,
};
use crate::usim::stars::{schwarzschild_radius, StarKind, StarType, StellarState, STAR_MASS_LINE};
use crate::usim::tides::{spin_only_steady_state, DeformationState};
use crate::usim::world::UsimError;

/// kg: 11 Msun. `create_star` refuses a mass at or above it (US's star would be lowered to the table's top and die on
/// its first evolution frame, BC §5.7 v21); a catalog star at or above it does not evolve (`database_to_star`).
pub const REALISTIC_STAR_LIMIT: f64 = 11.0 * SOLAR_MASS;
/// kg: 0.08 Msun, the lightest star `create_star` makes (the panel's range).
const LIGHTEST_THROWN_STAR: f64 = 0.08 * SOLAR_MASS;
/// kg: 0.1 Msun, below which `CreateStar` and `DatabaseToStar` make a `Regular` star a brown dwarf.
const BROWN_DWARF_LINE: f64 = 1.9891E+29;
/// s: `CreateStar`'s and `DatabaseToStar`'s 0.95 loop shrinks the age above this (3.98 yr), the mass below it.
const AGE_SHRINK_FLOOR: f64 = 125599248.0;
/// s: `DatabaseToStar`'s age for a star whose row has none (`DatabaseToBody.cs:236`: 4 Gyr).
pub const DEFAULT_STAR_AGE: f64 = 1.262304E+17;

/// The managed `MassAgeGivesRadiusTempLuminosity` with the 0.95 loop of `CreateStar` and `DatabaseToStar` (BC §5.7;
/// `BodyTools.cs:319-333`, `DatabaseToBody.cs:238-252`): the age shrinks
/// (above 3.98 yr), then the mass, until the lookup is not evolved. Ended by the table: below 3.98 yr every age is
/// the first block's and every mass under its heaviest row lives; a non-finite start never gets here (`Err`s first).
fn loop_until_alive(mut age: f64, mut mass: f64, table: &Table) -> (Lookup, f64, f64) {
    loop {
        let r = managed_mass_age_gives_radius_temp_luminosity(age, mass, table);
        if !r.evolved {
            return (r, age, mass);
        }
        if age > AGE_SHRINK_FLOOR {
            age *= 0.95;
        } else {
            mass *= 0.95;
        }
    }
}

/// `Utilities.StellarAgeFromMass(M)` (`Utilities.cs:1497`): s, from `u` = `ThreadSafeRandom.NextDouble()`.
fn stellar_age_from_mass(mass: f64, u: f64) -> f64 {
    let n = mass / SOLAR_MASS;
    let to = if !(n > 1.0) { 10.1 } else { -2.8 * n.log10() + 10.0 };
    // `MathS.Lerp(6.6, to, Math.Pow(x, 0.33))`, then `AgeLogYearstoSeconds`.
    let la = 6.6 + (to - 6.6) * u.powf(0.33);
    10.0f64.powf(la) * crate::usim::stars::lookup::YEAR
}

/// The ECS hand-off of a star (`Body.cs:3311-3333`, `IsStar`): `Luminosity = Celestial.Luminosity`,
/// `RadiationSource`, `StellarState { Realistic, Type, Initialized }`; the managed `Celestial` keeps the same two.
fn star_components(b: &mut Body, luminosity: f64, realistic: bool, ty: StarType) {
    if let Some(m) = b.managed.as_mut() {
        m.celestial_star.realistic = realistic;
        m.celestial_star.star_type = ty;
    }
    if b.mass.value >= STAR_MASS_LINE {
        b.luminosity = Some(Luminosity { value: luminosity });
        b.tags.insert(Tags::RADIATION_SOURCE);
        b.stellar_state = Some(StellarState { realistic, ty, initialized: true, ..Default::default() });
    }
}

/// A star body made from a managed body whose composition and state are set (`Body.Initialize`, the hand-off).
fn star_body(mut m: Managed, extras: Extras, luminosity: f64, realistic: bool, ty: StarType) -> Result<Body, UsimError> {
    m.initialize();
    let mut b = hand_off(m, extras)?;
    star_components(&mut b, luminosity, realistic, ty);
    Ok(b)
}

/// A star thrown by mass: US's `BodyTools.CreateStar(name, M)` (BC §5.7; `BodyTools.cs:301-346`, the "Random Main
/// Sequence Star" path). The age is `StellarAgeFromMass` with `age_draw` as its `ThreadSafeRandom.NextDouble()` (in
/// [0, 1)), then the 0.95 loop over the managed lookup keeps the star inside its row of the table; radius, luminosity
/// and age are the lookup's, hydrogen its whole mass, a period of `2246400 R / 6.955e8` s about +Y; below 0.1 Msun it
/// is a brown dwarf; it is realistic and evolves. Its surface temperature is US's: it snaps to its luminosity's on its
/// first frame. `Err`: a mass outside [0.08, 11) Msun or not finite (decided 2026-12-06: from 11 Msun US's star dies
/// at once, and between 11.05 and 11.99 the managed lookup gives some draws a red dwarf's radius and light); a draw
/// outside [0, 1); a (mass, draw) whose lookup gives a radius, luminosity or temperature that is not finite or not above
/// 0 (the managed lookup has no zero-denominator guard).
pub fn create_star(mass_kg: f64, age_draw: f64) -> Result<Body, UsimError> {
    let mass = positive(mass_kg, "mass")?;
    if !(LIGHTEST_THROWN_STAR..REALISTIC_STAR_LIMIT).contains(&mass) {
        return Err(UsimError::Rejected("mass", "a thrown star is 0.08 to 11 Msun (11 not included)"));
    }
    if !(0.0..1.0).contains(&age_draw) {
        return Err(UsimError::Rejected("age draw", "outside [0, 1)"));
    }
    let ty = if mass < BROWN_DWARF_LINE { StarType::BrownDwarf } else { StarType::Regular };
    let table = Table::of(ty, &Quirks::universe_sandbox());
    let (r, _, mass_out) = loop_until_alive(stellar_age_from_mass(mass, age_draw), mass, &table);
    if [r.radius, r.luminosity, r.temperature].iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return Err(UsimError::Rejected("mass", "the table gives this mass and age no finite star"));
    }
    let radius = r.radius;
    let mut m = Managed::new(mass_out, radius, density(mass_out, radius));
    m.add_mass(HYDROGEN, mass_out);
    let mut extras = Extras { age: r.out_age, ..Extras::default() };
    extras.set_spin(Some(DVec3::Y), 2246400.0 * radius / 695500000.0);
    star_body(m, extras, r.luminosity, true, ty)
}

/// A star of the catalog as a collision's target: US's `DatabaseToStar` (BC §5.7; `DatabaseToBody.cs:86-338`), the
/// spec's "A star as a target". Below 11 Msun it evolves (`EvolveOnStart`): its age (`age_s`; when the catalog has
/// none, US's fit, `DatabaseToBody.cs:216-233`: from `temperature_k`, then (still none, or evolved) from `radius_m`,
/// then from `luminosity_w`, each by `Adjust*FixedMass`, and 4 Gyr if all fail) and mass go through the 0.95 loop over
/// the managed lookup, its luminosity and age are the table's, and a radius tuning factor
/// keeps `radius_m` (the managed one: the ECS radius then eases to the table's at the sound speed, stars §5.4, as
/// US's catalog stars do). At or above 11 Msun it is a catalog star that does not evolve (`EvolveOnStart = 0`, as
/// US's Rigel and Betelgeuse): `radius_m`, `luminosity_w` and the age as given. Hydrogen and helium by
/// `System.Random(SeedFromName(name)).NextRange(0.72, 0.78)` (the Sun: 0.7381); the spin `spin` or the period
/// `2246400 R / 6.955e8` s about +Y; the spin-only steady shape with no cohesion. `Err`: a mass not above the star
/// line, anything not finite or not above 0, or a non-evolving star without `luminosity_w`. A non-evolving star with
/// no age takes 4 Gyr (US fits it the same way; no game star uses the age of one).
pub fn database_to_star(
    name: &str,
    mass_kg: f64,
    radius_m: f64,
    age_s: Option<f64>,
    luminosity_w: Option<f64>,
    temperature_k: Option<f64>,
    spin: Option<Spin>,
) -> Result<Body, UsimError> {
    let mut mass = positive(mass_kg, "mass")?;
    let radius_given = positive(radius_m, "radius")?;
    if mass <= STAR_MASS_LINE {
        return Err(UsimError::Rejected("mass", "a star must be above US's star line, 1.4898359e29 kg"));
    }
    for v in [age_s, luminosity_w, temperature_k].into_iter().flatten() {
        if !v.is_finite() {
            return Err(UsimError::NotFinite("age, luminosity or temperature"));
        }
    }
    let ty = if mass < BROWN_DWARF_LINE { StarType::BrownDwarf } else { StarType::Regular };
    let realistic = mass < REALISTIC_STAR_LIMIT;
    let table = Table::of(ty, &Quirks::universe_sandbox());
    // `if (item.Age < 1.0 && outAge < 1.0)`: no age (or under a second) is fitted, or 4 Gyr.
    let age = match age_s {
        Some(a) if a >= 1.0 => a,
        _ if realistic => fit_age(mass, radius_given, luminosity_w, temperature_k, &table),
        _ => DEFAULT_STAR_AGE,
    };
    let (radius, luminosity, age, tuning_factor) = if realistic {
        let (r, _, m) = loop_until_alive(age, mass, &table);
        mass = m;
        let tf = radius_given / r.radius;
        (r.radius * tf, r.luminosity, r.out_age, tf)
    } else {
        let l = positive(luminosity_w.ok_or(UsimError::Rejected("luminosity", "a star that does not evolve needs its own"))?, "luminosity")?;
        (radius_given, l, age, 1.0)
    };
    let mut m = Managed::new(mass, radius, density(mass, radius));
    m.radius_tuning_factor = tuning_factor;
    let x = if name == "Sun" { 0.7381 } else { DotNetRandom::new(seed_from_name(name)).next_range(0.72, 0.78) };
    m.add_mass(HYDROGEN, mass * x);
    m.add_mass(HELIUM, mass * (1.0 - x));
    let mut extras = Extras { age, ..Extras::default() };
    match spin {
        Some(s) => extras.set_spin(Some(s.axis), s.rotation_period_s),
        None => extras.set_spin(Some(DVec3::Y), 2246400.0 * radius / 695500000.0),
    }
    let mut b = star_body(m, extras, luminosity, realistic, ty)?;
    // `SteadyStateDeformation(CentrifugalForceTensor(ω), 0.0, M, R, ρ, 6.6740831E-11)`.
    let f = spin_only_steady_state(b.angular_velocity.value, 0.0, b.mass.value, b.radius.value, b.density.value, G_LITERAL);
    b.deformation_state = Some(Box::new(DeformationState::new(f)));
    b.tags.remove(Tags::STABILIZE_DEFORMATION);
    Ok(b)
}

/// `DatabaseToStar`'s age for a catalog star with none (`DatabaseToBody.cs:216-233`): the age fitted from the surface
/// temperature, then from the radius, then from the luminosity (each only above 1 and while no age, or evolved), each
/// fit at age 0; 4 Gyr if none gives one.
fn fit_age(mass: f64, radius: f64, luminosity: Option<f64>, temperature: Option<f64>, table: &Table) -> f64 {
    let (mut age, mut out_age, mut evolved) = (0.0, 0.0, false);
    let fits = [
        (temperature.unwrap_or(0.0), FIT_TEMPERATURE, true),
        (radius, FIT_RADIUS, false),
        (luminosity.unwrap_or(0.0), FIT_LUMINOSITY, false),
    ];
    for (value, col, first) in fits {
        // `SurfaceTemperature >= 1.0`, `Radius > 1.0`, `Luminosity > 1.0`.
        let given = if first { value >= 1.0 } else { value > 1.0 };
        if given && (first || out_age < 1.0 || evolved) {
            let v = match col {
                FIT_TEMPERATURE => value.log10(),
                FIT_LUMINOSITY => (value / SOLAR_LUMINOSITY).log10(),
                _ => value,
            };
            (evolved, out_age) = adjust_property_fixed_mass(0.0, mass, v, col, table);
            age = out_age;
        }
    }
    if age < 1.0 {
        DEFAULT_STAR_AGE
    } else {
        age
    }
}

/// The age at which a white dwarf or a neutron star of `mass_kg` shines `luminosity_w`, for a catalog body that has no
/// age: US's own fit, `AdjustLuminosityFixedMass` (`StellarFundamentalProperties.cs:918-920`), at age 0 as
/// `DatabaseToStar`'s fits run it (`DatabaseToBody.cs:216-233`), over the body's own table as US's luminosity setter
/// runs it with the mass locked (`StellarFundamentalProperties.cs:1850-1866`, the age taken only `if (!evolvedStar)`).
/// US's catalog path makes only stars of the ordinary table; this is its machinery for the two kinds it has no catalog
/// path for. The table is the one the body's evolution reads under `quirks` (`Table::of`: T3.5 changes the neutron
/// stars' light column), so the body made at that age shows the light from its first frame, as nearly as US's fit
/// inverts its lookup (exactly at a table age; within 7 % between two blocks for a neutron star). `Err`: a kind that
/// is neither, anything not finite or not above 0, or no age (evolved, as for every white dwarf of 1.3 Msun and more:
/// the fit, unlike the lookup, does not clamp the mass).
pub fn fit_compact_star_age(kind: StarKind, mass_kg: f64, luminosity_w: f64, quirks: &Quirks) -> Result<f64, UsimError> {
    let mass = positive(mass_kg, "mass")?;
    let luminosity = positive(luminosity_w, "luminosity")?;
    let ty = match kind {
        StarKind::WhiteDwarf => StarType::WhiteDwarf,
        StarKind::NeutronStar => StarType::NeutronStar,
        _ => return Err(UsimError::Rejected("kind", "only a white dwarf's or a neutron star's age is fitted by its light")),
    };
    // `Math.Log10(newValue / 3.846E+26)` (`StellarFundamentalProperties.cs:920`).
    let value = (luminosity / SOLAR_LUMINOSITY).log10();
    let (evolved, age) = adjust_property_fixed_mass(0.0, mass, value, FIT_LUMINOSITY, &Table::of(ty, quirks));
    if evolved || !age.is_finite() || age < 1.0 {
        return Err(UsimError::Rejected("luminosity", "the table has no age at which this mass shines so"));
    }
    Ok(age)
}

/// A white dwarf of a mass and an age: US has no factory; this is its pattern (BC §5.7, `TestSimulations2.cs:266-278`):
/// `StarType = WhiteDwarf`, radius, temperature and luminosity from the white-dwarf table at `age_s`, the age kept as
/// given. It starts at the table's temperature and snaps to its luminosity's on its first frame. `Err`: a mass above
/// 1.39 Msun (US's Chandrasekhar line: a Type Ia on its first frame) or not above 0, an age below 0 or where the
/// table says evolved, anything not finite.
pub fn create_white_dwarf(mass_kg: f64, age_s: f64) -> Result<Body, UsimError> {
    let mass = positive(mass_kg, "mass")?;
    if !age_s.is_finite() || age_s < 0.0 {
        return Err(UsimError::Rejected("age", "not finite or below 0"));
    }
    let age = age_s;
    if mass > CHANDRASEKHAR {
        return Err(UsimError::Rejected("mass", "a white dwarf above 1.39 Msun goes Type Ia at once"));
    }
    let r = mass_age_gives_radius_temp_luminosity(age, mass, &Table::of(StarType::WhiteDwarf, &Quirks::universe_sandbox()));
    if r.evolved || !(r.radius > 0.0) {
        return Err(UsimError::Rejected("age", "the white-dwarf table has no live star of this mass at this age"));
    }
    let m = Managed::new(mass, r.radius, density(mass, r.radius));
    let mut b = star_body(m, Extras { age, ..Extras::default() }, r.luminosity, true, StarType::WhiteDwarf)?;
    if let Some(t) = b.temperature.as_mut() {
        t.surface = r.temperature as f32;
    }
    Ok(b)
}

/// A neutron star: US's `BodyTools.CreateNeutronStar(M, age)` (BC §5.7; `BodyTools.cs:424-453`): mass, radius,
/// temperature and age from the neutron-star table (a mass under its lightest row is raised to it), `DayLength`
/// `day_length_hours` (US draws `Random.Range(1, 500)`), from the managed lookup as US's. US never sets its
/// `Celestial.Luminosity`, so it starts at 0 W and takes its light from its first evolution frame (with
/// `Quirks::t3_5_neutron_star_luminosity` as that switch says). `Err` where US returns null (a NaN radius, or
/// evolved: at or above 1.977 Msun), or for anything not finite or not above 0.
pub fn create_neutron_star(mass_kg: f64, age_s: f64, day_length_hours: f64) -> Result<Body, UsimError> {
    let mass = positive(mass_kg, "mass")?;
    if !age_s.is_finite() || age_s < 0.0 {
        return Err(UsimError::Rejected("age", "not finite or below 0"));
    }
    let day = positive(day_length_hours, "day length")?;
    let table = Table::of(StarType::NeutronStar, &Quirks::universe_sandbox());
    let r = managed_mass_age_gives_radius_temp_luminosity(age_s, mass, &table);
    if r.radius.is_nan() || r.evolved || !(r.radius > 0.0) {
        return Err(UsimError::Rejected("mass", "the neutron-star table has no live star of this mass at this age"));
    }
    let m = Managed::new(r.out_mass, r.radius, density(r.out_mass, r.radius));
    let mut extras = Extras { age: r.out_age, ..Extras::default() };
    // `Celestial.DayLength` = `RotationPeriod / 3600`; no axis: the orientation stays identity.
    extras.set_spin(None, day * 3600.0);
    // `CreateNeutronStar` (`BodyTools.cs:424-453`) leaves `Celestial.Luminosity` at 0.
    let mut b = star_body(m, extras, 0.0, true, StarType::NeutronStar)?;
    if let Some(t) = b.temperature.as_mut() {
        t.surface = r.temperature as f32;
    }
    Ok(b)
}

/// A black hole of a mass: US's `DatabaseToBlackHole` (BC §5.7; `DatabaseToBody.cs:57-79`): radius `0.99999 ×` its
/// Schwarzschild radius (literal G), all its mass `Degenerate Matter`. Its ECS hand-off (`Body.cs:3219-3333`) gives
/// it the `BlackHole` tag and none of a celestial's shape, tidal, fragmenting, atmosphere, polytrope or texture
/// components; above the star line also `Luminosity` (0), `RadiationSource` and a `StellarState`. `BlackHoleSystem`
/// then pins its radius and evaporates it (negligibly for any mass here). `Err`: a mass not finite or not above 0, or
/// at or below the hydrostatic gate, 7.349e22 kg, where US's managed `UpdateRadius` gives Degenerate Matter a NaN
/// radius (BC §5.6; far below the panel's 3 Msun).
pub fn database_to_black_hole(mass_kg: f64) -> Result<Body, UsimError> {
    let mass = positive(mass_kg, "mass")?;
    let radius = schwarzschild_radius(mass, G_LITERAL) * 0.99999;
    let mut m = Managed::new(mass, radius, density(mass, radius));
    m.add_mass(DEGENERATE_MATTER, mass);
    m.initialize();
    // quirk kept (port guide §6.1): Degenerate Matter's numbers make the managed cohesion NaN (0 / 0); the hand-off's
    // own finite check is the port's edge guard for made planets, so the value goes round it, kept as US has it (no
    // black hole has a shape or sheds, the only readers).
    let cohesion = m.cohesion;
    if cohesion.is_nan() {
        m.cohesion = 0.0;
    }
    let mut b = hand_off(m, Extras::default())?;
    if let Some(c) = b.constitution.as_mut() {
        c.cohesion = cohesion;
    }
    b.tags.insert(Tags::BLACK_HOLE);
    b.tags.remove(Tags::CAN_FRAGMENT | Tags::STABILIZE_DEFORMATION | Tags::TEXTURES);
    b.tidal_effects = None;
    b.deformation_state = None;
    b.atmosphere = None;
    b.polytrope = None;
    star_components(&mut b, 0.0, true, StarType::None);
    Ok(b)
}

