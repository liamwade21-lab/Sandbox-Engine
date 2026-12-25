//! The controls as in the user's own Viltrumite mod (the user, 2026-11-07: "i want the controls to be how it is in
//! C:\Users\liamw\Desktop\Viltrumite"; its `Flight.cs`, `Stacks.cs`, `Combat.cs`): Space taps (take off, drop) and charges (a
//! launch, a boost stack past the barrier), W twice for fast flight and S twice back to a hover, W and S its speed, Ctrl a dive,
//! Shift and W twice a super run, the left button a combo and a charged punch. Pure logic here; `hero.rs` drives it.

use bevy::math::DVec3;

use super::air::Flow;
use super::hero::{ramp_speed, ramp_time, slerp_dir};
use super::tune;

/// Space held: a tap if let go before `TAP_S`, else a charge filling over `full_s`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpaceHold {
    /// When it went down (his clock), while it's down.
    pub down_at: Option<f64>,
    pub charging: bool,
    /// 0..1.
    pub charge: f64,
}

/// What Space did this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpaceEvent {
    Idle,
    /// Held past a tap: the charge begins.
    Started,
    Charging,
    /// Let go before `TAP_S`.
    Tap,
    /// Let go while charging, at this charge.
    Release(f64),
}

impl SpaceHold {
    pub fn step(&mut self, pressed: bool, held: bool, now: f64, dt: f64, full_s: f64) -> SpaceEvent {
        if pressed {
            *self = SpaceHold { down_at: Some(now), charging: false, charge: 0.0 };
        }
        let Some(at) = self.down_at else { return SpaceEvent::Idle };
        if held {
            if now - at < tune::TAP_S {
                return SpaceEvent::Idle;
            }
            let started = !self.charging;
            self.charging = true;
            self.charge = (self.charge + dt / full_s.max(1e-3)).min(1.0);
            return if started { SpaceEvent::Started } else { SpaceEvent::Charging };
        }
        let was = *self;
        *self = SpaceHold::default();
        if was.charging { SpaceEvent::Release(was.charge) } else { SpaceEvent::Tap }
    }

    /// Whatever it was doing, nothing.
    pub fn cancel(&mut self) {
        *self = SpaceHold::default();
    }
}

/// A press that comes within `DOUBLE_TAP_S` of the last: the second of a double tap (and the next press starts afresh).
pub fn double_tap(last: &mut f64, pressed: bool, now: f64) -> bool {
    if !pressed {
        return false;
    }
    let twice = now - *last <= tune::DOUBLE_TAP_S;
    *last = if twice { f64::NEG_INFINITY } else { now };
    twice
}

/// The speed of sound here, or the reference one out of the air (the launch's top and the stacks go by it everywhere).
pub fn sound_speed(flow: &Flow) -> f64 {
    if flow.in_air() { flow.air.sound_speed } else { tune::SOUND_REF_MS }
}

/// Past the barrier for the controls: Mach 1 in air, or the reference speed of sound out of it.
pub fn supersonic(flow: &Flow, speed: f64) -> bool {
    if flow.in_air() { flow.mach >= 1.0 } else { speed >= tune::SOUND_REF_MS }
}

/// A charged launch from `from` m/s: towards `LAUNCH_TOP_MACH` times the speed of sound by the charge (a full one breaks the barrier).
pub fn launch_speed(from: f64, charge: f64, sound: f64) -> f64 {
    let from = from.max(tune::FAST_MIN_MS);
    let top = (tune::LAUNCH_TOP_MACH * sound).max(from);
    from + charge.clamp(0.0, 1.0) * (top - from)
}

/// Fast flight's share of its range at `speed` (0 at `FAST_MIN_MS`, 1 at the launch's top): the camera's widening, the loops.
pub fn speed_share(speed: f64, sound: f64) -> f64 {
    let top = tune::LAUNCH_TOP_MACH * sound;
    ((speed.max(1.0) / tune::FAST_MIN_MS).ln() / (top / tune::FAST_MIN_MS).ln()).clamp(0.0, 1.0)
}

