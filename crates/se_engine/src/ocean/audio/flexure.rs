//! Short flexural knocks from colliding floes and thermal changes.
//! Dispersive fracture arrivals use the opening made by the impact.

use super::{BLOCK, Block, DT, Fluid, Pole, RATE, Random, Resonance, Scene, TAU};

// Dominant tones of a freely floating elastic sheet. Use the deep
// water limit. Ice contributes inertia as well as bending stiffness.
// Capping the scale limits this near-field sound to a patch of the rim.
fn dispersion(k: f32, thickness: f32, l: Fluid) -> (f32, f32) {
    let h = thickness.max(0.04);
    let inertia = 0.90 * h;
    // A stiffness estimate, not a measured Young's modulus for each ice.
    let modulus = (l.sound_m_s / 1480.).clamp(0.4, 2.).powi(2) * 1.9e9;
    let flex = modulus * h.powi(3) / (12. * (1. - 0.30 * 0.30) * l.density.max(25.));
    let load = 1. + inertia * k;
    let bend = flex * k.powi(4);
    let omega = (k * (l.gravity + bend) / load).sqrt();
    let group = (l.gravity + 5. * bend - inertia * omega * omega) / (2. * omega * load);
    (omega / TAU, group)
}

#[derive(Default, Clone, Copy)]
pub(super) struct Rupture {
    modes: [Resonance; 6],
    lag: [usize; 6],
    snap: f32,
    powder: Pole,
    grit: Pole,
}

impl Rupture {
    pub(super) fn new(hit: super::Splash, l: Fluid) -> Self {
        let Some((radius, thickness)) = hit.breach else { return Self::default() };
        let extent = radius.clamp(1.35, 10.);
        let gain = hit.gain * (0.38 + 0.53 * hit.treble) * (thickness / 1.35).sqrt().clamp(0.55, 1.2);
        let mut sound = Self { snap: 1.06 * gain, ..Self::default() };
        // The initial snap is followed by the faster high frequencies,
        // then the deeper notes. Breaks with a larger circumference
        // ring lower. Only radiate modes well below Nyquist.
        for (i, order) in [5.3, 8.9, 12.2, 17.5, 24.4, 33.7].into_iter().enumerate() {
            let (hz, group) = dispersion(order / extent, thickness, l);
            if !(34.0..15_000.).contains(&hz) { continue; }
            let delay = (0.88 * extent / group.clamp(21., 2200.)).min(0.17);
            let loss = 9.0 + 0.052 * hz + 3. * (i % 2) as f32;
            let weight = [0.19, 0.125, -0.105, 0.088, -0.08, 0.061][i];
            sound.modes[i] = Resonance::ring(hz, loss, gain * weight, 0.);
            sound.lag[i] = (delay * RATE as f32).round() as usize;
        }
        sound
    }

    pub(super) fn add(&mut self, out: &mut [[f32; 2]], rng: &mut Random, stereo: [f32; 2], gain: f32) {
        let pan = stereo.map(|x| x * gain);
        for (mode, lag) in self.modes.iter_mut().zip(&mut self.lag) {
            if mode.left == 0 { continue; }
            let skip = out.len().min(*lag);
            *lag -= skip;
            mode.stereo = pan;
            mode.add(&mut out[skip..]);
        }
        for sample in out {
            if self.snap < 1e-5 { break; }
            let high = self.grit.step(rng.bipolar(), 0.78);
            let low = self.powder.step(high, 0.052);
            let snap = self.snap * (high - 0.58 * low);
            sample[0] += snap * pan[0];
            sample[1] += snap * pan[1];
            self.snap *= 0.9980;
        }
    }
}

#[derive(Default)]
struct Crack {
    modes: [Resonance; 4],
    snap: f32,
    noise: Pole,
    amplitude: Pole,
}

impl Crack {
    fn quiet(&self) -> bool {
        self.modes[0].left == 0
    }

    fn add(&mut self, output: &mut [[f32; 2]], rng: &mut Random) {
        if self.quiet() { return; }
        for mode in &mut self.modes {
            mode.add(output);
        }
        // An abrupt, broadband rupture precedes the plate ringing.
        let stereo = self.modes[0].stereo;
        for frame in output {
            if self.snap < 0.00001 { break; }
            self.snap *= 0.9986;
            let grit = self.noise.step(rng.bipolar(), 0.33) * self.amplitude.step(self.snap, 0.095);
            frame[0] += grit * stereo[0];
            frame[1] += grit * stereo[1];
        }
    }
}

