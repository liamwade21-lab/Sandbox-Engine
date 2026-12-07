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
//! long as this frame, but never more than [`tune::CATCH_UP`] times what the game's speed asks for one frame (a frame
//! counting for at most [`tune::LONG_FRAME_S`]): the catch-up is spread (B3, decided 2026-12-07; making a lag up in one
//! frame handed the world frames of 1.8e6 s when the arrival guard let go, and US moves a fragment in one prediction step
//! a frame). So whatever a frame loses (the first frames, a speed arriving a frame late, a throw made while paused, a frame
//! over 0.1 s, a frame time that changed, the guard's frames) is asked for again over the next frames and never piles up
//! (while frames stay over 0.1 s the world falls behind, as US does, and makes it up once they shorten). While
//! frozen the world gets no time, and the speed it is given is the one the game will run at when it unfreezes, so a
//! resume loses nothing. A world lags (the true lag, [`WorldClock::lag_s`]) while its budget cannot cover what it is
//! asked, and while a spread catch-up is under way.
//!
//! The other way round, the speed given last frame can be too high for this one (the game slowed down, or this frame
//! is shorter than the last): the world would run ahead and could only wait for the game, a whole frame of the old
//! speed (1,667 s after going from 100,000x to 1x, half an hour of waiting). So this frame's time is then shortened to
//! cover what is owed and no more; US reads the frame time only for `DesiredDelta`, and the smoothed frame time (which
//! eases radii by real time) stays the real one.
//!
//! A date jump is not owed (the final review, part 1, (d)): when the game's date is set rather than run ([`is_date_jump`]),
//! the bridge re-bases the clock ([`WorldClock::rebase`]): the world does not simulate the jump, the lag is dropped, and
//! the target's turn is re-anchored to the catalog's at the new date (a 7-day jump used to leave a world 604,314 s
//! behind, made up 5 s a frame, its target drawn 5 to 8 degrees off).
//!
//! The arrival guard (ours, B3 "Corrections"): US looks for contact once a frame, so at a high time speed a fast body
//! can step right over its target. While a body is closing on the collision's main body, [`arrival_limit_s`] gives the
//! most time the coming frame may cover: what brings the body at most [`tune::ARRIVAL_SHARE`] of their combined radii
//! past the gap between their surfaces, at the fastest it can be moving by then. The frame's time is shortened to that
//! (as when the game slows down), so the world lags for those frames, the true lag that `throw state` and the panel show,
//! and the speeds it is given next make it up, spread, once nothing is closing any more.

use bevy::math::DVec3;
use se_core::usim::config::MAXIMUM_DELTA_TIME;

use super::tune;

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
    /// The arrival guard shortened this frame.
    pub guarded: bool,
}

impl WorldClock {
    /// A clock started at the game's `jd`, for a world made with `speed` (`UsWorld::new`), which its first frame uses.
    pub fn new(jd: f64, speed: f64) -> WorldClock {
        WorldClock { jd, game_s: 0.0, world_s: 0.0, speed: if speed.is_finite() && speed > 0.0 { speed } else { 0.0 } }
    }

    /// This frame's inputs: the game clock is now at `jd` and runs at `rate` sim seconds per real second; `frozen`
    /// (paused, or running backwards, which US cannot) gives the world no time at all; the frame lasts `dt` seconds;
    /// `limit_s`, the arrival guard's ([`arrival_limit_s`]), is the most world time this frame may cover.
    pub fn ask(&mut self, jd: f64, rate: f64, frozen: bool, dt: f32, limit_s: Option<f64>) -> Ask {
        let step = (jd - self.jd) * 86_400.0;
        if !frozen && step > 0.0 {
            self.game_s += step;
        }
        self.jd = jd;
        let smooth_delta_time = if frozen || !(dt > 0.0) { 0.0 } else { dt };
        // This frame runs at last frame's speed; never further than the game is ahead of the world, nor than the
        // catch-up's spread allows, nor than the guard allows.
        let owed = self.game_s - self.world_s;
        let spread = owed.min(catch_up_cap(rate, smooth_delta_time));
        let most = limit_s.map_or(spread, |l| spread.min(l));
        let delta_time = if self.speed * capped(smooth_delta_time) <= most {
            smooth_delta_time
        } else if most > 0.0 {
            let mut d = ((most / self.speed) as f32).min(smooth_delta_time);
            // The guard's limit is never passed: rounded down in f32 until it covers no more (what is owed is met to the
            // nearest f32, so the world neither runs ahead nor drops a rounding behind).
            while most < owed && d > 0.0 && self.speed * capped(d) > most {
                d = f32::from_bits(d.to_bits() - 1);
            }
            d
        } else {
            0.0
        };
        let missing = owed - self.speed * capped(delta_time);
        // The next frame predicted as long as this one, at the game's speed now; what it asks is spread.
        let next = capped(dt);
        let next_game = if rate > 0.0 { rate * dt as f64 } else { 0.0 };
        let speed = if next > 0.0 { (missing + next_game).min(catch_up_cap(rate, dt)) / next } else { rate };
        let guarded = most < spread && delta_time < smooth_delta_time;
        self.speed = if speed.is_finite() && speed > 0.0 { speed } else { 0.0 };
        Ask { delta_time, smooth_delta_time, speed: self.speed, guarded }
    }

