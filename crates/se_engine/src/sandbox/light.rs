//! How the sandbox's props and the weapon are lit: as the ground is. The port has no Bevy lights; the ground's light at a point
//! (the star through the air, the sky, cloud shadows, night, haze) comes from `ground_light.wesl` `point_light_at`, which the
//! Viltrumite mod's hero already runs once a frame for his own place (`hero_light.wesl`, `viltrumite/draw.rs`). The sandbox
//! runs the same pass a second time, for the player's place, with records of its own (`LightProbe`, `LightPass`), so it works
//! with the mod off, and every prop's material reads the result (`sandbox_prop.wesl`). That result takes a ship's shadow at the
//! player's place (`ground_light.wesl` `ship_shade_at`): the weapon is shadowed while he stands in it, and every prop follows the
//! player's point wherever it stands (a known limit of one record for all). The Sidewinder's own materials read a second copy
//! without it (`ship_light`), since they shadow themselves.

use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::core_3d::main_opaque_pass_3d;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::math::DVec3;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::ExtractedView;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::shader::ShaderRef;

use crate::camera::FlyCamera;
use crate::universe::UniverseSet;
use crate::viltrumite::draw::{ATTR_HERO_JOINTS, ATTR_HERO_WEIGHTS, LightParams, LightPass, LightProbe, LightTables, MainView};
use crate::volumetric_clouds::CloudShadowAssets;

use super::Sandbox;

/// A prop's or the weapon's material: a texture, a tint, and the two light records. Made once; never changed.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
#[bind_group_data(PropKey)]
pub struct PropMaterial {
    #[storage(0, read_only)]
    pub frame: Handle<ShaderBuffer>,
    #[storage(1, read_only)]
    pub light: Handle<ShaderBuffer>,
    #[texture(2)]
    #[sampler(3)]
    pub diffuse: Handle<Image>,
    /// rgb over the texture's colour; a the alpha under which pixels are cut out (0: none).
    #[uniform(4)]
    pub tint: Vec4,
    /// x light of its own (a share of daylight on white), y 1 when seen from both sides, z the least that daylight counts as
    /// (so a flash shows at night).
    #[uniform(5)]
    pub glow: Vec4,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PropKey {
    two_sided: bool,
}

impl From<&PropMaterial> for PropKey {
    fn from(m: &PropMaterial) -> Self {
        PropKey { two_sided: m.glow.y > 0.5 }
    }
}

impl Material for PropMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/sandbox_prop.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "shaders/sandbox_prop.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        cutout_mode(self.tint)
    }

    fn specialize(_pipeline: &MaterialPipeline, descriptor: &mut RenderPipelineDescriptor, layout: &MeshVertexBufferLayoutRef, key: MaterialPipelineKey<Self>) -> Result<(), SpecializedMeshPipelineError> {
        lit_pipeline(descriptor, layout, key.bind_group_data.two_sided, false)
    }
}

/// What the sandbox's three lit materials share (the props' `PropMaterial`, the weapon's `ViewMaterial`, the Skate 3 mod's
/// `SkaterMaterial`: the same bindings 0 to 5, a skinned one's palette at 6). Cut out where the tint's alpha says:
pub(crate) fn cutout_mode(tint: Vec4) -> AlphaMode {
    if tint.w > 0.0 { AlphaMode::Mask(tint.w) } else { AlphaMode::Opaque }
}

/// and one pipeline: position, normal and uv, then the joints and weights of a skinned one (the hero's attributes), seen
/// from both sides when the material says so.
pub(crate) fn lit_pipeline(descriptor: &mut RenderPipelineDescriptor, layout: &MeshVertexBufferLayoutRef, two_sided: bool, skinned: bool) -> Result<(), SpecializedMeshPipelineError> {
    let mut attributes = vec![Mesh::ATTRIBUTE_POSITION.at_shader_location(0), Mesh::ATTRIBUTE_NORMAL.at_shader_location(1), Mesh::ATTRIBUTE_UV_0.at_shader_location(2)];
    if skinned {
        attributes.extend([ATTR_HERO_JOINTS.at_shader_location(3), ATTR_HERO_WEIGHTS.at_shader_location(4)]);
    }
    descriptor.vertex.buffers = vec![layout.0.get_layout(&attributes)?];
    if two_sided {
        descriptor.primitive.cull_mode = None;
    }
    Ok(())
}

/// A skinned thing's bone palette (the weapon in hand, the skater): one buffer of a matrix a bone, kept here and written in
/// place each frame, never a material. Zeros put every vertex at the camera: nothing is drawn until the first real pose.
pub(crate) struct Palette {
    pub buffer: Handle<ShaderBuffer>,
    bytes: Vec<u8>,
}

impl Palette {
    pub fn new(buffers: &mut Assets<ShaderBuffer>, bones: usize) -> Palette {
        Palette { buffer: buffers.add(ShaderBuffer::new(vec![0u8; bones * 64], RenderAssetUsages::default())), bytes: vec![0u8; bones * 64] }
    }

    /// Bone `i`'s matrix for this frame.
    pub fn set(&mut self, i: usize, m: &Mat4) {
        self.bytes[i * 64..(i + 1) * 64].copy_from_slice(bytemuck::cast_slice(&m.to_cols_array()));
    }

