//! One camera-relative packet per splash, evaluated analytically on the GPU.
//! Birth positions persist in body space. Neither a moving origin nor a new
//! camera basis can restart a plume. No particle entities or GPU readbacks.

use bevy::asset::RenderAssetUsages;
use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::view::{Msaa, ViewDepthStencilTexture, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{RenderApp, RenderStartup};
use se_core::liquid::Liquid;

use crate::system::SystemBody;
use crate::terrain::{Terrain, WaterDisplay};
use crate::volumetric_clouds::{CloudView, CloudsPassSet, HDR_FORMAT};

use super::{Active, Kind, Listener, Pulse, State, coast::roller, entrainment, impact, smooth, spectrum};

const CRESTS: usize = 48;
const EMITTERS: usize = impact::MAX + CRESTS + roller::LIMIT + entrainment::LIMIT;
// One base batch per event. The extra budget is shared by nearby, energetic
// collisions and never grows with projectile or mod traffic.
const PARTICLES: u32 = 192;
const EXTRA: usize = 96;
const BATCHES: usize = EMITTERS + EXTRA;
const DETAIL: usize = 30;
// A 24³ block of deterministic cells, emitted directly by the vertex
// shader without creating, storing or advancing 13,824 ECS entities.
const PARTICLE_GRID: u32 = 24 * 24 * 24 / PARTICLES;

#[derive(Clone, Copy, Default, ShaderType)]
struct Emitter {
    origin: Vec4, // relative xyz, age in seconds
    up: Vec4,     // radial normal, launch width
    along: Vec4,  // tangent direction, obliqueness
    launch: Vec4, // vertical speed, opacity, lifetime, seed
    kind: Vec4,   // wake, crest, collapse jet (wake travel time for wakes), rim speed
}

#[derive(Clone, Copy, ShaderType)]
struct SprayFrame {
    sun: Vec4,        // incident direction and intensity
    light: Vec4,      // lit spray RGB and visibility
    wind: Vec4,       // air relative to current, gravity
    liquid: Vec4,     // drag, bubble rise speed, surface distance, index of refraction
    extinction: Vec4, // underwater extinction and airborne haze
    cells: Vec4,      // advected body frame origin, first free batch
    axis_x: Vec4,     // rotated body axes, solar phase time
    axis_y: Vec4,     // + particle abundance
    axis_z: Vec4,     // + steam strength
    surface: Vec4,    // normal, altitude above local mean level
    emitters: [Emitter; EMITTERS],
    batches: [Vec4; BATCHES], // source index, group within source, coverage, wake length
}

// A stable prefix of the same seed's fine particles at every distance.
// Base particles carry the full shape. Fade in further layers, one batch at
// a time. A rain drop, a wake or a crest never consumes the extra budget.
fn detail(e: &Emitter, eye_height: f32) -> f32 {
    if e.kind.x > 0.5 || e.kind.y.abs() > 0.5 || eye_height < -0.19 { return 0.; }
    let width = e.up.w;
    let angle = width / e.origin.truncate().length().max(0.01);
    let energy = smooth(0.09, 1.65, width) * smooth(0.65, 9.0, e.launch.x);
    let projected = smooth(0.002, 0.047, angle);
    let dying = 1. - smooth(0.69, 0.95, e.origin.w / e.launch.z);
    DETAIL as f32 * energy * projected * dying * smooth(0.02, 0.5, e.launch.y)
}

fn batches(events: &[Emitter], height: f32, output: &mut [Vec4; BATCHES]) -> u32 {
    let mut demand = [0.; EMITTERS];
    let mut levels = 0;
    for (i, e) in events.iter().enumerate() {
        demand[i] = detail(e, height);
        levels = levels.max(demand[i].ceil() as usize);
        output[i] = Vec4::new(i as f32, 0., 1., (e.kind.x - 1.).max(0.));
    }
    // Give each splash a chance at filaments before spending the remaining
    // budget on fine drops. The closest emitters are last in draw order.
    let mut count = events.len();
    for level in 0..levels {
        for i in (0..events.len()).rev() {
            let weight = (demand[i] - level as f32).clamp(0., 1.);
            if weight > 0. {
                output[count] = Vec4::new(i as f32, (level + 1) as f32, weight, 0.);
                count += 1;
                if count == events.len() + EXTRA { return count as u32; }
            }
        }
    }
    count as u32
}

#[derive(Default, Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
struct SprayDraw {
    records: Handle<ShaderBuffer>,
    count: u32,
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<SprayDraw>()
        .add_plugins(ExtractResourcePlugin::<SprayDraw>::default())
        .add_systems(PostUpdate, update.after(super::finish));
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render.add_systems(RenderStartup, init).add_systems(Core3d, draw
        .in_set(Core3dSystems::EarlyPostProcess)
        .after(CloudsPassSet).after(super::optics::WaterColumn)
        .before(crate::render_scale::SolidUpscaleSet)
        .run_if(|s: Option<Res<SprayDraw>>| s.is_some_and(|s| s.count > 0)));
}

// Cavity collapse has a gravity time scale sqrt(R/g), while a contact must
// overcome surface tension to tear off a sheet. See the Froude and Weber
// scaling in https://thales.mit.edu/bush/wp-content/uploads/2012/04/Aristoff-PoF.pdf
pub(super) fn drag_rate(l: Liquid) -> f32 {
    (l.air_kg_m3 / l.density_kg_m3.max(1.) * 820.).clamp(0., 12.)
}

// Pulse already accounts for the coupled mass and ice in the wave height.
// Convert that lift into launch velocity and damp atomisation with Ohnesorge.
pub(super) fn launch_parameters(p: &Pulse, g: f32, l: Liquid) -> (f32, f32, f32) {
    let sigma = l.tension_n_m.max(1e-4);
    let rho = l.density_kg_m3.max(1.);
    let r = p.source.radius_m.clamp(0.001, p.width);
    let oh = l.viscosity_pa_s / (rho * sigma * r).sqrt();
    let velocity = p.source.velocity.length() as f32;
    let weber = rho * velocity.powi(2) * r / sigma;
    let wake = p.source.kind == Kind::Wake;
    let lift = p.amp * if wake { 1.9 } else { 5.8 };
    let speed = (2. * g * lift).sqrt().min(velocity * 0.85) / (1. + oh).sqrt();
    let strength = smooth(4., 110., weber) * smooth(0.001, 0.08, p.amp / p.width)
        * smooth(0.12, 1.1, speed) / (1. + 3. * oh);
    let duration = (3.9 * speed / g + 0.65).min(p.lifetime);
    (speed, strength, duration)
}

// A launch remembers the undisturbed surface, before its own cavity is cut.
#[derive(Clone, Copy)]
struct Launch {
    point: DVec3,
    axis: DVec3,
    drift: DVec3,
    width: f32,
    speed: f32,
    strength: f32,
    skew: f32,
    lifetime: f32,
    kind: Vec4,
    seed: u32,
    age: f32,
}

fn surface(body: &SystemBody, terrain: &Terrain, sea: &State, at: DVec3) -> Option<(DVec3, super::Field)> {
    let dir = at.normalize_or(sea.basis.up);
    let tide = sea.tide.level(dir);
    let ground = terrain.ground_height(dir)?;
    let local = sea.basis.project(at - sea.basis.origin).as_vec2();
    let mut f = sea.waves.at(local, 0.);
    spectrum::shoal((tide - ground) as f32, sea.waves.hs, sea.waves.peak, &mut f);
    f.flow += super::currents::offset(sea, at, tide - ground, 0.);
    sea.coast.apply(local, 0., &mut f);
    let level = tide + f.height as f64;
    if ground >= level || !terrain.admits_sea(dir) { return None; }
    Some((body.to_shape(at) + body.to_drawn(dir * level), f))
}

impl Launch {
    fn contact(body: &SystemBody, terrain: &Terrain, sea: &State, p: &Pulse) -> Option<Self> {
        let fluid = if sea.fractures.open(p.source.point) { sea.liquid.at_depth(1.) } else { sea.liquid };
        let (speed, strength, lifetime) = launch_parameters(p, sea.gravity, fluid);
        if strength < 0.01 || p.age >= lifetime { return None; }
        let (point, water) = surface(body, terrain, sea, p.source.point)?;
        let wake = p.source.kind == Kind::Wake;
        let skew = if wake {
            // Which shoulder throws the most spray? Use local cross slope
            // and the component of the actual wind across the trajectory.
            let side = p.source.point.normalize_or(sea.basis.up).cross(p.axis);
            let across = sea.basis.project(side).as_vec2().dot(water.slope);
            (4.2 * across + 0.026 * sea.wind.dot(side) as f32).clamp(-0.86, 0.86)
        } else {
            (p.tangent.length() / p.source.velocity.length().max(1e-6)) as f32
        };
        let strength = if wake {
            let crest = water.height / sea.waves.hs.max(0.10);
            strength * (0.42 + 0.56 * smooth(-0.30, 0.38, crest) + 0.16 * water.foam)
        } else { strength };
        // A wake has no collapse jet. Store length as 1 + metres so even
        // the first, unconnected packet is recognisable as a wake.
        let wake_flag = if wake { 1. + p.trail_m } else { 0. };
        let collapse = match p.source.kind {
            Kind::Wake => (p.trail_m / (p.tangent.length() as f32).max(0.1)).min(0.25),
            Kind::Exit => 0.,
            Kind::Blast | Kind::Skim(_) => 1.,
            _ => (1. - skew * skew).max(0.).sqrt(),
        };
        Some(Self {
            point, axis: p.axis, drift: p.drift, width: p.width, speed, strength,
            skew, lifetime, seed: p.seed, age: p.age,
            kind: Vec4::new(wake_flag, 0., collapse, p.speed),
        })
    }

    // A submerged chord reuses the same moving origin and the same
    // particle budget. Its direction includes the vertical component.
    fn submerged(t: &entrainment::Trail, seed: u32) -> Self {
        Self {
            point: t.origin, axis: t.direction, drift: t.current, width: t.width,
            speed: t.speed, strength: t.strength, skew: t.length, lifetime: t.lifetime,
            kind: Vec4::new(-t.rate, -1. - t.tail, t.start_depth, t.end_depth), seed, age: 0.,
        }
    }

    fn pack(&self, b: &SystemBody, eye: DVec3, seed: u64) -> Option<Emitter> {
        let rel = b.orient * (self.point - eye + self.drift * self.age as f64);
        let reach = (self.width * 740.).clamp(35., 3600.);
        let fade = 1. - smooth(0.63 * reach, reach, rel.length() as f32);
        if self.age >= self.lifetime || fade <= 0. { return None; }
        let up = self.point.normalize_or(DVec3::Y);
        let along = if self.kind.y < -0.5 { self.axis }
            else { (self.axis - up * up.dot(self.axis)).normalize_or(up.any_orthonormal_vector()) };
        let salt = (self.seed ^ seed as u32 ^ (seed >> 32) as u32) & 0x00ff_ffff;
        Some(Emitter {
            origin: rel.as_vec3().extend(self.age),
            up: (b.orient * up).as_vec3().extend(self.width),
            along: (b.orient * along).as_vec3().extend(self.skew),
            launch: Vec4::new(self.speed, self.strength * fade, self.lifetime, salt as f32),
            kind: self.kind,
        })
    }
}

#[derive(Default)]
struct Sources {
    body: Option<Entity>,
    contacts: Vec<Launch>,
    detached: Vec<Launch>,
    streams: Vec<Launch>,
    serial: u32,
    reports: u32,
    crests: Vec<Launch>,
    jd: f64,
    tick: i64,
}

impl Sources {
    // A fast pass can fill the pressure pool before the first thrown
    // droplets return to the water. Continue those launch trajectories in
    // body space. The budget comes from unoccupied shore strips.
    fn follow(&mut self, dt: f32, pulses: &[Pulse]) {
        if !(0.0..=2.0).contains(&dt) {
            self.detached.clear();
            self.contacts.clear();
            return;
        }
        self.detached.retain_mut(|e| {
            e.age += dt;
            e.age < e.lifetime
        });
        self.contacts.retain_mut(|e| {
            if let Some(p) = pulses.iter().find(|p| p.seed == e.seed) {
                e.age = p.age;
                true
            } else {
                e.age += dt;
                if e.kind.x > 1. && e.age < e.lifetime { self.detached.push(*e); }
                false
            }
        });
        let old = self.detached.len().saturating_sub(roller::LIMIT);
        if old > 0 { self.detached.drain(..old); }
    }

    fn entrain(&mut self, dt: f32, arrived: &[entrainment::Trail]) {
        if !(0.0..=2.0).contains(&dt) { self.streams.clear(); }
        self.streams.retain_mut(|e| {
            e.age += dt;
            e.age < e.lifetime
        });
        let excess = (self.streams.len() + arrived.len()).saturating_sub(entrainment::LIMIT);
        self.streams.drain(..excess.min(self.streams.len()));
        for t in arrived.iter().take(entrainment::LIMIT) {
            self.serial = self.serial.wrapping_add(1);
            self.streams.push(Launch::submerged(t, self.serial));
        }
    }

    fn refresh(&mut self, b: &SystemBody, terrain: &Terrain, sea: &State, height: f32) {
        let dt = ((sea.jd - self.jd) * 86400.) as f32;
        self.jd = sea.jd;
        self.follow(if dt == 0. { sea.dt } else { dt }, &sea.pulses);
        for p in &sea.pulses {
            if !self.contacts.iter().any(|e| e.seed == p.seed)
                && let Some(e) = Launch::contact(b, terrain, sea, p) {
                self.contacts.push(e);
            }
        }

        if !(0.0..=2.0).contains(&dt) { self.crests.clear(); }
        self.crests.retain_mut(|e| {
            e.age += dt;
            e.age < e.lifetime
        });

        // Wind detaches spume from a breaking crest. Probe only a few
        // locations per fixed interval, then leave the launch in body space.
        // https://agupubs.onlinelibrary.wiley.com/doi/full/10.1029/2008GL036871
        let tick = ((sea.jd - se_core::time::J2000) * 864_000.).floor() as i64;
        let hs = sea.waves.hs;
        let spray = smooth(0.38, 2.6, hs) * (1. - sea.liquid.ice);
        if tick == self.tick || spray < 0.025 || height.abs() > 125. || self.crests.len() == CRESTS { return; }
        self.tick = tick;
        let mut seed = sea.liquid.seed ^ tick as u64;
        let frame = sea.basis;
        // Strong shear strips more drops from the short, steep waves
        // riding on both the peaks and the troughs of a longer swell.
        let stress = super::spume::resolve(sea.liquid, sea.gravity, sea.wind.length() as f32, hs);
        let gust = smooth(0., 0.068, stress.source).sqrt();
        let mut budget = 2 + (4. * gust) as u32;
        let tries = 14 + (80. * gust) as u32;
        for _ in 0..tries {
            let angle = spectrum::random(&mut seed) * std::f64::consts::TAU;
            let a = spectrum::random(&mut seed);
            let r = 3. + (95. + 55. * gust as f64) * a * (a + (1. - a) * 0.76 * gust as f64);
            let (s, c) = angle.sin_cos();
            let dir = (frame.origin + (frame.east * s + frame.north * c) * r).normalize_or(frame.up);
            let Some((point, f)) = surface(b, terrain, sea, dir * b.radius_m) else { continue };
            if f.foam < 0.17 || f.height < (0.055 - 0.32 * gust) * hs || f.rise < -0.12 * hs { continue; }
            let width = (hs * 0.36).clamp(0.24, 3.8);
            let sep = (width as f64 * 1.65).powi(2);
            if self.crests.iter().any(|e| e.age < 0.44 && e.point.distance_squared(point) < sep) { continue; }
            let launch = (sea.gravity * width).sqrt();
            let speed = launch * (0.5 + 0.43 * f.foam + 0.21 * gust)
                + f.rise.clamp(0., 0.7 * launch);
            self.crests.push(Launch {
                point, axis: sea.wind.normalize_or(frame.east), drift: sea.current + frame.lift(f.flow),
                width, speed, strength: f.foam * spray * (0.48 + 0.48 * gust), skew: gust,
                lifetime: (2.3 * speed / sea.gravity + 0.4).min(2.),
                kind: Vec4::new(0., 1., 0., speed * 0.48), seed: (seed >> 32) as u32, age: 0.,
            });
            budget -= 1;
            if budget == 0 || self.crests.len() == CRESTS { break; }
        }
    }
}

fn update(
    active: Res<Active>, eye: Res<Listener>, display: Res<WaterDisplay>, time: Res<Time>,
    bodies: Query<(&SystemBody, &Terrain)>, mut pool: Local<Sources>,
    mut input: ResMut<SprayDraw>, mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    if input.count > 0 { input.count = 0; }
    if pool.body != active.0 {
        *pool = Sources { body: active.0, ..default() };
    }
    let light = &eye.light;
    let Some((body, terrain)) = active.0.and_then(|e| bodies.get(e).ok()) else { return };
    if eye.body != Some(body.obj) || display.level <= 0.001 || eye.height_m.abs() > 3800. { return; }
    let Some(sea) = terrain.sea.as_deref() else { return };
    let l = sea.liquid;
    let ice = if sea.fractures.len() != 0 { 0. } else { l.ice };
    let visibility = display.level * (1. - 0.46 * l.vapor) * (1. - ice);
    let submerged = smooth(0.02, 0.34, -eye.height_m) * (1. - smooth(70., 185., -eye.height_m));
    let shallow = terrain.ground_height(sea.basis.up).map_or(0., |ground| {
        let depth = (sea.tide.level(sea.basis.up) - ground) as f32;
        (1. - smooth(0.7, 10., depth)) * smooth(0., 0.5, depth)
    });
    let stock = (0.16 + l.turbidity * 1.6 + shallow * (0.22 + 0.46 * sea.storm)).clamp(0.03, 1.);
    let sediment = submerged * display.level * stock;
    // Condensed droplets above a hot surface require an atmosphere.
    let steam = if (0.0..22.).contains(&eye.height_m) && l.vapor > 0.06 {
        let cover = super::sample(body, terrain, eye.point).map_or(0., |s| smooth(0.05, 2., s.column_m as f32));
        smooth(0.06, 0.85, l.vapor) * smooth(0.002, 0.18, l.air_kg_m3) * cover
            * (1. - smooth(8., 22., eye.height_m)) * display.level
    } else { 0. };
    let occupied = sediment > 0.001 || steam > 0.001;
    if visibility < 0.001 && !occupied { return; }
    let dt = ((sea.jd - pool.jd) * 86400.) as f32;
    pool.entrain(if dt == 0. { time.delta_secs().min(0.15) } else { dt }, &eye.trails);
    pool.refresh(body, terrain, sea, eye.height_m);
    let sheets = if (-0.26..53.).contains(&eye.height_m) { eye.rollers.as_slice() } else { &[] };
    if !occupied && pool.crests.is_empty() && pool.contacts.is_empty() && pool.detached.is_empty() && pool.streams.is_empty() && sheets.is_empty() { return; }

    let up = (body.orient * sea.basis.up).as_vec3();
    let irradiance = |dir: Vec3| {
        let mu = up.dot(dir);
        smooth(-0.13, 0.1, mu) * (0.22 + 0.61 * mu.max(0.).sqrt())
    };
    let main = irradiance(light.sun_dir) * light.sun_intensity;
    let mut rgb = light.sun_color * main;
    for star in light.extra.iter().take(light.n_extra) {
        rgb += star.color * irradiance(star.dir);
    }
    rgb = rgb * (1. - sea.storm * 0.55) + Vec3::new(0.001, 0.0017, 0.003);
    let extinction = Vec3::from_array(l.absorption) + Vec3::from_array(l.scattering);
    let drag = drag_rate(l);
    let rise = sea.bubble_speed();
    let mut frame = SprayFrame {
        sun: light.sun_dir.extend(main),
        light: rgb.extend(visibility),
        wind: (body.orient * (sea.wind - sea.current)).as_vec3().extend(sea.gravity),
        liquid: Vec4::new(drag, rise, eye.height_m, l.ior),
        extinction: extinction.extend((0.00009 + 0.0015 * sea.storm) * l.air_kg_m3.min(3.)),
        cells: (eye.point - sea.drift).rem_euclid(DVec3::splat(1024.)).as_vec3().extend(0.),
        axis_x: (body.orient * DVec3::X).as_vec3().extend(((sea.jd - se_core::time::J2000) * 86400.).rem_euclid(4096.) as f32),
        axis_y: (body.orient * DVec3::Y).as_vec3().extend(sediment),
        axis_z: (body.orient * DVec3::Z).as_vec3().extend(steam),
        surface: up.extend((body.from_shape(eye.point).length() - body.radius_m - sea.tide.level(sea.basis.up)) as f32),
        emitters: [Emitter::default(); EMITTERS],
        batches: [Vec4::ZERO; BATCHES],
    };
    let mut n = 0;
    for e in pool.crests.iter().chain(&pool.contacts) {
        if let Some(record) = e.pack(body, eye.point, l.seed) {
            frame.emitters[n] = record;
            n += 1;
        }
    }
    if eye.height_m < 0.11 {
        for trail in &pool.streams {
            if let Some(record) = trail.pack(body, eye.point, l.seed) {
                frame.emitters[n] = record;
                n += 1;
            }
        }
    }
    for sheet in sheets {
        let r = sheet.point.normalize();
        let pos = body.to_shape(r * body.radius_m) + body.to_drawn(sheet.point - r * body.radius_m);
        let offset = (body.orient * (pos - eye.point)).as_vec3();
        let up = (body.orient * body.to_shape(r).normalize()).as_vec3();
        let front = (body.orient * body.to_shape(sheet.heading).normalize()).as_vec3();
        let along = (front - up * front.dot(up)).normalize_or(Vec3::X);
        let jet = sheet.jet(sea.gravity, l.kinematic_viscosity(), l.ice);
        let strength = jet.strength * (1. - smooth(30., 53., eye.height_m));
        frame.emitters[n] = Emitter {
            origin: offset.extend(frame.axis_x.w), up: up.extend(sheet.width),
            along: along.extend(sheet.lateral.clamp(-1.5, 1.5)),
            launch: Vec4::new(jet.up, strength, jet.duration, sheet.phase),
            kind: Vec4::new(0., 2., sheet.fall, jet.speed),
        };
        n += 1;
    }
    let available = roller::LIMIT.saturating_sub(sheets.len());
    for (rank, e) in pool.detached.iter().rev().take(available).enumerate() {
        if let Some(mut record) = e.pack(body, eye.point, l.seed) {
            // Fade a saturated tail over several packets, never a frame cut.
            record.launch.y *= smooth(0., 0.23 * roller::LIMIT as f32, (available - rank) as f32);
            frame.emitters[n] = record;
            n += 1;
        }
    }
    if n == 0 && !occupied { return; }
    // Distant spray first. Send the thin details after the denser core.
    frame.emitters[..n].sort_unstable_by(|a, b| b.origin.truncate().length_squared()
        .total_cmp(&a.origin.truncate().length_squared()));
    input.count = batches(&frame.emitters[..n], eye.height_m, &mut frame.batches);
    frame.cells.w = input.count as f32;
    if !pool.detached.is_empty() || !pool.crests.is_empty() {
        static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        pool.reports = pool.reports.wrapping_add(1);
        if pool.reports % 60 == 1 && *TRACE.get_or_init(|| std::env::var("SE_OCEAN_TRACE").as_deref() == Ok("1")) {
            info!("ocean spray: active {} detached {} available {available} emitters {n} batches {} crests {}",
                pool.contacts.len(), pool.detached.len(), input.count, pool.crests.len());
        }
    }
    if occupied { input.count += PARTICLE_GRID; }
    if buffers.contains(&input.records) {
        crate::stars::write_in_place(&mut buffers, &input.records, &frame);
    } else {
        let bytes = crate::stars::gpu_bytes(&frame);
        input.records = buffers.add(ShaderBuffer::new(bytes, RenderAssetUsages::default()));
    }
}

#[derive(Resource)]
struct SprayPass([(BindGroupLayoutDescriptor, CachedRenderPipelineId); 2]);

fn init(mut commands: Commands, assets: Res<AssetServer>, cache: Res<PipelineCache>) {
    let shader: Handle<Shader> = assets.load("shaders/ocean_spray.wesl");
    let passes = [false, true].map(|msaa| {
        let layout = BindGroupLayoutDescriptor::new("ocean spray", &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT, (
                uniform_buffer::<ViewUniform>(true),
                storage_buffer_read_only_sized(false, Some(SprayFrame::min_size())),
                if msaa { texture_depth_2d_multisampled() } else { texture_depth_2d() },
            ),
        ));
        let def = if msaa { "MSAA" } else { "NO_MSAA" };
        let over = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::OneMinusSrcAlpha, operation: BlendOperation::Add };
        let keep = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
        let pipeline = cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("ocean spray".into()),
            layout: vec![layout.clone()],
            vertex: VertexState {
                shader: shader.clone(), shader_defs: vec![def.into()],
                entry_point: Some("vertex".into()), ..default()
            },
            fragment: Some(FragmentState {
                shader: shader.clone(), shader_defs: vec![def.into()],
                entry_point: Some("fragment".into()),
                targets: vec![Some(ColorTargetState {
                    format: HDR_FORMAT, blend: Some(BlendState { color: over, alpha: keep }), write_mask: ColorWrites::ALL,
                })], ..default()
            }),
            primitive: PrimitiveState { topology: PrimitiveTopology::TriangleList, cull_mode: None, ..default() },
            ..default()
        });
        (layout, pipeline)
    });
    commands.insert_resource(SprayPass(passes));
}

