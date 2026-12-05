//! US's estimators (BC §5.1, §5.2): `SeedFromName`, the planet prototypes and their hints, `PropertyEstimate`'s
//! spin and albedo, and the three composition estimators with their oceans and atmospheres.

use super::managed::Managed;
use crate::usim::materials::{
    AMMONIA, ARGON, CARBON_DIOXIDE, HELIUM, HYDROGEN, IRON, METHANE, NITROGEN, OXYGEN, SILICATE, SULFUR_DIOXIDE, WATER,
};
use crate::usim::rng::DotNetRandom;

/// `Utilities.Volume`'s literal 4/3 π (BC §5).
pub(super) const VOLUME_FACTOR: f64 = 4.1887902047863905;

/// BC §5: `Utilities.Volume(R) = 4.1887902047863905 × R³`.
pub(super) fn volume(radius: f64) -> f64 {
    VOLUME_FACTOR * radius.powf(3.0)
}

/// BC §5: `Utilities.Density(M, R) = M / Volume(R)`.
pub(super) fn density(mass: f64, radius: f64) -> f64 {
    mass / volume(radius)
}

/// BC §5.2: `Utilities.SeedFromName` (`Utilities.cs:4008`): FNV-1a over the name's UTF-16 code units, as an `int`.
pub fn seed_from_name(name: &str) -> i32 {
    let mut num: i32 = -2128831035;
    for c in name.encode_utf16() {
        num ^= c as i32;
        num = num.wrapping_mul(16777619);
    }
    num
}

/// `PlanetTypeHint` (BC §5.2, `PlanetPrototype.cs:95-129`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PlanetTypeHint {
    Terrestrial,
    IceGiant,
    GasGiant,
}

/// BC §5.2: `PlanetPrototype.HintFromRadiusAndDensity`.
pub(super) fn hint_from_radius_and_density(radius: f64, density: f64) -> PlanetTypeHint {
    if !(radius < 12742020.0) && !(density > 2800.0) {
        if radius < 38226060.0 {
            return PlanetTypeHint::IceGiant;
        }
        return PlanetTypeHint::GasGiant;
    }
    PlanetTypeHint::Terrestrial
}

/// BC §5.2: `PlanetPrototype.HintFromMass`.
pub(super) fn hint_from_mass(mass: f64) -> PlanetTypeHint {
    if !(mass < 4.777752E+25) {
        if mass < 1.791657E+26 {
            return PlanetTypeHint::IceGiant;
        }
        return PlanetTypeHint::GasGiant;
    }
    PlanetTypeHint::Terrestrial
}

/// `PlanetPrototype` (BC §5.2): material fractions in the prototype's own order.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PlanetPrototype {
    pub abundances: Vec<(i32, f64)>,
}

impl PlanetPrototype {
    /// BC §5.2: `PlanetPrototype.FromHint` and the three prototypes.
    pub fn from_hint(hint: PlanetTypeHint) -> PlanetPrototype {
        let abundances = match hint {
            PlanetTypeHint::Terrestrial => vec![(SILICATE, 0.75), (IRON, 0.25)],
            PlanetTypeHint::IceGiant => vec![
                (HYDROGEN, 0.1),
                (HELIUM, 0.05),
                (WATER, 0.5),
                (METHANE, 0.2),
                (AMMONIA, 0.1),
                (SILICATE, 0.05),
            ],
            PlanetTypeHint::GasGiant => vec![(HYDROGEN, 0.8), (HELIUM, 0.15), (SILICATE, 0.05)],
        };
        PlanetPrototype { abundances }
    }

    /// BC §5.2: `PlanetPrototype.Normalize`.
    pub fn normalize(&mut self) {
        let mut sum = 0.0;
        for a in &self.abundances {
            sum += a.1;
        }
        for a in &mut self.abundances {
            a.1 /= sum;
        }
    }

    /// BC §5.2: `PlanetPrototype.Randomize`: each fraction × `NextRange(0.5, 1.5)`, then normalised.
    pub fn randomize(&mut self, rng: &mut DotNetRandom) {
        for a in &mut self.abundances {
            a.1 *= rng.next_range(0.5, 1.5);
        }
        self.normalize();
    }
}

/// BC §5.1: `PropertyEstimate.RotationPeriod(ρ)`: 2× to 100× the break-up period, skewed fast (`u²`).
pub(super) fn estimate_rotation_period(density: f64, rng: &mut DotNetRandom) -> f64 {
    // `Equations.Physics.Gravity.CriticalSpinRate(ρ) = sqrt(π 4 G ρ / 3)` with the literal G.
    let critical = (std::f64::consts::PI * 4.0 * 6.6740831E-11 * density / 3.0).sqrt();
    let p = std::f64::consts::PI * 2.0 / critical;
    let low = 2.0 * p;
    let high = 100.0 * p;
    let u = rng.next_double();
    u * u * (high - low) + low
}

/// BC §5.1: `PropertyEstimate.Albedo() = u³`.
pub(super) fn estimate_albedo(rng: &mut DotNetRandom) -> f64 {
    let u = rng.next_double();
    u * u * u
}

/// MathS.Lerp(double) (`MathS.cs:156`): clamped `to × v + from × (1 - v)`.
fn maths_lerp(from: f64, to: f64, value: f64) -> f64 {
    if value < 0.0 {
        return from;
    }
    if value > 1.0 {
        return to;
    }
    to * value + from * (1.0 - value)
}

