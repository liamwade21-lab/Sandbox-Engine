//! The air he tears through, as it's seen: vapour, shock fronts, contrails, streaks, plasma and the smear of what he flies past
//! (`hero_aero.wesl`, `hero_refract.wesl`, their shared record `hero_aero_common.wesl`).
//!
//! - **Vapour** is marched through real densities (a tiling 3D noise, `noise3.rs`): the cone round him near Mach 1 and in hard turns, and
//!   the rings a boom, a launch or a thunderclap leaves. A ring starts with his speed and is dragged to a stop by the air, so the chase
//!   camera flies through it a moment after he has.
//! - **Fronts** are thin shells of squeezed air that bend what's behind them: a boom's two (a small body's pressure is an N: up at its
//!   nose, back at its tail), a thunderclap's, a punch's, and the cones he drags past the barrier. They're worked out per pixel, no meshes.
//! - **The contrail** is two strands of a vortex pair. Low and fast they last a moment and show most in a turn; in air cold enough for
//!   ice they stay, wobble at the pair's own wavelength and break into rings, as aircraft trails do.
//! - **The smear** (`blur`) is each pixel's own path across the view while the shutter is open, from its depth. He stays sharp.
//! - What shows goes by the air: its pressure (`fx::air_show`), temperature and moisture. In vacuum there is nothing but plasma's absence.
//!
//! One record buffer written in place, one system on the render side doing up to three passes in order: `blur`, the air, `bend`. Off, or
//! with nothing to show, none of it runs. The state lives in `Hero::aero`, everything placed in its body's frame.

