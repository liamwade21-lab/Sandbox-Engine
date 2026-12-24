//! Planetary seas. A single nearby ocean owns the high resolution grids, and the
//! terrain on every planet retains its own bulk material. Never read the GPU back
//! for collision. Contact queries evaluate the same modes and impulses directly.

mod audio;
mod coast;
mod currents;
mod dev;
pub(crate) mod entrainment;
mod fetch;
pub(crate) mod gpu;
mod impact;
mod moisture;
pub(crate) mod ice;
mod optics;
pub(crate) mod panel;
mod spectrum;
mod spray;
mod spume;
mod tides;
pub(crate) use tides::HighWater;

/// Maximum terrain height covered by the moving shoreline mesh, metres.
pub(crate) const SHELF_M: f64 = 64.;
pub(crate) mod vehicles;
pub(crate) use dev::dev_command;
pub(crate) use impact::{Impact, Kind, Strikes, emit};
use impact::Pulse;
use spectrum::{Field, Spectrum};

use bevy::math::{DVec2, DVec3};
use bevy::prelude::*;
use bevy::render::storage::ShaderBuffer;
use se_core::catalog::ObjectRef;
use se_core::liquid::Liquid;

use crate::camera::FlyCamera;
use crate::data::SeData;
use crate::sandbox::Sandbox;
use crate::system::{BodyLighting, SystemBody};
use crate::terrain::{Terrain, WaterDisplay};
use crate::universe::{SimTime, UniverseSet};

pub struct OceanPlugin;

/// Physics consumers sample the same time step as the visible sea.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct OceanAdvance;

/// Most recent live GPU precipitation at the camera, sampled by the
/// existing weather listener. The entity prevents a stale storm on warp.
#[derive(Resource, Default)]
pub(crate) struct RainAtSea(pub Option<(Entity, f32)>);

impl Plugin for OceanPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Active>()
            .init_resource::<RainAtSea>()
            .init_resource::<Strikes>()
            .init_resource::<Listener>()
            .init_resource::<dev::Controls>()
            .init_resource::<dev::Sequence>()
            .add_systems(Last, dev::capture_sequence)
            .add_systems(PostUpdate, dev::move_glide.run_if(dev::gliding)
                .in_set(UniverseSet::Camera)
                .after(crate::camera::travel_and_move)
                .before(advance))
            // Follow the planet's orbital translation before centring the grids.
            // At 60 Hz on Earth the previous camera can be ~500 m away.
            .add_systems(PostUpdate, advance.in_set(UniverseSet::Camera).in_set(OceanAdvance)
                .after(crate::camera::travel_and_move)
                .before(crate::sandbox::sandbox_step)
                .before(crate::camera::sync_camera_transform))
            .add_systems(PostUpdate, finish.after(UniverseSet::FloatingOrigin)
                .after(crate::sandbox::weapons::weapon_frame));
        gpu::install(app);
        audio::install(app);
        spray::install(app);
        optics::install(app);
    }
}

fn smooth(start: f32, end: f32, x: f32) -> f32 {
    let a = ((x - start) / (end - start)).clamp(0., 1.);
    a * a * (3. - 2. * a)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    /// Surface elevation in the terrain sphere's metres, including waves and tide.
    pub level_m: f64,
    /// Signed immersion measured along the drawn ellipsoid's radial line.
    pub depth_m: f64,
    pub column_m: f64,
    pub velocity_mps: DVec3,
    pub normal: DVec3,
    pub pressure_pa: f32,
    pub foam: f32,
    pub liquid: Liquid,
}

#[derive(Resource, Default)]
struct Listener {
    body: Option<ObjectRef>,
    eye: se_core::upos::UPos,
    point: DVec3,
    right: DVec3,
    height_m: f32,
    wind_mps: DVec3,
    gravity: f32,
    hs: f32,
    liquid: Liquid,
    events: Vec<audio::Emission>,
    trails: Vec<entrainment::Trail>,
    rollers: Vec<coast::roller::Roller>,
    light: BodyLighting,
}

