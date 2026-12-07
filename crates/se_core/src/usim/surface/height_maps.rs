//! A body's height maps (seeding.md §4.2; `rendering-surface.md` §3; fresh-rock.md §2.1): the part of US's
//! `AppearanceComponent` that feeds the surface tile's `InitializeElevation` and the look of a rocky body, and US's
//! `Textures` component that `SurfaceInitElevationSystem` writes from it. A made body carries its [`HeightMaps`] in
//! `Body::height_maps` (`usim::create` fills it as US's creation path does); the look and the physics read the same.

use super::records::HeightSampleData;
use crate::usim::materials::CelestialType;

/// One of US's height maps (`AppearanceComponent.HeightMapSource`), by the resource it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeightMap {
    /// An empty source: `ResourceDB`'s `blank_elevation`, Unity's grey texture (0.5 in every channel;
    /// `ResourceDB.cs:310-316`). Bound as [`Map::Gray`](super::Map::Gray).
    Blank,
    /// `Textures/Planets/planet<N>_height`, N in 1..=16: the random maps (`PlanetAppearance.Randomize`). 2048×1024,
    /// one channel (fresh-rock.md §4.1; the game ships them in `assets/usim`).
    Planet(u8),
    /// A catalog body's own map: its US resource path (`Texture3` of its database row, e.g.
    /// `"Textures/Planets/earth_height"`).
    Named(&'static str),
}

impl HeightMap {
    /// The US resource path (empty for [`HeightMap::Blank`]).
    pub fn resource(&self) -> String {
        match self {
            HeightMap::Blank => String::new(),
            HeightMap::Planet(n) => format!("Textures/Planets/planet{n}_height"),
            HeightMap::Named(path) => path.to_string(),
        }
    }
}

/// The height-map fields of US's `AppearanceComponent` (`AppearanceComponent.cs:139-186, 359-552`), as the look's
/// material reads them (`_HeightTex`, `_HeightTex2`; `_HeightMapMix = (mix0·use0, mix1·use1)`, `_HeightMapOffsets =
/// (offset0/360, 0, offset1/360, 0)`, `_HeightMapFlips`; `AppearanceComponent.cs:1658-1668`) and
/// `SurfaceInitElevationSystem` turns into [`Textures`] ([`HeightMaps::textures`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeightMaps {
    /// `HeightMapSource`, `HeightMapSource2`.
    pub maps: [HeightMap; 2],
    /// `UseHeightMap0`, `UseHeightMap1`.
    pub use_maps: [bool; 2],
    /// `HeightMapMix0`, `HeightMapMix1` (−1..1; a negative mix inverts its map).
    pub mix: [f32; 2],
    /// `HeightMapOffset0`, `HeightMapOffset1`: degrees of longitude.
    pub offset_degrees: [f32; 2],
    /// `HeightMapFlipH0`, `HeightMapFlipV0`, `HeightMapFlipH1`, `HeightMapFlipV1`.
    pub flips: [bool; 4],
}

impl Default for HeightMaps {
    /// A new `AppearanceComponent`'s: empty sources, `useHeightMap0 = true`, `useHeightMap1 = false`, `heightMapMix =
    /// (1, 1)`, offsets 0, no flips (`AppearanceComponent.cs:139-141, 182-186`).
    fn default() -> Self {
        HeightMaps {
            maps: [HeightMap::Blank; 2],
            use_maps: [true, false],
            mix: [1.0, 1.0],
            offset_degrees: [0.0; 2],
            flips: [false; 4],
        }
    }
}

/// US's `DOTS.Textures` component (`Textures.cs`) as `SurfaceInitElevationSystem` sets it (its `heightmap1`,
/// `heightmap2` ints are never written by US: always 0, so not carried).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Textures {
    pub height_map_flips: [bool; 4],
    /// Degrees.
    pub height_map_offset: [f32; 2],
    pub height_map_mix: [f32; 2],
}

impl HeightMaps {
    /// SI §5.3, seeding.md §4.2 (`SurfaceInitElevationSystem.cs:259-266`): `heightMapMix.k = (rocky && UseHeightMap_k
    /// && HeightMap_k != null) ? HeightMapMix_k : 0`, rocky being a `TerrestrialPlanet` or `Planetoid` by
    /// `EntityUtil.DetermineCelestialType` now. A map is never null here: an empty source is the grey texture.
    pub fn textures(&self, celestial_type: CelestialType) -> Textures {
        let rocky = matches!(celestial_type, CelestialType::TerrestrialPlanet | CelestialType::Planetoid);
        let mix = |k: usize| if rocky && self.use_maps[k] { self.mix[k] } else { 0.0 };
        Textures { height_map_flips: self.flips, height_map_offset: self.offset_degrees, height_map_mix: [mix(0), mix(1)] }
    }
}

impl Textures {
    /// `EntityHeightData` → `HeightSampleData` (`SurfaceInitElevationSystem.cs:267-275`): `flip = float4(flips)`,
    /// `offset = heightMapOffset / 360f`.
    pub fn sample_data(&self, atlas_index: i32) -> HeightSampleData {
        let f = |b: bool| if b { 1.0 } else { 0.0 };
        let [h0, v0, h1, v1] = self.height_map_flips;
        HeightSampleData {
            atlas_index,
            mix: self.height_map_mix,
            offset: [self.height_map_offset[0] / 360.0, self.height_map_offset[1] / 360.0],
            flip: [f(h0), f(v0), f(h1), f(v1)],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::surface::records::GpuRecord;

    #[test]
    fn textures_follow_the_rocky_rule() {
        let maps = HeightMaps {
            maps: [HeightMap::Planet(3), HeightMap::Planet(9)],
            use_maps: [true, true],
            mix: [-0.5, 0.25],
            offset_degrees: [90.0, 180.0],
            flips: [true, false, false, true],
        };
        let t = maps.textures(CelestialType::TerrestrialPlanet);
        assert_eq!(t.height_map_mix, [-0.5, 0.25]);
        assert_eq!(maps.textures(CelestialType::GasGiant).height_map_mix, [0.0, 0.0]);
        let one = HeightMaps { use_maps: [true, false], ..maps }.textures(CelestialType::Planetoid);
        assert_eq!(one.height_map_mix, [-0.5, 0.0]);
        // The record's bytes: atlasIndex 0, mix 4, offset 12 (/360), flip 20 (0/1).
        let b = t.sample_data(7).as_bytes();
        let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!(i32::from_le_bytes(b[0..4].try_into().unwrap()), 7);
        assert_eq!([f(4), f(8), f(12), f(16)], [-0.5, 0.25, 0.25, 0.5]);
        assert_eq!([f(20), f(24), f(28), f(32)], [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(HeightMap::Planet(12).resource(), "Textures/Planets/planet12_height");
    }
}