use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, storage_buffer_read_only_sized, texture_2d, texture_3d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{Msaa, ViewDepthStencilTexture, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use se_core::catalog::ObjectRef;
use se_core::upos::UPos;

use crate::camera::{FlyCamera, MainCamera};
use crate::mods::ModControl;
use crate::system::SystemBody;
use crate::terrain::Terrain;
use crate::terrain::pits::{GUSTS, GustGpu, PitTable};
use crate::volumetric_clouds::{CloudHistory, CloudHoles, CloudTextures, CloudView, CloudsPassSet, HDR_FORMAT, NearHistory};

use super::draw::HeroDraws;
use super::fx::{self, PARTS};
use super::{Hero, noise3, smooth, tune};

/// `hero_aero_common.wesl`'s arrays.
pub const FRONTS: usize = 12;
pub const RINGS: usize = 6;
pub const TRAIL_POINTS: usize = 512;
/// The last of the fronts are the cones he drags; the rest belong to what happens.
const CONES: usize = 3;
const LOOSE_FRONTS: usize = FRONTS - CONES;

/// The draws, as `instance_index` tells them apart: `hero_aero.wesl` `AERO_*`. Rings follow from `AERO_RING` on.
const AERO_CONE: u32 = 0;
const AERO_PLASMA: u32 = 1;
const AERO_TRAIL: u32 = 2;
const AERO_STREAKS: u32 = 3;
const AERO_RING: u32 = 4;

#[derive(Clone, Copy, Default, ShaderType)]
struct AeroFrontGpu {
    at: Vec4,
    axis: Vec4,
    look: Vec4,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct AeroRingGpu {
    at: Vec4,
    normal: Vec4,
    look: Vec4,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct AeroPointGpu {
    at: Vec4,
    side: Vec4,
    look: Vec4,
}

/// `hero_aero_common.wesl` `AeroRecords`, which says what each holds.
#[derive(Clone, Copy, ShaderType)]
pub struct AeroRecordsGpu {
    him: Vec4,
    along: Vec4,
    up: Vec4,
    sun: Vec4,
    cloud_px: Vec4,
    cone: Vec4,
    plasma: Vec4,
    plasma_tail: Vec4,
    streaks: Vec4,
    streak_look: Vec4,
    blur: Vec4,
    jolt: Vec4,
    air: Vec4,
    body: Vec4,
    parts: [Vec4; PARTS * 2],
    fronts: [AeroFrontGpu; FRONTS],
    rings: [AeroRingGpu; RINGS],
    trail: [AeroPointGpu; TRAIL_POINTS],
}

impl Default for AeroRecordsGpu {
    fn default() -> Self {
        AeroRecordsGpu {
            him: Vec4::ZERO,
            along: Vec4::NEG_Z,
            up: Vec4::Y,
            sun: Vec4::Y,
            cloud_px: Vec4::ONE,
            cone: Vec4::ZERO,
            plasma: Vec4::ZERO,
            plasma_tail: Vec4::ZERO,
            streaks: Vec4::ZERO,
            streak_look: Vec4::ONE,
            blur: Vec4::ZERO,
            jolt: Vec4::ZERO,
            air: Vec4::ZERO,
            body: Vec4::ZERO,
            parts: [Vec4::ZERO; PARTS * 2],
            fronts: [AeroFrontGpu::default(); FRONTS],
            rings: [AeroRingGpu::default(); RINGS],
            trail: [AeroPointGpu::default(); TRAIL_POINTS],
        }
    }
}

/// `hero_aero_common.wesl` `FRONT_*`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FrontKind {
    Sphere = 1,
    Cone = 2,
    /// Part of a sphere, round an axis: a clap's, a punch's.
    Cap = 3,
}

/// A front set loose: a shell growing from a point.
#[derive(Clone, Copy, Debug)]
pub struct Front {
    /// Its middle and (a cap's) axis, in the body's frame.
    pub local: DVec3,
    pub axis: DVec3,
    /// The cosine of how far round the axis a cap reaches; under -1 a whole sphere.
    pub reach_cos: f64,
    /// Its radius at first (under 0: it comes later), how fast it grows (m/s) and for how long (s).
    pub from_m: f64,
    pub speed: f64,
    pub life_s: f64,
    /// How strongly it bends light (radians at a graze), its shell's thickness (m), how much brighter it shows.
    pub bend: f64,
    pub thick_m: f64,
    pub bright: f64,
}

#[derive(Clone, Copy, Debug)]
struct LooseFront {
    obj: ObjectRef,
    born: f64,
    front: Front,
    /// The camera was outside it last frame.
    outside: bool,
}

/// A ring of vapour set loose.
#[derive(Clone, Copy, Debug)]
pub struct Ring {
    /// Where, which way it faces and how it moves (m/s), in the body's frame; the air stops it with the time constant `drag_s`.
    pub local: DVec3,
    pub normal: DVec3,
    pub velocity: DVec3,
    pub drag_s: f64,
    /// Its radius at first and in the end (m), and how fast it gets there (s); the tube's the same.
    pub radius_m: (f64, f64),
    pub grow_s: f64,
    pub tube_m: (f64, f64),
    pub life_s: f64,
    /// How thick the vapour is (per m), and how much of the disc inside is filled at first.
    pub dense: f64,
    pub filled: f64,
}

#[derive(Clone, Copy, Debug)]
struct LooseRing {
    obj: ObjectRef,
    born: f64,
    ring: Ring,
    seed: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct TrailPoint {
    local: DVec3,
    side: DVec3,
    born: f64,
    life: f32,
    /// How thick the vapour, and how fast it spreads (m/s).
    dense: f32,
    spread: f32,
    along: f64,
    cut: bool,
}

/// What of the trail the air makes: how thick (0..1), how long it lasts (s) and how fast it spreads (m/s).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Condensing {
    pub dense: f64,
    pub life_s: f64,
    pub spread: f64,
}

/// The vapour his flight leaves (`Condensing`). `load`: the pull of his turn (g). Low down the strands' cold cores condense for a moment,
/// more in a turn; past the barrier the whole wake does; where the air is colder than ice clouds need (about 235 K) the water he
/// brings together freezes and stays.
pub fn condensing(mach: f64, load: f64, temperature_k: f64, moisture: f64, show: f64, heat_k: f64) -> Condensing {
    let turn = smooth(3.0, 14.0, load);
    let core = smooth(0.22, 0.8, mach) * (0.32 + 0.68 * turn);
    let shock = 0.8 * smooth(0.96, 1.12, mach);
    let ice = smooth(0.12, 0.5, mach) * (1.0 - smooth(230.0, 243.0, temperature_k));
    // (Boiled away close to a body this hot; what's left is thinner.)
    let boiled = 1.0 - 0.75 * smooth(3000.0, 7000.0, heat_k);
    let dense = core.max(shock).max(0.95 * ice) * show * (0.25 + 0.75 * moisture) * boiled;
    let life_s = (0.9 + 1.5 * turn + 3.6 * smooth(0.96, 1.2, mach)) * (1.0 - ice) + tune::CONTRAIL_ICE_S * ice;
    Condensing { dense, life_s, spread: 0.25 + 0.35 * ice + 0.35 * smooth(0.96, 1.2, mach) }
}

/// The vapour cone (`hero_aero.wesl` `cone_density`): how thick, its half-angle (radians) and how far back it reaches (m).
pub fn vapour_cone(mach: f64, load: f64, moisture: f64, show: f64) -> (f64, f64, f64) {
    let (a, b, c, d) = tune::VAPOUR_MACH;
    let near = smooth(a, b, mach) * (1.0 - smooth(c, d, mach));
    // A hard turn wrings it out of the air well under the barrier.
    let wrung = 0.6 * smooth(5.0, 16.0, load) * smooth(0.3, 0.6, mach) * (1.0 - smooth(1.3, 2.2, mach));
    let dense = near.max(wrung) * show * (0.3 + 0.7 * moisture);
    let open = 80f64.to_radians();
    let angle = if mach <= 1.0 { open } else { (1.0 / mach).asin().min(open) };
    let back = 1.5 + 1.1 * smooth(0.93, 1.05, mach) + 1.9 * smooth(1.1, 1.7, mach);
    (dense, angle, back)
}

/// A blow going out over the ground, for the trees (`terrain/pits.rs` `GustGpu`).
#[derive(Clone, Copy, Debug)]
struct LooseGust {
    obj: ObjectRef,
    born: f64,
    local: DVec3,
    way: DVec3,
    reach_cos: f64,
    /// How far it throws a treetop near it (share of its height), how fast it goes (m/s), where it has halved (m).
    push: f64,
    speed: f64,
    half_m: f64,
}

/// A hole in the clouds: a stretch of his path, or all round a boom.
#[derive(Clone, Copy, Debug)]
struct Hole {
    obj: ObjectRef,
    born: f64,
    /// Its ends (the body's frame, m) and how wide it opens (m).
    a: DVec3,
    b: DVec3,
    wide: f64,
}

/// The state between frames: fixed arrays.
pub struct AeroState {
    fronts: [Option<LooseFront>; LOOSE_FRONTS],
    rings: [Option<LooseRing>; RINGS],
    gusts: [Option<LooseGust>; GUSTS],
    /// Holes in the clouds, the newest being drawn out as he flies (`digging`: when he began it).
    holes: [Option<Hole>; 8],
    digging: Option<usize>,
    /// When a low pass last sent a gust.
    swept: f64,
    trail: Box<[TrailPoint; TRAIL_POINTS - 1]>,
    head: usize,
    count: usize,
    trail_body: Option<ObjectRef>,
    laying: bool,
    alive_until: f64,
    laid_m: f64,
    last_local: DVec3,
    /// How far the air has gone past, in the streaks' boxes (0..1).
    travel: DVec3,
    streaks: f64,
    /// The pull of his turn (g), eased, and the way he went last frame.
    pub load: f64,
    last_dir: DVec3,
    clock: f64,
    /// The last jolt: when, and how hard.
    jolted: (f64, f64),
    cone: f64,
    /// The last boom.
    boomed: f64,
    blur: f64,
    seeds: u32,
}

impl Default for AeroState {
    fn default() -> Self {
        AeroState {
            fronts: [None; LOOSE_FRONTS],
            rings: [None; RINGS],
            gusts: [None; GUSTS],
            holes: [None; 8],
            digging: None,
            swept: f64::NEG_INFINITY,
            trail: Box::new([TrailPoint::default(); TRAIL_POINTS - 1]),
            head: 0,
            count: 0,
            trail_body: None,
            laying: false,
            alive_until: f64::NEG_INFINITY,
            laid_m: 0.0,
            last_local: DVec3::ZERO,
            travel: DVec3::ZERO,
            streaks: 0.0,
            load: 0.0,
            last_dir: DVec3::ZERO,
            clock: 0.0,
            jolted: (f64::NEG_INFINITY, 0.0),
            cone: 0.0,
            boomed: f64::NEG_INFINITY,
            blur: 0.0,
            seeds: 0x51ed_270b,
        }
    }
}

/// The slot to use: a free one, else the oldest.
fn slot_of<T>(pool: &[Option<T>], born: impl Fn(&T) -> f64) -> usize {
    pool.iter().position(Option::is_none).unwrap_or_else(|| (0..pool.len()).min_by(|&a, &b| born(pool[a].as_ref().unwrap()).total_cmp(&born(pool[b].as_ref().unwrap()))).unwrap_or(0))
}

impl AeroState {
    fn seed(&mut self) -> f32 {
        self.seeds = self.seeds.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seeds >> 8) as f32 / (1u32 << 24) as f32
    }

    pub fn front(&mut self, obj: ObjectRef, clock: f64, front: Front) {
        if front.bend > 0.0 {
            let i = slot_of(&self.fronts, |f| f.born);
            self.fronts[i] = Some(LooseFront { obj, born: clock, front, outside: true });
        }
    }

    pub fn ring(&mut self, obj: ObjectRef, clock: f64, ring: Ring) {
        if ring.dense > 0.0 {
            let (i, seed) = (slot_of(&self.rings, |r| r.born), self.seed());
            self.rings[i] = Some(LooseRing { obj, born: clock, ring, seed });
        }
    }

    /// The trees bend as it passes: from `local` at `speed` (m/s), throwing a treetop near it by `push` of its height, half that at
    /// `half_m`; round `way` alone when `reach_cos` is over -1.
    #[allow(clippy::too_many_arguments)]
    fn sweep(&mut self, obj: ObjectRef, clock: f64, local: DVec3, way: DVec3, reach_cos: f64, push: f64, speed: f64, half_m: f64) {
        if push > 0.004 {
            let i = slot_of(&self.gusts, |g| g.born);
            self.gusts[i] = Some(LooseGust { obj, born: clock, local, way, reach_cos, push: push.min(0.75), speed: speed.max(20.0), half_m });
        }
    }

    /// The view springs as a front goes over the lens.
    pub fn jolt(&mut self, clock: f64, hard: f64) {
        if hard > self.jolt_now(clock) {
            self.jolted = (clock, hard);
        }
    }

    fn jolt_now(&self, clock: f64) -> f64 {
        let age = clock - self.jolted.0;
        if age < 0.0 { 0.0 } else { self.jolted.1 * (-age * 9.0).exp() }
    }

    /// He breaks the barrier (or stacks a boost, `more` over 0): at `local`, going `dir` (unit) at `speed` through air that carries
    /// sound at `sound` and shows `show` of its vapour; all in `obj`'s frame.
    #[allow(clippy::too_many_arguments)]
    pub fn boom(&mut self, obj: ObjectRef, local: DVec3, dir: DVec3, speed: f64, sound: f64, show: f64, moisture: f64, clock: f64, more: f64) {
        let size = 1.0 + 0.3 * more;
        self.boomed = clock;
        // The N: a front from his nose and one from his tail, and what they do to the light.
        for (k, (late_m, bend)) in [(0.0, 0.05), (3.4, 0.034)].into_iter().enumerate() {
            let front = Front {
                local: local - dir * (1.2 * k as f64),
                axis: dir,
                reach_cos: -2.0,
                from_m: 1.5 - late_m,
                speed: sound,
                life_s: 1.4,
                bend: bend * show.sqrt() * size,
                thick_m: 0.5,
                bright: 26.0,
            };
            self.front(obj, clock, front);
        }
        // The cloud it shakes out of the air: a bright collar that bursts outward and is left hanging, and a wide thin one round it.
        let wet = show * (0.35 + 0.65 * moisture);
        self.ring(obj, clock, Ring { local: local - dir * 0.6, normal: dir, velocity: dir * speed * 0.985, drag_s: 0.5, radius_m: (0.7, 7.5 * size), grow_s: 0.17, tube_m: (0.55, 2.3 * size), life_s: 2.6, dense: 2.3 * wet, filled: 1.0 });
        self.ring(obj, clock, Ring { local: local - dir * 1.6, normal: dir, velocity: dir * speed * 0.95, drag_s: 0.36, radius_m: (1.2, 19.0 * size), grow_s: 0.3, tube_m: (0.35, 2.9 * size), life_s: 3.4, dense: 0.75 * wet, filled: 0.25 });
        self.jolt(clock, 0.85 * show.sqrt());
        self.sweep(obj, clock, local, dir, -2.0, 0.5 * size * show, sound, 45.0);
        let i = slot_of(&self.holes, |h| h.born);
        self.holes[i] = Some(Hole { obj, born: clock, a: local, b: local, wide: tune::HOLE_BOOM_M * size });
        self.digging = None;
    }

    fn lay_point(&mut self, obj: ObjectRef, local: DVec3, side: DVec3, clock: f64, c: Condensing) {
        if self.trail_body != Some(obj) {
            (self.count, self.trail_body, self.laying, self.alive_until) = (0, Some(obj), false, f64::NEG_INFINITY);
        }
        if c.dense < 0.012 {
            self.laying = false;
            return;
        }
        if self.laying && self.count > 0 {
            let last = &self.trail[self.head];
            let gone = (last.local - local).length();
            let every = c.life_s.max(self.alive_until - clock) / (self.trail.len() - 1) as f64;
            // (Sooner in a turn, or the ribbon's corners show.)
            let bent = last.side.dot(side) < 0.9986 && clock - last.born > 0.4 * every;
            if gone < tune::CONTRAIL_STEP_M || clock - last.born < every && !bent {
                return;
            }
        }
        let cut = self.count > 0 && !self.laying;
        self.laid_m += if self.laying { (local - self.last_local).length() } else { 0.0 };
        self.last_local = local;
        self.head = (self.head + 1) % self.trail.len();
        self.count = (self.count + 1).min(self.trail.len());
        self.trail[self.head] = TrailPoint { local, side, born: clock, life: c.life_s as f32, dense: c.dense as f32, spread: c.spread as f32, along: self.laid_m, cut };
        self.alive_until = self.alive_until.max(clock + c.life_s);
        self.laying = true;
    }

    /// The trail's records, newest first, with his own place first while he's laying it: how many segments to draw. Nothing has condensed
    /// yet in the first `hot_m` m behind him (his own plasma's wake).
    fn trail_records(&self, clock: f64, at: impl Fn(DVec3) -> Vec3, turn: impl Fn(DVec3) -> Vec3, him: Vec3, side: Vec3, hot_m: f64, out: &mut [AeroPointGpu; TRAIL_POINTS]) -> u32 {
        if self.count == 0 || clock >= self.alive_until {
            return 0;
        }
        let width = |behind: f64, age: f64, spread: f64, at: Vec3| {
            let real = tune::CONTRAIL_HALF_M + 0.016 * behind.min(400.0).sqrt() + spread * age / (1.0 + 0.045 * age);
            (real as f32, real as f32 + tune::CONTRAIL_LEAST_RAD as f32 * at.length())
        };
        let mut n = 0;
        let mut behind = 0.0;
        let mut last = him;
        if self.laying {
            let along = self.laid_m + (self.trail[self.head].local.distance(self.last_local));
            let (_, w) = width(0.0, 0.0, 0.0, him);
            out[0] = AeroPointGpu { at: him.extend(w), side: side.extend(tune::CONTRAIL_SPACING_M as f32 * 0.5), look: Vec4::new(0.0, 0.0, (along % 4096.0) as f32, 0.0) };
            n = 1;
        }
        let len = self.trail.len();
        let mut oldest = None;
        for k in 0..self.count {
            let p = self.trail[(self.head + len - k) % len];
            let age = clock - p.born;
            let share = (age / p.life as f64).min(1.0);
            let place = at(p.local);
            behind += (place - last).length() as f64;
            last = place;
            let (real, seen) = width(behind, age, p.spread as f64, place);
            let dense = if share < 1.0 {
                oldest = Some(n);
                // (Far off it's drawn wider than it is, or it would crawl: thinner by about as much.)
                p.dense as f64 * (1.0 - share).powf(0.8) * smooth(0.0, 0.14, share) .max(smooth(1.2, 6.0, behind)) * if hot_m > 1.0 { smooth(0.3 * hot_m, hot_m, behind) } else { 1.0 } * (real / seen).powf(0.6) as f64
            } else {
                0.0
            };
            out[n] = AeroPointGpu {
                at: place.extend(if p.cut { -seen } else { seen }),
                side: turn(p.side).extend(tune::CONTRAIL_SPACING_M as f32 * 0.5 * (1.0 + 0.03 * age as f32)),
                look: Vec4::new(dense as f32, age as f32, (p.along % 4096.0) as f32, share as f32),
            };
            n += 1;
        }
        let Some(oldest) = oldest else { return 0 };
        let n = (oldest + 2).min(n);
        if n == oldest + 1 {
            out[oldest].look.x = 0.0;
        }
        n.saturating_sub(1) as u32
    }
}

impl AeroState {
    /// Something strikes at `local` (`obj`'s frame) hard enough to squeeze the air for `size` m round it: fronts all round. `show`: the
    /// air's. (No ring of vapour: from the ground it was a flat white band across the view.)
    #[allow(clippy::too_many_arguments)]
    pub fn blast(&mut self, obj: ObjectRef, clock: f64, local: DVec3, up: DVec3, size: f64, sound: f64, show: f64) {
        let k = (size / 12.0).clamp(0.15, 3.0).sqrt();
        let front = |late: f64, bend: f64| Front {
            local,
            axis: up,
            reach_cos: -2.0,
            from_m: 0.4 - late,
            speed: sound,
            life_s: 0.25 + 0.5 * k,
            bend: bend * k * show.sqrt(),
            thick_m: 0.3 + 0.35 * k,
            bright: 22.0,
        };
        self.front(obj, clock, front(0.0, 0.055));
        self.front(obj, clock, front(2.5 + 2.0 * k, 0.03));
        self.sweep(obj, clock, local, up, -2.0, 0.42 * k * show.sqrt(), 0.6 * sound, 2.2 * size);
    }

    /// Air thrown ahead along `dir` from `local`: a punch (`hard` under 1), a charged one, a thunderclap (up to 3): a cap of squeezed air
    /// and rings of vapour riding on after it, `reach` m or so.
    #[allow(clippy::too_many_arguments)]
    pub fn gust(&mut self, obj: ObjectRef, clock: f64, local: DVec3, dir: DVec3, hard: f64, reach: f64, sound: f64, show: f64, wet: f64) {
        let speed = sound * (0.3 + 0.7 * smooth(0.3, 1.5, hard));
        let bend = 0.034 * (0.95 + 0.35 * hard) * show.sqrt();
        for (late, share) in [(0.0, 1.0), (0.6 + 0.9 * hard, 0.55)] {
            let front = Front {
                local,
                axis: dir,
                reach_cos: 0.42,
                from_m: 0.15 - late,
                speed,
                life_s: (1.3 * reach / speed).max(0.12),
                bend: bend * share,
                thick_m: 0.10 + 0.22 * hard,
                bright: 45.0,
            };
            self.front(obj, clock, front);
        }
        self.sweep(obj, clock, local, dir, 0.3, 0.3 * hard * show.sqrt(), 0.7 * speed, 0.5 * reach);
        let dense = 0.85 * show * (0.25 + 0.75 * wet);
        // (How fast each goes, how wide, how thick: the slower ones follow.)
        let rings: &[(f64, f64, f64)] = if hard < 0.9 { &[(1.0, 1.0, 1.0)] } else { &[(1.0, 1.0, 1.0), (0.55, 0.62, 0.8), (0.25, 0.4, 0.7)] };
        for &(fast, wide, thick) in rings {
            let ring = Ring {
                local,
                normal: dir,
                velocity: dir * (3.4 * reach * fast),
                drag_s: 0.42,
                radius_m: (0.2 + 0.1 * hard, (0.2 * reach * wide).max(0.9)),
                grow_s: 0.24,
                tube_m: (0.05 + 0.1 * hard, 0.02 * reach + 0.12 + 0.35 * hard * wide),
                life_s: 0.24 + 0.26 * hard,
                dense: dense * thick / (0.6 + 0.4 * hard),
                filled: if hard < 0.9 { 0.5 } else { 0.12 },
            };
            self.ring(obj, clock, ring);
        }
    }
}

/// How big the plasma round him is at this heat, times its plain size.
pub fn plasma_size(heat_k: f64) -> f64 {
    1.0 + 0.55 * smooth(tune::SHELL_FROM_K.1, tune::HEAT_LOOK_K, heat_k) + 0.4 * smooth(tune::HEAT_LOOK_K, 2.4 * tune::HEAT_LOOK_K, heat_k)
}

/// How far behind him most of the fire is, times its size (m): `march_plasma` in hero_aero.wesl, which also thins it out near the lens.
pub const FIRE_TAIL: f64 = 8.5;

/// How far behind him the fire reaches (m), 0 while there's none.
pub fn fire_reach_m(heat_k: f64) -> f64 {
    smooth(tune::SHELL_FROM_K.0, tune::SHELL_FROM_K.1, heat_k) * FIRE_TAIL * plasma_size(heat_k)
}

/// How much of what happens the air here shows, for an impact (whose own squeeze, not his speed, makes it).
pub fn share_at(pressure_pa: f64) -> f64 {
    fx::air_show(0.7 * pressure_pa, pressure_pa)
}

/// How moist a body's air is (0..1): with a sea or clouds it is, else hardly.
pub fn moisture(terrain: Option<&Terrain>) -> f64 {
    terrain.filter(|t| t.atmosphere.is_some()).map_or(0.0, |t| if t.has_ocean { 1.0 } else if !t.clouds.is_empty() || t.cloud_proc.is_some() { 0.7 } else { 0.15 })
}

/// The one record buffer, written in place, and the noise while it's being worked out.
#[derive(Resource)]
pub struct AeroDraws {
    buffer: Handle<ShaderBuffer>,
    records: Box<AeroRecordsGpu>,
    noise: Option<Task<Vec<u8>>>,
}

/// What the passes need from the main world, made on first enable.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct AeroInput {
    cone: bool,
    plasma: bool,
    /// Segments of trail, streaks, which rings.
    segments: u32,
    streaks: u32,
    rings: u32,
    blur: bool,
    bend: bool,
    records: Handle<ShaderBuffer>,
    light: Handle<ShaderBuffer>,
    noise: Handle<Image>,
}

