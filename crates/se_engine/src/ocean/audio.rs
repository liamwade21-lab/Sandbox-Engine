//! One spatial stereo stream for the local ocean. All queries use the same
//! body frame and wet column test as the solver. Shore probes run at 10 Hz.
//! No terrain requests, game locks or file access on the audio thread.

use super::{Active, Impact, Kind, Listener, sample, smooth};
use crate::sound::SoundSettings;
use crate::system::SystemBody;
use crate::terrain::{Terrain, WaterDisplay};
use crate::universe::SimTime;
use bevy::audio::{AddAudioSource, AudioPlayer, ChannelCount, Decodable, PlaybackSettings, SampleRate, Source};
use bevy::math::DVec3;
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use std::sync::{Arc, Mutex, OnceLock, atomic::{AtomicU32, AtomicU64, Ordering}};
use synth::{BLOCK, Block, Contact, Fluid, RATE, Scene, Splash, Synth, wake};

mod frames;
mod record;
mod synth;

pub(super) fn install(app: &mut App) {
    app.add_audio_source::<OceanStream>().add_systems(PostUpdate, listen.after(super::finish));
    frames::install(app);
}

/// How loud the spray under a low fast pass is at its most, and how often it's told (s): `viltrumite/tune.rs` `SKIM_GAP_S`.
const SKIM_GAIN: f32 = 1.0;
const SKIM_EVERY_S: f64 = 0.055;
/// Going this fast (m/s) the sea's own sound begins to be lost in the rush, and at the second it's down to `RUSH_LEAVES`.
const RUSH_MS: (f32, f32) = (40.0, 330.0);
const RUSH_LEAVES: f32 = 0.3;

fn trace() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("SE_OCEAN_AUDIO_TRACE").is_ok_and(|s| s.trim() == "1"))
}

#[derive(Default, Clone, Copy)]
struct Input {
    scene: Scene,
    hits: [Splash; 24],
    count: usize,
}

impl Input {
    fn merge(&mut self, input: Input) {
        if input.scene.generation != self.scene.generation {
            self.count = 0;
        }
        self.scene = input.scene;
        for &h in &input.hits[..input.count] {
            self.add(h);
        }
    }

    fn add(&mut self, hit: Splash) {
        if self.count < self.hits.len() {
            self.hits[self.count] = hit;
            self.count += 1;
        } else if let Some(quiet) = self.hits.iter_mut().min_by(|a, b| a.gain.total_cmp(&b.gain))
            && hit.gain > quiet.gain
        {
            *quiet = hit;
        }
    }
}

#[derive(Default)]
struct Bus {
    input: Mutex<Input>,
    frames: AtomicU64,
    peak: AtomicU32,
}

impl Bus {
    fn send(&self, input: Input) {
        if let Ok(mut q) = self.input.lock() {
            q.merge(input);
        }
    }
}

#[derive(Asset, TypePath, Clone)]
struct OceanStream {
    bus: Arc<Bus>,
    tap: Option<Arc<record::Tap>>,
}

impl Decodable for OceanStream {
    type Decoder = Mixer;
    fn decoder(&self) -> Mixer {
        Mixer {
            stream: self.clone(),
            synth: Synth::default(),
            scene: Scene::default(),
            block: [[0.0; 2]; BLOCK],
            i: BLOCK * 2,
        }
    }
}

struct Mixer {
    stream: OceanStream,
    synth: Synth,
    scene: Scene,
    block: Block,
    i: usize,
}

impl Mixer {
    fn fill(&mut self) {
        let bus = &self.stream.bus;
        let input = bus.input.try_lock().ok().map(|mut q| {
            let input = *q;
            q.count = 0;
            input
        });
        if let Some(update) = input {
            self.scene = update.scene;
            self.synth.render(self.scene, &update.hits[..update.count], &mut self.block);
        } else {
            self.synth.render(self.scene, &[], &mut self.block);
        }
        bus.frames.fetch_add(BLOCK as u64, Ordering::Relaxed);
        if self.scene.master > 0.0 {
            let peak = self.block.iter().flatten().map(|x| x.abs()).fold(0.0, f32::max);
            bus.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
        }
        if let Some(tap) = &self.stream.tap {
            tap.record(&self.block);
        }
        self.i = 0;
    }
}

impl Iterator for Mixer {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.i == BLOCK * 2 {
            self.fill();
        }
        let i = self.i;
        self.i += 1;
        Some(self.block[i / 2][i % 2])
    }
}

impl Source for Mixer {
    fn current_span_len(&self) -> Option<usize> { None }
    fn channels(&self) -> ChannelCount { ChannelCount::new(2).unwrap() }
    fn sample_rate(&self) -> SampleRate { SampleRate::new(RATE as u32).unwrap() }
    fn total_duration(&self) -> Option<std::time::Duration> { None }
}

#[derive(Default)]
struct Beach {
    center: DVec3,
    until: f64,
    distance: f32,
    surf: f32,
    bearing: DVec3,
    wall_m: f32,
    wall_gain: f32,
}

