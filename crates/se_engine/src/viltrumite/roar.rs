//! His sound, mixed live: one stereo stream (as the weather's), the wind he makes worked out sample by sample from how he flies, and what
//! happens built from `synth.rs`'s layers. The mod's own files (`sound.rs`) still play under it, quieter, for their texture.
//!
//! - **The wind** is noise shaped by the air: a rumble along his body, a band that climbs with his speed, a hiss at the top, faint tones
//!   where it sheds off him (a rod sings at a fifth of speed over width), gusts that wander from ear to ear, his cape clapping. Its
//!   loudness goes by the dynamic pressure. Towards Mach 1 it howls and shudders; past it he has left his own sound behind: the top is
//!   gone and what's left is a deep, torn roar. Hot, it crackles.
//! - **Events** (`Event`) are several layers each, a different take every time, slightly off in pitch. Loud ones press the wind down for a
//!   moment, so they land in a hole (the hush before the boom is that).
//! - **Space:** every event also goes out into the open and comes back: a few far echoes, duller each time, and a diffuse tail, as much as
//!   there is ground near enough to give it back.
//! - No air, no sound (D12): `Control::air` scales all of it, what's already sounding too.
//!
//! The game sends one `Control` a frame through a lock the audio thread only ever tries; it takes no file and never waits.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use bevy::audio::{AddAudioSource, AudioPlayer, ChannelCount, Decodable, PlaybackSettings, SampleRate, Source};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};

use crate::mods::ModControl;
use crate::sound::SoundSettings;

use super::hero::State;
use super::synth::{Bank, Brown, Layer, RATE, Rng, Svf, TAKES, Take};
use super::{Hero, smooth, tune};

/// Something that happened, for the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum What {
    /// He breaks the barrier.
    #[default]
    Boom,
    /// A boost stacked past it.
    Stack,
    /// A charged launch.
    Launch,
    /// Up off the ground, into fast flight: a push of air.
    Push,
    /// Back under the barrier.
    Slow,
    Swing,
    Punch,
    /// A punch into a building.
    PunchWall,
    /// A charged punch goes off.
    Charged,
    /// The ground punch, a hard landing.
    Smash,
    Clap,
    /// A building comes down.
    Collapse,
    Splash,
    /// A footfall of a super run.
    Step,
    /// Windows broken by a boom.
    Windows,
}

/// `hard`: how big it is, 1 the plain one.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Event {
    pub what: What,
    pub hard: f32,
}

/// This frame's events: fixed, more are dropped.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Events([Option<Event>; 12]);

impl Events {
    pub fn tell(&mut self, what: What, hard: f64) {
        // (Twice the same in a frame is one, the harder.)
        if let Some(e) = self.0.iter_mut().flatten().find(|e| e.what == what) {
            e.hard = e.hard.max(hard as f32);
        } else if let Some(slot) = self.0.iter_mut().find(|s| s.is_none()) {
            *slot = Some(Event { what, hard: hard as f32 });
        }
    }

    pub fn take(&mut self) -> Events {
        std::mem::take(self)
    }
}

/// How the wind sounds and how loud everything is, a frame's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Control {
    /// The game's volume, and the air's share of it (none in vacuum).
    pub volume: f32,
    pub air: f32,
    /// The wind's loudness (0..1) by the dynamic pressure, and his speed (m/s).
    pub wind: f32,
    pub fast: f32,
    /// How near the barrier (0..1, 1 at it) and how far past it (0..1).
    pub near_mach: f32,
    pub past_mach: f32,
    /// How rough the air is on him (0..1: turns, stacks), how hot (0..1).
    pub rough: f32,
    pub hot: f32,
    /// A charge filling (0: none), and hanging in the air (0..1).
    pub charge: f32,
    pub hover: f32,
    /// How much of what goes out comes back: 1 on the ground, less the higher.
    pub echo: f32,
}

#[derive(Default)]
struct Input {
    control: Control,
    events: [Event; 12],
    count: usize,
}

#[derive(Default)]
pub struct Bus {
    next: Mutex<Input>,
    /// The loudest sample since it was last asked (`hero sound`).
    peak: AtomicU32,
}

impl Bus {
    fn send(&self, control: Control, events: Events) {
        let Ok(mut next) = self.next.lock() else { return };
        next.control = control;
        for e in events.0.into_iter().flatten() {
            let n = next.count;
            if n < next.events.len() {
                next.events[n] = e;
                next.count += 1;
            }
        }
    }
}

#[derive(Asset, TypePath, Clone)]
pub struct RoarStream {
    bank: Arc<Bank>,
    bus: Arc<Bus>,
}

impl Decodable for RoarStream {
    type Decoder = Mixer;
    fn decoder(&self) -> Mixer {
        Mixer::new(self.bank.clone(), self.bus.clone())
    }
}

