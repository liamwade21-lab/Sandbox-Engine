//! The ground under him (spec F6): one height for walking, the feet and the shadow, its normal, walking on it, and where
//! his drawn feet go.
//!
//! His capsule's middle is `Scene::stand_m` over `support_height`, followed exactly as he walks. What's drawn goes by
//! [`drawn_lift`]: the clip's own soles on that height (`Clip::ground_z`), a finer node's change eased out (`Hero.ease`), and
//! the root dropped to the lower foot's ground. Two-bone IK later goes in [`post_pose`], after the pose and before the
//! palette; it's the one place that knows both.

use bevy::math::{Affine3A, DVec3, Mat3A, Vec3, Vec3A};
use se_core::catalog::ObjectRef;
use se_core::hero_asset::{ClipSet, HeroModel};

use crate::ship::BodyInfo;
use crate::volumetric_clouds::giant_floor_m;

use super::Hero;
use super::frames::{Frame, Ground, Scene, find};
use super::solid::{Contact, SlideOpts, Solids};
use super::tune;

mod snow;
pub(super) use snow::SnowGait;

/// What he'd come down on at a point of the body's frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Footing {
    /// He can stand on it.
    Land,
    /// The sea's surface: he never goes under, and hovers.
    Sea,
    /// A gas giant, a star, a black hole, a model body: a stop, nothing to stand on.
    Nothing,
}

/// The height he and the camera stop at (F6's one `support_height`), at a point of the body's frame. Flight uses
/// the active sea, but a star's or a sphere's surface is known without loading, and a giant has its own floor, the
/// camera's, only where its decks are drawn (`decks`: Edge cases). A star's stop is also the camera's distance further
/// out (`camera_m`), as the camera's kept outside it. A building slice's top when his feet are within 0.7 m of it is added by
/// [`with_roof`] (step 9).
pub fn support_height(b: &BodyInfo, local: DVec3, decks: Option<ObjectRef>, camera_m: f64) -> Ground {
    let Some(t) = b.terrain else {
        // (Never inside the plain sphere `keep_camera_above_ground` keeps the camera out of: pushed out, the camera would
        // pull him to it, as if something else had moved it.)
        let k = (local / b.shape).try_normalize().map_or(1.0, |d| (d * b.shape).length());
        let extra = if matches!(b.obj, ObjectRef::Star(_)) { camera_m } else { 0.0 };
        return Ground { radial: b.radius * (1.0 + tune::SPHERE_STOP_SHARE) * k.max(1.0) + extra, level: Some(0) };
    };
    if t.proc.kind.is_giant() && decks == Some(b.obj) {
        if let Some(floor) = giant_floor_m(t) {
            let k = (local / b.shape).try_normalize().map_or(1.0, |d| (d * b.shape).length());
            return Ground { radial: (b.radius + floor) * k + tune::GIANT_STOP_M, level: Some(0) };
        }
    }
    let (radial, level) = crate::ship::flight_ground(b.radius, b.shape, Some(t), local);
    Ground { radial, level }
}

/// F6's support with the buildings' roofs (step 9's second part): a slice's top, if it's higher than the ground, when his feet
/// (`feet_below` under `local`: `STAND_M` for his middle, 0 for a point of his soles or of a ray) are no more than `ROOF_STEP_M` under
/// it. `solids` must stand on the body `local` is in (`Scene::solids_on`).
pub fn with_roof(g: Ground, solids: Option<&Solids>, local: DVec3, feet_below: f64) -> Ground {
    match solids.and_then(|so| so.roof(local, feet_below)) {
        Some(r) if r.radial > g.radial => Ground { radial: r.radial, level: g.level.or(Some(0)) },
        _ => g,
    }
}

/// What's there to stand on.
pub fn footing(b: &BodyInfo, local: DVec3) -> Footing {
    let Some(t) = b.terrain else { return Footing::Nothing };
    if t.proc.kind.is_giant() {
        return Footing::Nothing;
    }
    if let Some(s) = crate::ocean::vehicles::support(b.radius, b.shape, Some(t), local) {
        return if s.afloat && !s.ice { Footing::Sea } else { Footing::Land };
    }
    // Where SE's sea is drawn: a dry crater a collision dug below its level is land (`Terrain::sea_at`).
    if t.has_ocean && t.sea_at((local / b.shape).try_normalize().unwrap_or(DVec3::Y)) == Some(true) {
        return Footing::Sea;
    }
    Footing::Land
}

/// Two directions along the ground at `up`.
fn tangents(up: DVec3) -> (DVec3, DVec3) {
    let e1 = up.any_orthonormal_vector();
    (e1, up.cross(e1))
}

/// Three points of the ground round `local`, a triangle of side `span` (m), `None` where any isn't loaded.
pub fn ground_triangle(ground: impl Fn(DVec3) -> Ground, local: DVec3, span: f64) -> Option<[DVec3; 3]> {
    let up = local.normalize_or(DVec3::Y);
    let (e1, e2) = tangents(up);
    let r = span / 3f64.sqrt();
    let mut out = [DVec3::ZERO; 3];
    for (k, q) in out.iter_mut().enumerate() {
        let a = k as f64 * std::f64::consts::TAU / 3.0;
        let at = local + (e1 * a.cos() + e2 * a.sin()) * r;
        let g = ground(at);
        g.level?;
        *q = at.normalize_or(up) * g.radial;
    }
    Some(out)
}

/// The ground's normal at `local`, from three samples `NORMAL_SPAN_M` apart (body frame); straight up where one isn't loaded.
pub fn normal_at(s: &Scene, b: &BodyInfo, local: DVec3) -> DVec3 {
    let up = local.normalize_or(DVec3::Y);
    // On a roof: its own up (samples round him would fall off its edge and read a cliff).
    if let Some(r) = s.solids_on(b.obj).and_then(|so| so.roof(local, s.stand_m)) {
        if r.radial >= (s.ground)(b, local).radial - 1e-6 {
            return r.up;
        }
    }
    let Some([p0, p1, p2]) = ground_triangle(|p| (s.ground)(b, p), local, tune::NORMAL_SPAN_M) else { return up };
    let n = (p1 - p0).cross(p2 - p0).normalize_or(up);
    if n.dot(up) < 0.0 { -n } else { n }
}