impl Beach {
    fn probe(&mut self, now: f64, ear: &Listener, body: &SystemBody, terrain: &Terrain) {
        if self.until > now && self.center.distance_squared(ear.point) < 9.0 {
            return;
        }
        // In flight, keep the work bounded even if we cross the beach in one frame.
        if self.until - now > 0.082 {
            return;
        }
        *self = Self { center: ear.point, until: now + 0.1, distance: f32::INFINITY, ..default() };
        let up = ear.point.normalize_or(DVec3::Y);
        let east = DVec3::Y.cross(up).normalize_or(DVec3::Z);
        let north = up.cross(east);
        let depth_scale = (ear.hs * 1.6).clamp(1.0, 16.0);
        let mut sum = 0.0;
        let mut strongest = 0.0f32;
        for i in 0..8 {
            let (s, c) = (i as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
            let bearing = east * c + north * s;
            let mut peak: f32 = 0.0;
            for range in [3.0, 15.0, 48.0, 145.0] {
                let p = ear.point + bearing * range;
                if let Some(w) = sample(body, terrain, p) {
                    self.distance = self.distance.min(range as f32);
                    let rel = (w.column_m as f32 / depth_scale).max(0.0);
                    let break_zone = (1.0 - smooth(0.7, 4.0, rel)) * smooth(0.0, 0.085, rel);
                    let motion = (w.velocity_mps.dot(up).abs() as f32 / (ear.hs + 0.22)).min(1.0);
                    let level = 0.36 * w.foam + break_zone * (0.13 + 0.61 * motion + 0.8 * w.foam);
                    peak = peak.max(level / (1.0 + range as f32 / 47.0));
                } else if let Some(h) = terrain.ground_height(body.from_drawn(p).normalize_or(up)) {
                    let elevation = (h - (body.from_drawn(p).length() - terrain.radius)) * body.scale();
                    let wall = smooth(0.15, 1.15, (elevation / range) as f32) / (1.0 + 0.022 * range as f32);
                    if wall > self.wall_gain {
                        self.wall_gain = wall;
                        self.wall_m = range as f32;
                    }
                }
            }
            self.bearing += bearing * peak as f64;
            sum += peak;
            strongest = strongest.max(peak);
        }
        self.surf = 0.62 * strongest + 0.38 * sum / 8.0;
        self.bearing /= (sum as f64).max(0.001);
    }
}

// A pressure pulse has already paid for bending and breaking ice. Reuse
// the accepted cavity and the liquid directly under the opening rather
// than computing a second, differently sized impulse from the listener.
pub(super) struct Emission {
    pub hit: Impact,
    pub breach: Option<(f32, f32)>, // opening radius and plate thickness in metres
    cavity: Option<Cavity>,
    viscosity: f32,
}

struct Cavity {
    width: f32,
    time: f32,
    strength: f32,
    launches: (f32, f32, f32),
    drag: f32,
}

impl Emission {
    pub(super) fn new(hit: Impact, pulse: &super::Pulse, g: f32, l: super::Liquid, breach: Option<(f32, f32)>) -> Self {
        let strength = smooth(0.27, 1.55, pulse.amp);
        let cavity = (strength > 0.001 && !matches!(hit.kind, Kind::Wake | Kind::Skim(_))).then(|| Cavity {
            width: pulse.width,
            time: pulse.width / pulse.speed,
            strength,
            launches: super::spray::launch_parameters(pulse, g, l),
            drag: super::spray::drag_rate(l),
        });
        Self { hit, breach, cavity, viscosity: l.viscosity_pa_s }
    }
}

// A swept pass can emit multiple contacts in one game tick. Keep their
// chronological order at emission, including the ones that will arrive
// in reverse order at a stationary listener.
fn collect(input: &mut Input, ear: &Listener, sound_m_s: f32, motion: DVec3, dt: f64) {
    let mut events = ear.events.as_slice();
    while let Some(source) = events.first() {
        let first = &source.hit;
        let fast = first.kind == Kind::Wake && first.velocity.length_squared() > 24.0 * 24.0;
        let mut count = 1;
        if fast {
            let step = first.velocity * dt;
            for other in &events[1..] {
                let next = &other.hit;
                let delta = next.point - first.point;
                if next.kind != Kind::Wake || next.body != first.body || delta.dot(step) <= 0.0
                    || delta.length_squared() > 1.35 * step.length_squared()
                    || next.velocity.distance_squared(first.velocity) > 0.04 * first.velocity.length_squared()
                {
                    break;
                }
                count += 1;
            }
        }
        let spacing = dt / count as f64;
        for (index, hit) in events[..count].iter().enumerate() {
            let age = (count - index - 1) as f64 * spacing;
            let pass = fast.then_some((motion, age, spacing));
            let heard = match hit.hit.kind {
                Kind::Skim(loud) => skim(&hit.hit, loud, ear, sound_m_s, motion),
                _ => splash(hit, ear, input.scene, sound_m_s, pass),
            };
            if let Some(event) = heard {
                input.add(event);
            }
        }
        events = &events[count..];
    }
    // A submerged shot excites a narrow train of gas nuclei rather than
    // another surface slap. Use the centre of the most energetic part
    // of the simulated chord so underwater movement pans the collapse.
    for t in &ear.trails {
        if input.scene.immersion < 0.01 || ear.body != Some(t.body) { continue; }
        let centre = t.origin + t.direction * (t.length as f64 * 0.29);
        let distance = (centre - ear.point).length() as f32;
        let spread = 0.68 + t.width * 31.;
        let gain = 0.44 * input.scene.immersion * t.strength / (1. + (distance / spread).powi(2)).sqrt();
        if gain < 0.003 { continue; }
        input.add(Splash {
            point: Some(centre.to_array()), range: [spread, spread.hypot(distance)],
            radius: t.width * 0.56, gain, thump: 0.13, froth: 1.6,
            treble: 1. / (1. + 0.09 * distance), fall_s: t.lifetime * 0.34,
            delay_s: distance / sound_m_s + 0.29 * t.length / t.speed,
            ..default()
        });
    }
}

/// The spray under a low fast pass, in the wake's wash. How much of it is heard goes by the pass itself (`loud`, which also falls off past
/// the speed of sound), so its way to the listener is worked out no faster than they could still hear it.
fn skim(hit: &Impact, loud: f32, ear: &Listener, sound_m_s: f32, motion: DVec3) -> Option<Splash> {
    if Some(hit.body) != ear.body || !hit.point.is_finite() || !loud.is_finite() { return None; }
    let c = sound_m_s as f64;
    let motion = motion.clamp_length_max(0.8 * c);
    let (delay_s, distance, arrival) = wake::Arrival::first(
        (hit.point - ear.point).to_array(), motion.to_array(), [0.; 3], c, 0., SKIM_EVERY_S,
    )?;
    let size = 5. + 4. * hit.radius_m.clamp(0., 5.);
    let gain = SKIM_GAIN * loud.clamp(0., 1.) / (1. + (distance / size).powi(2)).sqrt();
    (gain > 0.001).then(|| Splash {
        gain, delay_s, contact: Contact::Fast(arrival), point: Some(hit.point.to_array()),
        radius: hit.radius_m, treble: 1. / (1. + 0.022 * distance), ..default()
    })
}

fn splash(
    source: &Emission, ear: &Listener, scene: Scene, sound_m_s: f32,
    pass: Option<(DVec3, f64, f64)>,
) -> Option<Splash> {
    let hit = &source.hit;
    if Some(hit.body) != ear.body || !hit.velocity.is_finite() || !hit.point.is_finite() {
        return None;
    }
    let offset = hit.point - ear.point;
    let speed_m_s = hit.velocity.length().min(30_000.0) as f32;
    let energy = 0.5 * hit.mass_kg.clamp(0.002, 1.0e9) * speed_m_s * speed_m_s;
    let radius = hit.radius_m.clamp(0.012, 80.0);
    let (travel, distance, contact) = if let Some((motion, age, spacing)) = pass {
        let (delay, distance, arrival) = wake::Arrival::first(
            offset.to_array(), motion.to_array(), hit.velocity.to_array(), sound_m_s as f64, age, spacing,
        )?;
        (delay, distance, Contact::Fast(arrival))
    } else {
        let distance = offset.length() as f32;
        let contact = match hit.kind {
            Kind::Wake => Contact::Skim,
            Kind::Splash if radius < 0.20 && speed_m_s < 16.0 => Contact::Shallow,
            _ => Contact::Impact,
        };
        (distance / sound_m_s, distance, contact)
    };
    if travel > 5.0 || !energy.is_finite() || !radius.is_finite() {
        return None;
    }
    let vertical = hit.velocity.dot(hit.point.normalize_or(DVec3::Y)).abs() as f32;
    let entry = (vertical / speed_m_s.max(0.01)).min(1.0);
    let gravity = scene.fluid.gravity;
    let head = (speed_m_s / (gravity * radius).sqrt()).min(20.0);
    let impact = (0.095 * energy.ln_1p() + 0.13 * head.sqrt()).min(2.5);
    let (gain, thump, froth) = match hit.kind {
        Kind::Entry => (0.86, 0.66 + entry, 1.1),
        Kind::Exit => (0.6, 0.28, 1.38),
        Kind::Wake => (0.21, 0.16, 0.79),
        Kind::Shot => (0.6, 0.62, 0.9),
        Kind::Splash if matches!(contact, Contact::Shallow) => (0.58, 0.44 + entry * 0.61, 0.84),
        Kind::Splash => (0.62, 0.37 + entry * 0.61, 1.0),
        Kind::Blast | Kind::Skim(_) => (1.25, 1.94, 1.55),
    };
    // Only air reaches the water at the edge of a fast pass: its wash comes up from nothing, not from what the first breath of it is worth.
    let gain = if pass.is_some() { gain * smooth(0.0, 9.0, energy.ln_1p()) } else { gain };
    let mut size = 1.4 + 2.4 * radius.sqrt() + impact.powi(4);
    // Large splashes scale with the opened cavity, not the rock or
    // body that made it. Use the pressure solver's actual gravity time
    // and its angle, viscosity, energy and density dependent dimensions.
    let mut contact = contact;
    let mut landing = synth::rainback::Rainback::default();
    if matches!(contact, Contact::Impact) && energy > 8_000. && let Some(event) = &source.cavity {
        let load = event.strength;
        size += (1.7 * event.width).min(158.) * load;
        let jet = match hit.kind {
            Kind::Exit => 0.,
            Kind::Blast | Kind::Skim(_) => 1.,
            _ => entry,
        };
        landing = synth::rainback::Rainback::new(
            event.launches, event.width, event.time, gravity, event.drag, load, jet,
        );
        contact = Contact::Cavity {
            diameter: event.width * 2.0, load, rebound_s: 1.5 * event.time,
        };
    }
    let strength = impact * gain / (1.0 + (distance / size).powi(2)).sqrt();
    if strength < 0.004 { return None; }
    Some(Splash {
        gain: strength,
        breach: source.breach,
        viscosity: source.viscosity,
        range: [size, size.hypot(distance)],
        landing,
        contact,
        point: Some(hit.point.to_array()),
        delay_s: travel,
        radius,
        fall_s: ((radius / gravity).sqrt() * (0.7 + 0.19 * head)).clamp(0.054, 2.4),
        froth,
        thump,
        treble: 1.0 / (1.0 + distance * 0.022),
    })
}

#[derive(Default)]
struct Output {
    bus: Arc<Bus>,
    started: bool,
    recorder: Option<record::Recorder>,
    save_at: f64,
}

impl Output {
    fn start(&mut self, commands: &mut Commands, assets: &mut Assets<OceanStream>) {
        if self.started { return; }
        if let Some(path) = std::env::var_os("SE_OCEAN_WAV") {
            match record::Recorder::new(&path) {
                Ok(file) => {
                    info!("ocean audio: recording the live stereo stream to {path:?}");
                    self.recorder = Some(file);
                }
                Err(e) => warn!("ocean audio: cannot create {path:?}: {e}"),
            }
        }
        let stream = OceanStream { bus: self.bus.clone(), tap: self.recorder.as_ref().map(|r| r.tap.clone()) };
        commands.spawn((AudioPlayer(assets.add(stream)), PlaybackSettings::ONCE));
        self.started = true;
    }