impl AeroInput {
    fn draws(&self) -> bool {
        self.cone || self.plasma || self.segments > 0 || self.streaks > 0 || self.rings != 0
    }

    fn any(&self) -> bool {
        self.draws() || self.blur || self.bend
    }

    fn quiet(&mut self) {
        (self.cone, self.plasma, self.segments, self.streaks, self.rings, self.blur, self.bend) = (false, false, 0, 0, 0, false, false);
    }
}

pub(super) fn build(app: &mut App) {
    app.add_plugins(ExtractResourcePlugin::<AeroInput>::default()).add_systems(Update, (settle_noise.run_if(resource_exists::<AeroDraws>), go_quiet.run_if(resource_exists::<AeroInput>)));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .init_resource::<AeroPass>()
        .add_systems(Render, queue_pipelines.in_set(RenderSystems::PrepareBindGroups).run_if(resource_exists::<AeroInput>))
        .add_systems(
            Core3d,
            aero_passes
                .in_set(Core3dSystems::EarlyPostProcess)
                .after(CloudsPassSet)
                .after(fx::HeroFxSet)
                .before(crate::render_scale::SolidUpscaleSet)
                .run_if(|i: Option<Res<AeroInput>>| i.is_some_and(|i| i.any())),
        );
}

/// First enable: the buffer, and the noise begun on a worker. `light` is his own light's buffer.
pub(super) fn spawn(commands: &mut Commands, buffers: &mut Assets<ShaderBuffer>, light: Handle<ShaderBuffer>) {
    let records = Box::<AeroRecordsGpu>::default();
    let buffer = buffers.add(ShaderBuffer::new(crate::stars::gpu_bytes(&*records), bevy::asset::RenderAssetUsages::default()));
    commands.insert_resource(AeroInput { cone: false, plasma: false, segments: 0, streaks: 0, rings: 0, blur: false, bend: false, records: buffer.clone(), light, noise: Handle::default() });
    commands.insert_resource(AeroDraws { buffer, records, noise: Some(AsyncComputeTaskPool::get().spawn(async { noise3::texels() })) });
}

