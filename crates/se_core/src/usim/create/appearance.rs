//! A made body's height maps (fresh-rock.md §2, §2.1; seeding.md §4.2): `BodyTools.AddBodyAppearance` (a catalog row's
//! `Texture3`, `BodyTools.cs:726-830`), then, inside `Body.Initialize`, `AppearanceComponent.Initialize` ->
//! `PlanetAppearance.Initialize` for a rocky body: `Randomize` when `AutoGenerate` (`PlanetAppearance.cs:1120-1235`)
//! and `ReseedCityLights` (`:1057`), all drawn from `PlanetAppearance.Random`, a session-wide `System.Random` of its
//! own (reseeded with the others, `ThreadSafeRandom.cs:54-63`): no creation draw ([`CreationRandom`]'s other streams)
//! is shifted by it.

use super::managed::Managed;
use super::{CreationRandom, KnownBody, KnownKind};
use crate::usim::body::Body;
use crate::usim::config::G_LITERAL;
use crate::usim::materials::{determine_celestial_type, CelestialType, EosType, INV_NUM_LAYERS};
use crate::usim::rng::DotNetRandom;
use crate::usim::surface::{HeightMap, HeightMaps};

/// `Texture3` of the database rows [`super::known_body`] holds (`ubox.db` `Planets`, `Moons`, `SolarSystemObjects`,
/// queried 2026-12-06); a name not listed has an empty `Texture3` (Jupiter, Saturn, Uranus, Neptune, Planet Nine,
/// Triton, Charon, 2014 RC, 1P/Halley, 109P/Swift-Tuttle). Every known planet's row has a `Texture1`.
const KNOWN_HEIGHT_MAPS: [(&str, &str); 13] = [
    ("Mercury", "Textures/Planets/mercury_height"),
    ("Venus", "Textures/Planets/venus_height"),
    ("Earth", "Textures/Planets/earth_height"),
    ("Mars", "Textures/Planets/mars_height"),
    ("Pluto", "Textures/Planets/pluto_height"),
    ("Moon", "Textures/Planets/moon_height"),
    ("Io", "Textures/Planets/io_height"),
    ("Europa", "Textures/Planets/europa_height"),
    ("Ganymede", "Textures/Planets/ganymede_height"),
    ("Callisto", "Textures/Planets/callisto_height"),
    ("Enceladus", "Textures/Planets/enceladus_height"),
    ("Titan", "Textures/Planets/titan_height"),
    ("Ceres", "Textures/Planets/ceres_height"),
];

/// What `PlanetAppearance.Initialize` still has to draw for a made body (it runs inside `Body.Initialize`; an entry
/// point without a session stream leaves it to [`initialize_appearance`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PendingAppearance {
    /// `PlanetAppearance.AutoGenerate`: `Randomize` runs.
    auto_generate: bool,
    /// `Celestial.PlanetSubType == Auto` and not the Terran rule: `Randomize`'s draw 11 is made.
    sub_type_draw: bool,
}

/// The appearance a creation path gives a body before `Body.Initialize` (`AddBodyAppearance` or none).
#[derive(Clone, Copy, Debug)]
pub(super) struct Look {
    maps: HeightMaps,
    auto_generate: bool,
    /// `PlanetSubType.Auto` (the `MakeBody*` helpers, `BodyTools.cs:463, 561, ...`); else the default `Rock`
    /// (`Celestial.cs:91-92`).
    sub_type_auto: bool,
}

impl Default for Look {
    /// `DatabaseToPlanet`'s plain path for a row with no textures (a rock, an unknown name): an empty `Texture3` and
    /// `Texture1`, so `AutoGenerate` stays true; sub-type `Rock`.
    fn default() -> Self {
        Look { maps: HeightMaps::default(), auto_generate: true, sub_type_auto: false }
    }
}

impl Look {
    /// The `MakeBody*` helpers (`from_mass_and_mix`): no `AddBodyAppearance`, sub-type `Auto`.
    pub(super) fn code_made() -> Look {
        Look { sub_type_auto: true, ..Look::default() }
    }

    /// `AddBodyAppearance(planet | moon | sso)`: `HeightMapSource = Texture3` (and, for a planet, `HeightMapSource2 =
    /// ""`); `AutoGenerate = Texture1 is empty` for a planet (every known planet has one), untouched (true) for a moon
    /// or an SSO (`BodyTools.cs:742-770, 791, 827`).
    pub(super) fn catalog(k: &KnownBody) -> Look {
        let name = k.names[0];
        let map = KNOWN_HEIGHT_MAPS.iter().find(|(n, _)| *n == name).map_or(HeightMap::Blank, |&(_, p)| HeightMap::Named(p));
        let maps = HeightMaps { maps: [map, HeightMap::Blank], ..HeightMaps::default() };
        Look { maps, auto_generate: k.kind != KnownKind::Planet, sub_type_auto: false }
    }
}

/// `CompositionComponent.GasLayerHeight()` (`CompositionComponent.cs:1147-1158`): the radius of a sphere of the
/// polytropic depots holding at least `InvNumLayers` of the interior mass, at their liquid reference density.
fn gas_layer_height(m: &Managed) -> f64 {
    let mut volume = 0.0;
    for d in &m.depots {
        let interior = d.interior_mass(m.mass);
        if d.material.params.eos_type == EosType::Polytropic as i32 && interior >= INV_NUM_LAYERS * m.total_interior_mass {
            volume += interior / d.material.params.reference_density_liquid as f64;
        }
    }
    (volume / 4.1887902047863905).powf(1.0 / 3.0)
}

