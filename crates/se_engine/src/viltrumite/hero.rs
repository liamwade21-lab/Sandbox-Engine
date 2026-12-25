//! His state machine (spec F4) and each frame's move: flight, X, falling, walking, jumps and landings, what the frames
//! do, the camera and the clips. The ground itself is `ground.rs`.

use std::cell::Cell;

use bevy::math::{DQuat, DVec2, DVec3};
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;
use se_core::hero_asset::ClipSet;
use se_core::units::G;
use se_core::upos::UPos;

use crate::camera::{FlyCamera, Follow, TravelKind};
use crate::data::SeData;
use crate::mods::{HeroAssets, ModInput};
use crate::scatter::probe::BuildingProbe;
use crate::ship::air::AirCache;
use crate::ship::{BodyInfo, body_mass_now, gravity_at, velocity_at};
use crate::system::SystemBody;
use crate::terrain::Terrain;
use crate::universe::SimTime;
use crate::volumetric_clouds::VolumetricClouds;

use super::aero;
use super::air::{self, AirModel, Boom, BoomEvent, Flow};
use super::anim::{BLEND_LAYERS, LEAN_LAYERS, Layer, Sampler};
use super::camera;
use super::controls::{self, SpaceEvent};
use super::feel::{Feel, FeelIn};
use super::cape::CapeIn;
use super::frames::{Frame, Ground, Motion, Outcome, Scene, Size, height_over, to_local};
use super::fx::{self, FxState};
use super::ground::{self, FastFeet, Footing, Landing, WalkEvent, WalkIn};
use super::impact::{self, Blast, BlastKind, Style};
use super::readout::Readout;
use super::roar::What;
use super::solid::Solids;
use super::tune;
use super::{Hero, facing};

/// `hero cruise`: a test's flight. Level over the ground at `speed` (m/s) and `height_m`, the way `going` says in the body's frame (both
/// filled in on the first frame, from where he is and looks), whatever the view does after that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cruise {
    pub speed: f64,
    pub height_m: Option<f64>,
    pub going: Option<DVec3>,
}

/// What he's doing (F4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Hover,
    Flight,
    Falling,
    /// On his feet: standing, walking, running or sprinting, by his speed (the gaits are the clips').
    Grounded,
    /// Going up from a jump: gravity, no drag.
    Jump,
    /// The short stop.
    Land,
    /// The hard one: a crater and dust (`impact.rs`).
    HardLanding,
}

impl State {
    fn motion(self) -> Motion {
        match self {
            State::Hover | State::Grounded | State::Land | State::HardLanding => Motion::Held,
            State::Flight => Motion::Flown,
            State::Falling | State::Jump => Motion::Ballistic,
        }
    }

    /// On the ground, moved by `ground::walk_step`.
    pub fn on_foot(self) -> bool {
        matches!(self, State::Grounded | State::Land | State::HardLanding)
    }
}

/// Estimated mass for transferring momentum to water. The flight controller
/// keeps its own rules for acceleration and touchdown.
const WATER_MASS_KG: f32 = 95.;

/// A landing's event, for the effects (step 8: the crater and dust, the splash; step 6's sounds). Only ever overwritten:
/// nothing builds up while nothing reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Impact {
    /// `speed` m/s onto the ground, at this point of the body's frame.
    Hard { obj: ObjectRef, local: DVec3, speed: f64 },
    /// Into the sea.
    Splash { obj: ObjectRef, local: DVec3, speed: f64 },
}

/// The flight tiers (F3's clips), by speed with hysteresis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tier {
    #[default]
    Hover,
    Cruise,
    Fast,
    Hyper,
}

/// The tier at `speed`, coming from `tier`.
pub fn tier_at(tier: Tier, speed: f64) -> Tier {
    let (cruise_up, fast_up) = (tune::CRUISE_RISE_MS, tune::FAST_RISE_MS);
    let (cruise_down, fast_down) = (tune::CRUISE_FALL_MS, tune::FAST_FALL_MS);
    if speed < tune::HOVER_UNDER_MS {
        return Tier::Hover;
    }
    match tier {
        Tier::Hover | Tier::Cruise => {
            if speed >= fast_up {
                Tier::Hyper
            } else if speed >= cruise_up {
                Tier::Fast
            } else {
                Tier::Cruise
            }
        }
        Tier::Fast => {
            if speed >= fast_up {
                Tier::Hyper
            } else if speed < cruise_down {
                Tier::Cruise
            } else {
                Tier::Fast
            }
        }
        Tier::Hyper => {
            if speed >= fast_down {
                Tier::Hyper
            } else if speed < cruise_down {
                Tier::Cruise
            } else {
                Tier::Fast
            }
        }
    }
}

// ---- Flight -------------------------------------------------------------------------------------------------------

/// Speed on the ramp after `t` seconds of W in fast flight (`controls::fast_step`; it was Shift's once), logarithmic between
/// the table's points, doubling beyond them.
pub fn ramp_speed(t: f64) -> f64 {
    let table = &tune::RAMP;
    if t <= table[0].0 {
        return table[0].1;
    }
    for w in table.windows(2) {
        if t <= w[1].0 {
            let k = (t - w[0].0) / (w[1].0 - w[0].0);
            return w[0].1 * (w[1].1 / w[0].1).powf(k);
        }
    }
    let (t_end, v_end) = table[table.len() - 1];
    (v_end * 2f64.powf((t - t_end) / tune::SPACE_DOUBLE_S)).min(tune::GUARD_MS)
}

/// The ramp's time that gives `speed`: pressing W again goes on from the speed he has.
pub fn ramp_time(speed: f64) -> f64 {
    let table = &tune::RAMP;
    if speed <= table[0].1 {
        return table[0].0;
    }
    for w in table.windows(2) {
        if speed <= w[1].1 {
            return w[0].0 + (w[1].0 - w[0].0) * (speed / w[0].1).ln() / (w[1].1 / w[0].1).ln();
        }
    }
    let (t_end, v_end) = table[table.len() - 1];
    t_end + tune::SPACE_DOUBLE_S * (speed / v_end).log2()
}

/// What the keys ask of his flight.
#[derive(Clone, Copy, Debug, Default)]
pub struct FlightIn {
    /// Where the move keys point (unit, universe axes), zero with none.
    pub wish: DVec3,
}

impl FlightIn {
    pub fn any(&self) -> bool {
        self.wish != DVec3::ZERO
    }
}

/// Slow flight's velocity one step on (frame-relative, universe axes): the move keys fly him at `FLY_MS`, none brake him.
/// `aim`: forward. `cap`: the most he may fly here. (Fast flight and its speed ramp are `controls::fast_step`.)
pub fn flight_step(v: DVec3, i: &FlightIn, aim: DVec3, cap: f64, dt: f64) -> DVec3 {
    let speed = v.length();
    let dir_now = v.try_normalize();
    let toward = if i.wish != DVec3::ZERO { i.wish } else { dir_now.unwrap_or(aim) };
    let mut target = if i.wish != DVec3::ZERO { tune::FLY_MS } else { 0.0 };
    target = target.min(cap);
    let brake = 0.5f64.powf(dt / tune::BRAKE_HALF_S);
    let cos = dir_now.map_or(1.0, |d| d.dot(toward));
    // Turned right round at speed: he stops first.
    let reversing = speed > tune::FLY_MS * tune::SLOW_FLIGHT_FACTOR && cos < -0.5;
    let new_speed = if speed > cap {
        cap + (speed - cap) * (-dt / tune::CAP_BRAKE_TAU_S).exp()
    } else if reversing {
        speed * brake
    } else if target > speed {
        speed + (target - speed) * (1.0 - (-dt / tune::RAMP_TAU_S).exp())
    } else {
        (speed * brake).max(target)
    };
    let new_speed = new_speed.min(tune::GUARD_MS);
    if speed <= tune::FLY_MS * tune::SLOW_FLIGHT_FACTOR {
        // Slow: straight to what's asked.
        let want = toward * target.max(if i.any() { new_speed } else { 0.0 });
        let a = 1.0 - (-dt / tune::SLOW_FLIGHT_TAU_S).exp();
        return v + (want - v) * a;
    }
    let dir = match dir_now {
        Some(d) if !reversing => slerp_dir(d, toward, 1.0 - (-dt / tune::STEER_TAU_S).exp()),
        Some(d) => d,
        None => toward,
    };
    dir * new_speed
}

/// `a` turned towards `b` by share `k` of the angle between them, keeping unit length (opposite: about any axis).
pub fn slerp_dir(a: DVec3, b: DVec3, k: f64) -> DVec3 {
    let angle = a.angle_between(b);
    if angle < 1e-9 {
        return b;
    }
    let axis = a.cross(b).try_normalize().unwrap_or_else(|| a.any_orthonormal_vector());
    (DQuat::from_axis_angle(axis, angle * k) * a).normalize()
}

/// The cap at this height over the ground, in this air, at this distance from the nearest surface.
pub fn cap_at(air: Option<(&AirModel, f64)>, nearest_surface: f64) -> f64 {
    if air.is_some_and(|(a, h)| h < a.top_m()) {
        return tune::CAP_AIR_MS;
    }
    space_cap(nearest_surface)
}

/// The cap out of the air: `CAP_SPACE_PER_S` of the way to the nearest surface, never under the air's.
pub fn space_cap(nearest_surface: f64) -> f64 {
    (tune::CAP_SPACE_PER_S * nearest_surface).max(tune::CAP_AIR_MS).min(tune::GUARD_MS)
}

// ---- The clips ----------------------------------------------------------------------------------------------------

/// What the base layer plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pose {
    #[default]
    Idle,
    ArmsCrossed,
    Cruise,
    Fast,
    Hyper,
    HyperUp,
    /// The take-off's crouch, then `ToFast`.
    Crouch,
    /// (The user's mod goes into fast flight with no transition clip: kept for the clips' table and `hero clip`.)
    #[allow(dead_code)]
    ToFast,
    /// Coming out of speed.
    Break,
    ToIdle,
    Fall,
    FallLoop,
    /// On his feet, Mixamo's clips.
    GroundIdle,
    TurnLeft,
    TurnRight,
    Walk,
    Run,
    Sprint,
    /// Off the ground, then rising, then coming down.
    JumpStart,
    JumpLoop,
    JumpDown,
    Land,
    LandHard,
    /// Space held hovering (the user's mod: `thor@chargeflight_no_hammer_air`).
    HoverCharge,
}

/// The walk's blend's fastest rate at this speed: `STRIDE_RATE`'s top, rising past the sprint to `SUPER_STRIDE_RATE` (a super run).
fn stride_cap(speed: f64) -> f32 {
    let k = ((speed - tune::SPRINT_MS) / (tune::SUPER_STRIDE_FULL_MS - tune::SPRINT_MS)).clamp(0.0, 1.0);
    (tune::STRIDE_RATE.1 + (tune::SUPER_STRIDE_RATE - tune::STRIDE_RATE.1) * k) as f32
}

/// The gaits of the walk's blend, slowest first, as the clips are named.
const GAITS: [&str; 3] = ["walk", "run", "sprint"];
/// A gait's directions (`convert.py`'s `COMPASS`): forward (the plain name), then round to his right in 45-degree steps.
const GAIT_DIRS: [&str; 8] = ["", "_ne", "_e", "_se", "_s", "_sw", "_w", "_nw"];

/// The clips he plays, found once.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clips {
    pose: [Option<u16>; 24],
    /// Forward, back, left, right, up, down.
    idle_lean: [Option<u16>; 6],
    /// Left, right, up, down.
    fast_lean: [Option<u16>; 4],
    hyper_lean: [Option<u16>; 4],
    /// Each gait's clips by direction (`GAITS`, `GAIT_DIRS`). The sprint's sideways and backward ones are the run's, and a set
    /// without directions (the stand-ins) has its forward clip every way.
    gaits: [[Option<u16>; 8]; 3],
    /// Each of those clips' phase at its left-foot landing (`foot_l` over the clip's length): the blend's phase 0. A clip's
    /// own, never its gait's: the sprint's borrowed run clips land when the run's do, and timed by the sprint's fast run
    /// the same clip was mixed with itself an eighth of a cycle apart.
    landing: [[f32; 8]; 3],
    /// Each gait's blend phase where its right foot swings past the planted left (`pass`): setting off starts there.
    start: [f32; 3],
}

impl Clips {
    fn find(set: &ClipSet) -> Clips {
        let one = |name: &str| super::clip_named(set, name);
        // (A missing direction is no fault: the forward clip, or for the sprint the run's, stands in. Not logged.)
        let quiet = |name: &str| set.find(name).map(|i| i as u16);
        let gaits = GAITS.map(|g| {
            let forward = quiet(g);
            GAIT_DIRS.map(|d| quiet(&format!("{g}{d}")).or_else(|| if g == "sprint" { quiet(&format!("run{d}")) } else { None }).or(forward))
        });
        // A clip's event as a share of its length.
        let share = |clip: Option<u16>, name: &str| {
            let k = clip.and_then(|i| set.clips.get(i as usize));
            k.and_then(|k| set.events_of(k).iter().find(|e| e.name == name).map(|e| e.time / k.duration.max(1e-6)))
        };
        let landing = gaits.map(|dirs| dirs.map(|c| share(c, "foot_l").unwrap_or(0.0)));
        let start = [0, 1, 2].map(|g| share(gaits[g][0], "pass").map_or(0.0, |p| (p - landing[g][0]).rem_euclid(1.0)));
        Clips {
            gaits,
            landing,
            start,
            pose: [
                one("bf_idle"),
                one("bf_idle_arms_crossed"),
                one("bf_idle_combat2"),
                one("bf_fast_botharmsback"),
                one("bf_fast_rightarmpointingahead"),
                one("bf_hyper_up_rightarmahead"),
                one("charge_flight_stopped"),
                one("bf_idle_to_fast"),
                one("bf_break"),
                one("bf_fast_to_idle"),
                one("fall"),
                one("fall_loop"),
                one("idle"),
                one("turn_left"),
                one("turn_right"),
                one("walk"),
                one("run"),
                one("sprint"),
                one("male@jump_fall_start_stopped"),
                one("male@jump_fall_loop"),
                one("male@jump_fall_down_loop"),
                one("male@jump_fall_land_hard"),
                one("land_punch"),
                one("thor@chargeflight_no_hammer_air"),
            ],
            idle_lean: [one("bf_idle_fwd_add"), one("bf_idle_bwd_add"), one("bf_idle_left_add"), one("bf_idle_right_add"), one("bf_idle_up_add"), one("bf_idle_down_add")],
            fast_lean: [one("bf_fast_botharmsback_left"), one("bf_fast_botharmsback_right"), one("bf_fast_botharmsback_up"), one("bf_fast_botharmsback_down")],
            hyper_lean: [one("bf_fast_left_add"), one("bf_fast_right_add"), one("bf_fast_up_add"), one("bf_fast_down_add")],
        }
    }

    fn of(&self, pose: Pose) -> Option<u16> {
        self.pose[pose as usize]
    }
}

/// The base layer and its one-shots, the leans. Works on the sampler's layers each frame; everything else is the sampler's.
#[derive(Clone, Copy, Debug, Default)]
pub struct Director {
    clips: Option<Clips>,
    pub pose: Pose,
    pub tier: Tier,
    /// The upright share's crossfade (`upright`): where it started, where it goes, its clock and length (s). Its own, never
    /// the sampler's: an action's fade-in and the walk's blend restart that one, and the share came back with it.
    upright_from: f32,
    upright_to: f32,
    upright_t: f32,
    upright_s: f32,
    /// The step `update` was last given: the sampler's `advance` after it moved its fade on by that much.
    upright_dt: f32,
    /// Seconds still in Hover.
    still: f32,
    /// Right, up, forward, each -1..1, smoothed.
    lean: [f32; 3],
    /// A dev command plays one clip alone (`hero clip`).
    pub pinned: bool,
    started: bool,
    /// A turn clip has ended: his body takes over this much of the root's turn (radians about his up, + to his left).
    turned: Option<f64>,
    /// The walk's blend (`locomotion`): its phase (0 to 1, his left foot landing at 0), the idle's own clock (s), and the
    /// way he moves in his body's axes (right, forward), smoothed.
    phase: f32,
    idle_t: f32,
    move_dir: [f32; 2],
    /// How much of the blend was moving last frame (the rest the idle): from 0 he sets off (`Clips::start`).
    moving: f32,
}

/// One frame's facts for the clips.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cue {
    pub state: State,
    pub speed: f64,
    /// Degrees above level of his flight.
    pub climb_deg: f64,
    /// Slow and not going forward: the idle pose with its leans says it better than the cruise pose.
    pub sideways: bool,
    /// Right, up, forward, each -1..1: how the velocity or the steering lies in his axes.
    pub lean: [f32; 3],
    /// Move keys held.
    pub keys: bool,
    /// Falling from a jump or off a ledge, not from flight: the short fall's clip.
    pub short_fall: bool,
    /// On his feet: on what's too steep to stand on.
    pub sliding: bool,
    /// On his feet: W, A, S or D held.
    pub walking: bool,
    /// On his feet: how far the aim is off where he faces (degrees, + to his left).
    pub off_aim_deg: f64,
    /// On his feet: the way he moves over the ground in his body's axes (right, forward), of length 1; zeros standing.
    pub move_dir: [f32; 2],
    /// The user's mod's controls: fast flight (its flying pose from the start), S braking it, Space charging on the ground (the
    /// crouch) or hovering (`thor@chargeflight_no_hammer_air`).
    pub fast: bool,
    pub braking: bool,
    pub charging_ground: bool,
    pub charging_air: bool,
}

impl Director {
    /// What the base layer should play for this frame's facts, one-shots aside.
    fn wanted(&self, c: &Cue) -> Pose {
        match c.state {
            State::Falling | State::Jump => Pose::Fall,
            State::Grounded | State::Land | State::HardLanding => Pose::GroundIdle,
            State::Hover | State::Flight if c.charging_air => Pose::HoverCharge,
            State::Hover => {
                if self.still > tune::ARMS_CROSSED_AFTER_S {
                    Pose::ArmsCrossed
                } else {
                    Pose::Idle
                }
            }
            State::Flight => match self.tier {
                // Fast flight is the flying pose from its start (the user's mod: no take-off clip).
                Tier::Hover | Tier::Cruise if c.fast => Pose::Fast,
                Tier::Hover => Pose::Idle,
                Tier::Cruise if c.sideways => Pose::Idle,
                Tier::Cruise => Pose::Cruise,
                Tier::Fast => Pose::Fast,
                Tier::Hyper => {
                    // His arm out ahead only past the air's cap (the user's 2026-12-04); under it his arms stay back.
                    let arm_out = matches!(self.pose, Pose::Hyper | Pose::HyperUp);
                    let (out, back) = tune::ARM_AHEAD_MS;
                    let was_up = self.pose == Pose::HyperUp;
                    let (rise, fall) = tune::HYPER_UP_DEG;
                    if c.speed < if arm_out { back } else { out } {
                        Pose::Fast
                    } else if c.climb_deg > if was_up { fall } else { rise } {
                        Pose::HyperUp
                    } else {
                        Pose::Hyper
                    }
                }
            },
        }
    }

    fn go(&mut self, s: &mut Sampler, pose: Pose, fade: f32) {
        self.go_at(s, pose, 0.0, 1.0, fade);
    }

    /// How far his body is turned for an upright flying clip (HyperUp's arm up, `flight_frame`), 0 to 1, as the pose will be
    /// drawn after `dt`: it eases as the base layer's crossfade does (`Sampler::sample`'s smoothstep, from the same start and
    /// over the same time), so his head stays on his way while the pose blends.
    pub fn upright(&self, dt: f32) -> f32 {
        let t = self.upright_t + dt;
        let k = if self.upright_s <= 0.0 || t >= self.upright_s {
            1.0
        } else {
            let x = t / self.upright_s;
            x * x * (3.0 - 2.0 * x)
        };
        self.upright_from + (self.upright_to - self.upright_from) * k
    }

    /// The base layer's crossfade into `pose`, the upright share easing with it: every change of pose that fades goes
    /// through here (a fade that didn't left the share where it was, a quarter turn on his feet).
    fn crossfade_to(&mut self, s: &mut Sampler, pose: Pose, fade: f32) {
        self.upright_from = self.upright(0.0);
        self.upright_to = if pose == Pose::HyperUp { 1.0 } else { 0.0 };
        self.upright_t = 0.0;
        self.pose = pose;
        // (No crossfade before the first sample: the pose and the turn both go at once.)
        self.upright_s = if s.crossfade(fade) { fade } else { 0.0 };
    }

    /// Turned back on: his body starts without the upright clip's quarter turn, whatever pose was left (`hero::turn_on`).
    pub fn settle_upright(&mut self) {
        (self.upright_from, self.upright_to, self.upright_s) = (0.0, 0.0, 0.0);
    }

