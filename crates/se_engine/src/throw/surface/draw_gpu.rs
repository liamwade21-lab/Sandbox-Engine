//! The draw maps' pass in the render world (`draw.rs` says what they hold; the shader is `draw_maps.wesl`). Ours, not
//! US's: after a collision's jobs ran, its tile (resampled to the largest tile's size) is turned into what the ground
//! reads, and the first time for a set's generation the start copy is taken instead. Two dispatches: `fill` over the
//! maps, then `poles`, one workgroup that writes each pole's mean into the state map's last row. One uniform buffer
//! (a 256-byte window per set) and the pipelines are made with the kernels' at start; bind groups are kept per set and
//! the textures playing the roles (at most [`GROUP_CAP`]). Nothing is made per frame.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use se_core::usim::surface::Map;

use super::atlas::{self, AtlasSet, MAX_SETS, Roles};
use super::draw::DrawOrder;

/// The pass's constants (WGSL `DrawConstants` in `draw_maps.wesl`, under the two-file test).
#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub(super) struct DrawConstants {
    /// xy the tile's first texel in the atlas, zw its size (texels).
    pub tile: UVec4,
    /// xy the draw maps' size (the largest tile), z 1 when this pass takes the start copy, w the set's index (written by
    /// the pass: its place in the extent buffer).
    pub map: UVec4,
    /// x the elevation range now (m), y the sea level (m), z the lapse rate (K / m), w the elevation range when the start
    /// was taken (m: the dent is kept in the start's metres, `DrawState::start_range_m`).
    pub surface: Vec4,
    /// Water's phase temperatures (`_PhaseTemps`, 0 on a body without air).
    pub phase_temps: Vec4,
    /// xy `tune::DRAW_CRATER_M`, zw `tune::DRAW_HEAT_K`.
    pub weight: Vec4,
    /// x `draw::GLOW_STORE`, y the temperature of the body's star (K), z 0, w 1 (0 under `throw surface glow off`).
    pub glow: Vec4,
    /// x `tune::GLOW_KNEE_K`, y `tune::GLOW_STEP`, z `tune::GLOW_MAX`, w 0.
    pub knee: Vec4,
    /// US's snow colour (linear rgb), w 0.
    pub snow: Vec4,
    /// US's habitability ranges (`draw::VEGETATION_T_K`, `VEGETATION_P_PA`, `CITY_T_K`, `CITY_P_PA`).
    pub veg_t: Vec4,
    pub veg_p: Vec4,
    pub city_t: Vec4,
    pub city_p: Vec4,
    /// xy `draw::DUG_M`, z 1 when the water slot's map is bound (written by the pass), w `draw::SMOOTH_TEXELS`.
    pub dug: Vec4,
}

/// The uniform window of one set.
const WINDOW: u64 = 256;
/// A set's place in the extent buffer: the largest dent up and down (two f32), padded to 16 bytes.
pub(super) const EXTENT_BYTES: u64 = 16;
/// Bind groups kept (a set's roles come in a few combinations; four sets).
pub(super) const GROUP_CAP: usize = 32;
const FILE: &str = "draw_maps.wesl";

/// The shader and US's two textures it reads (`LDR_Blackbody_Temperature_Ramp`, `molten_01`), made when the grid
/// is on (`setting.rs`).
#[derive(Resource, Clone, Default, bevy::render::extract_resource::ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub(super) struct DrawAssets {
    pub shader: Option<Handle<bevy::shader::Shader>>,
    pub ramp: Handle<Image>,
    pub molten: Handle<Image>,
}

