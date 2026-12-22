//! Reuse the 69-period Perlin gradients on terra worlds. Build on the same
//! GPU that runs gg_hash so its floating-point hash agrees with the terrain.
//! Airless patches need the existing 64-cube for cellular noise instead.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::texture_storage_3d;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

use super::VertexNoise;

// A repeated border lets the shader fetch the far corner without wrapping each load.
const SIDE: u32 = 70;
const FORMAT: TextureFormat = TextureFormat::Rgba32Float;

#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct Gradients {
    image: Handle<Image>,
    ready: Arc<AtomicBool>,
}

impl Gradients {
    pub(super) fn allocate(commands: &mut Commands, images: &mut Assets<Image>) -> Option<Self> {
        // Keep the original arithmetic and avoid a 5.24 MiB allocation on small cards.
        if crate::memory::gpu_budget_mb() < 2048 {
            return None;
        }
        let size = Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: SIDE };
        let mut image = Image::new_uninit(size, TextureDimension::D3, FORMAT, RenderAssetUsages::RENDER_WORLD);
        image.texture_descriptor.usage = TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING;
        let table = Self { image: images.add(image), ready: default() };
        commands.insert_resource(table.clone());
        Some(table)
    }

    pub(super) fn ready_texture(&self) -> Option<&Handle<Image>> {
        self.ready.load(Ordering::Acquire).then_some(&self.image)
    }

    pub(super) fn texture(&self, noise: VertexNoise) -> Option<&Handle<Image>> {
        let terra = matches!(noise, VertexNoise::Terra | VertexNoise::TerraPartial | VertexNoise::TerraClimate);
        if terra { self.ready_texture() } else { None }
    }
}

#[derive(Resource)]
struct Pipeline(BindGroupLayoutDescriptor, CachedComputePipelineId);

pub(super) fn build(app: &mut App) {
    app.add_plugins(ExtractResourcePlugin::<Gradients>::default());
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render.add_systems(RenderStartup, init).add_systems(Render, fill.in_set(RenderSystems::PrepareBindGroups));
}

fn init(mut commands: Commands, assets: Res<AssetServer>, cache: Res<PipelineCache>) {
    let layout = BindGroupLayoutDescriptor::new(
        "terrain_gradients",
        &BindGroupLayoutEntries::single(ShaderStages::COMPUTE, texture_storage_3d(FORMAT, StorageTextureAccess::WriteOnly)),
    );
    let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("terrain_gradients".into()),
        layout: vec![layout.clone()],
        shader: assets.load("shaders/terrain_gradients.wesl"),
        shader_defs: vec!["MAKE_GRADIENTS".into()],
        entry_point: Some("fill".into()),
        ..default()
    });
    commands.insert_resource(Pipeline(layout, id));
}

fn fill(
    table: Option<Res<Gradients>>,
    pipe: Res<Pipeline>,
    cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    let Some(table) = table else { return };
    if table.ready.load(Ordering::Relaxed) {
        return;
    }
    let (Some(pipeline), Some(gpu)) = (cache.get_compute_pipeline(pipe.1), images.get(&table.image)) else { return };
    let layout = cache.get_bind_group_layout(&pipe.0);
    let group = device.create_bind_group("terrain_gradients", &layout, &BindGroupEntries::single(&gpu.texture_view));
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor { label: Some("terrain_gradients") });
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        let n = SIDE.div_ceil(4);
        pass.dispatch_workgroups(n, n, n);
    }
    queue.submit([encoder.finish()]);
    table.ready.store(true, Ordering::Release);
    info!("terrain: gradient table ready");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ready_terra_materials_may_replace_the_cellular_texture() {
        let t = Gradients { image: Handle::default(), ready: default() };
        for noise in VertexNoise::ALL {
            assert!(t.texture(noise).is_none());
        }
        t.ready.store(true, Ordering::Release);
        assert!(t.texture(VertexNoise::None).is_none());
        assert!(t.texture(VertexNoise::Selena).is_none());
        for noise in [VertexNoise::Terra, VertexNoise::TerraPartial, VertexNoise::TerraClimate] {
            assert_eq!(t.texture(noise), Some(&t.image));
        }
    }

    #[test]
    fn lattice_includes_both_sides_of_the_wrap() {
        use crate::shader_text::shader;
        let period = SIDE - 1;
        let src = shader("terrain_gradients.wesl");
        assert!(shader("gas_giant.wesl").contains(&format!("const DOMAIN: f32 = {period}.0;")));
        assert!(src.contains(&format!("id % vec3<u32>({period}u)")));
        assert!(src.contains(&format!("textureDimensions(noise_tex).x != {SIDE}u")));
        assert_ne!(SIDE, se_core::tg::NOISE3D_SIZE as u32);
        for i in -138_i32..=138 {
            let p = i as f32;
            let k = (p - (p * (1.0 / period as f32)).floor() * period as f32) as u32;
            assert_eq!(k, i.rem_euclid(period as i32) as u32);
            assert!(k + 1 < SIDE);
            assert_eq!((k + 1) % period, (i + 1).rem_euclid(period as i32) as u32);
        }
    }
}
