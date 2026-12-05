//! The light at a point, as the ground takes it: the service the hero's draws (`draw.rs`), the sandbox's props and weapon
//! (`sandbox/light.rs`), the Skate 3 mod's skater and the Sidewinder all read. It lived in `draw.rs` until 2026-11-29.
//!
//! - **The records.** `HeroFrameGpu` (`hero_frame.wesl` `HeroFrame`): a place, its up, the street lamps there, the near body's
//!   light record and atmosphere, and, for the hero alone, his joints and his shadow's plane. `HeroLightGpu`: what the pass
//!   writes back.
//! - **`light_record`** fills a frame record for a place: near a body with a fresh light record it copies that body's own
//!   (`body_light`), otherwise the CPU fills the same record (`free_light`: the stars with their shadows and atmospheres on
//!   the way, no tables).
//! - **`LightProbe`** is a record with its street lamps' timer and task (`town_light`, `town_job`): `fill` it for a place each
//!   frame and `write` it to its buffer.
//! - **`LightPass`** is the compute pass (`hero_light.wesl`, the ground's `point_light_at`) that turns a frame record into a
//!   light record: one for the hero, one for the sandbox.

use bevy::ecs::system::SystemParam;
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, storage_buffer_read_only_sized, storage_buffer_sized, texture_2d, texture_3d, texture_cube};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::tasks::{AsyncComputeTaskPool, Task, futures::check_ready};
use se_core::catalog::ObjectRef;
use se_core::hero_asset::MAX_BONES;
use se_core::procgen::civilization::culture;
use se_core::upos::UPos;

use crate::atmosphere::AtmosphereParamsUniform;
use crate::color_correction::ColorCorrection;
use crate::data::SeData;
use crate::stars::StarSettings;
use crate::system::{AmbientLighting, BatchedSprite, LightingFade, SystemBody, illum_color, planet_shine, star_tint};
use crate::terrain::{ATM_SUN_SCALE, PatchLight, Terrain, TileCaches};
use crate::volumetric_clouds::CloudShadowAssets;

use super::tune;
use super::{LightPath, smooth};

/// `ground_light.wesl` `LightBody`.
#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct LightBodyGpu {
    m0: Vec4,
    m1: Vec4,
    m2: Vec4,
    centre: Vec4,
    atm_flags: Vec4,
    key: Vec4,
}

/// `hero_frame.wesl` `HeroFrame`.
#[derive(Clone, Copy, ShaderType)]
pub(crate) struct HeroFrameGpu {
    pub(super) joints: [[Vec4; 3]; MAX_BONES],
    pub(super) point: Vec4,
    pub(super) up: Vec4,
    pub(super) town: Vec4,
    // His body's heat glow, gone (the user, 2026-11-12): always 0, kept so the record's layout stays (hero_frame.wesl, read by
    // sandbox_prop.wesl and sandbox_viewmodel.wesl too).
    pub(super) heat: Vec4,
    pub(super) heat_lee: Vec4,
    pub(super) heat_dir: Vec4,
    pub(super) shadow_plane: Vec4,
    pub(super) shadow: Vec4,
    pub(super) free_dir: [Vec4; 3],
    pub(super) free_color: [Vec4; 3],
    pub(super) body: LightBodyGpu,
    pub(super) atm: AtmosphereParamsUniform,
    pub(super) light: PatchLight,
}

impl Default for HeroFrameGpu {
    fn default() -> Self {
        HeroFrameGpu {
            joints: [[Vec4::ZERO; 3]; MAX_BONES],
            point: Vec4::ZERO,
            up: Vec4::Y,
            town: Vec4::ZERO,
            heat: Vec4::ZERO,
            heat_lee: Vec4::ZERO,
            heat_dir: Vec4::ZERO,
            shadow_plane: Vec4::ZERO,
            shadow: Vec4::ZERO,
            free_dir: [Vec4::ZERO; 3],
            free_color: [Vec4::ZERO; 3],
            body: LightBodyGpu::default(),
            atm: AtmosphereParamsUniform::default(),
            light: PatchLight::default(),
        }
    }
}

/// `hero_frame.wesl` `HeroLight`: written by the compute pass, never by the CPU.
#[derive(Clone, Copy, Default, ShaderType)]
struct HeroLightGpu {
    sun: Vec4,
    sky: Vec4,
    flat_e: Vec4,
    haze_t: Vec4,
    haze_a: Vec4,
}

