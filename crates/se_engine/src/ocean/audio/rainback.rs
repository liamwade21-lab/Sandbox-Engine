//! Estimate the secondary impacts of the crown and jet. The graphics
//! shader launches a distribution of parcels. Here two mean trajectories
//! time the envelopes, with a spread for different launch angles and sizes.
//! Called once per large impact on the game thread. No particle readback.

#[derive(Clone, Copy, Default)]
pub struct Rainback {
    rim_s: f32,
    jet_s: f32,
    pub reach: f32,
    pub strength: f32,
    jet: f32,
}

// Integral of velocity with linear drag, matching flight in ocean_spray.wesl.
fn factors(k: f32, t: f32) -> (f32, f32) {
    let x = k * t;
    if x < 0.04 {
        return (t * (1. - x * (0.5 - x / 6.)), t * t * (0.5 - x * (1. / 6. - x / 24.)));
    }
    let phi = -(-x).exp_m1() / k;
    (phi, (t - phi) / k)
}

// Start above the launch surface. Find the descending crossing, including
// the near vacuum case, only while the emitter itself is alive.
fn landing(g: f32, k: f32, initial: f32, up: f32, lifetime: f32) -> Option<(f32, f32)> {
    let above = |t| {
        let (a, b) = factors(k, t);
        initial + up * a > g * b
    };
    if lifetime <= 0. || above(lifetime) { return None; }
    let (mut lo, mut hi) = (0., lifetime);
    for _ in 0..15 {
        let mid = (lo + hi) * 0.5;
        if above(mid) { lo = mid; } else { hi = mid; }
    }
    Some((hi, factors(k, hi).0))
}

impl Rainback {
    pub fn new(launch: (f32, f32, f32), width: f32, time: f32, gravity: f32,
        drag: f32, load: f32, jet: f32) -> Self {
        let (v, opacity, lifetime) = launch;
        if opacity < 0.01 || v <= 0. || load <= 0. { return Self::default(); }
        let t0 = time.min(0.32 * lifetime);
        let delay = 0.10 * t0;
        let Some((fall, lateral)) = landing(gravity, 0.47 * drag, 0.14 * width, 0.79 * v, lifetime - delay)
            else { return Self::default() };
        let jet_delay = 1.18 * t0;
        let second = landing(gravity, 0.34 * drag, 0., v * (0.67 + 0.33 * jet), lifetime - jet_delay);
        let rim_s = (delay + fall).max(0.04);
        let jet_s = second.map_or(rim_s, |(t, _)| t + jet_delay);
        let reach = 0.8 * width + 0.69 * v * lateral;
        let strength = load * opacity * (1. + 0.19 * rim_s).sqrt().recip();
        Self { rim_s, jet_s, reach, strength, jet: if second.is_some() { jet } else { 0. } }
    }

    pub fn active(self, t: f32) -> bool {
        self.strength > 0. && t < (1.54 * self.rim_s).max(1.32 * self.jet_s)
    }

    pub fn level(self, t: f32) -> f32 {
        if !self.active(t) { return 0.; }
        let lobe = |x: f32| (1. - x * x).max(0.).powi(2);
        let rim = lobe((t / self.rim_s - 1.) / 0.54);
        let jet = lobe((t / self.jet_s - 1.) / 0.32);
        self.strength * (0.36 * rim + 0.19 * self.jet * jet)
    }

    pub fn radius(self, t: f32) -> f32 {
        if self.strength == 0. { return 0.; }
        let x = (t / self.rim_s).min(1.);
        self.reach * x * (1.35 - 0.35 * x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_gravity_and_detachment_control_the_return() {
        let flight = |g, k| Rainback::new((8., 0.9, 22.), 2., 0.42, g, k, 0.85, 1.);
        let earth = flight(9.81, 1.);
        let cold = flight(1.4, 1.);
        let vacuum = flight(9.81, 0.);
        let dense = flight(9.81, 6.);
        assert!(cold.rim_s > earth.rim_s * 2. && cold.reach > earth.reach);
        assert!(vacuum.reach > earth.reach && earth.reach > dense.reach);
        assert!(earth.rim_s < earth.jet_s && earth.rim_s > 0.8);
        assert!(earth.active(0.) && earth.level(0.) == 0.);
        assert!(earth.level(earth.rim_s) > 0.1 && earth.level(earth.jet_s) > 0.05);
        assert!(earth.level(4. * earth.jet_s) == 0.);
        let t = landing(9.81, 0., 0., 8., 9.).unwrap().0;
        assert!((t - 16. / 9.81).abs() < 0.0004);
        assert!(landing(0.1, 0., 0., 8., 5.).is_none());
        assert!(!Rainback::default().active(0.));
    }
}
