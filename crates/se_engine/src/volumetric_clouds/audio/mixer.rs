//! One fixed-rate stereo Bevy source. Assets decode on a worker. The audio callback
//! takes a snapshot without waiting, with fixed voice limits and no file access.

use super::acoustics::{Arrival, Echo, smooth};
use super::reverb::Tail;
use bevy::audio::{AudioSource, ChannelCount, Decodable, SampleRate, Source};
use bevy::prelude::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, AtomicU64, Ordering},
};

pub(super) const RATE: usize = 48_000;
const BLOCK: usize = 128;
const VOICES: usize = 12;
const BEDS: usize = 6;
const FILES: [&str; 11] = ["wind", "gusts", "drift", "rain", "patter", "water", "clap", "split", "peal", "roll", "rumble"];

pub(super) struct Bank {
    clips: [Box<[i16]>; FILES.len()],
}

fn decode(name: &str) -> Option<Box<[i16]>> {
    let file = crate::config::asset_file(&std::path::Path::new("weather").join(format!("{name}.ogg")))?;
    let source = AudioSource { bytes: std::fs::read(file).ok()?.into() };
    // The Bevy decoder panics on invalid input. A damaged layer may not stop the game.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let d = source.decoder();
        if d.channels().get() != 1 || d.sample_rate().get() != RATE as u32 {
            return None;
        }
        let mono: Vec<i16> = d.take(32 * RATE).map(|x| (x * 32767.0) as i16).collect();
        (mono.len() > RATE && mono.len() < 32 * RATE).then(|| mono.into_boxed_slice())
    }))
    .ok()
    .flatten()
}

impl Bank {
    pub fn load() -> Self {
        let clips = FILES.map(|name| {
            decode(name).unwrap_or_else(|| {
                warn!("weather audio: missing or invalid weather/{name}.ogg");
                vec![0; 2].into()
            })
        });
        let bytes = clips.iter().map(|a| a.len() * 2).sum::<usize>();
        info!("weather audio: {} layers decoded, {:.1} MiB", clips.iter().filter(|x| x.len() > 2).count(), bytes as f32 / 1048576.0);
        Self { clips }
    }