/// The near body's inscatter, transmittance and irradiance tables, which a light pass reads (none in space).
pub(crate) fn light_tables(near_body: Option<&Terrain>) -> Option<LightTables> {
    near_body.and_then(|t| t.atmosphere.as_ref()).map(|a| (a.inscatter.clone(), a.transmittance.clone(), a.irradiance.clone()))
}

/// The light pass (`hero_light.wesl`) for one frame record and one light record: his own, and the sandbox's (its props
/// and weapon are lit at the player's place as he is at his: `sandbox/light.rs`). The pipeline is queued the first time it's on.
/// The light record takes a ship's shadow at its point; a second record (`plain`) gets the same light without it, for the
/// Sidewinder's own materials (the sandbox's); without one the pass writes that copy into a scratch buffer of its own.
#[derive(Default)]
pub(crate) struct LightPass {
    layout: Option<BindGroupLayoutDescriptor>,
    pipeline: Option<CachedComputePipelineId>,
    group: Option<BindGroup>,
    scratch: Option<Buffer>,
}

/// A light record of its own for something else lit as he is: the sandbox's props and weapon (`sandbox/light.rs`). Filled
/// each frame for a place; the light pass then works the light out there exactly as it does for him.
pub(crate) struct LightProbe {
    pub(super) frame: Box<HeroFrameGpu>,
    /// The street lamps at its place (`town_light`): frames to the next look, and how far into a town it is, being worked out,
    /// with the lamps' colour and strength that scales.
    town_timer: u32,
    town_task: Option<(Vec3, Task<f32>)>,
}

impl LightProbe {
    pub(crate) fn new() -> Self {
        LightProbe { frame: Box::default(), town_timer: 0, town_task: None }
    }

    /// The frame record's bytes (`HeroFrame`), and an empty light record's (`HeroLight`), to make the buffers from.
    pub(crate) fn frame_bytes(&self) -> Vec<u8> {
        crate::stars::gpu_bytes(&*self.frame)
    }

    pub(crate) fn light_bytes() -> Vec<u8> {
        crate::stars::gpu_bytes(&HeroLightGpu::default())
    }

    /// The record for `pos`, seen from the camera at `cam`; the body whose atmosphere tables the pass must read.
    pub(crate) fn fill<'a>(&mut self, p: &'a LightParams, pos: UPos, cam: UPos, cam_up: DVec3) -> Option<&'a Terrain> {
        self.fill_with(p, pos, cam, cam_up, LightPath::Auto).1
    }

    /// `fill` by a chosen light path (the hero's `hero light free`): the nearest body with its height, and the body whose
    /// tables the pass must read. The light record first, then the street lamps there.
    pub(super) fn fill_with<'a>(&mut self, p: &'a LightParams, pos: UPos, cam: UPos, cam_up: DVec3, path: LightPath) -> (Option<(&'a SystemBody, Option<&'a Terrain>, f64)>, Option<&'a Terrain>) {
        let (nearest, near) = light_record(&mut self.frame, p, pos, cam, cam_up, path);
        town_light(&mut self.frame, &mut self.town_timer, &mut self.town_task, || nearest.filter(|_| near.is_some()).and_then(|(b, t, _)| town_job(p, b, t?, pos)));
        (nearest, near)
    }

    /// Towards the star its light comes from (the render frame's axes): the direction the Sidewinder's shadow maps are drawn
    /// along (`sidewinder/shadow.rs`), which reads the sandbox's record.
    pub(crate) fn sun_dir(&self) -> Vec3 {
        self.frame.light.sun_dir.truncate()
    }

    /// Write the record into its buffer, in place.
    pub(crate) fn write(&self, buffer: &mut ShaderBuffer) {
        crate::stars::write_buffer_in_place(buffer, &*self.frame);
    }
}

/// The view he draws in: the main camera (as the scatter's).
pub(crate) type MainView = (With<ColorCorrection>, Without<crate::capture::CaptureView>);

/// What his light is worked out from.
#[derive(SystemParam)]
pub(crate) struct LightParams<'w, 's> {
    data: Option<Res<'w, SeData>>,
    fade: Res<'w, LightingFade>,
    settings: Res<'w, StarSettings>,
    ambient: Res<'w, AmbientLighting>,
    caches: Res<'w, TileCaches>,
    pub(super) bodies: Query<'w, 's, (Entity, &'static SystemBody, Option<&'static Terrain>)>,
    occluders: Query<'w, 's, (&'static SystemBody, Option<&'static Terrain>)>,
    clouds: Res<'w, crate::volumetric_clouds::VolumetricClouds>,
    sprites: Query<'w, 's, &'static BatchedSprite>,
    overrides: Res<'w, crate::throw::BodyOverrides>,
}

