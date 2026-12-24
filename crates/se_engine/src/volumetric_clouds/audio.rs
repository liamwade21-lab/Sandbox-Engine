//! The ear follows the camera. Local weather comes from the same shader as the image.
//! Sound crosses the planet in effects time. The audio thread only handles the last
//! few milliseconds of travel, the direct and reflected paths, and their tails.

use std::sync::{Arc, atomic::Ordering};

use super::*;
use crate::data::SeData;
use crate::scatter::probe::BuildingProbe;
use crate::ship::air::AirCache;
use crate::sound::SoundSettings;
use crate::terrain::TileCaches;
use crate::viltrumite::air::AirModel;
use acoustics::{Arrival, Listener, Surroundings, Wavefront, air_gain, smooth};
use bevy::audio::{AddAudioSource, AudioPlayer, PlaybackSettings};
use mixer::{Bank, Bus, Mix, WeatherStream};
use probe::{Probe, Stamp, WeatherSample};
use se_core::ephemeris::Ephemeris;

mod acoustics;
mod mixer;
pub(super) mod probe;
mod reverb;
#[cfg(test)]
mod tests;

pub(super) fn install(app: &mut App) {
    app.init_resource::<Probe>()
        .init_resource::<Output>()
        .add_audio_source::<WeatherStream>()
        .add_plugins(ExtractResourcePlugin::<Probe>::default())
        .add_systems(PostUpdate, listen.after(weather_sim::update_weather));
}

#[derive(Resource, Default)]
struct Output {
    job: Option<Task<Bank>>,
    started: bool,
    bus: Arc<Bus>,
}

impl Output {
    fn start(&mut self, commands: &mut Commands, assets: &mut Assets<WeatherStream>) {
        if self.started {
            return;
        }
        let job = self.job.get_or_insert_with(|| AsyncComputeTaskPool::get().spawn(async { Bank::load() }));
        if let Some(bank) = check_ready(job) {
            let stream = WeatherStream { bank: Arc::new(bank), bus: self.bus.clone() };
            commands.spawn((AudioPlayer(assets.add(stream)), PlaybackSettings::ONCE));
            self.job = None;
            self.started = true;
        }
    }
}

fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SE_WEATHER_AUDIO_TRACE").is_ok_and(|v| v.trim() == "1"))
}

// How much effects time has passed, even when weather_sim::Drift wraps.
fn elapsed(now: f64, then: f64) -> f64 {
    (now - then).rem_euclid(weather_sim::FX_WRAP_S)
}

#[derive(Default)]
struct Storm {
    seen: [u32; 8],
    pending: Vec<Wavefront>,
}

// Giant storm cells span hundreds of kilometres. Preserve the true travel
// time, but allow their much longer channels to carry farther.
fn storm_extent(giant: bool) -> f64 {
    if giant { 4.0 } else { 1.0 }
}

impl Storm {
    // Feedback from the eight slots lasts through the leader and all return strokes.
    // Schedule that *channel* once. The weak leader starts 32 ms before the first stroke.
    fn observe(&mut self, sample: WeatherSample, clock: f64, shape: DVec3, pos: DVec3, giant: bool) {
        for (i, f) in sample.bolts.iter().enumerate() {
            let key = f.event.z.to_bits();
            if key == 0
                || self.seen[i] == key
                || f.source.truncate() == Vec3::ZERO
                || !f.event.is_finite()
                || !f.source.is_finite()
                || !f.bend.is_finite()
                || !f.tip.is_finite()
            {
                continue;
            }
            self.seen[i] = key;
            let wave = Wavefront {
                emitted: clock - f.event.y as f64 + 0.032,
                points: [f.source, f.bend, f.tip].map(|v| v.truncate().as_dvec3() * shape),
                seed: f.event.x.to_bits() ^ key.rotate_left(7) ^ i as u32,
            };
            let distance = wave.closest(pos).length();
            if distance < 36_000.0 * storm_extent(giant) && self.pending.len() < 96 {
                if trace() {
                    info!("weather audio: flash {:08x} slot {i} at {:.3}s, {:.0} m", wave.seed, wave.emitted, distance);
                }
                self.pending.push(wave);
            }
        }
    }

