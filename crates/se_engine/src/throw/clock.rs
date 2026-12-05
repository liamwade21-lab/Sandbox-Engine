//! A collision's clock: keeps its world's time on the game's (architecture-throw.md B3, "A world follows the game
//! clock"). Pure, no Bevy; tested with a fake world that keeps US's rules.
//!
//! US's clock rules, which stay: a frame advances `speed × frame time` with the speed given in the PREVIOUS frame; a
//! frame's time is capped at 0.1 s (`usim::config::MAXIMUM_DELTA_TIME`, in f32); a world's first two frames advance
//! 1e-5 s; speed 0 (or a frame time of 0) is a pause; a world out of substep budget advances less than asked.
//!
//! The clock keeps the game time that has passed since the collision started (the Julian date's forward steps while the
//! collision was not frozen) and the world's own (what its frames really advanced). Each frame it picks the speed that
//! makes the world's NEXT frame cover what is still missing after this one plus that frame's own game time, predicted as
//! long as this frame. So whatever a frame loses (the first frames, a speed arriving a frame late, a throw made while
//! paused, a frame over 0.1 s, a frame time that changed) is asked for again on the next frame and never piles up. While
//! frozen the world gets no time, and the speed it is given is the one the game will run at when it unfreezes, so a
//! resume loses nothing. A world lags only while its budget cannot cover what it is asked: [`WorldClock::lag_s`].
//!
//! The other way round, the speed given last frame can be too high for this one (the game slowed down, or this frame
//! is shorter than the last): the world would run ahead and could only wait for the game, a whole frame of the old
//! speed (1,667 s after going from 100,000x to 1x, half an hour of waiting). So this frame's time is then shortened to
//! cover what is owed and no more; US reads the frame time only for `DesiredDelta`, and the smoothed frame time (which
//! eases radii by real time) stays the real one.

use se_core::usim::config::MAXIMUM_DELTA_TIME;

/// One collision's game time and world time.
#[derive(Clone, Copy, Debug)]
pub struct WorldClock {
    /// The game's Julian date last frame.
    jd: f64,
    /// Game seconds passed since the start while the collision was not frozen.
    game_s: f64,
    /// Seconds the world's frames really advanced.
    world_s: f64,
    /// The speed given last frame, which the world runs this frame at.
    speed: f64,
}

/// What a world is given for one frame (`FrameInput::delta_time`, `smooth_delta_time` and `speed`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ask {
    pub delta_time: f32,
    pub smooth_delta_time: f32,
    pub speed: f64,
}

impl WorldClock {
    /// A clock started at the game's `jd`, for a world made with `speed` (`UsWorld::new`), which its first frame uses.
    pub fn new(jd: f64, speed: f64) -> WorldClock {
        WorldClock { jd, game_s: 0.0, world_s: 0.0, speed: if speed.is_finite() && speed > 0.0 { speed } else { 0.0 } }
    }

    /// This frame's inputs: the game clock is now at `jd` and runs at `rate` sim seconds per real second; `frozen`
    /// (paused, or running backwards, which US cannot) gives the world no time at all; the frame lasts `dt` seconds.
    pub fn ask(&mut self, jd: f64, rate: f64, frozen: bool, dt: f32) -> Ask {
        let step = (jd - self.jd) * 86_400.0;
        if !frozen && step > 0.0 {
            self.game_s += step;
        }
        self.jd = jd;
        let smooth_delta_time = if frozen || !(dt > 0.0) { 0.0 } else { dt };
        // This frame runs at last frame's speed; never further than the game is ahead of the world.
        let owed = self.game_s - self.world_s;
        let delta_time = if self.speed * capped(smooth_delta_time) <= owed {
            smooth_delta_time
        } else if owed > 0.0 {
            ((owed / self.speed) as f32).min(smooth_delta_time)
        } else {
            0.0
        };
        let missing = owed - self.speed * capped(delta_time);
        // The next frame predicted as long as this one, at the game's speed now.
        let next = capped(dt);
        let next_game = if rate > 0.0 { rate * dt as f64 } else { 0.0 };
        let speed = if next > 0.0 { (missing + next_game) / next } else { rate };
        self.speed = if speed.is_finite() && speed > 0.0 { speed } else { 0.0 };
        Ask { delta_time, smooth_delta_time, speed: self.speed }
    }

