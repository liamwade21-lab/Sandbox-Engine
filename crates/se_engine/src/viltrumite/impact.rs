//! Impacts (spec F11, step 8): the crater pool, the dust pool, the punches, the ground punch, the thunderclap, the sea's splash and the
//! camera's shake.
//!
//! - **Actions** (`Action`, `Hero.action`): the left button punches (the Mixamo punches on foot, `flying_grab_punching` in the air,
//!   layered over the body with the upper-body mask, a 5 m ray for the hit) or, aimed 45 degrees or more down within 15 m of the ground,
//!   punches the ground (`ground_punch`: down to it by its `contact`, a 6 m crater). The right button held charges the thunderclap and
//!   letting go claps (`thunderclap`, `thunderclap_flying`: held at `hold`, the clap at `clap`): a ring of 30 to 150 m by the charge, dust
//!   kicked up when over the ground; it breaks nothing. `start` reads the buttons before the frame's keys (a ground punch or a clap holds
//!   them: `Action::locks`), `act` runs the clock after his step. Their layer is the sampler's slot 8 (`ActLayer`).
//! - **Blasts** (`Hero.blasts`, a fixed list drained each frame): what an impact leaves, for `update_impacts`: a crater with its dust, dust
//!   alone (a punch into the ground, the sea's splash, the clap's ring of dust), a shake.
//! - **The pools** (`Impacts`, made on first enable): 32 craters, each kept in its body's frame (as terrain.rs keeps its nodes) and freed
//!   once he and the camera are both `CRATER_FREE_M` away (D3: no fade before, or one would be seen coming back), the farthest giving way
//!   when full; 64 stateless bursts of dust, the farthest giving way. Each frame they're written as records (`fx.rs`), drawn by `fx_decals`
//!   and `fx_pass`. A crater's middle follows the ground as it's drawn now, so a finer node moves it with the ground.
//! - **The ground itself** (`dig`): a crater is a pit in the terrain (`terrain/pits.rs`): drawn, walked on, stood in. It opens in a few
//!   frames; another blow in it makes it bigger.
//! - **Broken ground** (`debris.rs`): the slabs round its lip and the chunks it throws, solid and lit by his own light record as the
//!   ground's objects are, so cloud shadow and night are in them, and nothing in their material changes a frame.
//! - **The aftermath:** turning the mod off leaves the pools draining (F3): `ModControl::aftermath` says they hold something, and these
//!   systems run while he's on or it is (C22). Nothing of this exists until the mod's first enable.

use bevy::math::{Affine3A, DQuat, DVec3};
use bevy::render::storage::ShaderBuffer;
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::hero_asset::{ClipSet, HeroModel};

use crate::camera::{FlyCamera, MainCamera};
use crate::mods::{HeroAssets, ModControl, ModInput};
use crate::ship::BodyInfo;
use crate::system::SystemBody;
use crate::terrain::Terrain;
use crate::terrain::pits::{PITS, Pit, PitGpu, PitTable, PitTableGpu};
use se_core::upos::UPos;

use super::anim::{Layer, Sampler};
use super::frames::{Frame, Scene};
use super::{aero, debris};
use super::fx::{CRATERS, DUST_BURSTS, FxCraterGpu, FxDraws, FxDustGpu, FxInput, PARTS};
use super::ground::{self, Footing};
use super::hero::State;
use super::roar::What;
use super::{Hero, smooth, tune};

/// The action layer's slot in the sampler (`anim.rs`: 8 a masked action).
pub const ACTION_LAYER: usize = super::anim::ACTION_LAYER;

/// What the buttons are doing (F4's Punch, Ground punch, Thunderclap rows).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Action {
    #[default]
    None,
    /// A punch: its clip, seconds into it, when it lands and when it ends; `done` once it has landed; `charge` over 0 a charged one.
    Punch { clip: u16, t: f32, hit: f32, end: f32, done: bool, charge: f32 },
    /// The left button held past `PUNCH_WIND_S` (the user's mod): `charge_attack` drawn back; `held` the seconds since it went down.
    WindUp { clip: u16, held: f32 },
    /// The ground punch: down to the ground by `contact` from his soles' height `from_m` (m), the crater there, the clip played out.
    Smash { clip: u16, t: f32, contact: f32, end: f32, from_m: f64, done: bool },
    /// The right button held: the clip to its `hold` and held there; `t` the seconds held.
    Charge { clip: u16, t: f32, hold: f32, clap: f32, end: f32 },
    /// Let go: the clip from its hold on, the clap at `clap` (clip seconds), `charge` 0..1.
    Clap { clip: u16, t: f32, clap: f32, end: f32, charge: f32, done: bool },
}

impl Action {
    /// A ground punch and the clap hold his moves: the keys fly and walk nothing, X and Space do nothing.
    pub fn locks(&self) -> bool {
        matches!(self, Action::Smash { .. } | Action::Charge { .. } | Action::Clap { .. })
    }
}

/// The action's layer: it follows the action, then fades out where it stands once the action ends (a charge let go too soon).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ActLayer {
    pub clip: Option<u16>,
    pub time: f32,
    pub weight: f32,
    pub mask: u128,
}

/// The actions' clips, found once, and the two masks.
#[derive(Clone, Copy, Debug, Default)]
pub struct ActClips {
    punch: [Option<u16>; 2],
    fly_punch: [Option<u16>; 2],
    /// The user's mod's combo on foot or hovering (the 4th the finisher, its superman punch), the charged punch, the wind-up.
    ground_combo: [Option<u16>; 4],
    superman: Option<u16>,
    wind: Option<u16>,
    wind_end: f32,
    smash: Option<u16>,
    clap: Option<u16>,
    clap_flying: Option<u16>,
    /// The spine from `SKEL_Spine0` up, the arms and the head; and all of his own bones (not the cape's: its springs own them).
    upper: u128,
    full: u128,
}

impl ActClips {
    pub fn find(set: &ClipSet, model: &HeroModel) -> ActClips {
        let one = |name: &str| super::clip_named(set, name);
        ActClips {
            punch: [one("punch_cross"), one("punch_hook")],
            fly_punch: [one("flying_grab_punching"), one("flying_grab_punching3")],
            ground_combo: [one("punch_cross"), one("punch_hook"), one("punch_cross"), one("flying_grab_punching")],
            superman: one("flying_grab_punching"),
            wind: one("charge_attack"),
            wind_end: set.find("charge_attack").map_or(1.0, |i| duration(set, i as u16)),
            smash: one("ground_punch"),
            clap: one("thunderclap"),
            clap_flying: one("thunderclap_flying"),
            upper: upper_body_mask(model),
            full: full_mask(model),
        }
    }
}

/// A bone mask holds this many bones: a `u128`'s bits.
const MASK_BONES: usize = u128::BITS as usize;

/// Every bone from `SKEL_Spine0` down its children (the spine, the arms, the head), not the cape's.
pub fn upper_body_mask(model: &HeroModel) -> u128 {
    let n = model.bones.len().min(MASK_BONES);
    let cape = model.cape_first.map_or(n, |c| (c as usize).min(n));
    let Some(top) = model.bones.iter().position(|b| b.name == "SKEL_Spine0") else { return 0 };
    let mut mask = 0u128;
    for i in 0..cape {
        // Parents come first: a bone is in if it's the top or its parent is.
        let parent_in = model.bones[i].parent.is_some_and(|p| (p as usize) < MASK_BONES && mask >> p & 1 != 0);
        if i == top || parent_in {
            mask |= 1u128 << i;
        }
    }
    mask
}

/// All of his own bones, not the cape's.
fn full_mask(model: &HeroModel) -> u128 {
    let n = model.bones.len().min(MASK_BONES);
    let cape = model.cape_first.map_or(n, |c| (c as usize).min(n));
    if cape >= MASK_BONES { u128::MAX } else { (1u128 << cape) - 1 }
}

/// His body for the craters' decal, which leaves him alone (`hero_fx.wesl` `in_him`; he's drawn over the ground it multiplies): a
/// capsule from bone to bone, on past the second by some metres (the hand, the head, the toes), this far round (m). A little wider
/// than the cape's (`cape.rs` `BODY_CAPSULES`): what's left out is darkened like the ground, what's taken in leaves a light rim on
/// the ground round his boots. (One upright cylinder round his middle missed the ground punch's fist, 0.7 m ahead of his feet.)
const BODY_PARTS: [(&str, &str, f32, f32); 14] = [
    ("SKEL_Pelvis", "SKEL_Spine3", 0.0, 0.2),
    ("SKEL_Spine3", "SKEL_Neck_1", 0.0, 0.2),
    ("SKEL_L_UpperArm", "SKEL_R_UpperArm", 0.0, 0.12),
    ("SKEL_Neck_1", "SKEL_Head", 0.16, 0.13),
    ("SKEL_L_UpperArm", "SKEL_L_Forearm", 0.0, 0.085),
    ("SKEL_R_UpperArm", "SKEL_R_Forearm", 0.0, 0.085),
    ("SKEL_L_Forearm", "SKEL_L_Hand", 0.14, 0.075),
    ("SKEL_R_Forearm", "SKEL_R_Hand", 0.14, 0.075),
    ("SKEL_L_Thigh", "SKEL_L_Calf", 0.0, 0.11),
    ("SKEL_R_Thigh", "SKEL_R_Calf", 0.0, 0.11),
    ("SKEL_L_Calf", "SKEL_L_Foot", 0.0, 0.08),
    ("SKEL_R_Calf", "SKEL_R_Foot", 0.0, 0.08),
    ("SKEL_L_Foot", "SKEL_L_Toe0", 0.07, 0.07),
    ("SKEL_R_Foot", "SKEL_R_Toe0", 0.07, 0.07),
];
/// The cape: its two side chains and its middle one, each in two pieces (top to middle, middle to hem), this far round (m).
const CAPE_PART_M: f32 = 0.14;

/// His body as capsules round his bones, found once from the model and placed each frame from the pose he's drawn in (`update_hero`),
/// for the craters' decal (`fx.rs` `FxRecordsGpu::parts`).
pub struct BodyParts {
    /// Bone, bone, on past it (m), radius (m).
    bones: Vec<(u16, u16, f32, f32)>,
    found: bool,
    /// This frame's: two points from the camera each (m), the first's w the radius.
    pub points: [Vec4; PARTS * 2],
    pub count: u32,
}

impl Default for BodyParts {
    fn default() -> Self {
        BodyParts { bones: Vec::new(), found: false, points: [Vec4::ZERO; PARTS * 2], count: 0 }
    }
}