    /// `pose` from `time` into its clip, at `rate`. (The walk's blend stops: its other slots are emptied.)
    fn go_at(&mut self, s: &mut Sampler, pose: Pose, time: f32, rate: f32, fade: f32) {
        let Some(clips) = self.clips else { return };
        self.crossfade_to(s, pose, fade);
        s.layers[0] = Layer { clip: clips.of(pose), time, weight: 1.0, rate, ..Layer::default() };
        s.layers[BLEND_LAYERS].fill(Layer::default());
    }

    /// The walk's blend is playing: standing or on the move.
    fn in_blend(&self) -> bool {
        matches!(self.pose, Pose::GroundIdle | Pose::Walk | Pose::Run | Pose::Sprint)
    }

    /// The walk's phase: 0 to 1, his left foot landing at 0 (`hero feet`).
    pub fn phase(&self) -> f32 {
        self.phase
    }

    /// Into the walk's blend from another pose, easing from the pose as it stands; moving, as setting off from standing.
    fn enter_blend(&mut self, s: &mut Sampler, fade: f32) {
        self.crossfade_to(s, Pose::GroundIdle, fade);
        self.moving = 0.0;
    }

    /// On his feet, standing to sprinting, as Garry's Mod's player does (`walk_all`, `run_all_01`, `run_all_02`; the user,
    /// 2026-12-01): the two gaits either side of his speed blended by it, each the two of its eight directions either side
    /// of the way he moves in his body's axes, and the idle under them where the stride must shrink below the slowest
    /// rate. One phase drives every clip (each gait's from its forward clip's left-foot landing), so the feet land
    /// together whatever the mix, and it runs at his speed over the blend's stride: the planted foot keeps pace with the
    /// ground. Writes the base slot and `BLEND_LAYERS`, each clip weighted by its share so far (a weighted mean), all on
    /// clocks of this function's (rate 0). Its pose is a label: standing or the gait that has most of it.
    fn locomotion(&mut self, c: &Cue, s: &mut Sampler, set: &ClipSet, clips: &Clips, dt: f32) {
        let clip_of = |i: Option<u16>| i.and_then(|i| set.clips.get(i as usize)).filter(|k| k.duration > 0.0);
        // The gaits by speed: 0 the walk, 1 the run, 2 the sprint, eased across each blend.
        let band = |v: f64, (a, b): (f64, f64)| {
            let t = ((v - a) / (b - a)).clamp(0.0, 1.0) as f32;
            t * t * (3.0 - 2.0 * t)
        };
        let g = band(c.speed, tune::GAIT_BLEND_RUN_MS) + band(c.speed, tune::GAIT_BLEND_SPRINT_MS);
        let lo = (g as usize).min(1);
        let up = (g - lo as f32).clamp(0.0, 1.0);
        // The way he moves, in eighths of a turn from forward towards his right.
        if c.move_dir != [0.0; 2] {
            // Turned towards the new way by the angle between (eased as a vector, a straight reversal never turned).
            let k = 1.0 - (-dt / tune::MOVE_DIR_TAU_S).exp();
            let (now, want) = (self.move_dir[0].atan2(self.move_dir[1]), c.move_dir[0].atan2(c.move_dir[1]));
            let turn = (want - now + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            let a = if self.move_dir == [0.0; 2] { want } else { now + turn * k };
            self.move_dir = [a.sin(), a.cos()];
        } else if self.move_dir == [0.0; 2] {
            self.move_dir = [0.0, 1.0];
        }
        let eighth = self.move_dir[0].atan2(self.move_dir[1]).rem_euclid(std::f32::consts::TAU) / std::f32::consts::FRAC_PI_4;
        let (d0, t) = ((eighth as usize) % 8, eighth.fract());
        let d1 = (d0 + 1) % 8;
        let parts = [(lo, d0, (1.0 - up) * (1.0 - t)), (lo, d1, (1.0 - up) * t), (lo + 1, d0, up * (1.0 - t)), (lo + 1, d1, up * t)];
        // The blend's stride (m a cycle) and cycles a second at rate 1.
        let (mut stride, mut cps, mut sum) = (0.0f32, 0.0f32, 0.0f32);
        for &(gait, dir, w) in &parts {
            if let Some(k) = clip_of(clips.gaits[gait][dir]) {
                stride += w * k.stride_speed * k.duration;
                cps += w / k.duration;
                sum += w;
            }
        }
        let natural = if sum > 0.0 { stride / sum * cps / sum } else { 0.0 };
        let (rate_lo, rate_hi) = (tune::STRIDE_RATE.0, stride_cap(c.speed));
        let speed = c.speed as f32;
        // Slow: the slowest rate, and the idle takes what the stride can't give.
        let (rate, moving) = if natural <= 0.0 || speed <= 0.0 {
            (rate_lo as f32, 0.0)
        } else if speed >= rate_lo as f32 * natural {
            ((speed / natural).min(rate_hi), 1.0)
        } else {
            (rate_lo as f32, speed / (rate_lo as f32 * natural))
        };
        if moving > 0.0 {
            // Setting off: where the right foot swings past the planted left, the stride's moment nearest standing (the
            // left stays where it stood; from the landing, the right foot slid back under him).
            if self.moving <= 0.0 {
                self.phase = clips.start[lo];
            }
            self.phase = (self.phase + rate * cps / sum * dt).rem_euclid(1.0);
        }
        self.moving = moving;
        let idle = clips.of(Pose::GroundIdle);
        if let Some(k) = clip_of(idle) {
            self.idle_t = (self.idle_t + dt).rem_euclid(k.duration);
        }
        // The idle, then the moving clips.
        let mut slots = [Layer::default(); 1 + BLEND_LAYERS.end - BLEND_LAYERS.start];
        let (mut n, mut so_far) = (0usize, 0.0f32);
        let mut put = |clip: Option<u16>, time: f32, w: f32| {
            if clip.is_none() || w <= 1e-4 || n >= slots.len() {
                return;
            }
            so_far += w;
            slots[n] = Layer { clip, time, weight: if n == 0 { 1.0 } else { w / so_far }, rate: 0.0, ..Layer::default() };
            n += 1;
        };
        put(idle, self.idle_t, 1.0 - moving);
        for &(gait, dir, w) in &parts {
            let clip = clips.gaits[gait][dir];
            let time = clip_of(clip).map_or(0.0, |k| (self.phase + clips.landing[gait][dir]).rem_euclid(1.0) * k.duration);
            put(clip, time, w / sum.max(1e-6) * moving);
        }
        if n == 0 {
            // No clip at all (a set without them): his rest pose, as before.
            slots[0] = Layer { clip: idle, time: self.idle_t, weight: 1.0, ..Layer::default() };
        }
        s.layers[0] = slots[0];
        s.layers[BLEND_LAYERS].copy_from_slice(&slots[1..]);
        let idle_under = if self.pose == Pose::GroundIdle { tune::GAIT_IDLE_MS.0 } else { tune::GAIT_IDLE_MS.1 };
        self.pose = if c.speed < idle_under {
            Pose::GroundIdle
        } else if g < 0.5 {
            Pose::Walk
        } else if g < 1.5 {
            Pose::Run
        } else {
            Pose::Sprint
        };
    }

    /// A turn clip is playing: his body holds still for it, its root does the turning.
    pub fn turning(&self) -> bool {
        matches!(self.pose, Pose::TurnLeft | Pose::TurnRight)
    }

    /// A turn clip ended since last asked: how much his body takes over.
    pub fn take_turned(&mut self) -> Option<f64> {
        self.turned.take()
    }

    /// On his feet, and in a jump or a short fall: the clips of F4's table.
    fn on_foot(&mut self, c: &Cue, s: &mut Sampler, set: &ClipSet, clips: &Clips, dt: f32) {
        let clip_of = |p: Pose| clips.of(p).and_then(|i| set.clips.get(i as usize));
        let event = |p: Pose, name: &str| clip_of(p).and_then(|k| set.events_of(k).iter().find(|e| e.name == name)).map(|e| e.time);
        let time = s.layers[0].time;
        let end = s.layers[0].clip.and_then(|i| set.clips.get(i as usize)).map_or(0.0, |k| k.duration);
        // Space charging on the ground: the take-off's crouch, held before its launch.
        if c.charging_ground {
            if self.pose != Pose::Crouch {
                self.go(s, Pose::Crouch, tune::FADE_S);
            } else if time >= tune::GROUND_CHARGE_HOLD_S {
                s.layers[0].time = tune::GROUND_CHARGE_HOLD_S;
                s.layers[0].rate = 0.0;
            }
            return;
        }
        match c.state {
            State::Land => {
                if self.pose != Pose::Land {
                    self.go_at(s, Pose::Land, tune::LAND_CLIP_FROM_S, tune::LAND_CLIP_RATE, tune::FADE_LAND_S);
                }
            }
            State::HardLanding => {
                if self.pose != Pose::LandHard {
                    // From its contact: the ground has just been reached.
                    self.go_at(s, Pose::LandHard, event(Pose::LandHard, "contact").unwrap_or(0.27), 1.0, tune::FADE_LAND_S);
                }
            }
            State::Jump => match self.pose {
                Pose::JumpStart => {
                    if time >= tune::JUMP_CLIP_END_S {
                        self.go(s, Pose::JumpLoop, tune::FADE_S);
                    }
                }
                Pose::JumpLoop => {}
                _ => self.go_at(s, Pose::JumpStart, tune::JUMP_CLIP_FROM_S, tune::JUMP_CLIP_RATE, tune::FADE_GAIT_S),
            },
            State::Falling => {
                if self.pose != Pose::JumpDown {
                    self.go(s, Pose::JumpDown, tune::FADE_S);
                }
            }
            _ if c.sliding => {
                if self.pose != Pose::JumpDown {
                    self.go(s, Pose::JumpDown, tune::FADE_S);
                }
            }
            _ if self.turning() => {
                if c.walking {
                    self.enter_blend(s, tune::FADE_GAIT_S);
                    self.locomotion(c, s, set, clips, dt);
                } else if time >= end {
                    // His body takes the root's turn over, and the pose as it stands goes the other way: no jump.
                    let deg = if self.pose == Pose::TurnLeft { tune::TURN_CLIP_DEG } else { -tune::TURN_CLIP_DEG };
                    self.turned = Some(deg.to_radians());
                    s.rebase_yaw(deg.to_radians() as f32);
                    self.enter_blend(s, tune::FADE_S);
                    self.locomotion(c, s, set, clips, dt);
                }
            }
            _ => {
                if !self.in_blend() {
                    // From a landing, a crouch or a jump: easing in from the pose as it stands.
                    let fade = if matches!(self.pose, Pose::Land | Pose::LandHard) {
                        tune::FADE_UP_S
                    } else if c.speed >= tune::GAIT_IDLE_MS.0 {
                        tune::FADE_GAIT_S
                    } else {
                        tune::FADE_S
                    };
                    self.enter_blend(s, fade);
                }
                self.locomotion(c, s, set, clips, dt);
                if self.pose == Pose::GroundIdle && !c.walking && c.off_aim_deg.abs() > tune::TURN_CLIP_OVER_DEG {
                    let turn = if c.off_aim_deg > 0.0 { Pose::TurnLeft } else { Pose::TurnRight };
                    self.go(s, turn, tune::FADE_GAIT_S);
                }
            }
        }
    }

    /// Sets the layers for this frame.
    pub fn update(&mut self, c: &Cue, s: &mut Sampler, set: &ClipSet, dt: f32) {
        // (Last frame's `advance` moved the sampler's crossfade on by last frame's step.)
        self.upright_t += self.upright_dt;
        self.upright_dt = dt;
        if self.pinned {
            return;
        }
        let clips = *self.clips.get_or_insert_with(|| Clips::find(set));
        if !self.started {
            self.started = true;
            self.pose = Pose::Idle;
            s.play(clips.of(Pose::Idle).unwrap_or(0), 0.0);
        }
        self.tier = tier_at(self.tier, c.speed);
        self.still = if c.state == State::Hover { self.still + dt } else { 0.0 };
        if c.state.on_foot() || c.state == State::Jump || (c.state == State::Falling && c.short_fall) {
            self.on_foot(c, s, set, &clips, dt);
            self.set_leans(c, s, set, &clips, dt);
            return;
        }
        let want = self.wanted(c);
        let time = s.layers[0].time;
        let end = s.layers[0].clip.and_then(|i| set.clips.get(i as usize)).map_or(0.0, |k| k.duration);
        let speedy = matches!(self.pose, Pose::Fast | Pose::Hyper | Pose::HyperUp);
        match self.pose {
            _ if c.state == State::Falling && !matches!(self.pose, Pose::Fall | Pose::FallLoop) => self.go(s, Pose::Fall, tune::FADE_S),
            // `fall`'s last frame is `fall_loop`'s first: no crossfade.
            Pose::Fall if c.state == State::Falling => {
                if time >= end {
                    self.pose = Pose::FallLoop;
                    s.layers[0] = Layer { clip: clips.of(Pose::FallLoop), time: 0.0, weight: 1.0, ..Layer::default() };
                }
            }
            Pose::FallLoop if c.state == State::Falling => {}
            // Off the ground from the charge's crouch: straight into the pose wanted (the user's mod has no transition clip).
            Pose::Crouch => self.go(s, want, tune::FADE_S),
            Pose::ToFast => {
                if time >= end || c.state == State::Hover {
                    self.go(s, want, tune::FADE_S);
                }
            }
            Pose::ToIdle => {
                if time >= end || c.keys && c.speed >= tune::CRUISE_RISE_MS {
                    self.go(s, want, tune::FADE_S);
                }
            }
            Pose::Break => {
                if c.state == State::Hover || !c.braking || c.speed < tune::HOVER_UNDER_MS {
                    self.go(s, want, tune::FADE_S);
                }
            }
            _ if speedy && c.braking && c.state == State::Flight && c.speed >= tune::FAST_FALL_MS => self.go(s, Pose::Break, tune::FADE_BREAK_S),
            _ if speedy && matches!(want, Pose::Cruise | Pose::Idle | Pose::ArmsCrossed) => self.go(s, Pose::ToIdle, tune::FADE_S),
            pose if pose != want => {
                // (Between the flying poses, his arm coming out or going back too.)
                let fade = if matches!(want, Pose::Fast | Pose::Hyper | Pose::HyperUp) && speedy { tune::FADE_HYPER_S } else { tune::FADE_S };
                self.go(s, want, fade);
            }
            _ => {}
        }
        self.set_leans(c, s, set, &clips, dt);
    }

    fn set_leans(&mut self, c: &Cue, s: &mut Sampler, set: &ClipSet, clips: &Clips, dt: f32) {
        let k = 1.0 - (-dt / tune::LEAN_TAU_S).exp();
        for (l, t) in self.lean.iter_mut().zip(c.lean) {
            *l += (t.clamp(-1.0, 1.0) - *l) * k;
        }
        let [right, up, fwd] = self.lean;
        // One-way ramps: time is how far he leans, the weight goes to 0 with the lean (`hero_asset`'s comment).
        let lean_layer = |clip: Option<u16>, amount: f32| -> Layer {
            let a = amount.clamp(0.0, 1.0);
            let d = clip.and_then(|i| set.clips.get(i as usize)).map_or(0.0, |k| k.duration);
            Layer { clip, time: a * d, weight: (a / tune::LEAN_FULL_WEIGHT_AT).min(1.0), ..Layer::default() }
        };
        let side = |pair: [Option<u16>; 2], v: f32| lean_layer(if v >= 0.0 { pair[0] } else { pair[1] }, v.abs());
        let none = Layer::default();
        let (a, b, d) = match self.pose {
            Pose::Idle | Pose::ArmsCrossed => {
                let g = clips.idle_lean;
                (side([g[0], g[1]], fwd), side([g[3], g[2]], right), side([g[4], g[5]], up))
            }
            Pose::Fast => {
                let g = clips.fast_lean;
                (side([g[1], g[0]], right), side([g[2], g[3]], up), none)
            }
            Pose::Hyper => {
                let g = clips.hyper_lean;
                (side([g[1], g[0]], right), side([g[2], g[3]], up), none)
            }
            _ => (none, none, none),
        };
        s.layers[LEAN_LAYERS].copy_from_slice(&[a, b, d]);
    }
}

// ---- A frame ------------------------------------------------------------------------------------------------------

/// A body's spin (rad per second of the game's clock) over a minute, so the date's rounding (0.04 % of a day's spin over
/// the second `spin_at` uses) stays out of his velocity; a body that turns faster than that can tell gets `spin_at`.
fn smooth_spin(eph: &Ephemeris, obj: ObjectRef, jd: f64) -> DVec3 {
    // (A quaternion and its negative are the same turn, and the orientation's sign can flip between two dates: the
    // scaled axis must come from the one with w over 0, or a tiny turn reads as nearly a whole one for that frame.)
    let turn = |h: f64| {
        let dq = (eph.orientation(obj, jd + h) * eph.orientation(obj, jd - h).inverse()).normalize();
        (if dq.w < 0.0 { -dq } else { dq }).to_scaled_axis()
    };
    let w = turn(30.0 / 86_400.0);
    if w.length() < 1.0 && w.is_finite() { w / 60.0 } else { turn(0.5 / 86_400.0) }
}

/// A body's velocity over a minute, for the same reason.
fn smooth_velocity(eph: &Ephemeris, obj: ObjectRef, jd: f64) -> DVec3 {
    let h = 30.0 / 86_400.0;
    let v = eph.position(obj, jd + h).delta_m(eph.position(obj, jd - h)) / 60.0;
    if v.is_finite() { v } else { velocity_at(eph, obj, jd) }
}

/// The height the air (F9) and the readout count from: over the ground, but a giant's over its radius (`over_radius`,
/// its 1 atm is there), whatever floor the camera has under it: that floor is 10 of its decks' scale heights down, and
/// only when the clouds are on.
fn air_height(giant: bool, over_radius: f64, local: DVec3, ground: Ground) -> f64 {
    if giant { over_radius } else { local.length() - ground.radial }
}

/// How fast a Go To or Land on carries him through the air, in the body's frame (m/s): how far the camera went in that frame over the
/// real `dt` (`now`, `from`). A plain Go To's path holds still in the universe's axes (`inertial`, `travel_and_move`), so the body's turn
/// (`spin_body`, rad per game second, body axes) moves it in the body's frame too, `rate` times as fast as at x1: only x1's share counts,
/// so he reads the same at any rate (F5): `from` is turned on by the body's turn past x1's first. (A difference of turning vectors
/// would be a chord: at x1000 over a frame it reads 280 m/s too much on Earth's equator.) Land on turns with the body.
fn carried_velocity(now: DVec3, from: DVec3, dt: f64, inertial: bool, spin_body: DVec3, rate: f64) -> DVec3 {
    let dt = dt.max(1e-6);
    let from = if inertial { DQuat::from_scaled_axis(-spin_body * ((rate - 1.0) * dt)) * from } else { from };
    (now - from) / dt
}

/// The height the air counts from, at a point of the body's frame.
fn air_height_on(b: &BodyInfo, local: DVec3, ground: Ground) -> f64 {
    air_height(b.terrain.is_some_and(|t| t.proc.kind.is_giant()), height_over(b, local), local, ground)
}

/// F2: at the camera's spot, ahead of it, in Hover. The camera doesn't move: he appears where it looks.
fn turn_on(hero: &mut Hero, cam: &mut FlyCamera) {
    hero.placed = true;
    hero.sea_hover = None;
    hero.state = State::Hover;
    hero.ramp_t = 0.0;
    hero.dist = tune::SPAWN_AHEAD_M;
    (hero.zoom, hero.fire_m) = (0.0, 0.0);
    let aim = cam.rot;
    hero.frame = Frame::at(cam.pos.offset_m(-camera::offset(aim, hero.dist)));
    hero.rot = aim;
    hero.upright = 0.0;
    hero.director.settle_upright();
    hero.spawned = true;
    hero.cam_written = cam.pos;
    hero.carried = false;
    hero.ease = 0.0;
    hero.clip_lift = 0.0;
    hero.root_drop = 0.0;
    hero.shift_t = 0.0;
    (hero.super_run, hero.coast) = (false, false);
    hero.state_t = 0.0;
    hero.short_fall = false;
    hero.sliding = false;
    hero.keys_up_first = false;
    hero.ctrl_up_first = false;
    hero.carried_from = None;
    hero.impact = None;
    hero.last_vel = DVec3::ZERO;
    hero.felt = DVec3::ZERO;
    hero.flow = Flow::default();
    hero.heat_k = 0.0;
    // Enabling is silent (F9).
    hero.boom = Boom::default();
    hero.fx = FxState::default();
    hero.cruise = None;
    impact::reset(hero);
    // (Turned off at speed it still says Hyper, and the first frame would sound like leaving it.)
    hero.director.tier = Tier::Hover;
    cam.travel = None;
    cam.velocity = DVec3::ZERO;
    cam.thrust = DVec3::ZERO;
    cam.turn_vel = DVec3::ZERO;
}

/// How far the camera is out behind him (m).
fn camera_dist(hero: &Hero) -> f64 {
    camera::out_of_fire(hero.dist + hero.zoom, hero.fire_m)
}

/// He's where the camera says, from a Go To or a jump.
fn follow_camera(hero: &mut Hero, cam: &FlyCamera) {
    hero.sea_hover = None;
    let dist = camera_dist(hero);
    hero.frame = Frame::at(cam.pos.offset_m(-camera::offset(cam.rot, dist)));
    hero.state = State::Hover;
    hero.spawned = true;
}

/// He's over the sea: 1.5 m up, and hovering. To walk on, fly to land.
/// Out of the air's hold: X, or a tap of Space hovering (the user's mod's drop). Real gravity from here (F4's Falling).
fn drop_out(hero: &mut Hero, s: &Scene) {
    hero.frame.to_ballistic(s);
    hero.state = State::Falling;
    hero.short_fall = false;
    (hero.fast, hero.dive, hero.stacks) = (false, false, 0);
    hero.space.cancel();
    hero.sound.stop_flying();
}

/// A puff of dust at his feet (a take-off, a launch), `size` m.
fn feet_dust(hero: &mut Hero, size: f64, style: Style) {
    if let Frame::Attached { obj, local_pos, .. } = hero.frame {
        let feet = local_pos - local_pos.normalize_or(DVec3::Y) * tune::STAND_M;
        hero.blasts.push(Blast { obj, local: feet, kind: BlastKind::Dust(size, style), shake_m: 0.0 });
    }
}

/// The air a charged launch leaves behind, by the charge: a front from where he stood or hung, a ring of vapour he bursts through; off the
/// ground the blast under his feet too. `dir`: the way he goes (universe axes).
fn launch_blast(hero: &mut Hero, near: Option<(&BodyInfo, DVec3)>, dir: DVec3, charge: f64, ground: bool) {
    let Some((b, local)) = near else { return };
    let (show, wet) = (aero::share_at(hero.flow.air.pressure_pa), aero::moisture(b.terrain));
    let (sound, clock, up) = (controls::sound_speed(&hero.flow), hero.clock, local.normalize_or(DVec3::Y));
    let way = b.orient.inverse() * dir;
    hero.feel.shove(dir * -(tune::SHOVE_LAUNCH.0 + (tune::SHOVE_LAUNCH.1 - tune::SHOVE_LAUNCH.0) * charge));
    hero.sound.tell(What::Launch, charge);
    if ground {
        hero.aero.blast(b.obj, clock, local - up * tune::STAND_M, up, 3.0 + 9.0 * charge, sound, show);
    }
    hero.aero.gust(b.obj, clock, local, way, 0.5 + 0.7 * charge, 10.0 + 22.0 * charge, sound, show, wet);
}

/// Dust at his feet carried off along the ground with him (`BlastKind::Wake`): his velocity over the ground less `WAKE_BACK_MS`, and
/// `side` (of his speed) out to his right (negative: his left).
fn feet_wake(hero: &mut Hero, size: f64, style: Style, side: f64) {
    if let Frame::Attached { obj, local_pos, local_vel, .. } = hero.frame {
        let up = local_pos.normalize_or(DVec3::Y);
        let feet = local_pos - up * tune::STAND_M;
        let right = local_vel.cross(up).normalize_or_zero();
        let speed = local_vel.length();
        let drift = local_vel * ((speed - tune::WAKE_BACK_MS).max(0.0) / speed.max(1e-9)) + right * side * speed;
        hero.blasts.push(Blast { obj, local: feet, kind: BlastKind::Wake(size, style, drift), shake_m: 0.0 });
    }
}

/// On his feet on a super run or still coming down from one (`Hero::coast`): the speed's roar, buffet, streaks and widening view,
/// as fast flight has them, so Space into fast flight goes straight on with them. (Not by speed alone: a slide down a steep slope
/// passes the sprint's speed too.)
pub fn feet_fast(hero: &Hero) -> bool {
    feet_fast_of(hero.state, hero.coast)
}

/// The same, from what it goes by.
pub fn feet_fast_of(state: State, coast: bool) -> bool {
    state.on_foot() && coast
}

/// Dust behind his feet at speed (the user, 2026-12-01: "dust kicking up behind his feet"): a burst at each footfall of the walk's
/// blend (its phase through 0, the left foot, and 0.5, the right), at most one every `RUN_DUST_GAP_S`, bigger with his speed and past
/// the barrier; spray over the sea. Each is carried along in his wake, out to that foot's side, slowing (`feet_wake`): it streams
/// back past the camera behind him (left where it rose, it would be behind the camera at once).
fn run_dust(hero: &mut Hero, scene: &Scene, near: Option<(&BodyInfo, DVec3)>, speed: f64) {
    let phase = hero.director.phase();
    let last = std::mem::replace(&mut hero.dust_phase, phase);
    let (from, full) = tune::RUN_DUST_MS;
    if hero.state != State::Grounded || speed < from || hero.clock - hero.dust_t < tune::RUN_DUST_GAP_S {
        return;
    }
    let left = phase < last;
    let footfall = left || (last < 0.5 && phase >= 0.5);
    let Some((b, local)) = near.filter(|_| footfall) else { return };
    let k = ((speed - from) / (full - from)).clamp(0.0, 1.0);
    let past = if controls::supersonic(&hero.flow, speed) { tune::RUN_DUST_SUPER } else { 1.0 };
    let size = (tune::RUN_DUST_M.0 + (tune::RUN_DUST_M.1 - tune::RUN_DUST_M.0) * k * (2.0 - k)) * past;
    // Plumes rising, every `RUN_DUST_RING_EVERY`th low along the ground (an odd number, so both feet throw both).
    hero.dust_n = hero.dust_n.wrapping_add(1);
    let sea = (scene.footing)(b, local) == Footing::Sea;
    let style = if sea {
        Style::Spray
    } else if hero.dust_n % tune::RUN_DUST_RING_EVERY == 0 {
        Style::Ring
    } else {
        Style::Plume
    };
    let size = if sea { size * tune::RUN_SPRAY_SHARE } else { size };
    hero.dust_t = hero.clock;
    hero.sound.tell(What::Step, 0.5 + 0.7 * k);
    feet_wake(hero, size, style, if left { -tune::WAKE_SIDE } else { tune::WAKE_SIDE });
}

/// Low and fast in the air he tears up what's under him: the front at his sides meets the ground and lifts its dust, or beats the sea
/// into spray, to one side and the other, stronger the lower and the faster (`tune::SKIM_*`).
fn skim(hero: &mut Hero, scene: &Scene, near: Option<(&BodyInfo, DVec3)>, height: Option<f64>, speed: f64) {
    let Some(height) = height.filter(|h| *h < tune::SKIM_HIGH_M) else { return };
    let k = super::smooth(tune::SKIM_MS.0, tune::SKIM_MS.1, speed) * (1.0 - (height / tune::SKIM_HIGH_M).max(0.0)).sqrt() * aero::share_at(hero.flow.air.pressure_pa);
    if hero.state.on_foot() || k < 0.05 || hero.clock - hero.dust_t < tune::SKIM_GAP_S {
        return;
    }
    let (Some((b, local)), Frame::Attached { obj, local_vel, .. }) = (near, hero.frame) else { return };
    hero.dust_t = hero.clock;
    hero.dust_n = hero.dust_n.wrapping_add(1);
    let side = if hero.dust_n % 2 == 0 { 1.0 } else { -1.0 };
    let up = local.normalize_or(DVec3::Y);
    let right = local_vel.cross(up).normalize_or_zero();
    let size = tune::SKIM_M.0 + (tune::SKIM_M.1 - tune::SKIM_M.0) * k;
    let under = local + right * side * (0.35 * height + 1.5);
    let kind = match (scene.footing)(b, under) {
        Footing::Sea => BlastKind::Skim(size * tune::SKIM_SPRAY_SHARE, controls::skim_loud(height, speed, hero.flow.mach) * aero::share_at(hero.flow.air.pressure_pa)),
        Footing::Land => {
            let flat = local_vel - up * local_vel.dot(up);
            let drift = flat * ((speed - tune::WAKE_BACK_MS).max(0.0) / speed.max(1.0)) + right * side * tune::WAKE_SIDE * speed;
            BlastKind::Wake(size, if hero.dust_n % 3 == 0 { Style::Plume } else { Style::Ring }, drift)
        }
        Footing::Nothing => return,
    };
    hero.blasts.push(Blast { obj, local: under, kind, shake_m: 0.0 });
}

/// A boom of the controls' own (a boost stack), outside F9's barrier: its sound loud by `q` (Pa), a ring where
/// he is, the camera's kick.
fn stack_boom(hero: &mut Hero, near: Option<(&BodyInfo, DVec3)>, q: f64) {
    hero.sound.stack(q.max(1.0e4), hero.stacks);
    if let Some((b, local)) = near {
        let dir = b.orient.inverse() * hero.air_dir;
        let (show, sound) = (fx::air_show(q, hero.flow.air.pressure_pa), controls::sound_speed(&hero.flow));
        let (speed, wet) = (hero.flow.speed * tune::STACK_FACTOR, aero::moisture(b.terrain));
        hero.aero.boom(b.obj, local, dir, speed, sound, show, wet, hero.clock, hero.stacks as f64);
    }
    hero.kick_camera(tune::KICK_STACK);
    hero.feel.shove(hero.air_dir * -tune::SHOVE_STACK);
}

/// Step 10: buildings of this frame's list broken (a hit at `BREAK_SPEED_MS`, a punch): into `Hero::breaks` for `update_broken`, with the
/// smash's sound, a burst of dust at the foot and a kick of the camera.
fn break_buildings(hero: &mut Hero, solids: &Solids, which: impl Iterator<Item = usize>, broken: &super::breakable::BrokenSet) {
    let Some(obj) = solids.obj else { return };
    for i in which {
        let Some(s) = solids.list.get(i) else { continue };
        if broken.has(&s.key) || hero.breaks.iter().any(|b| b.key.same(&s.key)) {
            continue;
        }
        let across = s.size.x.max(s.size.z);
        hero.breaks.push(super::breakable::Broken { key: s.key, obj, centre: s.centre, height: s.size.y, across, t0: 0.0 });
        hero.sound.building_breaks();
        hero.blasts.push(Blast { obj, local: s.foot, kind: BlastKind::Dust((across * 0.8).clamp(6.0, 60.0), Style::Plume), shake_m: across.min(40.0) });
        hero.kick_camera(0.5);
    }
}

/// Past the barrier in air near buildings, the pressure he drags breaks their windows: glass out of the nearest faces, and its sound. They
/// stand (only what he hits comes down).
fn break_windows(hero: &mut Hero, solids: &Solids, boomed: bool) {
    let fast = hero.flow.in_air() && hero.flow.mach > 1.0 && hero.flow.air.pressure_pa > tune::WINDOWS_PA;
    if !(boomed || fast) || hero.clock - hero.shattered < tune::WINDOWS_GAP_S {
        return;
    }
    let (Frame::Attached { obj, local_pos, .. }, Some(on)) = (hero.frame, solids.obj) else { return };
    if on != obj || solids.list.is_empty() {
        return;
    }
    let mut near: Vec<(f64, DVec3, f64)> = solids
        .list
        .iter()
        .filter(|s| s.size.y > 5.0)
        .map(|s| {
            let (across, toward) = (0.5 * s.size.x.max(s.size.z), local_pos - s.foot);
            let up = s.foot.normalize_or(DVec3::Y);
            let flat = toward - up * toward.dot(up);
            (flat.length() - across, s.foot + flat.normalize_or_zero() * across.min(flat.length()), s.size.y)
        })
        .filter(|(d, ..)| *d < tune::WINDOWS_M)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    if near.is_empty() {
        return;
    }
    hero.shattered = hero.clock;
    hero.sound.tell(What::Windows, 1.0);
    for (_, at, tall) in near.into_iter().take(4) {
        hero.blasts.push(Blast { obj, local: at, kind: BlastKind::Dust(tall.min(60.0), Style::Glass), shake_m: 0.0 });
    }
}

/// Only a hover that follows a sea landing rides subsequent waves. The
/// player's free hover at any other altitude still holds exactly still.
fn ride_sea(hero: &mut Hero, s: &Scene, dt: f64) {
    let Some(sea) = hero.sea_hover.take() else { return };
    let Frame::Attached { obj, local_pos, .. } = &mut hero.frame else { return };
    if hero.state != State::Hover || sea != *obj { return; }
    let Some(b) = s.bodies.iter().find(|b| b.obj == sea) else { return };
    let Some(surface) = crate::ocean::vehicles::support(b.radius, b.shape, b.terrain, *local_pos) else { return };
    if !surface.afloat || surface.ice { return; }
    if s.solids_on(sea).and_then(|so| so.roof(*local_pos, s.stand_m)).is_some_and(|r| r.radial > surface.radial) { return; }
    let floor = surface.radial + s.stand_m;
    *local_pos = local_pos.normalize_or(DVec3::Y) * sea_hover_radius(local_pos.length(), floor, dt);
    hero.sea_hover = Some(sea);
}

fn sea_hover_radius(current: f64, floor: f64, dt: f64) -> f64 {
    // Smooth small wavelets. A large crest must still lift his soles
    // immediately, before the contact sweep can mistake it for a dive.
    let target = floor + tune::SEA_HOVER_M;
    (target + (current - target) * (-dt / 0.18).exp()).max(floor + 0.15)
}

fn hover_over_sea(hero: &mut Hero, s: &Scene) {
    if let Frame::Attached { obj, local_pos, local_vel, .. } = &mut hero.frame {
        if let Some(b) = s.bodies.iter().find(|b| b.obj == *obj) {
            let g = (s.ground)(b, *local_pos);
            let to = g.radial + s.stand_m + tune::SEA_HOVER_M;
            hero.sea_hover = Some(*obj);
            hero.ease += local_pos.length() - to;
            *local_pos = local_pos.normalize_or(DVec3::Y) * to;
            *local_vel = DVec3::ZERO;
        }
    }
    hero.state = State::Hover;
    hero.keys_up_first = true;
}

/// He's come down: F4's three landings where there's land, the sea's hover, a stop on anything else. He stops where he hit it, not
/// where a flight's slide went on to.
fn touch_down(hero: &mut Hero, s: &Scene, into: f64, out: &Outcome, ocean: bool) {
    let Frame::Attached { obj, local_pos, .. } = &mut hero.frame else {
        hero.state = State::Hover;
        return;
    };
    let obj = *obj;
    *local_pos = out.at;
    let local_pos = out.at;
    let Some(b) = s.bodies.iter().find(|b| b.obj == obj) else { return };
    hero.state_t = 0.0;
    match (s.footing)(b, local_pos) {
        // Off a ledge on a super run, or coming down from one: he runs on from where he lands, with a puff of dust, short of a
        // fall hard enough to crater (a glancing touch at that speed would otherwise be a crash and a dead stop).
        Footing::Land if hero.short_fall && hero.coast && into < tune::HARD_LANDING_MS => {
            hero.state = State::Grounded;
            hero.frame.set_local_velocity(out.along);
            feet_dust(hero, (1.0 + into * 0.15).min(6.0), Style::Plume);
        }
        Footing::Land => match ground::landing_of(into, out.speed) {
            Landing::Soft => {
                hero.state = State::Grounded;
                hero.frame.set_local_velocity(out.along.clamp_length_max(tune::SPRINT_MS));
            }
            Landing::Short => {
                hero.state = State::Land;
                hero.frame.set_local_velocity(DVec3::ZERO);
            }
            Landing::Hard => {
                hero.state = State::HardLanding;
                hero.frame.set_local_velocity(DVec3::ZERO);
                hero.impact = Some(Impact::Hard { obj, local: local_pos, speed: out.speed });
                hero.sound.hard_landing();
                hero.struck = out.along - local_pos.normalize_or(DVec3::Y) * into;
                let radius = impact::crater_radius(out.speed);
                hero.blasts.push(Blast { obj, local: local_pos, kind: BlastKind::Crater(radius), shake_m: radius });
                let (show, sound) = (aero::share_at(hero.flow.air.pressure_pa), controls::sound_speed(&hero.flow));
                let up = local_pos.normalize_or(DVec3::Y);
                hero.aero.blast(obj, hero.clock, local_pos - up * tune::STAND_M, up, 1.8 * radius, sound, show);
                // The view drops with him and bounces.
                hero.feel.shove(b.orient * up * -(tune::SHOVE_LANDING * into).min(26.0));
                hero.feel.knock(0.0, -(0.02 * into).min(1.6));
                hero.kick_camera((0.35 + into / 400.0).min(1.0));
                hero.sound.tell(What::Smash, (0.4 + radius / 7.0).min(2.5));
            }
        },
        Footing::Sea => {
            hero.impact = Some(Impact::Splash { obj, local: local_pos, speed: out.speed });
            let size = impact::splash_size(out.speed);
            let kind = if ocean {
                // The physical entry already drives spray and spatial sound.
                BlastKind::Shake
            } else {
                hero.sound.splash(out.speed);
                BlastKind::Dust(size, Style::Spray)
            };
            hero.blasts.push(Blast { obj, local: local_pos, kind, shake_m: size * 0.5 });
            hover_over_sea(hero, s);
        }
        Footing::Nothing => {
            hero.state = State::Hover;
            hero.frame.set_local_velocity(DVec3::ZERO);
            // With Ctrl still held every frame would be a take-off and this stop, and each take-off a sound.
            hero.ctrl_up_first = true;
        }
    }
}

/// F4's Hyper: a tier of flight. (`Director::tier` also follows a fall's speed, and a fall isn't Hyper: no flight ends when
/// the air slows it.)
fn flying_hyper(state: State, tier: Tier) -> bool {
    state == State::Flight && tier == Tier::Hyper
}

/// F10's "leaving Hyper", from last frame's `flying_hyper`: slowing, X, Z, a Go To, the sea's stop. On his feet he's crashed, and that
/// has its own sound.
fn leaves_hyper(was_hyper: bool, state: State, tier: Tier) -> bool {
    was_hyper && !flying_hyper(state, tier) && !state.on_foot()
}

/// Model space (Z up, +Y forward) to the port's (Y up, -Z forward): `draw.rs` `model_to_port` as a turn.
fn model_to_port_q() -> Quat {
    Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)
}

