//! Each terrain patch uses one record for the ground and its edge walls.
//! Water has a separate record. Share biome tables across the body and pack
//! patch records in small uniform buffers. wgpu sizes every pass's tracker to
//! the peak buffer count, even after the camera leaves the surface.

use bevy::ecs::system::SystemParamItem;
use bevy::prelude::{Local, Res};
use bevy::render::render_resource::{
    AsBindGroup, AsBindGroupError, BindGroupBuilder, BindGroupLayout, BindGroupLayoutEntry,
    BindingType, Buffer, BufferBindingType, BufferDescriptor, BufferInitDescriptor, BufferUsages, ShaderStages,
    ShaderType, UnpreparedBindingResource, encase,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};

use super::{BiomeUniform, CloudBindings, CloudMaterial, CloudUniform, PatchBindings, PlanetMaterial, PlanetMaterialKey, PlanetUniform};

/// All the nodes of a body read the same biome tables. Share the GPU uniform
/// even across pages. The last node drops it when it leaves the cache.
#[derive(Debug, Default)]
pub(crate) struct Biomes {
    values: BiomeUniform,
    buffer: std::sync::OnceLock<Buffer>,
}

impl Biomes {
    pub(super) fn new(values: BiomeUniform) -> Self {
        Self { values, buffer: Default::default() }
    }

    /// Only omit effects known to be inactive for this particular uniform
    /// snapshot. Installing an impact map changes the key along with the maps.
    pub(super) fn standard_ground(&self, u: &PlanetUniform) -> bool {
        u.water.w <= 0.5 && u.surface.x == 0.0 && u.lava.x == 0.0 && self.values.giant[1].y <= 0.5
    }

    fn get(&self, device: &RenderDevice) -> Buffer {
        self.buffer.get_or_init(|| {
            let mut bytes = encase::UniformBuffer::new(Vec::new());
            bytes.write(&self.values).expect("biome uniform layout");
            device.create_buffer_with_data(&BufferInitDescriptor {
                label: Some("terrain_biomes"),
                contents: bytes.as_ref(),
                usage: BufferUsages::UNIFORM,
            })
        }).clone()
    }
}

// Sixteen records fit the minimum 16 KiB uniform binding on every adapter.
// Append to a page exactly once per patch. A new snapshot gets a new slot:
// there is no reuse while a queued draw might still reference the old one.
// The last material using each page drops it automatically.
const SLOTS: usize = 16;

#[derive(Clone, Debug)]
pub(crate) struct PatchUniform {
    page: Buffer,
    index: Buffer,
}

// Cloud shells and ground patches use separate pages and record strides.
pub struct Pages<T> {
    indices: Option<[Buffer; SLOTS]>,
    current: Option<(Buffer, usize)>,
    record: std::marker::PhantomData<fn() -> T>,
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self { indices: None, current: None, record: std::marker::PhantomData }
    }
}

impl<T: ShaderType + encase::internal::WriteInto> Pages<T> {
    fn write(&mut self, device: &RenderDevice, queue: &RenderQueue, uniform: &T) -> PatchUniform {
        let stride = T::min_size().get();
        let indices = self.indices.get_or_insert_with(|| std::array::from_fn(|i| {
            device.create_buffer_with_data(&BufferInitDescriptor {
                label: Some("planet_patch_index"),
                contents: &(i as u32).to_ne_bytes(),
                usage: BufferUsages::UNIFORM,
            })
        }));
        let (page, slot) = self.current.get_or_insert_with(|| {
            let buffer = device.create_buffer(&BufferDescriptor {
                label: Some("planet_patch_page"),
                size: stride * SLOTS as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            (buffer, 0)
        });
        let mut bytes = encase::UniformBuffer::new(Vec::with_capacity(stride as usize));
        bytes.write(uniform).expect("planet uniform layout");
        debug_assert_eq!(bytes.as_ref().len() as u64, stride);
        queue.write_buffer(page, *slot as u64 * stride, bytes.as_ref());
        let snapshot = PatchUniform { page: page.clone(), index: indices[*slot].clone() };
        *slot += 1;
        if *slot == SLOTS {
            self.current = None;
        }
        snapshot
    }
}

fn uniform<T: ShaderType>(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::VERTEX_FRAGMENT,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: Some(T::min_size()),
        },
        count: None,
    }
}

impl AsBindGroup for PlanetMaterial {
    type Data = PlanetMaterialKey;
    type Param = (<PatchBindings as AsBindGroup>::Param, Res<'static, RenderQueue>, Local<'static, Pages<PlanetUniform>>);

    fn label() -> &'static str {
        "PlanetMaterial"
    }

    fn bind_group_data(&self) -> Self::Data {
        self.into()
    }

    fn bind_group_layout_entries(device: &RenderDevice, force_no_bindless: bool) -> Vec<BindGroupLayoutEntry> {
        let mut entries = PatchBindings::bind_group_layout_entries(device, force_no_bindless);
        entries.insert(0, uniform::<[PlanetUniform; SLOTS]>(0));
        entries.push(uniform::<u32>(15));
        entries.push(uniform::<BiomeUniform>(37));
        entries
    }

    fn build_bind_group(
        &self,
        layout: &BindGroupLayout,
        device: &RenderDevice,
        param: &mut SystemParamItem<'_, '_, Self::Param>,
        force_no_bindless: bool,
        output: &mut BindGroupBuilder,
    ) -> Result<(), AsBindGroupError> {
        self.patch.build_bind_group(layout, device, &mut param.0, force_no_bindless, output)?;
        // Wait for the normal maps and other dependencies before uploading.
        let uniform = self.patch.uniform.get_or_init(|| param.2.write(device, &param.1, &self.u));
        output.push((0, UnpreparedBindingResource::Buffer(uniform.page.clone())));
        output.push((15, UnpreparedBindingResource::Buffer(uniform.index.clone())));
        output.push((37, UnpreparedBindingResource::Buffer(self.biomes.get(device))));
        Ok(())
    }
}