fn settle_noise(mut draws: ResMut<AeroDraws>, input: Option<ResMut<AeroInput>>, dust: Option<ResMut<fx::FxInput>>, mut images: ResMut<Assets<Image>>) {
    let (Some(task), Some(mut input)) = (draws.noise.as_mut(), input) else { return };
    if let Some(texels) = block_on(poll_once(task)) {
        input.noise = images.add(noise3::image(texels));
        if let Some(mut dust) = dust {
            dust.noise = input.noise.clone();
        }
        draws.noise = None;
    }
}

/// The mod turned off: nothing of the air draws.
fn go_quiet(control: Res<ModControl>, mut input: ResMut<AeroInput>) {
    if !control.hero && input.any() {
        input.quiet();
    }
}

/// This frame's air, from the camera as the frame draws it.
#[allow(clippy::too_many_arguments)]
pub(super) fn update_aero(
    cam: Res<FlyCamera>,
    mut hero: ResMut<Hero>,
    draws: Res<HeroDraws>,
    mut aero: ResMut<AeroDraws>,
    mut input: ResMut<AeroInput>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    bodies: Query<(&SystemBody, Option<&Terrain>)>,
    views: Query<&CloudView, With<MainCamera>>,
    (mut table, mut cloud_holes): (ResMut<PitTable>, ResMut<CloudHoles>),
) {
    let hero = &mut *hero;
    let r = &mut *aero.records;
    let clock = hero.clock;
    let st = &mut hero.aero;
    let dt = (clock - st.clock).clamp(0.0, 0.1);
    st.clock = clock;
    let ease = |from: f64, to: f64, tau: f64| from + (to - from) * (1.0 - (-dt / tau).exp());
    let pos = hero.world.0;
    let him = pos.delta_m(cam.pos).as_vec3();
    let dir = hero.air_dir;
    let flow = hero.flow;
    let heat = hero.fx.gas_k();
    let near = nearest(&bodies, pos);
    let wet = moisture(near.and_then(|(_, t)| t));
    let show = if flow.in_air() { fx::air_show(flow.q, flow.air.pressure_pa) } else { 0.0 };
    let up = near.map_or(cam.rot * DVec3::Y, |(b, _)| pos.delta_m(b.pos).normalize_or(DVec3::Y));

    // How hard he turns: the pull of it (g).
    if dt > 1e-4 {
        let turned = dir.angle_between(st.last_dir.normalize_or(dir)).min(1.0) / dt;
        st.load = ease(st.load, (turned * flow.speed / 9.81).min(60.0), 0.18);
    }
    st.last_dir = dir;

    r.him = him.extend((clock % 1000.0) as f32);
    r.along = dir.as_vec3().extend(flow.speed as f32);
    r.up = up.as_vec3().extend(hero.readout.height.unwrap_or(1e9) as f32);
    r.sun = draws.sun_dir().extend(0.0);
    let parts = draws.parts();
    r.body = Vec4::new(if draws.ready() { parts.count as f32 } else { 0.0 }, 0.0, 0.0, 0.0);
    r.parts = parts.points;
    if let Ok(v) = views.single() {
        let quarter = if crate::volumetric_clouds::quarter_on() { 2.0 } else { 1.0 };
        let (far, near) = (v.params.w.max(1.0), v.lod.w.max(1.0));
        r.cloud_px = Vec4::new(far, far * quarter, near, near * quarter);
    }
    r.air = Vec4::new(show as f32, wet as f32, 1.0, (std::f64::consts::TAU * (4096.0 / (8.6 * tune::CONTRAIL_SPACING_M)).round() / 4096.0) as f32);

    // The vapour round him: it flickers, as the air he meets isn't even.
    let flying = !hero.state.on_foot() || super::hero::feet_fast_of(hero.state, hero.coast);
    let (dense, angle, back) = if flying { vapour_cone(flow.mach, st.load, wet, show) } else { (0.0, 1.0, 1.5) };
    // (Thick for a moment as he breaks through, then as thin as steady flight makes it.)
    let burst = (-(clock - st.boomed).max(0.0) / tune::VAPOUR_BURST_S).exp();
    // (On his feet only the moment itself: after it the ground's dust is what trails him, and white rags in it were only clutter.)
    let dense = dense * if hero.state.on_foot() { tune::VAPOUR_ON_FOOT * burst } else { tune::VAPOUR_STEADY + (1.0 - tune::VAPOUR_STEADY) * burst };
    st.cone = ease(st.cone, dense, if dense > st.cone { 0.05 } else { 0.16 });
    let flicker = 0.82 + 0.12 * (clock * 23.0).sin() * (clock * 13.7).sin() + 0.12 * (clock * 5.3).sin();
    r.cone = Vec4::new((st.cone * flicker * tune::VAPOUR_DENSE) as f32, angle as f32, back as f32, flow.mach as f32);

    // The plasma: the shell's old rule for how bright (`fx::shell_at`), marched now.
    let bright = fx::shell_at(heat);
    let look_t = heat.min(tune::HEAT_LOOK_K);
    let size = plasma_size(heat);
    let light = |t: f64, white: f32| fx::heat_colour(t).lerp(Vec3::ONE, white) * bright as f32;
    // (The gas's own colour is near white already at re-entry: taken cooler, so it reads as fire by day.)
    r.plasma = light((look_t * 0.75).clamp(2200.0, 6500.0), 0.5 * tune::SHELL_WHITE as f32).extend(bright as f32);
    r.plasma_tail = (light((look_t * 0.3).clamp(1300.0, 2300.0), 0.0) * 0.75).extend(size as f32);

    // The streaks: the air's own specks, going past no faster than the eye can follow.
    let in_flight = if flying { 1.0 } else { 0.0 };
    let want = in_flight * smooth(tune::STREAK_MS.0, tune::STREAK_MS.1, flow.speed) * smooth(1.0, 4.0, flow.air.pressure_pa.max(1.0).log10()) * (1.0 - 0.8 * smooth(2500.0, 5000.0, heat));
    st.streaks = ease(st.streaks, want, 0.25);
    let seen = flow.speed.min(tune::STREAK_SEEN_MS);
    st.travel = (st.travel - dir * (seen * dt / tune::STREAK_BOX_M)).map(|v| v.rem_euclid(1.0));
    let long = (flow.speed * tune::SHUTTER_S * 1.6).clamp(0.3, tune::STREAK_LONG_M);
    r.streaks = st.travel.as_vec3().extend((st.streaks * tune::STREAK_STRENGTH) as f32);
    r.streak_look = Vec4::new(tune::STREAK_BOX_M as f32, long as f32, tune::STREAK_HALF_M as f32, tune::STREAKS as f32);

    // The smear: how far the camera goes past the ground while the shutter is open.
    let moving = smooth(tune::BLUR_MS.0, tune::BLUR_MS.1, flow.speed) * if near.is_some() { 1.0 } else { 0.0 };
    st.blur = ease(st.blur, moving, 0.12);
    r.blur = (dir * (flow.speed * tune::SHUTTER_S * st.blur)).as_vec3().extend(tune::BLUR_MOST as f32);

    // The fronts set loose: placed, faded, and felt as they go over the lens.
    r.fronts = [AeroFrontGpu::default(); FRONTS];
    let mut bends = false;
    let mut jolt = 0.0f64;
    for (i, slot) in st.fronts.iter_mut().enumerate() {
        let Some(f) = slot else { continue };
        let age = clock - f.born;
        let Some((b, _)) = bodies.iter().find(|(b, _)| b.obj == f.obj).filter(|_| age < f.front.life_s) else {
            *slot = None;
            continue;
        };
        let radius = f.front.from_m + f.front.speed * age;
        let at = b.pos.offset_m(b.orient * f.front.local).delta_m(cam.pos);
        let axis = (b.orient * f.front.axis).as_vec3();
        let outside = at.length() > radius.max(0.0);
        let k = age / f.front.life_s;
        if f.outside && !outside && radius > 0.0 {
            let faced = f.front.reach_cos < -1.0 || (-at).normalize_or_zero().dot(axis.as_dvec3()) > f.front.reach_cos - 0.15;
            if faced {
                jolt = jolt.max((f.front.bend * 14.0 * (1.0 - k)).min(1.0) / (1.0 + radius / 60.0));
            }
        }
        f.outside = outside;
        if radius <= 0.1 {
            continue;
        }
        bends = true;
        let kind = if f.front.reach_cos < -1.0 { FrontKind::Sphere } else { FrontKind::Cap };
        r.fronts[i] = AeroFrontGpu {
            at: at.as_vec3().extend(radius as f32),
            axis: axis.extend(kind as u32 as f32),
            look: Vec4::new((f.front.bend * (1.0 - k).powf(1.4)) as f32, (f.front.thick_m + 0.012 * radius) as f32, f.front.reach_cos as f32, f.front.bright as f32),
        };
    }
    if jolt > 0.0 {
        st.jolt(clock, jolt);
    }
    // The cones he drags past the barrier: from his hands, his chest and his feet.
    let trans = smooth(1.0, 1.06, flow.mach) * show;
    if trans > 0.01 && flying {
        let mu = (1.0 / flow.mach.max(1.02)).asin();
        for (k, (ahead, bend)) in [(1.25, 0.020), (0.35, 0.012), (-1.05, 0.016)].into_iter().enumerate() {
            bends = true;
            r.fronts[LOOSE_FRONTS + k] = AeroFrontGpu {
                at: (him + dir.as_vec3() * ahead).extend(60.0),
                axis: dir.as_vec3().extend(FrontKind::Cone as u32 as f32),
                look: Vec4::new((bend * trans) as f32, 0.10, mu.cos() as f32, 180.0),
            };
        }
    }
    let (at, hard) = st.jolted;
    let since = (clock - at).max(0.0);
    let spring = hard * (-since * 9.0).exp() * (since * 46.0).cos();
    let shimmer = (0.35 * trans + 0.9 * smooth(1500.0, 5000.0, heat)).min(1.0);
    r.jolt = Vec4::new(if hard * (-since * 9.0).exp() > 0.004 { spring as f32 } else { 0.0 }, (1.2 * hard * (-since * 7.0).exp()) as f32, burst as f32, shimmer as f32);
    bends |= r.jolt.x != 0.0 || shimmer > 0.01;

    // The rings of vapour, dragged to a stop.
    let mut ring_bits = 0u32;
    for (i, slot) in st.rings.iter_mut().enumerate() {
        let Some(g) = slot else { continue };
        let age = clock - g.born;
        let Some((b, _)) = bodies.iter().find(|(b, _)| b.obj == g.obj).filter(|_| age < g.ring.life_s) else {
            *slot = None;
            continue;
        };
        let q = &mut g.ring;
        // (Not in the frame it's made: he has already moved in it, and it would start a step ahead of him.)
        if age > 0.0 {
            q.local += q.velocity * dt;
            q.velocity *= (-dt / q.drag_s).exp();
        }
        let grown = 1.0 - (-age / q.grow_s).exp();
        // (It creeps on outward after the burst.)
        let radius = q.radius_m.0 + (q.radius_m.1 - q.radius_m.0) * (grown + 0.12 * age);
        let tube = q.tube_m.0 + (q.tube_m.1 - q.tube_m.0) * (0.55 * grown + 0.45 * (age / q.life_s).sqrt());
        let share = age / q.life_s;
        // The same water in a bigger ring is thinner.
        let thinned = (q.tube_m.0.max(0.5) / tube).powf(0.55);
        let dense = q.dense * thinned * (1.0 - share).powf(1.3) * smooth(0.0, 0.025, age);
        r.rings[i] = AeroRingGpu {
            at: b.pos.offset_m(b.orient * q.local).delta_m(cam.pos).as_vec3().extend(radius as f32),
            normal: (b.orient * q.normal).as_vec3().extend(tube as f32),
            look: Vec4::new(dense as f32, share as f32, g.seed, (q.filled * (-age / 0.16).exp()) as f32),
        };
        if dense > 0.003 {
            ring_bits |= 1 << i;
        }
    }

    // The clouds part where he goes fast: a tunnel along his path, drawn out as he flies.
    if let Some((b, _)) = near.filter(|(_, t)| t.is_some_and(|t| !t.clouds.is_empty() || t.cloud_proc.is_some())) {
        let local = b.orient.inverse() * pos.delta_m(b.pos);
        let fast = smooth(120.0, 500.0, flow.speed) * smooth(1.8, 3.2, flow.air.pressure_pa.max(1.0).log10());
        let high = hero.readout.height.is_some_and(|h| h > 250.0);
        let going = st.digging.and_then(|i| st.holes[i]).filter(|h| h.obj == b.obj && clock - h.born < 2.6 && (h.b - h.a).normalize_or(local - h.b).dot((local - h.b).normalize_or_zero()) > 0.97);
        if fast < 0.05 || !high {
            st.digging = None;
        } else if let (Some(i), Some(h)) = (st.digging, going) {
            st.holes[i] = Some(Hole { b: local, wide: h.wide.max(tune::HOLE_M * fast), ..h });
        } else {
            let i = slot_of(&st.holes, |h| h.born);
            st.holes[i] = Some(Hole { obj: b.obj, born: clock, a: local, b: local, wide: tune::HOLE_M * fast });
            st.digging = Some(i);
        }
    }
    // They close whether or not he's still there; on another cloudy body, that one's alone.
    let cloudy = near.filter(|(_, t)| t.is_some_and(|t| !t.clouds.is_empty() || t.cloud_proc.is_some())).map(|(b, _)| b.obj);
    let of = cloudy.or(cloud_holes.0);
    let shape = of.and_then(|o| bodies.iter().find(|(b, _)| b.obj == o)).map(|(b, _)| b.shape);
    let mut list = [Vec4::ZERO; 16];
    let mut n = 0;
    for slot in &mut st.holes {
        let Some(h) = slot else { continue };
        let age = clock - h.born;
        let Some(shape) = shape.filter(|_| Some(h.obj) == of && age <= tune::HOLE_LIFE_S) else {
            *slot = None;
            continue;
        };
        let radius = h.wide * (0.3 + 0.7 * (1.0 - (-age / 1.3).exp()) + 0.012 * age);
        let open = 1.0 - smooth(0.45 * tune::HOLE_LIFE_S, tune::HOLE_LIFE_S, age);
        list[2 * n] = (h.a / shape).as_vec3().extend(radius as f32);
        list[2 * n + 1] = (h.b / shape).as_vec3().extend(open as f32);
        n += 1;
    }
    if n > 0 || cloud_holes.0.is_some() {
        *cloud_holes = CloudHoles(of.filter(|_| n > 0), list);
    }

    // A low pass sweeps what it goes over: a gust every so often, by the push of the air he drives and how near the ground is.
    if let (Some((b, _)), Some(h)) = (near, hero.readout.height) {
        let low = 1.0 - smooth(15.0, 140.0, h);
        let push = 0.5 * smooth(2.6, 5.0, flow.log_q()) * low * show.sqrt();
        if push > 0.02 && clock - st.swept > 0.14 {
            st.swept = clock;
            let local = b.orient.inverse() * pos.delta_m(b.pos);
            st.sweep(b.obj, clock, local, DVec3::Y, -2.0, push, flow.air.sound_speed.min(260.0), 14.0 + 0.5 * h);
        }
    }
    let mut gusts = [GustGpu::default(); GUSTS];
    let mut n = 0;
    for slot in &mut st.gusts {
        let Some(g) = slot else { continue };
        let age = clock - g.born;
        let Some((b, _)) = bodies.iter().find(|(b, _)| b.obj == g.obj).filter(|_| age < 5.0) else {
            *slot = None;
            continue;
        };
        let turn = |v: DVec3| (b.orient * v).as_vec3();
        gusts[n] = GustGpu {
            at: b.pos.offset_m(b.orient * g.local).delta_m(cam.pos).as_vec3().extend((g.speed * age) as f32),
            way: turn(g.way).extend(g.reach_cos as f32),
            look: Vec4::new(g.push as f32, g.speed as f32, g.half_m as f32, 0.0),
        };
        n += 1;
    }
    if n > 0 || table.now.head.y > 0.0 {
        table.now.gusts = gusts;
        table.now.head.y = n as f32;
    }

    // The contrail.
    // (On foot nothing lifts him, so nothing rolls up behind him: his feet's dust is his trail.)
    let made = if flying && !hero.state.on_foot() && flow.speed > 30.0 { condensing(flow.mach, st.load, flow.air.temperature_k, wet, show, heat) } else { Condensing::default() };
    let side = hero.rot * DVec3::X;
    if let Some((b, _)) = near {
        let inv = b.orient.inverse();
        st.lay_point(b.obj, inv * pos.delta_m(b.pos), inv * side, clock, made);
    }
    let mut segments = 0;
    if let Some((b, _)) = st.trail_body.and_then(|o| bodies.iter().find(|(b, _)| b.obj == o)) {
        segments = st.trail_records(clock, |l| b.pos.offset_m(b.orient * l).delta_m(cam.pos).as_vec3(), |s| (b.orient * s).as_vec3(), him, side.as_vec3(), 0.1 * flow.speed * smooth(2200.0, 3600.0, heat), &mut r.trail);
    }

    let ready = draws.ready();
    let now = AeroInput {
        cone: ready && r.cone.x > 0.004,
        plasma: ready && bright > 0.0,
        segments: if ready { segments } else { 0 },
        streaks: if ready && r.streaks.w > 0.003 { tune::STREAKS } else { 0 },
        rings: if ready { ring_bits } else { 0 },
        blur: ready && r.blur.truncate().length() > 0.05,
        bend: ready && bends,
        ..input.clone()
    };
    let same = |a: &AeroInput, b: &AeroInput| (a.cone, a.plasma, a.segments, a.streaks, a.rings, a.blur, a.bend) == (b.cone, b.plasma, b.segments, b.streaks, b.rings, b.blur, b.bend);
    if !same(&now, &input) {
        *input = now;
    }
    if input.any() {
        crate::stars::write_in_place(&mut buffers, &aero.buffer, &*aero.records);
    }
}