/// What a walking step's keys say.
#[derive(Clone, Copy, Debug, Default)]
pub struct WalkIn {
    /// Where he's asked to go, body frame (zero: stop).
    pub wish: DVec3,
    /// How fast (m/s).
    pub speed: f64,
    /// Gravity here (m/s2).
    pub gravity: f64,
    /// A super run, or coming down from one: its own speed and turn (`FastFeet`), not the walk's `WALK_ACCEL`.
    pub fast: Option<FastFeet>,
}

/// How a super run moves (the user, 2026-12-01: "more polished"): its speed eased towards the asked one at `accel` (m/s2) up and
/// `brake` down, and its heading turned towards the keys at `turn` (1/s), so it carves round at speed instead of skidding along a
/// straight line as the walk's accelerations would. Keys far behind the way he goes only brake him. Fast enough
/// (`SEA_RUN_MS`) he runs over the sea.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FastFeet {
    pub accel: f64,
    pub brake: f64,
    pub turn: f64,
}

/// What a walking step came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WalkEvent {
    #[default]
    Walked,
    /// The ground fell away: he's falling, at the velocity he had.
    Ledge,
    /// He stepped off the shore. (He's left on the sea's surface, and his velocity is gone.)
    Sea,
    /// Nothing is loaded under him: held in the air.
    Held,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WalkOut {
    pub event: WalkEvent,
    /// A finer node moved the ground: what's to be added to the visual offset, so what's drawn doesn't jump (m).
    pub ease: f64,
    pub slope_deg: f64,
    /// On ground too steep to stand on.
    pub sliding: bool,
    /// Couldn't go on uphill.
    pub blocked: bool,
    /// Speed for water contact, including a super run that keeps going (m/s).
    pub speed: f64,
    /// The hardest building's wall he walked into (he slid along it), and how many contacts the step had.
    pub wall: Option<Contact>,
    pub contacts: u32,
    /// Step 10: the buildings he broke this step (indices in this frame's `Solids`).
    pub broke: [Option<usize>; super::solid::SLIDE_CONTACTS],
}

/// The slope at a point (degrees), and which way is downhill along the ground.
pub fn slope_there(n: DVec3, up: DVec3) -> (f64, DVec3) {
    let cos = n.dot(up).clamp(-1.0, 1.0);
    (cos.acos().to_degrees(), (-up + n * cos).normalize_or_zero())
}

/// One frame on foot. Stays in the body's frame, so the ground can't wobble against him (F5).
pub fn walk_step(frame: &mut Frame, s: &Scene, i: &WalkIn, dt: f64) -> WalkOut {
    let mut out = WalkOut::default();
    let Frame::Attached { obj, local_pos, local_vel, level, .. } = frame else {
        out.event = WalkEvent::Ledge;
        return out;
    };
    let Some(b) = find(s, *obj) else {
        out.event = WalkEvent::Ledge;
        return out;
    };
    let p0 = *local_pos;
    let here = (s.ground)(b, p0);
    // F2: nothing loaded: held where he is, never the ellipsoid.
    if here.level.is_none() {
        *local_vel = DVec3::ZERO;
        *level = None;
        out.event = WalkEvent::Held;
        return out;
    }
    let up = p0.normalize_or(DVec3::Y);
    // He stood on the ground as it was: if it's moved under him it's a finer node, whatever the distance.
    let stand0 = here.radial + s.stand_m;
    out.ease = p0.length() - stand0;
    let n = normal_at(s, b, p0);
    let (slope_deg, downhill) = slope_there(n, up);
    out.slope_deg = slope_deg;
    out.sliding = slope_deg > tune::SLOPE_WALK_DEG;
    // A wall (slide to 70 degrees, wall above): he falls past it, from where he is, at the speed he has along it.
    if slope_deg > tune::SLOPE_SLIDE_DEG {
        *local_pos = up * stand0;
        *local_vel -= n * local_vel.dot(n);
        *level = here.level;
        out.event = WalkEvent::Ledge;
        return out;
    }

    let wish = (i.wish - n * i.wish.dot(n)).normalize_or_zero();
    let target = wish * i.speed;
    let mut v = *local_vel - n * local_vel.dot(n);
    let reach = tune::WALK_ACCEL * dt;
    if out.sliding {
        // Too steep: he goes down it whatever the keys, and can only steer across. (No friction on the way down: `reach` works
        // on what isn't downhill.)
        let down = v.dot(downhill).max(0.0);
        let across = v - downhill * v.dot(downhill);
        let want = target - downhill * target.dot(downhill);
        let across = across + (want - across).clamp_length_max(reach);
        let down = (down + i.gravity * slope_deg.to_radians().sin() * tune::SLIDE_SHARE * dt).min(tune::SLIDE_MAX_MS);
        v = across + downhill * down;
    } else if let Some(f) = i.fast {
        v = fast_feet(v, wish, i.speed, &f, dt);
    } else {
        v += (target - v).clamp_length_max(reach);
    }

    let mut p1 = p0 + v * dt;
    // The buildings' walls (step 9's second part): he slides along them. (Their roofs are in `s.ground` already: his ground.)
    if let Some(so) = s.solids_on(b.obj) {
        let sl = so.slide(p0, p1, v, SlideOpts { r: tune::HIT_RADIUS_M, stand: s.stand_m, floors: false, push: tune::PUSH_MS * dt + tune::PUSH_MIN_M });
        p1 = sl.end;
        v = sl.v;
        out.wall = sl.wall;
        out.broke = sl.broke;
        out.contacts = sl.contacts;
    }
    // Uphill onto what's too steep to walk: that part of the step goes (walk to 50 degrees; above, it's a slide or a wall).
    let mut g1 = (s.ground)(b, p1);
    if g1.radial > here.radial {
        let up1 = p1.normalize_or(up);
        let (slope1, down1) = slope_there(normal_at(s, b, p1), up1);
        let climb = v.dot(-down1);
        if slope1 > tune::SLOPE_WALK_DEG && climb > 0.0 {
            out.blocked = true;
            v += down1 * climb;
            p1 = p0 + v * dt;
            g1 = (s.ground)(b, p1);
            // Along the contour is all that's left; if even that climbs too fast, he stays put.
            let limit = v.length() * dt * tune::SLOPE_WALK_DEG.to_radians().tan();
            if g1.radial - here.radial > limit.max(1e-3) {
                p1 = p0;
                g1 = here;
                v = DVec3::ZERO;
            }
        }
    }
    if g1.level.is_none() {
        // The edge of what's loaded: he waits there.
        *local_vel = DVec3::ZERO;
        out.event = WalkEvent::Held;
        return out;
    }
    let sea = (s.footing)(b, p1) == Footing::Sea;
    if sea { out.speed = v.length(); }
    if sea && !(i.fast.is_some() && out.speed >= tune::SEA_RUN_MS) {
        *local_pos = p1.normalize_or(up) * (g1.radial + s.stand_m);
        *local_vel = DVec3::ZERO;
        *level = g1.level;
        out.event = WalkEvent::Sea;
        return out;
    }
    let drop = here.radial - g1.radial;
    if g1.level == here.level && drop > tune::LEDGE_DROP_M + v.length() * dt * tune::SLOPE_WALK_DEG.to_radians().tan() {
        // Off a ledge: from where his feet were, with what speed he had.
        *local_pos = p1.normalize_or(up) * (here.radial + s.stand_m);
        *local_vel = v;
        out.event = WalkEvent::Ledge;
        return out;
    }
    if g1.level != here.level {
        // Onto a neighbour of another level: its triangles meet this one's only at the skirts. What the step along this
        // slope didn't lead to is eased too.
        out.ease += here.radial + (p1.length() - p0.length()) - g1.radial;
    }
    *local_pos = p1.normalize_or(up) * (g1.radial + s.stand_m);
    *local_vel = v;
    *level = g1.level;
    out
}