    fn save(&mut self, now: f64) {
        if let Some(file) = &mut self.recorder && now >= self.save_at {
            self.save_at = now + 0.16;
            match file.save() {
                Ok(0) => {}
                Ok(n) => warn!("ocean audio: capture missed {n} frames"),
                Err(e) => warn!("ocean audio: WAV write failed: {e}"),
            }
        }
    }
}

#[derive(Default)]
struct Coast {
    beach: Beach,
    body: Option<ObjectRef>,
    last: DVec3,
    last_time: f64,
    last_jd: f64,
    submerged: Option<bool>,
    generation: u64,
    audible: bool,
    /// How fast the listener goes, eased (m/s).
    rushing: f32,
    next_log: f64,
    events: usize,
}

impl Coast {
    fn silence(&mut self, output: &Output) {
        if self.audible {
            self.generation += 1;
            output.bus.send(Input { scene: Scene { generation: self.generation, ..default() }, ..default() });
            if trace() { info!("ocean audio: silent, cleared water voices"); }
            self.audible = false;
        }
    }

    fn crossing(&mut self, depth: f32, motion: f32, input: &mut Input) {
        // A listener can cross a crest even in free flight. Hysteresis keeps
        // the contact from chattering as the waterline grazes the camera.
        let old = self.submerged;
        let wet = depth > if old == Some(true) { -0.045 } else { 0.045 };
        if old.is_some_and(|v| v != wet) {
            input.add(Splash {
                gain: 0.29 + smooth(0.0, 5.5, motion) * 0.43,
                radius: 0.22,
                fall_s: (0.24 * (9.81 / input.scene.fluid.gravity).sqrt()).clamp(0.07, 1.7),
                thump: if wet { 1.2 } else { 0.27 },
                froth: if wet { 0.94 } else { 1.42 },
                treble: if wet { 0.55 } else { 1.0 },
                ..default()
            });
            if trace() { info!("ocean audio: listener crossed the surface, submerged {wet}"); }
        }
        self.submerged = Some(wet);
    }
}

#[allow(clippy::too_many_arguments)]
fn listen(
    mut commands: Commands,
    mut assets: ResMut<Assets<OceanStream>>,
    (active, listener): (Res<Active>, Res<Listener>),
    bodies: Query<(&SystemBody, &Terrain)>,
    (sound, display): (Res<SoundSettings>, Res<WaterDisplay>),
    (menu, splash_screen): (Res<crate::sandbox::main_menu::MainMenu>, Res<crate::splash::Splash>),
    (sim, real): (Res<SimTime>, Res<Time<Real>>),
    mut state: Local<Coast>,
    mut out: Local<Output>,
    capture: Option<ResMut<frames::Capture>>,
) {
    let now = real.elapsed_secs_f64();
    out.save(now);
    let ear = &*listener;
    let air = ear.height_m.max(0.0);
    let enabled = display.level > 0.0 && !menu.up && !splash_screen.covering();
    if !enabled || ear.body.is_none() || air > 490.0 || !ear.height_m.is_finite() || !ear.point.is_finite() {
        crate::pitched_audio::set_immersion(0.0);
        state.body = None;
        return state.silence(&out);
    }
    let Some((body, terrain)) = active.0.and_then(|e| bodies.get(e).ok()).filter(|(b, t)| Some(b.obj) == ear.body && !b.gone && t.has_ocean) else {
        crate::pitched_audio::set_immersion(0.0);
        state.body = None;
        return state.silence(&out);
    };
    let local = sample(body, terrain, ear.point);
    let depth = local.map_or(-air, |s| s.depth_m as f32);
    let wet = smooth(0.0, 0.18, depth);
    crate::pitched_audio::set_immersion(wet * display.level);
    if sound.volume <= 0.0 {
        state.body = None;
        return state.silence(&out);
    }
    let jump = (sim.jd - state.last_jd).abs() * 86_400.0;
    let expected = sim.rate.abs() * (now - state.last_time);
    if state.body != ear.body || state.last.distance_squared(ear.point) > 1800.0 * 1800.0 || jump > 60.0 + 4.0 * expected {
        // Keep track of the old stream until this frame either replaces it
        // or sends silence. The destination can be dry or still loading.
        *state = Coast {
            body: ear.body, generation: state.generation + 1, last: ear.point,
            audible: state.audible, rushing: state.rushing, ..default()
        };
    }
    let dt = now - state.last_time;
    let motion = if (0.0001..0.4).contains(&dt) { (ear.point - state.last) / dt } else { DVec3::ZERO };
    let speed_m_s = motion.length().min(80.0) as f32;
    state.rushing += (motion.length().min(1.0e5) as f32 - state.rushing) * (1.0 - (-dt.clamp(0.0, 0.4) as f32 / 0.35).exp());
    let rush_m_s = state.rushing;
    state.last_time = now;
    state.last_jd = sim.jd;
    state.last = ear.point;
    state.beach.probe(now, ear, body, terrain);
    let beach = &state.beach;
    let land = if local.is_none() { beach.distance } else { 0.0 };
    if !land.is_finite() {
        state.submerged = None;
        return state.silence(&out);
    }
    let liquid = local.map_or(ear.liquid, |s| s.liquid);
    let air_gain = smooth(8.0, 180.0, liquid.pressure_pa) * (liquid.pressure_pa / 101_325.0).powf(0.24).min(1.12);
    let transmission = air_gain + (1.0 - air_gain) * wet;
    if transmission < 0.001 { return state.silence(&out); }
    let gravity = ear.gravity.clamp(0.01, 1.0e4);
    let fluid = Fluid {
        density: liquid.density_kg_m3.clamp(25.0, 20_000.0),
        pressure: local.map_or(liquid.pressure_pa, |s| s.pressure_pa).clamp(50.0, 5.0e8),
        tension: liquid.tension_n_m.clamp(0.0001, 3.0),
        viscosity: liquid.viscosity_pa_s.clamp(0.000001, 5000.0),
        gravity,
        sound_m_s: liquid.sound_m_s.clamp(50.0, 6500.0),
    };
    let air_m_s = (1.38 * liquid.pressure_pa / liquid.air_kg_m3.max(0.00001)).sqrt().clamp(45.0, 1800.0);
    let c = air_m_s + wet * (fluid.sound_m_s - air_m_s);
    let floor = local.map_or(0.0, |s| (s.column_m as f32 - depth).max(0.0));
    let (reflection_s, reflection_gain) = if wet > 0.5 {
        (2.0 * floor / c, 0.31 * (1.0 - smooth(1.0, 76.0, floor)))
    } else {
        (2.0 * beach.wall_m / c, 0.37 * beach.wall_gain)
    };
    let dist = air.hypot(land);
    let near = 1.0 / (1.0 + 0.075 * dist);
    let far = (1.0 - smooth(150.0, 490.0, dist)) * (1.0 - 0.88 * smooth(40.0, 150.0, land)) / (1.0 + 0.009 * dist);
    // Separate the large radiating surface from individual breaking crests.
    // Hearing a deep dive should not remove turbulence at the listener's ears.
    let direct = near / (1.0 + depth.max(0.0) * 0.077);
    let surface = far / (1.0 + depth.max(0.0) * 0.003).sqrt();
    // Below the slush layer the liquid regains its ordinary viscosity, while
    // the frozen lid overhead still blocks wind, rain and the exposed surf.
    let cover = ear.liquid.ice.clamp(0.0, 1.0);
    let liquid_share = 1.0 - 0.96 * cover;
    let wind = ear.wind_mps.length() as f32;
    let g_h = (gravity * ear.hs.max(0.0)).sqrt();
    let energy = 0.19 + 0.53 * smooth(0.0, 5.6, g_h) + 0.42 * smooth(0.0, 17.0, wind);
    let v = local.map_or(DVec3::ZERO, |s| s.velocity_mps);
    let up = ear.point.normalize_or(DVec3::Y);
    let rise = v.dot(up) as f32;
    let pitch = local.map_or(0.0, |s| s.normal.cross(up).length() as f32);
    let head = (rise.abs() / (0.6 + 0.24 * g_h) + pitch * 1.8).min(1.7);
    let rush = smooth(0.0, 2.9, v.length() as f32 + wet * speed_m_s);
    let foam = local.map_or(0.0, |s| s.foam).clamp(0.0, 1.0);
    let sea = energy * surface * liquid_share * (0.71 + 0.23 * wet);
    let (rain, drift) = terrain.sea.as_ref().map_or((0.0, 0.0), |s| {
        (s.precipitation.clamp(0.0, 1.0), s.current.length() as f32)
    });
    let wind_load = wind * (liquid.air_kg_m3 / 1.225).sqrt();
    // A breaking lip hisses even before the wind can strip droplets.
    // Use the same tearing response as the GPU cloud and launch pool.
    let spray = super::spume::resolve(ear.liquid, gravity, wind, ear.hs);
    let tearing = (spray.source / 0.115).clamp(0., 1.).sqrt();
    let hiss = smooth(7.0, 26.0, wind_load) * (1.0 - cover);
    let stress = (0.54 * smooth(1.0, 22.0, wind_load) + 0.31 * smooth(0.0, 0.35, drift)
        + 0.35 * head * (1.0 - cover)).min(1.0);
    let mut front = synth::breakers::Front::default();
    for r in &ear.rollers {
        let jet = r.jet(gravity, ear.liquid.kinematic_viscosity(), cover);
        let up = r.point.normalize();
        let along = r.heading;
        let shift = (along * jet.speed as f64 + up.cross(along) * (0.34 * r.lateral.clamp(-1.5, 1.5)) as f64)
            * jet.duration as f64 - up * r.fall as f64;
        let pos = body.to_shape(up * body.radius_m) + body.to_drawn(r.point + shift - up * body.radius_m);
        let ray = pos - ear.point;
        let range = ray.length() as f32;
        // Relative dissipated power per crest length scales like rho*c^5/g.
        // Use the local gravitational drop speed and an effective line
        // element. The distance softening represents the finite plunge area.
        let v = (gravity * r.fall).sqrt();
        let power = (fluid.density / 1025.) * (v / 3.13).powi(5) * (9.81 / gravity)
            * jet.strength.powi(2) * (r.width / 0.74) / (1.0 + 0.21 * range * range);
        front.add(jet.duration * 0.55 + range / c, power, r.fall, ray.normalize_or_zero().as_vec3().to_array());
    }
    let crash = front.intensity();
    let scene = Scene {
        generation: state.generation,
        seed: liquid.seed,
        listener: ear.point.to_array(),
        right: ear.right.to_array(),
        fluid,
        master: sound.volume * display.level * transmission * (1.0 - smooth(320.0, 490.0, dist)),
        // A stopped astronomical clock freezes wind waves. Contacts, the
        // player and their pressure impulses can still advance in real time.
        ambience: if sim.paused || sim.rate == 0.0 { 0.0 } else { sound.weather * (1.0 - (1.0 - RUSH_LEAVES) * (1.0 - wet) * smooth(RUSH_MS.0, RUSH_MS.1, rush_m_s)) },
        immersion: wet,
        sea,
        surge: direct * energy * (0.24 + 0.74 * head) * liquid_share + 0.33 * wet,
        cover,
        stress,
        plate_gain: (0.65 * direct + 0.35 * surface) * (1.0 + wet * 0.46),
        rain: rain * direct,
        surface_pressure: liquid.pressure_pa,
        spray: direct * (0.57 * hiss + 0.60 * tearing) * (0.32 + 0.52 * head + 0.65 * foam),
        spray_pan: -ear.wind_mps.normalize_or_zero().dot(ear.right) as f32,
        front,
        breakers: (surface * beach.surf * (0.45 + energy) + direct * foam) * liquid_share
            / (1.0 + 0.42 * crash.min(1.5)),
        breakers_pan: beach.bearing.dot(ear.right) as f32,
        flow: near * (rush + liquid.vapor * 0.65) * liquid_share,
        flow_pan: -v.normalize_or_zero().dot(ear.right) as f32,
        reflection_s,
        reflection_gain,
    };
    let mut input = Input { scene, ..default() };
    state.crossing(depth, speed_m_s, &mut input);
    collect(&mut input, ear, c, motion, real.delta_secs_f64().clamp(0.0001, 0.1));
    out.start(&mut commands, &mut assets);
    out.bus.send(input);
    if let Some(mut capture) = capture { capture.input = input; }
    state.audible = true;
    state.events += input.count;
    if trace() && now >= state.next_log {
        state.next_log = now + 0.5;
        let frames = out.bus.frames.load(Ordering::Relaxed);
        let peak = f32::from_bits(out.bus.peak.swap(0, Ordering::Relaxed));
        info!("ocean audio: depth {depth:.2} m, hs {:.2}, surf {:.3}, swell {:.3}, current {:.3}, wet {wet:.3}, events {}, frames {frames}, peak {peak:.5}, bed {:.2}, ice {cover:.2}, rain {:.2}, spray {:.2}, crash {crash:.3}",
            ear.hs, scene.breakers, scene.surge, scene.flow, state.events, scene.ambience, scene.rain, scene.spray);
        state.events = 0;
    }
}

#[cfg(test)]
mod checks {
    use super::*;