/// How loud the sea he beats into spray is (0..1), `height` m over it: louder the lower he is and the faster, until he outruns the sound.
pub fn skim_loud(height: f64, speed: f64, mach: f64) -> f64 {
    let ((from, to), (sound, gone, left)) = (tune::SKIM_LOUD_MS, tune::SKIM_OUTRUN);
    let low = (1.0 - height / tune::SKIM_HIGH_M).clamp(0.0, 1.0).powf(tune::SKIM_LOUD_POWER);
    let outrun = (1.0 - (1.0 - left) * super::smooth(sound, gone, mach)) * (gone / mach.max(gone)).sqrt();
    low * super::smooth(from, to, speed) * outrun
}

/// How much the boost stacks lift the speed cap: `STACK_FACTOR` a stack, as each multiplies his speed (near a planet the cap is
/// 30 km/s, and without this it braked a stack's speed straight back).
pub fn stack_lift(stacks: u32) -> f64 {
    tune::STACK_FACTOR.powi(stacks.min(tune::STACKS_MAX) as i32)
}

/// The steady buffet past the barrier in air (the user, 2026-11-07: "a bit of a shake/camera effect to visualize
/// the speed when he is going super sonic"): 0 under `BUFFET_MACH.0`, 1 from `.1`, by how much air there is, more by the stacks.
pub fn buffet(flow: &Flow, stacks: u32) -> f64 {
    if !flow.in_air() || flow.air.pressure_pa <= 0.0 {
        return 0.0;
    }
    let smooth = |x: f64| x * x * (3.0 - 2.0 * x);
    let (m0, m1) = tune::BUFFET_MACH;
    let mach = smooth(((flow.mach - m0) / (m1 - m0)).clamp(0.0, 1.0));
    let (p0, p1) = (tune::BUFFET_AIR_PA.0.log10(), tune::BUFFET_AIR_PA.1.log10());
    let air = smooth(((flow.air.pressure_pa.log10() - p0) / (p1 - p0)).clamp(0.0, 1.0));
    mach * air * (1.0 + tune::BUFFET_STACK * stacks.min(tune::STACKS_MAX) as f64)
}

/// Fast flight one step on (frame-relative velocity, universe axes): the heading turns towards the look at `steer` (1/s); W climbs the
/// speed ramp (300 m/s in a second, 30 km/s in six, then doubling: `RAMP`), S halves it every `S_BRAKE_HALF_S`, neither holds it;
/// never past `cap`. `w_edge`: W pressed this frame (the ramp goes on from the speed he has).
pub fn fast_step(v: DVec3, ramp_t: &mut f64, aim: DVec3, w: bool, w_edge: bool, s: bool, steer: f64, cap: f64, dt: f64) -> DVec3 {
    let speed = v.length();
    let dir = slerp_dir(v.try_normalize().unwrap_or(aim), aim, 1.0 - (-steer * dt).exp());
    let mut new_speed = speed;
    if w && !s {
        if w_edge {
            *ramp_t = ramp_time(speed);
        }
        *ramp_t = (*ramp_t + dt).min(ramp_time(cap));
        let target = ramp_speed(*ramp_t + tune::RAMP_TAU_S).min(cap);
        if target > speed {
            new_speed = speed + (target - speed) * (1.0 - (-dt / tune::RAMP_TAU_S).exp());
        }
    }
    if s {
        new_speed *= 0.5f64.powf(dt / tune::S_BRAKE_HALF_S);
    }
    if new_speed > cap {
        new_speed = cap + (new_speed - cap) * (-dt / tune::CAP_BRAKE_TAU_S).exp();
    }
    dir * new_speed.min(tune::GUARD_MS)
}