/// A layer of an event: which, how loud, at what pitch, how long after (s), the most treble it keeps (Hz), how much of it goes out into the
/// open.
struct Part(Layer, f32, f32, f32, f32, f32);

/// What an event is made of, `h` how hard.
fn parts(what: What, h: f32) -> Vec<Part> {
    use Layer::*;
    let open = 20_000.0;
    match what {
        What::Boom => vec![Part(Crack, 1.0, 1.0, 0.0, open, 0.8), Part(Body, 1.05, 1.0, 0.004, open, 0.7), Part(Tear, 0.42, 1.0, 0.012, open, 0.3), Part(Roll, 0.95, 1.0, 0.09, 900.0, 0.0), Part(Rush, 0.4, 0.8, 0.02, 5000.0, 0.2)],
        What::Stack => vec![Part(Crack, 1.0, 1.0 - 0.05 * h, 0.0, open, 0.9), Part(Body, 1.15, 0.94 - 0.05 * h, 0.003, open, 0.8), Part(Tear, 0.6, 1.1, 0.0, open, 0.4), Part(Roll, 1.0, 0.92, 0.07, 1100.0, 0.0), Part(Rush, 0.6, 0.9, 0.03, 7000.0, 0.2)],
        What::Launch => {
            let k = 0.4 + 0.6 * h;
            vec![Part(Thud, 0.95 * k, 1.05 - 0.15 * h, 0.0, open, 0.5), Part(Crunch, 0.5 * k, 1.0, 0.0, 9000.0, 0.3), Part(Rush, 0.85 * k, 1.05, 0.0, open, 0.35), Part(Tear, 0.3 * h, 0.9, 0.01, open, 0.3), Part(Rubble, 0.28 * h, 1.1, 0.05, 7000.0, 0.1)]
        }
        What::Push => vec![Part(Rush, 0.4 * h, 1.25, 0.0, 9000.0, 0.15), Part(Thud, 0.3 * h, 1.5, 0.0, 700.0, 0.1)],
        What::Slow => vec![Part(Rush, 0.42, 0.62, 0.0, 3200.0, 0.2), Part(Body, 0.3, 1.3, 0.0, 500.0, 0.2)],
        What::Swing => vec![Part(Swing, 0.5 * (0.7 + 0.3 * h), 1.0 - 0.18 * (h - 1.0).max(0.0), 0.0, 9000.0, 0.05)],
        What::Punch => vec![Part(Smack, 0.85, 1.0, 0.0, open, 0.35), Part(Thud, 0.42, 1.55, 0.0, 2500.0, 0.2), Part(Earth, 0.14, 1.4, 0.02, open, 0.0)],
        What::PunchWall => vec![Part(Smack, 0.9, 0.85, 0.0, open, 0.5), Part(Crunch, 0.8, 1.15, 0.0, open, 0.35), Part(Thud, 0.6, 1.2, 0.0, 3000.0, 0.3)],
        What::Charged => {
            let k = 0.6 + 0.4 * h;
            vec![Part(Smack, 1.0, 0.72, 0.0, open, 0.6), Part(Crack, 0.62 * k, 0.8, 0.0, 9000.0, 0.7), Part(Thud, 1.05 * k, 0.85, 0.002, open, 0.6), Part(Crunch, 0.75 * k, 0.8, 0.004, open, 0.3), Part(Rubble, 0.5 * k, 0.9, 0.12, open, 0.1), Part(Earth, 0.3, 0.8, 0.05, open, 0.0), Part(Roll, 0.45 * h, 1.1, 0.12, 700.0, 0.0)]
        }
        What::Smash => {
            let k = h.clamp(0.3, 2.5);
            let deep = 1.12 - 0.17 * k;
            vec![Part(Thud, 1.1, deep, 0.0, open, 0.7), Part(Crunch, 0.9, deep, 0.0, open, 0.4), Part(Crack, 0.3 * k.min(1.5), 0.7, 0.0, 6000.0, 0.6), Part(Rubble, 0.62, 0.8 + 0.2 * deep, 0.16, open, 0.12), Part(Earth, 0.42, 0.85, 0.06, open, 0.0), Part(Roll, 0.34 * k, 1.05, 0.1, 620.0, 0.0), Part(Body, 0.5 * (k - 0.8).max(0.0), 0.9, 0.0, open, 0.4)]
        }
        What::Clap => vec![Part(Clap, 1.0, 1.12 - 0.22 * h, 0.0, open, 1.0), Part(Body, 0.55 + 0.5 * h, 1.12 - 0.12 * h, 0.003, open, 0.7), Part(Tear, 0.2 + 0.3 * h, 0.8, 0.01, open, 0.4), Part(Rush, 0.3 + 0.35 * h, 0.8, 0.03, 8000.0, 0.2), Part(Roll, 0.25 + 0.65 * h, 1.0, 0.08, 900.0, 0.0)],
        What::Collapse => vec![Part(Thud, 0.9, 0.8, 0.0, open, 0.5), Part(Crunch, 1.0, 0.7, 0.0, open, 0.4), Part(Crunch, 0.7, 0.55, 0.22, 7000.0, 0.3), Part(Rubble, 1.0, 0.62, 0.05, open, 0.15), Part(Rubble, 0.8, 0.85, 0.6, 9000.0, 0.15), Part(Earth, 0.5, 0.7, 0.3, open, 0.0), Part(Glass, 0.3, 0.95, 0.03, open, 0.1), Part(Roll, 0.4, 0.8, 0.1, 500.0, 0.0)],
        What::Splash => vec![Part(Thud, 0.7 * h, 1.2, 0.0, 900.0, 0.3), Part(Earth, 0.8 * h, 0.7, 0.0, open, 0.1), Part(Rush, 0.5 * h, 0.8, 0.0, 6000.0, 0.1)],
        What::Step => vec![Part(Thud, 0.42 * h, 1.5, 0.0, 2600.0, 0.12), Part(Crunch, 0.2 * h, 1.4, 0.0, 6000.0, 0.05)],
        What::Windows => vec![Part(Glass, 0.7, 1.0, 0.03, open, 0.2), Part(Glass, 0.5, 0.86, 0.14, 9000.0, 0.2)],
    }
}