    #[test]
    fn wave_line_has_hysteresis_and_no_initial_splash() {
        let mut state = Coast::default();
        let mut input = Input::default();
        input.scene.fluid.gravity = 9.81;
        for d in [-0.1, 0.01, 0.04, -0.01] {
            state.crossing(d, 1.0, &mut input);
        }
        assert_eq!(input.count, 0);
        for d in [0.3, 0.02, -0.03, 0.02, -0.2, -3.0] {
            state.crossing(d, 2.0, &mut input);
        }
        assert_eq!(input.count, 2);
        assert!(input.hits[0].thump > input.hits[1].thump);
        assert!(input.hits[1].froth > input.hits[0].froth);
    }

    fn emitted(hit: &Impact, ear: &Listener, scene: Scene) -> Emission {
        let g = scene.fluid.gravity;
        let pulse = super::super::Pulse::new(*hit, g, ear.liquid, DVec3::ZERO, 0);
        Emission::new(*hit, &pulse, g, ear.liquid, None)
    }

    #[test]
    fn contacts_are_local_and_change_with_mass_direction_and_gravity() {
        let body = ObjectRef::Body(34);
        let ear = Listener { body: Some(body), point: DVec3::Y * 6.3e6, right: DVec3::X, ..default() };
        let mut scene = Scene::default();
        scene.fluid.gravity = 9.81;
        let mut hit = Impact {
            kind: Kind::Entry,
            point: ear.point + DVec3::X * 34.0,
            velocity: DVec3::NEG_Y * 7.0,
            body, mass_kg: 1.0, radius_m: 0.18,
        };
        let drop = splash(&emitted(&hit, &ear, scene), &ear, scene, 340.0, None).unwrap();
        assert!((drop.delay_s - 0.1).abs() < 0.0001);
        hit.mass_kg = 180.0;
        let heavy = splash(&emitted(&hit, &ear, scene), &ear, scene, 340.0, None).unwrap();
        assert!(heavy.gain > drop.gain);
        scene.fluid.gravity = 1.4;
        hit.velocity = DVec3::X * 7.0;
        let skim = splash(&emitted(&hit, &ear, scene), &ear, scene, 1450.0, None).unwrap();
        assert!(skim.thump < heavy.thump && skim.fall_s > heavy.fall_s && skim.delay_s < heavy.delay_s);
        hit.body = ObjectRef::Body(8);
        assert!(splash(&emitted(&hit, &ear, scene), &ear, scene, 340.0, None).is_none());
    }