/// The light record from a near body with drawn ground, as the scatter's objects take it; `false` if there is
/// no such body.
fn body_light(f: &mut HeroFrameGpu, b: &SystemBody, t: &Terrain, cam: UPos) -> bool {
    let Some(u) = t.body_uniform.as_ref() else { return false };
    if !t.body_light_fresh {
        return false;
    }
    // (The record works in the terrain's units, `centre.w` its radius: drawn at the body's size, `throw::BodyOverrides`.)
    let m = crate::scatter::DMat3Ext::from_quat_scale(b.orient, b.drawn_shape());
    f.body = LightBodyGpu {
        m0: m.x_axis.extend(0.0),
        m1: m.y_axis.extend(0.0),
        m2: m.z_axis.extend(0.0),
        centre: b.pos.delta_m(cam).as_vec3().extend(t.radius as f32),
        atm_flags: Vec4::new(t.body_light.flags.x, u.atm_flags.y, u.atm_flags.z, u.atm_flags.w),
        key: Vec4::new(u.proc_params2.x, u.proc_params2.y, if t.atmosphere.is_some() { 1.0 } else { 0.0 }, 0.0),
    };
    f.atm = u.atm;
    f.light = t.body_light;
    f.free_dir = [Vec4::ZERO; 3];
    f.free_color = [Vec4::ZERO; 3];
    true
}

struct FreeLight {
    flux: f64,
    dir: Vec3,
    color: Vec3,
    star: bool,
}

