//! Stars (port guide §2 tier 3, §4 step 18; stars = the decompile's `docs/systems/stars-and-black-holes.md`, §5.1-§5.6;
//! architecture-throw.md B8): the isochrone tables and their lookup (`lookup`, the tool-written `table`), and US's
//! four live star systems, each called only from `frame` at its place in `data/t01/order.txt`:
//! - `star_system` (`StarSystem`, §5.3): a body past the star line gets `Luminosity`, `RadiationSource` and a
//!   `StellarState`, and loses them below it;
//! - `stellar_evolution_system` (`evolution`, §5.4): a realistic star's radius and luminosity from the tables;
//! - `stellar_collision_system` (`collision`, §5.5): a violent hit triggers a supernova, a gentle one eases the star;
//! - `stellar_death_system` (`death`, §5.6): an evolved or triggered star becomes a white dwarf, a Type Ia supernova
//!   (the body is deleted) or a Type II (a neutron star or black hole once the shell passes its old surface). The
//!   supernova's shell is `explosion`'s (`explosion::spawn_nova`), its light curve is `ExpandExplosionSystem`'s.
//!
//! `TriggerNovaSystem` has no work (only the UI's supernova tool makes a `TimedSupernova`), nor `MagneticJetSystem`
//! (pulsar jets are particles for the look, `MagneticJetSystem.cs`; no physics), nor `LuminosityTargetSystem`
//! (`radiation`'s module doc). What a game reads of a star: [`StarKind::of`], `Body::luminosity` and the surface
//! temperature (`Body::temperature`); a supernova is in the frame's report (`ReportEvent::Supernova`, `SupernovaLight`,
//! and the shell's `ShellDissipated`).

mod collision;
mod death;
mod evolution;
pub(crate) mod lookup;
mod table;
#[cfg(test)]
mod table_gen;
#[cfg(test)]
pub(crate) mod scenes;
#[cfg(test)]
mod tests;

pub(crate) use collision::stellar_collision_system;
pub(crate) use death::stellar_death_system;
pub(crate) use evolution::stellar_evolution_system;
pub use lookup::Lookup;

use crate::usim::body::{Body, Tags};
use crate::usim::radiation::Luminosity;
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// The star line (stars §1, §6): `StarSystem` gives a body star components above it (`>`), `Body.IsStar` uses `>=`.
pub const STAR_MASS_LINE: f64 = 1.4898358999999998E+29;

/// `StarType` (stars §3): which table a star evolves on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StarType {
    #[default]
    None,
    Regular,
    BrownDwarf,
    WhiteDwarf,
    NeutronStar,
}

/// `DOTS.StellarState` (stars §3), on every body past the star line (black holes there too).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StellarState {
    /// Evolve from the tables.
    pub realistic: bool,
    /// Ease radius and luminosity to the table (set by a gentle hit; sticky, stars §7).
    pub affected_by_collision: bool,
    pub smooth_radius: bool,
    pub smooth_luminosity: bool,
    /// m: the last raw table radius (times the tuning factor).
    pub smooth_radius_last_output: f64,
    /// W: the last raw table luminosity.
    pub smooth_luminosity_last_output: f64,
    pub ty: StarType,
    /// `Realistic` and `Type` copied from the managed `Celestial`.
    pub initialized: bool,
    /// The last lookup said "past the end of the track".
    pub evolved: bool,
    /// Explode at the next `StellarDeathSystem` pass.
    pub supernova_triggered: bool,
    /// s; only ever 0 (`Celestial.cs:1129`).
    pub supernova_countdown: f64,
    /// A Type II waits for its shell to pass its old radius.
    pub supernova_in_transition: bool,
}

/// What a Type II leaves (`Celestial.SuperNovaRemnantType`, stars §5.6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemnantType {
    /// A neutron star (a remnant of at most 3 Msun).
    #[default]
    Star,
    BlackHole,
}

/// `SuperNovaType` (stars §5.6, `Nova.cs`): what `Devolve` decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupernovaType {
    /// The whole body is deleted.
    TypeIa,
    /// The body becomes its remnant once the shell passes its old surface.
    TypeII,
}

/// The managed `Celestial`'s star fields (stars §2.2, `Celestial.cs:173, 191-197`), on every managed body; only a
/// celestial's are ever read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CelestialStar {
    /// `Celestial._realistic`, default true.
    pub realistic: bool,
    /// `Celestial._starType`, default `None`.
    pub star_type: StarType,
    /// kg.
    pub super_nova_remnant_mass: f64,
    /// s; never assigned in US (0).
    pub super_nova_remnant_age: f64,
    /// m: the star's radius when it went Type II.
    pub super_nova_remnant_original_radius: f64,
    pub super_nova_remnant_type: RemnantType,
}

