//! The draw maps (architecture-throw.md B9, task P6a): the one thing the hit planet's ground reads of its collision's
//! surface tile. The surface maps swap roles from job to job, so nothing outside this module binds them; instead each
//! set of the pool gets, made with it and counted in it, three textures that never swap (made as Bevy images, so the
//! ground's material can bind them):
//!
//! - `state`, RGBA16F, the largest tile's size plus one row: x the ground's displacement from the start (m, up),
//!   yzw US's glow (`SRP/Planet`'s emission, rendering-surface.md §5.11, worked out per texel with the bloom share of
//!   the fragments: `tune::SOLID_GLOW_EXTRA`). The last row holds each pole's mean (x 0 the south, x 1 the north), so
//!   the many vertices meeting at a pole all read one value. Half floats: metres to 0.5 m at a 1 km dent, 4 m at
//!   5 km (a texel is 20 to 40 km); the glow is HDR. Metres and not the elevation range's units, because the range
//!   follows the radius (a merge rescales the map) while the material is written only when a collision starts and
//!   ends.
//! - `look`, RGBA8 array of 3 layers: 0 the liquid's transmittance (rgb) and US's binary wet mask (a), 1 the
//!   liquid's own light (rgb, `albedo × e1 + m`'s m) and the weight (a), 2 ice and snow laid as one layer, colour
//!   (rgb) and cover (a) (US's two `lerp`s composed into one). All of it is 0..1: 8 bits. The weight is how far the
//!   texel is from its start (`tune::DRAW_CRATER_M`, `tune::DRAW_HEAT_K`), never falling; 0 means SE's own pixel.
//! - `start`, RGBA32F (not bound by the ground): x the start's sea-level temperature, y its crater depth (m), z the
//!   weight so far. Taken when the seeding has finished (`tune::DRAW_START_AFTER`).
//!
//! US's per-pixel maths of §5.9-§5.11 is done per texel here (ours: the ground then reads 16 texels a pixel where it
//! changed, nothing where it did not), so the noise of `molten_01` is the texel's, not the pixel's. The maps are the
//! tile resampled to the largest tile's size, so a grid-size change (more bodies with a tile) never moves them.
//! [`SurfaceDraw`] tells the ground, per target, which maps, their size, the elevation range and the turn from SE's
//! body frame to the tile's (`mapping.rs`). It is filled after the frame's jobs, only for a target whose ground is
//! drawn and only when its jobs ran, at most every `tune::DRAW_FILL_EVERY` frames (`draw_gpu.rs`, `draw_maps.wesl`).
//! Hooks for the next task (P6b): the vegetation and city lights' fades (`planet.wesl` `P6b:`), the CPU copy for
//! walking (`DrawOrder`'s place).

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor, TextureViewDimension};
use se_core::catalog::ObjectRef;

use super::mapping::tile_turn;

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
    let state = make("usim_draw_state", size[1] + 1, 1, TextureFormat::Rgba16Float, drawn);
    let look = make("usim_draw_look", size[1], 3, TextureFormat::Rgba8Unorm, drawn);
    let start = make("usim_draw_start", size[1], 1, TextureFormat::Rgba32Float, TextureUsages::STORAGE_BINDING);
    DrawMaps { state, look, start, size, bytes }
}

/// What the ground of one target reads.
#[derive(Clone)]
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
    /// a giant: its heat only, no displacement), y, z the maps' size.
    pub fn uniform(&self, giant: bool) -> (Vec4, [Vec4; 3]) {
        let t = self.turn.transpose();
        (
            Vec4::new(if giant { 2.0 } else { 1.0 }, self.size[0] as f32, self.size[1] as f32, 0.0),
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

    #[test]
    fn a_binding_changes_the_revision_and_the_id() {
        let mut images = Assets::<Image>::default();
        let maps = make_draw_maps(&mut images, 256);
        assert_eq!(maps.size, [256, 128]);
        assert_eq!(maps.bytes, 256 * 129 * 8 + 256 * 128 * 3 * 4 + 256 * 128 * 16);
        let mut d = SurfaceDraw::default();
        let earth = ObjectRef::Body(3);
        assert!(d.ground(earth).is_none());
        d.bind(earth, &maps, 12000.0);
        let (r, id) = (d.revision(), d.ground(earth).unwrap().id);
        let (flags, turn) = d.ground(earth).unwrap().uniform(false);
        assert_eq!(flags, Vec4::new(1.0, 256.0, 128.0, 0.0));
        assert_eq!(turn, [Vec4::X, Vec4::Y, Vec4::Z]);
        d.unbind(ObjectRef::Body(4));
        assert_eq!(d.revision(), r);
        d.bind(earth, &maps, 12000.0);
        assert!(d.revision() > r && d.ground(earth).unwrap().id != id);
        d.unbind(earth);
        assert!(d.ground(earth).is_none());
    }
}