    #[test]
    fn large_impacts_use_the_pressure_pulse_scale_and_time() {
        let body = ObjectRef::Body(34);
        let ear = Listener { body: Some(body), point: DVec3::Y * 6.3e6, right: DVec3::X, ..default() };
        let mut scene = Scene::default();
        let hit = Impact {
            kind: Kind::Entry, body, point: ear.point + DVec3::X * 277.0,
            velocity: DVec3::NEG_Y * 480.0, mass_kg: 1200., radius_m: 0.8,
        };
        let mut previous = 0.0;
        for g in [9.81, 1.4] {
            scene.fluid.gravity = g;
            let voice = splash(&emitted(&hit, &ear, scene), &ear, scene, 340., None).unwrap();
            let p = super::super::impact::Pulse::new(hit, g, ear.liquid, DVec3::ZERO, 0);
            let Contact::Cavity { diameter, rebound_s, load } = voice.contact else { panic!("missing cavity") };
            assert_eq!(diameter, 2.0 * p.width);
            assert!((rebound_s * p.speed - p.width * 1.5).abs() < 1e-5);
            assert!(rebound_s > previous && load > 0.9);
            previous = rebound_s;
            let glance = Impact { velocity: DVec3::X * hit.velocity.length(), ..hit };
            let skim = splash(&emitted(&glance, &ear, scene), &ear, scene, 340., None).unwrap();
            assert!(skim.gain < voice.gain);
        }
    }