impl Default for CelestialStar {
    fn default() -> Self {
        CelestialStar {
            realistic: true,
            star_type: StarType::None,
            super_nova_remnant_mass: 0.0,
            super_nova_remnant_age: 0.0,
            super_nova_remnant_original_radius: 0.0,
            super_nova_remnant_type: RemnantType::Star,
        }
    }
}

/// What kind of star-like body a body is, for the game to show and light it (B8): its `StellarState`'s table type and
/// the `BlackHole` tag, as US's own systems tell them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StarKind {
    /// A star on the ordinary or brown-dwarf table (`StarType` `None`, `Regular` or `BrownDwarf`).
    Star,
    WhiteDwarf,
    NeutronStar,
    BlackHole,
}

impl StarKind {
    /// The kind of `b`, `None` for a body that is none of these (a planet, a fragment, a sun that only shines). Its
    /// light is `b.luminosity` (W; 0 for a black hole), its temperature `b.temperature`'s `surface` (K).
    pub fn of(b: &Body) -> Option<StarKind> {
        if b.tags.contains(Tags::BLACK_HOLE) {
            return Some(StarKind::BlackHole);
        }
        Some(match b.stellar_state?.ty {
            StarType::WhiteDwarf => StarKind::WhiteDwarf,
            StarType::NeutronStar => StarKind::NeutronStar,
            StarType::None | StarType::Regular | StarType::BrownDwarf => StarKind::Star,
        })
    }
}

/// `Utilities.CalcSchwarzschildRadius(M, G)` (`Utilities.cs:1477`): `2·G·M / c²` with US's literal `c²`.
pub(crate) fn schwarzschild_radius(mass: f64, g: f64) -> f64 {
    2.0 * g * mass / 89875517873681760.0
}

/// `EntityUtil.IsWithinSchwarzschildRadius` (stars §2.2): `Rs · 1.0001 >= R`.
pub(crate) fn is_within_schwarzschild_radius(mass: f64, radius: f64, g: f64) -> bool {
    schwarzschild_radius(mass, g) * 1.0001 >= radius
}

/// stars §5.4: `StellarEvolutionSystem.TryEvolveOnExtendedIsochrone`'s and `StellarCollisionJob`'s test: an old
/// low-mass star (log age at least 10.1, at most 0.98995918 Msun) still inside its brightening phase.
pub(crate) fn extended_isochrone_fraction(age_seconds: f64, mass: f64) -> Option<f64> {
    let la = (age_seconds / lookup::YEAR).log10();
    if la < 10.1 || mass > 1.969127804938E+30 {
        return None;
    }
    let lm = (mass / lookup::SOLAR_MASS).log10().abs();
    Some((la - 10.1) / (lm * 2.0))
}

/// stars §5.3: `StarSystem` (`StarSystem.cs:133, :434`), every frame: `AddStarsJob` over `Mass + NBodyMember +
/// Attractor` without `RadiationSource` and `RemoveStarsJob` over `Mass + NBodyMember + RadiationSource`, both through
/// the `PostIntegratorCommandBufferSystem` (a new star is first evolved next frame).
pub(crate) fn star_system(w: &mut UsWorld) {
    let fix = w.quirks.t3_7_affected_by_collision;
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if b.n_body_member.is_none() || b.is_light_only_sun() {
            continue;
        }
        let m = b.mass.value;
        let emitter = b.tags.contains(Tags::RADIATION_SOURCE);
        // FR T3.7 fix: `>=` and `<`, as `Body.IsStar` and everything else.
        // quirk kept (port guide §6.3) with the switch off: `>` here against `>=` in `IsStar`, `<=` to remove.
        let (add, remove) = if fix { (m >= STAR_MASS_LINE, m < STAR_MASS_LINE) } else { (m > STAR_MASS_LINE, m <= STAR_MASS_LINE) };
        if !emitter && b.attractor.is_some() && add {
            w.queue(
                CommandBuffer::PostIntegrator,
                Command::EditBody(
                    id,
                    Box::new(|b| {
                        b.luminosity = Some(Luminosity { value: 0.0 });
                        b.tags.insert(Tags::RADIATION_SOURCE);
                        b.stellar_state = Some(StellarState::default());
                    }),
                ),
            );
        } else if emitter && remove {
            w.queue(
                CommandBuffer::PostIntegrator,
                Command::EditBody(
                    id,
                    Box::new(|b| {
                        b.luminosity = None;
                        b.tags.remove(Tags::RADIATION_SOURCE);
                        b.stellar_state = None;
                    }),
                ),
            );
        }
    }
}
