//! Making a thrown body (the spec's "Making bodies"; architecture-throw.md B8, "As built by P7b"), only through the
//! core's own functions: a rock as US makes one (`usim::rock`, then its height maps from the collision's creation
//! stream), a star, white dwarf, neutron star or black hole by its mass (`usim::create`'s `create_star`,
//! `create_white_dwarf`, `create_neutron_star`, `database_to_black_hole`), with what US gives a body it adds (BC §5.7:
//! ages and a neutron star's day, `tune.rs`).
//!
//! A collision's randomness ([`Streams`]) comes from one seed, its target's name, as US's `ThreadSafeRandom.Seed` reseeds
//! every stream at once (`ThreadSafeRandom.Reseed`): the catalog creation streams (`CreationRandom`: the target, a rock's
//! height maps) and the thread's own `NRandom` (`ThreadSafeRandom.NextDouble`, which `CreateStar` draws a star's age
//! from; a neutron star's day comes from it too). The core's `CreationRandom` has no `NRandom`, so the collision keeps it
//! beside. Making the target never draws from it, so a star a throw would make is known before its collision starts
//! (the panel's hover shows exactly what a click throws).

use se_core::usim::rng::NRandom;
use se_core::usim::{self, Body, CreationRandom, RockMix, StarKind};

use crate::throw::tune;

/// What a throw makes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Make {
    /// A rock of a mix and radius (m).
    Rock(RockMix, f64),
    /// A star or dead star of a kind and mass (kg).
    Star(StarKind, f64),
}

impl Make {
    /// Its kind in words ("rock", "iron ball", "white dwarf").
    pub fn name(&self) -> &'static str {
        match *self {
            Make::Rock(mix, _) => rock_noun(mix),
            Make::Star(kind, _) => star_name(kind),
        }
    }

    /// In words with its size: "a rock of 100 km", "an iron ball of 100 km", "a white dwarf of 0.6 solar masses".
    pub fn words(&self) -> String {
        match *self {
            Make::Rock(_, r) => format!("{} of {} km", with_article(self.name()), r / 500.0),
            Make::Star(_, m) => format!("{} of {} solar masses", with_article(self.name()), m / tune::US_SOLAR_MASS_KG),
        }
    }
}

pub fn mix_name(mix: RockMix) -> &'static str {
    match mix {
        RockMix::Rock => "rock",
        RockMix::Iron => "iron",
        RockMix::Ice => "ice",
    }
}

/// A rock of a mix as the player's sentences name it: "rock", "iron ball", "ice ball" (the panel's buttons keep the mix's
/// own name, `mix_name`).
pub fn rock_noun(mix: RockMix) -> &'static str {
    match mix {
        RockMix::Rock => "rock",
        RockMix::Iron => "iron ball",
        RockMix::Ice => "ice ball",
    }
}

/// A noun with its article: "a rock", "an iron ball", "an ice ball", "a white dwarf".
pub fn with_article(noun: &str) -> String {
    let an = noun.starts_with(['a', 'e', 'i', 'o', 'u']);
    format!("{} {noun}", if an { "an" } else { "a" })
}

pub fn star_name(kind: StarKind) -> &'static str {
    match kind {
        StarKind::Star => "star",
        StarKind::WhiteDwarf => "white dwarf",
        StarKind::NeutronStar => "neutron star",
        StarKind::BlackHole => "black hole",
    }
}

/// A collision's randomness, all from its target's name.
#[derive(Clone, Debug, PartialEq)]
pub struct Streams {
    pub creation: CreationRandom,
    pub thread: NRandom,
}

impl Streams {
    pub fn new(target_name: &str) -> Streams {
        Streams { creation: CreationRandom::new(usim::create::seed_from_name(target_name)), thread: thread_stream(target_name) }
    }
}

/// The thread stream a collision at a target of this name starts with (`ThreadSafeRandom.Reseed`'s `NRandom.Reseed`).
pub fn thread_stream(target_name: &str) -> NRandom {
    NRandom::new(usim::create::seed_from_name(target_name))
}