/// How far an event presses the wind down (0..1).
fn press(what: What, h: f32) -> f32 {
    match what {
        What::Boom | What::Stack | What::Clap => 0.95,
        What::Launch | What::Charged | What::Smash => (0.5 + 0.3 * h).min(0.9),
        What::Collapse => 0.6,
        _ => 0.0,
    }
}

struct Voice {
    take: Take,
    /// Where it is (frames; under 0 it hasn't begun).
    at: f64,
    rate: f64,
    gain: [f32; 2],
    pole: f32,
    low: [[f32; 2]; 2],
    send: f32,
}

/// The wind against the events: steady, it has to leave them room.
const WIND_MIX: f32 = 0.18;
/// Two poles at 34 Hz.
const DEEP_POLE: f32 = 0.004_44;
const BLOCK: usize = 64;
const VOICES: usize = 48;

/// The open: a few far echoes, then a diffuse tail (eight delays feeding each other through a reflection that loses nothing).
struct Open {
    line: Vec<f32>,
    at: usize,
    taps: [f32; 5],
    nets: [Vec<f32>; 8],
    heads: [usize; 8],
    dull: [f32; 8],
}

const TAPS: [(f32, f32, f32, f32); 5] = [(0.21, 0.42, 0.22, -0.6), (0.47, 0.34, 0.15, 0.7), (0.83, 0.26, 0.1, -0.35), (1.31, 0.19, 0.07, 0.5), (2.05, 0.13, 0.05, -0.8)];
const NETS: [usize; 8] = [2029, 2411, 2903, 3391, 3907, 4483, 5101, 5791];

impl Open {
    fn new() -> Open {
        Open { line: vec![0.0; 1 << 17], at: 0, taps: [0.0; 5], nets: NETS.map(|n| vec![0.0; n]), heads: [0; 8], dull: [0.0; 8] }
    }

    /// Whatever was still on its way back, gone.
    fn hush(&mut self) {
        self.line.fill(0.0);
        self.nets.iter_mut().for_each(|n| n.fill(0.0));
        (self.taps, self.dull) = default();
    }

    fn run(&mut self, x: f32, amount: f32) -> [f32; 2] {
        let mask = self.line.len() - 1;
        self.line[self.at] = x;
        let mut out = [0.0f32; 2];
        for (low, &(late, loud, pole, side)) in self.taps.iter_mut().zip(&TAPS) {
            let y = self.line[(self.at + self.line.len() - (late * RATE as f32) as usize) & mask];
            *low += pole * (y - *low);
            out[0] += *low * loud * (1.0 - side).min(1.0);
            out[1] += *low * loud * (1.0 + side).min(1.0);
        }
        self.at = (self.at + 1) & mask;
        let mut y = [0.0f32; 8];
        let mut sum = 0.0;
        for k in 0..8 {
            let v = self.nets[k][self.heads[k]];
            self.dull[k] += 0.30 * (v - self.dull[k]);
            y[k] = self.dull[k] * 0.86;
            sum += y[k];
        }
        for k in 0..8 {
            self.nets[k][self.heads[k]] = x * 0.35 + y[k] - 0.25 * sum;
            self.heads[k] = (self.heads[k] + 1) % NETS[k];
            out[k & 1] += y[k] * 0.42;
        }
        out.map(|v| v * amount)
    }
}