#[derive(Resource, Default)]
struct Active(Option<Entity>, [Vec4; 24]);

#[derive(Clone, Copy)]
struct Basis {
    origin: DVec3,
    up: DVec3,
    east: DVec3,
    north: DVec3,
    radius: f64,
}

impl Basis {
    fn new(origin: DVec3) -> Self {
        let up = origin.normalize_or(DVec3::Y);
        let east = DVec3::Y.cross(up).normalize_or(DVec3::NEG_Z);
        Self { origin, up, east, north: up.cross(east), radius: origin.length() }
    }
    // Carry a tangent vector on the shorter great circle arc. Geographic
    // east and north are well defined for a compass except on the axis, but
    // a wave grid attached to that compass spins through 180 degrees there.
    fn transport(&self, from: DVec3, v: DVec3) -> DVec3 {
        let axis = from + self.up;
        (v - axis * (v.dot(self.up) / (1. + from.dot(self.up)))).normalize_or(self.east)
    }
    fn following(self, old: Self) -> Self {
        if old.up.dot(self.up) < 0.998 || old.origin.distance_squared(self.origin) > 50_000_f64.powi(2) {
            return self;
        }
        let east = self.transport(old.up, old.east);
        Self { east, north: self.up.cross(east), ..self }
    }
    fn project(&self, v: DVec3) -> DVec2 {
        DVec2::new(v.dot(self.east), v.dot(self.north))
    }
    fn lift(&self, v: Vec2) -> DVec3 {
        self.east * v.x as f64 + self.north * v.y as f64
    }
}

/// Bake the stationary, unresolved portion into every patch. Keep the
/// catalog colour grade and high altitude mapped lakes. The temperature
/// offset and sensitivity reproduce the latitude model in the shader, so
/// a polar ice field doesn't depend on flying close enough to activate it.
pub(crate) fn distant_sea(terrain: &Terrain) -> (Vec3, Vec4, Vec4) {
    let palette = terrain.water_color * terrain.surf_modulate.truncate();
    let Some(l) = terrain.liquid else { return (palette, terrain.water_fog, Vec4::ZERO) };
    let scatter = Vec3::from_array(l.scattering);
    let extinction = (Vec3::from_array(l.absorption) + scatter).max(Vec3::splat(0.0001));
    let deep = Vec3::new(0.002, 0.013, 0.026) * l.water
        + scatter / extinction * Vec3::new(0.10, 0.18, 0.23);
    let tint = palette.lerp(deep, 0.62);
    let attenuation = (1000. * extinction).extend(1000. * extinction.min_element());
    let range = 2. * (l.freeze_k * 0.008).clamp(0.2, 3.);
    let phase = 0.5 + (l.freeze_k - l.temperature_k) / range;
    let contrast = (0.35 + 0.65 * l.water) / (1. + l.air_kg_m3 * 0.045);
    let gain = l.temperature_k * contrast / range * if terrain.stellar_lock { -1. } else { 1. };
    let small = (1. + 400. * l.kinematic_viscosity()).sqrt().recip();
    let rough = (0.09 + 0.19 * small * smooth(0., 0.26, l.air_kg_m3)).clamp(0.085, 0.33);
    (tint, attenuation, Vec4::new(l.ior, phase, gain, rough))
}

/// Stored only on the active body, far from the player this costs a null pointer.
pub(crate) struct State {
    basis: Basis,
    pub(crate) liquid: Liquid,
    waves: Spectrum,
    coast: coast::Coast,
    pub(crate) mesh_detail: f32,
    transport: currents::Transport,
    tide: tides::Tide,
    intertidal: std::sync::OnceLock<HighWater>,
    exposure: moisture::Exposure,
    gravity: f32,
    wind: DVec3,
    current: DVec3,
    storm: f32,
    precipitation: f32,
    drift: DVec3,
    dt: f32,
    jd: f64,
    pub(crate) fractures: ice::Fractures,
    pulses: Vec<Pulse>,
    serial: u32,
}