pub(super) fn layout() -> BindGroupLayoutDescriptor {
    let e = |binding: u32, ty: BindingType| BindGroupLayoutEntry { binding, visibility: ShaderStages::COMPUTE, ty, count: None };
    let tex = |binding: u32, filterable: bool, dim: TextureViewDimension| {
        e(binding, BindingType::Texture { sample_type: TextureSampleType::Float { filterable }, view_dimension: dim, multisampled: false })
    };
    let storage = |binding: u32, access: StorageTextureAccess, format: TextureFormat, dim: TextureViewDimension| {
        e(binding, BindingType::StorageTexture { access, format, view_dimension: dim })
    };
    use TextureViewDimension::{D2, D2Array};
    BindGroupLayoutDescriptor::new(
        FILE,
        &[
            e(0, BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: NonZeroU64::new(DrawConstants::min_size().get()) }),
            tex(1, false, D2),
            tex(2, false, D2),
            tex(3, false, D2Array),
            tex(4, true, D2),
            tex(5, true, D2),
            e(6, BindingType::Sampler(SamplerBindingType::Filtering)),
            storage(7, StorageTextureAccess::ReadWrite, TextureFormat::Rgba32Float, D2),
            storage(8, StorageTextureAccess::WriteOnly, TextureFormat::Rgba16Float, D2),
            storage(9, StorageTextureAccess::WriteOnly, TextureFormat::Rgba8Unorm, D2Array),
            e(10, BindingType::Buffer { ty: BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: NonZeroU64::new(EXTENT_BYTES) }),
            tex(11, false, D2),
        ],
    )
}

/// The pass, once its pipelines are built.
pub(super) struct DrawPipes {
    fill: ComputePipeline,
    poles: ComputePipeline,
    layout: BindGroupLayout,
    uniform: Buffer,
    sampler: Sampler,
    /// Each set's largest dent up and down since its start (`draw_maps.wesl` `extent`), read back with the CPU copy.
    pub(super) extent: Buffer,
}

