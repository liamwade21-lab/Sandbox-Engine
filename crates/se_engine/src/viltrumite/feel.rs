//! Weight: what the camera and his body do about how he moves (the user, 2026-12-25: "camera feedback and the sensation of speed and
//! power"). None of it changes where he goes: `Hero::feel` is worked out from his motion and read where the view and he are drawn.
//!
//! - **The camera hangs on a spring** behind him (`lag`): he tears away from it when he launches, it catches up, it swings wide in a
//!   turn and runs up on him when he brakes. Its place is still exact against his (an offset from his `UPos`), so nothing jitters.
//! - **It goes by how sharply he turns, never by the pull of it** (`felt`): that grows with his speed, and past a few km/s a nudge of the
//!   mouse threw him across the view (the user, 2026-12-25: "barely moving the mouse ... the body will just whip around").
//! - **Shake is noise**, not a wave: smooth, never the same twice, turning in all three axes, its strength the square of what's left of the
//!   blow (`Hero::shake`), so it bites and lets go.
//! - **Blows push the view** the way they go (`nudge`), and the lens springs (`fov`): it draws in while he charges and bursts wide when he
//!   lets go.
//! - **His body flies**: it banks into turns, pitches up to brake and floats when he hangs still.
//! - **A hard hit holds his pose** for a few frames (`hold`): only the clip's clock, nothing else waits.

use bevy::math::{DQuat, DVec3, EulerRot, Quat, Vec3};

use super::{smooth, tune};

/// A value on a damped spring.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub at: f64,
    pub vel: f64,
}

impl Spring {
    /// One step towards `to`: `w` how stiff (1/s), `damp` 1 without overshoot, less to spring past. In short steps, so a slow frame can't
    /// make it run away.
    pub fn step(&mut self, to: f64, w: f64, damp: f64, dt: f64) {
        let n = (dt * w * 4.0).ceil().clamp(1.0, 32.0);
        let h = dt / n;
        for _ in 0..n as usize {
            self.vel += ((to - self.at) * w * w - 2.0 * damp * w * self.vel) * h;
            self.at += self.vel * h;
        }
    }
}

/// Smooth noise over time, -1..1: `lane` picks one of many that have nothing to do with each other.
pub fn noise(t: f64, lane: u32) -> f64 {
    let i = t.floor();
    let f = t - i;
    let at = |k: f64| {
        let mut h = (k as i64 as u32).wrapping_mul(0x9e37_79b1) ^ lane.wrapping_mul(0x85eb_ca77);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2c1b_3c6d);
        h ^= h >> 12;
        h = h.wrapping_mul(0x297a_2d39);
        h ^= h >> 15;
        h as f64 / u32::MAX as f64 * 2.0 - 1.0
    };
    let w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    at(i) + (at(i + 1.0) - at(i)) * w
}

/// How much his velocity changed from `was` to `now` (m/s), as it's felt: a turn as if he went `FELT_TURN_MS` at the most, speeding up as a
/// share of the speed he has once that's well past `FELT_SPEED_MS`. Slow, it's the change itself.
pub fn felt(was: DVec3, now: DVec3) -> DVec3 {
    let (a, b) = (was.length(), now.length());
    let (from, to) = (was / a.max(1e-9), now / b.max(1e-9));
    if a < 1.0 || b < 1.0 {
        // (From a standstill, or to one: there's no way to turn from.)
        return now.clamp_length_max(tune::FELT_TURN_MS) - was.clamp_length_max(tune::FELT_TURN_MS);
    }
    let s = tune::FELT_SPEED_MS;
    to * (s * ((s + b) / (s + a)).ln()) + (to - from) * a.min(b).min(tune::FELT_TURN_MS)
}