impl State {
    // Spend vertices on sub-metre features that would otherwise span a
    // single triangle. Use the packet's full advancing support, including
    // a bridged wake, so an offscreen impact can reach us. Ease the grid
    // away after a crest passes. A fast entry needs it immediately.
    fn refresh_detail(&mut self, dt: f32) {
        let mut detail = if self.coast.transform() != Vec4::ZERO {
            0.62 * smooth(0.10, 1.7, self.waves.hs)
        } else { 0. };
        for pulse in &self.pulses {
            let (a, b, _) = pulse.pack(&self.basis);
            let range = a.xy().length() - a.w - 4. * a.z - pulse.trail_m;
            let near = 1. - smooth(35., 75., range);
            detail = detail.max(near * smooth(0.008, 0.10, b.w.abs()));
        }
        self.mesh_detail = detail.max(self.mesh_detail - dt.clamp(0., 0.12) * 1.9);
    }

    /// Time of the last evaluated tide, including any clock jump.
    pub(crate) fn julian_day(&self) -> f64 {
        self.jd
    }

    /// Astronomical waterline in catalogue metres, before transient waves.
    pub(crate) fn datum_at(&self, dir: DVec3) -> f64 {
        self.tide.level(dir)
    }

    pub(crate) fn ice_cover(&self) -> ice::Cover {
        ice::Cover::from_liquid(self.liquid, self.drift)
    }

    // Characteristic rise speed around the capillary-gravity crossover.
    // Fine bubbles, froth residence and visual parcels use the same carrier.
    fn bubble_speed(&self) -> f32 {
        let l = self.liquid;
        (self.gravity * l.tension_n_m / l.density_kg_m3.max(1.)).sqrt().sqrt()
            * 1.45 / (1. + 18. * l.viscosity_pa_s).sqrt()
    }

    // Two stages: a submerged plume replenishes the surface, then films
    // drain. Salt slows coalescence. Limit penetration in a finite basin.
    // These scales are estimates, particularly for nonaqueous solvents.
    fn foam_seconds(&self) -> f32 {
        let l = self.liquid;
        let penetration = (0.18 + 0.24 * self.waves.hs / (1. + 0.235 * self.waves.hs))
            .min(0.55 * l.depth_m);
        let salt = l.salinity / (0.035 + l.salinity);
        let release = penetration / self.bubble_speed().max(0.025) * (0.92 + 0.31 * salt);
        let film = (0.24 + 0.55 * l.water + 0.66 * salt) * (1. - 0.54 * l.vapor);
        ((release + film) * (1. - 0.83 * l.ice)).clamp(0.38, 7.5)
    }

    fn new(liquid: Liquid, g: f32, basis: Basis, jd: f64) -> Self {
        Self {
            basis, waves: Spectrum::new(liquid, g), coast: default(), mesh_detail: 0., transport: default(), tide: default(),
            intertidal: default(), exposure: default(), gravity: g, wind: DVec3::ZERO,
            current: DVec3::ZERO, storm: 0., precipitation: 0., drift: DVec3::ZERO, dt: 0., liquid, jd, serial: 0, fractures: default(), pulses: Vec::with_capacity(impact::MAX),
        }
    }

    fn field(&self, ground: f64, at: DVec3, below: f32) -> (f64, Field) {
        let xy = self.basis.project(at - self.basis.origin).as_vec2();
        let level = self.tide.level(at.normalize_or(self.basis.up));
        let mut field = self.waves.at(xy, below);
        spectrum::shoal((level - ground) as f32, self.waves.hs, self.waves.peak, &mut field);
        field.flow += currents::offset(self, at, level - ground, below);
        self.coast.apply(xy, below, &mut field);
        let base = field;
        for pulse in &self.pulses {
            pulse.at(&self.basis, xy, below, &mut field);
        }
        self.fractures.constrain(&self.basis, xy, self.liquid.ice, below, base, &mut field);
        (level + field.height as f64, field)
    }