/// A super run's velocity one step on (`FastFeet`): `v` and `wish` (unit, or zero to stop) along the ground. The heading turns
/// towards the keys at `turn`, the speed eases to `speed` at `accel` up and `brake` down; keys more than `SUPER_RUN_TURN_MOST_DEG` off
/// the way he goes, or none, only brake (he doesn't U-turn at Mach 1).
pub fn fast_feet(v: DVec3, wish: DVec3, speed: f64, f: &FastFeet, dt: f64) -> DVec3 {
    let now = v.length();
    let ahead = v.try_normalize();
    let (dir, want) = match ahead {
        Some(d) if wish != DVec3::ZERO && d.dot(wish) > tune::SUPER_RUN_TURN_MOST_DEG.to_radians().cos() => (super::hero::slerp_dir(d, wish, 1.0 - (-f.turn * dt).exp()), speed),
        Some(d) => (d, 0.0),
        None => (wish, speed),
    };
    let next = if want > now { (now + f.accel * dt).min(want) } else { (now - f.brake * dt).max(want) };
    dir * next
}

/// The three kinds of touchdown (Numbers to tune). `into`: his speed into the ground; `speed`: over it. A fast glancing touch is
/// still a crash: at that speed the ground doesn't care for the angle. A slow one is how much of it went into the ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    Soft,
    Short,
    Hard,
}

pub fn landing_of(into: f64, speed: f64) -> Landing {
    let impact = if speed >= tune::HARD_LANDING_MS { speed } else { into };
    if impact < tune::SOFT_LANDING_MS {
        Landing::Soft
    } else if impact < tune::HARD_LANDING_MS {
        Landing::Short
    } else {
        Landing::Hard
    }
}

/// Flying into the ground, is it a landing (F4)? With Ctrl, any contact, on anything. Without, a hit of `SOFT_LANDING_MS` or more on
/// what he can come down on: under that he skims along it, and a giant or a star only stops him when he's asked to stop.
pub fn flight_lands(into: f64, ctrl: bool, footing: Footing) -> bool {
    ctrl || (into >= tune::SOFT_LANDING_MS && footing != Footing::Nothing)
}

// ---- His feet ------------------------------------------------------------------------------------------------------

/// How many points of each sole are followed.
pub const SOLE_POINTS: usize = 8;

/// A few points under each foot, each rigid with its foot or toe bone, found once from his mesh: the lowest in his bind
/// pose (feet flat), at the heel, the ball and either side of it. (The mesh's vertices go once it's on the GPU.)
#[derive(Clone, Copy, Debug)]
pub struct Soles {
    sides: [[(u16, Vec3); SOLE_POINTS]; 2],
}

