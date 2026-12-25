//! His one-shot sounds, made rather than recorded: each is built once on a worker from what makes the real one (a pressure wave, a body of
//! air, torn turbulence, stones ringing as they land), in layers `roar.rs` mixes by what happened, several takes of each so nothing repeats.
//!
//! - **A boom** is an N: the pressure jumps, falls through zero and jumps back, two cracks a few hundredths apart. Then the body (a deep
//!   pitch falling), and the roll: the same boom coming back from everywhere at once, treble gone first.
//! - **An impact** is a thud under the hearing's floor, the crunch of what breaks (hundreds of short grains), slabs cracking, then stones
//!   coming down one by one, each a small damped bell, and the hiss of earth.
//! - **Air** thrown by a fist, a clap or a launch is noise through a band that sweeps as it goes past.
//!
//! Everything is stereo at `RATE`, its peak at 0.9; how loud each plays is `roar.rs`'s.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

pub const RATE: usize = 48_000;
const DT: f32 = 1.0 / RATE as f32;

pub type Take = Arc<[[f32; 2]]>;

/// The layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// The N wave's two cracks.
    Crack,
    /// A boom's deep body.
    Body,
    /// The roll that comes back.
    Roll,
    /// Air torn open.
    Tear,
    /// The weight of an impact.
    Thud,
    /// Ground breaking.
    Crunch,
    /// Slabs and stones landing.
    Rubble,
    /// Earth and dust coming down.
    Earth,
    /// A fist going through the air.
    Swing,
    /// A fist landing.
    Smack,
    /// Two hands meeting harder than sound.
    Clap,
    /// A rush of air past and away.
    Rush,
    /// Windows going.
    Glass,
}

/// Every layer, in `Layer`'s order.
const LAYERS: [Layer; 13] = [
    Layer::Crack,
    Layer::Body,
    Layer::Roll,
    Layer::Tear,
    Layer::Thud,
    Layer::Crunch,
    Layer::Rubble,
    Layer::Earth,
    Layer::Swing,
    Layer::Smack,
    Layer::Clap,
    Layer::Rush,
    Layer::Glass,
];
/// Takes of each.
pub const TAKES: usize = 4;

/// The sounds, made.
pub struct Bank {
    takes: Vec<[Take; TAKES]>,
}

impl Bank {
    pub fn make() -> Bank {
        let takes = LAYERS.map(|l| std::array::from_fn(|k| make(l, k as u32))).into();
        Bank { takes }
    }

    pub fn take(&self, layer: Layer, k: usize) -> &Take {
        &self.takes[layer as usize][k % TAKES]
    }

    pub fn bytes(&self) -> usize {
        self.takes.iter().flatten().map(|t| std::mem::size_of_val(&**t)).sum()
    }
}

/// White noise, and numbers in a range.
#[derive(Clone, Copy)]
pub struct Rng(pub u32);

impl Rng {
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }

    pub fn white(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }

    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }

    /// Evenly over the octaves from `a` to `b`.
    fn pitch(&mut self, a: f32, b: f32) -> f32 {
        a * (b / a).powf(self.next())
    }
}

/// A two-pole filter (topology-preserving), its cutoff free to move every sample.
#[derive(Clone, Copy, Default)]
pub struct Svf {
    a: f32,
    b: f32,
}

impl Svf {
    /// (low, band, high) at `hz`, `damp` 1.4 flat, less rings.
    pub fn run(&mut self, x: f32, hz: f32, damp: f32) -> (f32, f32, f32) {
        let g = (PI * (hz * DT).clamp(1e-5, 0.45)).tan();
        let k = 1.0 / (1.0 + g * (g + damp));
        let v3 = x - self.b;
        let band = k * self.a + g * k * v3;
        let low = self.b + g * band;
        self.a = 2.0 * band - self.a;
        self.b = 2.0 * low - self.b;
        (low, band, x - damp * band - low)
    }
}

/// Noise that falls 6 dB an octave: rumble.
#[derive(Clone, Copy, Default)]
pub struct Brown(f32);