/// The body the air's effects are kept in: the nearest by its surface, of any kind but a star's.
fn nearest<'a>(bodies: &'a Query<(&SystemBody, Option<&Terrain>)>, pos: UPos) -> Option<(&'a SystemBody, Option<&'a Terrain>)> {
    let height = |x: &SystemBody| x.from_shape(x.orient.inverse() * pos.delta_m(x.pos)).length() - x.radius_m;
    bodies.iter().filter(|(b, _)| !b.star && !b.gone && b.radius_m > 0.0).min_by(|(a, _), (b, _)| height(a).total_cmp(&height(b)))
}

// ---- The passes ------------------------------------------------------------------------------------------------------------------------

/// The pipelines, each [no MSAA, MSAA].
#[derive(Resource, Default)]
struct AeroPass {
    layouts: Option<[[BindGroupLayoutDescriptor; 2]; 2]>,
    air: [Option<CachedRenderPipelineId>; 2],
    blur: [Option<CachedRenderPipelineId>; 2],
    bend: [Option<CachedRenderPipelineId>; 2],
    /// Clamping, for the scene's copy.
    sampler: Option<Sampler>,
}

fn queue_pipelines(mut pass: ResMut<AeroPass>, cache: Res<PipelineCache>, assets: Res<AssetServer>, device: Res<bevy::render::renderer::RenderDevice>) {
    if pass.layouts.is_some() {
        return;
    }
    pass.sampler = Some(device.create_sampler(&SamplerDescriptor { label: Some("hero_aero_scene"), mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, ..default() }));
    let float = |filterable: bool| TextureSampleType::Float { filterable };
    let depth = |msaa: bool| if msaa { texture_depth_2d_multisampled() } else { texture_depth_2d() };
    let air_layouts = [false, true].map(|msaa| {
        BindGroupLayoutDescriptor::new(
            "hero_aero",
            &BindGroupLayoutEntries::with_indices(
                ShaderStages::VERTEX_FRAGMENT,
                (
                    (0, uniform_buffer::<ViewUniform>(true)),
                    (1, storage_buffer_read_only_sized(false, None)),
                    (2, storage_buffer_read_only_sized(false, None)),
                    (3, depth(msaa)),
                    (4, texture_2d(float(false))),
                    (5, texture_2d(float(false))),
                    (6, texture_2d(float(false))),
                    (7, texture_2d(float(false))),
                    (8, texture_3d(float(true))),
                    (9, sampler(SamplerBindingType::Filtering)),
                ),
            ),
        )
    });
    let scene_layouts = [false, true].map(|msaa| {
        BindGroupLayoutDescriptor::new(
            "hero_refract",
            &BindGroupLayoutEntries::with_indices(
                ShaderStages::VERTEX_FRAGMENT,
                (
                    (0, uniform_buffer::<ViewUniform>(true)),
                    (1, storage_buffer_read_only_sized(false, None)),
                    (3, depth(msaa)),
                    (4, texture_2d(float(false))),
                    (5, texture_2d(float(false))),
                    (8, texture_3d(float(true))),
                    (9, sampler(SamplerBindingType::Filtering)),
                    (10, texture_2d(float(true))),
                    (11, sampler(SamplerBindingType::Filtering)),
                ),
            ),
        )
    });
    let over = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::OneMinusSrcAlpha, operation: BlendOperation::Add };
    let keep = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
    for (i, def) in ["NO_MSAA", "MSAA"].into_iter().enumerate() {
        let pipeline = |label: &'static str, file: &'static str, fragment: &'static str, layout: &BindGroupLayoutDescriptor, blend: Option<BlendState>| {
            let shader: Handle<Shader> = assets.load(file);
            RenderPipelineDescriptor {
                label: Some(label.into()),
                layout: vec![layout.clone()],
                vertex: VertexState { shader: shader.clone(), shader_defs: vec![def.into()], entry_point: Some("vertex".into()), ..default() },
                fragment: Some(FragmentState {
                    shader,
                    shader_defs: vec![def.into()],
                    entry_point: Some(fragment.into()),
                    targets: vec![Some(ColorTargetState { format: HDR_FORMAT, blend, write_mask: ColorWrites::ALL })],
                    ..default()
                }),
                primitive: PrimitiveState { topology: PrimitiveTopology::TriangleList, cull_mode: None, ..default() },
                ..default()
            }
        };
        pass.air[i] = Some(cache.queue_render_pipeline(pipeline("hero_aero", "shaders/hero_aero.wesl", "fragment", &air_layouts[i], Some(BlendState { color: over, alpha: keep }))));
        pass.blur[i] = Some(cache.queue_render_pipeline(pipeline("hero_blur", "shaders/hero_refract.wesl", "blur", &scene_layouts[i], None)));
        pass.bend[i] = Some(cache.queue_render_pipeline(pipeline("hero_bend", "shaders/hero_refract.wesl", "bend", &scene_layouts[i], None)));
    }
    pass.layouts = Some([air_layouts, scene_layouts]);
}