/// What a frame of it goes by.
#[derive(Clone, Copy, Debug)]
pub struct FeelIn {
    pub dt: f64,
    /// His velocity over the ground and his up (the universe's axes).
    pub vel: DVec3,
    pub up: DVec3,
    /// Flying fast (his body along his way): he banks and flares.
    pub flying: bool,
    /// Hanging in the air, 0..1: he floats.
    pub hanging: f64,
    /// A charge filling (0..1).
    pub charge: f64,
    /// How wide the view should be past its own (degrees), charge aside.
    pub fov: f64,
    /// How far out the camera is (m).
    pub dist: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Feel {
    /// Where the camera hangs from where it should be (m), and how fast it moves there (m/s); the universe's axes.
    lag: DVec3,
    lag_vel: DVec3,
    /// The view knocked aside (radians: yaw, pitch), on a spring.
    nudge: [Spring; 2],
    pub fov: Spring,
    /// His body's bank (radians, over to his right) and flare (nose up), eased; the view leans with the bank.
    pub bank: f64,
    pub flare: f64,
    pub hanging: f64,
    last_vel: DVec3,
    /// The clip's clock stands still this much longer (s).
    pub hold: f64,
}

impl Feel {
    /// The world turned under him (`Frame::carry`).
    pub fn turn(&mut self, turn: DQuat) {
        self.lag = turn * self.lag;
        self.lag_vel = turn * self.lag_vel;
        self.last_vel = turn * self.last_vel;
    }

    /// The camera knocked off its place, at `v` (m/s, the universe's axes).
    pub fn shove(&mut self, v: DVec3) {
        self.lag_vel += v;
    }

    /// The view knocked round, at so many radians a second.
    pub fn knock(&mut self, yaw: f64, pitch: f64) {
        self.nudge[0].vel += yaw;
        self.nudge[1].vel += pitch;
    }

    pub fn hold(&mut self, secs: f64) {
        self.hold = self.hold.max(secs);
    }

    pub fn step(&mut self, i: &FeelIn) {
        let dt = i.dt;
        if dt <= 1e-5 {
            return;
        }
        self.hold = (self.hold - dt).max(0.0);
        let ease = |from: f64, to: f64, tau: f64| from + (to - from) * (1.0 - (-dt / tau).exp());
        let (was, now) = (self.last_vel.length(), i.vel.length());

        // The camera's spring: pulled back by his speeding up and out of his turns, softly past a few g.
        let accel = felt(self.last_vel, i.vel) / dt;
        let pull = accel.normalize_or_zero() * -tune::LAG_PULL * (accel.length() / tune::LAG_SOFT).tanh();
        let n = (dt * tune::LAG_STIFF * 4.0).ceil().clamp(1.0, 32.0);
        let h = dt / n;
        for _ in 0..n as usize {
            self.lag_vel += (pull - self.lag * tune::LAG_STIFF * tune::LAG_STIFF - self.lag_vel * 2.0 * tune::LAG_DAMP * tune::LAG_STIFF) * h;
            self.lag += self.lag_vel * h;
        }
        if !self.lag.is_finite() || !self.lag_vel.is_finite() {
            (self.lag, self.lag_vel) = (DVec3::ZERO, DVec3::ZERO);
        }
        self.lag = self.lag.clamp_length_max(tune::LAG_MOST_M * (i.dist / tune::CAM_DIST_M).clamp(0.5, 3.0));
        for s in &mut self.nudge {
            s.step(0.0, tune::NUDGE_STIFF, 0.42, dt);
        }
        self.fov.step(i.fov - tune::FOV_CHARGE_DEG * i.charge, tune::FOV_STIFF, tune::FOV_DAMP, dt);

        // His body: over into the turn by how fast his way turns, nose up by how fast he slows.
        let (mut bank, mut flare) = (0.0, 0.0);
        if i.flying && was > 5.0 && now > 5.0 {
            let turning = (self.last_vel / was).cross(i.vel / now).dot(i.up) / dt;
            // (A small correction hardly tips him; a real turn does.)
            let turning = turning * turning.abs() / (turning.abs() + tune::BANK_FROM);
            bank = (-turning * tune::BANK_PER_TURN).clamp(-tune::BANK_MOST_DEG.to_radians(), tune::BANK_MOST_DEG.to_radians());
            let slowing = (was - now) / dt / (now + 60.0);
            flare = (slowing * tune::FLARE_PER_BRAKE).clamp(-0.10, tune::FLARE_MOST_DEG.to_radians());
        }
        self.bank = ease(self.bank, bank, if bank.abs() > self.bank.abs() { 0.18 } else { 0.3 });
        self.flare = ease(self.flare, flare, if flare > self.flare { 0.09 } else { 0.24 });
        self.hanging = ease(self.hanging, i.hanging, 0.6);
        self.last_vel = i.vel;
    }

    /// Where the camera hangs from its place behind him (`back`: from him to there, m): never more than a third of the way in to him.
    pub fn camera_off(&self, back: DVec3) -> DVec3 {
        let far = back.length().max(1e-6);
        let out = back / far;
        let along = self.lag.dot(out);
        self.lag + out * (along.max(-0.34 * far) - along)
    }