/// The dive one step on: turning straight down (`down`, unit) at `DIVE_TURN`, gaining `DIVE_ACCEL`, never past `cap`.
pub fn dive_step(v: DVec3, down: DVec3, cap: f64, dt: f64) -> DVec3 {
    let speed = v.length();
    let dir = slerp_dir(v.try_normalize().unwrap_or(down), down, 1.0 - (-tune::DIVE_TURN * dt).exp());
    dir * if speed < cap { (speed + tune::DIVE_ACCEL * dt).min(cap) } else { speed }
}

/// A ground launch's heading: the look, at least `LAUNCH_MIN_UP_DEG` over the level (`up` the local vertical, unit).
pub fn launch_dir(aim: DVec3, up: DVec3) -> DVec3 {
    let flat = (aim - up * aim.dot(up)).try_normalize();
    let min = tune::LAUNCH_MIN_UP_DEG.to_radians();
    let pitch = aim.dot(up).clamp(-1.0, 1.0).asin();
    match flat {
        Some(f) if pitch < min => (f * min.cos() + up * min.sin()).normalize(),
        Some(_) => aim,
        None => up,
    }
}

/// The punch's charge (0..1): held from `PUNCH_CHARGE_S` (0) to `PUNCH_FULL_S` (1).
pub fn punch_charge(held: f64) -> f64 {
    ((held - tune::PUNCH_CHARGE_S) / (tune::PUNCH_FULL_S - tune::PUNCH_CHARGE_S)).clamp(0.0, 1.0)
}

