//! The draw maps (architecture-throw.md B9, task P6a): the one thing the hit planet's ground reads of its collision's
//! surface tile. The surface maps swap roles from job to job, so nothing outside this module binds them; instead each
//! set of the pool gets, made with it and counted in it, three textures that never swap (made as Bevy images, so the
//! ground's material can bind them):
//!
//! - `state`, RGBA16F, the largest tile's size plus one row: x the ground's displacement from the start (m, up),
//!   yzw the glow (US's ramp colour, rendering-surface.md §5.11, at SE's brightness for ground that hot: [`GLOW_STORE`]
//!   says why). The last row holds each pole's mean (x 0 the south, x 1 the north), so
//!   the many vertices meeting at a pole all read one value. Half floats: metres to 0.5 m at a 1 km dent, 4 m at
//!   5 km (a texel is 20 to 40 km); the glow is HDR. Metres and not the elevation range's units, because the range
//!   follows the radius (a merge rescales the map) while the material is written only when a collision starts and
//!   ends; and the START's metres (the range when the start was taken, [`DrawState::start_range_m`]): the ground is
//!   built in catalog metres and drawn `scale()` times, so a crater kept in the start's metres stays in place and to
//!   scale through a merge (in the range now it would grow twice over, by the range and by the drawing).
//! - `look`, RGBA8 array of 4 layers: 0 the liquid's transmittance (rgb) and US's binary wet mask (a), 1 the
//!   liquid's own light (rgb, `albedo × e1 + m`'s m) and the weight (a), 2 ice and snow laid as one layer, colour
//!   (rgb) and cover (a) (US's two `lerp`s composed into one), 3 what still stands (x the vegetation's share, y a
//!   settlement's: US's tests below, 1 where the weight is 0). All of it is 0..1: 8 bits. The weight is how far the
//!   texel is from its start (`tune::DRAW_CRATER_M`, `tune::DRAW_HEAT_K`), never falling; 0 means SE's own pixel.
//! - `start`, RGBA32F (not bound by the ground): x the start's sea-level temperature, y its crater depth (m), z the
//!   weight so far, w the texel's temperature now (K, for the CPU copy: `walk.rs`). Taken when the seeding has
//!   finished (`tune::DRAW_START_AFTER`).
//!
//! US's per-pixel maths of §5.9-§5.11 is done per texel here (ours: the ground then reads 16 texels a pixel where it
//! changed, nothing where it did not), so the noise of `molten_01` is the texel's, not the pixel's. The maps are the
//! tile resampled to the largest tile's size, so a grid-size change (more bodies with a tile) never moves them.
//! [`SurfaceDraw`] tells the ground, per target, which maps, their size, the elevation range and the turn from SE's
//! body frame to the tile's (`mapping.rs`). It is filled after the frame's jobs, only for a target whose ground is
//! drawn and only when its jobs ran, at most every `tune::DRAW_FILL_EVERY` frames (`draw_gpu.rs`, `draw_maps.wesl`).
//! The ground reads them through `usim/surface/dent.wesl` (planet.wesl, and the scatter's `drawn_vertex` and cull);
//! the CPU copy for walking is `walk.rs`.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor, TextureViewDimension};
use se_core::catalog::ObjectRef;

use super::mapping::tile_turn;

/// The `look` map's layers (liquid, liquid light and weight, ice and snow, what still stands).
const LOOK_LAYERS: u32 = 4;