    #[test]
    fn a_submerged_path_rings_underwater_without_a_surface_crossing() {
        use crate::ocean::entrainment::{Resistance, Trail};
        let body = ObjectRef::Body(3);
        let mut ear = Listener { body: Some(body), point: DVec3::Y * 6.3e9, right: DVec3::X, ..default() };
        let hit = Impact {
            body, point: ear.point, kind: Kind::Shot, velocity: DVec3::X * 351.,
            mass_kg: 0.008, radius_m: 0.0045,
        };
        let drag = Resistance::new(1000., 0.001, hit.radius_m, hit.mass_kg);
        let leg = Trail::new(hit, drag, DVec3::ZERO, default(), 2., 121000., 38.).unwrap();
        ear.trails.push(leg);
        let mut input = Input::default();
        collect(&mut input, &ear, 340., DVec3::ZERO, 0.02);
        assert_eq!(input.count, 0);
        input.scene.immersion = 1.;
        collect(&mut input, &ear, 1480., DVec3::ZERO, 0.02);
        assert_eq!(input.count, 1);
        let source = input.hits[0];
        assert!((0.0001..0.01).contains(&source.delay_s));
        assert!(source.thump < 0.25 && source.froth > 1. && source.gain > 0.01);
        assert!(source.point.unwrap()[0] > 0.);
        input.count = 0;
        ear.body = Some(ObjectRef::Body(4));
        collect(&mut input, &ear, 1480., DVec3::ZERO, 0.02);
        assert_eq!(input.count, 0);
    }