/// The controls as in the user's Viltrumite mod (`controls.rs`), the part that changes how he moves: Space's tap, charge and
/// launch, Z and X, the super jump, the double taps of W and S, the dive, the charge's tremble. `hero_move` calls it right
/// after `impact::start` and before the frame's carry, and it must stay there: falling, the carry and the step belong
/// together (`Frame::carry`), and a state changed after the carry throws him by the ground's turn. `aim_now`: where the
/// camera looks; `near_now`: the nearest body and his place in its frame, as the frame began. Returns whether he was past
/// the sound barrier in fast flight as the frame began, which the flight's steering reads.
#[allow(clippy::too_many_arguments)]
fn keys_before_carry(hero: &mut Hero, input: &ModInput, scene: &Scene, aim_now: DVec3, near_now: Option<(&BodyInfo, DVec3)>, travelling: bool, busy: bool, dt: f64) -> bool {
    // The controls as in the user's Viltrumite mod (`controls.rs`). Space: a tap takes off (on the ground) or drops (hovering); held
    // it charges, and let go it launches into fast flight (a full charge past the barrier), or past the barrier adds a boost stack.
    let now = hero.clock;
    let speed_now = hero.frame.velocity(&scene).length();
    let super_on = hero.fast && controls::supersonic(&hero.flow, speed_now);
    let up_now = near_now.map(|(b, local)| b.orient * local.normalize_or(DVec3::Y));
    // Ctrl+Space on the ground: the super jump (D1; Space alone takes off now).
    let jump = input.space_pressed && input.ctrl && hero.state == State::Grounded && !travelling && !busy;
    let space_ok = !travelling && !busy && !jump && !hero.dive && matches!(hero.state, State::Grounded | State::Hover | State::Flight);
    // On a super run Space takes off as it goes down: at that speed it's always fast flight, so there's no waiting to tell a tap from
    // a charge (`SpaceEvent::Tap`'s super run branch).
    let space_ev = if space_ok && input.space_pressed && hero.state == State::Grounded && hero.super_run {
        hero.space.cancel();
        SpaceEvent::Tap
    } else if space_ok {
        let full = if super_on { tune::STACK_CHARGE_S } else { tune::LAUNCH_CHARGE_S };
        hero.space.step(input.space_pressed, input.space, now, dt, full)
    } else {
        hero.space.cancel();
        SpaceEvent::Idle
    };
    // The keys that change how he moves, before the frame's carry: falling, it and the step belong together (`Frame::carry`).
    if input.z && !travelling && !input.shift && !input.ctrl && !input.alt {
        // Z stops him, whatever he's doing (Go To's stop is input_controls'). On his feet he stays on them.
        if !hero.state.on_foot() {
            hero.state = State::Hover;
        }
        hero.frame.set_velocity(&scene, DVec3::ZERO);
        (hero.fast, hero.dive, hero.stacks) = (false, false, 0);
        hero.space.cancel();
        hero.lock = None;
    } else if input.x_pressed && !travelling && !busy && matches!(hero.state, State::Hover | State::Flight) && !input.alt {
        // X drops him too (as a tap of Space hovering does).
        drop_out(hero, &scene);
    } else if input.space_pressed && !busy && matches!(hero.state, State::Falling | State::Jump) {
        // F4: he holds still where he is, at once.
        hero.frame.set_velocity(&scene, DVec3::ZERO);
        hero.state = State::Hover;
    } else if jump {
        hero.sound.jump(hero.frame.velocity(&scene).length() >= tune::GAIT_SPRINT_MS.1);
        hero.frame.kick_up(tune::JUMP_MS);
        hero.state = State::Jump;
        hero.short_fall = true;
        hero.super_run = false;
    }
    let sound_ms = controls::sound_speed(&hero.flow);
    let lerp = |(a, b): (f64, f64), k: f64| a + (b - a) * k;
    match space_ev {
        SpaceEvent::Started => hero.sound.charge_start(),
        SpaceEvent::Tap => match hero.state {
            State::Grounded if hero.super_run => {
                // Off a super run: straight into fast flight at its speed (at least fast flight's least), a little up, the run's
                // roar, buffet and widening going straight on. Its ramp starts at that speed: W is still held, so `fast_step`
                // never sees it pressed and would otherwise climb from where an old flight left it.
                let v = hero.frame.velocity(&scene);
                let up = up_now.unwrap_or(DVec3::Y);
                let speed = speed_now.max(tune::FAST_MIN_MS);
                let dir = (v.normalize_or(aim_now) + up * tune::RUN_TAKE_OFF_UP).normalize();
                feet_wake(hero, (1.5 + speed / 60.0).min(8.0), Style::Plume, 0.0);
                hero.state = State::Flight;
                hero.fast = true;
                hero.super_run = false;
                hero.ramp_t = ramp_time(speed);
                hero.rise_t = tune::TAKE_OFF_RISE_S;
                hero.take_off_level = true;
                hero.frame.set_velocity(&scene, dir * speed);
                hero.sound.boost_start();
            }
            State::Grounded => {
                // Up into a hover, rising to `TAKE_OFF_HEIGHT_M`.
                hero.state = State::Flight;
                hero.rise_t = tune::TAKE_OFF_RISE_S;
                hero.super_run = false;
                hero.sound.take_off_ground();
                feet_dust(hero, 1.2, Style::Plume);
            }
            State::Hover | State::Flight if !hero.fast => drop_out(hero, &scene),
            _ => {}
        },
        SpaceEvent::Release(c) if c >= tune::CHARGE_LEAST => {
            if hero.state == State::Grounded {
                // The ground launch: where he looks, at least 15 degrees up, faster the longer it charged.
                let dir = controls::launch_dir(aim_now, up_now.unwrap_or(aim_now));
                hero.state = State::Flight;
                hero.fast = true;
                hero.super_run = false;
                hero.frame.set_velocity(&scene, dir * controls::launch_speed(0.0, c, sound_ms));
                hero.sound.launch();
                hero.kick_camera(lerp(tune::KICK_LAUNCH, c));
                launch_blast(hero, near_now, dir, c, true);
                feet_dust(hero, 1.5 + 2.0 * c, Style::Plume);
                feet_dust(hero, 1.5 + 3.0 * c, Style::Ring);
            } else if super_on {
                // Past the barrier only a full charge does anything: a boost stack, with its own boom.
                if c >= 0.999 && hero.stacks < tune::STACKS_MAX {
                    hero.stacks += 1;
                    let v = hero.frame.velocity(&scene);
                    hero.frame.set_velocity(&scene, v * tune::STACK_FACTOR);
                    stack_boom(hero, near_now, hero.flow.q.max(1.0));
                    info!("viltrumite: boost stack {}: {:.0} m/s", hero.stacks, speed_now * tune::STACK_FACTOR);
                }
            } else if matches!(hero.state, State::Hover | State::Flight) {
                // A launch from a hover (where he looks) or from fast flight (the way he's going).
                let v = hero.frame.velocity(&scene);
                let dir = if hero.fast { v.normalize_or(aim_now) } else { aim_now };
                hero.state = State::Flight;
                hero.fast = true;
                hero.frame.set_velocity(&scene, dir * controls::launch_speed(speed_now, c, sound_ms));
                hero.sound.launch();
                hero.kick_camera(lerp(tune::KICK_LAUNCH, c));
                launch_blast(hero, near_now, dir, c, false);
            }
        }
        _ => {}
    }
    // W twice: from a hover into fast flight; on the ground with Shift held, the super run. S twice: out of fast flight to a hover.
    let tap_w = !travelling && !busy && controls::double_tap(&mut hero.tap_w, input.w_pressed, now);
    let tap_s = !travelling && !busy && controls::double_tap(&mut hero.tap_s, input.s_pressed, now);
    match hero.state {
        State::Grounded if tap_w && input.shift && !hero.space.charging && !hero.super_run => {
            // The push-off: dust out along the ground and up at his feet, a kick of the camera, fast flight's whoosh. Its boom is
            // F9's own, when he passes the barrier (`air_and_readout`), as in flight.
            hero.super_run = true;
            feet_dust(hero, 2.5, Style::Ring);
            feet_dust(hero, 1.5, Style::Plume);
            hero.kick_camera(tune::KICK_SUPER_RUN);
            hero.sound.boost_start();
        }
        // (Locked on, W alone: off to it.)
        State::Hover | State::Flight if (tap_w || (input.w && hero.lock.is_some() && !travelling && !busy)) && !hero.fast && !hero.space.charging => {
            let v = hero.frame.velocity(&scene);
            hero.state = State::Flight;
            hero.fast = true;
            hero.frame.set_velocity(&scene, aim_now * (tune::FAST_MIN_MS * tune::FAST_ENTRY_SHARE).max(v.length()));
            hero.sound.boost_start();
        }
        State::Flight if tap_s && hero.fast && !hero.dive => {
            let v = hero.frame.velocity(&scene);
            hero.fast = false;
            hero.stacks = 0;
            hero.frame.set_velocity(&scene, v.clamp_length_max(tune::LAUNCH_TOP_MACH * sound_ms) * tune::FAST_TO_HOVER_SHARE);
            hero.sound.boost_end();
        }
        _ => {}
    }
    if hero.state == State::Flight && hero.fast && input.s && hero.stacks > 0 {
        info!("viltrumite: boost stacks cleared (S): {} lost", hero.stacks);
        hero.stacks = 0;
    }
    // Ctrl in fast flight: the dive, straight down into a landing; let go before the ground, he pulls up into a hover.
    if hero.state == State::Flight && hero.fast && !travelling {
        if input.ctrl && !hero.dive {
            hero.dive = true;
            hero.stacks = 0;
        } else if !input.ctrl && hero.dive {
            hero.dive = false;
            hero.fast = false;
            let v = hero.frame.velocity(&scene);
            hero.frame.set_velocity(&scene, v * tune::DIVE_PULL_UP_SHARE);
            hero.sound.boost_end();
        }
    }
    // The charge's tremble: building to a rumble on the ground, half that in the air.
    if hero.space.charging {
        let k = if hero.state == State::Grounded { 1.0 } else { 0.5 };
        hero.shake = hero.shake.max(k * lerp(tune::CHARGE_TREMBLE, hero.space.charge));
    }
    super_on
}