/// The line of keys at the bottom of the screen, as the user's mod has it ("Key:Action|..."). `locked`: on a target (`lock.rs`).
#[allow(clippy::too_many_arguments)]
pub fn prompt(state: super::hero::State, fast: bool, dive: bool, super_on: bool, stacks: u32, charging: bool, super_run: bool, locked: bool) -> String {
    use super::hero::State;
    let off = "|Tab:Menus";
    if locked && !charging && !dive && matches!(state, State::Hover | State::Flight) {
        let stack = if fast && super_on && stacks < tune::STACKS_MAX { "|Hold Space (full):Stack" } else { "" };
        let left = if fast && super_on { "Select" } else { "Punch" };
        return format!("Hold W:Fly to target|S:Brake|G:Release{stack}|LMB:{left}{off}");
    }
    match state {
        _ if charging => "Release Space:Launch".to_string(),
        State::Grounded | State::Land | State::HardLanding if super_run => "Hold Shift+W:Super run|Mouse:Steer|Let go:Stop|Space:Fast flight".to_string() + off,
        State::Grounded | State::Land | State::HardLanding => {
            "Space:Fly (hold: launch)|Ctrl+Space:Jump|Shift+W:Run|Shift+2xW:Super run|LMB:Punch (hold: charge)|RMB:Thunderclap".to_string() + off
        }
        State::Flight if dive => "Release Ctrl:Pull up".to_string(),
        State::Flight if fast && super_on => {
            let stack = if stacks >= tune::STACKS_MAX { "|Max stacks".to_string() } else { format!("|Hold Space (full):Stack {}/{}", stacks + 1, tune::STACKS_MAX) };
            format!("W/S:Speed|Ctrl:Dive|2xS:Hover{stack}|LMB:Select|G:Lock on{off}")
        }
        State::Flight if fast => "W/S:Speed|Ctrl:Dive|2xS:Hover|Hold Space:Boost|LMB:Punch".to_string() + off,
        State::Hover | State::Flight => "WASD:Move|2xW:Fast|Hold Space:Boost|Space:Drop|Ctrl:Down|LMB:Punch|RMB:Thunderclap".to_string() + off,
        State::Falling | State::Jump => "Space:Hover".to_string() + off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The user, 2026-12-25: over an ocean "the water audio is loud and doesn't fade in or fade away relative to the distance and speed".
    #[test]
    fn the_sea_under_him_fades_with_height_and_speed() {
        let loud = |h: f64, v: f64| skim_loud(h, v, v / 340.0);
        // From nothing at the top of its reach and at its slowest, never a jump.
        assert!(loud(tune::SKIM_HIGH_M, 300.0) == 0.0 && loud(3.0, 130.0) == 0.0);
        for k in 0..300 {
            let (h, v) = (k as f64 * 0.1, 100.0 + k as f64 * 10.0);
            assert!(loud(h, 300.0) > loud(h + 0.1, 300.0) && loud(h, 300.0) - loud(h + 0.1, 300.0) < 0.01, "{h} m");
            assert!((loud(3.0, v + 10.0) - loud(3.0, v)).abs() < 0.1, "{v} m/s");
        }
        // Loudest a little under the speed of sound; past it he leaves it behind.
        assert!(loud(3.0, 270.0) > 0.5 && loud(3.0, 270.0) > 2.0 * loud(3.0, 180.0));
        assert!(loud(3.0, 600.0) < 0.5 * loud(3.0, 270.0) && loud(3.0, 5000.0) < 0.5 * loud(3.0, 600.0));
    }

    #[test]
    fn a_tap_and_a_charge() {
        let mut h = SpaceHold::default();
        let dt = 1.0 / 60.0;
        assert_eq!(h.step(true, true, 0.0, dt, 1.4), SpaceEvent::Idle);
        assert_eq!(h.step(false, false, 0.1, dt, 1.4), SpaceEvent::Tap);
        // Held: a charge from TAP_S, full after `full_s` more, let go.
        h.step(true, true, 1.0, dt, 1.4);
        let mut t = 1.0;
        let mut started = 0;
        while t < 1.0 + tune::TAP_S + 1.5 {
            t += dt;
            if h.step(false, true, t, dt, 1.4) == SpaceEvent::Started {
                started += 1;
            }
        }
        assert_eq!(started, 1);
        assert_eq!(h.step(false, false, t + dt, dt, 1.4), SpaceEvent::Release(1.0));
        assert_eq!(h.step(false, false, t + 2.0 * dt, dt, 1.4), SpaceEvent::Idle);
    }

    #[test]
    fn a_double_tap_is_two_presses_close_together() {
        let mut last = f64::NEG_INFINITY;
        assert!(!double_tap(&mut last, true, 1.0));
        assert!(double_tap(&mut last, true, 1.2));
        // A third right after starts again.
        assert!(!double_tap(&mut last, true, 1.3));
        assert!(!double_tap(&mut last, true, 2.0));
    }

    #[test]
    fn a_full_launch_breaks_the_barrier() {
        let sound = 340.0;
        assert!(launch_speed(0.0, 1.0, sound) > sound);
        assert_eq!(launch_speed(0.0, 0.0, sound), tune::FAST_MIN_MS);
        // From faster than the top, no loss.
        assert_eq!(launch_speed(2000.0, 1.0, sound), 2000.0);
    }

    #[test]
    fn w_climbs_s_brakes_none_holds() {
        let dt = 1.0 / 60.0;
        let aim = DVec3::X;
        let mut t = 0.0;
        let mut v = DVec3::X * 100.0;
        for _ in 0..60 {
            v = fast_step(v, &mut t, aim, false, false, false, 3.2, 30_000.0, dt);
        }
        assert!((v.length() - 100.0).abs() < 1e-6, "{v}");
        let mut v2 = v;
        for i in 0..60 {
            v2 = fast_step(v2, &mut t, aim, true, i == 0, false, 3.2, 30_000.0, dt);
        }
        assert!(v2.length() > 250.0, "{}", v2.length());
        let mut v3 = v2;
        for _ in 0..60 {
            v3 = fast_step(v3, &mut t, aim, false, false, true, 3.2, 30_000.0, dt);
        }
        assert!(v3.length() < v2.length() * 0.2, "{}", v3.length());
    }

    /// Fast flight with W held from `from` m/s (pressed on the first frame), the speed at the given times.
    fn climb(from: f64, cap: f64, times: &[f64]) -> Vec<f64> {
        let dt = 1.0 / 60.0;
        let (mut v, mut ramp, mut t) = (DVec3::NEG_Z * from, 0.0, 0.0);
        let mut out = Vec::new();
        for &want in times {
            while t < want - dt / 2.0 {
                v = fast_step(v, &mut ramp, DVec3::NEG_Z, true, t == 0.0, false, tune::STEER_FAST, cap, dt);
                t += dt;
            }
            out.push(v.length());
        }
        out
    }

    fn near(v: f64, want: f64, share: f64) -> bool {
        (v / want - 1.0).abs() < share
    }

    /// The spec's table, within 25 %: 300 m/s at 1 s, 3 km/s at 3 s, 30 km/s at 6 s. (The ramp was Shift's in slow flight
    /// until the user's own controls; these tests came with it from `hero.rs`.)
    #[test]
    fn the_ramp_is_what_the_spec_says() {
        let got = climb(0.0, tune::GUARD_MS, &[1.0, 3.0, 6.0]);
        assert!(near(got[0], 300.0, 0.25), "{got:?}");
        assert!(near(got[1], 3_000.0, 0.25), "{got:?}");
        assert!(near(got[2], 30_000.0, 0.25), "{got:?}");
    }

    /// In space: x2 per second beyond the ramp. c about 13 s after it, 1000 c about 23 s after it.
    #[test]
    fn the_space_ramp_doubles() {
        let got = climb(0.0, tune::GUARD_MS, &[6.0, 6.0 + 13.3, 6.0 + 23.3]);
        assert!(near(got[1], 3.0e8, 0.3), "{got:?}");
        assert!(near(got[2], 3.0e11, 0.3), "{got:?}");
    }

    #[test]
    fn the_cap_in_air_stops_the_ramp_at_30_km_s() {
        let got = climb(0.0, tune::CAP_AIR_MS, &[6.0, 10.0, 20.0]);
        assert!(got[1] <= tune::CAP_AIR_MS * 1.001 && got[2] <= tune::CAP_AIR_MS * 1.001, "{got:?}");
        assert!(got[2] > tune::CAP_AIR_MS * 0.99, "{got:?}");
    }

    #[test]
    fn over_a_cap_fast_flight_brakes_with_its_time_constant() {
        let got = climb(1e8, 1e7, &[tune::CAP_BRAKE_TAU_S, 0.4, 2.0]);
        let e = (1e8 - 1e7) * (-1.0f64).exp() + 1e7;
        assert!(near(got[0], e, 0.05), "{got:?} against {e}");
        assert!(near(got[2], 1e7, 0.01), "{got:?}");
    }

    /// The cap in space eases him in: flying flat out at a body from far off, he arrives at the cap in air's speed, not
    /// at many times the speed of light. (With the spec's brake of 0.2 s he reached the ground at 2 c.)
    #[test]
    fn the_cap_in_space_eases_him_in() {
        use super::super::hero::cap_at;
        let dt = 1.0 / 60.0;
        let (mut v, mut ramp, mut d) = (DVec3::NEG_Z * 1.0e9, 0.0, 3.0e9f64);
        let mut most = 0.0f64;
        while d > 0.0 {
            v = fast_step(v, &mut ramp, DVec3::NEG_Z, true, false, false, tune::STEER_FAST, cap_at(None, d), dt);
            d -= v.length() * dt;
            // Never far over the cap where he is, once he's been braked to it.
            if d < 1.0e8 {
                most = most.max(v.length() / cap_at(None, d.max(0.0)));
            }
        }
        assert!(v.length() < tune::CAP_AIR_MS * 1.5, "hit at {} m/s", v.length());
        assert!(most < 2.0, "{most} x the cap");
    }

    #[test]
    fn leaving_the_air_at_full_speed_is_not_a_jump() {
        // A long stretch at the air's cap with W held, then the cap lifts.
        let dt = 1.0 / 60.0;
        let (mut v, mut ramp) = (DVec3::NEG_Z, 0.0);
        for k in 0..1200 {
            v = fast_step(v, &mut ramp, DVec3::NEG_Z, true, k == 0, false, tune::STEER_FAST, tune::CAP_AIR_MS, dt);
        }
        let before = v.length();
        v = fast_step(v, &mut ramp, DVec3::NEG_Z, true, false, false, tune::STEER_FAST, tune::GUARD_MS, dt);
        assert!(v.length() < before * 1.05, "{} after {before}", v.length());
    }

    /// With no key held fast flight keeps its speed, turning to where he looks.
    #[test]
    fn steering_at_speed_keeps_it() {
        let dt = 1.0 / 60.0;
        let (mut v, mut ramp) = (DVec3::NEG_Z * 3000.0, 0.0);
        let look = DVec3::new(0.0, 0.5f64.sqrt(), -(0.5f64.sqrt()));
        for k in 0..300 {
            v = fast_step(v, &mut ramp, look, false, false, false, tune::STEER_FAST, tune::GUARD_MS, dt);
            // (One second and five: the speed W left him with.)
            assert!(k != 59 || near(v.length(), 3000.0, 1e-3), "{v}");
        }
        assert!(near(v.length(), 3000.0, 1e-3), "{v}");
        assert!(v.normalize().dot(look) > 0.999, "{v}");
    }

    #[test]
    fn a_ground_launch_goes_up_at_least_fifteen_degrees() {
        let up = DVec3::Y;
        let d = launch_dir(DVec3::X, up);
        assert!((d.dot(up).asin().to_degrees() - tune::LAUNCH_MIN_UP_DEG).abs() < 1e-9);
        let steep = DVec3::new(1.0, 2.0, 0.0).normalize();
        assert_eq!(launch_dir(steep, up), steep);
    }

    #[test]
    fn stacks_lift_the_cap_as_they_lift_the_speed() {
        assert_eq!(stack_lift(0), 1.0);
        assert!((stack_lift(2) - tune::STACK_FACTOR * tune::STACK_FACTOR).abs() < 1e-12);
        assert_eq!(stack_lift(99), stack_lift(tune::STACKS_MAX));
        // At the air's cap a stack's speed stays: fast flight with no key held keeps it.
        let cap = tune::CAP_AIR_MS * stack_lift(1);
        let mut t = 0.0;
        let v = fast_step(DVec3::X * tune::CAP_AIR_MS * tune::STACK_FACTOR, &mut t, DVec3::X, false, false, false, 3.2, cap, 1.0 / 60.0);
        assert!((v.length() - cap).abs() < 1e-6, "{}", v.length());
    }

    #[test]
    fn the_buffet_starts_at_the_barrier_in_air() {
        use super::super::air::AirSample;
        let at = |mach: f64, p: f64, stacks| {
            let flow = Flow { mach, air: AirSample { pressure_pa: p, density: 1.0, sound_speed: 340.0, ..Default::default() }, ..Default::default() };
            buffet(&flow, stacks)
        };
        assert_eq!(at(0.5, 1e5, 0), 0.0);
        assert!(at(1.5, 1e5, 0) > 0.0 && at(1.5, 1e5, 0) < 1.0);
        assert_eq!(at(5.0, 1e5, 0), 1.0);
        assert!(at(5.0, 1e5, 3) > 1.0);
        // Thin air, less; vacuum, none.
        assert!(at(5.0, 100.0, 0) < 1.0);
        assert_eq!(buffet(&Flow::vacuum(3000.0), 0), 0.0);
    }

    #[test]
    fn the_dive_turns_down_and_speeds_up() {
        let mut v = DVec3::X * 100.0;
        for _ in 0..120 {
            v = dive_step(v, DVec3::NEG_Y, 30_000.0, 1.0 / 60.0);
        }
        assert!(v.normalize().dot(DVec3::NEG_Y) > 0.99 && v.length() > 155.0, "{v}");
    }
}