impl BodyParts {
    fn find(model: &HeroModel) -> Vec<(u16, u16, f32, f32)> {
        let bone = |name: &str| model.bones.iter().position(|b| b.name == name).map(|i| i as u16);
        let mut out: Vec<(u16, u16, f32, f32)> = BODY_PARTS.iter().filter_map(|&(a, b, on, r)| Some((bone(a)?, bone(b)?, on, r))).collect();
        if let Some(first) = model.cape_first {
            let (chains, links) = (model.cape_chains as u16, model.cape_links as u16);
            if chains > 0 && links > 1 {
                let mut picked = [0, chains / 2, chains - 1];
                picked.sort_unstable();
                let mut last = None;
                for ch in picked {
                    if last == Some(ch) {
                        continue;
                    }
                    last = Some(ch);
                    let top = first as u16 + ch * links;
                    let mid = top + links / 2;
                    out.push((top, mid, 0.0, CAPE_PART_M));
                    out.push((mid, top + links - 1, 0.0, CAPE_PART_M));
                }
            }
        }
        out.retain(|&(a, b, ..)| (a as usize) < model.bones.len() && (b as usize) < model.bones.len());
        out.truncate(PARTS);
        out
    }

    /// From the pose just sampled, placed where he's drawn (`place`: model space to the camera's frame).
    pub fn place(&mut self, sampler: &Sampler, model: &HeroModel, place: Affine3A) {
        if !self.found {
            self.bones = Self::find(model);
            self.found = true;
            info!("viltrumite: the craters leave {} capsules of him alone", self.bones.len());
        }
        let at = |i: u16| place.transform_point3(Vec3::from(sampler.world(i as usize).translation));
        for (k, &(a, b, on, r)) in self.bones.iter().enumerate() {
            let (pa, pb) = (at(a), at(b));
            let pb = pb + (pb - pa).normalize_or_zero() * on;
            self.points[2 * k] = pa.extend(r);
            self.points[2 * k + 1] = pb.extend(0.0);
        }
        self.count = self.bones.len() as u32;
    }
}

/// A clip's event time by name, or `or`.
fn event(set: &ClipSet, clip: u16, name: &str, or: f32) -> f32 {
    set.clips.get(clip as usize).and_then(|c| set.events_of(c).iter().find(|e| e.name == name)).map_or(or, |e| e.time)
}

fn duration(set: &ClipSet, clip: u16) -> f32 {
    set.clips.get(clip as usize).map_or(1.0, |c| c.duration)
}

/// F11's crater radius from his speed into the ground (m/s).
pub fn crater_radius(speed: f64) -> f64 {
    (tune::CRATER_K * speed.max(0.0).sqrt()).clamp(tune::CRATER_MIN_M, tune::CRATER_MAX_M)
}

/// The splash's size (m) from his speed into the sea.
pub fn splash_size(speed: f64) -> f64 {
    (tune::SPLASH_K * speed.max(0.0).sqrt()).clamp(tune::SPLASH_M.0, tune::SPLASH_M.1)
}

/// How a burst is thrown (`hero_fx.wesl` `dust_vertex`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Up and out: a landing, a ground punch, a punch into the ground.
    Plume = 0,
    /// Out along the ground: the thunderclap's.
    Ring = 1,
    /// Spray falling back as drops, with mist: the sea.
    Spray = 2,
    /// Glass out of a building's face, up to the burst's size high: it glints as it falls.
    Glass = 3,
}

/// What an impact leaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlastKind {
    /// A crater of this radius (m) and its dust.
    Crater(f64),
    /// Dust alone, this size (m).
    Dust(f64, Style),
    /// Dust kicked up by something fast going by (a super run's feet): this size, carried off at this velocity (m/s, the body's frame)
    /// along the ground, slowing with `WAKE_TAU_S` and never faster than he goes that way less `WAKE_BACK_MS`, as the air behind a
    /// runner drags it along (`update_impacts`). Left still on the ground it would be behind the camera within a frame or two at Mach
    /// 1; it lives `WAKE_LIFE_SHARE` of plain dust's life (out of the chase camera's view sooner, it would fill the pool).
    Wake(f64, Style, DVec3),
    /// A blow through the air along the ground (the clap, a charged punch): dust torn up in a fan along `way` (the body's frame, along the
    /// ground) out to `reach` m, each place as the front gets there at `speed` m/s (`front_dust`).
    Front { way: DVec3, reach: f64, speed: f64, style: Style },
    /// The sea's spray under a low fast pass (`hero.rs` `skim`): this size (m), and how loud (0..1).
    Skim(f64, f64),
    /// Only the shake.
    Shake,
}

/// An impact, at `local` in `obj`'s frame (anywhere along the line to the ground: it's put on the ground as drawn); `shake_m` its size
/// for the shake (0: none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blast {
    pub obj: ObjectRef,
    pub local: DVec3,
    pub kind: BlastKind,
    pub shake_m: f64,
}

/// Where a `BlastKind::Front` tears dust up: how far (share of its reach), how far round (share of `FRONT_HALF_DEG`), and its size (share
/// of the reach). Wider and thicker as it goes, its rows staggered so no line shows.
const FRONT_DUST: [(f64, f64, f64); 11] = [
    (0.10, 0.1, 0.060),
    (0.20, -0.45, 0.070),
    (0.23, 0.55, 0.070),
    (0.36, 0.02, 0.085),
    (0.42, -0.85, 0.080),
    (0.44, 0.80, 0.080),
    (0.58, -0.38, 0.100),
    (0.62, 0.42, 0.100),
    (0.78, -0.92, 0.095),
    (0.84, 0.05, 0.110),
    (0.80, 0.95, 0.095),
];

/// The front's dust at `up` over the ground there: each burst's offset (m), its way along the ground, its size and how late it rises (s).
pub(super) fn front_dust(up: DVec3, way: DVec3, reach: f64, speed: f64) -> impl Iterator<Item = (DVec3, DVec3, f64, f64)> {
    FRONT_DUST.into_iter().map(move |(far, round, size)| {
        let dir = DQuat::from_axis_angle(up, (round * tune::FRONT_HALF_DEG).to_radians()) * way;
        (dir * far * reach, dir, size * reach, far * reach / speed.max(1.0))
    })
}

/// This frame's blasts, drained by `update_impacts`: fixed, nothing builds up (more than 8 in a frame are dropped).
#[derive(Clone, Copy, Debug, Default)]
pub struct Blasts {
    list: [Option<Blast>; 8],
}

impl Blasts {
    pub fn push(&mut self, b: Blast) {
        if let Some(slot) = self.list.iter_mut().find(|s| s.is_none()) {
            *slot = Some(b);
        }
    }

    /// A live ocean draws its own droplets. Keep the original shake. If
    /// the sea isn't loaded the mod's own spray still works as before.
    pub(super) fn route_sprays(&mut self, mut handled: impl FnMut(Blast) -> bool) {
        for blast in self.list.iter_mut().flatten() {
            if matches!(blast.kind, BlastKind::Dust(_, Style::Spray) | BlastKind::Skim(..) | BlastKind::Wake(_, Style::Spray, _) | BlastKind::Front { style: Style::Spray, .. })
                && handled(*blast) {
                blast.kind = BlastKind::Shake;
            }
        }
    }

    fn take(&mut self) -> [Option<Blast>; 8] {
        std::mem::take(&mut self.list)
    }

    pub fn clear(&mut self) {
        self.list = Default::default();
    }
}

// ---- The actions ------------------------------------------------------------------------------------------------------------------------

/// How high his soles are over land he could punch, if he aims down enough and it's within reach: the ground punch's start (F4).
fn smash_from(hero: &Hero, s: &Scene, fwd: DVec3) -> Option<f64> {
    if matches!(hero.state, State::Land | State::HardLanding) {
        return None;
    }
    let Frame::Attached { obj, local_pos, .. } = hero.frame else { return None };
    let b = s.bodies.iter().find(|b| b.obj == obj)?;
    if (s.footing)(b, local_pos) != Footing::Land {
        return None;
    }
    let g = (s.ground)(b, local_pos);
    g.level?;
    let up = b.orient * local_pos.normalize_or(DVec3::Y);
    if fwd.dot(up) > -tune::GROUND_PUNCH_DEG.to_radians().sin() {
        return None;
    }
    let h = local_pos.length() - g.radial - s.stand_m;
    (h <= tune::GROUND_PUNCH_REACH_M).then_some(h.max(0.0))
}