/// The wind's filters and phases.
struct Wind {
    rng: Rng,
    brown: [Brown; 2],
    rumble: [Svf; 2],
    band: [Svf; 2],
    hiss: [Svf; 2],
    tone: [[Svf; 2]; 2],
    flap: [Svf; 2],
    roar: [Svf; 2],
    tear: [Svf; 2],
    fire: [Svf; 2],
    spark: [f32; 2],
    shred: [f32; 2],
    clock: f32,
    beat: f32,
    growl: [f32; 3],
    draw: [Svf; 2],
}

impl Wind {
    fn new() -> Wind {
        let two = [Svf::default(); 2];
        Wind { rng: Rng(0x1357_9bdf), brown: Default::default(), rumble: two, band: two, hiss: two, tone: [two; 2], flap: two, roar: two, tear: two, fire: two, spark: [0.0; 2], shred: [0.0; 2], clock: 0.0, beat: 0.0, growl: [0.0; 3], draw: two }
    }

    /// One frame of it, `c` eased already; `grown` how far the roar past the barrier has come back after the boom.
    fn run(&mut self, c: &Control, gust: [f32; 2], wander: f32, grown: f32) -> [f32; 2] {
        let v = c.fast.min(900.0);
        let g = c.wind;
        let past = c.past_mach;
        let near = c.near_mach;
        let r = &mut self.rng;
        self.beat = (self.beat + TAU * (2.6 + 0.055 * v.min(210.0)) / RATE as f32) % (TAU * 64.0);
        // The cape claps on every wave, no two alike.
        let clap = (self.beat.sin().max(0.0).powi(7) + 0.6 * (self.beat * 1.61 + 1.0).sin().max(0.0).powi(9)) * smooth(8.0, 45.0, v as f64) as f32 * (1.0 - 0.8 * past);
        let shared = r.white();
        let mut out = [0.0f32; 2];
        let howl = 1.0 + 1.1 * near;
        for k in 0..2 {
            let w = 0.5 * shared + 0.7 * r.white();
            let b = self.brown[k].next(w);
            let blow = gust[k];
            let (low, ..) = self.rumble[k].run(b, 58.0 + 0.24 * v.min(600.0), 1.2);
            let (_, mid, _) = self.band[k].run(w, (150.0 + 2.5 * v.min(380.0)) * (1.0 + 0.28 * wander + 0.1 * (blow - 1.0)), 0.95 - 0.35 * near);
            let (.., top) = self.hiss[k].run(w, 2500.0, 1.2);
            // A rod in a stream sings at a fifth of speed over width: his arms, the cape's edge.
            let sing = 0.2 * v.min(330.0) / 0.12 * (1.0 + 0.05 * wander);
            let (_, one, _) = self.tone[0][k].run(w, sing.max(40.0), 0.05);
            let (_, two, _) = self.tone[1][k].run(w, (sing * 2.7).max(90.0), 0.04);
            let (_, cloth, _) = self.flap[k].run(w, 380.0 + 260.0 * clap, 0.8);
            let still = 1.0 - past;
            let mut x = 0.34 * low * g * blow
                + 1.9 * mid * g * blow * howl * (0.16 + 0.84 * still)
                + 0.46 * top * g * g * blow * still
                + (0.050 * one + 0.032 * two) * g * (0.3 + 0.7 * wander.abs()) * still * howl
                + 2.1 * cloth * clap * (0.25 + 0.75 * g) * (1.0 - 0.6 * c.hover);
            if past > 0.001 {
                // Past the barrier: low, torn, lopsided (a jet's crackle leans one way).
                if r.next() < 0.0016 + 0.002 * c.rough {
                    self.shred[k] = 0.4 + 0.6 * r.next();
                }
                self.shred[k] *= 0.9982;
                let (deep, ..) = self.roar[k].run(b, 105.0 + 70.0 * c.rough, 0.9);
                let deep = 0.85 * deep * (0.7 + 0.45 * blow);
                let (_, rip, _) = self.tear[k].run(w, 640.0 + 420.0 * wander, 0.6);
                x += past * (0.18 + 0.82 * grown) * (0.62 * (deep + 0.45 * deep * deep) + 1.9 * rip * (0.22 + self.shred[k]) * (0.6 + 0.9 * c.rough));
            }
            if c.hot > 0.001 {
                if r.next() < 0.0011 {
                    self.spark[k] = r.next();
                }
                self.spark[k] *= 0.987;
                let (_, fire, _) = self.fire[k].run(w, 1100.0 + 900.0 * wander, 0.7);
                x += c.hot * (0.45 * fire * (0.35 + blow * 0.4) + 0.9 * self.spark[k] * w);
            }
            if c.hover > 0.001 {
                x += c.hover * (0.07 * low + 0.10 * mid) * (0.7 + 0.5 * blow);
            }
            out[k] = x * WIND_MIX;
        }
        if c.charge > 0.001 {
            // Drawing it in: a growl rising an octave and air going the wrong way.
            let hz = 34.0 * 2.0f32.powf(1.15 * c.charge);
            let mut growl = 0.0;
            for (k, p) in self.growl.iter_mut().enumerate() {
                *p = (*p + hz * [1.0, 1.013, 2.006][k] / RATE as f32).fract();
                growl += (2.0 * *p - 1.0) * [0.5, 0.5, 0.22][k];
            }
            let shake = 0.6 + 0.4 * (self.clock * TAU * (7.0 + 11.0 * c.charge)).sin();
            for k in 0..2 {
                let w = 0.6 * shared + 0.5 * r.white();
                let (low, ..) = self.draw[k].run(growl * shake + 0.35 * w, 130.0 + 900.0 * c.charge * c.charge, 0.8);
                out[k] += (0.10 + 0.30 * c.charge) * c.charge.min(0.25) * 4.0 * low;
            }
        }
        self.clock = (self.clock + 1.0 / RATE as f32) % 4096.0;
        out
    }
}