/// BC §5.2: `LikelyHasOcean` (`Tweakables.debugRandomOceans` off): the draw is always made.
fn likely_has_ocean(m: &Managed, rng: &mut DotNetRandom) -> bool {
    rng.next_double() < 0.5 && m.mass >= 1.60054692E+23 && m.mass < 1.791657E+25
}

/// BC §5.2: `MakeRandomOcean`: a starting sea level of 0.6-0.8 elevation ranges.
fn make_random_ocean(m: &mut Managed, rng: &mut DotNetRandom) {
    m.surface_grid.override_starting_sea_level = true;
    m.surface_grid.starting_sea_level = rng.next_range(0.6, 0.8) as f32;
}

/// `SurfaceAtmosphereUtils.RandomAtmosphereMaterials`, in enum order.
const RANDOM_ATMOSPHERE_MATERIALS: [i32; 6] = [ARGON, SULFUR_DIOXIDE, OXYGEN, CARBON_DIOXIDE, NITROGEN, AMMONIA];

/// BC §5.2: `MakeRandomAtmosphere`: 1e4-3e5 Pa of three of the six random gases.
fn make_random_atmosphere(m: &mut Managed, rng: &mut DotNetRandom) {
    let sigma = rng.next_range(10000.0, 300000.0) / 9.80665;
    let total = std::f64::consts::PI * 4.0 * m.radius.powf(2.0) * sigma;
    // `GetRandomAtmosphereMaterials(3, rng)`: LINQ `OrderBy(_ => rng.Next())` draws every key first, in order, and
    // sorts stably.
    let mut keyed: Vec<(i32, i32)> = RANDOM_ATMOSPHERE_MATERIALS.iter().map(|&id| (rng.next(), id)).collect();
    keyed.sort_by_key(|k| k.0);
    let mut left = 1.0;
    for &(_, id) in keyed.iter().take(3) {
        let f = rng.next_range(0.0, left);
        m.add_mass(id, f * total);
        left -= f;
    }
}

/// BC §5.2: the ocean and atmosphere a Terrestrial estimate may get.
fn maybe_ocean(m: &mut Managed, hint: PlanetTypeHint, rng: &mut DotNetRandom) {
    if hint == PlanetTypeHint::Terrestrial && likely_has_ocean(m, rng) {
        make_random_ocean(m, rng);
        make_random_atmosphere(m, rng);
    }
}

/// BC §5.2, §8.1 column C: `EstimateCompositionAndMassFromRadius`'s loop with a fixed prototype in place of the
/// hint's randomised one (a rock of a given mix has no name, so no random factors and no ocean): the mass a
/// hydrostatic body of this radius has.
pub(super) fn estimate_composition_and_mass_from_radius(m: &mut Managed, proto: &PlanetPrototype) {
    m.density = 1000.0;
    m.total_mass = m.density * volume(m.radius);
    m.mass = m.total_mass;
    m.set_composition(proto);
    for _ in 0..5 {
        let rm = m.model_radius(false);
        m.set_mass(m.total_mass * (m.radius / rm).powf(3.0));
        m.density = density(m.total_mass, m.radius);
    }
    m.mass = m.total_mass;
}

/// BC §5.2: `EstimateCompositionFromMassAndRadius`: the hint's prototype, randomised by the name, its fractions
/// tilted five times until the managed model's radius matches.
pub(super) fn estimate_composition_from_mass_and_radius(m: &mut Managed, name: &str) {
    let mut rng = DotNetRandom::new(seed_from_name(name));
    m.total_mass = m.mass;
    m.density = density(m.mass, m.radius);
    let hint = hint_from_radius_and_density(m.radius, m.density);
    let mut proto = PlanetPrototype::from_hint(hint);
    proto.randomize(&mut rng);
    m.set_composition(&proto);
    for _ in 0..5 {
        // US logs an error when the model gives 0 and carries on; the NaNs that follow are caught at the edge.
        let rm = m.model_radius(false);
        let q = (rm / m.radius).powf(3.0);
        let n = proto.abundances.len();
        for (j, a) in proto.abundances.iter_mut().enumerate() {
            a.1 *= maths_lerp(1.0 / q, q, j as f64 / (n - 1) as f64);
        }
        proto.normalize();
        m.set_composition(&proto);
    }
    maybe_ocean(m, hint, &mut rng);
}

/// BC §5.2: `EstimateCompositionAndRadiusFromMass` (seeded by `DatabaseID`, else the name: a body made here has no
/// database id, so the name).
pub(super) fn estimate_composition_and_radius_from_mass(m: &mut Managed, name: &str) {
    let mut rng = DotNetRandom::new(seed_from_name(name));
    let hint = hint_from_mass(m.mass);
    let mut proto = PlanetPrototype::from_hint(hint);
    proto.randomize(&mut rng);
    m.set_composition(&proto);
    m.total_interior_mass = m.mass;
    m.total_mass = m.mass;
    m.density = 1000.0;
    m.radius_value = m.hydrostatic_equilibrium_radius();
    m.radius = m.radius_value;
    m.density = density(m.mass, m.radius);
    maybe_ocean(m, hint, &mut rng);
}