    fn add(&mut self, b: &SystemBody, e: Impact) -> Option<audio::Emission> {
        let point = b.from_shape(e.point).normalize_or(self.basis.up) * self.basis.radius;
        let cover = self.ice_cover();
        let opened = self.fractures.break_at(point, e, self.liquid, self.gravity, cover);
        let fluid = if opened.is_some() || self.fractures.open(point) { self.liquid.at_depth(1.) } else { self.liquid };
        // The solid carries an intact load. After failure only the energy
        // remaining after the break can excavate a water cavity.
        if fluid.ice >= 0.935 { return None; }
        let mut load = e;
        if opened.is_some() { load.mass_kg *= 0.62; }
        let mut p = Pulse::new(load, self.gravity, fluid, self.current, self.serial);
        self.serial = self.serial.wrapping_add(1);
        if p.amp < 0.0005 { return None; }
        // Keep pressure centres on the surface even if the crossing occurred
        // between ticks, e.g. a high speed dive or a rifle shot.
        p.source.point = point;
        if e.kind == Kind::Wake && self.pulses.iter().rev().take(14).any(|q|
            q.source.kind == Kind::Wake && q.age < 0.075 &&
            q.source.point.distance_squared(p.source.point) < (0.48 * p.width as f64).clamp(0.16, 1.2).powi(2)) {
            return None;
        }
        if e.kind == Kind::Wake {
            // The leading face of a crest intercepts more of the air
            // column than the sheltered trough behind it. Use undisturbed
            // orbital motion, not the previous pressure pulse itself.
            let xy = self.basis.project(p.source.point - self.basis.origin).as_vec2();
            let water = self.waves.at(xy, 0.);
            let facing = self.basis.project(p.axis).as_vec2().dot(water.slope);
            p.load(water.height, self.waves.hs, facing);
            p.drift += self.basis.lift(water.flow).clamp_length_max(2.5) * 0.49;
        }
        p.bridge(&self.pulses, self.gravity, fluid);
        if !p.insert(&mut self.pulses) { return None; }
        let breach = opened.map(|radius| (radius, cover.thickness()));
        Some(audio::Emission::new(e, &p, self.gravity, fluid, breach))
    }
}

/// Reference for a large connected raft. The crest pressure can still
/// move the water in the gaps without rebuilding the ice every wave tick.
pub(crate) fn ice_level(body: &SystemBody, terrain: &Terrain, at: DVec3) -> Option<f32> {
    let sea = terrain.sea.as_ref()?;
    let pos = body.from_drawn(at);
    let dir = pos.try_normalize()?;
    let level = sea.tide.level(dir);
    if terrain.ground_height(dir)? >= level || !terrain.admits_sea(dir) {
        return None;
    }
    Some(((level - (pos.length() - terrain.radius)) * body.to_drawn(dir).length()) as f32)
}

/// Drawn body metres, not coordinates relative to Rapier's moving local frame.
/// Dry land, unloaded nodes and a boiled crater return None, including when
/// the reference sphere would otherwise be above the viewer.
pub(crate) fn sample(body: &SystemBody, terrain: &Terrain, point: DVec3) -> Option<Sample> {
    let sea = terrain.sea.as_deref()?;
    if body.gone || !point.is_finite() { return None; }
    let pos = body.from_drawn(point);
    let dir = pos.try_normalize()?;
    let ground = terrain.ground_height(dir)?;
    if ground > sea.tide.shelf() || !terrain.admits_sea(dir) { return None; }
    let scale = body.to_drawn(dir).length();
    let altitude = pos.length() - terrain.radius;
    let below = (sea.tide.level(dir) - altitude).max(0.) as f32;
    let (z, f) = sea.field(ground, dir * body.radius_m, below);
    let column_m = (z - ground) * scale;
    if column_m < 0.001 { return None; }
    let depth_m = (z - altitude) * scale;
    let up = body.to_shape(dir).normalize_or(dir);
    let velocity_mps = sea.current + sea.basis.lift(f.flow) + up * f.rise as f64;
    Some(Sample {
        level_m: z, depth_m, column_m, velocity_mps, normal: (up - sea.basis.lift(f.slope)).normalize_or(up),
        pressure_pa: sea.liquid.pressure_at(depth_m as f32, sea.gravity), foam: f.foam,
        liquid: sea.liquid.at_depth(if sea.fractures.open(dir * body.radius_m) { 1. } else { depth_m.max(0.) as f32 }),
    })
}