/// The buttons, before the frame's keys: a punch or the ground punch on the left, the clap's charge on the right, let go to clap.
pub(super) fn start(hero: &mut Hero, input: &ModInput, s: &Scene, fwd: DVec3, travelling: bool, assets: &HeroAssets) {
    if travelling {
        // A Go To carries him: whatever he was doing stops (the layer fades out).
        hero.action = Action::None;
        return;
    }
    let clips = *hero.act_clips.get_or_insert_with(|| ActClips::find(&assets.clips, &assets.model));
    let set = &assets.clips;
    let was = hero.action;
    // Let go of the right button: the clap, if it was held long enough; else nothing. The mouse taken away (Tab's menus, the
    // window's focus lost, a text field) isn't letting go: the charge ends with no clap.
    if let Action::Charge { clip, t, hold, clap, end } = hero.action {
        if input.mouse_lost {
            hero.action = Action::None;
        } else if !input.right_button {
            let (least, most) = tune::THUNDERCLAP_HOLD_S;
            hero.action = if t as f64 >= least {
                // From the pose the charge shows: let go before the clip's hold, it runs on from there, never jumping ahead.
                Action::Clap { clip, t: t.min(hold), clap, end, charge: ((t as f64 - least) / (most - least)).clamp(0.0, 1.0) as f32, done: false }
            } else {
                Action::None
            };
        }
    }
    if input.right_pressed && matches!(hero.action, Action::None | Action::Punch { .. }) {
        let clip = if hero.state.on_foot() { clips.clap } else { clips.clap_flying };
        if let Some(clip) = clip {
            let end = duration(set, clip);
            hero.action = Action::Charge { clip, t: 0.0, hold: event(set, clip, "hold", 0.6), clap: event(set, clip, "clap", 1.23), end };
        }
    }
    // The left button, as the user's mod has it: a click punches (quick clicks chain the combo); held past `PUNCH_WIND_S` it winds up,
    // and let go past `PUNCH_CHARGE_S` it's a charged punch that blows up where it lands. A click aimed down at the ground within reach
    // is the ground punch (step 8).
    if input.mouse_lost {
        hero.punch_down = None;
        if matches!(hero.action, Action::WindUp { .. }) {
            hero.action = Action::None;
        }
    }
    let free = match hero.action {
        Action::None | Action::WindUp { .. } => true,
        Action::Punch { t, hit, done, .. } => done && t >= hit + tune::PUNCH_CHAIN_S,
        _ => false,
    };
    if input.left_pressed && free {
        if let (Some(from_m), Some(clip)) = (smash_from(hero, s, fwd), clips.smash) {
            hero.action = Action::Smash { clip, t: 0.0, contact: event(set, clip, "contact", 0.27), end: duration(set, clip), from_m, done: false };
            hero.punch_down = None;
            if !hero.state.on_foot() {
                // He goes down to it: held, the action moves him. (Called before the frame's carry, so the carry holds him too.)
                hero.state = State::Hover;
                hero.short_fall = false;
            }
            hero.frame.set_velocity(s, DVec3::ZERO);
        } else {
            hero.punch_down = Some(hero.clock);
            hero.punch_ready = false;
        }
    }
    if let Some(down) = hero.punch_down {
        let held = hero.clock - down;
        if input.left {
            if held > tune::PUNCH_WIND_S && free {
                if let Some(clip) = clips.wind {
                    if !matches!(hero.action, Action::WindUp { .. }) {
                        hero.sound.windup();
                    }
                    hero.action = Action::WindUp { clip, held: held as f32 };
                }
            }
            if held >= tune::PUNCH_FULL_S && !hero.punch_ready {
                hero.punch_ready = true;
                hero.sound.punch_ready();
            }
        } else {
            hero.punch_down = None;
            let charged = held >= tune::PUNCH_CHARGE_S;
            // Fast flight and the dive keep the flying punches; a hover punches like the ground (the user's mod).
            let flying = hero.fast || hero.dive;
            let clip = if charged {
                hero.combo = 0;
                if flying { clips.fly_punch[1] } else { clips.superman }
            } else {
                hero.combo = if hero.clock - hero.last_punch <= tune::COMBO_S { hero.combo + 1 } else { 0 };
                if flying { clips.fly_punch[hero.combo as usize % 2] } else { clips.ground_combo[hero.combo as usize % 4] }
            };
            hero.last_punch = hero.clock;
            if let Some(clip) = clip.or(clips.punch[0]) {
                let end = duration(set, clip);
                let charge = if charged { (super::controls::punch_charge(held) as f32).max(0.01) } else { 0.0 };
                hero.action = Action::Punch { clip, t: 0.0, hit: event(set, clip, "hit", end * tune::PUNCH_HIT_SHARE), end, done: false, charge };
                hero.sound.punch_swing();
            } else if matches!(hero.action, Action::WindUp { .. }) {
                hero.action = Action::None;
            }
        }
    }
    // A new action over one still showing (a chained punch, a charge over a punch, both buttons at once): from the pose as it
    // stands, never a pop.
    if hero.action != was && !matches!(hero.action, Action::None | Action::Clap { .. } | Action::WindUp { .. }) && !matches!(was, Action::WindUp { .. }) && hero.act_layer.weight > 0.05 {
        hero.sampler.crossfade(tune::ACTION_FADE_IN_S);
    }
}

/// Where a ray from `from` along `dir` (his body's frame) first goes under what he could stand on, within `reach` (m): the ground or the
/// sea's surface. Marched, then halved.
fn ray_hits(s: &Scene, b: &BodyInfo, from: DVec3, dir: DVec3, reach: f64) -> Option<DVec3> {
    let under = |p: DVec3| {
        let g = (s.ground)(b, p);
        g.level.is_some() && p.length() <= g.radial
    };
    if under(from) {
        return Some(from);
    }
    const STEPS: usize = 20;
    let mut prev = from;
    for i in 1..=STEPS {
        let p = from + dir * (reach * i as f64 / STEPS as f64);
        if under(p) {
            let (mut a, mut c) = (prev, p);
            for _ in 0..8 {
                let m = (a + c) * 0.5;
                if under(m) {
                    c = m;
                } else {
                    a = m;
                }
            }
            return Some(c);
        }
        prev = p;
    }
    None
}

/// The punch lands: the 5 m ray from his shoulders along the aim. On the ground (or the sea) the punch's sound and a puff; else nothing
/// but the swing. (Buildings from step 9.)
fn punch_lands(hero: &mut Hero, s: &Scene, fwd: DVec3, charge: f64) {
    let Frame::Attached { obj, local_pos, .. } = hero.frame else { return };
    let Some(b) = s.bodies.iter().find(|b| b.obj == obj) else { return };
    let from = local_pos + local_pos.normalize_or(DVec3::Y) * tune::PUNCH_FROM_UP_M;
    let dir = b.orient.inverse() * fwd;
    let ground_hit = ray_hits(s, b, from, dir, tune::PUNCH_REACH_M);
    let building = s.solids_on(obj).and_then(|so| so.ray(from, dir, tune::PUNCH_REACH_M)).filter(|(d, _)| ground_hit.is_none_or(|g| (g - from).length() > *d));
    if charge > 0.0 {
        // The charged punch (the user's mod): it blows up where it lands, a building, the ground, or the air ahead; a crater wherever the
        // blast reaches the ground, the camera kicked by its size.
        let radius = tune::CHARGED_CRATER_M.0 + (tune::CHARGED_CRATER_M.1 - tune::CHARGED_CRATER_M.0) * charge;
        let at = match (building, ground_hit) {
            (Some((d, i)), _) => {
                hero.sound.punch_hits_building();
                hero.punched = s.solids.map(|so| so.list[i].key);
                from + dir * d
            }
            (None, Some(g)) => g,
            (None, None) => from + dir * tune::PUNCH_REACH_M,
        };
        let g = (s.ground)(b, at);
        let over = at.length() - g.radial;
        let ground_at = at.normalize_or(DVec3::Y) * g.radial;
        if g.level.is_some() && over <= radius && (s.footing)(b, ground_at) == Footing::Land {
            hero.blasts.push(Blast { obj, local: ground_at, kind: BlastKind::Crater(radius), shake_m: radius });
        } else {
            let style = if g.level.is_some() && over <= radius { Style::Spray } else { Style::Plume };
            // (High over the ground nothing rises from it.)
            let kind = if over <= 3.0 * radius { BlastKind::Dust(radius, style) } else { BlastKind::Shake };
            hero.blasts.push(Blast { obj, local: at, kind, shake_m: radius });
        }
        let (show, wet, sound, clock) = air_of(hero, b);
        // What's left of it goes on along the ground.
        let up = at.normalize_or(DVec3::Y);
        let along = dir - up * dir.dot(up);
        if g.level.is_some() && over <= radius && along.length() > 0.3 && show > 0.0 {
            let style = if (s.footing)(b, ground_at) == Footing::Sea { Style::Spray } else { Style::Ring };
            hero.blasts.push(Blast { obj, local: ground_at, kind: BlastKind::Front { way: along.normalize(), reach: 16.0 + 44.0 * charge, speed: sound, style }, shake_m: 0.0 });
        }
        hero.aero.gust(obj, clock, from + dir * 0.7, dir, 0.9 + 0.8 * charge, 14.0 + 26.0 * charge, sound, show, wet);
        hero.aero.blast(obj, clock, at, at.normalize_or(DVec3::Y), 1.6 * radius, sound, show);
        info!("viltrumite: a charged punch ({charge:.2}) blows up {:.1} m from his shoulders, {radius:.1} m", (at - from).length());
        hero.sound.punch_charged();
        hero.sound.tell(What::Charged, charge);
        hero.kick_camera(tune::KICK_PUNCH * (0.4 + 0.6 * charge));
        hero.feel.shove(fwd * -tune::SHOVE_BLOW * (0.5 + charge));
        hero.feel.hold(tune::HIT_HOLD_S * (0.6 + 0.8 * charge));
        return;
    }
    // Every punch cracks the air ahead of the fist.
    let (show, wet, sound, clock) = air_of(hero, b);
    hero.aero.gust(obj, clock, from + dir * 0.75, dir, 0.5, tune::PUNCH_GUST_M, sound, show, wet);
    // Low enough, what's left of it scuffs the ground ahead of him.
    let (up, g) = (local_pos.normalize_or(DVec3::Y), (s.ground)(b, local_pos));
    let along = dir - up * dir.dot(up);
    if show > 0.0 && g.level.is_some() && local_pos.length() - g.radial < 2.5 && along.length() > 0.5 && (s.footing)(b, local_pos) == Footing::Land {
        let kind = BlastKind::Front { way: along.normalize(), reach: tune::PUNCH_SCUFF_M, speed: 0.4 * sound, style: Style::Ring };
        hero.blasts.push(Blast { obj, local: up * g.radial + along.normalize() * 1.5, kind, shake_m: 1.0 });
    }
    // A building nearer than the ground takes the blow (step 9's second part; step 10 breaks it).
    if let Some((d, i)) = building {
        let at = from + dir * d;
        info!("viltrumite: the punch hits a building {d:.1} m from his shoulders");
        hero.sound.punch_hits_building();
        hero.punched = s.solids.map(|so| so.list[i].key);
        hero.blasts.push(Blast { obj, local: at, kind: BlastKind::Dust(tune::PUNCH_DUST_M, Style::Plume), shake_m: tune::PUNCH_DUST_M });
        return;
    }
    let Some(at) = ground_hit else {
        debug!("viltrumite: the punch hits nothing");
        return;
    };
    info!("viltrumite: the punch lands {:.1} m from his shoulders", (at - from).length());
    hero.sound.punch();
    let style = if (s.footing)(b, at) == Footing::Sea { Style::Spray } else { Style::Plume };
    hero.blasts.push(Blast { obj, local: at, kind: BlastKind::Dust(tune::PUNCH_DUST_M, style), shake_m: tune::PUNCH_DUST_M });
}

/// The ground punch's fist reaches the ground: the crater where it lands, ahead of his feet, and he's on them.
fn smash_lands(hero: &mut Hero, s: &Scene) {
    let Frame::Attached { obj, local_pos, .. } = hero.frame else { return };
    let Some(b) = s.bodies.iter().find(|b| b.obj == obj) else { return };
    let up = local_pos.normalize_or(DVec3::Y);
    let ahead = b.orient.inverse() * (hero.rot * DVec3::NEG_Z);
    let flat = (ahead - up * ahead.dot(up)).normalize_or_zero();
    hero.blasts.push(Blast { obj, local: local_pos + flat * tune::SMASH_AHEAD_M, kind: BlastKind::Crater(tune::GROUND_PUNCH_CRATER_M), shake_m: tune::GROUND_PUNCH_CRATER_M });
    let (show, _, sound, clock) = air_of(hero, b);
    hero.aero.blast(obj, clock, local_pos + flat * tune::SMASH_AHEAD_M - up * s.stand_m, up, 1.3 * tune::GROUND_PUNCH_CRATER_M, sound, show);
    hero.sound.ground_punch();
    hero.sound.tell(What::Smash, 1.0);
    hero.kick_camera(0.7);
    hero.feel.shove(b.orient * up * -tune::SHOVE_BLOW);
    hero.feel.knock(0.0, -0.9);
    hero.feel.hold(tune::HIT_HOLD_S);
    hero.state = State::Grounded;
    hero.state_t = 0.0;
    hero.frame.set_local_velocity(DVec3::ZERO);
}