pub struct Mixer {
    bank: Arc<Bank>,
    bus: Arc<Bus>,
    want: Control,
    now: Control,
    voices: Vec<Voice>,
    wind: Wind,
    open: Open,
    rng: Rng,
    /// How far the wind is pressed down, and what the level meter reads.
    pressed: f32,
    meter: f32,
    under: [f32; 2],
    /// What lies under what a speaker can play, taken off (it only used up the room for the rest).
    deep: [[f32; 2]; 2],
    /// How far the roar has come back since he broke the barrier: at first he's left the sound behind him.
    grown: f32,
    /// Silent, and its echoes emptied.
    hushed: bool,
    time: f64,
    takes: usize,
    out: [[f32; 2]; BLOCK],
    pos: usize,
}

fn limit(x: f32) -> f32 {
    let over = (x.abs() - 0.62).max(0.0);
    if over > 0.0 { x.signum() * (0.62 + over / (1.0 + over / 0.34)) } else { x }
}

impl Mixer {
    fn new(bank: Arc<Bank>, bus: Arc<Bus>) -> Mixer {
        Mixer {
            bank,
            bus,
            want: Control::default(),
            now: Control::default(),
            voices: Vec::with_capacity(VOICES),
            wind: Wind::new(),
            open: Open::new(),
            rng: Rng(0x7f4a_7c15),
            pressed: 0.0,
            meter: 0.0,
            under: [0.0; 2],
            deep: [[0.0; 2]; 2],
            grown: 0.0,
            hushed: true,
            time: 0.0,
            takes: 0,
            out: [[0.0; 2]; BLOCK],
            pos: BLOCK * 2,
        }
    }

    fn start(&mut self, e: Event) {
        self.pressed = self.pressed.max(press(e.what, e.hard));
        self.takes = self.takes.wrapping_add(1);
        // (The whole event a little off in pitch, each layer a little off that.)
        let off = 1.0 + 0.045 * self.rng.white();
        for (n, Part(layer, gain, rate, late, top, send)) in parts(e.what, e.hard).into_iter().enumerate() {
            if gain <= 0.01 {
                continue;
            }
            let k = (self.takes * 7 + n * 3 + (self.rng.next() * 2.0) as usize) % TAKES;
            let side = 0.12 * self.rng.white();
            let flip = self.rng.next() < 0.5;
            let gain = [gain * (1.0 - side), gain * (1.0 + side)];
            let voice = Voice {
                take: self.bank.take(layer, k).clone(),
                at: -(late as f64) * RATE as f64,
                rate: (rate * off * (1.0 + 0.02 * self.rng.white())) as f64,
                gain: if flip { [-gain[0], -gain[1]] } else { gain },
                pole: 1.0 - (-TAU * top / RATE as f32).exp(),
                low: [[0.0; 2]; 2],
                send,
            };
            if self.voices.len() < VOICES {
                self.voices.push(voice);
            } else if let Some(old) = self.voices.iter_mut().max_by(|a, b| a.at.total_cmp(&b.at)) {
                *old = voice;
            }
        }
    }