// Walking, piloting and hero flight write the eye late. Its position
// still belongs to the centre and orientation stored with its binding.
// Using today's centre with the previous eye moves a surface query by
// one tick of the entire planet's orbital velocity.
fn bound_point(cam: &FlyCamera, b: &SystemBody, driver: Option<&Listener>) -> DVec3 {
    // Third person and ship controllers deliberately clear Follow. Before
    // they put the eye back, use the previous view in that body's frame.
    // Do not pull an inertial observer along or override an explicit jump.
    if let Some(old) = driver && old.body == Some(b.obj) && old.eye == cam.pos
        && cam.follow.is_none() && cam.travel.is_none() {
        return old.point;
    }
    if let Some(follow) = cam.follow.as_ref().filter(|f| f.target == b.obj) {
        let turn = if follow.sync { follow.last_rot } else { b.orient };
        return turn.inverse() * cam.pos.delta_m(follow.last_pos);
    }
    b.orient.inverse() * cam.pos.delta_m(b.pos)
}

fn weather_wind(basis: &Basis, weather: se_core::weather::Weather, air: f32) -> (DVec3, f32) {
    let mut wind = basis.east * weather.wind[0] as f64 + basis.north * weather.wind[1] as f64;
    let storm = smooth(0.25, 0.95, weather.precip) * (0.67 + 0.33 * weather.convection);
    wind *= (1. + 1.35 * storm as f64) * smooth(0.0, 0.025, air) as f64;
    (wind, storm)
}

fn local_temperature(basis: &Basis, sun: DVec3, locked: bool, baseline: f32, original: Liquid) -> f32 {
    let dir = basis.up;
    // A mixed ocean buffers the diurnal and seasonal forcing. Scale poleward
    // cooling by the actual temperature and air mass rather than a list of worlds.
    let thermal = if locked {
        (dir.dot(sun).max(-0.5) - 0.20) * 0.16
    } else {
        (0.31 - dir.y.powi(2)) * 0.131 + dir.y * sun.y * 0.042 + (dir.dot(sun).max(0.) - 0.32) * 0.007
    };
    let contrast = (0.35 + 0.65 * original.water) / (1. + original.air_kg_m3 * 0.045);
    baseline * (1. + thermal as f32 * contrast)
}