impl Brown {
    pub fn next(&mut self, white: f32) -> f32 {
        self.0 = self.0 * 0.9965 + white * 0.085;
        self.0
    }
}

fn decay(t: f32, tau: f32) -> f32 {
    if t < 0.0 { 0.0 } else { (-t / tau).exp() }
}

/// In over `rise`, then dying with `tau`.
fn blow(t: f32, rise: f32, tau: f32) -> f32 {
    if t < 0.0 { 0.0 } else { (t / rise).min(1.0) * (-(t - rise).max(0.0) / tau).exp() }
}

fn frames(secs: f32) -> usize {
    (secs * RATE as f32) as usize
}

fn render(secs: f32, mut f: impl FnMut(f32) -> [f32; 2]) -> Vec<[f32; 2]> {
    (0..frames(secs)).map(|i| f(i as f32 * DT)).collect()
}

/// Its mean gone, its ends eased, its peak at 0.9.
fn finish(mut s: Vec<[f32; 2]>) -> Take {
    let mut low = [0.0f32; 2];
    let fade = (s.len() / 8).min(frames(0.25)).max(1);
    let n = s.len();
    let mut peak = 1e-6f32;
    for (i, f) in s.iter_mut().enumerate() {
        for c in 0..2 {
            // (A high pass at about 14 Hz: a speaker's cone can't hold a pressure.)
            low[c] += (f[c] - low[c]) * 0.0018;
            f[c] = (f[c] - low[c]) * ((n - i) as f32 / fade as f32).min(1.0);
            peak = peak.max(f[c].abs());
        }
    }
    for f in &mut s {
        *f = f.map(|v| v * 0.9 / peak);
    }
    s.into()
}

fn make(layer: Layer, k: u32) -> Take {
    let mut r = Rng(0x2545_f491 ^ (layer as u32 + 1).wrapping_mul(0x9e37_79b9) ^ (k + 1).wrapping_mul(0x85eb_ca6b));
    for _ in 0..8 {
        r.next();
    }
    finish(match layer {
        Layer::Crack => crack(&mut r),
        Layer::Body => body(&mut r),
        Layer::Roll => roll(&mut r),
        Layer::Tear => tear(&mut r),
        Layer::Thud => thud(&mut r),
        Layer::Crunch => crunch(&mut r),
        Layer::Rubble => rubble(&mut r),
        Layer::Earth => earth(&mut r),
        Layer::Swing => swing(&mut r),
        Layer::Smack => smack(&mut r),
        Layer::Clap => clap(&mut r),
        Layer::Rush => rush(&mut r),
        Layer::Glass => glass(&mut r),
    })
}

/// The N itself: up at once, down through zero over `long`, back at once.
fn n_wave(t: f32, long: f32) -> f32 {
    if t < 0.0 || t > long + 0.0006 {
        return 0.0;
    }
    let ramp = 1.0 - 2.0 * t / long;
    let edge = (t / 0.000_12).min(1.0) * (1.0 - ((t - long) / 0.0006).clamp(0.0, 1.0));
    ramp * edge
}

fn crack(r: &mut Rng) -> Vec<[f32; 2]> {
    let long = r.range(0.034, 0.052);
    let (mut hiss, mut mid, mut bounce) = ([Svf::default(); 2], [Svf::default(); 2], [Svf::default(); 2]);
    let late = r.range(0.008, 0.013);
    render(0.7, |t| {
        let shared = r.white();
        std::array::from_fn(|c| {
            let w = 0.55 * shared + 0.45 * r.white();
            let snap = decay(t, 0.0028) + 0.85 * decay(t - long, 0.0036);
            let ring = decay(t, 0.021) + 0.9 * decay(t - long, 0.03);
            let high = hiss[c].run(w, 2600.0, 0.9).2 * snap * 1.5;
            let (_, band, _) = mid[c].run(w, 950.0 * (0.5 + 0.9 * decay(t, 0.03)), 0.8);
            let n = n_wave(t, long) * 1.15 + band * ring * 1.9 + high;
            // The ground gives it back a moment later, duller.
            let (dull, ..) = bounce[c].run(n_wave(t - late * (1.0 + 0.22 * c as f32), long) + 0.5 * w * decay(t - late, 0.016), 1300.0, 1.2);
            (2.6 * (n + 0.55 * dull)).tanh()
        })
    })
}