    fn render(&mut self) {
        self.pos = 0;
        let mut told = None;
        if let Ok(mut next) = self.bus.next.try_lock() {
            self.want = next.control;
            told = Some((next.events, std::mem::take(&mut next.count)));
        }
        if let Some((events, n)) = told {
            for e in &events[..n] {
                self.start(*e);
            }
        }
        // The control eased, a block at a time: loudness in 40 ms, the rest as the air would.
        let step = BLOCK as f32 / RATE as f32;
        let ease = |a: &mut f32, b: f32, tau: f32| *a += (b - *a) * (1.0 - (-step / tau).exp());
        let (n, w) = (&mut self.now, &self.want);
        ease(&mut n.volume, w.volume, 0.05);
        ease(&mut n.air, w.air, 0.08);
        ease(&mut n.wind, w.wind, 0.09);
        ease(&mut n.fast, w.fast, 0.12);
        ease(&mut n.near_mach, w.near_mach, 0.06);
        ease(&mut n.past_mach, w.past_mach, 0.09);
        ease(&mut n.rough, w.rough, 0.1);
        ease(&mut n.hot, w.hot, 0.25);
        let tau = if w.charge > n.charge { 0.05 } else { 0.03 };
        ease(&mut n.charge, w.charge, tau);
        ease(&mut n.hover, w.hover, 0.4);
        ease(&mut n.echo, w.echo, 0.3);
        self.pressed *= (-step / 0.55).exp();
        let c = self.now;
        let tau = if c.past_mach > self.grown { 1.4 } else { 0.1 };
        self.grown += (c.past_mach - self.grown) * (1.0 - (-step / tau).exp());
        let grown = self.grown;
        if c.volume * c.air < 1e-4 && self.want.volume * self.want.air < 1e-4 {
            self.voices.clear();
            if !self.hushed {
                self.open.hush();
                self.hushed = true;
            }
            self.out = [[0.0; 2]; BLOCK];
            return;
        }
        self.hushed = false;
        let t = self.time;
        self.time += step as f64;
        let slow = |hz: f64, lane: u32| super::feel::noise(t * hz, lane) as f32;
        let rough = 0.35 + 0.65 * c.rough + 0.5 * c.near_mach;
        let gust: [f32; 2] = std::array::from_fn(|k| {
            let lane = 10 * k as u32;
            (1.0 + 0.34 * slow(0.55, 60) + 0.26 * slow(0.9, 61 + lane) + rough * (0.30 * slow(6.5, 62 + lane) + 0.22 * slow(13.0, 63 + lane))).max(0.12)
        });
        let wander = slow(0.7, 64) + 0.4 * slow(2.3, 65);
        let mut out = [[0.0f32; 2]; BLOCK];
        let mut send = [0.0f32; BLOCK];
        // (The hole an event lands in: down at once, back over half a second.)
        let hole = 1.0 - self.pressed;
        for f in &mut out {
            *f = self.wind.run(&c, gust, wander, grown).map(|v| v * hole);
        }
        self.voices.retain_mut(|v| {
            for (f, s) in out.iter_mut().zip(&mut send) {
                if v.at >= 0.0 {
                    let i = v.at as usize;
                    let Some((a, b)) = v.take.get(i).zip(v.take.get(i + 1)) else { return false };
                    let k = (v.at - i as f64) as f32;
                    for c in 0..2 {
                        let x = (a[c] + (b[c] - a[c]) * k) * v.gain[c];
                        v.low[0][c] += v.pole * (x - v.low[0][c]);
                        v.low[1][c] += v.pole * (v.low[0][c] - v.low[1][c]);
                        f[c] += v.low[1][c];
                    }
                    *s += (v.low[1][0] + v.low[1][1]) * 0.5 * v.send;
                }
                v.at += v.rate;
            }
            true
        });
        let mut peak = 0.0f32;
        let loud = c.volume * c.air;
        // Under water the treble goes, as every world sound's (`pitched_audio.rs`).
        let under = crate::pitched_audio::immersion();
        for (f, s) in out.iter_mut().zip(&send) {
            let back = self.open.run(*s, 0.18 + 0.82 * c.echo);
            for c in 0..2 {
                let mut x = f[c] + back[c];
                for d in &mut self.deep {
                    d[c] += DEEP_POLE * (x - d[c]);
                    x -= d[c];
                }
                if under > 0.0 {
                    self.under[c] += 0.13 * (x - self.under[c]);
                    x += under * (0.7 * self.under[c] - x);
                }
                // A slow squeeze, so a pile of blows stays one loud thing and not a clipped one.
                let level = x.abs();
                self.meter += (level - self.meter) * if level > self.meter { 0.006 } else { 0.000_11 };
                let x = x / (1.0 + 0.85 * (self.meter - 0.42).max(0.0));
                f[c] = limit(x * loud);
                peak = peak.max(f[c].abs());
            }
        }
        self.out = out;
        self.bus.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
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
        Some(self.out[i / 2][i % 2])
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

/// The stream in the game: the bank being made, then the one voice, for as long as he's on.
#[derive(Resource, Default)]
pub struct Roar {
    making: Option<Task<Bank>>,
    bank: Option<Arc<Bank>>,
    bus: Arc<Bus>,
    voice: Option<Entity>,
    /// Off: how much longer the voice has to fade (s).
    left: f32,
}

impl Roar {
    pub fn alive(&self) -> bool {
        self.voice.is_some()
    }

    /// The loudest it's been since last asked (`hero sound`).
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.bus.peak.swap(0, Ordering::Relaxed))
    }
}

pub(super) fn build(app: &mut App) {
    app.add_audio_source::<RoarStream>().init_resource::<Roar>();
}