    #[cfg(test)]
    pub fn valid(&self) -> bool {
        self.clips.iter().all(|x| x.len() > RATE && x.iter().any(|s| s.unsigned_abs() > 512))
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Mix {
    pub generation: u64,
    pub held: bool,
    pub ambience: bool,
    pub right: Vec3,
    pub forward: Vec3,
    pub levels: [f32; BEDS],
    pub thunder: f32,
    pub wind_side: f32,
    pub enclosure: f32,
    pub damping: f32,
}

#[derive(Clone, Copy, Default)]
struct Input {
    mix: Mix,
    strikes: [Arrival; 8],
    count: usize,
}

#[derive(Default)]
pub(super) struct Bus {
    next: Mutex<Input>,
    pub frames: AtomicU64,
    pub peak: AtomicU32,
}

impl Bus {
    pub fn send(&self, mix: Mix, arrivals: &[Arrival]) {
        let Ok(mut next) = self.next.lock() else { return };
        if mix.generation != next.mix.generation || mix.thunder == 0.0 {
            next.count = 0;
        }
        next.mix = mix;
        for &event in arrivals {
            let n = next.count;
            if n == next.strikes.len() {
                break;
            }
            next.strikes[n] = event;
            next.count += 1;
        }
    }
}

#[derive(Asset, TypePath, Clone)]
pub(super) struct WeatherStream {
    pub bank: Arc<Bank>,
    pub bus: Arc<Bus>,
}

impl Decodable for WeatherStream {
    type Decoder = Mixer;
    fn decoder(&self) -> Mixer {
        Mixer::new(self.clone())
    }
}

/// Two unrelated positions in the field tape. A splice crossfades the start onto
/// the end even if a decoder pads the Ogg by a packet. Integer positions never drift.
#[derive(Clone, Copy, Default)]
struct Bed {
    at: usize,
    gain: [f32; 2],
}

impl Bed {
    fn add(&mut self, clip: &[i16], volume: f32, pan: f32, out: &mut [[f32; 2]; BLOCK]) {
        if volume == 0.0 && self.gain[0] + self.gain[1] < 1e-6 {
            self.gain = [0.0; 2];
            return;
        }
        let fade = (RATE / 20).min(clip.len() / 4);
        let period = clip.len() - fade;
        let sample = |i: usize| {
            let mut y = clip[i] as f32;
            if i < fade {
                let t = i as f32 / fade as f32;
                y = clip[period + i] as f32 * (1.0 - t) + y * t;
            }
            y / 32768.0
        };
        let goal = [volume * (1.0 - pan), volume * (1.0 + pan)];
        let mut other = (self.at + period * 43 / 100) % period;
        for f in out {
            let x = [sample(self.at), sample(other)];
            for c in 0..2 {
                self.gain[c] += (goal[c] - self.gain[c]) * 0.00018;
                // Some common signal keeps the bed in front when heard on headphones.
                f[c] += self.gain[c] * (0.96 * x[c] + 0.26 * x[1 - c]);
            }
            self.at += 1;
            other += 1;
            if self.at == period {
                self.at = 0;
            }
            if other == period {
                other = 0;
            }
        }
    }
}

fn noise(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    (*state >> 8) as f32 * (1.0 / 16_777_216.0)
}

#[derive(Clone, Copy, Default)]
struct Path {
    dir: Vec3,
    offset: f32,
    gain: f32,
    pole: f32,
    low: f32,
    high: f32,
    crack: Crack,
    // At 48 kHz, 30 samples at full side gives the far ear a 0.625 ms lag.
    // Read a fractional position so a pan can't jump a whole sample.
    history: [f32; 32],
    index: usize,
    side: f32,
    pan: [f32; 2],
    shadow: f32,
}

impl Path {
    fn new(e: Echo, cutoff: f32, crack: Crack) -> Self {
        let pole = 1.0 - (-std::f32::consts::TAU * cutoff / RATE as f32).exp();
        Self { dir: e.dir, offset: e.delay * RATE as f32, gain: e.gain, pole, crack, ..default() }
    }

    fn ears(&self, mix: Mix) -> (f32, [f32; 2]) {
        let side = self.dir.dot(mix.right).clamp(-1.0, 1.0);
        let behind = 1.0 + 0.14 * self.dir.dot(mix.forward).min(0.0);
        (side, [(1.0 - 0.68 * side).sqrt() * behind, (1.0 + 0.68 * side).sqrt() * behind])
    }

    fn spatial(&mut self, x: f32) -> [f32; 2] {
        self.history[self.index] = x;
        let offset = self.side.abs() * 30.0;
        let i = offset as usize;
        let a = (self.index + 32 - i) & 31;
        let b = (a + 31) & 31;
        let lag = self.history[a] + (self.history[b] - self.history[a]) * (offset - i as f32);
        self.index = (self.index + 1) & 31;
        // The head masks treble at the far ear much more than bass.
        self.shadow += 0.19 * (lag - self.shadow);
        let far = lag + 0.70 * self.side.abs() * (self.shadow - lag);
        if self.side > 0.0 { [far, x] } else { [x, far] }
    }
}

// Sharper than the long rolling field recordings: a short pressure pulse and tiny
// staggered bursts along the nearby return channel. Vanishes with distance.
#[derive(Clone, Copy, Default)]
struct Crack {
    seed: u32,
    power: f32,
    tail: f32,
    low: f32,
}

impl Crack {
    fn sample(&mut self, age: f32) -> f32 {
        if self.power == 0.0 || age >= 0.24 * RATE as f32 {
            return 0.0;
        }
        let t = age / RATE as f32;
        let impulse = (1.0 - 395.0 * t) * (-395.0 * t).exp();
        let white = noise(&mut self.seed) * 2.0 - 1.0;
        self.low += 0.076 * (white - self.low);
        if noise(&mut self.seed) < 0.00063 {
            self.tail = 0.54 + 0.46 * noise(&mut self.seed);
        }
        self.tail *= 0.997;
        let crack = (white * 0.14 + self.low) * (0.26 + self.tail) * (-15.0 * t).exp();
        self.power * (0.72 * impulse + crack) * (t * 4000.0).min(1.0)
    }
}

struct Peal {
    clip: usize,
    pitch: f32,
    age: f32,
    paths: [Path; 3],
    far: f32,
    send: f32,
}

impl Peal {
    fn new(a: Arrival) -> Self {
        let mut seed = a.seed | 1;
        let far = smooth(500.0, 12_000.0, a.range_m);
        let choice = (noise(&mut seed) * 3.0) as usize;
        let clip = if noise(&mut seed) < far { [8, 9, 10][choice] } else { [6, 7, 8][choice] };
        let pitch = 0.89 + 0.21 * noise(&mut seed) - 0.11 * far;
        let gain = (1.85 + 0.5 * noise(&mut seed)) / (1.0 + a.range_m / 3950.0).powf(0.95) * (1.0 - smooth(17_000.0, 26_000.0, a.range_m));
        let cutoff = (9600.0 / (1.0 + a.range_m / 780.0)) * (1.0 - 0.79 * a.blocked);
        let direct = Echo { dir: a.dir, delay: 0.0, gain: gain * (1.0 - 0.62 * a.blocked) };
        let [mut first, mut second] = a.echoes;
        first.gain *= gain;
        second.gain *= gain;
        let crack = Crack { seed, power: (1.0 - smooth(100.0, 1950.0, a.range_m)) * 0.67, tail: 1.0, low: 0.0 };
        Self {
            clip,
            pitch,
            age: -a.delay * RATE as f32,
            far,
            paths: [
                Path::new(direct, cutoff, crack),
                Path::new(first, cutoff.min(1400.0), crack),
                Path::new(second, cutoff.min(820.0), crack),
            ],
            send: 0.38 + 0.26 * far + 0.43 * a.blocked,
        }
    }

    fn add(&mut self, bank: &Bank, mix: Mix, dry: &mut [[f32; 2]; BLOCK], wet: &mut [f32; BLOCK]) -> bool {
        let clip = &bank.clips[self.clip];
        let mut last = 0.0_f32;
        for path in &mut self.paths {
            if path.gain <= 0.0 {
                continue;
            }
            last = last.max(path.offset);
            let (side, goal) = path.ears(mix);
            if self.age <= path.offset {
                path.pan = goal;
                path.side = side;
            }
            let turn = (side - path.side) / BLOCK as f32;
            let delta = [0, 1].map(|k| (goal[k] - path.pan[k]) / BLOCK as f32);
            for (n, (f, w)) in dry.iter_mut().zip(wet.iter_mut()).enumerate() {
                let age = self.age + n as f32 - path.offset;
                if age < 0.0 {
                    continue;
                }
                let at = age * self.pitch;
                let j = at as usize;
                if j + 1 >= clip.len() {
                    break;
                }
                let first = clip[j] as f32;
                let mut s = (first + (clip[j + 1] as f32 - first) * (at - j as f32)) / 32768.0;
                s += path.crack.sample(age);
                path.low += path.pole * (s - path.low);
                path.high += path.pole * (path.low - path.high);
                let x = path.high * path.gain;
                path.side = (path.side + turn).clamp(-1.0, 1.0);
                let ears = path.spatial(x);
                for c in 0..2 {
                    path.pan[c] += delta[c];
                    f[c] += ears[c] * path.pan[c];
                }
                *w += x * self.send;
            }
            path.pan = goal;
            path.side = side;
        }
        self.age += BLOCK as f32;
        (self.age - last) * self.pitch < clip.len() as f32
    }
}

pub(super) struct Mixer {
    stream: WeatherStream,
    control: Mix,
    beds: [Bed; BEDS],
    rolls: Vec<Peal>,
    reverb: Tail,
    ambient_tail: Tail,
    distance: f32,
    enclosure: f32,
    output: [[f32; 2]; BLOCK],
    pos: usize,
    fader: f32,
    thunder: f32,
}

fn limit(x: f32) -> f32 {
    let over = (x.abs() - 0.60).max(0.0);
    if over > 0.0 { x.signum() * (0.60 + over / (1.0 + over / 0.28)) } else { x }
}

impl Mixer {
    fn new(stream: WeatherStream) -> Self {
        Self {
            stream,
            control: Mix::default(),
            beds: [Bed::default(); BEDS],
            rolls: Vec::with_capacity(VOICES),
            reverb: Tail::default(),
            ambient_tail: Tail::default(),
            distance: 0.0,
            enclosure: 0.0,
            output: [[0.0; 2]; BLOCK],
            pos: BLOCK * 2,
            fader: 0.0,
            thunder: 0.0,
        }
    }

    fn render(&mut self) {
        self.pos = 0;
        let update = self.stream.bus.next.try_lock().ok().map(|mut next| {
            let input = *next;
            next.count = 0;
            input
        });
        let before = self.output[BLOCK - 1];
        let mut reset = false;
        if let Some(input) = update {
            let changed = input.mix.generation != self.control.generation;
            if changed || (!input.mix.ambience && self.control.ambience) {
                self.beds.fill(Bed::default());
                self.ambient_tail.clear();
                reset = true;
            }
            if changed {
                self.enclosure = input.mix.enclosure;
            }
            if changed || (input.mix.thunder == 0.0 && self.control.thunder > 0.0) {
                self.rolls.clear();
                self.reverb.clear();
                self.thunder = 0.0;
                self.distance = 0.0;
                reset = true;
            }
            self.control = input.mix;
            for &a in &input.strikes[..input.count] {
                if self.rolls.len() < VOICES {
                    self.rolls.push(Peal::new(a));
                } else {
                    // Prefer a new close crack over the end of a faint roll.
                    let (i, quiet) = self
                        .rolls
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            let priority = |p: &Peal| p.paths[0].gain / (1.0 + p.age.max(0.0) / RATE as f32);
                            priority(a).total_cmp(&priority(b))
                        })
                        .unwrap();
                    let new = Peal::new(a);
                    if quiet.age > RATE as f32 * 2.0 || new.paths[0].gain > quiet.paths[0].gain {
                        self.rolls[i] = new;
                        reset = true; // splice across this block instead of cutting a live waveform
                    }
                }
            }
        }
        let mix = self.control;
        self.output.fill([0.0; 2]);
        self.stream.bus.frames.fetch_add(BLOCK as u64, Ordering::Relaxed);
        if mix.held && self.fader == 0.0 && !reset {
            return;
        }

        if mix.ambience {
            for (i, bed) in self.beds.iter_mut().enumerate() {
                let side = mix.wind_side * if i < 3 { 0.26 } else { 0.075 };
                bed.add(&self.stream.bank.clips[i], mix.levels[i], side, &mut self.output);
            }
        }
        let mut dry = [[0.0; 2]; BLOCK];
        let mut wet = [0.0; BLOCK];
        let far = self.rolls.iter().map(|p| p.far).fold(0.0, f32::max);
        // Ease changes in decay when the last distant peal ends or the camera
        // passes a wall. Keep rain reflections separate from the thunder switch.
        self.enclosure += (mix.enclosure - self.enclosure) * 0.012;
        self.distance += (far - self.distance) * if far > self.distance { 0.04 } else { 0.0025 };
        self.reverb.set(self.enclosure, self.distance, mix.damping);
        self.ambient_tail.ambient(self.enclosure, mix.damping);
        let energy: f32 = self.rolls.iter().map(|p| p.paths[0].gain.powi(2) / (1.0 + p.age.max(0.0) / RATE as f32)).sum();
        let volume = mix.thunder / (1.0 + 0.23 * (energy - 3.0).max(0.0)).sqrt();
        self.rolls.retain_mut(|p| p.add(&self.stream.bank, mix, &mut dry, &mut wet));
        let mut peak = 0.0_f32;
        for (n, f) in self.output.iter_mut().enumerate() {
            self.fader = (self.fader + if mix.held { -0.002 } else { 0.002 }).clamp(0.0, 1.0);
            self.thunder += (volume - self.thunder) * if volume < self.thunder { 0.003 } else { 0.0009 };
            let ambience = self.ambient_tail.step((f[0] + f[1]) * self.enclosure * 0.18);
            let tail = self.reverb.step(wet[n] * (0.66 + self.enclosure * 0.64));
            for c in 0..2 {
                let y = f[c] + ambience[c] + self.thunder * (dry[n][c] + tail[c]);
                let v = limit(y) * self.fader;
                f[c] = if reset { before[c] + (v - before[c]) * (n + 1) as f32 / BLOCK as f32 } else { v };
                peak = peak.max(f[c].abs());
            }
        }
        self.stream.bus.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
    }
}

impl Iterator for Mixer {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.pos == BLOCK * 2 {
            self.render();
        }
        let i = self.pos;
        self.pos += 1;
        Some(self.output[i / 2][i % 2])
    }
}

impl Source for Mixer {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(2).unwrap()
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE as u32).unwrap()
    }
    fn total_duration(&self) -> Option<std::time::Duration> {
        None
    }
}