fn advance(
    mut active: ResMut<Active>, cam: Res<FlyCamera>, sim: Res<SimTime>, time: Res<Time>,
    data: Res<SeData>, mut control: ResMut<dev::Controls>, bodies: Query<&SystemBody>,
    switches: Res<crate::switches::RenderSwitches>, rain: Res<RainAtSea>,
    overrides: Res<crate::throw::BodyOverrides>,
    (previous, mods, flight): (Res<Listener>, Res<crate::mods::ModControl>, Res<crate::ship::Flight>),
    mut worlds: Query<(Entity, &SystemBody, &BodyLighting, &mut Terrain)>,
) {
    let driver = (mods.hero || mods.pilot || (flight.active && !flight.remote)).then_some(&*previous);
    let mut nearest = None;
    let mut best = f64::INFINITY;
    for (e, b, _, t) in &worlds {
        if b.gone || t.liquid.is_none() || !t.has_ocean || b.radius_m < 1. { continue; }
        let d = b.from_shape(bound_point(&cam, b, driver)).length() - b.radius_m;
        if d.abs() < best && d > -0.5 * b.radius_m && d < (1.6 * b.radius_m).clamp(80_000., 35_000_000.) {
            nearest = Some(e);
            best = d.abs();
        }
    }
    if active.0 != nearest {
        if let Some(e) = active.0 && let Ok((_, _, _, mut t)) = worlds.get_mut(e) { t.sea = None; }
        active.0 = nearest;
    }
    active.1 = tides::distant(worlds.iter()
        .filter(|(e, _, _, _)| Some(*e) != nearest)
        .map(|(_, b, _, t)| (b, t)), &bodies, &data.catalog, &overrides);
    let Some(entity) = nearest else { return };
    let Ok((_, b, light, mut terrain)) = worlds.get_mut(entity) else { return };
    let Some(original) = terrain.liquid else { return };
    let point = bound_point(&cam, b, driver);
    let dir = b.from_shape(point).normalize_or(DVec3::Z);
    let basis = Basis::new(dir * b.radius_m);
    let sun = (b.orient.inverse() * light.sun_dir.as_dvec3()).normalize_or(DVec3::Z);
    let climate = crate::volumetric_clouds::ocean_climate(&data, b, &terrain);
    let weather = se_core::weather::weather_at(&climate, dir, sun, sim.jd);
    let (mut wind, mut storm) = weather_wind(&basis, weather, original.air_kg_m3);
    if let Some(imposed) = control.imposed_wind(entity, &basis) {
        wind = imposed;
        storm = smooth(11., 31., wind.length() as f32);
    }
    // A live Universe Sandbox override replaces the climate's baseline.
    // Keep the latitude term and let the local probe override it for tests.
    let baseline = b.temperature_k.filter(|k| k.is_finite() && *k > 0.).unwrap_or(original.temperature_k);
    let kelvin = local_temperature(&basis, sun, climate.tidal_lock, baseline, original);
    let liquid = original.at_temperature(control.temperature.unwrap_or(kelvin));
    let g = tides::gravity(b, &terrain, &overrides);
    let mut t = terrain.sea.take().unwrap_or_else(|| Box::new(State::new(original, g, basis, sim.jd)));
    // The forcing above uses the compass. Everything stored on the
    // moving grid below uses its continuous local coordinate axes.
    let basis = basis.following(t.basis);
    if (g - t.gravity).abs() > 0.0001 * g {
        t.gravity = g;
        t.waves = Spectrum::new(liquid, g);
    }
    let dt = (sim.jd - t.jd) * 86_400.;
    if dt < -0.001 || dt.abs() > 60. { t.pulses.clear(); }
    t.dt = if sim.paused && (!t.pulses.is_empty() || t.fractures.len() > 0) { time.delta_secs().min(0.15) } else { dt as f32 };
    for p in &mut t.pulses {
        // Physics contacts still run while the astronomical clock is paused.
        p.age += if sim.paused { time.delta_secs().min(0.15) } else { dt.max(0.) as f32 };
    }
    t.pulses.retain(|p| p.age < p.lifetime);
    t.jd = sim.jd;
    t.liquid = liquid;
    t.basis = basis;
    t.wind = wind;
    t.storm = storm;
    t.precipitation = if switches.rain && liquid.air_kg_m3 > 0.01 {
        let local = rain.0.filter(|(body, _)| *body == entity).map_or(0., |(_, rain)| rain);
        control.rain.unwrap_or(local) * (1. - liquid.ice)
    } else { 0. };
    t.tide = tides::at_body(b, &bodies, &data.catalog, &overrides, g, liquid.depth_m);
    t.update_exposure(b, &data.catalog, bodies.iter(), dir.dot(sun).max(0.) as f32,
        best < 3800. && overrides.is_empty());
    // Populate the shared flood line before streaming a city's road meshes.
    // Wild coasts without towns defer this to the first vegetation request.
    if terrain.civ.is_some() && t.intertidal.get().is_none() {
        t.prepare_high_water(b, &data.catalog, bodies.iter());
    }
    t.waves.sample_fetch(&terrain, &basis, wind, t.tide.level(dir), if sim.paused { 0. } else { dt as f32 });
    t.waves.offshore(&basis, &climate, sun, sim.jd, liquid, g, baseline);
    t.waves.update(&basis, (sim.jd - se_core::time::J2000) * 86_400., liquid, g, wind, storm);
    currents::update(&terrain, &mut t, climate.day_hours, if sim.paused { 0. } else { dt });
    // The phase anchor for pack ice and particles lives on the body,
    // not in the render frame. Fully locked ice has no lateral drift.
    let before = t.drift;
    if dt.abs() > 10. { t.drift = DVec3::ZERO; }
    else if dt > 0. {
        t.drift += (t.current + wind * 0.009) * dt * (1. - smooth(0.65, 0.985, liquid.ice) as f64);
    }
    let shift = if dt.abs() > 10. { DVec3::ZERO } else { t.drift - before };
    t.fractures.advance(liquid, t.ice_cover(), shift, dt);
    t.fractures.excite(t.dt);
    if (b.from_shape(point).length() - b.radius_m).abs() < 200.0 {
        let mut coast = std::mem::take(&mut t.coast);
        coast.update(&terrain, &t, if sim.paused { 0. } else { dt as f32 });
        t.coast = coast;
    } else {
        t.coast = default();
    }
    t.refresh_detail(time.delta_secs());
    terrain.sea = Some(t);
}