/// The air an impact of his squeezes: how much of it shows, how moist, how fast sound goes in it (m/s), and his clock.
fn air_of(hero: &Hero, b: &BodyInfo) -> (f64, f64, f64, f64) {
    (aero::share_at(hero.flow.air.pressure_pa), aero::moisture(b.terrain), super::controls::sound_speed(&hero.flow), hero.clock)
}

/// The clap: its ring from his hands along the aim, by the charge; over the ground a second ring along it, the dust it kicks up and
/// the shockwave's sound. It breaks nothing.
fn clap(hero: &mut Hero, s: &Scene, fwd: DVec3, charge: f64) {
    let lerp = |(a, b): (f64, f64)| a + (b - a) * charge;
    let end_m = lerp(tune::THUNDERCLAP_RING_M);
    hero.kick_camera(0.35 + 0.6 * charge);
    hero.feel.shove(fwd * -tune::SHOVE_BLOW * (0.6 + 1.6 * charge));
    hero.sound.thunderclap(charge as f32);
    // (Where he is now, against this frame's bodies: `Hero.world` is last frame's, and the body has moved since, 500 m a frame for Earth.)
    let pos = hero.frame.world(s, hero.world.0);
    // (Far out no body carries him: the ring is kept in the nearest's frame for the moment it lasts, so a clap in space shows too.)
    let carrier = hero.frame.body().and_then(|o| s.bodies.iter().find(|b| b.obj == o));
    let surface = |b: &&BodyInfo| pos.delta_m(b.pos).length() - b.radius;
    let Some(b) = carrier.or_else(|| s.bodies.iter().filter(|b| b.radius > 0.0).min_by(|x, y| surface(x).total_cmp(&surface(y)))) else { return };
    let local = b.orient.inverse() * pos.delta_m(b.pos);
    let up = local.normalize_or(DVec3::Y);
    let ahead = b.orient.inverse() * fwd;
    let (show, wet, sound, clock) = air_of(hero, b);
    hero.aero.gust(b.obj, clock, local + up * 0.3 + ahead * tune::CLAP_AHEAD_M, ahead, 1.0 + 2.0 * charge, end_m, sound, show, wet);
    let g = (s.ground)(b, local);
    let over = local.length() - g.radial - s.stand_m;
    let footing = (s.footing)(b, local);
    if g.level.is_some() && footing != Footing::Nothing && over <= tune::CLAP_GROUND_SHARE * end_m {
        let ground_at = up * g.radial;
        hero.aero.blast(b.obj, clock, ground_at, up, 0.12 * end_m, sound, show);
        let style = if footing == Footing::Sea { Style::Spray } else { Style::Ring };
        let along = ahead - up * ahead.dot(up);
        if along.length() > 0.25 && show > 0.0 {
            hero.blasts.push(Blast { obj: b.obj, local: ground_at, kind: BlastKind::Front { way: along.normalize(), reach: end_m, speed: sound, style }, shake_m: 0.0 });
        }
        hero.blasts.push(Blast { obj: b.obj, local: ground_at, kind: BlastKind::Dust(end_m * tune::CLAP_DUST_SHARE, style), shake_m: end_m * 0.15 });
        hero.sound.shockwave();
    } else {
        hero.blasts.push(Blast { obj: b.obj, local, kind: BlastKind::Shake, shake_m: end_m * 0.1 });
    }
}

/// A layer's weight: in over `fade_in`, out over the last `fade_out` before `end`.
fn ramp(t: f32, end: f32, fade_in: f32, fade_out: f32) -> f32 {
    (t / fade_in).min((end - t) / fade_out).clamp(0.0, 1.0)
}

/// One frame of the action, after his step: its clock, the ground punch's way down and its contact, the punch's hit, the clap; then the
/// layer.
pub(super) fn act(hero: &mut Hero, s: &Scene, fwd: DVec3, dt: f64) {
    // (A hard hit holds the pose for a few frames: `feel.rs`.)
    let step = if hero.feel.hold > 0.0 { 0.0 } else { dt as f32 };
    let clips = hero.act_clips.unwrap_or_default();
    match hero.action {
        Action::None => {}
        Action::Punch { clip, t, hit, end, done, charge } => {
            let t = t + step;
            let landed = !done && t >= hit;
            hero.action = if t >= end { Action::None } else { Action::Punch { clip, t, hit, end, done: done || landed, charge } };
            if landed {
                punch_lands(hero, s, fwd, charge as f64);
            }
        }
        Action::WindUp { clip, held } => hero.action = Action::WindUp { clip, held: held + step },
        Action::Smash { clip, t, contact, end, from_m, done } => {
            let t = t + step;
            if !done && !hero.state.on_foot() {
                // Down to the ground by the contact, faster and faster. (Started on his feet, his step holds him there.)
                if let Frame::Attached { obj, local_pos, local_vel, .. } = &mut hero.frame {
                    if let Some(b) = s.bodies.iter().find(|b| b.obj == *obj) {
                        let g = (s.ground)(b, *local_pos);
                        let k = (t / contact).min(1.0) as f64;
                        *local_pos = local_pos.normalize_or(DVec3::Y) * (g.radial + s.stand_m + from_m * (1.0 - k * k));
                        *local_vel = DVec3::ZERO;
                    }
                }
            }
            let lands = !done && t >= contact;
            hero.action = if t >= end { Action::None } else { Action::Smash { clip, t, contact, end, from_m, done: done || lands } };
            if lands {
                smash_lands(hero, s);
            }
        }
        Action::Charge { clip, t, hold, clap, end } => hero.action = Action::Charge { clip, t: t + step, hold, clap, end },
        Action::Clap { clip, t, clap: at, end, charge, done } => {
            let t = t + step;
            let claps = !done && t >= at;
            hero.action = if t >= end { Action::None } else { Action::Clap { clip, t, clap: at, end, charge, done: done || claps } };
            if claps {
                clap(hero, s, fwd, charge as f64);
            }
        }
    }
    // The layer.
    let l = &mut hero.act_layer;
    match hero.action {
        Action::Punch { clip, t, end, .. } => *l = ActLayer { clip: Some(clip), time: t, weight: ramp(t, end, tune::PUNCH_FADE_IN_S, tune::PUNCH_FADE_OUT_S), mask: clips.upper },
        Action::WindUp { clip, held } => {
            // Drawn back as long as it's held (its last frame then); standing or hovering it takes the whole body, moving the upper body.
            let wind = (held - tune::PUNCH_WIND_S as f32).max(0.0);
            let still = hero.state.on_foot() && hero.frame.velocity(s).length() < 0.5 || hero.state == State::Hover;
            *l = ActLayer { clip: Some(clip), time: wind.min(clips.wind_end), weight: (wind / tune::ACTION_FADE_IN_S).min(1.0), mask: if still { clips.full } else { clips.upper } }
        }
        Action::Smash { clip, t, end, .. } => {
            *l = ActLayer { clip: Some(clip), time: t, weight: ramp(t, end, tune::ACTION_FADE_IN_S, tune::ACTION_FADE_OUT_S), mask: clips.full }
        }
        Action::Charge { clip, t, hold, .. } => *l = ActLayer { clip: Some(clip), time: t.min(hold), weight: (t / tune::ACTION_FADE_IN_S).min(1.0), mask: clips.full },
        // (The charge it comes from is held at least `THUNDERCLAP_HOLD_S`, past its fade in: no jump.)
        Action::Clap { clip, t, end, .. } => *l = ActLayer { clip: Some(clip), time: t, weight: ((end - t) / tune::ACTION_FADE_OUT_S).clamp(0.0, 1.0), mask: clips.full },
        Action::None => l.weight = (l.weight - step / tune::ACTION_FADE_OUT_S).max(0.0),
    }
    let l = hero.act_layer;
    // Its clock is the action's own: the sampler doesn't move it (rate 0).
    hero.sampler.layers[ACTION_LAYER] = if l.weight > 0.0 { Layer { clip: l.clip, time: l.time, weight: l.weight, mask: l.mask, rate: 0.0 } } else { Layer::default() };
}

/// The mod turned off, or he was put somewhere: no action, no layer.
pub(super) fn reset(hero: &mut Hero) {
    hero.action = Action::None;
    hero.act_layer = ActLayer::default();
    hero.sampler.layers[ACTION_LAYER] = Layer::default();
    hero.blasts.clear();
}

// ---- The pools --------------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Crater {
    obj: ObjectRef,
    /// On the line to its middle (body frame), and the ground's radius there as last drawn (m).
    dir: DVec3,
    radial: f64,
    /// The ground's normal there (body frame).
    normal: DVec3,
    radius: f64,
    born: f64,
    /// When it was last struck (it opens from what it was then) and its radius before that (m).
    hit: f64,
    was: f64,
    seed: f32,
    /// How hot it was struck (0..1), and when.
    heat: f32,
}

impl Crater {
    /// Its radius and how deep the pit is now (m), opening.
    fn now(&self, clock: f64) -> (f64, f64) {
        let k = smooth(0.0, tune::CRATER_IN_S, clock - self.hit);
        let depth = |r: f64| (tune::PIT_DEPTH * r * smooth(tune::PIT_FROM_M.0, tune::PIT_FROM_M.1, r)).min(tune::PIT_MOST_M);
        (self.was + (self.radius - self.was) * k, depth(self.was) + (depth(self.radius) - depth(self.was)) * k)
    }

    /// What's left of its heat (0..1).
    fn heat(&self, clock: f64) -> f32 {
        let tau = tune::CRATER_COOL_S.0 + tune::CRATER_COOL_S.1 * self.radius;
        self.heat * (-(clock - self.hit) / tau).exp() as f32
    }
}

#[derive(Clone, Copy, Debug)]
struct Burst {
    obj: ObjectRef,
    local: DVec3,
    normal: DVec3,
    born: f64,
    size: f64,
    life: f64,
    style: Style,
    colour: [f32; 3],
    gravity: f64,
    hold: f64,
    quads: u16,
    /// The way what struck was going along the ground (a share of the throw; the body's frame).
    way: DVec3,
    seed: f32,
    /// Carried along the ground at this (m/s, the body's frame), `local` moving with it (`BlastKind::Wake`); zero for the rest.
    drift: DVec3,
}

