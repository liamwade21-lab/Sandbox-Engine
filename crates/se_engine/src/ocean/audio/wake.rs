//! A fast pass excites many fixed points in the water. Schedule their
//! first direct arrivals in acoustic time. They share a stereo noise field
//! instead of displacing gunshots or splashes from the impact voice pool.

use super::{DT, Pole, pan};

#[derive(Clone, Copy, Default)]
pub struct Arrival {
    bearing: [f32; 3],
    brightness: f32,
    duration: f32,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Arrival {
    // r is source minus listener at emission. Solve |r - v t| = c t for
    // the earliest future crossing. A supersonic listener moving away
    // from a packet may never hear it. No singularity at Mach one.
    pub fn first(
        offset: [f64; 3], listener: [f64; 3], source: [f64; 3], c: f64,
        age: f64, duration: f64,
    ) -> Option<(f32, f32, Self)> {
        let r = std::array::from_fn(|i| offset[i] + listener[i] * age);
        let rr = dot(r, r);
        let rv = dot(r, listener);
        let a = dot(listener, listener) - c * c;
        let discriminant = rv * rv - a * rr;
        if discriminant < 0.0 { return None; }
        let root = discriminant.sqrt();
        let t = if rr < 1e-10 { 0.0 }
            else if rv >= 0.0 && rv + root > 0.0 { rr / (rv + root) }
            else if a < 0.0 { (rv - root) / a }
            else { return None };
        if !t.is_finite() || t > 5.0 { return None; }
        let distance = c * t;
        let ray = std::array::from_fn(|i| (r[i] - listener[i] * t) / distance.max(0.001));
        // The moving excitation sweeps past stationary patches. Use the
        // magnitude of the Doppler ratio for colour, including reversed
        // arrival order. Limit that shift near a caustic.
        let shift = ((c + dot(listener, ray)).abs() / (c + dot(source, ray)).abs().max(0.01)).clamp(0.33, 2.4);
        let arrival = Self {
            bearing: ray.map(|x| x as f32),
            brightness: shift.sqrt() as f32,
            duration: duration.clamp(0.0001, 0.1) as f32,
        };
        Some(((t - age).max(0.0) as f32, distance as f32, arrival))
    }
}

#[derive(Clone, Copy, Default)]
struct Bin {
    power: f32,
    brightness: f32,
    bearing: [f32; 3],
}

pub(super) struct Trail {
    bins: Box<[Bin]>,
    cursor: usize,
    tail: Bin,
    wash: Pole,
}

impl Default for Trail {
    fn default() -> Self {
        Self {
            bins: vec![Bin::default(); (5.0 / DT) as usize + 2].into_boxed_slice(),
            cursor: 0,
            tail: Bin::default(),
            wash: Pole::default(),
        }
    }
}

impl Trail {
    pub(super) fn reset(&mut self) {
        self.bins.fill(Bin::default());
        self.tail = Bin::default();
        self.wash = Pole::default();
    }

    pub(super) fn schedule(&mut self, arrival: Arrival, delay: f32, gain: f32, treble: f32) {
        let i = (self.cursor + (delay / DT).ceil() as usize) % self.bins.len();
        let bin = &mut self.bins[i];
        // The total power of a sweep shouldn't depend on how many
        // contact samples the physics system needed to trace it.
        let power = gain * gain * arrival.duration * 60.0;
        bin.power += power;
        bin.brightness += power * arrival.brightness * (0.34 + 0.66 * treble);
        for (axis, dir) in bin.bearing.iter_mut().zip(arrival.bearing) {
            *axis += dir * power;
        }
    }

    pub(super) fn step(&mut self, right: [f64; 3]) -> ([f32; 2], f32) {
        let fresh = std::mem::take(&mut self.bins[self.cursor]);
        self.cursor = (self.cursor + 1) % self.bins.len();
        let t = &mut self.tail;
        if t.power + fresh.power < 1e-9 {
            self.wash.0 = 0.0;
            return ([0.0; 2], 0.0);
        }
        // A short attack and ~85 ms decay join successive parcels of mist.
        const KEEP: f32 = 0.969;
        t.power = t.power * KEEP + fresh.power;
        t.brightness = t.brightness * KEEP + fresh.brightness;
        for (axis, dir) in t.bearing.iter_mut().zip(fresh.bearing) {
            *axis = *axis * KEEP + dir;
        }
        let power = self.wash.step(t.power, 0.16);
        let level = (power / (1.0 + 1.6 * power)).sqrt();
        let side = dot(t.bearing.map(f64::from), right) as f32 / t.power;
        (pan(side).map(|k| k * level), t.brightness / t.power)
    }
}