/// The body's height maps and what `PlanetAppearance.Initialize` will draw: it runs only for a body that
/// `Utilities.DetermineCelestialType(Body)` makes a `TerrestrialPlanet` or `Planetoid` (`AppearanceComponent.cs:1227-1236`;
/// its rocky test is `EntityUtil`'s on the managed gas layer), after `Initialize`'s radius.
pub(super) fn give(b: &mut Body, m: &Managed, look: Look) {
    b.height_maps = Some(look.maps);
    let ty = determine_celestial_type(m.mass, m.radius, gas_layer_height(m), G_LITERAL);
    if matches!(ty, CelestialType::TerrestrialPlanet | CelestialType::Planetoid) {
        // `Randomize`'s Terran rule (`PlanetAppearance.cs:1143-1146`): no draw.
        let terran = m.mass > 4.7777520000000003E+24 && m.mass < 8.958285E+24 && m.radius > 9556515.0;
        b.appearance_pending =
            Some(PendingAppearance { auto_generate: look.auto_generate, sub_type_draw: look.sub_type_auto && !terran });
    }
}

/// `PlanetAppearance.Initialize`'s draws for a made body, from the session's `PlanetAppearance.Random`
/// (`random.planet_appearance`): what [`from_mass_and_radius`](super::from_mass_and_radius) does itself, and what a
/// caller of [`rock`](super::rock) or [`from_mass_and_mix`](super::from_mass_and_mix) (which take no stream) does
/// next, in the order the bodies are made, so the n-th body gets the n-th draws. Nothing happens for a body already
/// initialised, one not made by `usim::create`, or one that is not rocky (a gas giant, a star). Until then a body
/// keeps the maps of its `AddBodyAppearance` (a rock: both sources empty, Unity's grey at mix 1, a flat tile at
/// `y = 0.5`).
pub fn initialize_appearance(body: &mut Body, random: &mut CreationRandom) {
    let Some(p) = body.appearance_pending.take() else { return };
    let maps = body.height_maps.get_or_insert_with(HeightMaps::default);
    initialize(maps, p, &mut random.planet_appearance);
}

/// fresh-rock.md §2.1's draw order (`PlanetAppearance.cs:1031-1057, 1120-1235`).
fn initialize(maps: &mut HeightMaps, p: PendingAppearance, r: &mut DotNetRandom) {
    if p.auto_generate {
        // Draws 1-10, only while both sources are empty (`:1122`).
        if maps.maps == [HeightMap::Blank; 2] {
            let a = r.next_in(1, 17);
            let b = r.next_in(1, 17);
            let mut layer = || {
                let mix = -0.8f32 + r.next_double() as f32 * 1.6f32;
                let offset = r.next_double() as f32 * 360.0f32;
                let flip_h = r.next_double() as f32 > 0.5f32;
                let flip_v = r.next_double() as f32 > 0.5f32;
                (mix, offset, flip_h, flip_v)
            };
            let (mix0, offset0, h0, v0) = layer();
            let (mix1, offset1, h1, v1) = layer();
            *maps = HeightMaps {
                maps: [HeightMap::Planet(a as u8), HeightMap::Planet(b as u8)],
                use_maps: [true, a != b],
                mix: [mix0, mix1],
                offset_degrees: [offset0, offset1],
                flips: [h0, v0, h1, v1],
            };
        }
        // Draw 11: `PlanetSubType = Random.Range(2, 5)`.
        if p.sub_type_draw {
            r.next_double();
        }
        // Draws 12-25: the colours. Every made body's `Colors` are empty or clear (the catalog rows' elevation colours
        // are 0 in `ubox.db`), so opacity 0, and its `PresentType` is still `None`: the non-Planetoid branch's 14 draws.
        for _ in 12..=25 {
            r.next_double();
        }
        // Draw 26: `Tint`.
        r.next_double();
    }
    // Draw 27: `ReseedCityLights` (`CityLightSeed = Random.Range(0, 100000)`), every initialised rocky body.
    r.next_double();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn randomize_draws_in_us_order() {
        // The first ten draws of `new System.Random(12345)` as US's `Randomize` takes them.
        let mut maps = HeightMaps::default();
        let mut r = DotNetRandom::new(12345);
        initialize(&mut maps, PendingAppearance { auto_generate: true, sub_type_draw: false }, &mut r);
        let mut check = DotNetRandom::new(12345);
        let a = check.next_in(1, 17);
        let b = check.next_in(1, 17);
        assert_eq!(maps.maps, [HeightMap::Planet(a as u8), HeightMap::Planet(b as u8)]);
        assert_eq!(maps.mix[0], -0.8f32 + check.next_double() as f32 * 1.6f32);
        // 10 + 14 + 1 + 1 draws in all: the next body starts at the 27th.
        let mut used = DotNetRandom::new(12345);
        for _ in 0..26 {
            used.next_double();
        }
        assert_eq!(r.next(), used.next());
        // A known planet (no `Randomize`) draws once, a known moon 16 times.
        let mut earth = DotNetRandom::new(1);
        initialize(&mut HeightMaps::default(), PendingAppearance { auto_generate: false, sub_type_draw: false }, &mut earth);
        let mut one = DotNetRandom::new(1);
        one.next();
        assert_eq!(earth.next(), one.next());
    }
}