/// The same record filled by the CPU: the stars of the most flux at `pos` (as ship.rs lights a ship), each
/// dimmed by what lies on its way, and the shine of the bodies around him (as system.rs `update_lighting`
/// lights a body). No tables, true metres. The brightest star is the record's main light, so its highlight and
/// the rest of `point_light_at` hold; the further lights go to `free_*`, taken with his own normals.
fn free_light(f: &mut HeroFrameGpu, p: &LightParams, pos: UPos, rel: Vec3, fill: f32) {
    use se_core::units::METERS_PER_AU;
    let mut lights: Vec<FreeLight> = Vec::with_capacity(8);
    let mut stars: Vec<(f64, UPos, Vec3)> = Vec::with_capacity(4);
    if let Some(cat) = p.data.as_deref().map(|d| &d.catalog) {
        // (A gone star lights nothing; one given another light lights with it: `throw::BodyOverrides`.)
        for (b, _) in p.occluders.iter().filter(|b| b.0.star && !b.0.gone) {
            let ObjectRef::Star(i) = b.obj else { continue };
            let s = &cat.stars[i as usize];
            let (lum, teff) = crate::system::star_light(cat, i, &p.overrides);
            let d = b.pos.delta_m(pos).length().max(1.0);
            let c = illum_color(Vec3::from_array(crate::stars::star_render_color(s.class.kind, teff)), teff as f32, &p.settings);
            let tint = star_tint(b, pos, &p.occluders, true);
            lights.push(FreeLight { flux: lum / (d / METERS_PER_AU).powi(2), dir: b.pos.delta_m(pos).normalize_or(DVec3::Y).as_vec3(), color: c * tint, star: true });
            stars.push((lum, b.pos, c));
        }
        lights.sort_by(|a, b| b.flux.total_cmp(&a.flux));
        if p.fade.planet_shine && !stars.is_empty() {
            let end_flux = p.fade.end_flux() / p.fade.planet_shine_bright.max(1e-30);
            let mut lit: Vec<(f64, UPos, Vec3)> = Vec::with_capacity(4);
            for (e, b, t) in &p.bodies {
                let ObjectRef::Body(i) = b.obj else { continue };
                if b.star || b.gone {
                    continue;
                }
                let albedo = Some(cat.bodies[i as usize].albedo).filter(|&a| a > 0.0).unwrap_or(0.36);
                lit.clear();
                let mut most = 0.0f64;
                for &(lum, star, c) in &stars {
                    let flux = lum / (star.delta_m(b.pos).length().max(1.0) / METERS_PER_AU).powi(2);
                    most = most.max(flux);
                    lit.push((flux, star, c));
                }
                // Most bodies are far too faint: skip them before the trigonometry (as update_lighting).
                let power = 2.0 * most * b.radius_m * b.radius_m * albedo * stars.len() as f64;
                if power < end_flux * b.pos.delta_m(pos).length_squared() {
                    continue;
                }
                let color = p.sprites.iter().find(|s| s.owner == e).map_or(Vec3::ONE, |s| Vec3::from_array(s.rgb));
                let hapke = t.map(|t| (t.surf_modulate.w, t.surf_hapke.x, t.surf_hapke.y));
                if let Some((flux, color)) = planet_shine(b.pos, b.radius_m, albedo, color, hapke, &lit, pos) {
                    let dir = b.pos.delta_m(pos).normalize_or(DVec3::Y).as_vec3();
                    lights.push(FreeLight { flux: flux * p.fade.planet_shine_bright, dir, color, star: false });
                }
            }
        }
    }
    if let Some((_, rest)) = lights.split_first_mut() {
        rest.sort_by(|a, b| b.flux.total_cmp(&a.flux));
    }
    lights.truncate(crate::system::MAX_LIGHTS);
    let k = p.fade.planet_intensities(&lights.iter().map(|l| (l.flux, l.star)).collect::<Vec<_>>());
    // (The list of intensities ends at the first light too faint to count: it can be empty, far from any star.)
    let (dir0, color0, k0) = lights.first().map_or((Vec3::Y, Vec3::ZERO, 0.0), |l| (l.dir, l.color, k.first().copied().unwrap_or(0.0)));
    f.light = PatchLight {
        sun_dir: dir0.extend(k0),
        sun_color: color0.extend(1.0),
        levels: Vec4::new(p.ambient.0, 0.0, 0.0, 0.0),
        ..default()
    };
    f.free_dir = [Vec4::ZERO; 3];
    f.free_color = [Vec4::ZERO; 3];
    let mut slots = 0;
    for (i, (l, k)) in lights.iter().zip(&k).skip(1).enumerate() {
        f.free_dir[i] = l.dir.extend(1.0);
        f.free_color[i] = (l.color * *k * ATM_SUN_SCALE).extend(0.0);
        slots = i + 1;
    }
    // Far from any light he'd be black against the stars: a faint light from the camera keeps him in sight. It goes as the
    // real light comes, so nothing near a star changes.
    let seen = (color0 * k0).max_element() * ATM_SUN_SCALE;
    if seen < fill && slots < f.free_dir.len() {
        f.free_dir[slots] = (-rel).normalize_or(Vec3::Y).extend(1.0);
        f.free_color[slots] = Vec3::splat(fill - seen).extend(0.0);
    }
    // `point_light_at` sees a body 1,000 km under him along the main light, so its horizon is no shadow; the
    // record's clouds never match it.
    f.body = LightBodyGpu {
        m0: Vec4::X,
        m1: Vec4::Y,
        m2: Vec4::Z,
        centre: (f.point.truncate() - dir0 * 1.0e6).extend(1.0e3),
        atm_flags: Vec4::new(0.0, ATM_SUN_SCALE, 0.0, 0.0),
        key: Vec4::new(-1.0, 0.0, 0.0, 0.0),
    };
    f.atm = AtmosphereParamsUniform::default();
}

/// The street lamps where he is: their colour and strength, fading out a few hundred metres up, and a task
/// asking how much town stands under him (the ground's own density, from the sources it draws its streets by; a
/// map body's reads a lights tile, so never on the main thread). `None` where there are none: not over a colony's
/// domes, and not below level 2 (a village has hearths, no street lamps).
fn town_job(p: &LightParams, b: &SystemBody, t: &Terrain, pos: UPos) -> Option<(Vec3, Task<f32>)> {
    let (level, seed) = t.civ?;
    if t.domes {
        return None;
    }
    let local = b.from_drawn(b.orient.inverse() * pos.delta_m(b.pos));
    let dir = local.try_normalize()?;
    let ground = t.surface_sample(dir)?.0;
    let height = local.length() - t.radius - ground;
    if height >= tune::TOWN_TOP_M {
        return None;
    }
    let ctx = t.town_ctx(&p.caches)?;
    let vfs = p.data.as_deref()?.vfs.clone();
    let rgb = if t.has_color_map() { [1.0, 0.68, 0.32] } else { culture(seed, level).light };
    let m = rgb[0].max(rgb[1]).max(rgb[2]).max(1e-3);
    let fade = 1.0 - smooth(tune::TOWN_FADE_M, tune::TOWN_TOP_M, height);
    let tint = Vec3::from_array(rgb) / m * fade as f32 * tune::TOWN_LAMPS;
    Some((tint, AsyncComputeTaskPool::get().spawn(async move { ctx.town_at(dir, ground as f32, &vfs) })))
}