    /// This frame's matrices into the buffer, in place.
    pub fn upload(&self, buffers: &mut Assets<ShaderBuffer>) {
        if let Some(mut b) = buffers.get_mut(&self.buffer) {
            if let Some(d) = b.cast_slice_mut::<u8>() {
                let n = d.len().min(self.bytes.len());
                d[..n].copy_from_slice(&self.bytes[..n]);
            }
        }
    }
}

/// The sandbox's light records, and what the pass needs of them in the render world.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct PropLight {
    pub on: bool,
    pub frame: Handle<ShaderBuffer>,
    /// The light at the player's place with a ship's shadow there (the props, the weapon, the skater).
    pub light: Handle<ShaderBuffer>,
    /// The same light without the ship's shadow, for the Sidewinder's own materials and its shadow passes (the same bits with
    /// no ship).
    pub ship_light: Handle<ShaderBuffer>,
    /// Towards the star the record's light comes from (the render frame's axes), this frame.
    pub sun: Vec3,
    tables: Option<LightTables>,
}

/// The record itself, kept so nothing is allocated a frame.
#[derive(Resource)]
struct PropLightRecord(LightProbe);

#[derive(Resource, Default)]
struct PropLightPass(LightPass);

pub fn build(app: &mut App) {
    app.add_plugins(MaterialPlugin::<PropMaterial>::default())
        .add_plugins(ExtractResourcePlugin::<PropLight>::default())
        .add_systems(Startup, make_records)
        // After the camera is where the frame draws from and the ground's own light record is this frame's.
        .add_systems(PostUpdate, update_light.after(UniverseSet::Camera).after(crate::terrain::update_node_transforms).before(UniverseSet::FloatingOrigin));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .init_resource::<PropLightPass>()
        .add_systems(Render, prepare_pass.in_set(RenderSystems::PrepareBindGroups).run_if(resource_exists::<PropLight>))
        .add_systems(Core3d, run_pass.in_set(Core3dSystems::Prepass).before(main_opaque_pass_3d));
}

fn make_records(mut commands: Commands, mut buffers: ResMut<Assets<ShaderBuffer>>) {
    let probe = LightProbe::new();
    let frame = buffers.add(ShaderBuffer::new(probe.frame_bytes(), RenderAssetUsages::default()));
    let light = buffers.add(ShaderBuffer::new(LightProbe::light_bytes(), RenderAssetUsages::RENDER_WORLD));
    let ship_light = buffers.add(ShaderBuffer::new(LightProbe::light_bytes(), RenderAssetUsages::RENDER_WORLD));
    commands.insert_resource(PropLight { on: false, frame, light, ship_light, sun: Vec3::ZERO, tables: None });
    commands.insert_resource(PropLightRecord(probe));
}

/// The light at the camera's place while the sandbox has anything to show: his weapon, props, or the Sidewinder.
#[allow(clippy::too_many_arguments)]
fn update_light(sb: Res<Sandbox>, ship: Res<crate::sidewinder::Sidewinder>, cam: Res<FlyCamera>, mut light: ResMut<PropLight>, mut record: ResMut<PropLightRecord>, mut buffers: ResMut<Assets<ShaderBuffer>>, p: LightParams) {
    // (And the Sidewinder, parked or flown: it is lit as the props are.)
    let on = sb.world.as_ref().is_some_and(|w| sb.walking() || w.prop_count() > 0) || ship.parked.is_some() || sb.mode == super::Mode::Pilot;
    if light.on != on {
        light.on = on;
    }
    if !on {
        return;
    }
    // The one point every prop, the weapon, the skater and the ship's own materials are lit at: the camera's place. Seated,
    // that is the eye inside the cockpit, so every prop and the skater dim while a strut of the canopy shades the eye (a known
    // limit of one record for all; the ship's own materials read the copy without the ship's shadow).
    let near = record.0.fill(&p, cam.pos, cam.pos, cam.rot * DVec3::Y);
    let sun = record.0.sun_dir();
    if light.sun != sun {
        light.sun = sun;
    }
    let tables = near.and_then(|t| t.atmosphere.as_ref()).map(|a| (a.inscatter.clone(), a.transmittance.clone(), a.irradiance.clone()));
    if light.tables != tables {
        light.tables = tables;
    }
    if let Some(mut b) = buffers.get_mut(&light.frame) {
        record.0.write(&mut b);
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_pass(
    input: Res<PropLight>,
    mut pass: ResMut<PropLightPass>,
    shadow: Option<Res<CloudShadowAssets>>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    images: Res<RenderAssets<GpuImage>>,
    fallback: Res<FallbackImage>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    assets: Res<AssetServer>,
) {
    pass.0.prepare(input.on, &input.frame, &input.light, Some(&input.ship_light), input.tables.as_ref(), shadow.as_deref(), &buffers, &images, &fallback, &cache, &device, &assets);
}

fn run_pass(_view: ViewQuery<&ExtractedView, MainView>, pass: Res<PropLightPass>, cache: Res<PipelineCache>, mut ctx: RenderContext) {
    pass.0.run(&cache, &mut ctx);
}