    /// The view's own turn this frame (yaw, pitch, roll in its axes): the shake of what's left of the blows (`shake`, 0..1.25), the rough
    /// air (`rough`), the knocks and the lean into the turn. `t`: his clock.
    pub fn view_turn(&self, t: f64, shake: f64, rough: f64) -> Vec3 {
        let hard = tune::HERO_SHAKE_DEG.to_radians() * shake.clamp(0.0, 1.25).powi(2);
        let hz = tune::SHAKE_HZ;
        let wild = |lane: u32| 0.72 * noise(t * hz, lane) + 0.28 * noise(t * hz * 2.7, lane + 7);
        let buffet = tune::BUFFET_DEG.to_radians() * rough;
        let air = |lane: u32| 0.6 * noise(t * 19.0, lane) + 0.4 * noise(t * 41.0, lane + 3);
        // (Rough air comes in gusts.)
        let gust = 0.55 + 0.9 * (0.5 + 0.5 * noise(t * 1.7, 90)).powi(2);
        Vec3::new(
            (hard * wild(1) + buffet * gust * air(11) + self.nudge[0].at) as f32,
            (hard * 0.85 * wild(2) + buffet * gust * air(12) + self.nudge[1].at) as f32,
            (hard * 1.15 * wild(3) + buffet * 0.8 * gust * air(13) - self.bank * tune::VIEW_BANK) as f32,
        )
    }

    /// The same as a turn.
    pub fn as_turn(v: Vec3) -> Quat {
        Quat::from_euler(EulerRot::YXZ, v.x, v.y, v.z)
    }