/// The street lamps' light in a frame record (`town`): how far into a town its place is, asked every `TOWN_EVERY_FRAMES`
/// and off the main thread (`job`: `town_job`), for him and for the sandbox's props and weapon.
fn town_light(f: &mut HeroFrameGpu, timer: &mut u32, task: &mut Option<(Vec3, Task<f32>)>, job: impl FnOnce() -> Option<(Vec3, Task<f32>)>) {
    if let Some((tint, t)) = task.as_mut() {
        if let Some(share) = check_ready(t) {
            f.town = (*tint * share).extend(0.0);
            *task = None;
        }
    } else if *timer == 0 {
        *timer = tune::TOWN_EVERY_FRAMES;
        *task = job();
        if task.is_none() {
            f.town = Vec4::ZERO;
        }
    } else {
        *timer -= 1;
    }
}

/// How much of the light above gets down to him in a giant's decks, `h` m over its radius, its scale height `scale` m. (The ground's rule
/// for a cloud shadow, whose floor is a quarter, would leave him brighter than the deck round him by ten times and more.)
fn deck_light(h: f64, scale: f64) -> f64 {
    let d = (tune::DECK_TOP_H - h / scale).max(0.0);
    let share = (tune::DECK_NEAR.0 * (-d / tune::DECK_NEAR.1).exp() + tune::DECK_FAR.0 * (-d / tune::DECK_FAR.1).exp()).min(1.0);
    share * (1.0 - smooth(tune::DECK_DARK_H.0, tune::DECK_DARK_H.1, -(-h / scale)))
}

/// The light record at `pos` (`HeroFrame`'s `point` 0.3 m over it, `up`, the near body's record or the CPU's, the faint fill), from
/// the camera at `cam`; `cam_up` the up with no body near. Returns the nearest body (with the height over its radius) and the body
/// whose record and tables were taken. His own (`update_hero`); in the aftermath the nearest crater's (`aftermath_light`).
pub(super) fn light_record<'a>(f: &mut HeroFrameGpu, p: &'a LightParams, pos: UPos, cam: UPos, cam_up: DVec3, path: LightPath) -> (Option<(&'a SystemBody, Option<&'a Terrain>, f64)>, Option<&'a Terrain>) {
    let rel_f = pos.delta_m(cam).as_vec3();
    let nearest = p
        .bodies
        .iter()
        .filter(|(_, b, _)| !b.star && !b.gone && b.radius_m > 0.0)
        // (Above the radius in the sphere frame, the atmosphere's and the clouds' heights: on a flattened body the
        // radial distance reads up to flattening x radius too low.)
        .map(|(_, b, t)| (b, t, b.from_shape(b.orient.inverse() * pos.delta_m(b.pos)).length() - b.radius_m))
        .min_by(|a, b| a.2.total_cmp(&b.2));
    let up = nearest.map_or(cam_up, |(b, _, _)| pos.delta_m(b.pos).normalize_or(DVec3::Y)).as_vec3();
    // Deep in the decks of a giant whose clouds are on: only they can take him under its radius, and only what they let through reaches him.
    let down = nearest.and_then(|(b, t, h)| {
        let t = t?;
        let decks = t.proc.kind.is_giant() && p.bodies.iter().any(|(e, o, _)| o.obj == b.obj && p.clouds.active == Some(e));
        decks.then(|| deck_light(h, crate::volumetric_clouds::giant_scale_height(t)))
    });
    f.point = (rel_f + up * 0.3).extend(down.unwrap_or(1.0) as f32);
    f.up = up.extend(0.0);
    // The body whose light he takes: the nearest, under its atmosphere's top.
    let near_body = nearest.filter(|_| path == LightPath::Auto).and_then(|(b, t, h)| {
        let t = t?;
        let limit = t.atmosphere.as_ref().map_or(b.radius_m * tune::BODY_LIGHT_AIRLESS_RADII, |a| a.top_radius_m(b.radius_m) - b.radius_m);
        (h < limit && body_light(f, b, t, cam)).then_some(t)
    });
    if near_body.is_none() {
        // Near a body the night's level, in its shadow in orbit too; the top of its air mustn't be a step in his brightness.
        let far = nearest.map_or(1.0, |(b, _, h)| smooth(tune::FILL_NEAR_RADII * b.radius_m, tune::FILL_FAR_RADII * b.radius_m, h)) as f32;
        let fill = tune::FAINT_FILL_NIGHT + (tune::FAINT_FILL - tune::FAINT_FILL_NIGHT) * far;
        free_light(f, p, pos, rel_f, fill);
    } else {
        // The same faint light once the star has set: over a dark sea at night he'd be nowhere otherwise.
        let night = smooth(tune::FILL_NIGHT_FROM, tune::FILL_NIGHT_TO, -(f.light.sun_dir.truncate().normalize_or(Vec3::Y).dot(up) as f64)) as f32;
        // (Below a giant's decks, where no light gets down.)
        let fill = (tune::FAINT_FILL_NIGHT * night).max(tune::FAINT_FILL_DEEP * (1.0 - smooth(0.0, 0.03, down.unwrap_or(1.0)) as f32));
        if fill > 0.0 {
            f.free_dir[0] = (-rel_f).normalize_or(Vec3::Y).extend(1.0);
            f.free_color[0] = Vec3::splat(fill).extend(0.0);
        }
    }
    (nearest, near_body)
}