fn body(r: &mut Rng) -> Vec<[f32; 2]> {
    let (floor, top) = (r.range(29.0, 34.0), r.range(95.0, 125.0));
    let mut phase = 0.0f32;
    let mut brown = [Brown::default(); 2];
    let mut low = [Svf::default(); 2];
    render(2.2, |t| {
        phase += TAU * (floor + top * decay(t, 0.055) + 26.0 * decay(t, 0.3)) * DT;
        let sub = (2.4 * phase.sin() * blow(t, 0.003, 0.42)).tanh();
        let shared = r.white();
        std::array::from_fn(|c| {
            let b = brown[c].next(0.7 * shared + 0.5 * r.white());
            let (air, ..) = low[c].run(b, 85.0 + 1500.0 * decay(t, 0.05) + 260.0 * decay(t, 0.4), 1.1);
            (1.5 * sub + 3.2 * air * blow(t, 0.002, 0.34)).tanh()
        })
    })
}

fn roll(r: &mut Rng) -> Vec<[f32; 2]> {
    // The boom again and again, from further off each time.
    let mut at = 0.03;
    let mut swells: Vec<(f32, f32, f32, f32, f32)> = Vec::new();
    while at < 6.0 {
        swells.push((at, r.range(0.5, 1.0) * (-at / 2.1).exp(), r.range(0.03, 0.09) * (1.0 + at), r.range(0.22, 0.55) * (1.0 + 0.45 * at), r.range(-0.7, 0.7)));
        at += r.range(0.13, 0.5) * (1.0 + 0.3 * at);
    }
    let mut brown = [Brown::default(); 2];
    let mut low = [[Svf::default(); 2]; 2];
    render(8.0, |t| {
        let mut level = [0.0f32; 2];
        for &(at, loud, rise, tau, side) in &swells {
            let v = loud * blow(t - at, rise, tau);
            level[0] += v * (1.0 - side).min(1.0);
            level[1] += v * (1.0 + side).min(1.0);
        }
        let hz = 62.0 + 520.0 * decay(t, 0.7) + 120.0 * decay(t, 3.0);
        let shared = r.white();
        std::array::from_fn(|c| {
            let b = brown[c].next(0.45 * shared + 0.8 * r.white());
            let (x, ..) = low[c][0].run(b, hz, 1.1);
            let (x, ..) = low[c][1].run(x, hz * 1.7, 1.3);
            (2.6 * x * level[c]).tanh()
        })
    })
}

fn tear(r: &mut Rng) -> Vec<[f32; 2]> {
    let (from, to) = (r.range(5200.0, 7800.0), r.range(300.0, 480.0));
    let (mut a, mut b) = ([Svf::default(); 2], [Svf::default(); 2]);
    let mut rip = [0.0f32; 2];
    render(1.6, |t| {
        let hz = to + (from - to) * decay(t, 0.16);
        let shared = r.white();
        let level = blow(t, 0.004, 0.3);
        std::array::from_fn(|c| {
            // Ripped, not blown: the noise comes in shreds.
            if r.next() < 0.004 + 0.02 * decay(t, 0.25) {
                rip[c] = r.range(0.5, 1.0);
            }
            rip[c] *= 0.9965;
            let w = 0.35 * shared + 0.75 * r.white();
            let (_, x, _) = a[c].run(w, hz * (1.0 + 0.12 * c as f32), 0.55);
            let (_, y, _) = b[c].run(w, hz * 0.37, 0.8);
            (2.2 * (x + 0.7 * y) * (0.25 + 1.1 * rip[c]) * level).tanh()
        })
    })
}

