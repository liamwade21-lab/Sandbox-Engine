//! Stereo water generator. One block is 2.67 ms. No file, device, clock, allocation
//! or shared state belongs in this module. Units are SI, apart from ramped gains.

use std::f32::consts::TAU;

#[path = "breakers.rs"]
pub mod breakers;
#[path = "flexure.rs"]
mod flexure;
#[path = "rainback.rs"]
pub mod rainback;
#[path = "wake.rs"]
pub mod wake;

pub const RATE: usize = 48_000;
pub const BLOCK: usize = 128;
pub type Block = [[f32; 2]; BLOCK];
const DT: f32 = BLOCK as f32 / RATE as f32;
const VOICES: usize = 16;
const BUBBLES: usize = 32;

#[derive(Clone, Copy, Default, Debug)]
pub struct Fluid {
    pub density: f32,
    pub pressure: f32,
    pub tension: f32,
    pub viscosity: f32,
    pub gravity: f32,
    pub sound_m_s: f32,
}

impl Fluid {
    // The linear breathing mode of a spherical bubble, with the Laplace
    // pressure correction. The pressure here already includes rho g h.
    fn bubble_hz(self, radius: f32) -> f32 {
        const THREE_GAMMA: f32 = 4.2;
        let k = THREE_GAMMA * self.pressure + (THREE_GAMMA - 1.0) * 2.0 * self.tension / radius;
        (k / self.density).sqrt() / (radius * TAU)
    }

    // A thicker fluid dissipates turbulence and makes a darker splash.
    fn brightness(self) -> f32 {
        (0.001 / self.viscosity).powf(0.145).clamp(0.23, 1.25)
    }
}

#[derive(Clone, Copy, Default)]
pub struct Scene {
    pub generation: u64,
    pub seed: u64,
    pub listener: [f64; 3],
    pub right: [f64; 3],
    pub fluid: Fluid,
    pub master: f32,
    pub ambience: f32,
    pub immersion: f32,
    pub cover: f32,
    pub stress: f32,
    pub plate_gain: f32,
    pub rain: f32,
    pub surface_pressure: f32,
    pub spray: f32,
    pub spray_pan: f32,
    pub sea: f32,
    pub surge: f32,
    pub front: breakers::Front,
    pub breakers: f32,
    pub breakers_pan: f32,
    pub flow: f32,
    pub flow_pan: f32,
    pub reflection_s: f32,
    pub reflection_gain: f32,
}

#[derive(Clone, Copy, Default)]
pub enum Contact {
    #[default]
    Impact,
    Cavity { diameter: f32, load: f32, rebound_s: f32 },
    Shallow,
    Skim,
    Fast(wake::Arrival),
}

#[derive(Clone, Copy, Default)]
pub struct Splash {
    pub point: Option<[f64; 3]>,
    /// Gain falloff radius and effective distance at emission, in metres.
    pub range: [f32; 2],
    pub landing: rainback::Rainback,
    pub breach: Option<(f32, f32)>,
    pub viscosity: f32,
    pub contact: Contact,
    pub gain: f32,
    pub delay_s: f32,
    pub radius: f32,
    pub fall_s: f32,
    pub froth: f32,
    pub thump: f32,
    pub treble: f32,
}

#[derive(Clone, Copy, Default)]
struct Random(u64);