#[allow(clippy::type_complexity)]
fn draw(
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, &bevy::render::camera::ExtractedCamera,
        &ViewUniformOffset, &Msaa, Option<&MainPassResolutionOverride>), With<CloudView>>,
    pass: Res<SprayPass>, input: Res<SprayDraw>, cache: Res<PipelineCache>, uniforms: Res<ViewUniforms>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>, mut ctx: RenderContext,
) {
    let (target, depth, camera, offset, msaa, low) = view.into_inner();
    let (layout, id) = &pass.0[(msaa.samples() > 1) as usize];
    let (Some(pipeline), Some(view_binding), Some(records)) =
        (cache.get_render_pipeline(*id), uniforms.uniforms.binding(), buffers.get(&input.records))
    else { return };
    let Some(size) = low.map(|l| l.0).or(camera.physical_viewport_size) else { return };
    if size.x == 0 || size.y == 0 || target.main_texture_format() != HDR_FORMAT { return; }

    let depth_view = depth.texture().create_view(&TextureViewDescriptor { aspect: TextureAspect::DepthOnly, ..default() });
    let group = ctx.render_device().create_bind_group(
        "ocean spray", &cache.get_bind_group_layout(layout),
        &BindGroupEntries::sequential((view_binding, records.buffer.as_entire_binding(), &depth_view)),
    );
    let scene = RenderPassColorAttachment {
        view: target.main_texture_view(), depth_slice: None, resolve_target: None,
        ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
    };
    use bevy::render::diagnostic::RecordDiagnostics;
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "ocean_spray");
    let mut p = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
        label: Some("ocean spray"), color_attachments: &[Some(scene)], depth_stencil_attachment: None,
        timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
    });
    p.set_viewport(0., 0., size.x as f32, size.y as f32, 0., 1.);
    p.set_bind_group(0, &group, &[offset.offset]);
    p.set_pipeline(pipeline);
    p.draw(0..6 * PARTICLES, 0..input.count);
    drop(p);
    span.end(ctx.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spray_records_match_the_shader() {
        use crate::shader_text::{assert_same_record, const_value, shader, source};
        let (rust, wgsl) = (source("ocean/spray.rs"), shader("ocean_spray.wesl"));
        let records = [("Emitter", "Emitter")];
        for (r, w) in records.iter().chain(&[("SprayFrame", "SprayFrame")]) {
            assert_same_record(&rust, r, &wgsl, w, &[("EMITTERS", EMITTERS), ("BATCHES", BATCHES)], &records);
        }
        assert_eq!(const_value(&wgsl, "PARTICLES"), PARTICLES.to_string());
    }

    #[test]
    fn allocate_fine_spray_only_to_visible_impacts_and_stay_bounded() {
        let splash = Emitter {
            origin: Vec4::new(48., 24., 0., 0.75),
            up: Vec4::new(0., 1., 0., 4.5),
            launch: Vec4::new(14., 1., 6., 0.),
            ..default()
        };
        let mut blocks = [Vec4::ZERO; BATCHES];
        let count = |e: Emitter, eye| detail(&e, eye).ceil() as usize;
        assert_eq!(count(splash, 24.), DETAIL);
        assert_eq!(count(splash, -1.), 0);
        assert_eq!(count(Emitter { kind: Vec4::X, ..splash }, 24.), 0);
        let wake = Emitter { kind: Vec4::new(10.75, 0., 1.0 / 60., 2.7), ..splash };
        assert_eq!(batches(&[wake], 24., &mut blocks), 1);
        assert_eq!(blocks[0].w, 9.75);
        assert_eq!(count(Emitter { kind: Vec4::Y, ..splash }, 24.), 0);
        assert_eq!(count(Emitter { up: Vec4::W * 0.075, ..splash }, 24.), 0);
        assert_eq!(count(Emitter { origin: Vec4::X * 2500., ..splash }, 24.), 0);
        assert_eq!(batches(&[splash; EMITTERS], 24., &mut blocks), BATCHES as u32);
        for i in 0..EMITTERS {
            assert_eq!(blocks[i].x, i as f32);
            assert_eq!(blocks[i].y, 0.);
        }
        for i in 0..EXTRA {
            assert_eq!(blocks[EMITTERS + i].x, (EMITTERS - 1 - i) as f32);
            assert_eq!(blocks[EMITTERS + i].y, 1.);
        }
    }

    #[test]
    fn linked_spray_outlives_its_source_but_resets_on_a_time_jump() {
        let mut pool = Sources::default();
        let launch = Launch {
            point: DVec3::Y * 6.4e6, axis: DVec3::X, drift: DVec3::ZERO,
            width: 1., speed: 7., strength: 1., skew: 0., lifetime: 2.,
            kind: Vec4::new(3.5, 0., 0.008, 2.), seed: 1, age: 0.26,
        };
        for i in 0..140 {
            pool.contacts.push(Launch { seed: i, ..launch });
            pool.follow(0.008, &[]);
        }
        assert_eq!(pool.detached.len(), roller::LIMIT);
        assert_eq!(pool.detached[0].seed, 140 - roller::LIMIT as u32);
        assert!((pool.detached[0].age - (0.26 + 0.008 * roller::LIMIT as f32)).abs() < 1e-5);
        pool.follow(1.9, &[]);
        assert!(pool.detached.is_empty());
        pool.contacts.push(launch);
        pool.follow(0.03, &[]);
        assert_eq!(pool.detached.len(), 1);
        pool.follow(-0.1, &[]);
        assert!(pool.detached.is_empty());
    }

    #[test]
    fn entrained_gas_survives_a_second_burst_without_persisting_after_a_jump() {
        let e = super::super::Impact {
            body: se_core::catalog::ObjectRef::Body(2), kind: Kind::Shot,
            point: DVec3::Y * 6.4e6, velocity: DVec3::NEG_Y * 200.,
            mass_kg: 0.008, radius_m: 0.0045,
        };
        let d = entrainment::Resistance::new(1000., 0.001, e.radius_m, e.mass_kg);
        let t = entrainment::Trail::new(e, d, DVec3::X, default(), 1., 112000., 25.).unwrap();
        let mut pool = Sources::default();
        pool.entrain(0., &[t; 10]);
        let first = pool.streams[5].seed;
        pool.entrain(0.1, &[t; 11]);
        assert_eq!(pool.streams.len(), entrainment::LIMIT);
        assert_eq!(pool.streams[0].seed, first);
        assert_eq!(pool.streams[0].age, 0.1);
        assert_eq!(pool.streams[5].age, 0.);
        pool.entrain(1.9, &[]);
        assert!(pool.streams.is_empty());
        pool.entrain(0.01, &[t]);
        pool.entrain(-0.01, &[]);
        assert!(pool.streams.is_empty());
    }

    #[test]
    fn spray_responds_to_energy_viscosity_gravity_and_angle() {
        let parameters = |velocity: DVec3, mass, g, l| {
            let hit = super::super::Impact {
                kind: Kind::Entry, body: se_core::catalog::ObjectRef::Body(1),
                point: DVec3::Y * 6.4e6, velocity, mass_kg: mass, radius_m: 0.3,
            };
            launch_parameters(&Pulse::new(hit, g, l, DVec3::ZERO, 0), g, l)
        };
        let l = Liquid::default();
        let v = DVec3::NEG_Y * 35.;
        let (speed, strength, life) = parameters(v, 76., 9.81, l);
        assert!(speed > 0. && strength > 0. && life > 0.);
        assert!(speed < parameters(v * 10., 76., 9.81, l).0);
        assert!(speed > parameters(v, 2., 9.81, l).0);
        assert!(speed > parameters(DVec3::X * 35., 76., 9.81, l).0);
        assert!(strength > parameters(v, 76., 9.81, Liquid { viscosity_pa_s: 0.35, ..l }).1);
        assert!(life < parameters(v, 76., 1.6, l).2);
        assert_eq!(parameters(DVec3::ZERO, 76., 9.81, l).1, 0.);
    }
}