#[derive(Clone, Copy, Debug)]
struct Shake {
    born: f64,
    deg: f64,
    phase: f64,
}

/// Rock thrown by a blow (`debris.rs`), kept where it fell.
#[derive(Clone, Copy, Debug)]
struct Thrown {
    obj: ObjectRef,
    dir: DVec3,
    radial: f64,
    normal: DVec3,
    radius: f64,
    born: f64,
    seed: f32,
    way: DVec3,
    heat: f32,
    gravity: f64,
    pieces: u32,
    tint: Vec4,
    /// The ground's height over its plane at two rings of spokes (m), and when it was last read.
    ground: [f32; 2 * debris::SPOKES],
    read: f64,
}

/// The pools, made on first enable.
#[derive(Resource)]
pub struct Impacts {
    craters: [Option<Crater>; CRATERS],
    bursts: [Option<Burst>; DUST_BURSTS],
    shakes: [Option<Shake>; 4],
    thrown: [Option<Thrown>; debris::BURSTS],
    debris: Option<debris::Debris>,
    /// Bodies with pits in them, as last dug.
    dug: Vec<(ObjectRef, Vec<Pit>)>,
    /// Real seconds since first enable, his clock or not (it runs on in the aftermath).
    clock: f64,
    seeds: u32,
    /// The rotation the shake adds to the camera this frame (radians: yaw, pitch).
    pub shake_now: Vec2,
    /// `hero impacts`: log the pools next frame.
    pub log: bool,
    /// In the aftermath, where the light the broken ground and the bowls take is worked out (draw.rs `aftermath_light`): the crater (or the
    /// dust) nearest the camera. `None` while he's on (his own light) or with the pools empty.
    light_spot: Option<UPos>,
}

impl Impacts {
    pub fn light_spot(&self) -> Option<UPos> {
        self.light_spot
    }

    /// The mod turned off: the warm-up's speck hides unless a burst uses it. (With the pools empty these systems stop at once, and a speck
    /// left showing would be drawn every frame with the mod off.)
    pub fn hide_warm(&self, vis: &mut Query<&mut Visibility, With<debris::DebrisPart>>) {
        let last = debris::BURSTS - 1;
        let Some(d) = self.debris.as_ref().filter(|d| !d.shown[last]) else { return };
        if let Ok(mut v) = vis.get_mut(d.entities[last]) {
            v.set_if_neq(Visibility::Hidden);
        }
    }

    fn new_seed(&mut self) -> f32 {
        self.seeds = self.seeds.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seeds >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Anything in the pools.
    pub fn live(&self) -> bool {
        self.craters.iter().any(Option::is_some) || self.bursts.iter().any(Option::is_some)
    }

    pub fn crater_count(&self) -> usize {
        self.craters.iter().flatten().count()
    }
}

/// The slot to use: a free one, else the farthest from the camera.
fn slot_for<T>(pool: &[Option<T>], far: impl Fn(&T) -> f64) -> usize {
    if let Some(i) = pool.iter().position(Option::is_none) {
        return i;
    }
    (0..pool.len()).max_by(|&a, &b| far(pool[a].as_ref().unwrap()).total_cmp(&far(pool[b].as_ref().unwrap()))).unwrap_or(0)
}

/// The live crater a new one of `radius` m at `on` (`obj`'s frame) lands in: middles within `CRATER_MERGE` of the larger radius.
fn crater_under(craters: &[Option<Crater>], obj: ObjectRef, on: DVec3, radius: f64) -> Option<usize> {
    craters.iter().position(|x| x.is_some_and(|x| x.obj == obj && (x.dir * x.radial - on).length() < tune::CRATER_MERGE * x.radius.max(radius)))
}

/// A shake of an impact `size` m across, `from_cam` m from the camera (none for size 0).
fn push_shake(im: &mut Impacts, size: f64, from_cam: f64, clock: f64) {
    if size <= 0.0 {
        return;
    }
    let deg = tune::SHAKE_MAX_DEG * (tune::SHAKE_K * size / (from_cam + size)).min(1.0);
    let phase = im.new_seed() as f64 * 100.0;
    let i = slot_for(&im.shakes, |s: &Shake| -s.born);
    im.shakes[i] = Some(Shake { born: clock, deg, phase });
}

/// A texture of the mod's (`props/`, `sprites/`), or a neutral colour.
fn prop_texture(name: &str, srgb: bool, neutral: [u8; 4]) -> Option<Image> {
    let read = || super::mod_dds("viltrumite", name, srgb);
    match read() {
        Ok(i) => Some(i),
        Err(e) => {
            warn!("viltrumite: {name}: {e}: a flat colour instead");
            Some(crate::ship_assets::image_with_mips(neutral.to_vec(), 1, 1, if srgb { bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb } else { bevy::render::render_resource::TextureFormat::Rgba8Unorm }))
        }
    }
}

/// First enable, once the hero is made: the pools, the broken ground (hidden), the dust's sprites.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_impacts(
    mut commands: Commands,
    control: Res<ModControl>,
    draws: Res<super::draw::HeroDraws>,
    mut input: ResMut<FxInput>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<debris::DebrisMaterial>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    let started = std::time::Instant::now();
    if let Some(sprite) = prop_texture("sprites/ptfx_smoke_wispy_anim.dds", false, [255, 255, 255, 128]) {
        input.sprite = images.add(sprite);
    }
    let mut image = |name: &str, srgb: bool, neutral: [u8; 4]| images.add(prop_texture(name, srgb, neutral).expect("a texture or its neutral colour"));
    let (rock, rock_n) = (image("props/rock.dds", true, [128, 118, 104, 255]), image("props/rock_N.dds", false, [128, 128, 255, 255]));
    let debris = debris::spawn(&mut commands, &mut meshes, &mut materials, &mut buffers, draws.frame_buffer(), input.light.clone(), rock, rock_n, input.tints.clone(), control.hero);
    commands.insert_resource(Impacts { craters: [None; CRATERS], bursts: [None; DUST_BURSTS], shakes: [None; 4], thrown: [None; debris::BURSTS], debris: Some(debris), dug: Vec::new(), clock: 0.0, seeds: 0x9e37_79b9, shake_now: Vec2::ZERO, log: false, light_spot: None });
    info!("viltrumite: impacts made in {} ms", started.elapsed().as_millis());
}

/// A crater's record of the sea (`FxCraterGpu::sea`): the sea's up there (world axes) and how high the crater's middle stands over
/// it (m), so the decal leaves the water alone; on a body with no sea, a height nothing reaches.
fn sea_record(b: &BodyInfo, dir: DVec3, radial: f64) -> Vec4 {
    if !b.terrain.is_some_and(|t| t.has_ocean) {
        return Vec4::new(0.0, 1.0, 0.0, 1e9);
    }
    // (As `ground_on`: the sea's surface is the body's radius along the ellipsoid, the ground's `radial` the same line's.)
    let k = ((dir / b.shape).normalize_or(DVec3::Y) * b.shape).length();
    // The ellipsoid's normal, not the line to the middle: on a flattened Earth they part by up to 0.2 degrees, 0.3 m over 100 m.
    let n = b.orient * (dir / (b.shape * b.shape)).normalize_or(dir);
    n.as_vec3().extend((radial - b.radius * k) as f32)
}