impl Random {
    fn unit(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 40) as f32 * (1.0 / 16_777_216.0)
    }

    fn bipolar(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

#[derive(Default, Clone, Copy)]
struct Pole(f32);

impl Pole {
    #[inline]
    fn step(&mut self, input: f32, pole: f32) -> f32 {
        self.0 += pole * (input - self.0);
        self.0
    }
}

fn lowpass(hz: f32) -> f32 {
    1.0 - (-TAU * hz / RATE as f32).exp()
}

fn pan(side: f32) -> [f32; 2] {
    let x = side.clamp(-1.0, 1.0) * 0.88;
    [(1.0 - x).sqrt(), (1.0 + x).sqrt()]
}

// A damped rotation for both bubble ringing and ice vibrations. Only
// the start of a new resonance needs trigonometric functions.
#[derive(Default, Clone, Copy)]
struct Resonance {
    z: [f32; 2],
    turn: [f32; 2],
    stereo: [f32; 2],
    left: usize,
}

impl Resonance {
    fn bubble(fluid: Fluid, rng: &mut Random, energy: f32, side: f32, radius_scale: f32) -> Self {
        // Two sides of the Hinze scale (Deane and Stokes). Sample the larger
        // bubbles more often than their count fraction for their audible energy.
        let size = if rng.unit() < 0.55 {
            (1.0 + 0.92 * rng.unit()).powi(-2)
        } else {
            (1.0 - 0.994 * rng.unit()).powf(-3.0 / 7.0)
        };
        let radius = (size * radius_scale * 0.001).clamp(0.00019, 0.026);
        Self::pocket(fluid, rng, energy, side, radius)
    }

    fn pocket(fluid: Fluid, rng: &mut Random, energy: f32, side: f32, radius: f32) -> Self {
        let hz = fluid.bubble_hz(radius);
        if !(38.0..16_000.0).contains(&hz) {
            return Self::default(); // outside the audible band, never alias
        }
        let omega = TAU * hz;
        let viscous = 2.0 * fluid.viscosity / (fluid.density * radius * radius);
        let radiation = 0.5 * omega * omega * radius / fluid.sound_m_s;
        let loss = viscous + radiation + hz * (0.048 + 0.064 * rng.unit()) + 16.0;
        let amplitude = energy * (0.26 + 0.74 * rng.unit()) * (radius / 0.002).sqrt().min(1.65);
        Self::ring(hz, loss, amplitude, side)
    }

    fn ring(hz: f32, loss: f32, amplitude: f32, side: f32) -> Self {
        let decay = (-loss / RATE as f32).exp();
        let (s, c) = (TAU * hz / RATE as f32).sin_cos();
        Self {
            z: [0.0, amplitude],
            turn: [c * decay, s * decay],
            stereo: pan(side),
            left: (7.5 * RATE as f32 / loss) as usize,
        }
    }

    fn add(&mut self, buffer: &mut [[f32; 2]]) {
        let [c, s] = self.turn;
        let n = self.left.min(buffer.len());
        for frame in &mut buffer[..n] {
            let [x, y] = self.z;
            self.z = [c * x + s * y, c * y - s * x];
            frame[0] += x * self.stereo[0];
            frame[1] += x * self.stereo[1];
        }
        self.left -= n;
    }
}

#[derive(Default)]
struct Foam {
    voices: [Resonance; BUBBLES],
}

impl Foam {
    fn rain(&mut self, out: &mut Block, fluid: Fluid, rng: &mut Random, rain: f32, ambient: f32) {
        let count = (rain * 600.0 * DT + rng.unit()) as usize;
        for _ in 0..count {
            let Some(b) = self.voices.iter_mut().find(|v| v.left == 0) else { break };
            let start = (rng.unit() * BLOCK as f32) as usize;
            let side = rng.bipolar();
            // Drop cavities are much smaller than surf bubbles. Most
            // drizzle rings above 13 kHz. A downpour has a wider spread.
            let size_mm = if rng.unit() < 0.56 * rain { 0.39 + 0.81 * rng.unit() } else { 0.17 + 0.10 * rng.unit() };
            *b = Resonance::pocket(fluid, rng, ambient * 0.061, side, 0.001 * size_mm);
            b.add(&mut out[start..]);
        }
    }

    fn emit(&mut self, out: &mut Block, fluid: Fluid, rng: &mut Random, rate: f32, level: f32, pan: f32) {
        if level <= 0.0 || rate <= 0.0 {
            return;
        }
        let count = (rate * DT + rng.unit()).min(6.0) as usize;
        if count == 0 {
            return;
        }
        // Larger entrained pockets survive when surface tension is high.
        let scale = ((fluid.tension / fluid.density) / 0.000072).powf(0.6).clamp(0.45, 2.5);
        for _ in 0..count {
            let Some(i) = self.voices.iter().position(|v| v.left == 0) else { break };
            let start = (rng.unit() * BLOCK as f32) as usize;
            let side = pan + 0.34 * rng.bipolar();
            let r = scale * if rng.unit() < 0.29 { 1.8 + 3.8 * rng.unit() } else { 1.0 };
            let b = &mut self.voices[i];
            *b = Resonance::bubble(fluid, rng, level, side, r);
            b.add(&mut out[start..]);
        }
    }
}

// Collective pressure of an entrained plume. A short compression and
// rarefaction lead a noisy, much lower band than isolated bubble ringing.
// A second source swells when the cavity walls meet, timed to Pulse::shape.
// Keep the whole state inline so a contact cannot allocate in the mixer.
#[derive(Default, Clone, Copy)]
struct Plume {
    start: f32,
    shock: f32,
    front: Pole,
    back: Pole,
    high: f32,
    low: f32,
    envelope: f32,
    decay: f32,
    gravity_samples: f32,
    rebound: f32,
    age: f32,
}

impl Plume {
    fn new(hit: Splash, fluid: Fluid) -> Self {
        let Contact::Cavity { diameter, load, rebound_s } = hit.contact else { return Self::default() };
        // Effective ranges, not a coherent pulsation of the whole cavity.
        // At large radii most of that fundamental lies below human hearing.
        let radius = (0.009 * diameter.sqrt()).clamp(0.012, 0.066);
        let colour = fluid.bubble_hz(radius).clamp(42., 308.);
        let rebound = rebound_s.clamp(0.12, 6.5);
        let energy = load * hit.gain * (0.56 + 0.27 * hit.thump);
        Self {
            start: energy,
            shock: energy,
            high: lowpass(1.86 * colour + 59.0 * hit.treble),
            low: lowpass(0.36 * colour),
            envelope: energy,
            decay: (-1.0 / (RATE as f32 * (0.22 + 0.23 * rebound))).exp(),
            gravity_samples: 1.0 / (RATE as f32 * rebound),
            rebound: 0.0, ..Self::default()
        }
    }

    fn priority(self) -> f32 {
        self.envelope + self.rebound + if self.age < 1.0 { 0.15 * self.start } else { 0.0 }
    }

    #[inline]
    fn step(&mut self, noise: f32, fizz: f32) -> f32 {
        self.age += self.gravity_samples;
        let t = ((self.age - 1.0) * 3.1).clamp(-1.0, 1.0);
        let release = 1.0 - t * t;
        self.rebound = self.start * release * release * 0.43;
        let fast = self.front.step(noise, self.high);
        let slow = self.back.step(fast, self.low);
        let pulse = self.shock;
        self.shock *= 1.0 - self.high * 0.31;
        self.envelope *= self.decay;
        let jet = self.rebound + self.envelope;
        (fast - slow) * (4.4 + 23.0 * fizz).clamp(1.4, 6.8) * jet + pulse * 0.72
    }
}

// A pressure front is a compact source, while the drops on the expanding
// rim are separate emitters. Estimate their angular extent from the same
// radius and gravity clock that drive the surface and returning jet.
#[derive(Default, Clone, Copy)]
struct Curtain {
    top: [Pole; 2],
    mid: [Pole; 2],
    flutter: [Pole; 2],
    spread: f32,
    gain: f32,
}

impl Curtain {
    fn project(&mut self, hit: Splash, distance: f32, age: f32, elapsed: f32, first: bool) -> (f32, f32) {
        let (diameter, load) = match hit.contact {
            Contact::Cavity { diameter, load, .. } => (diameter, load),
            _ => (0., 0.),
        };
        let fraction = age.clamp(0., 1.3);
        let opening = hit.radius + diameter * load * (0.46 + 0.76 * fraction);
        let radius = opening.max(hit.landing.radius(elapsed));
        // Independent fine spray gradually loses apparent width with range.
        // Keep the lower frequency thud and rebound at the point of entry.
        let angular = radius / (distance * distance + radius * radius).max(0.0025).sqrt();
        let diffuse = ((0.59 + 1.37 * load) * angular + 0.46 * load * angular.sqrt()).min(0.88);
        let [extent, reference] = hit.range;
        let attenuation = if extent > 0. {
            (reference / (distance * distance + extent * extent).sqrt()).min(4.)
        } else { 1. };
        let t = if first { 1. } else { 0.13 };
        self.gain += t * (attenuation - self.gain);
        self.spread += t * (diffuse - self.spread);
        // Equal power mixture. Even at full spread the common part remains
        // in both channels and survives a mono downmix.
        ((1. - self.spread).sqrt(), self.spread.sqrt())
    }

    #[inline]
    fn edge(&mut self, ch: usize, noise: f32, hiss: f32) -> f32 {
        let fine = self.top[ch].step(noise, hiss);
        let mid = self.mid[ch].step(fine, 0.145);
        let pulse = self.flutter[ch].step(noise, 0.00082);
        ((fine - mid) * 0.33 + mid * 0.59) * (1.0 + pulse * 16.0).clamp(0.0, 2.1)
    }
}

// Direct displaced volume, hollow cavity and jet rainback. Each hit has a
// different time of flight, spectrum, location, attenuation and bubble yield.
#[derive(Default, Clone, Copy)]
struct Voice {
    hit: Splash,
    wait: usize,
    plume: Plume,
    rupture: flexure::Rupture,
    rim: Curtain,
    elapsed: usize,
    attack: f32,
    pulse: f32,
    decay: f32,
    spray: f32,
    dry: f32,
    droplets: f32,
    curtain: f32,
    fall: usize,
    splash_start: f32,
    rain_start: f32,
    flutter: Pole,
    low: Pole,
    high: Pole,
    mid: Pole,
    body: f32,
    hiss: f32,
    side: f32,
}

impl Voice {
    fn new(hit: Splash, mut fluid: Fluid) -> Self {
        if hit.viscosity > 0. { fluid.viscosity = hit.viscosity; }
        let mut scale = (hit.radius / fluid.gravity).sqrt().clamp(0.035, 1.4);
        let mut fall_s = hit.fall_s;
        if let Contact::Cavity { load, rebound_s, .. } = hit.contact {
            scale += load * (0.45 * rebound_s - scale).clamp(0., 1.05);
            fall_s = fall_s.max(load * rebound_s.min(6.0));
        }
        let body = (50.0 / scale).clamp(48.0, 680.0);
        Self {
            hit,
            wait: (hit.delay_s * RATE as f32) as usize,
            plume: Plume::new(hit, fluid),
            rupture: flexure::Rupture::new(hit, fluid),
            pulse: hit.gain,
            decay: (-1.0 / (RATE as f32 * (0.015 + 0.31 * scale))).exp(),
            spray: hit.gain * hit.froth,
            dry: (-1.0 / (RATE as f32 * (0.045 + 0.54 * scale))).exp(),
            // Smaller contacts are below the resolved crown threshold.
            fall: (fall_s * 0.31 * RATE as f32).max(1.0) as usize,
            splash_start: lowpass(3.0 + (0.23 / scale).min(7.0)),
            rain_start: lowpass((0.88 / fall_s.max(0.09)).max(0.67)),
            body: lowpass(body),
            hiss: lowpass(700.0 + 6400.0 * hit.treble * fluid.brightness()),
            ..Self::default()
        }
    }

    fn priority(&self) -> f32 {
        let airborne = self.fall > 0 || self.hit.landing.active(self.elapsed as f32 / RATE as f32);
        self.pulse + self.spray + self.droplets + self.curtain + self.plume.priority()
            + if airborne { 0.18 * self.hit.gain } else { 0.0 }
    }

    fn add(&mut self, out: &mut Block, rng: &mut Random, scene: Scene) {
        let skip = self.wait.min(BLOCK);
        self.wait -= skip;
        if skip == BLOCK { return; }
        // The listener can move or turn while the pulse is in flight.
        let mut distance = 0.;
        if let Some(p) = self.hit.point {
            let mut dot = 0.0;
            let mut d2 = 0.0;
            for (i, origin) in p.into_iter().enumerate() {
                let x = origin - scene.listener[i];
                dot += x * scene.right[i];
                d2 += x * x;
            }
            distance = d2.sqrt() as f32;
            let target = dot as f32 / distance.max(0.34);
            self.side += (target - self.side) * if self.attack == 0.0 { 1.0 } else { 0.18 };
        }
        let stereo = pan(self.side);
        let elapsed = self.elapsed as f32 / RATE as f32;
        let (direct, diffuse) = self.rim.project(self.hit, distance, self.plume.age, elapsed, self.attack == 0.);
        let returning = self.hit.landing.level(elapsed) * self.hit.gain * self.hit.froth;
        self.elapsed += BLOCK - skip;
        for s in &mut out[skip..] {
            let noise = rng.bipolar();
            let top = self.high.step(noise, self.hiss);
            let mid = self.mid.step(top, 0.145);
            let bass = self.low.step(mid, self.body);
            self.attack += self.splash_start * (1.0 - self.attack);
            self.pulse *= self.decay;
            self.spray *= self.dry;
            if self.fall > 0 {
                self.fall -= 1;
                if self.fall == 0 {
                    let small = (1. - 2. * self.hit.landing.strength).max(0.);
                    self.droplets = self.hit.gain * self.hit.froth * 0.83 * small;
                }
            }
            self.droplets *= self.dry;
            self.curtain += self.rain_start * (self.droplets + returning - self.curtain);
            let fizz = self.flutter.step(rng.bipolar(), 0.0016);
            let cavity = self.pulse * self.hit.thump * (3.45 * bass + 0.095 * mid);
            let broad = (top - mid) * 0.33 + mid * 0.59;
            let plume = if self.plume.start > 0. { self.plume.step(noise, fizz) } else { 0. };
            let gust = (1.0 + 15.0 * fizz).max(0.0);
            let splash = (self.spray + self.curtain + self.plume.rebound) * self.attack;
            let centre = self.attack * cavity + plume + direct * splash * broad * gust;
            for ch in 0..2 {
                let spray = if diffuse > 0.001 {
                    self.rim.edge(ch, rng.bipolar(), self.hiss) * diffuse * splash
                } else { 0. };
                s[ch] += (centre + spray) * stereo[ch] * self.rim.gain;
            }
        }
        if self.hit.breach.is_some() {
            self.rupture.add(&mut out[skip..], rng, stereo, self.rim.gain);
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Surf {
    air: Pole,
    wash: Pole,
    surge: Pole,
    surge2: Pole,
    deep: Pole,
}

impl Surf {
    // Overlapping bands of turbulent pressure, rolling swell, breaking water
    // and spray. Independent slow gain fluctuations keep the field diffuse.
    #[allow(clippy::too_many_arguments)]
    fn step(&mut self, white: f32, light: f32, sea: f32, flow: f32, crest: f32, swell: f32, spray: f32) -> f32 {
        let air = self.air.step(white, light);
        let body = self.wash.step(air, 0.123);
        let roll = self.surge.step(body, 0.032);
        let sub = self.surge2.step(roll, 0.012);
        let rumble = sub - self.deep.step(sub, 0.004);
        let fizz = air - body;
        sea * (0.56 * roll + 0.12 * body + 0.019 * fizz)
            + flow * (0.73 * body + 0.16 * fizz)
            + crest * (0.65 * roll + 0.52 * body + 0.25 * fizz)
            + swell * (1.35 * rumble + 0.3 * roll)
            + spray * (fizz + 0.18 * body)
    }
}

#[derive(Default)]
struct Ear {
    surface: Pole,
    thunder: Pole,
    dc: Pole,
}

impl Ear {
    fn hear(&mut self, direct: f32, wet: f32, feedback: f32) -> f32 {
        let body = self.surface.step(direct + feedback, 0.16);
        let low = self.thunder.step(body, 0.083);
        let sample = direct + feedback + wet * (low * 1.52 - direct - feedback);
        let y = sample - self.dc.step(sample, 0.0027);
        let over = (y.abs() - 0.49).max(0.0);
        if over > 0.0 { y.signum() * (0.49 + over / (1.0 + over / 0.35)) } else { y }
    }
}

const ECHO: usize = 16_384;

// Only reflecting terrain or a shallow bottom returns a distinct echo. The
// read heads move continuously with the estimated acoustic path length.
struct Return {
    history: Box<[f32]>,
    cursor: usize,
    path: f32,
    level: Pole,
    damping: Pole,
}

impl Default for Return {
    fn default() -> Self {
        Self { history: vec![0.0; ECHO].into_boxed_slice(), cursor: 0, path: 0.0, level: Pole::default(), damping: Pole::default() }
    }
}

impl Return {
    fn read(&self, samples: f32) -> f32 {
        let n = samples as usize;
        let end = (self.cursor + ECHO - n) & (ECHO - 1);
        let start = (end + ECHO - 1) & (ECHO - 1);
        self.history[end] + samples.fract() * (self.history[start] - self.history[end])
    }

    fn step(&mut self, value: f32, path: f32, gain: f32) -> [f32; 2] {
        if self.level.0 < 0.00001 && gain > 0.0 {
            self.path = path;
        }
        self.path += (path - self.path).clamp(-0.025, 0.025);
        let k = self.level.step(gain, 0.00038);
        let send = self.damping.step(value, 0.19);
        self.history[self.cursor] = send;
        self.cursor = (self.cursor + 1) & (ECHO - 1);
        if k < 1e-6 { return [0.0; 2]; }
        [self.read(self.path) * k, self.read(self.path * 1.029 + 3.0) * k]
    }
}

#[derive(Default)]
pub struct Synth {
    generation: u64,
    rng: Random,
    voices: [Voice; VOICES],
    surf: [Surf; 2],
    front: breakers::Breakers,
    clouds: [breakers::Cloud; 2],
    foam: Foam,
    trail: wake::Trail,
    ice: flexure::Sheet,
    spray: Pole,
    spray_side: Pole,
    rain: Pole,
    ears: [Ear; 2],
    echo: Return,
    sea: Pole,
    surge: Pole,
    breakers: Pole,
    breaker_side: Pole,
    flow: Pole,
    flow_side: Pole,
    swell: Pole,
    fade: Pole,
    dive: Pole,
    last: [f32; 2],
    ambient: Pole,
    rush: Pole,
    lace: Pole,
    wind: Pole,
}

impl Synth {
    fn reset(&mut self, scene: Scene) {
        self.voices.fill(Voice::default());
        self.foam.voices.fill(Resonance::default());
        self.trail.reset();
        self.ice = flexure::Sheet::new(scene.cover);
        self.spray.0 = 0.0;
        self.spray_side.0 = scene.spray_pan;
        self.rain.0 = 0.0;
        self.surf.fill(Surf::default());
        self.front.reset();
        self.clouds.fill(breakers::Cloud::default());
        self.ears = [Ear::default(), Ear::default()];
        self.echo.history.fill(0.0);
        self.echo.damping.0 = 0.0;
        self.echo.level.0 = 0.0;
        self.sea.0 = 0.0;
        self.surge.0 = 0.0;
        self.breakers.0 = 0.0;
        self.breaker_side.0 = scene.breakers_pan;
        self.flow.0 = 0.0;
        self.flow_side.0 = scene.flow_pan;
        self.swell.0 = 0.0;
        self.rush.0 = 0.0;
        self.lace.0 = 0.0;
        self.wind.0 = 0.0;
        self.fade.0 = 0.0;
        self.ambient.0 = scene.ambience;
        self.dive.0 = scene.immersion;
        self.generation = scene.generation;
        // Changing worlds silences the old field. Return visits are distinct.
        self.rng.0 = (scene.seed ^ scene.generation.wrapping_mul(0x9e37_79b9_7f4a_7c15)) | 1;
    }

    pub fn render(&mut self, scene: Scene, arrivals: &[Splash], output: &mut Block) {
        output.fill([0.0; 2]);
        if scene.generation != self.generation {
            self.reset(scene);
            if scene.master <= 0.0 {
                // Short splice from the old sample, even on a sudden teleport.
                for (i, frame) in output.iter_mut().enumerate() {
                    *frame = self.last.map(|x| x * (1.0 - (i + 1) as f32 / BLOCK as f32));
                }
            }
        }
        let before = self.last;
        if scene.master <= 0.0 {
            self.last = [0.0; 2];
            return;
        }

        for &hit in arrivals {
            if let Contact::Fast(packet) = hit.contact {
                self.trail.schedule(packet, hit.delay_s, hit.gain, hit.treble);
                continue;
            }
            let quiet = self.voices.iter_mut().min_by(|a, b| a.priority().total_cmp(&b.priority())).unwrap();
            if quiet.priority() < hit.gain {
                *quiet = Voice::new(hit, scene.fluid);
            }
        }
        let mut mist = 0.0;
        let mut direction = 0.0;
        for hit in &mut self.voices {
            if hit.priority() < 0.00008 {
                *hit = Voice::default();
                continue;
            }
            // A plume starts after its parent hit, never in the silent part of the arrival block.
            let arrived = hit.wait == 0;
            hit.add(output, &mut self.rng, scene);
            if arrived {
                // A skim throws a broad hiss. It entrains far fewer large
                // bubbles than a plunging cavity, even at the same energy.
                let trapped = match hit.hit.contact {
                    Contact::Skim => 0.038 + 0.13 * scene.immersion,
                    Contact::Shallow => 0.11 + 0.31 * scene.immersion,
                    Contact::Cavity { load, .. } => (1.0 - 0.991 * load) * (1.0 - 0.82 * load * (1.0 - scene.immersion)),
                    _ => 1.0,
                };
                // Individual millimetre bubbles are near-field detail.
                // Their high frequencies are lost first with distance.
                let froth = (hit.spray + hit.curtain) * trapped * hit.hit.treble.powi(2);
                mist += froth;
                direction += froth * hit.side;
            }
        }
        let wet = self.dive.step(scene.immersion, 0.115);
        let sea = self.sea.step(scene.sea, 0.019);
        let rush = self.rush.step(self.rng.bipolar(), 0.044);
        let lace = self.lace.step(self.rng.bipolar(), 0.215);
        let wind = self.wind.step(self.rng.bipolar(), 0.005);
        let surge = self.surge.step(scene.surge, 0.026);
        let crest = self.breakers.step(scene.breakers, if scene.breakers > self.breakers.0 { 0.067 } else { 0.006 });
        let fluid = Fluid { pressure: scene.surface_pressure.max(50.0), ..scene.fluid };
        let crash = self.front.receive(scene.front, scene.right, fluid, wet);
        let current = self.flow.step(scene.flow, 0.067);
        let ambient = self.ambient.step(scene.ambience, 0.12);
        let wave = self.swell.step(surge, 0.006);
        let rain = self.rain.step(scene.rain, 0.042);
        let gust = self.spray.step(scene.spray, 0.024);
        let side = self.spray_side.step(scene.spray_pan, 0.047);
        let spindrift = pan(side * (0.72 - 0.48 * wet));
        // Ease the 10 Hz beach probe and the reversing orbital flow.
        let breaker_side = self.breaker_side.step(scene.breakers_pan, 0.051);
        let near = pan(breaker_side * (1.0 - 0.7 * wet));
        let flow = pan(self.flow_side.step(scene.flow_pan, 0.064) * (1.0 - 0.6 * wet));
        let light = lowpass(6100.0 * scene.fluid.brightness());
        let body = (0.22 * sea + wave * 0.54 + surge * 0.59) * (1.0 + 1.9 * wind).max(0.1);
        let rolling = (sea + 0.3 * surge) * (1.0 + rush).max(0.18);
        let curl = (0.63 * crest + 0.21 * (surge - wave).max(0.0)) * (1.0 + 1.6 * rush + 0.62 * lace).max(0.1);
        let stream = (0.29 * current + 0.094 * surge) * (1.0 + 0.75 * lace);
        let entrainment = (0.36 * surge + 0.17 * wet) * (1.0 - scene.cover);
        let frequency = (0.6 * current + 1.1 * crest + entrainment) * ambient;
        for b in &mut self.foam.voices {
            if b.left > 0 {
                b.add(output);
            }
        }
        self.ice.add(output, scene, ambient, &mut self.rng);
        let pan = (direction + frequency * breaker_side) / (0.001 + mist + frequency);
        let intensity = mist.min(2.5) + (0.025 + wet * 0.23) * frequency;
        self.foam.emit(output, scene.fluid, &mut self.rng, 120.0 * frequency + 840.0 * mist, (0.31 + wet * 0.06) * intensity.sqrt(), pan);
        // Surface drops trap small pockets at atmospheric pressure even
        // when the listener is many metres below. Heavy rain adds larger
        // cavities. The weather bus still owns airborne precipitation.
        if rain * ambient > 0.0001 {
            self.foam.rain(output, fluid, &mut self.rng, rain, ambient);
        }
        let hiss = gust * (0.13 + 0.62 * wind + 0.25 * rush + 0.066 * lace).max(0.012);
        let spray = spindrift.map(|side| side * hiss + rain * (0.048 + 0.022 * lace));
        let (trail, colour) = self.trail.step(scene.right);
        // Air stripped from the crests is intermittent even at constant
        // speed. Fine spray varies faster than the weight of the wake.
        let pulse = (1.0 + 0.93 * rush + 2.0 * wind).clamp(0.45, 1.55);
        let spray_pulse = (pulse + 0.55 * lace).clamp(0.22, 1.85);
        let reflection = (scene.reflection_s * RATE as f32).clamp(12.0, 15_800.0);
        let splice = self.fade.0 == 0.0;
        for (i, frame) in output.iter_mut().enumerate() {
            let coherent = self.rng.bipolar() * 0.57;
            for ch in 0..2 {
                let white = self.rng.bipolar() * 0.82 + coherent;
                // Keep the physical wake audible if weather ambience is off.
                let wash = ambient * stream * flow[ch] + 0.60 * trail[ch] * pulse;
                let hiss = ambient * spray[ch] + 0.15 * trail[ch] * colour * spray_pulse;
                let roll = ambient * rolling + 0.21 * trail[ch] * pulse;
                let swell = ambient * body + 0.49 * trail[ch] * pulse;
                let breaker = ambient * (curl * near[ch] + crash.spray[ch] * spray_pulse);
                frame[ch] += self.surf[ch].step(white, light, roll, wash, breaker, swell, hiss);
                frame[ch] += ambient * self.clouds[ch].step(white, &crash, ch);
            }
            let echo = self.echo.step((frame[0] + frame[1]) * 0.5, reflection, scene.reflection_gain);
            let mean = (frame[0] + frame[1]) * 0.5;
            let master = self.fade.step(scene.master, 0.0032);
            for ch in 0..2 {
                let dry = frame[ch] + wet * 0.49 * (mean - frame[ch]);
                let signal = self.ears[ch].hear(dry, wet, echo[ch]) * master;
                frame[ch] = if splice { before[ch] + (signal - before[ch]) * (i + 1) as f32 / BLOCK as f32 } else { signal };
            }
        }
        self.last = output[BLOCK - 1];
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