impl Soles {
    pub fn of(model: &HeroModel) -> Option<Soles> {
        let bone = |name: &str| model.bones.iter().position(|b| b.name == name);
        let mut sides = [[(0u16, Vec3::ZERO); SOLE_POINTS]; 2];
        for (side, name) in sides.iter_mut().zip(["L", "R"]) {
            let (foot, toe) = (bone(&format!("SKEL_{name}_Foot"))?, bone(&format!("SKEL_{name}_Toe0"))?);
            for (pair, b) in side.chunks_mut(SOLE_POINTS / 2).zip([foot, toe]) {
                let mut pts: Vec<Vec3> = Vec::new();
                for d in model.draws.iter().filter(|d| !d.cutout() && !d.cape()) {
                    let vs = &model.vertices[d.first_vertex as usize..(d.first_vertex + d.vertex_count) as usize];
                    // Mostly on this bone.
                    pts.extend(vs.iter().filter(|v| v.joints.iter().zip(v.weights).any(|(&j, w)| j as usize == b && w >= 128)).map(|v| Vec3::from(v.position)));
                }
                let low = pts.iter().map(|p| p.z).fold(f32::MAX, f32::min);
                pts.retain(|p| p.z < low + 0.012);
                let by = |key: fn(&Vec3) -> f32, sign: f32| pts.iter().copied().max_by(|a, c| (key(a) * sign).total_cmp(&(key(c) * sign)));
                let picks = [by(|p| p.x, 1.0)?, by(|p| p.x, -1.0)?, by(|p| p.y, 1.0)?, by(|p| p.y, -1.0)?];
                let inv = Affine3A::from_mat4(model.bones[b].inverse_bind);
                for (slot, p) in pair.iter_mut().zip(picks) {
                    *slot = (b as u16, Vec3::from(inv.transform_point3a(Vec3A::from(p))));
                }
            }
        }
        Some(Soles { sides })
    }

    /// Each foot's sole points in model space (left, right): the heel's and the ball's corners.
    pub fn points(&self, world: impl Fn(usize) -> Affine3A) -> [[Vec3; SOLE_POINTS]; 2] {
        self.sides.map(|side| side.map(|(b, p)| Vec3::from(world(b as usize).transform_point3a(Vec3A::from(p)))))
    }

    /// Each foot's lowest point in model space (left, right). (The tests' only: the game follows `points`.)
    #[cfg(test)]
    pub fn lowest(&self, world: impl Fn(usize) -> Affine3A) -> [Vec3; 2] {
        self.sides.map(|side| {
            side.iter().map(|&(b, p)| Vec3::from(world(b as usize).transform_point3a(Vec3A::from(p)))).min_by(|a, c| a.z.total_cmp(&c.z)).unwrap_or(Vec3::ZERO)
        })
    }
}

/// What the feet came to in a frame, for `hero feet` and the root's drop.
#[derive(Clone, Copy, Debug, Default)]
pub struct Feet {
    /// Left and right sole over the ground under it, as drawn (m).
    pub gap: [f64; 2],
    /// The lower foot's ground under the ground at his middle (m).
    pub lower: f64,
    /// Each sole's points in the body's frame (m), and which is lowest: `hero feet` follows the one a planted foot stands on
    /// to the next frame (the lowest changes as the foot rolls from heel to ball: that's no slide).
    pub pts: [[DVec3; SOLE_POINTS]; 2],
    pub low: [usize; 2],
    /// Each sole's lowest point's height in his model (m): against the clip's `ground_z`, down by the animation, whatever
    /// the ground does (on a slope the uphill foot meets the ground in mid-swing: no foot IK).
    pub model_z: [f32; 2],
}

/// Where the soles are against the ground, given the model's turn into the body's frame and how far his root is drawn over
/// the capsule's middle (along `up`).
pub fn feet_on(s: &Soles, world: impl Fn(usize) -> Affine3A, to_local: Mat3A, middle: DVec3, up_lift: f64, ground: impl Fn(DVec3) -> Ground) -> Feet {
    let up = middle.normalize_or(DVec3::Y);
    let mid = ground(middle).radial;
    let mut f = Feet::default();
    for (k, pts) in s.points(world).into_iter().enumerate() {
        let i = (0..SOLE_POINTS).min_by(|&a, &c| pts[a].z.total_cmp(&pts[c].z)).unwrap_or(0);
        for (o, p) in f.pts[k].iter_mut().zip(pts) {
            *o = middle + up * up_lift + Vec3::from(to_local * Vec3A::from(p)).as_dvec3();
        }
        let at = f.pts[k][i];
        let g = ground(at).radial;
        f.gap[k] = at.length() - g;
        f.lower = f.lower.max(mid - g);
        f.low[k] = i;
        f.model_z[k] = pts[i].z;
    }
    f
}