/// One frame of the pools: this frame's blasts in, the freed out, the pits dug, the records written, the shake worked out. While he's
/// on or the pools hold something.
#[allow(clippy::too_many_arguments)]
pub(super) fn update_impacts(
    time: Res<Time<Real>>,
    mut sb: ResMut<crate::sandbox::Sandbox>,
    (mut control, cam, broken): (ResMut<ModControl>, Res<FlyCamera>, Res<super::breakable::BrokenSet>),
    mut hero: ResMut<Hero>,
    mut impacts: ResMut<Impacts>,
    (mut fx, mut input): (ResMut<FxDraws>, ResMut<FxInput>),
    bodies: Query<(&SystemBody, Option<&Terrain>)>,
    (mut table, mut buffers): (ResMut<PitTable>, ResMut<Assets<ShaderBuffer>>),
    mut shown: Query<&mut Visibility, With<debris::DebrisPart>>,
) {
    let im = &mut *impacts;
    let dt = time.delta_secs_f64().min(0.1);
    im.clock += dt;
    let clock = im.clock;
    let info = |obj: ObjectRef| {
        bodies.iter().find(|(b, _)| b.obj == obj).map(|(b, t)| (BodyInfo { obj: b.obj, pos: b.pos, orient: b.orient, radius: b.radius_m, shape: b.shape, gm: 0.0, terrain: t }, ()))
    };
    let ground = |b: &BodyInfo, local: DVec3| ground::support_height(b, local, None, 0.0);
    let world = |b: &BodyInfo, local: DVec3| b.pos.offset_m(b.orient * local);

    // This frame's blasts.
    let blasts = if control.hero { hero.blasts.take() } else { Default::default() };
    let struck = std::mem::take(&mut hero.struck);
    let mut now: Vec<(Blast, f64, DVec3)> = Vec::new();
    for blast in blasts.into_iter().flatten() {
        now.push((blast, 0.0, DVec3::ZERO));
        if let BlastKind::Front { way, reach, speed, style } = blast.kind {
            let up = blast.local.normalize_or(DVec3::Y);
            now.extend(front_dust(up, way, reach, speed).map(|(off, dir, size, late)| (Blast { local: blast.local + off, kind: BlastKind::Dust(size, style), shake_m: 0.0, ..blast }, late, dir)));
        }
    }
    for (blast, late, blown) in now {
        let Some((b, _)) = info(blast.obj) else { continue };
        if matches!(blast.kind, BlastKind::Shake | BlastKind::Front { .. }) {
            // Where it is, not on the ground below: a clap in the air shakes the camera beside him.
            push_shake(im, blast.shake_m, world(&b, blast.local).delta_m(cam.pos).length(), clock);
            continue;
        }
        let dir = blast.local.normalize_or(DVec3::Y);
        let radial = ground(&b, blast.local).radial;
        let at = dir * radial;
        let span = match blast.kind {
            BlastKind::Crater(r) => r.clamp(2.0, 12.0),
            _ => 2.0,
        };
        let normal = ground::ground_triangle(|p| ground(&b, p), at, span).map_or(dir, |[p0, p1, p2]| {
            let n = (p1 - p0).cross(p2 - p0).normalize_or(dir);
            if n.dot(dir) < 0.0 { -n } else { n }
        });
        let here = world(&b, at);
        let from_cam = here.delta_m(cam.pos).length();
        let airy = b.terrain.is_some_and(|t| t.atmosphere.is_some());
        let snow = b.terrain.filter(|_| (blast.local.length() - radial).abs() < tune::STAND_M + 0.6)
            .and_then(|t| {
                let surface = crate::terrain::snow::SnowSurface { body: b.obj, shape: b.shape * (b.radius / t.radius), terrain: t };
                Some((surface, surface.at(at)?))
            });
        let gravity = (hero.readout.gravity_g * 9.806_65).max(0.05);
        let pressure = hero.flow.air.pressure_pa;
        // The way what struck was going, against how fast it struck: a slanting blow throws its earth ahead.
        let way = match blast.kind {
            BlastKind::Crater(_) => (struck - normal * struck.dot(normal)) / struck.length().max(60.0),
            // (Out of the face that looks at him.)
            BlastKind::Dust(_, Style::Glass) => {
                let him = b.orient.inverse() * hero.world.0.delta_m(b.pos) - at;
                (him - normal * him.dot(normal)).normalize_or_zero()
            }
            _ => (blown - normal * blown.dot(normal)) * tune::FRONT_WAY,
        };
        let dust = |im: &mut Impacts, size: f64, style: Style, drift: DVec3| {
            let hold = if pressure > tune::BOOM_AIR_PA.1 { (0.3 + 0.06 * size) * (pressure / 1e5).clamp(1e-3, 10.0).powf(0.15) } else { 0.0 };
            let throw = size * if style == Style::Spray { 2.6 } else { 2.0 };
            let flight = (2.0 * throw / gravity).clamp(2.0, tune::DUST_VACUUM_MAX_S);
            let life = match style {
                Style::Spray => flight.min(12.0).max(2.5),
                Style::Glass => (2.0 * size / gravity).sqrt() + 1.2,
                // (A ring of dust along the ground settles sooner: it's thin.)
                Style::Ring if hold > 0.0 => 0.6 * (tune::DUST_LIFE_S.0 + (tune::DUST_LIFE_S.1 - tune::DUST_LIFE_S.0) * (size / 60.0).clamp(0.0, 1.0)),
                _ if hold > 0.0 => tune::DUST_LIFE_S.0 + (tune::DUST_LIFE_S.1 - tune::DUST_LIFE_S.0) * (size / 60.0).clamp(0.0, 1.0),
                _ => flight,
            };
            let colour = match style {
                Style::Spray => tune::DUST_SPRAY,
                Style::Glass => [0.75, 0.86, 0.92],
                _ if snow.is_some() => [0.81, 0.88, 0.98],
                _ if airy => tune::DUST_LAND,
                _ => tune::DUST_AIRLESS,
            };
            let quads = (tune::DUST_QUADS.0 as f64 + size * tune::DUST_QUADS.1 * if style == Style::Plume { 1.0 } else { 0.5 }).min(tune::DUST_QUADS_MOST as f64) as u16;
            let seed = im.new_seed();
            let i = slot_for(&im.bursts, |x: &Burst| info(x.obj).map_or(f64::INFINITY, |(xb, _)| world(&xb, x.local).delta_m(cam.pos).length()));
            let drift = drift - normal * drift.dot(normal);
            let life = if drift == DVec3::ZERO { life } else { life * tune::WAKE_LIFE_SHARE };
            im.bursts[i] = Some(Burst { obj: b.obj, local: at, normal, born: clock + late, size, life, style, colour, gravity, hold, quads, seed, drift, way });
        };
        match blast.kind {
            BlastKind::Crater(radius) => {
                if let Some((surface, spot)) = snow {
                    let half = Vec2::splat((radius as f32 * 0.52).clamp(0.4, 2.25));
                    surface.pad(&mut sb.tracks, spot, normal.any_orthonormal_vector(), half, half.x, 1.78);
                    if crate::terrain::snow::trace() {
                        info!("snow: Viltrumite crater radius {:.2} m", half.x);
                    }
                }
                // Over a crater already there (ground punches where he stands): that one, grown if this is bigger. Each crater
                // multiplies the scene, so two in one place would darken it twice, and their broken ground would pile up.
                let heat = smooth(tune::CRATER_MELT_MS.0, tune::CRATER_MELT_MS.1, struck.length()) as f32;
                // (The ground as it was: the pits' own share taken off.)
                let level = |d: DVec3, r: f64| r - pit_share(&b, d);
                if let Some(i) = crater_under(&im.craters, b.obj, dir * radial, radius) {
                    let c = im.craters[i].as_mut().expect("just found");
                    let grown = (c.radius.powi(3) + tune::CRATER_GROWS * radius.powi(3)).cbrt().max(radius).min(tune::CRATER_MAX_M);
                    // (Its middle stays, or the hole would jump; under one far bigger the old one is lost anyway.)
                    if radius > 1.6 * c.radius {
                        (c.dir, c.radial, c.normal) = (dir, level(dir, radial), normal);
                    }
                    (c.was, c.radius, c.hit, c.heat) = (c.now(clock).0, grown, clock, c.heat(clock).max(heat));
                    info!("viltrumite: crater {i} hit again, now {:.1} m, {:.0} m from the camera", c.radius, from_cam);
                } else {
                    let seed = im.new_seed();
                    let i = slot_for(&im.craters, |x: &Crater| info(x.obj).map_or(f64::INFINITY, |(xb, _)| world(&xb, x.dir * x.radial).delta_m(cam.pos).length()));
                    im.craters[i] = Some(Crater { obj: b.obj, dir, radial: level(dir, radial), normal, radius, born: clock, hit: clock, was: 0.6 * radius, seed, heat });
                    info!("viltrumite: crater {i}, {radius:.1} m, {:.0} m from the camera", from_cam);
                }
                let seed = im.new_seed();
                let i = slot_for(&im.thrown, |x: &Thrown| info(x.obj).map_or(f64::INFINITY, |(xb, _)| world(&xb, x.dir * x.radial).delta_m(cam.pos).length()));
                let tint = if snow.is_some() { Vec4::new(0.72, 0.78, 0.86, 0.8) } else if airy { Vec4::from_array(tune::EARTH_LAND) } else { Vec4::from_array(tune::EARTH_AIRLESS) };
                im.thrown[i] = Some(Thrown { obj: b.obj, dir, radial: level(dir, radial), normal, radius, born: clock, seed, way, heat, gravity, pieces: ((60.0 + 14.0 * radius) as u32).min(debris::PIECES as u32), tint, ground: [0.0; 2 * debris::SPOKES], read: f64::NEG_INFINITY });
                dust(im, radius * tune::DUST_OF_CRATER, Style::Plume, DVec3::ZERO);
            }
            // (A blow along the ground that runs out over the sea throws up water there.)
            BlastKind::Dust(size, Style::Ring) if blown != DVec3::ZERO && sea_record(&b, dir, radial).w < 0.05 => dust(im, size, Style::Spray, DVec3::ZERO),
            BlastKind::Dust(size, style) => dust(im, size, style, DVec3::ZERO),
            BlastKind::Skim(size, _) => dust(im, size, Style::Spray, DVec3::ZERO),
            BlastKind::Wake(size, style, drift) => dust(im, size, style, drift),
            BlastKind::Shake | BlastKind::Front { .. } => {}
        }
        push_shake(im, blast.shake_m, from_cam, clock);
    }

    // The freed: a body gone, both he and the camera far enough away (in the aftermath the camera alone: he isn't there), a burst's life over.
    let him = if control.hero { Some(hero.world.0) } else { None };
    for (i, slot) in im.craters.iter_mut().enumerate() {
        let Some(c) = slot else { continue };
        let Some((b, _)) = info(c.obj) else {
            info!("viltrumite: crater {i} freed: its body is gone");
            *slot = None;
            continue;
        };
        let at = world(&b, c.dir * c.radial);
        let d_cam = at.delta_m(cam.pos).length();
        let d_him = him.map_or(d_cam, |p| at.delta_m(p).length());
        if d_cam > tune::CRATER_FREE_M && d_him > tune::CRATER_FREE_M {
            info!("viltrumite: crater {i} freed: {:.2} km from the camera, {:.2} km from him", d_cam / 1e3, d_him / 1e3);
            *slot = None;
        }
    }
    for slot in im.bursts.iter_mut() {
        if slot.is_some_and(|x| clock - x.born >= x.life || info(x.obj).is_none()) {
            *slot = None;
        }
    }
    // Dust in his wake goes on along the ground, slowing, and never faster than he goes its way less `WAKE_BACK_MS` and `WAKE_FALL_MS2`
    // a second of its age: when he brakes or turns it falls back behind him instead of flying on past him, and doesn't pile up round
    // him and the camera either. With him elsewhere (another body, far out, the mod off) it settles in `WAKE_ALONE_TAU_S`.
    let runner = match hero.frame {
        Frame::Attached { obj, local_vel, .. } if control.hero => Some((obj, local_vel)),
        _ => None,
    };
    // (Not the frame it rose: it rose where his step this frame took him, and moving it now would put it a step ahead of him.)
    for x in im.bursts.iter_mut().flatten().filter(|x| x.drift != DVec3::ZERO && x.born < clock) {
        let dir = x.drift.normalize();
        let speed = match runner.filter(|(o, _)| *o == x.obj) {
            Some((_, v)) => {
                let back = tune::WAKE_BACK_MS + tune::WAKE_FALL_MS2 * (clock - x.born);
                (x.drift.length() * (-dt / tune::WAKE_TAU_S).exp()).min((v.dot(dir) - back).max(0.0))
            }
            None => x.drift.length() * (-dt / tune::WAKE_ALONE_TAU_S).exp(),
        };
        x.drift = if speed > 0.01 { dir * speed } else { DVec3::ZERO };
        x.local += x.drift * dt;
    }
    // (Step 10: broken buildings keep the aftermath going too, until they're back.)
    let live = im.live() || !broken.list.is_empty();
    if control.aftermath != live {
        control.aftermath = live;
    }

    // The records, from the camera, the ground as it's drawn now. (And the nearest of them, for the aftermath's light.)
    let r = &mut *fx.records;
    let mut crater_bits = 0u32;
    let mut glowing = 0u32;
    let mut holes: Vec<(DVec3, ObjectRef, Pit, DQuat)> = Vec::new();
    let mut spot: Option<(f64, UPos)> = None;
    let mut nearer = |at: UPos| {
        let d = at.delta_m(cam.pos).length();
        if spot.is_none_or(|(e, _)| d < e) {
            spot = Some((d, at));
        }
    };
    for (i, slot) in im.craters.iter_mut().enumerate() {
        r.craters[i] = FxCraterGpu::default();
        let Some(c) = slot else { continue };
        let Some((b, _)) = info(c.obj) else { continue };
        let g = ground(&b, c.dir * c.radial);
        if g.level.is_some() {
            c.radial = g.radial - pit_share(&b, c.dir);
        }
        let at = world(&b, c.dir * c.radial);
        nearer(at);
        let (age, (radius, depth), heat) = (clock - c.born, c.now(clock), c.heat(clock));
        if heat > 0.015 {
            glowing |= 1 << i;
        }
        if depth > 0.02 {
            holes.push((at.delta_m(cam.pos), b.obj, Pit { dir: c.dir, radius_m: radius, depth_m: depth }, b.orient));
        }
        r.craters[i] = FxCraterGpu {
            at: at.delta_m(cam.pos).as_vec3().extend(radius as f32),
            up: (b.orient * c.normal).as_vec3().extend(c.seed),
            look: Vec4::new(smooth(0.0, tune::CRATER_IN_S, age) as f32, depth as f32, heat, tune::CRATER_REACH),
            sea: sea_record(&b, c.dir, c.radial),
        };
        crater_bits |= 1 << i;
    }
    let mut quads = [0u16; DUST_BURSTS];
    for (i, slot) in im.bursts.iter().enumerate() {
        r.dust[i] = FxDustGpu::default();
        let Some(x) = slot else { continue };
        let Some((b, _)) = info(x.obj) else { continue };
        let now = world(&b, x.local);
        nearer(now);
        r.dust[i] = FxDustGpu {
            at: now.delta_m(cam.pos).as_vec3().extend((clock - x.born) as f32),
            up: (b.orient * x.normal).as_vec3().extend(x.size as f32),
            look: Vec3::from_array(x.colour).extend(x.seed),
            motion: Vec4::new(x.life as f32, x.gravity as f32, x.hold as f32, x.style as u32 as f32),
            way: (b.orient * x.way).as_vec3().extend(tune::DUST_DRIFT_MS),
        };
        quads[i] = x.quads;
    }
    if input.craters != crater_bits || input.dust != quads || input.glowing != glowing {
        input.glowing = glowing;
        input.craters = crater_bits;
        input.dust = quads;
    }
    im.light_spot = if control.hero { None } else { spot.map(|(_, at)| at) };

    // The pits in the ground, for its shaders: the nearest of them.
    holes.sort_by(|a, b| a.0.length_squared().total_cmp(&b.0.length_squared()));
    let mut now = PitTableGpu { gusts: table.now.gusts, head: Vec4::new(0.0, table.now.head.y, 0.0, 0.0), ..default() };
    for (slot, (at, _, pit, orient)) in now.pits.iter_mut().zip(&holes) {
        let (size, deep) = (pit.radius_m as f32, pit.depth_m as f32);
        *slot = PitGpu {
            at: at.as_vec3().extend(size),
            // (Up as the heights take it, from the body's middle, not the slope's normal: how far out a point lies must come out the
            // same on both sides, or on a hillside he walked in another hole than the one drawn.)
            up: (*orient * pit.dir).as_vec3().extend(deep),
            at_body: (orient.inverse() * *at).as_vec3().extend(size),
            up_body: pit.dir.as_vec3().extend(deep),
        };
    }
    now.head.x = holes.len().min(PITS) as f32;
    if table.now != now {
        table.now = now;
    }
    // And for everything that stands on it (`dig`).
    let mut dug: Vec<(ObjectRef, Vec<Pit>)> = Vec::new();
    // (No more than the shaders draw, or he'd fall into one that isn't seen.)
    for (_, obj, pit, _) in holes.iter().take(PITS) {
        match dug.iter_mut().find(|(o, _)| o == obj) {
            Some((_, list)) => list.push(*pit),
            None => dug.push((*obj, vec![*pit])),
        }
    }
    im.dug = dug;

    // The broken ground.
    if let Some(mut d) = im.debris.take() {
        for (i, slot) in im.thrown.iter_mut().enumerate() {
            let mut rec = debris::DebrisGpu::default();
            if let Some(x) = slot {
                let near = info(x.obj).map(|(b, _)| {
                    let at = world(&b, x.dir * x.radial);
                    let off = at.delta_m(cam.pos);
                    (b, off)
                });
                match near {
                    None => *slot = None,
                    Some((_, off)) if off.length() > tune::CRATER_FREE_M => *slot = None,
                    Some((b, off)) if off.length() < tune::RIM_DRAW_M + 4.0 * x.radius => {
                        // The ground round it, without the pit: now, and again now and then (finer ground may have loaded).
                        if clock - x.read > 1.0 {
                            x.read = clock;
                            let g = ground(&b, x.dir * x.radial);
                            if g.level.is_some() {
                                x.radial = g.radial - pit_share(&b, x.dir);
                            }
                            let up = b.orient * x.normal;
                            let [e1, e2] = across(up.as_vec3());
                            let middle = x.dir * x.radial;
                            for k in 0..2 * debris::SPOKES {
                                let a = (k % debris::SPOKES) as f64 / debris::SPOKES as f64 * std::f64::consts::TAU;
                                let far = x.radius * if k < debris::SPOKES { 1.6 } else { 4.0 };
                                let p = middle + b.orient.inverse() * (e1.as_dvec3() * a.cos() + e2.as_dvec3() * a.sin()) * far;
                                let there = p.normalize_or(DVec3::Y);
                                let r = ground(&b, p).radial - pit_share(&b, there);
                                x.ground[k] = ((there * r - middle).dot(x.normal)).clamp(-0.6 * far, 0.6 * far) as f32;
                            }
                        }
                        let hole = im.craters.iter().enumerate().filter_map(|(k, c)| Some((k, c.as_ref()?))).find(|(_, c)| c.obj == x.obj && (c.dir * c.radial - x.dir * x.radial).length() < 0.5 * x.radius);
                        let depth = hole.map_or(0.0, |(_, c)| c.now(clock).1);
                        let skin = hole.map_or(Vec4::NEG_ONE, |(k, c)| Vec4::new(super::fx::crater_tint(k) as f32, c.seed, 0.0, 0.0));
                        rec = debris::DebrisGpu {
                            at: off.as_vec3().extend((clock - x.born) as f32),
                            up: (b.orient * x.normal).as_vec3().extend(x.radius as f32),
                            look: Vec4::new(x.seed, x.gravity as f32, depth as f32, x.pieces as f32),
                            way: (b.orient * x.way).as_vec3().extend(x.heat),
                            tint: x.tint,
                            skin,
                            ground: std::array::from_fn(|k| Vec4::from_slice(&x.ground[4 * k..4 * k + 4])),
                        };
                    }
                    Some(_) => {}
                }
            }
            let show = rec.up.w > 0.0;
            // (The last one starts out as a speck, with nothing in its record, so its pipeline is built before the first crater.)
            let warming = i == debris::BURSTS - 1 && control.hero && d.warm > 0;
            if warming {
                d.warm -= 1;
            }
            d.shown[i] = show;
            if let Ok(mut v) = shown.get_mut(d.entities[i]) {
                v.set_if_neq(if show || warming { Visibility::Visible } else { Visibility::Hidden });
            }
            d.table.bursts[i] = rec;
        }
        d.table.him = if control.hero { hero.world.0.delta_m(cam.pos).as_vec3().extend(1.0) } else { Vec4::ZERO };
        if d.shown.iter().any(|s| *s) {
            crate::stars::write_in_place(&mut buffers, &d.buffer, &*d.table);
        }
        im.debris = Some(d);
    }

    // The shake: each dying out, at most the most in all.
    let mut shake = Vec2::ZERO;
    for slot in im.shakes.iter_mut() {
        let Some(s) = slot else { continue };
        let age = clock - s.born;
        let k = (-age / tune::SHAKE_TAU_S).exp();
        if k < 0.01 {
            *slot = None;
            continue;
        }
        let w = std::f64::consts::TAU * tune::SHAKE_HZ;
        let a = (s.deg * k).to_radians();
        shake += Vec2::new(((age * w + s.phase).sin() * a) as f32, ((age * w * 1.37 + s.phase * 1.9).sin() * a * 0.8) as f32);
    }
    let most = tune::SHAKE_MAX_DEG.to_radians() as f32;
    im.shake_now = if shake.length() > most { shake * (most / shake.length()) } else { shake };
    if !control.hero {
        im.shake_now = Vec2::ZERO;
    }

    if std::mem::take(&mut im.log) {
        for (i, c) in im.craters.iter().enumerate() {
            let Some(c) = c else { continue };
            let Some((b, _)) = info(c.obj) else { continue };
            let at = world(&b, c.dir * c.radial);
            info!(
                "hero impacts: crater {i}: {:.1} m, {:.0} s old, {:.3} km from the camera, {:.3} km from him, {:.2} m deep",
                c.radius,
                clock - c.born,
                at.delta_m(cam.pos).length() / 1e3,
                him.map_or(f64::NAN, |p| at.delta_m(p).length() / 1e3),
                c.now(clock).1
            );
        }
        let bursts: Vec<String> = im
            .bursts
            .iter()
            .flatten()
            .map(|x| {
                let d = info(x.obj).map_or(f64::NAN, |(b, _)| world(&b, x.local).delta_m(cam.pos).length());
                // (How far ahead of him along the way he goes, on his body: a wake's dust should never be.)
                let (ahead, right) = match hero.frame {
                    Frame::Attached { obj, local_pos, local_vel, .. } if obj == x.obj => {
                        let way = local_vel.normalize_or_zero();
                        let off = x.local - local_pos;
                        (off.dot(way), off.dot(way.cross(local_pos.normalize_or(DVec3::Y))))
                    }
                    _ => (f64::NAN, f64::NAN),
                };
                format!("{:?} {:.1} m {:.1}/{:.1} s, {} quads, held {:.2} s, {d:.0} m from the camera, {ahead:+.0} m ahead of him, {right:+.0} m to his right, drift {:.0} m/s", x.style, x.size, clock - x.born, x.life, x.quads, x.hold, x.drift.length())
            })
            .collect();
        info!("hero impacts: {} craters, {} bursts {bursts:?}, aftermath {}, shake {:?}", im.crater_count(), bursts.len(), control.aftermath, im.shake_now);
    }
}

