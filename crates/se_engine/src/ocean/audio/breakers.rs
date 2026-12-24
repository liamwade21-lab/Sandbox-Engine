//! Radiation from plunging breakers. Sum power along each front before
//! mixing it. A dozen neighbouring cells do not make a dozen full volume
//! splash voices. See Phillips (1985), Loewen & Melville (1994).
use super::{DT, Fluid, Pole, lowpass, pan};

// Keep a small set of travel times in the scene snapshot. Interpolating
// adjacent bins preserves power and mean travel time as a crest approaches.
const TAPS: [usize; 10] = [0, 9, 20, 37, 61, 96, 148, 223, 334, 501];

#[derive(Clone, Copy, Default)]
struct Energy {
    power: f32,
    radius: f32,
    bearing: [f32; 3],
}

impl Energy {
    fn add(&mut self, other: Self, scale: f32) {
        self.power += other.power * scale;
        self.radius += other.radius * scale;
        for i in 0..3 { self.bearing[i] += other.bearing[i] * scale; }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Front([Energy; TAPS.len()]);

impl Front {
    pub fn add(&mut self, delay_s: f32, power: f32, drop: f32, direction: [f32; 3]) {
        if power < 1e-9 { return; }
        let t = (delay_s / DT).clamp(0., TAPS[9] as f32);
        let j = TAPS[1..].partition_point(|&v| (v as f32) < t);
        let f = (t - TAPS[j] as f32) / (TAPS[j + 1] - TAPS[j]) as f32;
        let cell = Energy { power, radius: power * drop, bearing: direction.map(|x| x * power) };
        self.0[j].add(cell, 1.0 - f);
        self.0[j + 1].add(cell, f);
    }

    pub fn intensity(self) -> f32 {
        self.0.iter().map(|e| e.power).sum::<f32>().sqrt()
    }
}

pub(super) struct Breakers {
    history: Box<[Energy]>,
    cursor: usize,
    power: Pole,
    bed: Pole,
    side: Pole,
    drop: Pole,
}

impl Default for Breakers {
    fn default() -> Self {
        Self {
            history: vec![Energy::default(); 512].into_boxed_slice(),
            cursor: 0, power: Pole::default(), bed: Pole::default(),
            side: Pole::default(), drop: Pole(0.6),
        }
    }
}

impl Breakers {
    pub(super) fn reset(&mut self) {
        self.history.fill(Energy::default());
        self.power.0 = 0.0;
        self.bed.0 = 0.0;
        self.side.0 = 0.0;
        self.drop.0 = 0.6;
    }

    pub(super) fn receive(&mut self, front: Front, right: [f64; 3], fluid: Fluid, wet: f32) -> Return {
        for (e, lag) in front.0.into_iter().zip(TAPS) {
            if e.power > 0.0 { self.history[(self.cursor + lag) & 511].add(e, 1.0); }
        }
        let heard = std::mem::take(&mut self.history[self.cursor]);
        self.cursor = (self.cursor + 1) & 511;
        let p = heard.power;
        let level = (p / (0.45 + p)).sqrt();
        if p > 1e-7 {
            let side = (0..3).map(|i| heard.bearing[i] * right[i] as f32).sum::<f32>() / p;
            self.side.step(side, 0.13);
            self.drop.step(heard.radius / p, 0.038);
        }
        // The heavy sound of the aerated water trails the first spray
        // and dies more slowly. This is a broadband cloud, not a tone.
        let curl = self.power.step(level, if level > self.power.0 { 0.13 } else { 0.021 });
        let bed = self.bed.step(curl, if curl > self.bed.0 { 0.027 } else { 0.0058 });
        if bed + curl < 1e-6 { return Return::default(); }
        let band = fluid.bubble_hz(0.029 * self.drop.0.clamp(0.13, 3.0).powf(0.71)).clamp(39.0, 470.0);
        // A narrower band accepts proportionately less white noise.
        let gains = pan(self.side.0 * (0.97 - 0.5 * wet));
        Return {
            low: lowpass(0.31 * band),
            high: lowpass(1.8 * band),
            cloud: gains.map(|x| x * (bed + 0.47 * (curl - bed).max(0.)) * (118.0 / band).sqrt()),
            spray: gains.map(|x| x * curl * (0.43 + 0.54 * (curl - bed).max(0.))),
        }
    }
}

#[derive(Default)]
pub(super) struct Return {
    low: f32,
    high: f32,
    cloud: [f32; 2],
    pub(super) spray: [f32; 2],
}

#[derive(Default, Clone, Copy)]
pub(super) struct Cloud([Pole; 3]);

impl Cloud {
    pub(super) fn step(&mut self, input: f32, ret: &Return, ch: usize) -> f32 {
        let white = self.0[0].step(input, ret.high);
        let signal = self.0[1].step(white, ret.high);
        let mid = signal - self.0[2].step(signal, ret.low);
        2.55 * mid * ret.cloud[ch]
    }
}