fn thud(r: &mut Rng) -> Vec<[f32; 2]> {
    let (floor, top) = (r.range(25.0, 31.0), r.range(60.0, 84.0));
    let mut phase = 0.0f32;
    let mut brown = [Brown::default(); 2];
    let mut low = [Svf::default(); 2];
    render(1.7, |t| {
        phase += TAU * (floor + top * decay(t, 0.036)) * DT;
        let sub = (3.0 * phase.sin() * blow(t, 0.0015, 0.3)).tanh();
        let shared = r.white();
        std::array::from_fn(|c| {
            let b = brown[c].next(0.8 * shared + 0.4 * r.white());
            let (x, ..) = low[c].run(b, 120.0 + 900.0 * decay(t, 0.02), 1.0);
            (1.4 * sub + 3.4 * x * blow(t, 0.001, 0.12)).tanh()
        })
    })
}

/// Something hard and small rings at `hz` for a moment: added to `s` from `at`, `loud`, to one `side`.
#[allow(clippy::too_many_arguments)]
fn stone(s: &mut [[f32; 2]], r: &mut Rng, at: f32, hz: f32, loud: f32, side: f32, long: f32, tick: f32) {
    let start = frames(at);
    let modes = [(1.0, 1.0), (r.range(1.5, 1.68), 0.55), (r.range(2.2, 2.7), 0.35), (r.range(3.3, 4.2), 0.16)];
    let phase: [f32; 4] = std::array::from_fn(|_| r.range(0.0, TAU));
    let gain = [(1.0 - side).min(1.0) * loud, (1.0 + side).min(1.0) * loud];
    for i in 0..frames(long * 6.0) {
        let Some(f) = s.get_mut(start + i) else { break };
        let t = i as f32 * DT;
        let mut x = tick * r.white() * decay(t, 0.0016);
        for (k, &(ratio, much)) in modes.iter().enumerate() {
            x += much * (TAU * hz * ratio * t + phase[k]).sin() * decay(t, long / (0.6 + 0.4 * ratio));
        }
        x *= (t / 0.0004).min(1.0);
        f[0] += x * gain[0];
        f[1] += x * gain[1];
    }
}

fn crunch(r: &mut Rng) -> Vec<[f32; 2]> {
    let mut s = vec![[0.0f32; 2]; frames(1.3)];
    // Hundreds of grains, thick at once, thinning out: earth and stone giving way.
    for _ in 0..340 {
        let at = -0.16 * (1.0 - r.next() * 0.995).ln();
        if at > 1.0 {
            continue;
        }
        let (hz, long, side) = (r.pitch(170.0, 3400.0), r.range(0.003, 0.016), r.range(-0.8, 0.8));
        let loud = r.range(0.25, 1.0).powi(2) * decay(at, 0.24);
        let mut f = Svf::default();
        let start = frames(at);
        for i in 0..frames(long * 5.0) {
            let Some(o) = s.get_mut(start + i) else { break };
            let t = i as f32 * DT;
            let (_, x, _) = f.run(r.white(), hz, 0.5);
            let x = x * loud * blow(t, 0.0006, long);
            o[0] += x * (1.0 - side).min(1.0);
            o[1] += x * (1.0 + side).min(1.0);
        }
    }
    // A few slabs let go with a crack.
    for _ in 0..5 {
        let (at, hz, side) = (r.range(0.0, 0.16), r.pitch(85.0, 260.0), r.range(-0.5, 0.5));
        stone(&mut s, r, at, hz, 0.9, side, 0.045, 1.6);
    }
    s.iter().map(|f| f.map(|v| (1.5 * v).tanh())).collect()
}