/// US's habitability ranges, the Realistic defaults (`PlanetAppearance.cs:178-195`, rendering-surface.md's table of
/// `_VegetationTemperatureRange` and the rest): (x, y) the cold or thin side where it starts and is whole, (z, w) the hot
/// or dense side where it is whole and ends. Vegetation: gone below -55 °C, whole from -50 to 50 °C, gone at 55 °C;
/// gone below 0.5 bar, whole from 0.6 to 1.5 bar, gone at 2 bar (§5.8).
pub(super) const VEGETATION_T_K: [f32; 4] = [218.15, 223.15, 323.15, 328.15];
pub(super) const VEGETATION_P_PA: [f32; 4] = [50000.0, 60000.0, 150000.0, 200000.0];
/// A settlement (US's city lights, §5.12, `_CityLightsMode` 0: they also go on any liquid). The buildings, streets and
/// cars leave by the same test as the lights: US's own rule for where a settlement is, its only one.
pub(super) const CITY_T_K: [f32; 4] = [253.15, 258.15, 324.15, 328.15];
pub(super) const CITY_P_PA: [f32; 4] = [60000.0, 70000.0, 120000.0, 160000.0];
/// Ours (US has no such rule: its vegetation and cities are a colour and a light on the ground, ours are trees and
/// buildings standing on SE's ground): ground dug or filled by more than the first number (m) starts to take what stood
/// on it, by the second none is left. A tree's roots and a building's foundations go a few metres down, so ground dug
/// 10 m away took them and 30 m of ejecta buries them; a rim's last metres keep their trees, standing on the dent.
pub(super) const DUG_M: (f32, f32) = (10.0, 30.0);
/// Ours, presentation only (`draw_maps.wesl` `drawn_dent`): where the collision touched the ground, the dent is drawn as
/// the median of the texels this far round (a 5×5 window), so the single texels a later small impact leaves a
/// kilometre proud of a deep crater's floor (US's own ImpactArea blend) go, and the rim's edge stays. At most 2.
pub(super) const SMOOTH_TEXELS: u8 = 2;

/// The ground's glow (ours, architecture-throw.md B9, P8d): US's colour (its blackbody ramp) at the brightness SE itself
/// gives glowing ground (planet.wesl `thermal_emission`, SE's THERM: Planck's law against the star's surface), so a hit
/// planet's crater and a lava world agree at one temperature. US's own strength saturates at 866 K (a filter of
/// `(T/364)^4`) and drew every floor from 870 K up equally bright, a flat disc far over sunlit ground for weeks. In SE's
/// scale, against sunlit ground of albedo 0.3 at Earth's distance from the Sun: 2,000 K is 36 times as bright, 1,500 K
/// half as bright, 1,200 K a hundredth, 1,000 K 1/6,500 (Planck's law, SE's three wavelengths, luminance). The draw
/// maps hold it in the star's surface radiance times this number, so a half float keeps a glow as dim as 1e-11 of the
/// star's (900 K; the ground divides it out: `GroundMaps::uniform`).
pub(super) const GLOW_STORE: f32 = 1.0e4;
/// The star's temperature the glow is weighed against when the body has no lighting record (K: the Sun's).
pub(super) const GLOW_STAR_K: f32 = 5772.0;
/// The sunlit ground `tune::GLOW_KNEE_LOCAL` is measured against: this albedo, the sun overhead.
const SUNLIT_GROUND_ALBEDO: f64 = 0.3;

/// The knee's own brightness at most (`draw_maps.wesl` `k.knee.w`, in the star's surface radiance): `GLOW_KNEE_LOCAL`
/// times the sunlit ground of a body `star_m` from the centre of a star `star_radius_m` across (Lambert ground of albedo
/// a under a star of radiance L and angular radius R / d shines a (R / d)² L); 0, no cap, with no sun at all.
pub(super) fn knee_local_cap(star_m: f64, star_radius_m: f64, sun_intensity: f32) -> f32 {
    if !(sun_intensity > 0.0 && star_radius_m > 0.0 && star_m > star_radius_m) {
        return 0.0;
    }
    (f64::from(crate::throw::tune::GLOW_KNEE_LOCAL) * SUNLIT_GROUND_ALBEDO * (star_radius_m / star_m).powi(2)) as f32
}

/// One set's draw maps (main world handles; the render world finds their textures by them).
#[derive(Clone)]
pub(super) struct DrawMaps {
    pub state: Handle<Image>,
    pub look: Handle<Image>,
    pub start: Handle<Image>,
    /// The largest tile of the set: (atlas height, half of it).
    pub size: [u32; 2],
    /// Video memory they take.
    pub bytes: u64,
}