    /// The game's date jumped to `jd` ([`is_date_jump`]): a jump is not owed, so the world does not simulate it and what
    /// it was behind is dropped; it is level with the game at the new date from now on. Returns the date the world had
    /// reached (the game's date it was level with), from which its target's turn is re-anchored to the catalog's at `jd`.
    pub fn rebase(&mut self, jd: f64) -> f64 {
        let reached = self.jd - self.lag_s() / 86_400.0;
        self.jd = jd;
        self.game_s = self.world_s;
        reached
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

/// Whether the game's date moving by `step_s` seconds since the last frame is a jump (the date set by hand, by a place,
/// a script or a session restored) and not its clock running at `rate` (`paused`: not running at all): more than
/// [`tune::DATE_JUMP`] times what the rate gives for [`tune::LONG_FRAME_S`], either way. The game has no signal of its
/// own for a date set (`tune.rs` says why this rule).
pub fn is_date_jump(step_s: f64, rate: f64, paused: bool) -> bool {
    let running = if paused { 0.0 } else { rate.abs() };
    step_s.abs() > tune::DATE_JUMP * running * tune::LONG_FRAME_S
}

/// The most world time one frame of `dt` real seconds may ask at the game's `rate`: [`tune::CATCH_UP`] times what the
/// game's speed asks for one frame, the frame counting for at most [`tune::LONG_FRAME_S`]; none while the game does not
/// run forward.
fn catch_up_cap(rate: f64, dt: f32) -> f64 {
    if rate > 0.0 && dt > 0.0 { tune::CATCH_UP * rate * (dt as f64).min(tune::LONG_FRAME_S) } else { 0.0 }
}

/// A frame time as US's frame takes it: capped at 0.1 s in f32, then widened (`step_frame`, `configuration_system`).
fn capped(dt: f32) -> f64 {
    if dt > 0.0 { dt.min(MAXIMUM_DELTA_TIME) as f64 } else { 0.0 }
}

/// A body the arrival guard watches, relative to the collision's main body: its place (m) and velocity (m/s), its
/// radius (m), and G times both bodies' masses (m³/s²).
#[derive(Clone, Copy, Debug)]
pub struct Approach {
    pub rel_m: DVec3,
    pub vel_ms: DVec3,
    pub radius_m: f64,
    pub gm: f64,
}

/// The arrival guard: the most time (s) the coming frame may cover so that no body closing on the main body (of radius
/// `main_radius_m`) travels more than [`tune::ARRIVAL_SHARE`] of their combined radii past the gap between their
/// surfaces (a body already touching, whichever way it moves: past touching, so a graze takes the same steps until it is
/// out again). Its speed is taken as the fastest it can have by then, falling from where it is to touching (energy kept),
/// so its own fall never outruns the limit. A body whose path (the two bodies alone) passes further than
/// [`tune::ARRIVAL_REACH`] combined radii from the centre cannot touch and is not watched (a fly-by, debris in orbit).
/// `None` when nothing closes in.
pub fn arrival_limit_s(main_radius_m: f64, approaches: impl IntoIterator<Item = Approach>) -> Option<f64> {
    let mut limit: Option<f64> = None;
    for a in approaches {
        let d = a.rel_m.length();
        let combined = main_radius_m + a.radius_m;
        let closing = a.rel_m.dot(a.vel_ms) < 0.0 && periapsis(a.rel_m, a.vel_ms, a.gm) < tune::ARRIVAL_REACH * combined;
        if !((closing || d < combined) && d.is_finite()) {
            continue;
        }
        let reach = (d - combined).max(0.0) + tune::ARRIVAL_SHARE * combined;
        let fall = if d > combined { 2.0 * a.gm.max(0.0) * (1.0 / combined - 1.0 / d) } else { 0.0 };
        let speed = (a.vel_ms.length_squared() + fall).sqrt();
        if speed > 0.0 && reach > 0.0 {
            let t = reach / speed;
            limit = Some(limit.map_or(t, |l: f64| l.min(t)));
        }
    }
    limit
}

/// The nearest a body at `r` moving at `v` (relative to the main body; `gm`: G times both masses) comes to the main
/// body's centre on its two-body path (m): the conic's periapsis, or with no gravity the straight line's closest point.
fn periapsis(r: DVec3, v: DVec3, gm: f64) -> f64 {
    let h = r.cross(v);
    if !(gm > 0.0) {
        return if v.length() > 0.0 { h.length() / v.length() } else { r.length() };
    }
    let e = (v.cross(h) / gm - r.normalize_or_zero()).length();
    h.length_squared() / gm / (1.0 + e)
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
        /// A body flying straight (no gravity) at a main body of [`MAIN_R`], for the arrival guard: its place and
        /// velocity relative to the main body and its radius; it merges (and is gone) once it touches.
        body: Option<(DVec3, DVec3, f64)>,
        /// The guard's limit and what the frame covered, each frame the body flew; where it was when first touching.
        guarded: Vec<(f64, f64)>,
        touched_at: Option<f64>,
        /// The date the bridge saw last frame, the date jumps it found, and the target's turn about its pole in its world
        /// (rad), which the catalog has at [`SPIN`] from the start date.
        seen_jd: f64,
        jumps: u32,
        turn: f64,
    }

    const MAIN_R: f64 = 6.371e6;
    /// Earth's spin (rad/s).
    const SPIN: f64 = 7.292e-5;

    impl Run {
        fn new(rate: f64, paused: bool) -> Run {
            let jd = 2_461_000.5;
            let speed = if paused { 0.0 } else { rate };
            Run {
                jd,
                rate,
                paused,
                clock: WorldClock::new(jd, speed),
                world: Fake { speed, ran_frames: 0, budget: None },
                game: 0.0,
                world_s: 0.0,
                body: None,
                guarded: Vec::new(),
                touched_at: None,
                seen_jd: jd,
                jumps: 0,
                turn: 0.0,
            }
        }

        /// The target's turn the catalog has at the date now (rad).
        fn catalog_turn(&self) -> f64 {
            SPIN * (self.jd - 2_461_000.5) * 86_400.0
        }

        /// The date set `days` on (or back) between two frames, as the `date` command does.
        fn jump(&mut self, days: f64) {
            self.jd += days;
        }

        /// The guard's limit for the body as it is now (none once it has merged).
        fn limit(&self) -> Option<f64> {
            let (rel_m, vel_ms, radius_m) = self.body?;
            arrival_limit_s(MAIN_R, [Approach { rel_m, vel_ms, radius_m, gm: 0.0 }])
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
            // The bridge: a date jump re-bases the clock, the lag is dropped and the turn re-anchored to the catalog's.
            if is_date_jump((self.jd - self.seen_jd) * 86_400.0, self.rate, self.paused) {
                let reached = self.clock.rebase(self.jd);
                self.turn += SPIN * (self.jd - reached) * 86_400.0;
                self.game = self.world_s;
                self.jumps += 1;
            }
            self.seen_jd = self.jd;
            let limit = self.limit();
            let ask = self.clock.ask(self.jd, self.rate, frozen, dt, limit);
            let adv = self.world.step(ask);
            // The spread: no frame covers more than the catch-up allows (none at all while frozen).
            let cap = if frozen { 0.0 } else { tune::CATCH_UP * self.rate * (dt as f64).min(tune::LONG_FRAME_S) };
            assert!(adv <= cap * (1.0 + 1e-9) + 1e-5, "a frame covered {adv} s, the spread allows {cap} s");
            self.clock.ran(adv);
            self.world_s += adv;
            self.turn += SPIN * adv;
            if let Some((p, v, r)) = self.body {
                self.guarded.push((limit.unwrap_or(f64::INFINITY), adv));
                let p = p + v * adv;
                if p.length() <= MAIN_R + r {
                    self.touched_at = Some(p.length());
                    self.body = None;
                } else {
                    self.body = Some((p, v, r));
                }
            }
            assert_eq!(self.clock.world_s(), self.world_s);
            assert!((self.clock.game_s() - self.game).abs() < 1e-6 * self.game.max(1.0));
            self.game - self.world_s
        }

        fn frames(&mut self, n: usize, dt: f32) -> f64 {
            (0..n).map(|_| self.frame(dt)).last().unwrap_or(0.0)
        }

        /// Whether the world is level with the game again within `n` frames of [`DT`].
        fn made_up_within(&mut self, n: usize) -> bool {
            (0..n).any(|_| level(self.frame(DT), self.game))
        }
    }

    const DT: f32 = 1.0 / 60.0;

    /// Within rounding (a Julian date near 2.46e6 days steps in units of 4e-5 s): the world covered what the game did.
    fn level(lag: f64, game: f64) -> bool {
        lag.abs() <= 1e-4 + 1e-9 * game
    }

    #[test]
    fn the_first_frames_are_made_up_spread() {
        let mut r = Run::new(100_000.0, false);
        let lags: Vec<f64> = (0..7).map(|_| r.frame(DT)).collect();
        // The first two frames advance 1e-5 s each; their loss is asked for over the frames after, at most one extra
        // frame's worth a frame (`CATCH_UP` 2): level from the fifth frame on.
        assert!(lags[0] > 1000.0 && lags[1] > 1000.0 && lags[2] > 1000.0, "{lags:?}");
        assert!(lags[4..].iter().all(|&l| level(l, r.game)), "{lags:?}");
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
        assert_eq!(r.jumps, 0, "a speed change is no date jump");
    }

    #[test]
    fn long_frames_and_changing_frame_times_are_made_up() {
        let mut r = Run::new(100_000.0, false);
        r.frames(10, DT);
        // A frame over 0.1 s covers only 0.1 s of the speed; the next ones make up the rest, one extra frame's worth a
        // frame (40,000 s at 1,667 s a frame).
        let lag = r.frame(0.5);
        assert!(lag > 30_000.0, "{lag}");
        assert!(!r.made_up_within(20) && r.made_up_within(10), "{}", r.clock.lag_s());
        // A frame time that wanders: each frame is off by the change of frame time at most, and nothing piles up.
        for i in 0..200 {
            let dt = if i % 2 == 0 { 1.0 / 50.0 } else { 1.0 / 70.0 };
            let lag = r.frame(dt);
            assert!(lag.abs() <= 100_000.0 * (1.0 / 50.0 - 1.0 / 70.0) + 1e-3, "{lag}");
        }
        assert!(r.made_up_within(3));
        // A frame of 1.5 s (a stall) is still the clock running, made up spread; one over 2 s at this speed would be a
        // date jump (`tune::DATE_JUMP` times `tune::LONG_FRAME_S`).
        assert!(r.frame(1.5) > 100_000.0);
        assert!(r.made_up_within(100));
        assert_eq!(r.jumps, 0, "a long frame is no date jump");
    }

    /// A date jump is not owed: the date set 7 days on (or back, or while paused) leaves the world level with the game
    /// and its target's turn in step with the catalog's at the new date, at every speed; nothing is made up afterwards.
    #[test]
    fn a_date_jump_is_not_owed() {
        for rate in [1.0, 1000.0, 100_000.0] {
            let mut r = Run::new(rate, false);
            r.frames(30, DT);
            for days in [7.0, -3.0] {
                r.jump(days);
                let lag = r.frame(DT);
                assert!(level(lag, r.game) && level(r.clock.lag_s(), r.game), "{rate}x, {days} days: {lag} s behind");
                assert!((r.turn - r.catalog_turn()).abs() < 1e-6, "{rate}x, {days} days: turned {} rad off", r.turn - r.catalog_turn());
                let lags: Vec<f64> = (0..60).map(|_| r.frame(DT)).collect();
                assert!(lags.iter().all(|&l| level(l, r.game)), "{rate}x, {days} days: {lags:?}");
                assert!((r.turn - r.catalog_turn()).abs() < 1e-6);
            }
            assert_eq!(r.jumps, 2);
            // Set while paused: the world stays where it was, re-anchored, and resumes level.
            r.paused = true;
            r.frames(5, DT);
            r.jump(1.0);
            r.frames(5, DT);
            r.paused = false;
            assert!(level(r.frames(5, DT), r.game) && (r.turn - r.catalog_turn()).abs() < 1e-6, "{rate}x, set while paused");
            assert_eq!(r.jumps, 3);
        }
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
        assert!(r.made_up_within(30), "{}", r.clock.lag_s());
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

    /// The reviewer's table at every time speed up to 1e7x: a 10 km and a 3,475 km rock at 30, 100 and 1,000 km/s, head
    /// on from 60,000 km. A closing body is never asked to step past the limit, the frame that first sees it touching
    /// finds it at most the guard's share of the combined radii deep (so the contact is seen), and the lag the guard
    /// leaves is made up spread: one extra frame's worth a frame after the merge.
    #[test]
    fn the_arrival_guard_holds_a_closing_body_to_its_limit() {
        for rate in [1.0e3, 1.0e4, 1.0e5, 1.0e6, 1.0e7] {
            for radius in [5.0e3, 1.7375e6] {
                for speed in [3.0e4, 1.0e5, 1.0e6] {
                    let mut r = Run::new(rate, false);
                    r.frames(10, DT);
                    r.body = Some((DVec3::new(0.0, 0.0, 6.0e7), DVec3::new(0.0, 0.0, -speed), radius));
                    let mut n = 0;
                    while r.body.is_some() {
                        r.frame(DT);
                        n += 1;
                        assert!(n < 100_000, "{rate} {radius} {speed}: never arrives");
                    }
                    for &(limit, covered) in &r.guarded {
                        assert!(covered <= limit * (1.0 + 1e-6), "{rate} {radius} {speed}: covered {covered} s past the limit {limit} s");
                    }
                    let deep = MAIN_R + radius - r.touched_at.unwrap();
                    assert!(deep <= tune::ARRIVAL_SHARE * (MAIN_R + radius) * (1.0 + 1e-6), "{rate} {radius} {speed}: first seen {deep} m deep");
                    let n = (r.clock.lag_s() / (rate * DT as f64 * (tune::CATCH_UP - 1.0))).ceil() as usize + 3;
                    assert!(r.made_up_within(n), "{rate} {radius} {speed}: the lag stays {}", r.clock.lag_s());
                }
            }
        }
    }

    /// The guard costs nothing when nothing closes in: a body moving away (or none) gives no limit, and the asks are the
    /// unguarded ones bit for bit.
    #[test]
    fn the_guard_costs_nothing_when_nothing_closes_in() {
        let away = Approach { rel_m: DVec3::new(0.0, 0.0, 6.0e7), vel_ms: DVec3::new(0.0, 0.0, 3.0e4), radius_m: 5.0e3, gm: 4.0e14 };
        let past = Approach { vel_ms: DVec3::new(3.0e4, 0.0, 0.0), ..away };
        assert_eq!(arrival_limit_s(MAIN_R, [away, past]), None);
        assert_eq!(arrival_limit_s(MAIN_R, []), None);
        // Closing in on a path that passes three radii out (a fly-by): not watched; one that comes within reach is.
        let flyby = Approach { vel_ms: DVec3::new(3.0 * MAIN_R, 0.0, -6.0e7).normalize() * 3.0e4, gm: 0.0, ..away };
        assert_eq!(arrival_limit_s(MAIN_R, [flyby]), None);
        let graze = Approach { vel_ms: DVec3::new(1.2 * MAIN_R, 0.0, -6.0e7).normalize() * 3.0e4, ..flyby };
        assert!(arrival_limit_s(MAIN_R, [graze]).is_some());
        // Touching and on its way out again: still held to the guard's steps until it is clear.
        let leaving = Approach { rel_m: DVec3::new(MAIN_R, 0.0, 0.0), vel_ms: DVec3::new(3.0e4, 0.0, 0.0), ..away };
        assert!(arrival_limit_s(MAIN_R, [leaving]).is_some());
        let (mut a, mut b) = (Run::new(1.0e6, false), Run::new(1.0e6, false));
        a.body = Some((away.rel_m, away.vel_ms, away.radius_m));
        for _ in 0..50 {
            a.frame(DT);
            b.frame(DT);
            assert_eq!(a.world_s.to_bits(), b.world_s.to_bits());
        }
        // Falling from rest from 60,000 km to touching Earth the speed reached is sqrt(2 GM (1/6,376 km - 1/60,000 km)),
        // 10,571 m/s: the limit counts it.
        let fall = Approach { rel_m: DVec3::new(0.0, 0.0, 6.0e7), vel_ms: DVec3::new(0.0, 0.0, -1.0), radius_m: 5.0e3, gm: 3.986e14 };
        let t = arrival_limit_s(MAIN_R, [fall]).unwrap();
        let reach = 6.0e7 - MAIN_R - 5.0e3 + tune::ARRIVAL_SHARE * (MAIN_R + 5.0e3);
        assert!((reach / t - 10_571.0).abs() < 2.0, "{} m/s", reach / t);
    }
}