/// How he sounds this frame.
fn control(hero: &Hero, volume: f32) -> Control {
    let f = &hero.flow;
    let flying = matches!(hero.state, State::Hover | State::Flight);
    let mach = if f.in_air() { f.mach } else { 0.0 };
    let charge = match hero.action {
        _ if hero.space.charging => 0.15 + 0.85 * hero.space.charge as f32,
        super::impact::Action::WindUp { held, .. } => 0.12 + 0.7 * super::controls::punch_charge(held as f64) as f32,
        super::impact::Action::Charge { t, .. } => 0.1 + 0.9 * (t / tune::THUNDERCLAP_HOLD_S.1 as f32).min(1.0),
        _ => 0.0,
    };
    let turning = smooth(2.0, 14.0, hero.aero.load);
    Control {
        volume,
        air: super::sound::air_share(f.air.pressure_pa),
        wind: (smooth(tune::WIND_LOG_Q.0, tune::WIND_LOG_Q.1, f.log_q()) * (1.0 + 0.35 * turning)) as f32,
        fast: f.speed as f32,
        near_mach: (smooth(0.72, 0.98, mach) * (1.0 - smooth(1.0, 1.05, mach))) as f32,
        past_mach: smooth(0.995, 1.12, mach) as f32,
        rough: (0.55 * turning + 0.14 * hero.stacks as f64 + 0.4 * hero.buffet).min(1.0) as f32,
        hot: smooth(1800.0, 5500.0, hero.heat_k) as f32,
        charge,
        hover: if flying { hero.feel.hanging as f32 } else { 0.0 },
        echo: hero.readout.height.map_or(0.0, |h| 1.0 / (1.0 + (h.max(0.0) / 420.0).powi(2))) as f32,
    }
}