fn finish(
    active: Res<Active>, cam: Res<FlyCamera>, display: Res<WaterDisplay>, mut strikes: ResMut<Strikes>,
    mut sb: ResMut<Sandbox>, mut listener: ResMut<Listener>, mut control: ResMut<dev::Controls>,
    switches: Res<crate::switches::RenderSwitches>,
    mut worlds: Query<(&SystemBody, &BodyLighting, Option<&crate::eclipse::EclipseCasters>, &mut Terrain)>,
    mut atlas: ResMut<gpu::Atlas>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    listener.events.clear();
    listener.trails.clear();
    listener.rollers.clear();
    listener.body = None;
    let Some((body, light, casters, mut terrain)) = active.0.and_then(|e| worlds.get_mut(e).ok()) else {
        strikes.clear();
        sb.water_events.clear();
        sb.bubble_trails.clear();
        atlas.clear(&mut buffers, &active.1);
        return;
    };
    let point = body.orient.inverse() * cam.pos.delta_m(body.pos);
    let dir = body.from_shape(point).normalize_or(DVec3::Y);
    // A pilot can cross a whole fine cascade between updates. Use the same
    // spherical phase, time and wind at the final rendered eye.
    if let Some(mut sea) = terrain.sea.take() {
        let centre = dir * body.radius_m;
        if sea.basis.origin.distance_squared(centre) > 0.0625 {
            sea.basis = Basis::new(centre).following(sea.basis);
            sea.waves.update(&sea.basis, (sea.jd - se_core::time::J2000) * 86_400.,
                sea.liquid, sea.gravity, sea.wind, sea.storm);
            if !sea.coast.texels().is_empty() {
                let mut coast = std::mem::take(&mut sea.coast);
                coast.update(&terrain, &sea, 0.);
                sea.coast = coast;
            }
        }
        terrain.sea = Some(sea);
    }
    let ground = terrain.ground_height(dir);
    let altitude = body.from_shape(point).length() - body.radius_m;
    if control.impact.is_some() && sample(body, &terrain, point).is_some() {
        let (speed, distance) = control.impact.take().unwrap();
        let view = body.orient.inverse() * (cam.rot * DVec3::NEG_Z);
        let along = (view - dir * dir.dot(view)).normalize_or_zero();
        let aim = (dir * body.radius_m + along * distance).normalize_or(dir);
        let target = body.to_shape(aim * body.radius_m);
        if sample(body, &terrain, target).is_some() {
            emit(&mut sb.water_events, Impact { kind: Kind::Blast, body: body.obj, point: target,
                velocity: -aim * speed, mass_kg: 100., radius_m: 0.34 });
        }
    }
    strikes.couple(body, &terrain, &mut sb.water_events);
    let Some(sea) = terrain.sea.as_mut() else {
        sb.water_events.clear();
        sb.bubble_trails.clear();
        return;
    };
    listener.trails.extend(sb.bubble_trails.drain(..).filter(|t| t.body == body.obj));
    for hit in sb.water_events.drain(..).filter(|e| e.body == body.obj) {
        if let Some(sounded) = sea.add(body, hit) { listener.events.push(sounded); }
    }
    // The final view can be many metres ahead of a fast controller at
    // the start of the tick. Account for new contacts in the next mesh
    // choice without advancing the decay clock a second time.
    if !listener.events.is_empty() { sea.refresh_detail(0.); }
    // A hit under the eye can open a cavity or throw the rim over the
    // camera in one frame. Let the listener and volume pass see exactly
    // the packets about to be uploaded, including this tick's contacts.
    let here = sample(body, &terrain, point);
    let Some(sea) = terrain.sea.as_deref() else { return };
    let reference = altitude - sea.tide.level(dir);
    let height = here.map_or(if ground.is_some() { reference.max(0.025) } else { reference },
        |s| -s.depth_m);
    listener.light = casters.filter(|_| switches.eclipses).map_or(*light, |c|
        c.direct_at(*light, body.orient * body.to_shape(dir)));
    listener.body = Some(body.obj);
    listener.eye = cam.pos;
    listener.point = point;
    listener.right = body.orient.inverse() * (cam.rot * DVec3::X);
    listener.height_m = height as f32;
    listener.wind_mps = sea.wind;
    listener.gravity = sea.gravity;
    listener.hs = sea.waves.hs;
    listener.liquid = if sea.fractures.open(sea.basis.origin) { sea.liquid.at_depth(1.) } else { sea.liquid };
    if (-55.0..70.).contains(&height) && sea.liquid.ice < 0.75 && display.level > 0.001 {
        sea.coast.rollers(sea.basis.origin, &mut listener.rollers);
    }
    let mean_k = terrain.liquid.map_or(sea.liquid.temperature_k, |l| l.temperature_k);
    dev::report(&mut control, &listener, sea, ground, here, display.level, mean_k);
    atlas.update(body, &listener.light, &terrain, point, height as f32, here, display.level, &active.1, &mut buffers);
}