#[derive(Default)]
pub(super) struct Sheet {
    cover: f32,
    strain: f32,
    cracks: [Crack; 3],
    grind: Pole,
    release: Pole,
}

impl Sheet {
    pub(super) fn new(cover: f32) -> Self {
        Self { cover, ..Self::default() }
    }

    pub(super) fn add(&mut self, output: &mut Block, scene: Scene, ambient: f32, rng: &mut Random) {
        let cover = scene.cover;
        let change = (cover - self.cover).abs();
        self.cover = cover;
        self.strain = (0.996 * self.strain + change).min(1.0);
        if cover == 0.0 && self.strain < 0.001 && self.release.0 < 0.00001
            && self.cracks.iter().all(Crack::quiet)
        {
            return;
        }

        // Exposed edges rub more often than the middle of a solid sheet.
        // A change in cover briefly loads the ice on freezing or breakup.
        let edge = 4.0 * cover * (1.0 - cover);
        let rate = cover * (0.28 + 1.55 * scene.stress) + 2.1 * edge + 4.8 * self.strain;
        let mut offset = 0;
        let mut start = None;
        if ambient > 0.0001 && rng.unit() < rate * DT + change {
            start = self.cracks.iter().position(Crack::quiet);
        }
        if let Some(index) = start {
            let side = rng.bipolar();
            let gain = scene.plate_gain * (0.08 + 0.15 * rng.unit()) * (0.55 + scene.stress + 0.45 * self.strain);
            // The pitch falls as the connected plates thicken. Random
            // dimensions split each short knock into inharmonic modes.
            let pitch = (scene.fluid.sound_m_s / 1480.0).sqrt().clamp(0.55, 1.65);
            let hz = (91.0 + 182.0 * rng.unit()) * pitch / (0.54 + 0.74 * cover);
            let loss = 13.0 + 22.0 * rng.unit() + 21.0 * edge;
            self.cracks[index] = Crack {
                snap: gain * (1.2 + 0.65 * rng.unit()),
                modes: [
                    Resonance::ring(hz, loss, gain * 0.22, side),
                    Resonance::ring(hz * (1.34 + 0.62 * rng.unit()), loss * 1.6, gain * 0.21, side),
                    Resonance::ring(hz * (2.0 + 2.1 * rng.unit()), loss * 3.4, gain * 0.13, side),
                    Resonance::ring(hz * (5.0 + 3.7 * rng.unit()), loss * 10.0, gain * 0.12, side),
                ],
                ..Crack::default()
            };
            offset = (rng.unit() * BLOCK as f32) as usize;
        }
        let mut sound = [[0.0; 2]; BLOCK];
        for (i, crack) in self.cracks.iter_mut().enumerate() {
            let begin = if Some(i) == start { offset } else { 0 };
            crack.add(&mut sound[begin..], rng);
        }
        let pressure = scene.plate_gain * cover * (0.077 + 0.24 * scene.stress + 0.14 * edge);
        for (frame, knock) in output.iter_mut().zip(sound) {
            let drive = self.grind.step(rng.bipolar(), 0.025);
            let rumble = drive * self.release.step(pressure, 0.00036);
            for ch in 0..2 {
                frame[ch] += (rumble + knock[ch]) * ambient;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thick_plates_ring_faster_and_the_short_waves_arrive_first() {
        let water = Fluid { density: 1025., gravity: 9.81, sound_m_s: 1480., ..Fluid::default() };
        let (hz, speed) = dispersion(1.0, 1.2, water);
        let (high, fast) = dispersion(1.8, 1.2, water);
        assert!(hz > 39. && high > hz && fast > speed && speed > 0.);
        assert!(dispersion(1.0, 0.6, water).0 < hz);
        let (a, b) = (dispersion(1.0005, 1.2, water).0, dispersion(0.9995, 1.2, water).0);
        assert!(((a - b) * TAU / 0.001 - speed).abs() < 0.5);
    }
}