/// The body's inscatter, transmittance and irradiance tables.
pub(crate) type LightTables = (Handle<Image>, Handle<Image>, Handle<Image>);

impl LightPass {
    /// This frame's bind group (none while it's off or something of it isn't on the GPU yet).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        &mut self,
        on: bool,
        frame: &Handle<ShaderBuffer>,
        light: &Handle<ShaderBuffer>,
        plain: Option<&Handle<ShaderBuffer>>,
        tables: Option<&LightTables>,
        shadow: Option<&CloudShadowAssets>,
        buffers: &RenderAssets<GpuShaderBuffer>,
        images: &RenderAssets<GpuImage>,
        fallback: &FallbackImage,
        cache: &PipelineCache,
        device: &RenderDevice,
        assets: &AssetServer,
    ) {
        let pass = self;
    pass.group = None;
    if !on {
        return;
    }
    if pass.layout.is_none() {
        let filt = || TextureSampleType::Float { filterable: true };
        let layout = BindGroupLayoutDescriptor::new(
            "hero_light",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    storage_buffer_read_only_sized(false, None),
                    storage_buffer_sized(false, None),
                    texture_3d(filt()),
                    texture_2d(filt()),
                    texture_2d(filt()),
                    sampler(SamplerBindingType::Filtering),
                    texture_cube(filt()),
                    sampler(SamplerBindingType::Filtering),
                    storage_buffer_read_only_sized(false, None),
                    texture_2d(filt()),
                    sampler(SamplerBindingType::Filtering),
                    texture_cube(filt()),
                    texture_cube(filt()),
                    texture_2d(filt()),
                    storage_buffer_sized(false, None),
                ),
            ),
        );
        pass.pipeline = Some(cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("hero_light".into()),
            layout: vec![layout.clone()],
            shader: assets.load("shaders/hero_light.wesl"),
            entry_point: Some("light".into()),
            ..default()
        }));
        pass.layout = Some(layout);
    }
    let Some(sh) = shadow else { return };
    let (Some(frame), Some(light), Some(rec)) = (buffers.get(frame), buffers.get(light), buffers.get(&sh.shadow)) else { return };
    let get = |h: &Handle<Image>| images.get(h);
    let (Some(cover), Some(pattern), Some(map), Some(weather), Some(shade)) = (get(&sh.cover), get(&sh.pattern), get(&sh.map), get(&sh.weather), get(&crate::volumetric_clouds::SHIP_SHADE_IMAGE)) else { return };
    let plain = match plain {
        Some(h) => match buffers.get(h) {
            Some(b) => b.buffer.clone(),
            None => return,
        },
        None => pass
            .scratch
            .get_or_insert_with(|| device.create_buffer(&BufferDescriptor { label: Some("hero_light_plain"), size: HeroLightGpu::min_size().get(), usage: BufferUsages::STORAGE, mapped_at_creation: false }))
            .clone(),
    };
    let tables = tables.and_then(|(s, t, e)| Some((images.get(s)?, images.get(t)?, images.get(e)?)));
    let (s3, t2, e2) = tables.map_or((&fallback.d3, &fallback.d2, &fallback.d2), |a| a);
    let layout = cache.get_bind_group_layout(pass.layout.as_ref().unwrap());
    let group = device.create_bind_group(
        "hero_light",
        &layout,
        &BindGroupEntries::sequential((
            frame.buffer.as_entire_binding(),
            light.buffer.as_entire_binding(),
            &s3.texture_view,
            &t2.texture_view,
            &e2.texture_view,
            &s3.sampler,
            &cover.texture_view,
            &cover.sampler,
            rec.buffer.as_entire_binding(),
            &map.texture_view,
            &map.sampler,
            &weather.texture_view,
            &pattern.texture_view,
            &shade.texture_view,
            plain.as_entire_binding(),
        )),
    );
    pass.group = Some(group);
    }

    /// The pass itself: one invocation.
    pub(crate) fn run(&self, cache: &PipelineCache, ctx: &mut RenderContext) {
        let Some(group) = self.group.as_ref() else { return };
        let Some(pipeline) = self.pipeline.and_then(|id| cache.get_compute_pipeline(id)) else { return };
        let mut compute = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("hero_light"), ..default() });
        compute.set_pipeline(pipeline);
        compute.set_bind_group(0, group, &[]);
        compute.dispatch_workgroups(1, 1, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// His frame and light records are the same on both sides: `hero_frame.wesl`, which nine shaders import (his own, the
    /// sandbox's props and weapon, the skater, the Sidewinder), and the Rust records here; the light body's is
    /// `ground_light.wesl`'s.
    #[test]
    fn the_hero_records_match_the_shaders() {
        use crate::shader_text::{assert_same_record, shader, source};
        let (rust, frame) = (source("viltrumite/light.rs"), shader("hero_frame.wesl"));
        let structs = [("LightBodyGpu", "LightBody"), ("AtmosphereParamsUniform", "AtmParams"), ("PatchLight", "PatchLight")];
        assert_same_record(&rust, "HeroFrameGpu", &frame, "HeroFrame", &[("MAX_BONES", MAX_BONES)], &structs);
        assert_same_record(&rust, "HeroLightGpu", &frame, "HeroLight", &[], &[]);
        let ground = shader("ground_light.wesl");
        assert_same_record(&rust, "LightBodyGpu", &ground, "LightBody", &[], &[]);
        // (And the ground's own records the frame nests: the atmosphere's, the light's, and the eclipses' inside that.)
        let atmosphere = source("atmosphere.rs");
        assert_same_record(&atmosphere, "AtmosphereParamsUniform", &shader("atmosphere_common.wesl"), "AtmParams", &[], &[]);
        let lights = [("MAX_LIGHTS", crate::system::MAX_LIGHTS)];
        assert_same_record(&source("terrain.rs"), "PatchLight", &ground, "PatchLight", &lights, &[("crate::eclipse::EclipseLight", "EclipseLight")]);
        let casters = [("MAX_ECLIPSES", crate::atmosphere::MAX_ECLIPSES)];
        assert_same_record(&atmosphere, "EclipseLight", &shader("eclipse.wesl"), "EclipseLight", &casters, &[]);
    }

    /// Measured on Jupiter's day side, the decks' own red over their tops' (scale height 20 km). A step down isn't allowed, nor light at the bottom.
    #[test]
    fn deep_in_the_decks_he_gets_what_they_do() {
        let scale = 20e3;
        for (h_km, want) in [(-10.0, 0.5), (-20.0, 0.35), (-40.0, 0.1), (-60.0, 0.1), (-80.0, 0.07), (-100.0, 0.03)] {
            let got = deck_light(h_km * 1e3, scale);
            assert!(got > want * 0.5 && got < want * 1.6, "{h_km} km: {got}, measured {want}");
        }
        assert_eq!(deck_light(100e3, scale), 1.0);
        assert_eq!(deck_light(-160e3, scale), 0.0);
        let mut last = 1.0;
        for i in 0..400 {
            let k = deck_light(100e3 - 1e3 * i as f64, scale);
            assert!(k <= last + 1e-12 && last - k < 0.1, "{i}: {k}");
            last = k;
        }
    }
}