    fn advance(&mut self, clock: f64, ear: &Listener, scene: &Surroundings, arrivals: &mut [Arrival; 8]) -> usize {
        let extent = storm_extent(ear.terrain.proc.kind.is_giant());
        let mut n = 0;
        self.pending.retain(|wave| {
            let ray = wave.closest(ear.pos);
            let distance = ray.length();
            let age = elapsed(clock + 0.05, wave.emitted) - 0.05;
            if age > 135.0 || distance > 40_000.0 * extent {
                return false;
            }
            let travel = ear.travel(ray);
            let remaining = travel - age;
            if remaining > 0.012 {
                return true;
            }
            if distance < 26_000.0 * extent && remaining > -0.65 && n < arrivals.len() {
                let blocked = ear.obstruction(ray).max(scene.shadow(ray));
                arrivals[n] = acoustics::arrival(ray, ear.sound_speed, wave, ear.pos, remaining as f32, scene, blocked);
                arrivals[n].range_m /= extent as f32;
                n += 1;
                if trace() {
                    info!(
                        "weather audio: arrival {:08x} at {:.3}s, {:.0} m after {:.3}s (travel {:.3}s, blocked {:.2})",
                        wave.seed, clock, distance, age, travel, blocked
                    );
                }
            }
            false
        });
        n
    }
}

#[derive(Default)]
struct LocalAir {
    body: Option<(Entity, u64)>,
    air: Option<AirModel>,
    generation: u64,
    last_pos: DVec3,
    scene: Surroundings,
    storm: Storm,
    conditions: Vec4,
    next_ground: f64,
    next_sample: f64,
    last_sample: f64,
    next_trace: f64,
    wind: DVec3,
}

impl LocalAir {
    fn stop(&mut self, output: &Output) {
        if self.body.is_some() {
            *self = Self { generation: self.generation + 1, ..default() };
            output.bus.send(Mix { generation: self.generation, held: true, ..default() }, &[]);
            if trace() {
                info!("weather audio: silent, storm cleared");
            }
        }
    }
}