/// Makes `m` from the collision's streams (they move on by its draws; the caller keeps them only when the body joins).
/// A rock at `surface_temperature_k`; a star-like body as [`make_star`] makes it.
pub fn make(m: &Make, streams: &mut Streams, surface_temperature_k: f32) -> Result<Body, String> {
    match *m {
        Make::Rock(mix, radius_m) => {
            let mut body = usim::rock(radius_m, mix, true, Some(surface_temperature_k)).map_err(|e| format!("the {} cannot be made: {e}", rock_noun(mix)))?;
            // `PlanetAppearance.Initialize`'s draws, which run inside its `Body.Initialize` (`create/appearance.rs`).
            usim::create::initialize_appearance(&mut body, &mut streams.creation);
            Ok(body)
        }
        Make::Star(kind, mass_kg) => make_star(kind, mass_kg, &mut streams.thread),
    }
}

/// A star-like body of `kind` and `mass_kg` (refused outside its kind's range on the panel, `tune::star_mass_range_suns`):
/// a star by `create_star` with its age drawn from `thread` (drawn again while the core refuses one, at most
/// [`tune::MAX_AGE_DRAWS`] times); a white dwarf and a neutron star at US's ages, the neutron star's day drawn from
/// `thread`; a black hole by `database_to_black_hole`.
pub fn make_star(kind: StarKind, mass_kg: f64, thread: &mut NRandom) -> Result<Body, String> {
    let (lo, hi) = tune::star_mass_range_suns(kind);
    let suns = mass_kg / tune::US_SOLAR_MASS_KG;
    if !(mass_kg >= lo * tune::US_SOLAR_MASS_KG && mass_kg <= hi * tune::US_SOLAR_MASS_KG) {
        return Err(format!("a {} is {lo} to {hi} solar masses, not {suns}", star_name(kind)));
    }
    let made = match kind {
        StarKind::Star => {
            return with_age_draws(thread, |u| usim::create_star(mass_kg, u))
                .map_err(|e| format!("no star of {suns} solar masses: the physics refused {} ages in a row ({e})", tune::MAX_AGE_DRAWS));
        }
        StarKind::WhiteDwarf => usim::create_white_dwarf(mass_kg, tune::WHITE_DWARF_AGE_S),
        StarKind::NeutronStar => {
            let (lo, hi) = tune::NEUTRON_STAR_DAY_HOURS;
            usim::create_neutron_star(mass_kg, tune::NEUTRON_STAR_AGE_S, thread.range_i32(lo, hi) as f64)
        }
        StarKind::BlackHole => usim::database_to_black_hole(mass_kg),
    };
    made.map_err(|e| format!("the {} of {suns} solar masses cannot be made: {e}", star_name(kind)))
}

/// `CreateStar`'s age draw (`ThreadSafeRandom.NextDouble()`) from `thread` given to `make`, drawn again while `make`
/// refuses it, [`tune::MAX_AGE_DRAWS`] draws at most: what it made, or its last refusal.
pub(super) fn with_age_draws<T, E>(thread: &mut NRandom, mut make: impl FnMut(f64) -> Result<T, E>) -> Result<T, E> {
    let mut made = make(thread.next_double());
    for _ in 1..tune::MAX_AGE_DRAWS {
        if made.is_ok() {
            break;
        }
        made = make(thread.next_double());
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body in the player's words (the safety net's line, the throw's log line): "an iron ball", never "a iron".
    #[test]
    fn a_body_in_words() {
        assert_eq!(Make::Rock(RockMix::Iron, 50_000.0).words(), "an iron ball of 100 km");
        assert_eq!(Make::Rock(RockMix::Ice, 5_000.0).words(), "an ice ball of 10 km");
        assert_eq!(Make::Rock(RockMix::Rock, 5_000.0).words(), "a rock of 10 km");
        assert_eq!(Make::Star(StarKind::WhiteDwarf, 0.6 * tune::US_SOLAR_MASS_KG).words(), "a white dwarf of 0.6 solar masses");
        assert_eq!(mix_name(RockMix::Iron), "iron");
    }
}