// Flat cloud layers can add multiple patches for each terrain node. Allocate
// their records only after all sampled textures and light buffers are ready.
impl AsBindGroup for CloudMaterial {
    type Data = ();
    type Param = (<CloudBindings as AsBindGroup>::Param, Res<'static, RenderQueue>, Local<'static, Pages<CloudUniform>>);

    fn label() -> &'static str {
        "CloudMaterial"
    }

    fn bind_group_data(&self) {}

    fn bind_group_layout_entries(device: &RenderDevice, force_no_bindless: bool) -> Vec<BindGroupLayoutEntry> {
        let mut entries = CloudBindings::bind_group_layout_entries(device, force_no_bindless);
        entries.insert(0, uniform::<[CloudUniform; SLOTS]>(0));
        entries.push(uniform::<u32>(11));
        entries
    }

    fn build_bind_group(
        &self,
        layout: &BindGroupLayout,
        device: &RenderDevice,
        param: &mut SystemParamItem<'_, '_, Self::Param>,
        force_no_bindless: bool,
        output: &mut BindGroupBuilder,
    ) -> Result<(), AsBindGroupError> {
        self.bindings.build_bind_group(layout, device, &mut param.0, force_no_bindless, output)?;
        let u = param.2.write(device, &param.1, &self.u);
        output.push((0, UnpreparedBindingResource::Buffer(u.page)));
        output.push((11, UnpreparedBindingResource::Buffer(u.index)));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_text::shader;

    #[test]
    fn only_ordinary_ground_can_skip_impacts_eruptions_and_gas_bands() {
        let mut b = Biomes::default();
        let mut u = PlanetUniform::default();
        assert!(b.standard_ground(&u));
        for kind in [1.0, 2.0, 3.0] {
            u.lava.x = kind;
            assert!(!b.standard_ground(&u));
        }
        u.lava.x = 0.0;
        for kind in [1.0, 2.0] {
            u.surface.x = kind;
            assert!(!b.standard_ground(&u));
        }
        u.surface.x = 0.0;
        assert!(b.standard_ground(&u));
        u.water.w = 1.0;
        assert!(!b.standard_ground(&u));
        u.water.w = 0.0;
        b.values.giant[1].y = 1.0;
        assert!(!b.standard_ground(&u));
    }

    #[test]
    fn pages_fit_uniform_limits_and_match_shader_slots() {
        let stride = PlanetUniform::min_size().get();
        let size = <[PlanetUniform; SLOTS]>::min_size().get();
        assert_eq!(stride % 16, 0);
        assert_eq!(stride * SLOTS as u64, size);
        assert!(size <= 16 * 1024);
        assert!(BiomeUniform::min_size().get() <= 16 * 1024);
        let shader = shader("planet.wesl");
        assert!(shader.contains(&format!("@binding(0) var<uniform> patches: array<Planet, {SLOTS}>;")));
        assert!(shader.contains("@binding(15) var<uniform> patch_slot: u32;"));
        assert!(shader.contains("@binding(37) var<uniform> biomes: Biomes;"));
    }

    #[test]
    fn flat_cloud_records_fit_the_uniform_page_and_use_their_own_slot() {
        let size = <[CloudUniform; SLOTS]>::min_size().get();
        assert!(size <= 16 * 1024);
        assert_eq!(CloudUniform::min_size().get() * SLOTS as u64, size);
        let src = shader("clouds.wesl");
        assert!(src.contains(&format!("@binding(0) var<uniform> cloud_page: array<Clouds, {SLOTS}>;")));
        assert!(src.contains("@binding(11) var<uniform> cloud_slot: u32;"));
        assert_eq!(src.matches("let clouds = &cloud_page[cloud_slot];").count(), 2);
    }

    #[test]
    fn separate_writes_match_a_packed_array_including_water_and_last_slot() {
        // No padding can be missing between independently uploaded records.
        let records: [PlanetUniform; SLOTS] = std::array::from_fn(|i| {
            let mut record = PlanetUniform { slot: (i + 7) as u32, ..Default::default() };
            record.water.w = (i % 2) as f32;
            record.planet.y = i as f32;
            record
        });
        let mut array = encase::UniformBuffer::new(Vec::<u8>::new());
        array.write(&records).unwrap();
        let mut packed = Vec::new();
        for record in records {
            let mut single = encase::UniformBuffer::new(Vec::<u8>::new());
            single.write(&record).unwrap();
            packed.extend_from_slice(single.as_ref());
        }
        assert_eq!(packed.len() as u64, <[PlanetUniform; SLOTS]>::min_size().get());
        assert!(packed.as_slice() == array.as_ref());
    }
}