/// After the pose is sampled, before the palette: how far along his up his drawn root goes from the capsule's middle (m).
/// The clip's soles on the ground under him, a finer node's change eased out, and (F6) the root down to the lower foot's
/// ground, at most `ROOT_DROP_MAX_M`, smoothed. Two-bone IK would go here: it has the pose and the ground.
pub fn post_pose(hero: &mut Hero, clips: &ClipSet, body: Option<&(BodyInfo, DVec3)>, solids: Option<&Solids>, dt: f64, sandbox: &mut crate::sandbox::Sandbox) -> f64 {
    let on_foot = hero.state.on_foot();
    // (A full-body action over the base, the ground punch or the clap, puts its own soles on the ground: `impact.rs`.)
    let action = hero.sampler.layers[super::impact::ACTION_LAYER];
    // (The walk's blend: its clips' soles by their shares.)
    let ground_z = if action.weight >= 0.5 && action.mask & 1 != 0 { action.clip.and_then(|i| clips.clips.get(i as usize)).map(|k| k.ground_z) } else { hero.sampler.base_ground_z(clips) };
    let ground_z = ground_z.map(f64::from);
    let target = match ground_z.filter(|_| on_foot) {
        // (`ground_z` is where the clip's lowest sole gets to: his root's that far over the ground.)
        Some(z) => -z - tune::STAND_M,
        None => 0.0,
    };
    hero.clip_lift += (target - hero.clip_lift) * (1.0 - (-dt / tune::CLIP_GROUND_TAU_S).exp());
    let lift = hero.clip_lift + hero.ease - hero.root_drop;
    let sampler = &hero.sampler;
    let feet = match (body, &hero.soles) {
        (Some((b, local)), Some(soles)) if on_foot || hero.feet.is_some() => {
            let to_local = Mat3A::from_quat((b.orient.inverse() * hero.rot).as_quat()) * Mat3A::from_cols(Vec3A::X, Vec3A::new(0.0, 0.0, -1.0), Vec3A::Y);
            Some(feet_on(soles, |i| sampler.world(i), to_local, *local, lift, |p| with_roof(support_height(b, p, None, 0.0), solids, p, 0.0)))
        }
        _ => None,
    };
    let want = feet.filter(|_| on_foot).map_or(0.0, |f| f.lower.clamp(0.0, tune::ROOT_DROP_MAX_M));
    let was = hero.root_drop;
    hero.root_drop += (want - hero.root_drop) * (1.0 - (-dt / tune::ROOT_DROP_TAU_S).exp());
    let lift = hero.clip_lift + hero.ease - hero.root_drop;
    if let (Some(f), Some(trace)) = (feet, hero.feet.as_mut()) {
        let (level, height) = match (hero.frame, body) {
            (Frame::Attached { level, local_pos, .. }, Some((b, _))) => (level.map_or(-1, |l| l as i32), local_pos.length() - with_roof(support_height(b, local_pos, None, 0.0), solids, local_pos, tune::STAND_M).radial),
            _ => (-1, 0.0),
        };
        let moved = hero.root_drop - was;
        // A planted sole's slide over the ground (m/s): how far the point it stands on went along the ground since last
        // frame, both frames down by the animation (within `PLANTED_M` of the clips' lowest sole, and the lower foot, or
        // level with it; -1 otherwise). The
        // no-sliding check of the walk's blend.
        let up = body.map_or(DVec3::Y, |(_, local)| local.normalize_or(DVec3::Y));
        let down = |k: usize| ground_z.is_some_and(|z| (f.model_z[k] as f64) < z + PLANTED_M) && f.model_z[k] <= f.model_z[1 - k] + 0.005;
        let slide = |k: usize| match &trace.last {
            Some((pts, low, was)) if dt > 1e-6 && was[k] && down(k) => {
                let d = f.pts[k][low[k]] - pts[k][low[k]];
                (d - up * d.dot(up)).length() / dt
            }
            _ => -1.0,
        };
        let (slide_l, slide_r) = (slide(0), slide(1));
        trace.last = Some((f.pts, f.low, [down(0), down(1)]));
        trace.write(&format!(
            "{:.4},{:?},{:?},{:.3},{:.3},{},{:.1},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.3},{:.3}\n",
            hero.clock,
            hero.state,
            hero.director.pose,
            hero.director.phase(),
            hero.readout.speed,
            level,
            hero.slope_deg,
            f.gap[0] - moved,
            f.gap[1] - moved,
            f.lower,
            hero.root_drop,
            hero.clip_lift,
            hero.ease,
            height,
            slide_l,
            slide_r,
        ));
    }
    snow::contacts(hero, body, solids, feet, sandbox);
    lift
}