/// The draw maps of a set of atlas height `res` (made with the set, never freed: the pool's object count stays flat).
pub(super) fn make_draw_maps(images: &mut Assets<Image>, res: u32) -> DrawMaps {
    let size = [res, (res / 2).max(1)];
    let mut bytes = 0u64;
    let mut make = |label: &'static str, h: u32, layers: u32, format: TextureFormat, usage: TextureUsages| {
        let mut image = Image::new_uninit(
            Extent3d { width: size[0], height: h, depth_or_array_layers: layers },
            TextureDimension::D2,
            format,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_descriptor.label = Some(label);
        image.texture_descriptor.usage = usage;
        if layers > 1 {
            image.texture_view_descriptor = Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..default() });
        }
        bytes += u64::from(size[0]) * u64::from(h) * u64::from(layers) * u64::from(format.block_copy_size(None).unwrap_or(16));
        images.add(image)
    };
    let drawn = TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING;
    // (`state`, `start` and `look` are read back for the CPU copy: `walk.rs`.)
    let state = make("usim_draw_state", size[1] + 1, 1, TextureFormat::Rgba16Float, drawn | TextureUsages::COPY_SRC);
    let look = make("usim_draw_look", size[1], LOOK_LAYERS, TextureFormat::Rgba8Unorm, drawn | TextureUsages::COPY_SRC);
    let start = make("usim_draw_start", size[1], 1, TextureFormat::Rgba32Float, TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC);
    DrawMaps { state, look, start, size, bytes }
}

/// What the ground of one target reads.
#[derive(Clone, Debug)]
pub struct GroundMaps {
    pub state: Handle<Image>,
    pub look: Handle<Image>,
    /// The maps' tile size (texels).
    pub size: [u32; 2],
    /// The target's elevation range when bound (m; the maps are in metres, so the ground needs it not).
    pub elevation_range_m: f32,
    /// SE's body frame to the tile's (`mapping.rs`).
    pub turn: Mat3,
    /// Changes with every binding (a material bound to another id is rewritten).
    pub id: u64,
}

impl GroundMaps {
    /// The ground material's `surface` and `surface_turn` (`terrain.rs` `PlanetUniform`): x 1 to draw the maps (2 on
    /// a giant: its heat only, no displacement), y, z the maps' size, w what turns the glow into the star's surface
    /// radiance (1 / [`GLOW_STORE`]).
    pub fn uniform(&self, giant: bool) -> (Vec4, [Vec4; 3]) {
        let t = self.turn.transpose();
        (
            Vec4::new(if giant { 2.0 } else { 1.0 }, self.size[0] as f32, self.size[1] as f32, 1.0 / GLOW_STORE),
            [t.x_axis.extend(0.0), t.y_axis.extend(0.0), t.z_axis.extend(0.0)],
        )
    }
}

/// Each target's draw maps, for the ground (`terrain.rs` binds them on its nodes' materials when a target's entry
/// comes and goes, never per frame).
#[derive(Resource, Default)]
pub struct SurfaceDraw {
    grounds: HashMap<ObjectRef, GroundMaps>,
    revision: u64,
    next_id: u64,
}

impl SurfaceDraw {
    /// The maps of `body`, if a collision draws on it.
    pub fn ground(&self, body: ObjectRef) -> Option<&GroundMaps> {
        if self.grounds.is_empty() {
            return None;
        }
        self.grounds.get(&body)
    }

    /// Whether no collision draws on any body.
    pub fn is_empty(&self) -> bool {
        self.grounds.is_empty()
    }

    /// Changes whenever an entry comes or goes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn bind(&mut self, target: ObjectRef, maps: &DrawMaps, elevation_range_m: f32) {
        self.next_id += 1;
        self.revision += 1;
        let turn = tile_turn().as_mat3();
        self.grounds.insert(target, GroundMaps { state: maps.state.clone(), look: maps.look.clone(), size: maps.size, elevation_range_m, turn, id: self.next_id });
    }

    pub(super) fn unbind(&mut self, target: ObjectRef) {
        if self.grounds.remove(&target).is_some() {
            self.revision += 1;
        }
    }
}