/// How far the pits already dug hold the ground at `dir` of its frame (m, up): taken off, the ground as it was.
fn pit_share(b: &BodyInfo, dir: DVec3) -> f64 {
    b.terrain.map_or(0.0, |t| t.pit_at((dir / b.shape).normalize_or(DVec3::Y)))
}

/// Two axes across `a`, as the shaders take them (`hero_debris.wesl` `across`).
fn across(a: Vec3) -> [Vec3; 2] {
    let helper = if a.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
    let e1 = a.cross(helper).normalize_or(Vec3::X);
    [e1, a.cross(e1)]
}

/// The craters into the terrain itself, once they're worked out: every height it answers has them from the next frame on. Touches a
/// terrain only when its pits change; once they've stopped opening, what's built from the heights is told (`Terrain::set_pits`).
pub(super) fn dig(mut impacts: ResMut<Impacts>, mut bodies: Query<(&SystemBody, &mut Terrain)>, mut had: Local<Vec<(ObjectRef, Vec<Pit>)>>, mut opening: Local<bool>) {
    let dug = std::mem::take(&mut impacts.dug);
    let settled = *had == dug;
    if settled && !*opening {
        return;
    }
    *opening = !settled;
    for (b, mut terrain) in &mut bodies {
        let of = |list: &[(ObjectRef, Vec<Pit>)]| list.iter().find(|(o, _)| *o == b.obj).map(|(_, p)| p.clone());
        let (was, now) = (of(&had), of(&dug));
        if was != now || settled && now.is_some() {
            // (On the terrain's own sphere: its directions are the ellipsoid's, squashed back.)
            let list: Vec<Pit> = now.unwrap_or_default().iter().map(|p| Pit { dir: (p.dir / b.shape).normalize_or(DVec3::Y), ..*p }).collect();
            terrain.set_pits(&list, settled || list.is_empty());
        }
    }
    *had = dug;
}