/// A test's log of the air (`hero boom FILE`): a line a frame. `carried`: a Go To or a landing carries him.
fn log_air(hero: &mut Hero, boom_event: &Option<BoomEvent>, height: Option<f64>, carried: bool) {
    // A test's log of the air.
    if let Some(log) = hero.boom_log.as_mut() {
        let f = &hero.flow;
        let event = match boom_event {
            Some(BoomEvent::Boom(_)) => "Boom",
            Some(BoomEvent::End) => "End",
            None => "",
        };
        log.write(&format!(
            "{:.4},{:?},{:.1},{:.2},{:.4},{:.4},{:.4e},{:.3},{:.1},{:.1},{:?},{event},{},{:.3},{:.3},{:.3},{:.3}\n",
            hero.clock,
            hero.state,
            height.unwrap_or(f64::NAN),
            f.speed,
            f.mach,
            f.air.pressure_pa,
            f.air.density,
            f.q,
            f.skin_k,
            hero.heat_k,
            hero.boom.state,
            carried as u8,
            // (The body's glow column: always 0 since it went, 2026-11-12; kept so the scripts' columns stay.)
            0.0,
            fx::shell_at(hero.fx.gas_k()),
            fx::trail_at(hero.fx.gas_k()),
            aero::vapour_cone(f.mach, 0.0, 1.0, fx::air_show(f.q, f.air.pressure_pa)).0,
        ));
    }
}

/// A test's trace of his motion (`hero trace FILE [BODY]`): a line a frame, in the body's frame.
#[allow(clippy::too_many_arguments)]
fn log_trace(hero: &mut Hero, bodies: &[BodyInfo], near: Option<(&BodyInfo, DVec3)>, pos: UPos, cam: &FlyCamera, up_body: DVec3, sim: &SimTime, height: Option<f64>, speed: f64, v: DVec3) {
    // A test's trace.
    if let Some(trace) = hero.trace.as_mut() {
        let body = trace.body.and_then(|o| bodies.iter().find(|b| b.obj == o)).or(near.map(|n| n.0));
        let local = body.map_or(DVec3::ZERO, |b| to_local(b, pos));
        let seen = cam.rot.inverse() * pos.delta_m(cam.pos);
        // How far the view is rolled off his horizon.
        let roll = up_body.dot(cam.rot * DVec3::X).clamp(-1.0, 1.0).asin().to_degrees();
        // How far his front, an upright clip's quarter turn taken off (where the flying clips lead), is off his velocity
        // (degrees), and that turn's share.
        let lead = hero.rot * upright_turn(hero.upright).inverse() * DVec3::NEG_Z;
        let lead_deg = v.try_normalize().map_or(0.0, |d| lead.dot(d).clamp(-1.0, 1.0).acos().to_degrees());
        trace.write(&format!(
            "{:.7},{:.9},{},{},{:?},{:?},{:.5},{:.5},{:.5},{:.4},{:.4},{:.4},{:.4},{:.4},{:.5},{:.5},{:.5},{:.4},{:.2},{:.3}\n",
            hero.clock,
            sim.jd,
            sim.rate,
            hero.frame.attached() as u8,
            hero.state,
            hero.director.pose,
            local.x,
            local.y,
            local.z,
            height.unwrap_or(0.0),
            speed,
            v.x,
            v.y,
            v.z,
            seen.x,
            seen.y,
            seen.z,
            roll,
            lead_deg,
            hero.upright,
        ));
    }
}

/// His body's turn this frame: along the aim when slow, along his velocity when fast, on his feet towards where he's going.
/// Gives his up (the horizon's), the way he's going and how steeply he climbs (degrees), which the clips read.
#[allow(clippy::too_many_arguments)]
fn turn_body(hero: &mut Hero, near: Option<(&BodyInfo, DVec3)>, v: DVec3, speed: f64, fwd: DVec3, aim_up: DVec3, walking: bool, dt: f64) -> (DVec3, DVec3, f64) {
    // His body: along the aim when slow, along his velocity when fast (F4).
    let up_body = near.and_then(|(b, local)| camera::horizon_up(b, local)).unwrap_or(aim_up);
    let level = |look: DVec3, up: DVec3| {
        let flat = look - up * look.dot(up);
        // Looking straight along his up: the view's own up tells his heading.
        if flat.length() < 0.05 { facing(aim_up * -look.dot(up).signum(), up) } else { facing(flat, up) }
    };
    let dir = v.try_normalize().unwrap_or(fwd);
    let climb_deg = dir.dot(up_body).clamp(-1.0, 1.0).asin().to_degrees();
    let along = speed > tune::BODY_ALONG_VELOCITY_MS && hero.state == State::Flight;
    // On his feet: towards where he's going, or the aim when he stands; held for a turn clip and a landing.
    let holds = hero.director.turning() || hero.hold_body;
    let landing = matches!(hero.state, State::Land | State::HardLanding);
    let stands = hero.state == State::Grounded && !walking && speed < tune::GAIT_IDLE_MS.0;
    let body_tau = if landing {
        tune::LAND_UPRIGHT_TAU_S
    } else if stands {
        tune::STAND_TURN_TAU_S
    } else {
        tune::BODY_TAU_S
    };
    // His body without an upright clip's quarter turn: that goes with the clips' crossfade, off the easing (eased, it lagged
    // the crossfade and he swung off his way while the pose blended); `play_clips` puts it back at the new share.
    let base = (hero.rot * upright_turn(hero.upright).inverse()).normalize();
    let target = if landing {
        // Down from a head-first dive he's upright at once, still facing where he was going.
        level(base * DVec3::NEG_Z, up_body)
    } else if holds {
        base
    } else if hero.state == State::Grounded && !stands {
        // A super run: leaning into the speed, and banking into a turn by its pull against gravity.
        let k = ((speed - tune::SPRINT_MS) / (tune::SUPER_RUN_LEAN_FULL_MS - tune::SPRINT_MS)).clamp(0.0, 1.0);
        if k > 0.0 && dt > 1e-4 {
            let accel = (v - hero.last_vel) / dt;
            let side = dir.cross(up_body).normalize_or_zero();
            let g = hero.readout.gravity_g.max(0.05) * 9.806_65;
            let most = tune::SUPER_RUN_BANK_DEG.to_radians();
            let bank = (accel.dot(side) / g).atan().clamp(-most, most) * k;
            let lean = (k * (2.0 - k)) * tune::SUPER_RUN_LEAN_DEG.to_radians();
            level(dir, up_body) * DQuat::from_rotation_x(-lean) * DQuat::from_rotation_z(-bank)
        } else {
            level(dir, up_body)
        }
    } else if along {
        // Over into the turn, nose up to brake (`feel.rs`).
        flight_frame(dir, up_body, aim_up, 0.0) * DQuat::from_rotation_x(hero.feel.flare) * DQuat::from_rotation_z(-hero.feel.bank)
    } else {
        level(fwd, up_body)
    };
    hero.rot = (base.slerp(target, 1.0 - (-dt / body_tau).exp()).normalize() * upright_turn(hero.upright)).normalize();
    (up_body, dir, climb_deg)
}

/// His body flying fast: its front along his velocity `dir`, its up the horizon's (the view's `aim_up` when he goes nearly
/// straight along it). The flying clips lie along that front, chest down. `upright` (0 to 1) is for an upright clip
/// (HyperUp's arm up): the frame turned a quarter about his right (`upright_turn`), so its head leads along `dir` and his
/// chest is where the lying clips' is. (It went by the view before, with "face the ground" when the view was along his
/// way, which is most of the time in fast flight: climbing, that lies along his way, and he flew level, his head to one side.)
fn flight_frame(dir: DVec3, up_body: DVec3, aim_up: DVec3, upright: f64) -> DQuat {
    facing(dir, if dir.dot(up_body).abs() > 0.95 { aim_up } else { up_body }) * upright_turn(upright)
}

/// An upright clip's share of a quarter turn about his right (`flight_frame`): his head to where his front was.
fn upright_turn(share: f64) -> DQuat {
    DQuat::from_rotation_x(-std::f64::consts::FRAC_PI_2 * share)
}

/// The clips this frame: what the poses' director is told (`Cue`), its step, and a finished turn clip's turn handed to his
/// body.
#[allow(clippy::too_many_arguments)]
fn play_clips(hero: &mut Hero, input: &ModInput, assets: &HeroAssets, flight_in: &FlightIn, v: DVec3, speed: f64, fwd: DVec3, dir: DVec3, up_body: DVec3, climb_deg: f64, walking: bool, was_hyper: bool, dt: f64) {
    // The clips.
    // (In the frame without an upright clip's quarter turn: the leans are the lying clips', and in it his way is ahead.)
    let body_inv = (hero.rot * upright_turn(hero.upright).inverse()).inverse();
    let in_body = body_inv * v;
    // (Fast flight steers towards the look: its lean says how far.)
    let steer = body_inv * flight_in.wish.try_normalize().unwrap_or(if hero.fast { fwd } else { dir });
    let slow = speed <= tune::BODY_ALONG_VELOCITY_MS;
    let lean = if slow {
        [(in_body.x / tune::FLY_MS) as f32, (in_body.y / tune::FLY_MS) as f32, (-in_body.z / tune::FLY_MS) as f32]
    } else {
        [(steer.x * 2.0) as f32, (steer.y * 2.0) as f32, 0.0]
    };
    let forwardish = dir.dot(fwd) > 0.7;
    // On his feet: how far the aim is off where he faces.
    let facing_now = hero.rot * DVec3::NEG_Z;
    let aim_flat = fwd - up_body * fwd.dot(up_body);
    let off_aim_deg = if hero.state == State::Grounded && aim_flat.length() > 0.05 {
        facing_now.cross(aim_flat).dot(up_body).atan2(facing_now.dot(aim_flat)).to_degrees()
    } else {
        0.0
    };
    let air_moves = !hero.state.on_foot() && hero.state != State::Jump && !(hero.state == State::Falling && hero.short_fall);
    // On his feet, the way he goes over the ground in his body's axes (+X his right, -Z his front): what the walk's blend
    // picks its directions by, so his feet follow the real motion while his body turns to it.
    let flat = DVec2::new(in_body.x, -in_body.z);
    let move_dir = if hero.state.on_foot() && flat.length() > tune::MOVE_DIR_MIN_MS { (flat / flat.length()).as_vec2().to_array() } else { [0.0; 2] };
    let cue = Cue {
        move_dir,
        state: hero.state,
        speed,
        climb_deg,
        sideways: slow && !forwardish,
        lean: if air_moves { lean } else { [0.0; 3] },
        keys: flight_in.any() || hero.cruise.is_some() || hero.fast && (input.w || input.s),
        fast: hero.fast,
        braking: hero.fast && input.s,
        charging_ground: hero.space.charging && hero.state == State::Grounded,
        charging_air: hero.space.charging && matches!(hero.state, State::Hover | State::Flight) && !hero.fast,
        short_fall: hero.short_fall,
        sliding: hero.sliding && hero.state == State::Grounded,
        walking,
        off_aim_deg: if hero.hold_body { 0.0 } else { off_aim_deg },
    };
    let hero_ref = &mut *hero;
    hero_ref.director.update(&cue, &mut hero_ref.sampler, &assets.clips, dt as f32);
    if leaves_hyper(was_hyper, hero_ref.state, hero_ref.director.tier) {
        hero_ref.sound.leave_hyper();
    }
    if let Some(yaw) = hero.director.take_turned() {
        hero.rot = (hero.rot * DQuat::from_rotation_y(yaw)).normalize();
    }
    // An upright clip's quarter turn at the share the pose will be drawn with (`turn_body` eased him without it).
    let upright = hero.director.upright(dt as f32) as f64;
    hero.rot = (hero.rot * upright_turn(upright - hero.upright)).normalize();
    hero.upright = upright;
}

/// What the cape feels this frame (`Sampler::cape_in`). `was_rot`: his body's turn after the frame's carry, before his own.
#[allow(clippy::too_many_arguments)]
fn cape_frame(hero: &mut Hero, bodies: &[BodyInfo], near: Option<(&BodyInfo, DVec3)>, air_model: &Option<(ObjectRef, AirModel)>, pos: UPos, height: Option<f64>, v: DVec3, was_rot: DQuat, dt: f64) {
    // The cape's frame (`cape.rs`): what the cloth feels, in his model's axes. Clamped here while it's still f64: at 1000 c
    // what changes in a frame doesn't fit the cloth's numbers.
    if dt > 1e-4 {
        let a_frame = hero.frame.body().and_then(|o| bodies.iter().find(|b| b.obj == o)).map_or(DVec3::ZERO, |b| gravity_at(bodies, b.pos));
        // (Flying, his turns by how sharp they are, not by their pull: fast, a nudge of the mouse whipped the cape round him. Falling, exactly:
        // it falls with him and feels nothing.)
        let change = if hero.state == State::Falling { v - hero.last_vel } else { super::feel::felt(hero.last_vel, v) };
        let felt = gravity_at(bodies, pos) - a_frame - change / dt;
        let felt = if felt.is_finite() { felt.clamp_length_max(tune::CAPE_ACCEL_MAX as f64 * 2.0) } else { DVec3::ZERO };
        hero.felt += (felt - hero.felt) * (1.0 - (-dt / 0.05).exp());
        let air = air_model.as_ref().filter(|(o, _)| near.is_some_and(|(b, _)| b.obj == *o)).zip(height).map_or(0.0, |((_, a), h)| a.at(h).density);
        let to_model = (hero.rot.as_quat() * model_to_port_q()).inverse();
        let turn = to_model * (was_rot.as_quat() * model_to_port_q());
        hero.sampler.cape_in = CapeIn {
            dt: dt as f32,
            accel: to_model * hero.felt.as_vec3(),
            wind: to_model * (-v).clamp_length_max(tune::CAPE_WIND_MAX_MS as f64).as_vec3(),
            air: (air as f32 / tune::CAPE_AIR_FULL).clamp(0.0, 1.0),
            turn: turn.normalize(),
        };
        hero.last_vel = v;
    }
}