/// The scene's copy the two full-screen passes read: one texture, as big as the solids' corner.
#[derive(Default)]
struct SceneCopy(Option<(UVec2, Texture, TextureView)>);

impl SceneCopy {
    fn view(&mut self, device: &bevy::render::renderer::RenderDevice, size: UVec2) -> (&Texture, &TextureView) {
        if self.0.as_ref().is_none_or(|c| c.0 != size) {
            let texture = device.create_texture(&TextureDescriptor {
                label: Some("hero_aero_scene"),
                size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: HDR_FORMAT,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&TextureViewDescriptor::default());
            self.0 = Some((size, texture, view));
        }
        let c = self.0.as_ref().expect("just made");
        (&c.1, &c.2)
    }
}

/// The smear, the air, the bending, in that order, into the solids' corner of the main texture.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn aero_passes(
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, &bevy::render::camera::ExtractedCamera, &ViewUniformOffset, &Msaa, Option<&MainPassResolutionOverride>, Option<&CloudTextures>), With<CloudView>>,
    pass: Res<AeroPass>,
    input: Res<AeroInput>,
    cache: Res<PipelineCache>,
    uniforms: Res<ViewUniforms>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    images: Res<RenderAssets<GpuImage>>,
    fallback: Res<FallbackImage>,
    (history, near_history, frame): (Res<CloudHistory>, Res<NearHistory>, Res<bevy::diagnostic::FrameCount>),
    mut copy: Local<SceneCopy>,
    mut ctx: RenderContext,
) {
    let (target, depth, camera, offset, msaa, low, clouds) = view.into_inner();
    let m = (msaa.samples() > 1) as usize;
    let (Some([air_layouts, scene_layouts]), Some(view_binding), Some(clamp)) = (pass.layouts.as_ref(), uniforms.uniforms.binding(), pass.sampler.as_ref()) else { return };
    let (Some(records), Some(light), Some(noise)) = (buffers.get(&input.records), buffers.get(&input.light), images.get(&input.noise)) else { return };
    let Some(solid) = low.map(|l| l.0).or(camera.physical_viewport_size).filter(|s| s.x > 0 && s.y > 0) else { return };
    if target.main_texture_format() != HDR_FORMAT {
        return;
    }
    let ready = |id: &[Option<CachedRenderPipelineId>; 2]| id[m].and_then(|id| cache.get_render_pipeline(id));
    let device = ctx.render_device().clone();
    let depth_view = depth.texture().create_view(&TextureViewDescriptor { aspect: TextureAspect::DepthOnly, ..default() });
    let none = &fallback.d2.texture_view;
    let [far, near] = clouds.map_or([None, None], |t| t.drawn(&history, &near_history, frame.0));
    let (far, near) = (far.unwrap_or((none, none)), near.unwrap_or((none, none)));
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    use bevy::render::diagnostic::RecordDiagnostics;

    let mut full = |ctx: &mut RenderContext, pipeline: &RenderPipeline, name: &'static str| {
        let (texture, copied) = copy.view(&device, solid);
        let span = diagnostics.time_span(ctx.command_encoder(), name);
        ctx.command_encoder().copy_texture_to_texture(target.main_texture().as_image_copy(), texture.as_image_copy(), Extent3d { width: solid.x, height: solid.y, depth_or_array_layers: 1 });
        let group = device.create_bind_group(
            "hero_refract",
            &cache.get_bind_group_layout(&scene_layouts[m]),
            &BindGroupEntries::with_indices((
                (0, view_binding.clone()),
                (1, records.buffer.as_entire_binding()),
                (3, &depth_view),
                (4, far.0),
                (5, far.1),
                (8, &noise.texture_view),
                (9, &noise.sampler),
                (10, copied),
                (11, clamp),
            )),
        );
        draw(ctx, target, solid, name, |p| {
            p.set_pipeline(pipeline);
            p.set_bind_group(0, &group, &[offset.offset]);
            p.draw(0..3, 0..1);
        });
        span.end(ctx.command_encoder());
    };

    if let Some(pipeline) = ready(&pass.blur).filter(|_| input.blur) {
        full(&mut ctx, pipeline, "hero_blur");
    }
    if let Some(pipeline) = ready(&pass.air).filter(|_| input.draws()) {
        let group = device.create_bind_group(
            "hero_aero",
            &cache.get_bind_group_layout(&air_layouts[m]),
            &BindGroupEntries::with_indices((
                (0, view_binding.clone()),
                (1, records.buffer.as_entire_binding()),
                (2, light.buffer.as_entire_binding()),
                (3, &depth_view),
                (4, far.0),
                (5, far.1),
                (6, near.0),
                (7, near.1),
                (8, &noise.texture_view),
                (9, &noise.sampler),
            )),
        );
        let span = diagnostics.time_span(ctx.command_encoder(), "hero_aero");
        draw(&mut ctx, target, solid, "hero_aero", |p| {
            p.set_pipeline(pipeline);
            p.set_bind_group(0, &group, &[offset.offset]);
            // The farthest first: the trail behind, the rings, then what's round him.
            if input.segments > 0 {
                p.draw(0..6 * input.segments, AERO_TRAIL..AERO_TRAIL + 1);
            }
            for i in (0..RINGS as u32).filter(|i| input.rings & (1 << i) != 0) {
                p.draw(0..6, AERO_RING + i..AERO_RING + i + 1);
            }
            if input.cone {
                p.draw(0..6, AERO_CONE..AERO_CONE + 1);
            }
            if input.plasma {
                p.draw(0..6, AERO_PLASMA..AERO_PLASMA + 1);
            }
            if input.streaks > 0 {
                p.draw(0..6 * input.streaks, AERO_STREAKS..AERO_STREAKS + 1);
            }
        });
        span.end(ctx.command_encoder());
    }
    if let Some(pipeline) = ready(&pass.bend).filter(|_| input.bend) {
        full(&mut ctx, pipeline, "hero_bend");
    }
}