fn rubble(r: &mut Rng) -> Vec<[f32; 2]> {
    let mut s = vec![[0.0f32; 2]; frames(4.6)];
    // Big ones first and few, small ones after and many.
    for _ in 0..150 {
        let at = 0.12 + 3.6 * r.next().powf(1.7);
        let small = (at / 3.0).min(1.0);
        let hz = r.pitch(150.0 + 260.0 * small, 900.0 + 2300.0 * small);
        let loud = r.range(0.12, 1.0).powi(2) * (0.35 + 0.65 * decay(at, 1.1)) * (420.0 / hz).powf(0.45);
        let (side, long) = (r.range(-0.95, 0.95), r.range(0.006, 0.024));
        stone(&mut s, r, at, hz, loud, side, long, 0.8);
        // It bounces.
        let mut gap = r.range(0.05, 0.16);
        let mut again = (at + gap, loud * 0.5);
        while again.1 > 0.02 && again.0 < 4.3 {
            let hz = hz * r.range(0.96, 1.05);
            stone(&mut s, r, again.0, hz, again.1, side, long * 0.8, 0.8);
            gap *= 0.62;
            again = (again.0 + gap.max(0.018), again.1 * 0.45);
        }
    }
    s.iter().map(|f| f.map(|v| (1.3 * v).tanh())).collect()
}

fn earth(r: &mut Rng) -> Vec<[f32; 2]> {
    let mut f = [[Svf::default(); 2]; 2];
    let mut grain = [0.0f32; 2];
    render(3.4, |t| {
        let level = blow(t, 0.05, 0.5) + 0.42 * blow(t - 0.5, 0.35, 0.7);
        std::array::from_fn(|c| {
            if r.next() < 0.011 {
                grain[c] = r.range(0.3, 1.0);
            }
            grain[c] *= 0.985;
            let (_, _, x) = f[c][0].run(r.white(), 900.0, 1.2);
            let (x, ..) = f[c][1].run(x, 5200.0 * (0.35 + 0.65 * decay(t, 0.6)), 1.2);
            x * (0.4 + 1.3 * grain[c]) * level
        })
    })
}

/// Noise in a band that swells and sweeps as it goes past: `peak` s in, from `hz.0` up to `hz.1` and down to `hz.2`.
fn sweep(r: &mut Rng, secs: f32, peak: f32, hz: (f32, f32, f32), sharp: f32) -> Vec<[f32; 2]> {
    let mut f = [[Svf::default(); 2]; 2];
    render(secs, |t| {
        let up = (t / peak).min(1.0);
        let on = ((t - peak) / (secs - peak)).clamp(0.0, 1.0);
        let level = up.powf(sharp) * (1.0 - on).powf(1.8) * decay(t - peak, 0.5 * (secs - peak)).min(1.0);
        let level = if t < peak { up.powf(sharp) } else { level };
        let centre = if t < peak { hz.0 + (hz.1 - hz.0) * up * up } else { hz.2 + (hz.1 - hz.2) * (1.0 - on).powi(3) };
        let shared = r.white();
        std::array::from_fn(|c| {
            // (It crosses from one side to the other a little.)
            let side = 1.0 + 0.35 * (2.0 * t / secs - 1.0) * (c as f32 * 2.0 - 1.0);
            let w = 0.6 * shared + 0.5 * r.white();
            let (_, a, _) = f[c][0].run(w, centre, 0.6);
            let (_, b, _) = f[c][1].run(w, centre * 2.3, 0.9);
            (a + 0.45 * b) * level * side
        })
    })
}

fn swing(r: &mut Rng) -> Vec<[f32; 2]> {
    let (secs, top) = (r.range(0.26, 0.34), r.range(1000.0, 1500.0));
    sweep(r, secs, 0.42 * secs, (240.0, top, 320.0), 2.2)
}

fn rush(r: &mut Rng) -> Vec<[f32; 2]> {
    let top = r.range(1500.0, 2200.0);
    let mut s = sweep(r, 2.1, 0.07, (300.0, top, 150.0), 1.4);
    let mut brown = [Brown::default(); 2];
    let mut low = [Svf::default(); 2];
    for (i, f) in s.iter_mut().enumerate() {
        let t = i as f32 * DT;
        for c in 0..2 {
            let (x, ..) = low[c].run(brown[c].next(r.white()), 140.0 + 300.0 * decay(t, 0.3), 1.1);
            f[c] = (1.6 * (f[c] + 1.5 * x * blow(t, 0.02, 0.55))).tanh();
        }
    }
    s
}