/// F7's shake: a rotation of the view alone, after its transform is set from the camera, never written back to the camera. The
/// clouds' view takes the same turn (`ViewShake`, read only in a frame it's written), or they'd hold still while the scene shook.
///
/// His own shake (the user's mod's `ChaseCamera`: a boom, a launch, a stack, the charge's tremble), the rough air, a blow's knock and the
/// lean into a turn add to it (`Feel::view_turn`), and his kick and speed widen the view (`Hero::fov_add`), over the field of view
/// `sync_camera_transform` set this frame.
pub(super) fn apply_shake(
    impacts: Res<Impacts>,
    hero: Res<super::Hero>,
    control: Res<crate::mods::ModControl>,
    mut q: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
    mut view: ResMut<crate::volumetric_clouds::ViewShake>,
) {
    let on = control.hero;
    let far = impacts.shake_now;
    let own = if on { hero.feel.view_turn(hero.clock, hero.shake, hero.buffet) } else { Vec3::ZERO };
    let s = own + far.extend(0.0);
    let fov = if on { hero.fov_add } else { 0.0 };
    if s == Vec3::ZERO && fov.abs() < 1e-3 {
        return;
    }
    let turn = super::feel::Feel::as_turn(s);
    if s != Vec3::ZERO {
        view.add(turn.as_dquat());
    }
    for (mut tf, mut proj) in &mut q {
        if s != Vec3::ZERO {
            tf.rotation = (tf.rotation * turn).normalize();
        }
        if let Projection::Perspective(p) = proj.as_mut() {
            p.fov = (p.fov + (fov as f32).to_radians()).min(170f32.to_radians());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crater_grows_with_the_speed_within_its_limits() {
        assert_eq!(crater_radius(0.0), tune::CRATER_MIN_M);
        assert_eq!(crater_radius(35.0), tune::CRATER_MIN_M.max(0.4 * 35f64.sqrt()));
        assert!((crater_radius(900.0) - 12.0).abs() < 1e-9);
        assert_eq!(crater_radius(30_000.0), tune::CRATER_MAX_M);
        assert!(splash_size(2.0) < splash_size(500.0) && splash_size(1e9) == tune::SPLASH_M.1);
    }

    #[test]
    fn a_full_pool_gives_up_its_farthest() {
        let pool = [Some(5.0), Some(50.0), Some(7.0)];
        assert_eq!(slot_for(&pool, |&d| d), 1);
        let pool = [Some(5.0), None, Some(7.0)];
        assert_eq!(slot_for(&pool, |&d| d), 1);
    }

    #[test]
    fn ocean_spray_keeps_the_shake_and_dry_or_unloaded_effects() {
        let mut queue = Blasts::default();
        let spray = Blast { obj: ObjectRef::Body(1), local: DVec3::Y, kind: BlastKind::Dust(3., Style::Spray), shake_m: 2. };
        let step = Blast { kind: BlastKind::Wake(1., Style::Spray, DVec3::Z), ..spray };
        let dry = Blast { kind: BlastKind::Dust(2., Style::Plume), ..spray };
        let unloaded = Blast { obj: ObjectRef::Body(2), ..spray };
        for b in [spray, step, dry, unloaded] { queue.push(b); }
        queue.route_sprays(|b| b.obj == spray.obj);
        let after = queue.take();
        assert_eq!(after[0], Some(Blast { kind: BlastKind::Shake, ..spray }));
        assert_eq!(after[1], Some(Blast { kind: BlastKind::Shake, ..step }));
        assert_eq!(after[2], Some(dry));
        assert_eq!(after[3], Some(unloaded));
    }

    #[test]
    fn blasts_never_build_up() {
        let mut b = Blasts::default();
        for i in 0..20 {
            b.push(Blast { obj: ObjectRef::Body(0), local: DVec3::X * i as f64, kind: BlastKind::Shake, shake_m: 1.0 });
        }
        let taken = b.take();
        assert_eq!(taken.iter().flatten().count(), 8);
        assert_eq!(b.take().iter().flatten().count(), 0);
    }

    /// The clap's dust rises where its front is, along the ground and ahead of him, never before it gets there.
    #[test]
    fn a_blow_along_the_ground_tears_dust_up_as_it_goes() {
        let (up, way) = (DVec3::Y, DVec3::X);
        let mut last = 0.0;
        for (off, dir, size, late) in front_dust(up, way, 100.0, 340.0) {
            assert!(off.y.abs() < 1e-9 && dir.dot(way) > (tune::FRONT_HALF_DEG + 1.0).to_radians().cos(), "{off} {dir}");
            assert!((late - off.length() / 340.0).abs() < 1e-9 && off.length() <= 100.0 && size > 0.0);
            last = f64::max(last, late);
        }
        assert!(last > 0.2);
    }

    /// Ground punches where he stands land in the crater already there; one beside it doesn't.
    #[test]
    fn a_crater_on_a_crater_is_the_same_crater() {
        let c = |x: f64, radius: f64| Crater { obj: ObjectRef::Body(3), dir: DVec3::new(x, 0.0, 6.4e6).normalize(), radial: 6.4e6, normal: DVec3::Z, radius, born: 0.0, hit: 0.0, was: 0.0, seed: 0.5, heat: 0.0 };
        let pool = [None, Some(c(0.0, 6.0)), Some(c(100.0, 6.0))];
        let at = |x: f64| DVec3::new(x, 0.0, 6.4e6).normalize() * 6.4e6;
        assert_eq!(crater_under(&pool, ObjectRef::Body(3), at(0.7), 6.0), Some(1));
        assert_eq!(crater_under(&pool, ObjectRef::Body(3), at(97.0), 2.6), Some(2));
        // Beside it, on another body, or a small one off the edge of a small one: a crater of its own.
        assert_eq!(crater_under(&pool, ObjectRef::Body(3), at(30.0), 6.0), None);
        assert_eq!(crater_under(&pool, ObjectRef::Body(4), at(0.0), 6.0), None);
        assert_eq!(crater_under(&pool, ObjectRef::Body(3), at(105.0), 2.0), None);
        // A big one over a small one takes it in.
        assert_eq!(crater_under(&pool, ObjectRef::Body(3), at(8.0), 17.0), Some(1));
    }

    /// The capsules the craters leave alone cover his limbs, his head, his hands past the wrist and the cape, from the real model.
    #[test]
    fn the_craters_leave_all_of_him_alone() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mods/viltrumite");
        let Ok(b) = std::fs::read(dir.join("omniman.sevm")) else { return };
        let m = se_core::hero_asset::parse_model(&b).unwrap();
        let parts = BodyParts::find(&m);
        assert_eq!(parts.len(), BODY_PARTS.len() + 6, "every bone found, and the cape's three chains in two pieces");
        assert!(parts.len() <= PARTS);
        let cape = m.cape_first.unwrap() as u16;
        assert!(parts.iter().filter(|p| p.0 >= cape).all(|p| p.1 > p.0 && p.3 == CAPE_PART_M));
    }

    #[test]
    fn a_layer_comes_in_and_goes_out() {
        assert_eq!(ramp(0.0, 1.0, 0.1, 0.2), 0.0);
        assert_eq!(ramp(0.5, 1.0, 0.1, 0.2), 1.0);
        assert!((ramp(0.9, 1.0, 0.1, 0.2) - 0.5).abs() < 1e-5);
        assert_eq!(ramp(1.0, 1.0, 0.1, 0.2), 0.0);
    }

    #[test]
    fn crater_freeing_uses_the_buildings_far_range_whatever_the_setting() {
        assert_eq!(tune::CRATER_FREE_M, crate::scatter::FAR_RANGE_M + 500.0);
        assert_eq!(tune::CRATER_FREE_M, 20_500.0);
    }

    /// The masks from the real model: the punch moves his spine, arms and head, not his legs; the full one all of him, not the cape.
    #[test]
    fn the_upper_body_mask_is_the_upper_body() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mods/viltrumite");
        let Ok(b) = std::fs::read(dir.join("omniman.sevm")) else { return };
        let m = se_core::hero_asset::parse_model(&b).unwrap();
        let mask = upper_body_mask(&m);
        let has = |name: &str| m.bones.iter().position(|b| b.name == name).is_some_and(|i| mask >> i & 1 != 0);
        for b in ["SKEL_Spine0", "SKEL_Spine3", "SKEL_R_Hand", "SKEL_L_Forearm", "SKEL_Head", "SKEL_Neck_1"] {
            assert!(has(b), "{b}");
        }
        for b in ["SKEL_ROOT", "SKEL_Pelvis", "SKEL_L_Thigh", "SKEL_R_Foot", "SKEL_Spine_Root"] {
            assert!(!has(b), "{b}");
        }
        let full = full_mask(&m);
        let cape = m.cape_first.unwrap() as usize;
        assert!(full >> (cape - 1) & 1 != 0 && full >> cape & 1 == 0);
    }
}