/// One pass over the solids' corner of the main texture, what's there kept.
fn draw(ctx: &mut RenderContext, target: &ViewTarget, solid: UVec2, label: &'static str, what: impl FnOnce(&mut wgpu::RenderPass)) {
    let scene = RenderPassColorAttachment { view: target.main_texture_view(), depth_slice: None, resolve_target: None, ops: Operations { load: LoadOp::Load, store: StoreOp::Store } };
    let mut p = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor { label: Some(label), color_attachments: &[Some(scene)], depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None });
    p.set_viewport(0.0, 0.0, solid.x as f32, solid.y as f32, 0.0, 1.0);
    what(&mut p);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_air_records_match_the_shaders() {
        use crate::shader_text::{assert_same_record, const_value, shader, source};
        let (rust, wgsl) = (source("viltrumite/aero.rs"), shader("hero_aero_common.wesl"));
        let consts = [("PARTS", PARTS), ("RINGS", RINGS), ("TRAIL_POINTS", TRAIL_POINTS), ("FRONTS", FRONTS)];
        let structs = [("AeroFrontGpu", "AeroFront"), ("AeroRingGpu", "AeroRing"), ("AeroPointGpu", "AeroPoint")];
        for (r, w) in structs.iter().chain(&[("AeroRecordsGpu", "AeroRecords")]) {
            assert_same_record(&rust, r, &wgsl, w, &consts, &structs);
        }
        for (name, value) in [("FRONTS", FRONTS as u32), ("RINGS", RINGS as u32), ("TRAIL_POINTS", TRAIL_POINTS as u32), ("FRONT_SPHERE", FrontKind::Sphere as u32), ("FRONT_CONE", FrontKind::Cone as u32), ("FRONT_CAP", FrontKind::Cap as u32)] {
            assert_eq!(const_value(&wgsl, name), value.to_string(), "{name}");
        }
        let air = shader("hero_aero.wesl");
        for (name, value) in [("AERO_CONE", AERO_CONE), ("AERO_PLASMA", AERO_PLASMA), ("AERO_TRAIL", AERO_TRAIL), ("AERO_STREAKS", AERO_STREAKS), ("AERO_RING", AERO_RING)] {
            assert_eq!(const_value(&air, name), value.to_string(), "{name}");
        }
        assert!(air.contains(&format!("min(i + 1u, {}u)", TRAIL_POINTS - 1)));
    }

    #[test]
    fn vapour_comes_where_the_air_makes_it() {
        // Nothing slow, nothing without air, all of it about Mach 1, thin again well past it.
        assert_eq!(vapour_cone(0.5, 0.0, 1.0, 1.0).0, 0.0);
        assert_eq!(vapour_cone(1.02, 0.0, 1.0, 0.0).0, 0.0);
        assert!(vapour_cone(1.02, 0.0, 1.0, 1.0).0 > 0.95);
        assert!(vapour_cone(3.0, 0.0, 1.0, 1.0).0 < 0.05);
        // A dry world makes less, a hard turn under the barrier some.
        assert!(vapour_cone(1.02, 0.0, 0.15, 1.0).0 < 0.5);
        assert!(vapour_cone(0.7, 15.0, 1.0, 1.0).0 > 0.3);
        // A flat disc at the barrier, tighter past it.
        assert!(vapour_cone(1.0, 0.0, 1.0, 1.0).1 > vapour_cone(1.5, 0.0, 1.0, 1.0).1);
    }

    #[test]
    fn a_trail_stays_only_in_cold_air() {
        let low = condensing(0.7, 1.0, 288.0, 1.0, 1.0, 0.0);
        let turn = condensing(0.7, 15.0, 288.0, 1.0, 1.0, 0.0);
        let high = condensing(0.7, 1.0, 220.0, 1.0, 1.0, 0.0);
        assert!(low.life_s < 2.0 && low.dense > 0.1 && low.dense < 0.6, "{low:?}");
        assert!(turn.dense > low.dense && turn.life_s > low.life_s, "{turn:?}");
        assert!(high.life_s > 15.0 && high.dense > 0.8, "{high:?}");
        assert_eq!(condensing(2.0, 0.0, 220.0, 1.0, 0.0, 0.0).dense, 0.0, "no air");
        assert_eq!(condensing(0.05, 0.0, 288.0, 1.0, 1.0, 0.0).dense, 0.0, "standing about");
    }

    /// Flying straight on at `ms` for `secs`: the ring of points holds the whole life at any frame rate, evenly spaced, and dies.
    #[test]
    fn the_trail_holds_its_life_at_any_frame_rate() {
        for (hz, life_s) in [(60.0, 2.0), (165.0, 26.0), (240.0, 26.0)] {
            let mut s = AeroState::default();
            let c = Condensing { dense: 1.0, life_s, spread: 0.3 };
            let mut end = 0.0;
            for i in 0..(2.0 * life_s * hz) as usize {
                end = i as f64 / hz;
                s.lay_point(ObjectRef::Body(0), DVec3::X * 700.0 * end, DVec3::Z, end, c);
            }
            let oldest = (0..s.count).map(|k| s.trail[(s.head + s.trail.len() - k) % s.trail.len()].born).fold(f64::INFINITY, f64::min);
            assert!(end - oldest >= 0.98 * life_s, "{hz} Hz: {} s of {life_s}", end - oldest);
            let mut out = Box::new([AeroPointGpu::default(); TRAIL_POINTS]);
            let records = |clock: f64, out: &mut [AeroPointGpu; TRAIL_POINTS]| s.trail_records(clock, |l| l.as_vec3(), |v| v.as_vec3(), Vec3::X * (700.0 * end) as f32, Vec3::Z, 0.0, out);
            let n = records(end, &mut out);
            assert!(n as usize <= TRAIL_POINTS - 1 && n > 60, "{n}");
            assert_eq!(out[n as usize].look.x, 0.0, "its end is gone, not cut");
            assert_eq!(records(end + life_s + 0.1, &mut out), 0);
        }
    }

    #[test]
    fn a_boom_fills_no_more_than_the_pools_hold() {
        let mut s = AeroState::default();
        for i in 0..20 {
            s.boom(ObjectRef::Body(0), DVec3::X, DVec3::Y, 400.0, 340.0, 1.0, 1.0, i as f64, 1.0);
        }
        assert!(s.fronts.iter().all(Option::is_some) && s.rings.iter().all(Option::is_some));
        // The newest is among them; in vacuum a boom leaves nothing.
        assert!(s.fronts.iter().flatten().any(|f| f.born == 19.0));
        let mut s = AeroState::default();
        s.boom(ObjectRef::Body(0), DVec3::X, DVec3::Y, 400.0, 340.0, 0.0, 1.0, 0.0, 0.0);
        assert!(s.fronts.iter().all(Option::is_none) && s.rings.iter().all(Option::is_none));
    }
}