    /// What the world's frame really advanced (`FrameOutput::advance_time`).
    pub fn ran(&mut self, advance_time: f64) {
        if advance_time.is_finite() && advance_time > 0.0 {
            self.world_s += advance_time;
        }
    }

    /// How far the world is behind the game (s): what its budget could not cover yet.
    pub fn lag_s(&self) -> f64 {
        self.game_s - self.world_s
    }

    pub fn game_s(&self) -> f64 {
        self.game_s
    }

    pub fn world_s(&self) -> f64 {
        self.world_s
    }
}

/// A frame time as US's frame takes it: capped at 0.1 s in f32, then widened (`step_frame`, `configuration_system`).
fn capped(dt: f32) -> f64 {
    if dt > 0.0 { dt.min(MAXIMUM_DELTA_TIME) as f64 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A world that keeps US's clock rules: the speed it is given is used the frame after, the frame time is capped,
    /// its first two frames that run advance 1e-5 s, and `budget` (when set) caps what one frame covers.
    struct Fake {
        speed: f64,
        ran_frames: u32,
        budget: Option<f64>,
    }

    impl Fake {
        fn step(&mut self, ask: Ask) -> f64 {
            let desired = self.speed * capped(ask.delta_time);
            self.speed = ask.speed;
            if desired == 0.0 {
                return 0.0;
            }
            self.ran_frames += 1;
            if self.ran_frames <= 2 { 1e-5 } else { self.budget.map_or(desired, |b| desired.min(b)) }
        }
    }

    /// The game: its date advances as `universe.rs` `advance_time` does in real time, and the collision's world follows.
    struct Run {
        jd: f64,
        rate: f64,
        paused: bool,
        clock: WorldClock,
        world: Fake,
        /// The game seconds that passed while running forward, summed independently of the clock.
        game: f64,
        world_s: f64,
    }

    impl Run {
        fn new(rate: f64, paused: bool) -> Run {
            let jd = 2_461_000.5;
            let speed = if paused { 0.0 } else { rate };
            Run { jd, rate, paused, clock: WorldClock::new(jd, speed), world: Fake { speed, ran_frames: 0, budget: None }, game: 0.0, world_s: 0.0 }
        }

        /// One frame of `dt` seconds; returns the world's lag behind the game after it.
        fn frame(&mut self, dt: f32) -> f64 {
            let frozen = self.paused || !(self.rate > 0.0);
            if !self.paused {
                let before = self.jd;
                self.jd += dt as f64 * self.rate / 86_400.0;
                if !frozen {
                    self.game += (self.jd - before) * 86_400.0;
                }
            }
            let ask = self.clock.ask(self.jd, self.rate, frozen, dt);
            let adv = self.world.step(ask);
            self.clock.ran(adv);
            self.world_s += adv;
            assert_eq!(self.clock.world_s(), self.world_s);
            assert!((self.clock.game_s() - self.game).abs() < 1e-6 * self.game.max(1.0));
            self.game - self.world_s
        }

        fn frames(&mut self, n: usize, dt: f32) -> f64 {
            (0..n).map(|_| self.frame(dt)).last().unwrap_or(0.0)
        }
    }

    const DT: f32 = 1.0 / 60.0;

    /// Within rounding (a Julian date near 2.46e6 days steps in units of 4e-5 s): the world covered what the game did.
    fn level(lag: f64, game: f64) -> bool {
        lag.abs() <= 1e-4 + 1e-9 * game
    }

    #[test]
    fn the_first_frames_are_made_up_at_once() {
        let mut r = Run::new(100_000.0, false);
        let lags: Vec<f64> = (0..6).map(|_| r.frame(DT)).collect();
        // The first two frames advance 1e-5 s each; their loss is asked for on the frames after.
        assert!(lags[0] > 1000.0 && lags[1] > 1000.0, "{lags:?}");
        assert!(lags[3..].iter().all(|&l| level(l, r.game)), "{lags:?}");
        let lag = r.frames(3600, DT);
        assert!(level(lag, r.game), "{lag} s after {} s", r.game);
    }

    #[test]
    fn pauses_and_resumes_lose_nothing() {
        for rate in [1.0, 1000.0, 100_000.0] {
            let mut r = Run::new(rate, false);
            r.frames(30, DT);
            for _ in 0..3 {
                r.paused = true;
                let lag = r.frames(40, DT);
                assert!(level(lag, r.game), "paused at {rate}: {lag}");
                r.paused = false;
                // The resume frame itself is covered: the speed given while frozen was the game's.
                let lag = r.frame(DT);
                assert!(level(lag, r.game), "resumed at {rate}: {lag}");
                r.frames(20, DT);
            }
            assert!(level(r.frames(10, DT), r.game));
        }
    }

    #[test]
    fn speed_changes_cost_at_most_their_own_frame() {
        let mut r = Run::new(1000.0, false);
        r.frames(10, DT);
        for rate in [100_000.0, 10.0, 1.0, 50_000.0, 0.5] {
            let was = r.rate;
            r.rate = rate;
            // A new speed reaches the world a frame late: a faster game leaves the change frame behind by the
            // difference, no more; a slower one costs nothing (the frame's time is shortened, the world never runs ahead).
            let lag = r.frame(DT);
            assert!(level(lag - ((rate - was) * DT as f64).max(0.0), r.game), "{was} to {rate}: {lag}");
            assert!(level(r.frame(DT), r.game), "{was} to {rate}");
            r.frames(5, DT);
        }
    }

    #[test]
    fn long_frames_and_changing_frame_times_are_made_up() {
        let mut r = Run::new(100_000.0, false);
        r.frames(10, DT);
        // A frame over 0.1 s covers only 0.1 s of the speed; the next two make up the rest.
        let lag = r.frame(0.5);
        assert!(lag > 30_000.0, "{lag}");
        r.frame(DT);
        assert!(level(r.frame(DT), r.game));
        // A frame time that wanders: each frame is off by the change of frame time at most, and nothing piles up.
        for i in 0..200 {
            let dt = if i % 2 == 0 { 1.0 / 50.0 } else { 1.0 / 70.0 };
            let lag = r.frame(dt);
            assert!(lag.abs() <= 100_000.0 * (1.0 / 50.0 - 1.0 / 70.0) + 1e-3, "{lag}");
        }
        r.frame(DT);
        assert!(level(r.frame(DT), r.game));
    }

    #[test]
    fn a_world_lags_only_while_its_budget_is_short() {
        let mut r = Run::new(100_000.0, false);
        r.frames(10, DT);
        r.world.budget = Some(500.0);
        let lags: Vec<f64> = (0..20).map(|_| r.frame(DT)).collect();
        // The true lag grows while the budget is short, and is what the clock reports.
        assert!(lags.windows(2).all(|w| w[1] > w[0]), "{lags:?}");
        assert!((r.clock.lag_s() - lags[19]).abs() < 1e-6);
        r.world.budget = None;
        r.frame(DT);
        assert!(level(r.frame(DT), r.game));
    }

    #[test]
    fn a_throw_made_while_paused_and_backwards_time() {
        let mut r = Run::new(100_000.0, true);
        assert!(level(r.frames(60, DT), r.game) && r.game == 0.0);
        r.paused = false;
        r.frames(5, DT);
        assert!(level(r.frame(DT), r.game));
        // Running backwards freezes the world and adds no game time; forward again it carries on level.
        r.rate = -1000.0;
        let world = r.world_s;
        r.frames(30, DT);
        assert_eq!(r.world_s, world);
        r.rate = 1000.0;
        r.frame(DT);
        assert!(level(r.frame(DT), r.game));
    }
}