/// The free camera's place behind him (pulled in by a building in the way, floored over the ground), what carries him next
/// frame, and the view's shake, kick and widening dying out.
#[allow(clippy::too_many_arguments)]
fn place_camera(hero: &mut Hero, cam: &mut FlyCamera, scene: &Scene, solids: &Solids, near: Option<(&BodyInfo, DVec3)>, pos: UPos, speed: f64, dt: f64) {
    let (bodies, ground) = (scene.bodies, scene.ground);
    // The camera: exact, from his UPos (and the ground's new node, eased, as he's drawn). A floor over the ground of whatever it's in.
    hero.zoom = camera::ease_zoom(hero.zoom, speed, dt);
    hero.fire_m = camera::ease_fire(hero.fire_m, aero::fire_reach_m(hero.fx.gas_k()), dt);
    let back = camera::offset(cam.rot, camera_dist(hero));
    // It hangs on a spring (`feel.rs`): an offset from his exact place, so he still can't jitter against it.
    let share = if hero.fast || feet_fast(hero) { controls::speed_share(speed, controls::sound_speed(&hero.flow)) } else { 0.0 };
    let charge = match hero.action {
        _ if hero.space.charging => hero.space.charge,
        impact::Action::WindUp { held, .. } => controls::punch_charge(held as f64),
        impact::Action::Charge { t, .. } => (t as f64 / tune::THUNDERCLAP_HOLD_S.1).min(1.0),
        _ => 0.0,
    };
    let feel_in = FeelIn {
        dt,
        vel: hero.frame.velocity(scene),
        up: near.map_or(cam.rot * DVec3::Y, |(b, local)| b.orient * local.normalize_or(DVec3::Y)),
        flying: hero.state == State::Flight && speed > tune::BODY_ALONG_VELOCITY_MS,
        hanging: if matches!(hero.state, State::Hover | State::Flight) { 1.0 - (speed / tune::BODY_ALONG_VELOCITY_MS).min(1.0) } else { 0.0 },
        charge,
        fov: tune::FOV_KICK_DEG * hero.kick + tune::FOV_SPEED_DEG * share + tune::FOV_STACK_DEG * hero.stacks as f64,
        dist: hero.dist,
    };
    hero.feel.step(&feel_in);
    let back = back + hero.feel.camera_off(back);
    let eased = near.map_or(DVec3::ZERO, |(b, local)| b.orient * local.normalize_or(DVec3::Y) * hero.ease);
    // F7: under `CAM_PULL_UNDER_M` out, the camera is pulled in along the line of sight when a building crosses it (at once), and
    // let back out eased. (The line runs from his middle; the buildings are in the probe's body's frame.)
    let off = back + eased;
    let full = off.length();
    let allowed = near.filter(|(b, _)| full < tune::CAM_PULL_UNDER_M && solids.on(b.obj)).map_or(full, |(b, local)| {
        let cam_local = to_local(b, pos.offset_m(off));
        (solids.clear_share(local, cam_local, tune::CAM_PULL_CLEAR_M) * full).clamp(tune::CAM_PULL_MIN_M.min(full), full)
    });
    // The ground does the same: over land it comes in along its line, low, before it's lifted.
    let low = |b: &BodyInfo, local: DVec3| if (scene.footing)(b, local) == Footing::Land { tune::CAM_LOW_M } else { tune::CAM_FLOOR_M };
    let allowed = near.filter(|_| allowed < tune::CAM_PULL_UNDER_M).map_or(allowed, |(b, _)| {
        camera::pulled_in(allowed, |d| {
            let at = to_local(b, pos.offset_m(off * (d / full.max(1e-9))));
            camera::floored(ground(b, at), at, low(b, at)).is_none()
        })
    });
    hero.cam_pull = if allowed < hero.cam_pull { allowed } else { hero.cam_pull + (allowed - hero.cam_pull) * (1.0 - (-dt / tune::CAM_PULL_OUT_TAU_S).exp()) };
    let mut cam_pos = pos.offset_m(off * (hero.cam_pull.min(full) / full.max(1e-9)));
    for b in bodies {
        let rel = cam_pos.delta_m(b.pos);
        // (As far out as `keep_camera_above_ground` looks, whose push he'd take for something else moving the camera.)
        let top = b.terrain.map_or(b.radius, |t| t.top_radius().max(b.radius));
        if rel.length() > top * b.shape.max_element().max(1.0) * 1.2 {
            continue;
        }
        let local = b.orient.inverse() * rel;
        if let Some(lifted) = camera::floored(ground(b, local), local, low(b, local)) {
            cam_pos = b.pos.offset_m(b.orient * lifted);
        }
    }
    cam.pos = cam_pos;
    cam.chase_floor_m = Some(0.5 * tune::CAM_LOW_M);
    hero.cam_written = cam_pos;
    hero.world = (pos, hero.rot);
    hero.carrier = hero.frame.body().and_then(|o| bodies.iter().find(|b| b.obj == o)).map(|b| {
        let locked = hero.frame.turn_share(scene) >= 0.5;
        Follow::at(b.obj, locked, b.pos, b.orient)
    });

    // The camera's shake and kick die out; the view widens by the kick, fast flight's speed and the stacks (the user's mod).
    hero.shake = (hero.shake - tune::SHAKE_DECAY * dt).max(0.0);
    hero.kick = (hero.kick - tune::KICK_DECAY * dt).max(0.0);
    hero.fov_add = hero.feel.fov.at;
}

/// The air he goes through and what it does this frame (the flow, his heat, the buffet, the barrier), and the readout. Gives
/// the barrier's event and whether a Go To or a landing carried him, for a test's log.
#[allow(clippy::too_many_arguments)]
fn air_and_readout(hero: &mut Hero, scene: &Scene, near: Option<(&BodyInfo, DVec3)>, air_model: &Option<(ObjectRef, AirModel)>, time: &Time<Real>, sim: &SimTime, pos: UPos, height: Option<f64>, v: DVec3, speed: f64, carried_cam: Option<UPos>, carried_inertial: bool, dt: f64) -> (Option<BoomEvent>, bool) {
    let (bodies, spin) = (scene.bodies, scene.spin);
    // The readout.
    let a_frame = hero.frame.body().and_then(|o| bodies.iter().find(|b| b.obj == o)).map_or(DVec3::ZERO, |b| gravity_at(bodies, b.pos));
    // A Go To or a landing carries him at rest in his own frame (`follow_camera`): through the air he goes as fast as the camera
    // goes over the ground. (The camera, not him: he swings round it as the view turns.)
    let carried = carried_cam.zip(near).map(|(p, (b, _))| (b.obj, to_local(b, p)));
    let rate = if sim.paused { 0.0 } else { sim.rate };
    let carried_vel = match (carried, hero.carried_from, near) {
        (Some((obj, now)), Some((from_obj, from)), Some((b, _))) if obj == from_obj => {
            Some(b.orient * carried_velocity(now, from, time.delta_secs_f64(), carried_inertial, b.orient.inverse() * spin(b.obj), rate))
        }
        _ => None,
    };
    let through_air = match (carried, carried_vel) {
        (Some(_), Some(cv)) => cv.length(),
        (Some(_), None) => 0.0,
        (None, _) => speed,
    };
    // The way that is.
    let going = carried_vel.unwrap_or(v);
    if let Some(d) = going.try_normalize().filter(|_| through_air > 1.0) {
        hero.air_dir = d;
    }
    hero.carried_from = carried;
    let air_here = air_model.as_ref().filter(|(o, _)| near.is_some_and(|(b, _)| b.obj == *o)).zip(height);
    // D9, real physics: a Go To through the air booms and heats him as much as flying at that speed would, however fast (Shift+G
    // from 400 km: 160 km/s at 8.6 Pa, about 26,000 K). F9's look is clamped at 10,000 K; past it only the shell and the trail grow.
    hero.flow = air_here.map_or(Flow::vacuum(through_air), |((_, a), h)| a.flow(h, through_air));
    hero.heat_k = air::ease_heat(hero.heat_k, hero.flow.skin_k, dt);
    hero.fx.ease_gas(hero.flow.skin_k, hero.heat_k, dt);
    // Past the barrier in air: a steady buffet on the view (the user, 2026-11-07).
    let buffet = if hero.state.on_foot() && !feet_fast(hero) { 0.0 } else { controls::buffet(&hero.flow, hero.stacks) };
    hero.buffet += (buffet - hero.buffet) * (1.0 - (-tune::BUFFET_EASE * dt).exp());
    // F9's barrier.
    let boom_event = hero.boom.step(&hero.flow, hero.clock);
    match boom_event {
        Some(BoomEvent::Boom(q)) => {
            hero.sound.boom(q);
            // The user: the camera shakes when he breaks the barrier (their mod's `SonicBoom.Fire`: `Kick(1)`).
            hero.kick_camera(tune::KICK_BOOM);
            hero.feel.shove(hero.air_dir * -tune::SHOVE_BOOM);
            if let Some((b, local)) = near {
                let (show, wet) = (fx::air_show(q, hero.flow.air.pressure_pa), aero::moisture(b.terrain));
                hero.aero.boom(b.obj, local, b.orient.inverse() * hero.air_dir, hero.flow.speed, hero.flow.air.sound_speed, show, wet, hero.clock, 0.0);
                // On his feet the shock throws the ground's dust out round him too.
                if hero.state.on_foot() {
                    let style = if (scene.footing)(b, local) == Footing::Sea { Style::Spray } else { Style::Ring };
                    feet_wake(hero, tune::BOOM_DUST_M, style, 0.0);
                }
            }
        }
        Some(BoomEvent::End) => {
            hero.sound.supersonic_end();
        }
        None => {}
    }
    // The readout's height is his soles', where there's anything to stand on: nothing when he stands.
    let soles = near.filter(|(b, local)| (scene.footing)(b, *local) != Footing::Nothing).map_or(0.0, |_| tune::STAND_M);
    hero.readout = Readout {
        speed: through_air,
        mach: hero.flow.in_air().then_some(hero.flow.mach),
        height: height.map(|h| (h - soles).max(if soles > 0.0 { 0.0 } else { h })),
        gravity_g: (gravity_at(bodies, pos) - a_frame).length() / 9.806_65,
    };
    (boom_event, carried.is_some())
}