impl DrawPipes {
    pub(super) fn new(device: &RenderDevice, fill: ComputePipeline, poles: ComputePipeline, layout: BindGroupLayout) -> DrawPipes {
        let uniform = device.create_buffer(&BufferDescriptor {
            label: Some("usim_draw_constants"),
            size: WINDOW * MAX_SETS as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("usim_draw"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            ..default()
        });
        let extent = device.create_buffer(&BufferDescriptor {
            label: Some("usim_draw_extent"),
            size: EXTENT_BYTES * MAX_SETS as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        DrawPipes { fill, poles, layout, uniform, sampler, extent }
    }
}

/// Which atlas textures a bind group holds: the set and the textures playing datamap, accumulatedPhase, phasecolors and
/// the water slot's map (the datamap again where water has no slot: the shader then reads it not).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GroupKey {
    atlas: u64,
    textures: [usize; 4],
}

/// Each set's generation whose start copy the render world has taken (the main world binds the maps on the ground
/// only then).
#[derive(Resource, Clone, Default)]
pub(super) struct DrawStarted(pub Arc<Mutex<HashMap<usize, u32>>>);

impl DrawStarted {
    pub(super) fn is(&self, set: usize, generation: u32) -> bool {
        self.0.lock().is_ok_and(|m| m.get(&set) == Some(&generation))
    }
}

/// The pass's state in the render world.
#[derive(Default)]
pub(super) struct DrawPass {
    pub pipes: Option<DrawPipes>,
    groups: HashMap<GroupKey, BindGroup>,
}

impl DrawPass {
    /// Bind groups kept (`throw state`).
    pub(super) fn groups(&self) -> usize {
        self.groups.len()
    }

    /// Runs `order` for set `set` (generation `generation`) after its jobs: the start copy if this generation has none
    /// yet, else the fill. Nothing when a texture is not ready yet (the next order tries again).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        encoder: &mut CommandEncoder,
        images: &RenderAssets<GpuImage>,
        assets: &DrawAssets,
        atlas: &AtlasSet,
        roles: &Roles,
        set: usize,
        generation: u32,
        order: &DrawOrder,
        started: &DrawStarted,
    ) {
        let Some(pipes) = self.pipes.as_ref() else { return };
        let get = |h: &Handle<Image>| images.get(h);
        let (Some(state), Some(look), Some(start), Some(ramp), Some(molten)) = (get(&order.maps.state), get(&order.maps.look), get(&order.maps.start), get(&assets.ramp), get(&assets.molten)) else {
            return;
        };
        let role = |r: Option<usize>| r.and_then(|r| roles.0.get(r).copied());
        let (Some(d), Some(a), Some(p)) = (role(Some(0)), role(Some(4)), role(atlas::role_of(Map::PhaseColors, atlas.slots))) else { return };
        let water = order.water.and_then(|k| role(atlas::role_of(Map::Material(k), atlas.slots)));
        let capture = !started.is(set, generation);
        let mut k = order.constants;
        k.map.z = u32::from(capture);
        k.map.w = set as u32;
        k.dug.z = if water.is_some() { 1.0 } else { 0.0 };
        let water = water.unwrap_or(d);
        let mut bytes = encase::UniformBuffer::new(Vec::<u8>::new());
        if bytes.write(&k).is_err() {
            return;
        }
        let offset = WINDOW * set as u64;
        queue.write_buffer(&pipes.uniform, offset, &bytes.into_inner());
        let key = GroupKey { atlas: atlas.uid, textures: [d, a, p, water] };
        if !self.groups.contains_key(&key) {
            if self.groups.len() >= GROUP_CAP {
                self.groups.clear();
            }
            let view = |t: &Texture, dim: TextureViewDimension| t.create_view(&TextureViewDescriptor { dimension: Some(dim), ..default() });
            let (state_v, look_v, start_v) =
                (view(&state.texture, TextureViewDimension::D2), view(&look.texture, TextureViewDimension::D2Array), view(&start.texture, TextureViewDimension::D2));
            let group = device.create_bind_group(
                FILE,
                &pipes.layout,
                &[
                    BindGroupEntry { binding: 0, resource: BindingResource::Buffer(BufferBinding { buffer: &pipes.uniform, offset: 0, size: NonZeroU64::new(WINDOW) }) },
                    BindGroupEntry { binding: 1, resource: BindingResource::TextureView(&atlas.maps[d].view) },
                    BindGroupEntry { binding: 2, resource: BindingResource::TextureView(&atlas.maps[a].view) },
                    BindGroupEntry { binding: 3, resource: BindingResource::TextureView(&atlas.maps[p].view) },
                    BindGroupEntry { binding: 4, resource: BindingResource::TextureView(&ramp.texture_view) },
                    BindGroupEntry { binding: 5, resource: BindingResource::TextureView(&molten.texture_view) },
                    BindGroupEntry { binding: 6, resource: BindingResource::Sampler(&pipes.sampler) },
                    BindGroupEntry { binding: 7, resource: BindingResource::TextureView(&start_v) },
                    BindGroupEntry { binding: 8, resource: BindingResource::TextureView(&state_v) },
                    BindGroupEntry { binding: 9, resource: BindingResource::TextureView(&look_v) },
                    BindGroupEntry { binding: 10, resource: pipes.extent.as_entire_binding() },
                    BindGroupEntry { binding: 11, resource: BindingResource::TextureView(&atlas.maps[water].view) },
                ],
            );
            self.groups.insert(key, group);
        }
        let group = &self.groups[&key];
        let [w, h] = order.maps.size;
        if capture {
            // (A reused set's extent starts again with its start.)
            encoder.clear_buffer(&pipes.extent, EXTENT_BYTES * set as u64, Some(EXTENT_BYTES));
        }
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some("usim_draw_maps"), timestamp_writes: None });
        pass.set_bind_group(0, &**group, &[offset as u32]);
        pass.set_pipeline(&pipes.fill);
        pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        pass.set_pipeline(&pipes.poles);
        pass.dispatch_workgroups(1, 1, 1);
        drop(pass);
        if capture && let Ok(mut m) = started.0.lock() {
            m.insert(set, generation);
            info!("throw: surface: set {set}'s draw maps took their start copy");
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::shader_text::{assert_same_record, shader, source};

    #[test]
    fn the_draw_constants_are_the_shaders() {
        assert_same_record(&source("throw/surface/draw_gpu.rs"), "DrawConstants", &shader("usim/surface/draw_maps.wesl"), "DrawConstants", &[], &[]);
        use bevy::render::render_resource::ShaderType;
        assert!(super::DrawConstants::min_size().get() <= super::WINDOW, "a set's uniform window holds the constants");
    }

    /// The pass's bindings are the shader's, in order.
    #[test]
    fn the_layout_is_the_shaders() {
        let s = shader("usim/surface/draw_maps.wesl");
        let n = super::layout().entries.len();
        for b in 0..n {
            assert!(s.contains(&format!("@group(0) @binding({b})")), "binding {b}");
        }
        assert!(!s.contains(&format!("@group(0) @binding({n})")));
    }
}