/// A sole this close over the clip's lowest is down (m), for `hero feet`'s slide: a planted foot stands within 4 mm of it
/// (the leg IK of 2026-12-01), and Garry's Mod's walk carries its free foot 5 to 13 mm over the ground late in its swing.
const PLANTED_M: f64 = 0.006;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viltrumite::frames::Motion;
    use se_core::upos::UPos;

    use bevy::math::DQuat;

    /// A body's ground as a function of the point.
    fn world<R>(radius: f64, ground: impl Fn(DVec3) -> Ground, foot: impl Fn(DVec3) -> Footing, f: impl FnOnce(&Scene, &BodyInfo) -> R) -> R {
        world_of(radius, 0.0, DVec3::ZERO, ground, foot, f)
    }

    /// The same with gravity (`gm`) and a turn about its own axes (`w`).
    fn world_of<R>(radius: f64, gm: f64, w: DVec3, ground: impl Fn(DVec3) -> Ground, foot: impl Fn(DVec3) -> Footing, f: impl FnOnce(&Scene, &BodyInfo) -> R) -> R {
        let bodies = [BodyInfo { obj: ObjectRef::Body(0), pos: UPos::ZERO, orient: DQuat::IDENTITY, radius, shape: DVec3::ONE, gm, terrain: None }];
        let (spin, vel) = (move |_| w, |_| DVec3::ZERO);
        let g = |_: &BodyInfo, p: DVec3| ground(p);
        let fo = |_: &BodyInfo, p: DVec3| foot(p);
        let d = |_: &BodyInfo, _: DVec3| 0.0;
        let s = Scene { bodies: &bodies, spin: &spin, vel: &vel, ground: &g, footing: &fo, drag: &d, stand_m: 1.0, solids: None };
        f(&s, &bodies[0])
    }

    const R: f64 = 1.0e6;

    fn at(x: f64, z: f64, h: f64) -> DVec3 {
        (DVec3::new(x, R, z)).normalize() * (R + h)
    }

    fn standing(pos: DVec3) -> Frame {
        Frame::Attached { obj: ObjectRef::Body(0), local_pos: pos, local_vel: DVec3::ZERO, level: Some(9), last_orient: DQuat::IDENTITY }
    }

    fn place(f: &Frame) -> (DVec3, DVec3) {
        let Frame::Attached { local_pos, local_vel, .. } = f else { panic!() };
        (*local_pos, *local_vel)
    }

    /// The ground at x along a slope of `deg` degrees rising with +x.
    fn ramp(deg: f64) -> impl Fn(DVec3) -> Ground {
        let tan = deg.to_radians().tan();
        move |p: DVec3| {
            let x = (p / p.y).x * R;
            Ground { radial: R + x.max(0.0) * tan, level: Some(9) }
        }
    }

    fn land(_: DVec3) -> Footing {
        Footing::Land
    }

    const DT: f64 = 1.0 / 60.0;

    /// A super run's step: up at its acceleration to the speed asked, round to the keys at its turn rate without losing speed,
    /// down at its brake when the keys go, and keys behind him only brake (no U-turn at speed).
    #[test]
    fn a_super_run_carves_round_and_brakes_hard() {
        let f = FastFeet { accel: tune::SUPER_RUN_ACCEL, brake: tune::SUPER_RUN_BRAKE, turn: tune::SUPER_RUN_TURN };
        let run = |mut v: DVec3, wish: DVec3, speed: f64, secs: f64| {
            for _ in 0..(secs / DT).round() as usize {
                v = fast_feet(v, wish, speed, &f, DT);
            }
            v
        };
        // From standing: Mach 1 at sea level (343 m/s) about 2 s in, the top a little later.
        let v = run(DVec3::ZERO, DVec3::X, tune::SUPER_RUN_MS, 2.0);
        assert!((v.length() - tune::SUPER_RUN_ACCEL * 2.0).abs() < 1.0 && v.length() > 300.0 && v.length() < 400.0, "{v}");
        assert!(v.normalize().dot(DVec3::X) > 0.9999, "{v}");
        let v = run(v, DVec3::X, tune::SUPER_RUN_MS, 2.0);
        assert!((v.length() - tune::SUPER_RUN_MS).abs() < 1e-9);
        // A right angle's turn at the top: most of the way round in a second, the speed kept.
        let turned = run(v, DVec3::Z, tune::SUPER_RUN_MS, 1.0);
        assert!((turned.length() - tune::SUPER_RUN_MS).abs() < 1e-6);
        assert!(turned.normalize().dot(DVec3::Z) > 0.9, "{turned}");
        // Just past a right angle it's still a turn.
        let wide = run(v, DVec3::new(-0.3, 0.0, 1.0).normalize(), tune::SUPER_RUN_MS, 2.0);
        assert!((wide.length() - tune::SUPER_RUN_MS).abs() < 1e-6 && wide.normalize().dot(DVec3::new(-0.3, 0.0, 1.0).normalize()) > 0.9, "{wide}");
        // Keys behind him: straight on, braking; none: braking, to a stop in under 2 s.
        let back = run(v, -DVec3::X, tune::SUPER_RUN_MS, 0.5);
        assert!(back.normalize().dot(DVec3::X) > 0.9999 && (back.length() - (tune::SUPER_RUN_MS - tune::SUPER_RUN_BRAKE * 0.5)).abs() < 1.0, "{back}");
        let stop = run(v, DVec3::ZERO, tune::WALK_MS, 0.5);
        assert!((stop.length() - (tune::SUPER_RUN_MS - tune::SUPER_RUN_BRAKE * 0.5)).abs() < 1.0, "{stop}");
        assert_eq!(run(v, DVec3::ZERO, tune::WALK_MS, 2.0), DVec3::ZERO);
        assert!(tune::SUPER_RUN_MS / tune::SUPER_RUN_BRAKE < 2.0);
        // Coming down to a walk's speed with the keys still held: there, and no lower.
        let slow = run(DVec3::X * 100.0, DVec3::X, tune::WALK_MS, 2.0);
        assert!((slow.length() - tune::WALK_MS).abs() < 1e-9, "{slow}");
    }

    #[test]
    fn he_stands_exactly_on_it_and_reaches_his_speed_at_the_acceleration_asked() {
        world(R, |_| Ground { radial: R, level: Some(9) }, land, |s, _| {
            let mut f = standing(at(0.0, 0.0, 1.0));
            let i = WalkIn { wish: DVec3::X, speed: 5.0, gravity: 9.8, ..WalkIn::default() };
            let mut t = 0.0;
            while t < 5.0 / tune::WALK_ACCEL - DT {
                walk_step(&mut f, s, &i, DT);
                t += DT;
            }
            let (_, v) = place(&f);
            assert!((v.length() - 4.9).abs() < 0.3, "{v}");
            for _ in 0..120 {
                let o = walk_step(&mut f, s, &i, DT);
                assert_eq!(o.event, WalkEvent::Walked);
                assert!(o.ease.abs() < 1e-6, "{}", o.ease);
                assert!((place(&f).0.length() - (R + 1.0)).abs() < 1e-6);
            }
            assert!((place(&f).1.length() - 5.0).abs() < 1e-6);
            // And comes to a stop.
            for _ in 0..60 {
                walk_step(&mut f, s, &WalkIn { speed: 5.0, ..WalkIn::default() }, DT);
            }
            assert!(place(&f).1.length() < 1e-6);
        });
    }

    #[test]
    fn he_walks_up_to_50_degrees() {
        for (deg, climbs) in [(30.0, true), (48.0, true), (53.0, false), (65.0, false), (80.0, false)] {
            world(R, ramp(deg), land, |s, _| {
                let mut f = standing(at(0.5, 0.0, 1.0));
                let i = WalkIn { wish: DVec3::X, speed: 5.0, gravity: 9.8, ..WalkIn::default() };
                let mut most: f64 = 0.0;
                for _ in 0..240 {
                    walk_step(&mut f, s, &i, DT);
                    most = most.max(place(&f).0.length() - R);
                }
                let climbed = most > 6.0;
                assert_eq!(climbed, climbs, "{deg} degrees: reached {most}");
            });
        }
    }

    /// On a slope too steep to stand on he goes down it, and across but not up with the keys.
    #[test]
    fn he_slides_down_what_is_too_steep() {
        world(R, ramp(60.0), land, |s, _| {
            let mut f = standing(at(40.0, 0.0, 40.0 * 60f64.to_radians().tan() + 1.0));
            let start = place(&f).0.length();
            let i = WalkIn { wish: DVec3::X, speed: 5.0, gravity: 9.8, ..WalkIn::default() };
            let mut o = WalkOut::default();
            for _ in 0..60 {
                o = walk_step(&mut f, s, &i, DT);
            }
            assert!(o.sliding, "{o:?}");
            assert!(place(&f).0.length() < start - 1.0, "from {start} to {}", place(&f).0.length());
        });
    }

    /// The table's three: walk to 50 degrees, slide to 70, wall above. On a wall he doesn't ride it down at the slide's speed, whatever
    /// its height: he falls past it, it can't land him, and the bottom of a long drop is a crash.
    #[test]
    fn above_70_degrees_he_falls_past_a_wall() {
        let g = 9.8;
        // Flat under x 0, the slope above it, from a place far enough up that gravity is about the same.
        let high = 40.0;
        for (deg, wall) in [(60.0, false), (68.0, false), (75.0, true), (85.0, true)] {
            world_of(R, g * R * R, DVec3::ZERO, ramp(deg), land, |s, _| {
                let tan = f64::to_radians(deg).tan();
                let mut f = standing(at(high / tan, 0.0, high + 1.0));
                let o = walk_step(&mut f, s, &WalkIn { speed: 5.0, gravity: g, ..WalkIn::default() }, DT);
                assert_eq!(o.event == WalkEvent::Ledge, wall, "{deg}: {o:?}");
                if !wall {
                    return;
                }
                let start = place(&f).0.length();
                let (mut landed, mut most) = (None, 0.0_f64);
                for _ in 0..1000 {
                    f.carry(s, DT, Motion::Ballistic, UPos::ZERO);
                    let out = f.advance(s, DT, Motion::Ballistic);
                    let (p, v) = place(&f);
                    most = most.max(v.length());
                    assert!(p.length() >= (s.ground)(&s.bodies[0], p).radial + s.stand_m - 1e-6, "under the ground at {p}");
                    if out.contact.is_some() {
                        landed = Some((p.length() - R, out.speed, out.contact.unwrap()));
                        break;
                    }
                }
                let (h, speed, into) = landed.expect("he got to the bottom");
                assert!(h < 3.0, "{deg}: landed {h} m up, from {start}");
                // No slide's cap: from 40 m, close to the free fall's 28 m/s, a hard landing or nearly.
                assert!(speed > tune::SLIDE_MAX_MS * 0.9 && most > tune::SLIDE_MAX_MS * 0.9, "{deg}: {speed}, {most}");
                assert!(into >= 0.0);
            });
        }
    }

    /// Falling into a wall hard is a crash where he hit, and from there he falls on past it.
    #[test]
    fn hit_hard_a_wall_is_a_crash_and_then_he_falls_past_it() {
        let g = 9.8;
        world_of(R, g * R * R, DVec3::ZERO, ramp(80.0), land, |s, _| {
            let tan = 80f64.to_radians().tan();
            let start = at(40.0 / tan - 1.0, 0.0, 40.0 + 1.0);
            let mut f = Frame::Attached { obj: ObjectRef::Body(0), local_pos: start, local_vel: DVec3::X * 100.0, level: Some(9), last_orient: DQuat::IDENTITY };
            f.carry(s, DT, Motion::Ballistic, UPos::ZERO);
            let out = f.advance(s, DT, Motion::Ballistic);
            let into = out.contact.expect("a crash");
            assert!(into >= tune::HARD_LANDING_MS, "{into}");
            assert_eq!(landing_of(into, out.speed), Landing::Hard);
            // On his feet there, a wall: the next step on foot lets him go.
            let mut f = standing(out.at);
            let o = walk_step(&mut f, s, &WalkIn { speed: 1.8, gravity: g, ..WalkIn::default() }, DT);
            assert_eq!(o.event, WalkEvent::Ledge, "{o:?}");
        });
    }

    /// Walking off a ledge on a turning body: the frame after, he has moved by his own speed, not by the ground's turn. (The Ballistic
    /// step belongs with a Ballistic carry, which the frame he walks off has already missed: `hero_move` starts the fall a frame on.)
    #[test]
    fn a_fall_off_a_ledge_on_a_turning_body_is_no_hop() {
        // 465 m/s of ground at this radius, as Earth's equator.
        let w = DVec3::Z * (465.0 / R);
        let cliff = |p: DVec3| {
            let x = (p / p.y).x * R;
            Ground { radial: if x > 5.0 { R - 30.0 } else { R }, level: Some(9) }
        };
        world_of(R, 9.8 * R * R, w, cliff, land, |s, _| {
            let mut f = standing(at(4.99, 0.0, 1.0));
            if let Frame::Attached { local_vel, .. } = &mut f {
                *local_vel = DVec3::X * 3.0;
            }
            f.carry(s, DT, Motion::Held, UPos::ZERO);
            let o = walk_step(&mut f, s, &WalkIn { wish: DVec3::X, speed: 3.0, gravity: 9.8, ..WalkIn::default() }, DT);
            assert_eq!(o.event, WalkEvent::Ledge);
            let (p0, _) = place(&f);
            // The fall's first frame, as `hero_move` runs it.
            f.carry(s, DT, Motion::Ballistic, UPos::ZERO);
            let out = f.advance(s, DT, Motion::Ballistic);
            let moved = (place(&f).0 - p0).length();
            assert!(out.contact.is_none() && moved < 0.2, "moved {moved}, {out:?}");
        });
    }

    #[test]
    fn flight_lands_by_the_table() {
        // With Ctrl, on anything.
        assert!(flight_lands(0.1, true, Footing::Land));
        assert!(flight_lands(0.1, true, Footing::Nothing));
        // Without, skimming isn't one, and a hit is.
        assert!(!flight_lands(11.9, false, Footing::Land));
        assert!(flight_lands(12.0, false, Footing::Land));
        assert!(flight_lands(3000.0, false, Footing::Sea));
        // A giant or a star only stops him when he's asked to stop.
        assert!(!flight_lands(3000.0, false, Footing::Nothing));
    }

    /// F6's rule: a real drop on one level is a fall; the same drop from a finer node arriving is only eased.
    #[test]
    fn a_ledge_is_a_fall_and_a_finer_node_is_not() {
        let cliff = |p: DVec3| {
            let x = (p / p.y).x * R;
            Ground { radial: if x > 5.0 { R - 3.0 } else { R }, level: Some(9) }
        };
        world(R, cliff, land, |s, _| {
            let mut f = standing(at(4.99, 0.0, 1.0));
            if let Frame::Attached { local_vel, .. } = &mut f {
                *local_vel = DVec3::X * 3.0;
            }
            let o = walk_step(&mut f, s, &WalkIn { wish: DVec3::X, speed: 3.0, gravity: 9.8, ..WalkIn::default() }, DT);
            assert_eq!(o.event, WalkEvent::Ledge);
            // His feet are where they were: the fall starts there.
            assert!((place(&f).0.length() - (R + 1.0)).abs() < 1e-3);
            // (The normal's samples reach over the edge, so the plane there is a steep one: less of it stays along it.)
            assert!(place(&f).1.length() > 0.5);
        });
        // The ground under him moves down 2 m while he stands still: eased, he stays on it.
        world(R, |_| Ground { radial: R - 2.0, level: Some(10) }, land, |s, _| {
            let mut f = standing(at(0.0, 0.0, 1.0));
            let o = walk_step(&mut f, s, &WalkIn::default(), DT);
            assert_eq!(o.event, WalkEvent::Walked);
            assert!((o.ease - 2.0).abs() < 1e-6, "{}", o.ease);
            assert!((place(&f).0.length() - (R - 1.0)).abs() < 1e-6);
        });
    }

    #[test]
    fn nothing_loaded_holds_him() {
        world(R, |_| Ground { radial: R - 500.0, level: None }, land, |s, _| {
            let mut f = standing(at(0.0, 0.0, 1.0));
            let before = place(&f).0;
            let o = walk_step(&mut f, s, &WalkIn { wish: DVec3::X, speed: 5.0, gravity: 9.8, ..WalkIn::default() }, DT);
            assert_eq!(o.event, WalkEvent::Held);
            assert_eq!(place(&f).0, before);
        });
    }

    #[test]
    fn stepping_into_the_sea_says_so() {
        let shore = |p: DVec3| if (p / p.y).x * R > 1.0 { Footing::Sea } else { Footing::Land };
        world(R, |_| Ground { radial: R, level: Some(9) }, shore, |s, _| {
            let mut f = standing(at(0.99, 0.0, 1.0));
            if let Frame::Attached { local_vel, .. } = &mut f {
                *local_vel = DVec3::X * 5.0;
            }
            let o = walk_step(&mut f, s, &WalkIn { wish: DVec3::X, speed: 5.0, gravity: 9.8, ..WalkIn::default() }, DT);
            assert_eq!(o.event, WalkEvent::Sea);
            assert_eq!(place(&f).1, DVec3::ZERO);
            // The splash goes by what he was doing, not what the keys asked for.
            assert!((o.speed - 5.0).abs() < 1e-6, "{}", o.speed);
        });
    }

    #[test]
    fn ocean_super_run_keeps_the_speed_that_drives_the_wake() {
        world(R, |_| Ground { radial: R, level: Some(9) }, |_| Footing::Sea, |s, _| {
            let mut f = standing(at(0.0, 0.0, 1.0));
            if let Frame::Attached { local_vel, .. } = &mut f {
                *local_vel = DVec3::X * 180.0;
            }
            let fast = Some(FastFeet { accel: 10.0, brake: 20.0, turn: 3.0 });
            let step = walk_step(&mut f, s, &WalkIn { wish: DVec3::X, speed: 180.0, gravity: 9.8, fast }, DT);
            assert_eq!(step.event, WalkEvent::Walked);
            assert!((step.speed - place(&f).1.length()).abs() < 1e-5);
            assert!(step.speed > tune::SEA_RUN_MS);
        });
    }

    #[test]
    fn the_normal_is_the_slopes() {
        world(R, ramp(30.0), land, |s, b| {
            let n = normal_at(s, b, at(20.0, 0.0, 12.0));
            let angle = n.dot(DVec3::Y).acos().to_degrees();
            assert!((angle - 30.0).abs() < 0.1, "{angle}");
            assert!(n.x < 0.0, "{n}");
        });
    }

    #[test]
    fn landings_go_by_the_table() {
        assert_eq!(landing_of(5.0, 5.0), Landing::Soft);
        assert_eq!(landing_of(11.9, 20.0), Landing::Soft);
        assert_eq!(landing_of(12.0, 20.0), Landing::Short);
        assert_eq!(landing_of(34.0, 34.0), Landing::Short);
        assert_eq!(landing_of(35.0, 35.0), Landing::Hard);
        // A fast glancing touch.
        assert_eq!(landing_of(2.0, 3000.0), Landing::Hard);
    }

    /// His real soles: they rest on a little under the middle, and a clip's `ground_z` says the same as the points do.
    #[test]
    fn his_soles_are_found_on_his_real_mesh() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/mods/viltrumite");
        let (Ok(mb), Ok(cb)) = (std::fs::read(root.join("omniman.sevm")), std::fs::read(root.join("clips.sevc"))) else { return };
        let m = se_core::hero_asset::parse_model(&mb).unwrap();
        let c = se_core::hero_asset::parse_clips(&cb).unwrap();
        let soles = Soles::of(&m).unwrap();
        let mut s = Box::<crate::viltrumite::anim::Sampler>::default();
        for name in ["idle", "walk", "run", "sprint"] {
            let i = c.find(name).unwrap();
            let clip = &c.clips[i];
            let mut lowest = f32::MAX;
            for k in 0..clip.frames {
                s.play(i as u16, k as f32 / c.fps);
                s.sample(&m, &c);
                let [l, r] = soles.lowest(|b| s.world(b));
                lowest = lowest.min(l.z).min(r.z);
            }
            assert!((lowest - clip.ground_z).abs() < 0.02, "{name}: {lowest} against {}", clip.ground_z);
        }
    }
}