/// One frame of him: every bit of his motion and the free camera's place, in `UniverseSet::Camera`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hero_move(
    time: Res<Time<Real>>,
    sim: Res<SimTime>,
    data: Res<SeData>,
    input: Res<ModInput>,
    mut hero: ResMut<Hero>,
    mut sb: ResMut<crate::sandbox::Sandbox>,
    mut cam: ResMut<FlyCamera>,
    mut air_cache: ResMut<AirCache>,
    clouds: Res<VolumetricClouds>,
    assets: Res<HeroAssets>,
    q: Query<(&SystemBody, Option<&Terrain>)>,
    (probe, mut solids, broken): (Res<BuildingProbe>, ResMut<Solids>, Res<super::breakable::BrokenSet>),
    overrides: Res<crate::throw::BodyOverrides>,
) {
    let hero = &mut *hero;
    let dt = time.delta_secs_f64().min(0.1);
    hero.clock += dt;
    // The buildings round him (step 9's second part): the probe's newest list, in its body's frame. (Too old a list isn't
    // trusted: nothing is solid that may no longer be drawn.)
    let fresh = probe.arrived && probe.age_frames().is_some_and(|a| a <= tune::SOLID_AGE_MAX);
    // (Carried to the body's size now: `throw::BodyOverrides`.)
    let listed = probe.body.and_then(|e| q.get(e).ok()).filter(|_| fresh).map(|(b, _)| (probe.list_on(b), b.obj));
    let him = match hero.frame {
        Frame::Attached { obj, local_pos, .. } => Some((obj, local_pos)),
        Frame::Free { .. } => None,
    };
    hero.solid.ignored += solids.refresh(listed.as_ref().map(|(l, o)| (&l[..], probe.list_seq, *o)), him, &broken.keys) as u64;
    let solids: &Solids = &solids;
    let eph = Ephemeris::new(&data.catalog);
    // (A body changed for a while, `throw::BodyOverrides`: its place and size are on `SystemBody`, its mass the override's; a
    // gone one is not there to pull, stand on or fly into, as for the ships.)
    let bodies: Vec<BodyInfo> = q
        .iter()
        .filter(|(b, _)| !b.gone)
        .map(|(b, terrain)| BodyInfo { obj: b.obj, pos: b.pos, orient: b.orient, radius: b.radius_m, shape: b.shape, gm: G * body_mass_now(&data, &overrides, b), terrain })
        .collect();
    // A locked-on body that is gone is let go (a thrown planet's record goes a few frames later, `throw/thrown_planets.rs`:
    // its placeholder too, should he not have been shown meanwhile).
    let gone = |t: ObjectRef| data.catalog.is_placeholder(t) || (!overrides.is_empty() && q.iter().any(|(b, _)| b.obj == t && b.gone));
    if let Some(t) = hero.lock.filter(|&t| gone(t)) {
        hero.lock = None;
        let name = Some(data.catalog.display_name(t)).filter(|n| !n.is_empty()).unwrap_or("The body locked on");
        hero.note = Some(format!("{name} is gone"));
        info!("viltrumite: lock-on let go: {name} ({t:?}) is gone");
    }
    let decks = clouds.active.and_then(|e| q.get(e).ok()).map(|(b, _)| b.obj);
    let camera_m = camera_dist(hero);
    // F6's one support: the ground, or a roof within his step (his middle's feet, `STAND_M` under it). On a roof he's on land.
    let solids_on = Some(solids);
    let ground = |b: &BodyInfo, local: DVec3| ground::with_roof(ground::support_height(b, local, decks, camera_m), Some(solids).filter(|s| s.on(b.obj)), local, tune::STAND_M);
    let footing = |b: &BodyInfo, local: DVec3| {
        if solids.on(b.obj) && let Some(r) = solids.roof(local, tune::STAND_M)
            && r.radial > ground::support_height(b, local, decks, camera_m).radial {
            return Footing::Land;
        }
        ground::footing(b, local)
    };
    let water_on = |obj| q.iter().find_map(|(b, t)| {
        let t = t?;
        (b.obj == obj && t.sea.is_some()).then_some((b, t))
    });
    let soles = |p: DVec3| p - p.normalize_or(DVec3::Y) * tune::STAND_M;
    let spin = |obj: ObjectRef| smooth_spin(&eph, obj, sim.jd);
    let vel = |obj: ObjectRef| smooth_velocity(&eph, obj, sim.jd);

    if !hero.placed {
        turn_on(hero, &mut cam);
    }
    // (After that: turned off in Hyper it still says so. Before all below that changes the state: X, Z, a Go To.)
    let was_hyper = flying_hyper(hero.state, hero.director.tier);
    // F8: every frame, not once: the Track and bind buttons and a Go To set them. `hold_agl`, a dev command's, would
    // fight his height.
    cam.follow = None;
    cam.track = false;
    cam.hold_agl = None;
    cam.velocity = DVec3::ZERO;

    // A Go To or a landing carries him; WASD cancels it (F8). Shift, Ctrl and Space don't: Shift+G and Ctrl+G are held
    // down to start one, so it would cancel itself in its first frame.
    let moving_keys = input.forward != 0.0 || input.right != 0.0;
    if moving_keys && cam.travel.as_ref().is_some_and(|t| matches!(t.kind, TravelKind::Goto | TravelKind::Land)) {
        cam.travel = None;
    }
    // A Go To into a body's centre (Ctrl+G) ends at its ground: he can't go in, and the spot ahead of a camera near the
    // centre swings right round the body.
    let mut at_ground = false;
    let into_body = cam.travel.as_ref().filter(|t| t.kind == TravelKind::Goto && t.end_distance > 0.0).and_then(|t| Some((t.end_distance, bodies.iter().find(|b| b.obj == t.target && b.radius > 0.0)?)));
    if let Some((end, b)) = into_body {
        let local = to_local(b, cam.pos);
        let g = ground(b, local);
        // (Only a flight that ends under the ground: a plain G from the ground starts with the camera on its floor.)
        if g.level.is_some() && end < g.radial && local.length() < g.radial + tune::CAM_FLOOR_M {
            cam.pos = b.pos.offset_m(b.orient * (local.normalize_or(DVec3::Y) * (g.radial + tune::CAM_FLOOR_M)));
            cam.travel = None;
            at_ground = true;
        }
    }
    let travelling = cam.travel.as_ref().is_some_and(|t| matches!(t.kind, TravelKind::Goto | TravelKind::Land));
    // A jump of the camera by something else (Places, a dev command): he goes with it. The last frame of a Go To too. (What
    // `keep_camera_above_ground` pushed it by isn't that: a finer node's ground rising past the camera's floor.)
    hero.cam_written = hero.cam_written.offset_m(cam.floor_push);
    let jumped = cam.pos.delta_m(hero.cam_written).length() > tune::TELEPORT_M;
    if travelling || at_ground || hero.carried || jumped {
        follow_camera(hero, &cam);
    }
    // A jump by something else isn't flight: wherever he now is, the air there counts anew, silently (F9). A Go To is flight.
    if jumped && !travelling && !hero.carried {
        hero.boom = Boom::default();
        // (Or the trail would run from where he was.)
        hero.fx = FxState::default();
        hero.aero = aero::AeroState::default();
        hero.feel = Feel::default();
        impact::reset(hero);
    }
    hero.carried = travelling;
    let carried_cam = travelling.then_some(cam.pos);
    // (A plain Go To's path holds still in the universe's axes; Land on turns with the body.)
    let carried_inertial = cam.travel.as_ref().is_some_and(|t| t.kind == TravelKind::Goto);

    // The nearest body by its surface: his up, his air, the readout. (Air is worked out once a frame, for it alone.)
    let pos0 = hero.frame.world_or(hero.world.0);
    let near_of = |pos: UPos| {
        bodies.iter().filter(|b| b.radius > 0.0).map(|b| (b, height_over(b, to_local(b, pos)))).min_by(|a, b| a.1.total_cmp(&b.1))
    };
    let air_model = near_of(pos0).filter(|(b, _)| !matches!(b.obj, ObjectRef::Star(_))).and_then(|(b, _)| Some((b.obj, AirModel::of(&mut air_cache, &data, &eph, sim.jd, b.obj, b.radius, b.terrain)?)));
    // F4: no drag rising from a jump.
    let no_drag = Cell::new(false);
    let drag = |b: &BodyInfo, local: DVec3| match &air_model {
        Some((obj, a)) if *obj == b.obj && !no_drag.get() => a.drag(air_height_on(b, local, ground(b, local))),
        _ => 0.0,
    };
    let scene = Scene { bodies: &bodies, spin: &spin, vel: &vel, ground: &ground, footing: &footing, drag: &drag, stand_m: tune::STAND_M, solids: solids_on };

    // The buttons (step 8): a punch, the ground punch, the clap's charge and the clap. Before the carry: a ground punch from a
    // jump or a fall holds him (Hover), and the carry and the step must take the same motion (`Frame::carry`), or the frame it
    // starts throws him by the ground's turn, 7.75 m at Earth's equator. (By last frame's aim: this frame's look comes later.)
    // In supersonic fast flight the left button selects (`lock.rs`, the user, 2026-11-07), never punches.
    let picking = super::lock::picks(hero);
    if picking {
        hero.punch_down = None;
        if matches!(hero.action, impact::Action::WindUp { .. }) {
            hero.action = impact::Action::None;
        }
    }
    let punch_input = if picking { ModInput { left: false, left_pressed: false, left_released: false, ..*input } } else { *input };
    impact::start(hero, &punch_input, &scene, cam.rot * DVec3::NEG_Z, travelling, &assets);
    // A ground punch or the clap holds his moves (`impact.rs`): X and Space do nothing meanwhile.
    let busy = hero.action.locks();
    // The controls as in the user's Viltrumite mod (`controls.rs`): what changes how he moves, before the frame's carry.
    let near_now = near_of(pos0).map(|(b, _)| (b, to_local(b, pos0)));
    let super_on = keys_before_carry(hero, &input, &scene, cam.rot * DVec3::NEG_Z, near_now, travelling, busy, dt);

    // A test's orbit: at K x the circular speed round the nearest body, the way he looks.
    if let Some(k) = hero.dev_orbit.take() {
        let pos = hero.frame.world_or(hero.world.0);
        if let Some((b, _)) = near_of(pos) {
            let rel = pos.delta_m(b.pos);
            let f = cam.rot * DVec3::NEG_Z;
            let along = (f - rel * (f.dot(rel) / rel.length_squared())).normalize_or_zero();
            let v = along * k * (b.gm / rel.length()).sqrt();
            hero.frame.to_ballistic(&scene);
            hero.state = State::Falling;
            hero.frame = match hero.frame {
                Frame::Attached { obj, local_pos, level, last_orient, .. } if obj == b.obj => {
                    let w = b.orient.inverse() * spin(b.obj);
                    Frame::Attached { obj, local_pos, local_vel: b.orient.inverse() * v - w.cross(local_pos), level, last_orient }
                }
                // (`carry` picks its carrier next and takes that body's motion off a fall's velocity: here it never had it.)
                _ => Frame::Free { pos, vel: v + vel(b.obj), carrier: None },
            };
        }
    }

    // A body changed under him for a while (`throw::BodyOverrides`): he goes with its size, before the carry. The first frame
    // anything is changed his body was still its own size the frame before.
    if !overrides.is_empty() || hero.size.is_some() {
        let catalog = |obj: ObjectRef| q.iter().find(|(b, _)| b.obj == obj).map(|(b, _)| Size { obj, radius: b.catalog_radius_m, shape: b.catalog_shape });
        let was = hero.size.unwrap_or_else(|| hero.frame.body().and_then(catalog));
        let now = hero.frame.follow_size(&scene, was);
        hero.size = (!overrides.is_empty() || now.is_some_and(|z| Some(z) != catalog(z.obj))).then_some(now);
    }

    // What the bodies did since last frame. The view and his body turn with the frame.
    let motion = hero.state.motion();
    let turn = hero.frame.carry(&scene, dt, motion, hero.world.0);
    cam.rot = (turn * cam.rot).normalize();
    hero.rot = (turn * hero.rot).normalize();
    // The cape (below) feels what he did against this, not what the game clock turned: it runs on real seconds, whatever the
    // clock does (F5).
    let was_rot = hero.rot;
    hero.last_vel = turn * hero.last_vel;
    hero.felt = turn * hero.felt;
    hero.feel.turn(turn);
    // What he stood on is gone (its system unloaded).
    if hero.state.on_foot() && !hero.frame.attached() {
        hero.state = State::Hover;
    }

    // Spawned under the ground: lifted (F2). Ground not loaded: `advance` holds him in the air.
    if std::mem::take(&mut hero.spawned) {
        let pos = hero.frame.world(&scene, hero.world.0);
        if let Some((b, _)) = near_of(pos) {
            let local = to_local(b, pos);
            let g = ground(b, local);
            if g.level.is_some() && local.length() < g.radial + tune::STAND_M {
                let lifted = b.pos.offset_m(b.orient * (local.normalize_or(DVec3::Y) * (g.radial + tune::SPAWN_LIFT_M)));
                hero.frame = Frame::at(lifted);
                hero.frame.carry(&scene, dt, Motion::Held, lifted);
            }
        }
    }

    // Where he is, for the up and the height.
    let pos = hero.frame.world(&scene, hero.world.0);
    let near = near_of(pos).map(|(b, _)| (b, to_local(b, pos)));
    let up_here = near.and_then(|(b, local)| camera::horizon_up(b, local));
    let horizon = up_here.filter(|_| cam.auto_horizon);
    // The lock-on (`lock.rs`): the way to it from here, and whether W is flying him there (fast flight; W in a hover went into it above).
    let lock_way = hero.lock.filter(|_| !travelling).map(|t| {
        // (Its air counts as part of it: a line skimming the upper air holds him to the air's cap.)
        let goal = super::lock::stops_at(&eph, t);
        let near_body = near.filter(|(b, _)| b.obj != t && b.obj != goal).map(|(b, _)| (b.pos, b.radius + air_model.as_ref().filter(|(o, _)| *o == b.obj).map_or(0.0, |(_, a)| a.top_m())));
        {
            let (at, arrive) = super::lock::stop_of(&eph, t, sim.jd);
            super::lock::way(at, arrive, pos, near_body)
        }
    });
    let lock_go = lock_way.is_some() && hero.state == State::Flight && hero.fast && !hero.dive && input.w && !input.s && !busy;

    // The look.
    if input.mouse != Vec2::ZERO && cam.travel.is_none() && !cam.locks.rotation {
        let d = input.mouse.as_dvec2() * cam.mouse_sensitivity * (cam.fov_deg as f64 / 60.0);
        cam.rot = camera::turn_aim(cam.rot, DVec2::new(d.x, d.y), horizon);
    }
    // Flying to the lock, the view swings round to the way there (the mouse still turns it, against the pull).
    if let Some(w) = lock_way.filter(|_| lock_go) {
        let want = crate::camera::look_rotation(w.heading, up_here.unwrap_or(cam.rot * DVec3::Y));
        cam.rot = cam.rot.slerp(want, 1.0 - (-dt / tune::LOCK_VIEW_TAU_S).exp()).normalize();
    }
    if let Some(up) = horizon.filter(|_| cam.travel.is_none()) {
        cam.rot = camera::level_roll(cam.rot, up, dt);
    }
    if input.wheel != 0.0 {
        hero.dist = (hero.dist * tune::CAM_WHEEL.powf(input.wheel as f64)).clamp(tune::CAM_MIN_M, tune::CAM_MAX_M);
    }

    // The keys.
    let mut walking = false;
    // He walked off something this frame.
    let mut fall_starts = false;
    let aim = cam.rot;
    let (fwd, right, aim_up) = (aim * DVec3::NEG_Z, aim * DVec3::X, aim * DVec3::Y);
    // (A ground punch or the clap, started above, holds his moves.)
    let locked = hero.action.locks();
    let lift = up_here.unwrap_or(aim_up);
    // Hovering: WASD where he looks (look up and W to rise), Ctrl straight down; Space is a tap or a charge, never up. Fast flight
    // has its own step (`controls::fast_step`), and a charge holds a hover still.
    let down = if input.ctrl { -1.0 } else { 0.0 };
    let wish = (fwd * input.forward as f64 + right * input.right as f64 + lift * down).normalize_or_zero();
    // (A Go To carries him: Shift and Ctrl held from Shift+G and Ctrl+G, or Space, fly nothing meanwhile.)
    let mut flight_in = if travelling || locked || hero.fast || hero.space.charging { FlightIn::default() } else { FlightIn { wish } };
    // Off the shore with the keys down: he hovers there until they're let go, or running into the sea launches him.
    if hero.keys_up_first {
        if flight_in.any() {
            flight_in = FlightIn::default();
        } else {
            hero.keys_up_first = false;
        }
    }
    if hero.ctrl_up_first {
        if input.ctrl && !travelling {
            flight_in = FlightIn::default();
        } else {
            hero.ctrl_up_first = false;
        }
    }
    // Hovering about is silent (the user's mod: its whoosh sounded like the boom).
    if hero.state == State::Hover && flight_in.any() {
        hero.state = State::Flight;
        hero.ramp_t = 0.0;
    }
    if hero.state.on_foot() {
        hero.state_t += dt;
        // The keys, along the ground. (Looking straight down, the view's up says which way forward is.)
        // (A Space charge roots him to the spot.)
        let keys = hero.state == State::Grounded && !travelling && !locked && !hero.space.charging;
        let up = near.map_or(lift, |(b, local)| b.orient * local.normalize_or(DVec3::Y));
        let flat = fwd - up * fwd.dot(up);
        let view_up = aim_up * -fwd.dot(up).signum();
        let ahead = if flat.length() < 0.05 { (view_up - up * view_up.dot(up)).normalize_or(right) } else { flat.normalize() };
        let side = ahead.cross(up);
        let wish = if keys { (ahead * input.forward as f64 + side * input.right as f64).normalize_or_zero() } else { DVec3::ZERO };
        walking = wish != DVec3::ZERO;
        hero.shift_t = if input.shift { hero.shift_t + dt } else { 0.0 };
        // The super run lasts while Shift and W are held.
        if hero.super_run && !(input.shift && input.w) {
            hero.super_run = false;
        }
        let speed = if hero.super_run {
            tune::SUPER_RUN_MS
        } else if !input.shift {
            tune::WALK_MS
        } else if hero.shift_t >= tune::SPRINT_AFTER_S {
            tune::SPRINT_MS
        } else {
            tune::RUN_MS
        };
        // A super run, or still coming down from one: its own speed and turn.
        let over_ground = match hero.frame {
            Frame::Attached { local_vel, .. } => local_vel.length(),
            Frame::Free { .. } => 0.0,
        };
        // (Its brake lasts down to the speed the keys now ask, a stop with none: handed to the walk's acceleration at the sprint's
        // speed, he glided on for another 1.5 s.)
        if hero.super_run {
            hero.coast = true;
        } else if over_ground <= if walking { speed } else { 0.0 } + 0.01 {
            hero.coast = false;
        }
        let fast = hero.coast.then_some(FastFeet { accel: tune::SUPER_RUN_ACCEL, brake: tune::SUPER_RUN_BRAKE, turn: tune::SUPER_RUN_TURN });
        if let Some((b, local)) = near {
            let a_frame = gravity_at(&bodies, b.pos);
            let i = WalkIn { wish: b.orient.inverse() * wish, speed, gravity: (gravity_at(&bodies, b.pos.offset_m(b.orient * local)) - a_frame).length(), fast };
            let out = ground::walk_step(&mut hero.frame, &scene, &i, dt);
            let mut ocean = false;
            if let Frame::Attached { local_pos, .. } = hero.frame
                && b.terrain.is_some_and(|t| t.sea.is_some()) && let Some((body, t)) = water_on(b.obj) {
                let pass = crate::ocean::vehicles::Pass {
                    from: soles(local), to: soles(local_pos),
                    velocity: (local_pos - local).normalize_or_zero() * out.speed,
                    mass_kg: WATER_MASS_KG, radius_m: 0.18,
                };
                if out.event == WalkEvent::Sea && let Some(s) = crate::ocean::sample(body, t, pass.to) {
                    let up = pass.to.normalize_or(DVec3::Y);
                    crate::ocean::emit(&mut sb.water_events, crate::ocean::Impact {
                        kind: crate::ocean::Kind::Splash, body: b.obj, point: pass.to + up * s.depth_m,
                        velocity: pass.velocity - s.velocity_mps, mass_kg: pass.mass_kg, radius_m: pass.radius_m,
                    });
                    ocean = true;
                } else {
                    pass.sweep(body, t, false, &mut sb.water_events);
                }
            }
            hero.ease += out.ease;
            hero.slope_deg = out.slope_deg;
            hero.sliding = out.sliding;
            let depth = match hero.frame {
                Frame::Attached { local_pos, .. } => scene.solids_on(b.obj).map_or(0.0, |so| so.deepest(local_pos)),
                Frame::Free { .. } => 0.0,
            };
            hero.solid.note(solids.list.len(), out.contacts, false, out.wall.map_or(0.0, |c| c.into), hero.frame.velocity(&scene).length(), depth);
            break_buildings(hero, solids, out.broke.iter().flatten().copied(), &broken);
            match out.event {
                WalkEvent::Ledge => {
                    hero.state = State::Falling;
                    hero.short_fall = true;
                    fall_starts = true;
                }
                WalkEvent::Sea => {
                    if let Frame::Attached { obj, local_pos, .. } = hero.frame {
                        hero.impact = Some(Impact::Splash { obj, local: local_pos, speed: out.speed });
                        if !ocean {
                            hero.blasts.push(Blast { obj, local: local_pos, kind: BlastKind::Dust(impact::splash_size(out.speed), Style::Spray), shake_m: 0.0 });
                        }
                    }
                    if !ocean { hero.sound.splash(out.speed); }
                    hover_over_sea(hero, &scene);
                }
                WalkEvent::Walked | WalkEvent::Held => {}
            }
        }
        if hero.state == State::Land && hero.state_t >= tune::LAND_S || hero.state == State::HardLanding && hero.state_t >= tune::HARD_LANDING_S {
            hero.state = State::Grounded;
        }
    } else if let Some((b, local)) = hero.cruise.and(near).filter(|_| hero.state != State::Falling) {
        // A test's flight: level over the ground, the way he was going, whatever the view does.
        hero.state = State::Flight;
        let up = b.orient * local.normalize_or(DVec3::Y);
        let cruise = hero.cruise.as_mut().expect("just looked");
        let going = cruise.going.map_or(fwd, |g| b.orient * g);
        let level = (going - up * going.dot(up)).normalize_or(up.any_orthonormal_vector());
        cruise.going = Some(b.orient.inverse() * level);
        let g = ground(b, local);
        let want_m = *cruise.height_m.get_or_insert(local.length() - g.radial);
        let climb = ((want_m - (local.length() - g.radial)) * 2.0).clamp(-500.0, 500.0);
        let nv = level * cruise.speed + up * climb;
        hero.frame.set_velocity(&scene, nv);
    } else if hero.state == State::Flight {
        let height = near.map_or(f64::INFINITY, |(b, local)| air_height_on(b, local, ground(b, local)));
        // The nearest surface from where he is against this frame's bodies. (`cam.nearest_surface` compares last frame's
        // camera with them: at x1000 hundreds of km out, whichever side of a moon he's on.)
        let surface = near.map_or(f64::INFINITY, |(b, local)| height_over(b, local).max(0.0)).min(cam.nearest_galaxy);
        // Each boost stack lifts the cap by what it gave (the user, 2026-11-07: near a planet the cap braked the stacks' speed away).
        let cap = (cap_at(air_model.as_ref().map(|(_, a)| (a, height)), surface) * controls::stack_lift(hero.stacks)).min(tune::GUARD_MS);
        let v = hero.frame.velocity(&scene);
        let up = near.map_or(aim_up, |(b, local)| b.orient * local.normalize_or(DVec3::Y));
        if hero.dive {
            hero.frame.set_velocity(&scene, controls::dive_step(v, -up, cap, dt));
        } else if hero.fast {
            let steer = if super_on { tune::STEER_SUPER * (1.0 + tune::STEER_STACK * hero.stacks as f64) } else { tune::STEER_FAST };
            let (w, s) = (input.w && !travelling && !locked, input.s && !travelling && !locked);
            let nv = match lock_way {
                // Locked on: W flies him there at the lock's speed; without it he goes on as fast flight does, never faster than it.
                Some(way) => super::lock::fly(v, if lock_go { way.heading } else { fwd }, lock_go, s, steer, cap, way.remaining, dt),
                None => {
                    // Just off a super run: climbing at least a launch's angle for the take-off's rise, so he leaves the ground
                    // even with the view a little down; after it, a look less than `FLY_LEVEL_DEG` down flies level until the view
                    // goes further down (or he slows out of fast flight): he'd otherwise dive straight back to skim the ground.
                    let shallow = fwd.dot(up) > -tune::FLY_LEVEL_DEG.to_radians().sin();
                    hero.take_off_level &= shallow;
                    let aim = if hero.rise_t > 0.0 {
                        hero.rise_t -= dt;
                        controls::launch_dir(fwd, up)
                    } else if hero.take_off_level && fwd.dot(up) < 0.0 {
                        (fwd - up * fwd.dot(up)).normalize_or(fwd)
                    } else {
                        fwd
                    };
                    controls::fast_step(v, &mut hero.ramp_t, aim, w, input.w_pressed, s, steer, cap, dt)
                }
            };
            if s && nv.length() < tune::FAST_MIN_MS * 0.9 {
                // Braked out of fast flight: a hover.
                hero.fast = false;
                hero.stacks = 0;
                hero.sound.boost_end();
            }
            hero.frame.set_velocity(&scene, nv);
        } else {
            // Near the ground a shallow look down holds his height: the view's usual tilt would otherwise take him down to skim
            // the ground in the hover's pose (off a run's take-off within a second; the user's "not clunky"). Ctrl or a steeper
            // look still take him down.
            // (And over rising ground he keeps `TAKE_OFF_HEIGHT_M` over it, as a take-off's rise does.)
            let over = near.map_or(f64::INFINITY, |(b, local)| local.length() - ground(b, local).radial - tune::STAND_M);
            let shallow = fwd.dot(up) > -tune::FLY_LEVEL_DEG.to_radians().sin();
            let wish_down = flight_in.wish.dot(up);
            let level = over < tune::FLY_LEVEL_NEAR_M && shallow && !input.ctrl && flight_in.any() && wish_down <= 0.0;
            let held = if level { FlightIn { wish: (flight_in.wish - up * wish_down).normalize_or_zero() } } else { flight_in };
            let mut nv = flight_step(v, &held, fwd, cap, dt);
            if level && over < tune::TAKE_OFF_HEIGHT_M {
                nv += up * ((tune::TAKE_OFF_HEIGHT_M - over) * 2.0 - nv.dot(up)).max(0.0);
            }
            if hero.space.charging {
                nv = v * (-tune::CHARGE_HOLD_RATE * dt).exp();
            }
            // Just off the ground: up to a comfortable height, W held or not (off a run W is held, and with the view a little
            // down he'd have dipped straight back to skim the ground).
            if hero.rise_t > 0.0 {
                hero.rise_t -= dt;
                if let Some((b, local)) = near {
                    let h = local.length() - ground(b, local).radial - tune::STAND_M;
                    if h < tune::TAKE_OFF_HEIGHT_M {
                        let want = (tune::TAKE_OFF_HEIGHT_M - h) * 3.0;
                        nv += up * (want - nv.dot(up)).max(0.0);
                    }
                }
            }
            if !flight_in.any() && nv.length() < tune::HOVER_UNDER_MS && hero.rise_t <= 0.0 && !hero.space.charging {
                hero.frame.set_velocity(&scene, DVec3::ZERO);
                hero.state = State::Hover;
            } else {
                hero.frame.set_velocity(&scene, nv);
            }
        }
    }
    // The super run is his feet's alone (a ledge's fall keeps it, to land running).
    if matches!(hero.state, State::Hover | State::Flight) {
        (hero.super_run, hero.coast) = (false, false);
    }
    if hero.state != State::Flight || !hero.fast || hero.dive {
        hero.take_off_level = false;
    }
    // Fast flight, the dive and the stacks are flight's alone; the stacks last only past the barrier.
    if hero.state != State::Flight {
        (hero.fast, hero.dive, hero.stacks) = (false, false, 0);
        hero.rise_t = 0.0;
    }
    if hero.stacks > 0 && (!hero.fast || !controls::supersonic(&hero.flow, hero.frame.velocity(&scene).length())) {
        info!("viltrumite: boost stacks cleared (below the barrier): {} lost", hero.stacks);
        hero.stacks = 0;
    }
    // (The frame he walks off something, the fall waits for the next one: this frame's `carry` was on foot, and a ballistic step
    // after it would throw him by the ground's turn, 7.75 m at Earth's equator.)
    ride_sea(hero, &scene, dt);
    if !hero.state.on_foot() && !fall_starts {
        let motion = hero.state.motion();
        no_drag.set(hero.state == State::Jump);
        let out = hero.frame.advance(&scene, dt, motion);
        no_drag.set(false);
        let depth = match hero.frame {
            Frame::Attached { obj, local_pos, .. } => scene.solids_on(obj).map_or(0.0, |so| so.deepest(local_pos)),
            Frame::Free { .. } => 0.0,
        };
        hero.solid.note(solids.list.len(), out.contacts, out.on_roof, out.wall.map_or(0.0, |c| c.into), hero.frame.velocity(&scene).length(), depth);
        break_buildings(hero, solids, out.broke.iter().flatten().copied(), &broken);
        // F4: falling he lands. Flying, with Ctrl or by hitting it hard enough.
        let flown = out.flown_into.filter(|&into| {
            let footing = hero.frame.body().and_then(|o| bodies.iter().find(|b| b.obj == o)).map_or(Footing::Nothing, |b| (scene.footing)(b, out.at));
            // Fast flight skims along the ground, never down into it (the user's mod); only the dive (Ctrl) comes down, hard.
            hero.state == State::Flight && (!hero.fast || hero.dive) && ground::flight_lands(into, input.ctrl, footing)
        });
        // The dive ends in a hover. Use the swept soles and the incoming
        // velocity, before the hover or fast flight's slide replaces them.
        let mut ocean = false;
        if let Some(path) = out.path && let Some((b, t)) = water_on(path.obj) {
            let hit = out.contact.is_some() || out.flown_into.is_some();
            let mut pass = crate::ocean::vehicles::Pass {
                from: soles(path.from), to: soles(if hit { out.at } else { path.to }),
                velocity: path.velocity, mass_kg: WATER_MASS_KG, radius_m: 0.34,
            };
            ocean = out.contact.or(flown).is_some() && !out.on_roof && crate::ocean::sample(b, t, pass.to).is_some();
            pass.sweep(b, t, ocean, &mut sb.water_events);
            if hit && out.contact.or(flown).is_none() && path.to.distance_squared(out.at) > 0.01 {
                pass.from = pass.to;
                pass.to = soles(path.to);
                pass.velocity = out.along;
                pass.sweep(b, t, false, &mut sb.water_events);
            }
        }
        if hero.fast && !hero.dive && out.flown_into.is_some() {
            if let Some((b, _)) = hero.frame.body().and_then(|o| bodies.iter().find(|b| b.obj == o)).zip(Some(())) {
                if let Frame::Attached { local_pos, .. } = hero.frame {
                    let up = b.orient * local_pos.normalize_or(DVec3::Y);
                    let v = hero.frame.velocity(&scene);
                    let into = v.dot(up).min(0.0);
                    if into < 0.0 {
                        let along = v - up * into;
                        hero.frame.set_velocity(&scene, along.normalize_or(v) * v.length());
                    }
                }
            }
        }
        if let Some(into) = out.contact.or(flown) {
            touch_down(hero, &scene, into, &out, ocean);
        }
    }
    hero.ease = (hero.ease * (-dt / tune::GROUND_EASE_TAU_S).exp()).clamp(-tune::GROUND_EASE_MAX_M, tune::GROUND_EASE_MAX_M);
    // The action's clock: the ground punch takes him down to the ground and lands, the punch lands, the clap claps.
    impact::act(hero, &scene, fwd, dt);
    // A punch that hit a building breaks it (step 10, F12.8).
    if let Some(k) = hero.punched.take() {
        if let Some(i) = solids.list.iter().position(|s| s.key.same(&k)) {
            break_buildings(hero, solids, std::iter::once(i), &broken);
        }
    }

    // Where that left him.
    let pos = hero.frame.world(&scene, hero.world.0);
    let near = near_of(pos).map(|(b, _)| (b, to_local(b, pos)));
    let height = near.map(|(b, local)| air_height_on(b, local, ground(b, local)));
    // Where a trip would start from, for the lock's trip times: the cap's pieces as the flight above takes them.
    let air_up = match (air_model.as_ref(), near, height) {
        (Some((o, a)), Some((b, _)), Some(h)) if *o == b.obj && h < a.top_m() => a.top_m() - h.max(0.0),
        _ => 0.0,
    };
    hero.leaving = super::lock::Leaving {
        speed: hero.frame.velocity(&scene).length(),
        centre: near.map_or(f64::INFINITY, |(_, local)| local.length()),
        up: near.map_or(DVec3::Z, |(b, local)| b.orient * local.normalize_or(DVec3::Y)),
        surface: near.map_or(f64::INFINITY, |(b, local)| height_over(b, local).max(0.0)).min(cam.nearest_galaxy),
        air_up,
        lift: controls::stack_lift(hero.stacks),
        field: if cam.in_galaxy { tune::LOCK_FIELD_M } else { f64::INFINITY },
    };
    // The lock-on: at the stop he's arrived, a hover there; until then, what's left and the trip's time for the readout.
    hero.lock_left = None;
    if let Some(t) = hero.lock.filter(|_| !travelling) {
        // (Its air counts as part of it: a line skimming the upper air holds him to the air's cap.)
        let goal = super::lock::stops_at(&eph, t);
        let near_body = near.filter(|(b, _)| b.obj != t && b.obj != goal).map(|(b, _)| (b.pos, b.radius + air_model.as_ref().filter(|(o, _)| *o == b.obj).map_or(0.0, |(_, a)| a.top_m())));
        let (at, arrive) = super::lock::stop_of(&eph, t, sim.jd);
        let w = super::lock::way(at, arrive, pos, near_body);
        if w.remaining <= super::lock::done_m(w.arrive) && hero.state == State::Flight && hero.fast {
            hero.lock = None;
            (hero.fast, hero.dive, hero.stacks) = (false, false, 0);
            hero.state = State::Hover;
            hero.frame.set_velocity(&scene, DVec3::ZERO);
            hero.sound.boost_end();
            let name = data.catalog.display_name(t);
            hero.note = Some(format!("Arrived at {name}"));
            info!("viltrumite: lock-on arrived at {name}, {:.0} km from its middle", w.distance / 1e3);
        } else {
            let toward = at.delta_m(pos).normalize_or(w.heading);
            hero.lock_left = Some((w.remaining.max(0.0), super::lock::trip_time(w.distance, w.arrive, hero.leaving, toward)));
        }
    }
    let v = match hero.state {
        State::Falling | State::Jump => hero.frame.over_ground(&scene),
        _ => hero.frame.velocity(&scene),
    };
    let speed = v.length();
    // Past the top of the jump.
    if hero.state == State::Jump && near.is_none_or(|(b, local)| v.dot(b.orient * local.normalize_or(DVec3::Y)) <= 0.0) {
        hero.state = State::Falling;
        hero.short_fall = true;
    }

    // His body's turn, the clips, the cape, the camera and the air with the readout: each a function above.
    let (up_body, dir, climb_deg) = turn_body(hero, near, v, speed, fwd, aim_up, walking, dt);
    play_clips(hero, &input, &assets, &flight_in, v, speed, fwd, dir, up_body, climb_deg, walking, was_hyper, dt);
    cape_frame(hero, &bodies, near, &air_model, pos, height, v, was_rot, dt);
    place_camera(hero, &mut cam, &scene, solids, near, pos, speed, dt);
    let (boom_event, carried) = air_and_readout(hero, &scene, near, &air_model, &time, &sim, pos, height, v, speed, carried_cam, carried_inertial, dt);
    break_windows(hero, solids, matches!(boom_event, Some(BoomEvent::Boom(_))));
    run_dust(hero, &scene, near, speed);
    skim(hero, &scene, near, height, speed);
    // Replace only live liquid bursts. Running already emitted a swept wake.
    // A punch or clap supplies its own impulse on the action's contact frame.
    hero.blasts.route_sprays(|blast| {
        let Some((b, t)) = water_on(blast.obj) else { return false };
        let Some(water) = crate::ocean::sample(b, t, blast.local) else { return false };
        let up = blast.local.normalize_or(DVec3::Y);
        let kind = match blast.kind {
            BlastKind::Skim(_, loud) => crate::ocean::Kind::Skim(loud as f32),
            _ => crate::ocean::Kind::Blast,
        };
        let mut strike = |point: DVec3, size: f64| {
            let speed = (2. * t.gravity as f64 * size).sqrt() * 6.;
            crate::ocean::emit(&mut sb.water_events, crate::ocean::Impact {
                kind, body: blast.obj, point: point + up * water.depth_m,
                velocity: -up * speed - water.velocity_mps, mass_kg: WATER_MASS_KG, radius_m: (0.26 * size) as f32,
            });
        };
        match blast.kind {
            BlastKind::Dust(size, _) | BlastKind::Skim(size, _) => strike(blast.local, size),
            // (The ocean has no strikes to come: the nearest of the fan at once.)
            BlastKind::Front { way, reach, speed, .. } => impact::front_dust(up, way, reach, speed).take(6).for_each(|(off, _, size, _)| strike(blast.local + off, size)),
            _ => {}
        }
        true
    });
    // A test's logs: the air, and his motion.
    log_air(hero, &boom_event, height, carried);
    log_trace(hero, &bodies, near, pos, &cam, up_body, &sim, height, speed, v);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flies slow flight by a test's keys and says the speed at the given times.
    fn fly(i: FlightIn, from: f64, cap: f64, times: &[f64]) -> Vec<f64> {
        let dt = 1.0 / 60.0;
        let mut v = DVec3::NEG_Z * from;
        let mut out = Vec::new();
        let mut t = 0.0;
        for &want in times {
            while t < want - dt / 2.0 {
                v = flight_step(v, &i, DVec3::NEG_Z, cap, dt);
                t += dt;
            }
            out.push(v.length());
        }
        out
    }

    fn near(v: f64, want: f64, share: f64) -> bool {
        (v / want - 1.0).abs() < share
    }

    // (The speed ramp, its doubling in space, the caps on it and steering at speed are fast flight's: `controls.rs`'s tests.)

    /// Over the cap (it shrinks as a body nears) slow flight brakes with the cap's time constant, as fast flight does.
    #[test]
    fn over_a_cap_he_brakes_with_its_time_constant() {
        let got = fly(FlightIn::default(), 1e8, 1e7, &[tune::CAP_BRAKE_TAU_S, 0.4, 2.0]);
        let e = (1e8 - 1e7) * (-1.0f64).exp() + 1e7;
        assert!(near(got[0], e, 0.05), "{got:?} against {e}");
        assert!(near(got[2], 1e7, 0.01), "{got:?}");
    }

    #[test]
    fn no_keys_halve_his_speed() {
        let got = fly(FlightIn::default(), 3000.0, tune::GUARD_MS, &[0.15, 0.3]);
        assert!(near(got[0], 1500.0, 0.02), "{got:?}");
        assert!(near(got[1], 750.0, 0.02), "{got:?}");
    }

    #[test]
    fn wasd_alone_is_the_fly_speed() {
        let i = FlightIn { wish: DVec3::NEG_Z };
        let got = fly(i, 0.0, tune::GUARD_MS, &[1.0, 3.0]);
        assert!(near(got[1], tune::FLY_MS, 0.01), "{got:?}");
        // A sideways key at speed comes down to it.
        let i = FlightIn { wish: DVec3::X };
        let got = fly(i, 3000.0, tune::GUARD_MS, &[3.0]);
        assert!(near(got[0], tune::FLY_MS, 0.05), "{got:?}");
    }

    /// S at speed stops him first, then goes back.
    #[test]
    fn s_at_speed_stops_then_reverses() {
        let dt = 1.0 / 60.0;
        let mut v = DVec3::NEG_Z * 5000.0;
        let i = FlightIn { wish: DVec3::Z };
        let mut crossed = false;
        for _ in 0..600 {
            let nv = flight_step(v, &i, DVec3::NEG_Z, tune::GUARD_MS, dt);
            // Never more than he had, and no jump through zero faster than the brake.
            assert!(nv.length() <= v.length().max(tune::FLY_MS) + 1e-6);
            if nv.z > 0.0 {
                crossed = true;
            }
            v = nv;
        }
        assert!(crossed && near(v.z, tune::FLY_MS, 0.05), "{v}");
    }

    #[test]
    fn ramp_time_is_the_inverse_of_ramp_speed() {
        for t in [0.0, 0.3, 1.0, 2.0, 3.0, 5.0, 6.0, 7.5, 20.0, 40.0] {
            let got = ramp_time(ramp_speed(t));
            assert!((got - t).abs() < 1e-6, "{t}: {got}");
        }
        // Pressing W at 3 km/s goes on from there.
        assert!((ramp_time(3_000.0) - 3.0).abs() < 1e-9);
    }

    #[test]
    fn ocean_hover_follows_the_trough_without_ratcheting_upward() {
        let datum = 6_371_001.;
        let crest = sea_hover_radius(datum + tune::SEA_HOVER_M, datum + 4., 1. / 60.);
        assert!(crest >= datum + 4.15);
        for fps in [30, 60, 144] {
            let mut r = crest;
            for _ in 0..fps * 3 { r = sea_hover_radius(r, datum - 2., 1. / fps as f64); }
            assert!((r - (datum - 2. + tune::SEA_HOVER_M)).abs() < 0.00001);
        }
    }

    #[test]
    fn the_caps_are_as_the_spec_says() {
        let air = AirModel::from_params(se_core::ship::aero::AtmoParams { p0_atm: 1.0, t0_k: 288.0, molar_mass: 29.0, gravity: 9.81, adiabat: 0.25, height_m: 0.0 });
        assert_eq!(cap_at(Some((&air, 1000.0)), 1e12), tune::CAP_AIR_MS);
        // Above the air: 3 x the distance.
        assert!((cap_at(Some((&air, 1e7)), 1e8) / 3e8 - 1.0).abs() < 1e-9);
        // c at 100,000 km.
        assert!((cap_at(None, 1.0e8) / se_core::units::SPEED_OF_LIGHT - 1.0).abs() < 0.01);
        // 1500 c at 1 AU.
        assert!((cap_at(None, se_core::units::METERS_PER_AU) / se_core::units::SPEED_OF_LIGHT / 1500.0 - 1.0).abs() < 0.01);
        // Close by it's the floor.
        assert_eq!(cap_at(None, 100.0), tune::CAP_AIR_MS);
        assert_eq!(cap_at(None, f64::INFINITY), tune::GUARD_MS);
    }

    /// A star's stop is never inside the plain sphere the camera is kept out of, at a flattened body's pole too.
    #[test]
    fn a_flattened_spheres_stop_is_outside_the_cameras_sphere() {
        let r = 7.0e8;
        let b = BodyInfo { obj: ObjectRef::Body(0), pos: UPos::ZERO, orient: DQuat::IDENTITY, radius: r, shape: DVec3::new(1.0, 0.9, 1.0), gm: 0.0, terrain: None };
        for dir in [DVec3::Y, DVec3::X, DVec3::new(1.0, 1.0, 0.0).normalize()] {
            let g = ground::support_height(&b, dir * r, None, 0.0);
            assert!(g.radial >= r * (1.0 + tune::SPHERE_STOP_SHARE) * 0.999_999_99, "{dir}: {}", g.radial - r);
        }
    }

    /// A giant's air stands on its radius whatever floor the camera has under it: F9's 1 atm at the radius, and the same
    /// with the clouds off. Elsewhere it's the ground.
    #[test]
    fn a_giants_air_counts_from_its_radius() {
        let r = 7.0e7;
        let local = DVec3::X * r;
        // The decks' floor, 200 km down, and the radius itself: the same air.
        for radial in [r - 200e3 + 50.0, r] {
            assert_eq!(air_height(true, 0.0, local, Ground { radial, level: Some(0) }), 0.0);
        }
        let air = AirModel::from_params(se_core::ship::aero::AtmoParams { p0_atm: 1.0, t0_k: 165.0, molar_mass: 2.3, gravity: 24.8, adiabat: 0.25, height_m: 0.0 });
        let at = air.at(air_height(true, 0.0, local, Ground { radial: r - 200e3, level: Some(0) }));
        assert!((at.pressure_pa - 101_325.0).abs() < 1.0, "{at:?}");
        let terminal = (24.8 / air.drag(0.0)).sqrt();
        assert!((150.0..240.0).contains(&terminal), "{terminal}");
        // Land: over the ground, whatever the radius says.
        assert_eq!(air_height(false, 5000.0, local, Ground { radial: r - 1000.0, level: Some(3) }), 1000.0);
    }

    /// A Go To that holds still over Earth's equator in the universe's axes reads the air going by at 465 m/s, at x1, x1000 and paused
    /// alike; Land on, turning with the body, reads only its own motion.
    #[test]
    fn a_go_to_reads_the_air_as_at_x1() {
        let omega = DVec3::Y * 7.292e-5;
        let r = DVec3::X * 6.378e6;
        let dt = 1.0 / 60.0;
        for rate in [1.0, 1000.0, 0.0] {
            // Its place in the body's frame a frame on, the body having turned by `rate` game seconds' worth.
            let now = DQuat::from_scaled_axis(-omega * rate * dt) * r;
            let v = carried_velocity(now, r, dt, true, omega, rate);
            assert!((v.length() - 465.1).abs() < 0.5, "x{rate}: {}", v.length());
        }
        let v = carried_velocity(r + DVec3::X * 2.0, r, dt, false, omega, 1000.0);
        assert!((v - DVec3::X * 120.0).length() < 1e-6, "{v}");
    }

    /// F10's "leaving Hyper" goes by F4's tier of flight, never by a fall's speed.
    #[test]
    fn only_a_flight_leaves_hyper() {
        // Slowing in flight; X; Z, a Go To and the sea's stop.
        assert!(leaves_hyper(true, State::Flight, Tier::Fast));
        assert!(leaves_hyper(true, State::Falling, Tier::Hyper));
        assert!(leaves_hyper(true, State::Hover, Tier::Hover));
        // Still in it; a crash, which has its own sound.
        assert!(!leaves_hyper(true, State::Flight, Tier::Hyper));
        assert!(!leaves_hyper(true, State::HardLanding, Tier::Hover));
        // A fall: at an orbit's speed it's no flight, the air slowing it ends none, and Space stopping it neither.
        assert!(!flying_hyper(State::Falling, Tier::Hyper));
        assert!(!leaves_hyper(false, State::Falling, Tier::Fast));
        assert!(!leaves_hyper(false, State::Hover, Tier::Hover));
    }

    #[test]
    fn tiers_rise_and_fall_with_hysteresis() {
        let mut t = Tier::Hover;
        let mut at = |v: f64| {
            t = tier_at(t, v);
            t
        };
        assert_eq!(at(2.0), Tier::Hover);
        assert_eq!(at(5.0), Tier::Cruise);
        assert_eq!(at(119.0), Tier::Cruise);
        assert_eq!(at(120.0), Tier::Fast);
        // Falling, it holds down to 100.
        assert_eq!(at(101.0), Tier::Fast);
        assert_eq!(at(99.0), Tier::Cruise);
        assert_eq!(at(1500.0), Tier::Hyper);
        assert_eq!(at(1201.0), Tier::Hyper);
        assert_eq!(at(1199.0), Tier::Fast);
        assert_eq!(at(2.9), Tier::Hover);
    }

    /// Hyper's arm out only past the air's cap, both ways: braked to the cap, coming in from space, his arm goes back.
    #[test]
    fn the_arm_comes_out_only_past_the_air_cap() {
        let (out, back) = tune::ARM_AHEAD_MS;
        assert!(back > tune::CAP_AIR_MS && out > back && out > tune::FAST_RISE_MS, "{out} {back}");
    }

    /// Climbing fast along the view (fast flight steers to it): the lying clips' front and the arm-up's head both lead
    /// along his way, his chest on the same side, the horizon's down. (The arm-up's frame laid him level, his head to one
    /// side, the user's 2026-12-04 video.)
    #[test]
    fn climbing_his_head_leads_in_every_flying_pose() {
        let (up, heading) = (DVec3::Y, DVec3::NEG_Z);
        for deg in [50.0f64, 70.0, 89.0, 90.0] {
            let p = deg.to_radians();
            let dir = heading * p.cos() + up * p.sin();
            // The view along his way, level: its up.
            let aim_up = up * p.cos() - heading * p.sin();
            let lying = flight_frame(dir, up, aim_up, 0.0);
            let upright = flight_frame(dir, up, aim_up, 1.0);
            assert!((lying * DVec3::NEG_Z).dot(dir) > 0.999, "{deg}: lying front {}", lying * DVec3::NEG_Z);
            assert!((upright * DVec3::Y).dot(dir) > 0.999, "{deg}: upright head {}", upright * DVec3::Y);
            // The chest: the lying clips' faces his down, the upright clip's his front.
            let (chest_lying, chest_up) = (lying * DVec3::NEG_Y, upright * DVec3::NEG_Z);
            assert!(chest_lying.dot(chest_up) > 0.999, "{deg}: chests {chest_lying} {chest_up}");
            assert!(chest_up.dot(aim_up) < -0.999, "{deg}: chest {chest_up} against the view's up {aim_up}");
        }
    }

    /// Into the arm-up and out of it, by the real clips and model, climbing along the view: his spine (pelvis to neck, as
    /// drawn: the body's frame at its upright share, then the posed bones) stays on his way while the pose blends, both
    /// ways. (With the quarter turn eased on its own it ran ahead of the clips' crossfade, and he swung off his way.)
    #[test]
    fn into_the_arm_up_his_spine_stays_on_his_way() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/mods/viltrumite");
        let (Ok(mb), Some(set)) = (std::fs::read(root.join("omniman.sevm")), real_clips()) else { return };
        let model = se_core::hero_asset::parse_model(&mb).unwrap();
        let bone = |n: &str| model.bones.iter().position(|b| b.name == n).unwrap();
        let (pelvis, neck) = (bone("SKEL_Pelvis"), bone("SKEL_Neck_1"));
        let (up, heading) = (DVec3::Y, DVec3::NEG_Z);
        let p = 60f64.to_radians();
        let dir = heading * p.cos() + up * p.sin();
        let aim_up = up * p.cos() - heading * p.sin();
        let mut d = Director::default();
        let mut s = Box::<Sampler>::default();
        let dt = 1.0f32 / 60.0;
        let fast = Cue { state: State::Flight, speed: 20_000.0, climb_deg: 60.0, keys: true, fast: true, ..Default::default() };
        // The spine's angle off his way each frame, and each stretch's steady angle at its end.
        let mut stretch = Vec::new();
        for (cue, secs) in [(fast, 1.0f32), (Cue { speed: 40_000.0, ..fast }, 1.0), (fast, 1.0)] {
            let mut angles = Vec::new();
            for _ in 0..(secs / dt) as usize {
                d.update(&cue, &mut s, &set, dt);
                let u = d.upright(dt) as f64;
                s.advance(&set, dt);
                s.sample(&model, &set);
                let m = s.world(neck).translation - s.world(pelvis).translation;
                // Model space (Z up, +Y forward) to his body's (Y up, -Z forward): `draw::model_to_port`.
                let spine = flight_frame(dir, up, aim_up, u) * DVec3::new(m.x as f64, m.z as f64, -m.y as f64);
                angles.push(spine.normalize().dot(dir).clamp(-1.0, 1.0).acos().to_degrees());
            }
            stretch.push((d.pose, angles));
        }
        assert_eq!([stretch[0].0, stretch[1].0, stretch[2].0], [Pose::Fast, Pose::HyperUp, Pose::Fast]);
        // A crossfade of the sampler's own (an action's fade-in, the walk's blend) leaves the quarter turn where it is: on
        // the sampler's clock it came back (0.95 the frame after).
        s.crossfade(0.12);
        assert!(d.upright(dt) < 1e-6, "{}", d.upright(dt));
        // Turned back on in the arm up: he starts without the quarter turn.
        let fast_up = Cue { speed: 40_000.0, ..fast };
        for _ in 0..60 {
            d.update(&fast_up, &mut s, &set, dt);
            s.advance(&set, dt);
            s.sample(&model, &set);
        }
        assert!(d.pose == Pose::HyperUp && d.upright(dt) > 0.999);
        // Down on his feet straight from it (the walk's blend fades in its own way), or falling: the turn unwinds.
        for down in [Cue { state: State::Grounded, ..Default::default() }, Cue { state: State::Falling, speed: 50.0, ..Default::default() }] {
            for _ in 0..60 {
                d.update(&fast_up, &mut s, &set, dt);
                s.advance(&set, dt);
                s.sample(&model, &set);
            }
            assert!(d.pose == Pose::HyperUp && d.upright(dt) > 0.999);
            for _ in 0..60 {
                d.update(&down, &mut s, &set, dt);
                s.advance(&set, dt);
                s.sample(&model, &set);
            }
            assert!(d.upright(dt) < 1e-6, "{:?}: {:?} {}", down.state, d.pose, d.upright(dt));
        }
        for _ in 0..60 {
            d.update(&fast_up, &mut s, &set, dt);
            s.advance(&set, dt);
            s.sample(&model, &set);
        }
        d.settle_upright();
        assert!(d.upright(dt) < 1e-6);
        d.update(&Cue { state: State::Hover, ..Default::default() }, &mut s, &set, dt);
        assert!(d.upright(dt) < 1e-6, "{:?} {}", d.pose, d.upright(dt));
        let steady = |k: usize| *stretch[k].1.last().unwrap();
        for k in 1..3 {
            let most = stretch[k].1.iter().cloned().fold(0.0, f64::max);
            let ends = steady(k - 1).max(steady(k));
            eprintln!("{:?}: the spine at most {most:.1} degrees off his way while it blends, {:.1} and {:.1} steady", stretch[k].0, steady(k - 1), steady(k));
            assert!(most < ends + 8.0, "{:?}: the spine {most:.1} degrees off his way while it blends, {:.1} and {:.1} steady", stretch[k].0, steady(k - 1), steady(k));
        }
    }

    fn real_clips() -> Option<ClipSet> {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/mods/viltrumite");
        se_core::hero_asset::parse_clips(&std::fs::read(root.join("clips.sevc")).ok()?).ok()
    }

    /// The whole flight, by the real clips: the poses follow the tiers, the take-off and the stop play their one-shots, a
    /// lean's time is how far he leans and its weight goes to 0 with it.
    #[test]
    fn the_clips_follow_the_flight() {
        let Some(set) = real_clips() else { return };
        let mut d = Director::default();
        let mut s = Box::<Sampler>::default();
        let dt = 1.0 / 60.0;
        let step = |c: Cue, secs: f32, d: &mut Director, s: &mut Sampler| {
            for _ in 0..(secs / dt) as usize {
                d.update(&c, s, &set, dt);
                s.advance(&set, dt);
            }
        };
        let hover = Cue { state: State::Hover, ..default() };
        step(hover, 1.0, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Idle);
        step(hover, 4.0, &mut d, &mut s);
        assert_eq!(d.pose, Pose::ArmsCrossed);
        // Fast flight (the user's mod): its flying pose from the start, no take-off clip.
        let boost = Cue { state: State::Flight, speed: 100.0, keys: true, fast: true, ..default() };
        step(boost, 0.2, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Fast);
        step(Cue { speed: 400.0, ..boost }, 1.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Fast);
        // Hyper's speeds: his arms stay back up to the air's cap, climbing too; the arm comes out past it.
        step(Cue { speed: 5000.0, ..boost }, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Fast);
        step(Cue { speed: 20_000.0, climb_deg: 60.0, ..boost }, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Fast);
        step(Cue { speed: 40_000.0, ..boost }, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Hyper);
        step(Cue { speed: 40_000.0, climb_deg: 60.0, ..boost }, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::HyperUp);
        step(Cue { speed: 40_000.0, climb_deg: 46.0, ..boost }, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::HyperUp, "hysteresis");
        step(Cue { speed: 30_800.0, climb_deg: 30.0, ..boost }, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Hyper, "the arm's hysteresis");
        step(Cue { speed: tune::CAP_AIR_MS * 1.005, climb_deg: 60.0, ..boost }, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Fast, "braked to the air's cap");
        step(Cue { speed: 31_500.0, climb_deg: 60.0, ..boost }, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::HyperUp);
        // S held: the break, then still.
        step(Cue { speed: 2000.0, braking: true, ..boost }, 0.2, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Break);
        step(hover, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Idle);
        // Slowing with keys from Fast: to idle, then what's wanted.
        d.pose = Pose::Fast;
        let cruise = Cue { state: State::Flight, speed: 20.0, keys: true, ..default() };
        step(cruise, 0.2, &mut d, &mut s);
        assert_eq!(d.pose, Pose::ToIdle);
        step(cruise, 1.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Cruise);
        // X.
        let fall = Cue { state: State::Falling, speed: 20.0, ..default() };
        step(fall, 0.2, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Fall);
        step(fall, 6.0, &mut d, &mut s);
        assert_eq!(d.pose, Pose::FallLoop);
        step(fall, 20.0, &mut d, &mut s);
        assert_eq!(d.pose, Pose::FallLoop, "the loop stays");
    }

    /// The walk's blend's clips this frame: (name, weight it ends with in the weighted mean), heaviest first, leaving out
    /// what has under a hundredth (the way he moves is smoothed: the last way dies away).
    fn blend_of(s: &Sampler, set: &ClipSet) -> Vec<(String, f32)> {
        let mut out: Vec<(String, f32)> = Vec::new();
        for l in std::iter::once(&s.layers[0]).chain(&s.layers[BLEND_LAYERS]) {
            let Some(c) = l.clip else { continue };
            for o in &mut out {
                o.1 *= 1.0 - l.weight;
            }
            out.push((set.clips[c as usize].name.clone(), l.weight));
        }
        out.retain(|o| o.1 > 0.01);
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out
    }

    /// F4's table on foot, by the real clips (Garry's Mod's, since 2026-12-01): standing, the gaits by speed, the
    /// directions by the way he moves, the stride's rate in its limits; then the jump's clips and the landings.
    #[test]
    fn the_clips_on_foot_follow_his_speed() {
        let Some(set) = real_clips() else { return };
        let mut d = Director::default();
        let mut s = Box::<Sampler>::default();
        let dt = 1.0 / 60.0;
        let step = |c: Cue, secs: f32, d: &mut Director, s: &mut Sampler| {
            for _ in 0..(secs / dt) as usize {
                d.update(&c, s, &set, dt);
                s.advance(&set, dt);
            }
        };
        let stand = Cue { state: State::Grounded, ..default() };
        step(stand, 0.5, &mut d, &mut s);
        assert_eq!(d.pose, Pose::GroundIdle);
        let name = |s: &Sampler| set.clips[s.layers[0].clip.unwrap() as usize].name.clone();
        assert_eq!(name(&s), "idle");
        assert_eq!(blend_of(&s, &set).len(), 1, "standing is the idle alone");
        // Walking forward: the walk alone, from where his right foot swings past the left, its phase at his speed over its
        // stride (the phase counts from his left foot's landing).
        let walk = Cue { speed: tune::WALK_MS, walking: true, move_dir: [0.0, 1.0], ..stand };
        d.update(&walk, &mut s, &set, dt);
        assert_eq!(d.pose, Pose::Walk);
        assert_eq!(name(&s), "walk");
        let walk_clip = &set.clips[s.layers[0].clip.unwrap() as usize];
        let cycles = tune::WALK_MS as f32 / (walk_clip.stride_speed * walk_clip.duration);
        let event = |name: &str| set.events_of(walk_clip).iter().find(|e| e.name == name).unwrap().time;
        let (foot, pass) = (event("foot_l"), event("pass"));
        let start = (pass - foot) / walk_clip.duration;
        assert!(start > 0.1 && start < 0.5, "the right foot passes {start} of a cycle after the left lands");
        assert!((d.phase() - start - cycles * dt).abs() < 1e-4, "phase {} after a frame", d.phase());
        assert!((s.layers[0].time - pass - cycles * dt * walk_clip.duration).abs() < 1e-3, "{}", s.layers[0].time);
        assert_eq!(s.layers[0].rate, 0.0, "the blend's clocks are the director's");
        // Each way: its own clip (from back to forward too: eased as a vector, a straight reversal never turned); between two,
        // both.
        for (dir, want) in [([1.0, 0.0], "walk_e"), ([0.0, -1.0], "walk_s"), ([0.0, 1.0], "walk"), ([-0.70710677, 0.70710677], "walk_nw")] {
            step(Cue { move_dir: dir, ..walk }, 0.5, &mut d, &mut s);
            let b = blend_of(&s, &set);
            assert_eq!((b[0].0.as_str(), b.len()), (want, 1), "{dir:?}: {b:?}");
        }
        let half = std::f32::consts::FRAC_PI_8;
        step(Cue { move_dir: [half.sin(), half.cos()], ..walk }, 0.5, &mut d, &mut s);
        let b = blend_of(&s, &set);
        assert_eq!(b.len(), 2, "{b:?}");
        assert!(b.iter().all(|(n, w)| (n == "walk" || n == "walk_ne") && (w - 0.5).abs() < 0.02), "{b:?}");
        // Slow, the idle takes over what the slowest rate can't give: the stride shrinks.
        step(Cue { speed: 0.5, ..walk }, 0.3, &mut d, &mut s);
        let b = blend_of(&s, &set);
        let natural = walk_clip.stride_speed * tune::STRIDE_RATE.0 as f32;
        assert!(b.iter().any(|(n, w)| n == "walk" && (w - 0.5 / natural).abs() < 0.02), "{b:?}");
        assert!(b.iter().any(|(n, _)| n == "idle"), "{b:?}");
        // Between the walk and the run, both.
        let mid = (tune::GAIT_BLEND_RUN_MS.0 + tune::GAIT_BLEND_RUN_MS.1) / 2.0;
        step(Cue { speed: mid, ..walk }, 0.3, &mut d, &mut s);
        let b = blend_of(&s, &set);
        assert!(b.len() == 2 && b.iter().all(|(n, w)| (n == "walk" || n == "run") && (w - 0.5).abs() < 0.02), "{b:?}");
        step(Cue { speed: tune::RUN_MS, ..walk }, 0.2, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Run);
        assert_eq!(blend_of(&s, &set)[0].0, "run");
        step(Cue { speed: tune::SPRINT_MS, ..walk }, 0.2, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Sprint);
        assert_eq!(blend_of(&s, &set)[0].0, "sprint");
        // The sprint keeps pace (Garry's Mod's fast run at 2.45 times), a super run stops at the rate's limit, which rises with
        // its speed to `SUPER_STRIDE_RATE`.
        let sprint = &set.clips[s.layers[0].clip.unwrap() as usize];
        let rate = |d: &mut Director, s: &mut Sampler, c: Cue| {
            let before = d.phase();
            d.update(&c, s, &set, dt);
            (d.phase() - before).rem_euclid(1.0) / dt * sprint.duration
        };
        let r = rate(&mut d, &mut s, Cue { speed: tune::SPRINT_MS, ..walk });
        assert!((r - tune::SPRINT_MS as f32 / sprint.stride_speed).abs() < 0.01 && r < tune::STRIDE_RATE.1 as f32, "sprint rate {r}");
        for (speed, want) in [(80.0, stride_cap(80.0)), (tune::SUPER_STRIDE_FULL_MS, tune::SUPER_STRIDE_RATE as f32), (550.0, tune::SUPER_STRIDE_RATE as f32)] {
            step(Cue { speed, ..walk }, 0.1, &mut d, &mut s);
            let r = rate(&mut d, &mut s, Cue { speed, ..walk });
            assert!((r - want).abs() < 0.01, "super run rate {r} at {speed} m/s");
        }
        assert!(stride_cap(80.0) > tune::STRIDE_RATE.1 as f32 && stride_cap(80.0) < tune::SUPER_STRIDE_RATE as f32);
        assert_eq!(stride_cap(tune::SPRINT_MS), tune::STRIDE_RATE.1 as f32);
        step(stand, 0.2, &mut d, &mut s);
        assert_eq!(d.pose, Pose::GroundIdle);
        // Off the ground.
        step(Cue { state: State::Jump, short_fall: true, speed: 28.0, ..default() }, 0.1, &mut d, &mut s);
        assert_eq!(d.pose, Pose::JumpStart);
        assert!(name(&s).contains("jump_fall_start_stopped"));
        step(Cue { state: State::Jump, short_fall: true, speed: 20.0, ..default() }, 1.0, &mut d, &mut s);
        assert_eq!(d.pose, Pose::JumpLoop);
        step(Cue { state: State::Falling, short_fall: true, speed: 5.0, ..default() }, 0.1, &mut d, &mut s);
        assert_eq!(d.pose, Pose::JumpDown);
        // Falling from flight is the other clip.
        step(Cue { state: State::Falling, speed: 5.0, ..default() }, 0.1, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Fall);
        step(Cue { state: State::Land, ..default() }, 0.1, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Land);
        step(Cue { state: State::HardLanding, ..default() }, 0.1, &mut d, &mut s);
        assert_eq!(d.pose, Pose::LandHard);
        assert!(s.layers[0].time >= 0.27, "from its contact: {}", s.layers[0].time);
        step(stand, 0.1, &mut d, &mut s);
        assert_eq!(d.pose, Pose::GroundIdle);
        step(Cue { state: State::Hover, ..default() }, 0.1, &mut d, &mut s);
        assert_eq!(d.pose, Pose::Idle);
    }

    /// The planted foot keeps pace with the ground (the user's 2026-12-01: no foot sliding). Posed by the real model and clips
    /// at each gait's speed and in the blends between, every way he can go, the sole that's down moves back under him at his
    /// speed (in the model, where he stands still), within a tenth.
    #[test]
    fn the_planted_foot_keeps_pace_with_the_ground() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/mods/viltrumite");
        let (Ok(mb), Some(set)) = (std::fs::read(root.join("omniman.sevm")), real_clips()) else { return };
        let model = se_core::hero_asset::parse_model(&mb).unwrap();
        let soles = super::super::ground::Soles::of(&model).unwrap();
        let dt = 1.0f32 / 60.0;
        let mut worst = (0.0f32, String::new());
        for speed in [1.0, tune::WALK_MS, 3.3, 7.5, tune::RUN_MS, 12.0, tune::SPRINT_MS] {
            for (dx, dy) in [(0.0f32, 1.0f32), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0), (0.70710677, 0.70710677), (-0.70710677, -0.70710677)] {
                let mut d = Director::default();
                let mut s = Box::<Sampler>::default();
                let c = Cue { state: State::Grounded, speed, walking: true, move_dir: [dx, dy], ..default() };
                for _ in 0..60 {
                    d.update(&c, &mut s, &set, dt);
                    s.advance(&set, dt);
                }
                // Each frame each foot's sole points: their heights and places along his way.
                let mut seen: Vec<[[(f32, f32); 8]; 2]> = Vec::new();
                for _ in 0..240 {
                    d.update(&c, &mut s, &set, dt);
                    s.advance(&set, dt);
                    s.sample(&model, &set);
                    seen.push(soles.points(|i| s.world(i)).map(|pts| pts.map(|p| (p.z, p.x * dx + p.y * dy))));
                }
                // The point a foot that's down (within 1.5 cm of the lowest any gets) stands on, followed to the next frame
                // (so the roll from heel to ball doesn't count), should go back at his speed: the median of it.
                let low = seen.iter().flatten().flatten().map(|p| p.0).fold(f32::MAX, f32::min);
                let mut paces: Vec<f32> = Vec::new();
                for w in seen.windows(2) {
                    for k in 0..2 {
                        let (i, p) = w[0][k].iter().enumerate().min_by(|a, b| a.1.0.total_cmp(&b.1.0)).unwrap();
                        if p.0 < low + 0.015 {
                            paces.push((p.1 - w[1][k][i].1) / dt);
                        }
                    }
                }
                paces.sort_by(f32::total_cmp);
                let pace = paces.get(paces.len() / 2).copied().unwrap_or(0.0);
                let off = (pace / speed as f32 - 1.0).abs();
                eprintln!("{speed:5.2} m/s way ({dx:+.2}, {dy:+.2}): the planted sole goes back at {pace:.2} m/s ({} frames down)", paces.len());
                // (At a sprint only straight ahead lasts: he turns to his way in a fifth of a second, and any other way the
                // run's clips stand in, at the rate's limit. Straight to the side, Garry's Mod's walk and run step on
                // different parts of the foot: a fifth is allowed there.)
                let reachable = speed <= tune::RUN_MS || dy > 0.9;
                let allowed = if dx.abs() > 0.9 { 0.2 } else { 0.1 };
                if reachable && off / allowed > worst.0 {
                    worst = (off / allowed, format!("{speed} m/s way ({dx}, {dy}): {pace:.2}, {:.0} % off", off * 100.0));
                }
            }
        }
        assert!(worst.0 < 1.0, "the planted foot slides: {}", worst.1);
    }

    /// Over 70 degrees off the aim he plays a turn clip, his body holding still; when it ends his body takes the root's turn over
    /// with no jump in where he faces, and has gone the right way.
    #[test]
    fn a_turn_clip_turns_him_without_a_jump() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/mods/viltrumite");
        let (Ok(mb), Some(set)) = (std::fs::read(root.join("omniman.sevm")), real_clips()) else { return };
        let model = se_core::hero_asset::parse_model(&mb).unwrap();
        let spine = model.bones.iter().position(|b| b.name == "SKEL_Spine3").unwrap();
        for (off, sign) in [(120.0f64, 1.0f64), (-120.0, -1.0)] {
            let mut d = Director::default();
            let mut s = Box::<Sampler>::default();
            let dt = 1.0f32 / 60.0;
            let stand = Cue { state: State::Grounded, ..default() };
            for _ in 0..30 {
                d.update(&stand, &mut s, &set, dt);
                s.advance(&set, dt);
                s.sample(&model, &set);
            }
            // His chest's way in the model is Y, his body's turn about model Z is `body`.
            let mut body = 0.0f64;
            let heading = |s: &Sampler, body: f64| {
                let f = s.world(spine).matrix3 * bevy::math::Vec3A::Y;
                f.x.atan2(f.y) as f64 * -1.0 + body
            };
            let start = heading(&s, body);
            let turned = Cue { off_aim_deg: off, ..stand };
            d.update(&turned, &mut s, &set, dt);
            assert_eq!(d.pose, if sign > 0.0 { Pose::TurnLeft } else { Pose::TurnRight });
            assert!(d.turning());
            let mut last = heading(&s, body);
            let mut most: f64 = 0.0;
            for _ in 0..120 {
                d.update(&turned, &mut s, &set, dt);
                if let Some(yaw) = d.take_turned() {
                    body += yaw;
                }
                s.advance(&set, dt);
                s.sample(&model, &set);
                let h = heading(&s, body);
                most = most.max((h - last).abs());
                last = h;
                if !d.turning() {
                    break;
                }
            }
            assert_eq!(d.pose, Pose::GroundIdle);
            assert!(most < 0.2, "a jump of {most} radians a frame");
            let turned_by = (last - start).to_degrees();
            assert!((turned_by * sign - 90.0).abs() < 25.0, "{off}: turned {turned_by}");
        }
    }

    #[test]
    fn a_lean_is_sampled_by_how_far_never_by_the_clock() {
        let Some(set) = real_clips() else { return };
        let mut d = Director::default();
        let mut s = Box::<Sampler>::default();
        let dt = 1.0 / 60.0;
        let lean = Cue { state: State::Flight, speed: 15.0, keys: true, sideways: true, lean: [-0.5, 0.0, 0.0], ..default() };
        for _ in 0..240 {
            d.update(&lean, &mut s, &set, dt);
            s.advance(&set, dt);
        }
        // (The leans' second slot is the side's.)
        let side = LEAN_LAYERS.start + 1;
        let layer = s.layers[side];
        let clip = &set.clips[layer.clip.unwrap() as usize];
        assert!(clip.name.ends_with("left_add") && clip.lean(), "{}", clip.name);
        assert!((layer.time / clip.duration - 0.5).abs() < 0.02, "{}", layer.time);
        assert_eq!(layer.weight, 1.0);
        // The other way, the other clip.
        let other = Cue { lean: [0.5, 0.0, 0.0], ..lean };
        for _ in 0..240 {
            d.update(&other, &mut s, &set, dt);
        }
        let clip = &set.clips[s.layers[side].clip.unwrap() as usize];
        assert!(clip.name.ends_with("right_add"), "{}", clip.name);
        // No lean: no weight.
        let straight = Cue { lean: [0.0; 3], ..lean };
        for _ in 0..600 {
            d.update(&straight, &mut s, &set, dt);
        }
        assert!(s.layers[side].weight < 0.01, "{}", s.layers[side].weight);
    }
}