fn smack(r: &mut Rng) -> Vec<[f32; 2]> {
    let (floor, top) = (r.range(48.0, 62.0), r.range(120.0, 170.0));
    let mut phase = 0.0f32;
    let mut f = [[Svf::default(); 2]; 2];
    render(0.55, |t| {
        phase += TAU * (floor + top * decay(t, 0.018)) * DT;
        let thump = (2.8 * phase.sin() * blow(t, 0.0008, 0.085)).tanh();
        let shared = r.white();
        std::array::from_fn(|c| {
            let w = 0.7 * shared + 0.4 * r.white();
            let (_, flesh, _) = f[c][0].run(w, 520.0 + 900.0 * decay(t, 0.008), 0.7);
            let (.., snap) = f[c][1].run(w, 2400.0, 1.0);
            (1.5 * thump + 2.4 * flesh * blow(t, 0.0005, 0.026) + 1.1 * snap * decay(t, 0.0035)).tanh()
        })
    })
}

fn clap(r: &mut Rng) -> Vec<[f32; 2]> {
    let long = r.range(0.018, 0.026);
    let mut f = [[Svf::default(); 2]; 3];
    render(1.9, |t| {
        let shared = r.white();
        std::array::from_fn(|c| {
            let w = 0.6 * shared + 0.5 * r.white();
            let (.., high) = f[0][c].run(w, 1800.0, 0.9);
            let (_, mid, _) = f[1][c].run(w, 380.0 + 1500.0 * decay(t, 0.02), 0.6);
            let (_, blast, _) = f[2][c].run(w, 120.0 + 900.0 * decay(t, 0.22), 0.9);
            let x = 1.4 * n_wave(t, long) + 1.3 * high * decay(t, 0.006) + 2.6 * mid * blow(t, 0.0004, 0.04) + 1.5 * blast * blow(t, 0.02, 0.4);
            (2.3 * x).tanh()
        })
    })
}

fn glass(r: &mut Rng) -> Vec<[f32; 2]> {
    let mut s = vec![[0.0f32; 2]; frames(3.2)];
    for _ in 0..260 {
        let at = 2.5 * r.next().powf(2.4);
        let hz = r.pitch(1700.0, 9500.0);
        let loud = r.range(0.1, 1.0).powi(2) * (0.25 + 0.75 * decay(at, 0.5)) * (2600.0 / hz).powf(0.3);
        let (side, long) = (r.range(-0.95, 0.95), r.range(0.006, 0.045));
        stone(&mut s, r, at, hz, loud, side, long, 0.5);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each sound is finite, at its peak, starts at once (or swells), dies away, and differs from its other takes; its weight lies where
    /// it should: a body and a thud low, glass high.
    #[test]
    fn every_layer_is_a_sound() {
        let bank = Bank::make();
        println!("{:.1} MB of takes", bank.bytes() as f32 / 1e6);
        for layer in LAYERS {
            for k in 0..TAKES {
                let s = bank.take(layer, k);
                let peak = s.iter().flatten().fold(0.0f32, |a, v| a.max(v.abs()));
                assert!(s.iter().flatten().all(|v| v.is_finite()), "{layer:?}");
                assert!((peak - 0.9).abs() < 1e-3, "{layer:?} peak {peak}");
                let power = |a: usize, b: usize| s[a..b].iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / (b - a) as f32;
                let n = s.len();
                assert!(power(0, n / 2) > 6.0 * power(n - n / 10, n), "{layer:?} doesn't die away");
            }
            assert!(bank.take(layer, 0) != bank.take(layer, 1), "{layer:?}: two takes alike");
        }
        // How often it crosses zero says how high it lies (Hz).
        let height = |l: Layer| {
            let s = bank.take(l, 0);
            let n = s.len().min(RATE / 2);
            (1..n).filter(|&i| s[i][0] * s[i - 1][0] < 0.0).count() as f32 / 2.0 / (n as f32 * DT)
        };
        assert!(height(Layer::Body) < 200.0 && height(Layer::Thud) < 200.0, "{} {}", height(Layer::Body), height(Layer::Thud));
        assert!(height(Layer::Glass) > 1500.0, "{}", height(Layer::Glass));
    }
}