    /// The spray under a low fast pass goes into the wake's wash, quieter further off, and takes none of the impact voices.
    #[test]
    fn a_low_pass_is_heard_as_a_wash_that_fades() {
        let body = ObjectRef::Body(34);
        let ear = Listener { body: Some(body), point: DVec3::Y * 6.3e6, right: DVec3::X, ..default() };
        let gain = |loud: f32, below: f64, fast_m_s: f64| {
            let hit = Impact {
                body, kind: Kind::Skim(loud), point: ear.point + DVec3::new(6.0, -below, 0.0),
                velocity: DVec3::NEG_Y * 60.0, mass_kg: 95.0, radius_m: 1.0,
            };
            assert!(emitted(&hit, &ear, Scene { fluid: Fluid { gravity: 9.81, ..default() }, ..default() }).cavity.is_none());
            skim(&hit, loud, &ear, 340.0, DVec3::X * fast_m_s).map(|s| {
                assert!(matches!(s.contact, Contact::Fast(_)) && s.delay_s < 0.5);
                s.gain
            })
        };
        assert!(gain(1.0, 4.0, 250.0) > gain(1.0, 12.0, 250.0) && gain(1.0, 12.0, 250.0) > gain(1.0, 28.0, 250.0));
        assert!(gain(0.2, 4.0, 250.0).unwrap() < 0.21 * SKIM_GAIN);
        assert!(gain(0.0, 4.0, 250.0).is_none());
        // Faster than sound it isn't cut off: how loud it still is comes with the pass.
        assert!(gain(0.3, 10.0, 2000.0).is_some());
    }