/// The falling sheet is still audible high over the sea. Individual splats and
/// reflected droplets fall away in the first few tens of metres. Snow has no taps.
fn layers(wind: f32, conditions: Vec4, ground: f32, water: bool, enclosure: f32) -> [f32; 6] {
    let close = 1.0 - smooth(2.0, 90.0, ground);
    let precipitation = conditions.x;
    let snow = precipitation * conditions.y;
    let rain = precipitation - snow;
    // Follow the same fade at the edge of a dust cell as the drawn haze.
    let dust = conditions.w.sqrt() * smooth(0.008, 0.115, conditions.w) * (1.0 - smooth(120.0, 3800.0, ground)) * (1.0 - precipitation);
    let breeze = smooth(0.25, 12.0, wind);
    let gale = smooth(6.0, 26.0, wind);
    let wind_gain = (1.0 - 0.40 * enclosure) * (1.0 - 0.24 * snow);
    let taps = close * rain.sqrt() * (0.42 + 0.61 * rain);
    [
        (0.74 * breeze + 0.20 * gale) * wind_gain,
        (gale * 0.96 + 0.55 * dust + 0.15 * rain) * wind_gain,
        ((0.30 + 0.49 * breeze) * snow + dust * (0.45 + 0.67 * breeze)) * (0.3 + 0.7 * close),
        rain * (0.48 + 1.26 * rain) * (0.56 + 0.44 * close),
        taps * if water { 0.0 } else { 1.0 + 0.20 * enclosure },
        taps * if water { 1.13 } else { 0.24 * smooth(0.3, 0.9, rain) },
    ]
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn listen(
    mut commands: Commands,
    mut assets: ResMut<Assets<WeatherStream>>,
    (cam, sim, real): (Res<FlyCamera>, Res<SimTime>, Res<Time<Real>>),
    (data, mut cache, tiles): (Res<SeData>, ResMut<AirCache>, Res<TileCaches>),
    (sound, switches, graphics): (Res<SoundSettings>, Res<RenderSwitches>, Res<GraphicsSettings>),
    (menu, splash): (Res<crate::sandbox::main_menu::MainMenu>, Res<crate::splash::Splash>),
    (cloud, frame): (Res<CloudBody>, Res<weather_sim::SimFrame>),
    bodies: Query<(Entity, &SystemBody, &Terrain, &BodyLighting)>,
    views: Query<&CloudView, With<MainCamera>>,
    buildings: Res<BuildingProbe>,
    mut probe: ResMut<Probe>,
    mut sandbox: ResMut<crate::sandbox::Sandbox>,
    mut output: ResMut<Output>,
    mut local: Local<LocalAir>,
    mut rain: ResMut<crate::ocean::RainAtSea>,
) {
    rain.0 = None;
    probe.request = None;
    let state = &mut *local;
    let audible = sound.volume > 0.0 && (sound.weather > 0.0 || sound.thunder > 0.0);
    // Share the existing asynchronous precipitation readback. Footprints
    // still fill in when the player has muted weather or has no speakers.
    let tracks = switches.rain && !sandbox.tracks.is_empty();
    let water = switches.rain && cloud.body.is_some_and(|e| bodies.get(e).is_ok_and(|(_, _, t, _)| t.sea.is_some()));
    if cam.depth_m > 0.0
        || cam.nearest_surface > 500_000.0
        || (!audible && !tracks && !water)
        || weather_sim::neutral_on()
    {
        return state.stop(&output);
    }
    // The flat cloud presets have no precipitation or lightning simulation. They
    // can still use the same derived wind as the trees without enabling 3D clouds.
    let current = cloud.body.and_then(|e| bodies.get(e).ok()).or_else(|| {
        bodies.iter().filter(|(_, b, t, _)| !b.gone && t.atmosphere.is_some()).min_by(|(_, a, _, _), (_, b, _, _)| {
            let height = |x: &SystemBody| cam.pos.delta_m(x.pos).length() - x.radius_m;
            height(a).total_cmp(&height(b))
        })
    });
    let Some((e, b, t, light)) = current else { return state.stop(&output) };
    if b.gone || t.atmosphere.is_none() {
        return state.stop(&output);
    }
    let view = views.single().ok().filter(|v| cloud.body == Some(e) && v.params.x > 0.5);
    let pos = b.orient.inverse() * cam.pos.delta_m(b.pos);
    let sphere = pos / b.drawn_shape();
    let altitude = sphere.length() - t.radius;
    let submerged = crate::ocean::sample(b, t, pos).map_or_else(
        || altitude < 0.0 && view.is_some_and(|v| v.wind.w > 0.5), |s| s.depth_m > 0.);
    if !altitude.is_finite() || submerged {
        return state.stop(&output);
    }
    let key = (e, frame.seed_id);
    let model = if state.body == Some(key) {
        state.air
    } else {
        AirModel::of(&mut cache, &data, &Ephemeris::new(&data.catalog), sim.jd, b.obj, b.radius_m, Some(t))
    };
    let Some(air) = model else { return state.stop(&output) };
    let here = air.at(if t.proc.kind.is_giant() { altitude } else { altitude.max(0.0) });
    let pressure = air_gain(here.pressure_pa);
    if pressure == 0.0 || !(here.sound_speed > 0.0 && here.sound_speed.is_finite()) {
        return state.stop(&output);
    }
    if audible {
        output.start(&mut commands, &mut assets);
    }
    if state.body != Some(key) || state.last_pos.distance(pos) > 3200.0 {
        *state = LocalAir { body: Some(key), generation: state.generation + 1, air: model, ..default() };
        if trace() {
            info!(
                "weather audio: {} {:.0} Pa, {:.1} m/s, generation {}",
                data.catalog.display_name(b.obj),
                here.pressure_pa,
                here.sound_speed,
                state.generation
            );
        }
    }
    state.last_pos = pos;
    let now = real.elapsed_secs_f64();
    let clock = view.map_or(0.0, |v| v.fx2.x as f64);
    let held = sim.paused || sim.rate == 0.0 || menu.up || splash.covering();
    let lightning = audible && switches.lightning && sound.thunder > 0.0 && view.is_some();
    if !lightning {
        state.storm.pending.clear();
    }
    if let Some((stamp, sample)) = probe.inbox.lock().ok().and_then(|mut slot| slot.take())
        && stamp.generation == state.generation
        && elapsed(clock, stamp.clock) < 0.65
        && sample.local.is_finite()
    {
        state.conditions = sample.local.clamp(Vec4::ZERO, Vec4::ONE);
        let dt = now - state.last_sample;
        if tracks && !held && sim.rate > 0.0 && dt > 0.0 && dt < 0.65 && view.is_some()
            && state.conditions.x > 0.01 && state.conditions.y > 0.5 && !t.proc.kind.is_giant()
            // Fresh flakes can bury tracks in their own material. In particular
            // a hydrocarbon shower cannot top up a water ice deposit.
            && t.snow_matches_precipitation()
        {
            let dir = sphere.normalize_or(DVec3::Y);
            if t.ground_height(dir).is_some_and(|ground| (altitude - ground).abs() < 25.0) {
                // Up to 72 mm/hour of loose powder in the strongest shaft.
                // Ignore discontinuous date jumps and stale readbacks.
                let mm = 0.020 * state.conditions.x * (dt * sim.rate.min(3600.0)) as f32;
                sandbox.tracks.snowfall(b.obj, t.proc.seed, dir, t.radius, mm);
            }
        }
        state.last_sample = now;
        if lightning && !held {
            state.storm.observe(sample, stamp.clock, b.drawn_shape(), pos, t.proc.kind.is_giant());
        }
    }
    // Feed surface drops from the rain reaching the ground, including
    // cloud cover, evaporation and snow. Reuse a readback even when muted.
    if water && view.is_some() && state.conditions.y <= 0.5 && altitude < 120. {
        rain.0 = Some((e, state.conditions.x));
    }
    let needs_sample = tracks || (water && altitude < 120.) || lightning || (sound.weather > 0.0 && (switches.rain || switches.dust));
    if !held && view.is_some() && needs_sample && now >= state.next_sample {
        probe.request = Some(Stamp { generation: state.generation, clock });
        state.next_sample = now + 0.075;
    }
    if !audible {
        output.bus.send(Mix { generation: state.generation, held: true, ..default() }, &[]);
        return;
    }
    if !held && now >= state.next_ground {
        state.next_ground = now + 0.25;
        state.scene.update(e, b, t, pos, &buildings, graphics.quality.cities > 0, &tiles, &data);
        if view.is_none() {
            let sun = (b.orient.inverse() * light.sun_dir.as_dvec3()).normalize_or(DVec3::X);
            state.wind = wind_at(&data, b, t, pos.normalize_or(DVec3::Y), sun, sim.jd);
        }
    }
    if let Some(v) = view {
        state.wind = v.wind.truncate().as_dvec3() * b.shape;
    }
    let ear = Listener { body: b, terrain: t, pos, air, wind: state.wind, sound_speed: here.sound_speed };
    let mut arrivals = [Arrival::default(); 8];
    let count = if lightning && !held { state.storm.advance(clock, &ear, &state.scene, &mut arrivals) } else { 0 };
    let mut local = if view.is_some() && (held || now - state.last_sample < 0.65) { state.conditions } else { Vec4::ZERO };
    if !switches.rain {
        local.x = 0.0;
    }
    if !switches.dust {
        local.w = 0.0;
    }
    if !switches.fog {
        local.z = 0.0;
    }
    let right = (b.orient.inverse() * (cam.rot * DVec3::X)).as_vec3();
    let enclosure = state.scene.enclosure();
    let wind = state.wind.as_vec3();
    let beds = layers(wind.length(), local, state.scene.ground, state.scene.water, enclosure);
    let mix = Mix {
        generation: state.generation,
        held,
        ambience: sound.weather > 0.0,
        right,
        forward: (b.orient.inverse() * (cam.rot * DVec3::NEG_Z)).as_vec3(),
        levels: beds.map(|v| v * sound.volume * sound.weather * pressure),
        thunder: if lightning { sound.volume * sound.thunder * pressure } else { 0.0 },
        wind_side: -wind.normalize_or_zero().dot(right),
        enclosure,
        damping: (local.z + local.x * local.y + local.w).min(1.0),
    };
    output.bus.send(mix, &arrivals[..count]);
    if trace() && now >= state.next_trace {
        state.next_trace = now + 1.0;
        let peak = f32::from_bits(output.bus.peak.swap(0, Ordering::Relaxed));
        let frames = output.bus.frames.load(Ordering::Relaxed);
        info!(
            "weather audio: t {clock:.3} held {held} wind {:.2} precip {:.3} snow {:.0} dust {:.3} agl {:.1} water {} walls {enclosure:.2} pending {} frames {frames} peak {peak:.5}",
            wind.length(),
            local.x,
            local.y,
            local.w,
            state.scene.ground,
            state.scene.water,
            state.storm.pending.len()
        );
    }
}