#[test]
fn moving_planet_preserves_its_pilots_sampling_frame_only_while_bound() {
    let obj = ObjectRef::Body(37);
    let pos = se_core::upos::UPos::ZERO;
    let point = DVec3::Y * 6_300_005.;
    let mut cam = FlyCamera { pos: pos.offset_m(point), ..default() };
    let motion = DVec3::X * 500.;
    let b = SystemBody::new(obj, 6_300_000., false, pos.offset_m(motion),
        bevy::math::DQuat::IDENTITY, DVec3::ONE);
    let old = Listener { body: Some(obj), eye: cam.pos, point, ..default() };
    assert_eq!(bound_point(&cam, &b, Some(&old)), point);
    assert!(bound_point(&cam, &b, None).distance(point - motion) < 0.001);
    cam.pos = cam.pos.offset_m(DVec3::Z * 13.);
    assert_eq!(bound_point(&cam, &b, Some(&old)), bound_point(&cam, &b, None));
}

#[test]
fn grids_cross_both_poles_without_changing_orientation() {
    for pole in [DVec3::Y, DVec3::NEG_Y] {
        for i in 0..16 {
            let axis = se_core::weather::dir_at(0., i as f64 * std::f64::consts::TAU / 16.);
            let place = |metres: f64| Basis::new(pole * 6.371e6 + axis * metres);
            let a = place(-25.);
            let b = place(0.).following(a);
            let c = place(25.).following(b);
            for f in [b, c] {
                assert!(f.east.dot(a.east) > 0.99999999 && f.north.dot(a.north) > 0.99999999);
                assert!(f.east.dot(f.up).abs() < 1e-12 && f.north.dot(f.up).abs() < 1e-12);
                let v = f.project(axis);
                assert!((v - a.project(axis)).length() < 1e-9);
            }
            let far = Basis::new(axis * 6.371e6);
            assert_eq!(far.following(c).east, far.east);
        }
    }
}