/// After his move: what happened and how he flies, to the stream. (`sound.rs` plays the mod's files.)
pub(super) fn feed(
    mut commands: Commands,
    time: Res<Time<Real>>,
    settings: Res<SoundSettings>,
    mod_control: Res<ModControl>,
    mut hero: ResMut<Hero>,
    mut roar: ResMut<Roar>,
    mut streams: ResMut<Assets<RoarStream>>,
) {
    let roar = &mut *roar;
    let on = mod_control.hero && hero.placed;
    let events = hero.sound.events.take();
    let audible = on && !mod_control.unfocused && !mod_control.loading;
    if on && roar.bank.is_none() {
        let making = roar.making.get_or_insert_with(|| AsyncComputeTaskPool::get().spawn(async { Bank::make() }));
        if let Some(bank) = block_on(poll_once(making)) {
            info!("viltrumite: his sounds are made, {:.1} MB", bank.bytes() as f64 / 1e6);
            roar.bank = Some(Arc::new(bank));
            roar.making = None;
        }
    }
    if on && roar.voice.is_none() && let Some(bank) = &roar.bank {
        let stream = streams.add(RoarStream { bank: bank.clone(), bus: roar.bus.clone() });
        roar.voice = Some(commands.spawn((Name::new("Viltrumite sound"), AudioPlayer(stream), PlaybackSettings::ONCE)).id());
    }
    if roar.voice.is_none() {
        return;
    }
    let sent = if audible { control(&hero, settings.volume * tune::ROAR_VOLUME) } else { Control::default() };
    roar.bus.send(sent, if audible { events } else { Events::default() });
    roar.left = if on { 0.6 } else { roar.left - time.delta_secs() };
    if roar.left <= 0.0 && let Some(e) = roar.voice.take() {
        commands.entity(e).despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer() -> (Mixer, Arc<Bus>) {
        let bus = Arc::new(Bus::default());
        (Mixer::new(Arc::new(Bank::make()), bus.clone()), bus)
    }

    fn flying(ms: f32, mach: f64) -> Control {
        let q = 0.6 * (ms as f64).powi(2);
        Control {
            volume: 1.0,
            air: 1.0,
            wind: smooth(tune::WIND_LOG_Q.0, tune::WIND_LOG_Q.1, q.log10()) as f32,
            fast: ms,
            near_mach: (smooth(0.72, 0.98, mach) * (1.0 - smooth(1.0, 1.05, mach))) as f32,
            past_mach: smooth(0.995, 1.12, mach) as f32,
            rough: 0.2,
            echo: 1.0,
            ..default()
        }
    }

    fn run(m: &mut Mixer, secs: f32) -> Vec<f32> {
        m.take((secs * RATE as f32) as usize * 2).collect()
    }

    fn rms(s: &[f32]) -> f32 {
        (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt()
    }

    #[test]
    fn the_wind_grows_with_speed_and_is_silent_without_air() {
        let (mut m, bus) = mixer();
        let mut last = 0.0;
        for (speed, mach) in [(25.0, 0.07), (90.0, 0.26), (230.0, 0.68)] {
            bus.send(flying(speed, mach), Events::default());
            run(&mut m, 1.0);
            let now = rms(&run(&mut m, 2.0));
            assert!(now > 1.3 * last, "{speed} m/s: {now} after {last}");
            last = now;
        }
        assert!((0.05..0.35).contains(&last), "loud enough, not deafening: {last}");
        bus.send(Control { air: 0.0, ..flying(230.0, 0.68) }, Events::default());
        run(&mut m, 1.2);
        assert_eq!(rms(&run(&mut m, 0.5)), 0.0, "vacuum");
    }

    /// Whatever happens at once, it never clips and never goes wrong, and a boom stands well over the wind it lands in.
    #[test]
    fn a_boom_lands_in_a_hole_and_nothing_clips() {
        let (mut m, bus) = mixer();
        bus.send(flying(330.0, 0.97), Events::default());
        run(&mut m, 1.0);
        let before = rms(&run(&mut m, 0.5));
        let mut e = Events::default();
        e.tell(What::Boom, 1.0);
        bus.send(flying(360.0, 1.06), e);
        let boom = run(&mut m, 0.4);
        assert!(rms(&boom) > 1.8 * before, "{} over {before}", rms(&boom));
        for _ in 0..6 {
            let mut all = Events::default();
            for w in [What::Boom, What::Stack, What::Smash, What::Clap, What::Collapse, What::Charged, What::Launch, What::Windows] {
                all.tell(w, 2.5);
            }
            bus.send(flying(500.0, 1.5), all);
            let s = run(&mut m, 0.2);
            assert!(s.iter().all(|v| v.is_finite() && v.abs() < 0.97), "{}", s.iter().fold(0.0f32, |a, v| a.max(v.abs())));
        }
        assert!(m.voices.len() <= VOICES);
    }

    /// The echoes and the tail die away: an impact on still ground leaves silence.
    #[test]
    fn it_all_dies_away() {
        let (mut m, bus) = mixer();
        let mut e = Events::default();
        e.tell(What::Smash, 1.0);
        bus.send(Control { volume: 1.0, air: 1.0, echo: 1.0, ..default() }, e);
        let loud = rms(&run(&mut m, 0.5));
        run(&mut m, 12.0);
        let left = rms(&run(&mut m, 0.5));
        assert!(loud > 0.08 && left < 0.002, "{loud}, then {left}");
    }

    /// For the ears and a spectrogram: a flight through the barrier with everything in it, as raw stereo floats at 48 kHz.
    /// `SE_HERO_MIX_F32=FILE cargo test .. the_mix_for_the_ears -- --ignored`
    #[test]
    #[ignore]
    fn the_mix_for_the_ears() {
        let Ok(path) = std::env::var("SE_HERO_MIX_F32") else { return };
        let (mut m, bus) = mixer();
        let mut out = Vec::new();
        let mut at = |m: &mut Mixer, c: Control, what: Option<(What, f64)>, secs: f32| {
            let mut e = Events::default();
            if let Some((w, h)) = what {
                e.tell(w, h);
            }
            bus.send(c, e);
            out.extend(run(m, secs).into_iter().flat_map(f32::to_le_bytes));
        };
        // 0 s hovering, 2 s a charge, 3.5 s the launch, climbing to the barrier at 7 s, past it to 10 s, a stack, back under at 13 s.
        at(&mut m, Control { hover: 1.0, ..flying(1.0, 0.0) }, None, 2.0);
        for k in 0..30 {
            at(&mut m, Control { charge: k as f32 / 30.0, ..flying(0.5, 0.0) }, None, 0.05);
        }
        at(&mut m, flying(60.0, 0.18), Some((What::Launch, 1.0)), 0.1);
        for k in 0..68 {
            let v = 60.0 + 275.0 * k as f32 / 68.0;
            at(&mut m, flying(v, v as f64 / 340.0), None, 0.05);
        }
        at(&mut m, flying(350.0, 1.03), Some((What::Boom, 1.0)), 3.0);
        at(&mut m, Control { rough: 0.6, ..flying(520.0, 1.55) }, Some((What::Stack, 1.0)), 3.0);
        at(&mut m, flying(280.0, 0.82), Some((What::Slow, 1.0)), 2.0);
        // On the ground: each blow by itself, from 15 s, 3 s each.
        let still = Control { volume: 1.0, air: 1.0, echo: 1.0, ..default() };
        for (w, h) in [(What::Swing, 1.0), (What::Punch, 1.0), (What::PunchWall, 1.0), (What::Charged, 1.0), (What::Smash, 1.0), (What::Smash, 2.4), (What::Clap, 0.0), (What::Clap, 1.0), (What::Collapse, 1.0), (What::Windows, 1.0), (What::Step, 1.0)] {
            at(&mut m, still, Some((w, h)), 3.0);
        }
        std::fs::write(path, out).unwrap();
    }
}