/// Where a collision's drawing stands (main world).
#[derive(Default)]
pub(super) struct DrawState {
    /// The collision frame after whose jobs the start copy may be taken.
    pub start_after: Option<u64>,
    /// The frame the start copy was ordered.
    pub started: Option<u64>,
    /// The elevation range when the start copy was ordered (m): the dent is kept in these metres (`state`'s doc).
    pub start_range_m: f32,
    /// Whether the target's ground has the maps (`SurfaceDraw`).
    pub bound: bool,
    pub last_fill: u64,
    pub fills: u64,
}

impl DrawState {
    /// `throw state`'s words on it.
    pub(super) fn line(&self) -> String {
        match self.started {
            None => "no start copy yet".to_string(),
            Some(f) => format!("start ordered at frame {f}, {}, {} orders", if self.bound { "on the ground" } else { "not on the ground yet" }, self.fills),
        }
    }
}

/// What the render world does with a collision's draw maps after its jobs.
pub(super) struct DrawOrder {
    pub maps: DrawMaps,
    pub constants: super::draw_gpu::DrawConstants,
    /// The tile's material slot that holds water (its map tells SE's sea where the ground changed: a melt of rock is a
    /// liquid on the tile too, and not SE's sea); `None` when water has none.
    pub water: Option<u8>,
}

/// US's snow colour (`PlanetAppearance.cs:167`, `SnowColor` (0.92, 0.96, 0.98)), as Unity hands it to a linear
/// project's shader: decoded from sRGB (rendering-surface.md §5.9's note on `SetColor`).
pub(super) fn snow_linear() -> Vec4 {
    let c = Color::srgb(0.92, 0.96, 0.98).to_linear();
    Vec4::new(c.red, c.green, c.blue, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At Earth the cap lies above the 1,500 K knee all year (nothing changes there); at Jupiter it is the lower; with no
    /// sun there is none.
    #[test]
    fn the_knees_local_cap() {
        // 1,500 K against the Sun's 5,772 K, in its surface radiance (Planck's law at SE's three wavelengths, luminance).
        let planck = |t: f64, ts: f64| {
            let r = |c: f64| (c * (1.0 / ts - 1.0 / t)).exp() * (1.0 - (-c / ts).exp()) / (1.0 - (-c / t).exp());
            0.2126 * r(23587.0) + 0.7152 * r(26160.0) + 0.0722 * r(30942.0)
        };
        let knee = planck(1500.0, 5772.0) as f32;
        let (au, sun) = (1.495_978_707e11, 6.957e8);
        for d in [0.983, 1.0, 1.0167] {
            assert!(knee_local_cap(d * au, sun, 1.0) > knee, "Earth at {d} AU");
        }
        assert!(knee_local_cap(5.2 * au, sun, 1.0) < knee / 20.0, "Jupiter");
        assert_eq!(knee_local_cap(au, sun, 0.0), 0.0);
        assert_eq!(knee_local_cap(au, 0.0, 1.0), 0.0);
    }

    #[test]
    fn a_binding_changes_the_revision_and_the_id() {
        let mut images = Assets::<Image>::default();
        let maps = make_draw_maps(&mut images, 256);
        assert_eq!(maps.size, [256, 128]);
        assert_eq!(maps.bytes, 256 * 129 * 8 + 256 * 128 * 4 * 4 + 256 * 128 * 16);
        let mut d = SurfaceDraw::default();
        let earth = ObjectRef::Body(3);
        assert!(d.ground(earth).is_none());
        d.bind(earth, &maps, 12000.0);
        let (r, id) = (d.revision(), d.ground(earth).unwrap().id);
        let (flags, turn) = d.ground(earth).unwrap().uniform(false);
        assert_eq!(flags, Vec4::new(1.0, 256.0, 128.0, 1.0 / GLOW_STORE));
        assert_eq!(turn, [Vec4::X, Vec4::Y, Vec4::Z]);
        d.unbind(ObjectRef::Body(4));
        assert_eq!(d.revision(), r);
        d.bind(earth, &maps, 12000.0);
        assert!(d.revision() > r && d.ground(earth).unwrap().id != id);
        d.unbind(earth);
        assert!(d.ground(earth).is_none());
    }
}