    #[test]
    fn fast_contacts_keep_their_travel_order_at_large_coordinates() {
        let body = ObjectRef::Body(34);
        let mut ear = Listener { body: Some(body), point: DVec3::Y * 6.3e9, right: DVec3::X, ..default() };
        let mut input = Input::default();
        input.scene.fluid.gravity = 9.81;
        for x in [39.8, 34.0] {
            let hit = Impact {
                body, kind: Kind::Wake, point: ear.point + DVec3::X * x,
                velocity: DVec3::NEG_X * 580., mass_kg: 0.8, radius_m: 0.7,
            };
            ear.events.push(emitted(&hit, &ear, input.scene));
        }
        collect(&mut input, &ear, 340., DVec3::ZERO, 0.02);
        assert_eq!(input.count, 2);
        assert!(matches!(input.hits[0].contact, Contact::Fast(_)));
        assert!((input.hits[0].delay_s - (39.8 / 340. - 0.01)).abs() < 0.00001);
        assert!((input.hits[1].delay_s - 0.1).abs() < 0.00001);
        input.count = 0;
        collect(&mut input, &ear, 340., DVec3::NEG_X * 580., 0.02);
        assert_eq!(input.count, 0);
        // The same chase is subsonic under the surface.
        collect(&mut input, &ear, 1480., DVec3::NEG_X * 580., 0.02);
        assert_eq!(input.count, 2);
    }

    #[test]
    fn one_shot_contacts_survive_frame_updates_and_device_resampling() {
        for rate in [44_100, 48_000, 96_000, 176_400, 192_000] {
            let s = OceanStream { bus: Arc::default(), tap: None };
            let (mix, mut out) = rodio::mixer::mixer(ChannelCount::new(2).unwrap(), SampleRate::new(rate).unwrap());
            let player = rodio::Player::connect_new(&mix);
            player.append(s.decoder());
            assert!(out.by_ref().take(rate as usize / 5).all(|x| x == 0.0));
            let before = s.bus.frames.load(Ordering::Relaxed);
            let scene = Scene {
                generation: 1, master: 0.3,
                fluid: Fluid { gravity: 9.81, density: 1025.0, pressure: 101_325.0, tension: 0.072, viscosity: 0.001, sound_m_s: 1480.0 },
                ..default()
            };
            let mut input = Input { scene, ..default() };
            input.add(Splash { gain: 1.0, radius: 0.3, thump: 1.0, fall_s: 0.2, froth: 1.0, treble: 1.0, ..default() });
            s.bus.send(input);
            s.bus.send(Input { scene, ..default() });
            let signal = out.by_ref().take(rate as usize).map(|x| x * x).sum::<f32>();
            let frames = s.bus.frames.load(Ordering::Relaxed) - before;
            assert!(signal > 0.1 && signal.is_finite(), "energy {signal} at {rate} Hz");
            assert!(frames.abs_diff(24_000) <= BLOCK as u64, "got {frames} frames at {rate} Hz");
            s.bus.send(Input { scene: Scene { generation: 2, ..default() }, ..default() });
            assert!(out.skip(rate as usize / 6).take(rate as usize / 10).all(|x| x == 0.0));
        }
    }
}