    /// How he's drawn off his exact place: floating when he hangs still, shaken by the air past the barrier. Metres (his right, his up,
    /// back) and a turn in his body's axes.
    pub fn body_off(&self, t: f64, rough: f64) -> (DVec3, DQuat) {
        let w = self.hanging;
        let slow = |hz: f64, lane: u32| noise(t * hz, lane);
        let off = DVec3::new(0.03 * slow(0.31, 41), 0.055 * (t * 1.25).sin() + 0.03 * slow(0.43, 42), 0.025 * slow(0.27, 43)) * w;
        let sway = DVec3::new(0.022 * (t * 1.25 + 0.9).sin() + 0.012 * slow(0.5, 44), 0.02 * slow(0.23, 45), 0.024 * slow(0.37, 46)) * w;
        let k = 0.011 * smooth(0.0, 1.0, rough);
        let shiver = DVec3::new(noise(t * 27.0, 51), noise(t * 23.0, 52), noise(t * 31.0, 53)) * k;
        (off + shiver * 0.6, DQuat::from_euler(EulerRot::YXZ, sway.y + shiver.y, sway.x + shiver.x, sway.z + shiver.z * 1.6))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(vel: DVec3) -> FeelIn {
        FeelIn { dt: 1.0 / 60.0, vel, up: DVec3::Y, flying: true, hanging: 0.0, charge: 0.0, fov: 0.0, dist: 7.0 }
    }

    #[test]
    fn he_tears_away_from_the_camera_and_it_catches_up() {
        for hz in [30.0, 60.0, 144.0, 240.0] {
            let mut f = Feel::default();
            let dt = 1.0 / hz;
            f.step(&FeelIn { dt, ..input(DVec3::X * 60.0) });
            f.shove(DVec3::X * -60.0);
            let mut most = 0.0f64;
            for _ in 0..(3.0 * hz) as usize {
                f.step(&FeelIn { dt, ..input(DVec3::X * 60.0) });
                most = most.max(-f.lag.x);
            }
            assert!((2.0..tune::LAG_MOST_M + 1e-6).contains(&most), "{hz} Hz: {most} m behind");
            assert!(f.lag.length() < 0.02, "{hz} Hz: {} m left", f.lag.length());
        }
    }

    /// Braking hard the camera runs up on him, never through him.
    #[test]
    fn it_never_goes_through_him() {
        let mut f = Feel::default();
        f.step(&input(DVec3::X * 3000.0));
        f.shove(DVec3::X * 500.0);
        for _ in 0..30 {
            f.step(&input(DVec3::ZERO));
            let back = DVec3::new(-6.0, 1.0, 0.0);
            let at = back + f.camera_off(back);
            assert!(at.dot(back.normalize()) > 0.6 * back.length(), "{at}");
        }
    }

    #[test]
    fn he_banks_into_a_turn_and_flares_to_brake() {
        let mut f = Feel::default();
        // Turning right (from -Z towards +X): over to his right.
        for k in 0..40 {
            let a = k as f64 * 0.02;
            f.step(&input(DVec3::new(a.sin(), 0.0, -a.cos()) * 200.0));
        }
        assert!(f.bank > 0.4, "{}", f.bank);
        assert!(f.view_turn(0.0, 0.0, 0.0).z < 0.0);
        let mut f = Feel::default();
        let mut v = 200.0;
        for _ in 0..30 {
            v *= 0.5f64.powf(1.0 / 60.0 / tune::S_BRAKE_HALF_S);
            f.step(&input(DVec3::X * v));
        }
        assert!(f.flare > 0.15, "{}", f.flare);
        // Straight and steady: neither.
        for _ in 0..200 {
            f.step(&input(DVec3::X * v));
        }
        assert!(f.flare.abs() < 0.01 && f.bank.abs() < 0.01);
    }

    /// How far off the middle of the view he swings (degrees) and how far he banks, at the most, while the view turns by `yaw(t)` (degrees,
    /// `t` s) and he steers after it at `speed`, `steer` a second.
    fn swing(speed: f64, steer: f64, yaw: impl Fn(f64) -> f64) -> (f64, f64) {
        let (dt, mut f, mut v, mut ramp) = (1.0 / 60.0, Feel::default(), DVec3::NEG_Z * speed, 0.0);
        f.step(&input(v));
        let (mut off, mut bank) = (0.0f64, 0.0f64);
        for k in 0..240 {
            let aim = DQuat::from_rotation_y(-yaw(k as f64 * dt).to_radians());
            v = crate::viltrumite::controls::fast_step(v, &mut ramp, aim * DVec3::NEG_Z, false, false, false, steer, f64::MAX, dt);
            f.step(&FeelIn { dt, ..input(v) });
            let back = crate::viltrumite::camera::offset(aim, 7.0);
            off = off.max((back + f.camera_off(back)).angle_between(back).to_degrees());
            bank = bank.max(f.bank.abs().to_degrees());
        }
        (off, bank)
    }

    /// The user, 2026-12-25: "I would just barely move my mouse while flying, and the Viltrumite's body will just whip around the camera".
    /// A nudge of the mouse moves him by less than the nudge, however fast he goes and with every boost stacked.
    #[test]
    fn a_nudge_of_the_mouse_doesnt_throw_him_about() {
        let stacked = tune::STEER_SUPER * (1.0 + tune::STEER_STACK * tune::STACKS_MAX as f64);
        for speed in [60.0, 300.0, 3e3, 3e4, 3e6, 3e10] {
            for steer in [tune::STEER_FAST, stacked] {
                let (off, bank) = swing(speed, steer, |t| 2.0 * (t * 30.0).min(1.0));
                println!("{speed:e} m/s, steer {steer:.1}: a nudge of 2 degrees: {off:.2} off, {bank:.2} banked");
                let (off_w, bank_w) = swing(speed, steer, |t| 1.5 * (t * 9.0).sin());
                println!("    a wiggle of 1.5 degrees: {off_w:.2} off, {bank_w:.2} banked");
                assert!(off < 1.0 && bank < 4.0 && off_w < 1.0 && bank_w < 4.0, "{speed:e} m/s, steer {steer}: {off} {bank} {off_w} {bank_w}");
            }
        }
        // A real turn still has its weight.
        let (off, bank) = swing(3e3, tune::STEER_FAST, |t| 90.0 * (t * 2.0).min(1.0));
        println!("a hard turn: {off:.2} off, {bank:.2} banked");
        assert!((3.0..14.0).contains(&off) && bank > 30.0, "{off} {bank}");
    }

    #[test]
    fn the_noise_is_smooth_and_stays_in_its_range() {
        let mut last = noise(0.0, 5);
        for i in 1..20_000 {
            let n = noise(i as f64 * 0.01, 5);
            assert!(n.abs() <= 1.0 && (n - last).abs() < 0.06, "{i}: {last} to {n}");
            last = n;
        }
        assert!((0..50).any(|i| (noise(i as f64 + 0.5, 1) - noise(i as f64 + 0.5, 2)).abs() > 0.3));
    }
}
