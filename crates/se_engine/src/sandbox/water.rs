//! Contact with the same moving sea the player sees. The controller uses
//! Source units only at its boundary. Water speeds and depths are SI here.

use super::{Cmd, LocalFrame, Player, Sandbox, SandboxWorld, Size, SystemBody, TICK, Terrain, Tracer, UNIT_M, movement};
use crate::ocean::{self, Impact, Kind, Sample, entrainment::{Resistance, Trail}};
use bevy::math::DVec3;
use bevy::prelude::*;

/// At rest keep the eyes about 13 cm above the surface. Once under a wave
/// the hull follows its own inertia and the local flow, not the camera.
pub(super) const FLOAT_DEPTH: f32 = movement::VIEW_Z * UNIT_M - 0.13;
const PLAYER_KG: f32 = 79.0;

#[derive(Default)]
pub(super) struct Swimmer {
    swimming: bool,
    wet: bool,
    support: Option<Support>,
    /// A direct landing may see a coarse land tile before the local lake
    /// or even before the first frame with a tide. Never set for a V dive.
    pub(super) arriving: bool,
    /// Signed eye clearance at the last liquid contact, before a lid formed.
    pub(super) last_eye_m: Option<f32>,
    wake_in: f32,
    board_in: f32,
    stroke: f32,
}

/// Keep the old mean-water collision for the board. No second terrain query
/// is necessary except when a planetary impact can have drained the column.
pub(super) fn board_level(frame: &LocalFrame, size: Size, t: &crate::terrain::GroundSampler, x: f64, y: f64, bed: f32) -> f32 {
    let p = frame.to_body(DVec3::new(x, y, bed as f64)) / size.shape;
    if p.length_squared() >= size.radius_m * size.radius_m { return bed; }
    if !t.admits_sea(p.normalize()) { return bed; }
    datum(frame, size, p, bed).unwrap_or(bed)
}

// A positive tide can flood ground above the board's fixed, mean sea.
// Keep the signed datum even there, except in a drained impact basin.
pub(super) fn ice_datum(frame: &LocalFrame, size: Size, t: &Terrain, at: Vec3) -> Option<f32> {
    let p = frame.to_body(at.as_dvec3()) / size.shape;
    if t.dent().is_some() && !t.admits_sea(p.try_normalize()?) { return None; }
    datum(frame, size, p, at.z)
}

fn datum(frame: &LocalFrame, size: Size, p: DVec3, bed: f32) -> Option<f32> {
    // Solve the ray/ellipsoid intersection along the LOCAL vertical. Use
    // the conjugate form for the small root to avoid cancellation.
    let up = frame.axes.z_axis / size.shape;
    let d = p.dot(up);
    let r = size.radius_m * size.radius_m - p.length_squared();
    let disc = d * d + up.length_squared() * r;
    if disc < 0.0 || d <= 0.0 { return None; }
    Some(bed + (r / (d + disc.sqrt()).max(1e-6)) as f32)
}

#[derive(Clone, Copy)]
pub(super) struct Sea<'a> {
    pub body: &'a SystemBody,
    pub terrain: &'a Terrain,
    pub frame: &'a LocalFrame,
}

impl Sea<'_> {
    pub fn at(self, pos: Vec3) -> Option<Sample> {
        ocean::sample(self.body, self.terrain, self.frame.to_body(pos.as_dvec3()))
    }

    pub fn flow(self, s: Sample) -> Vec3 {
        (self.frame.axes.transpose() * s.velocity_mps).as_vec3()
    }

    pub fn hit(self, events: &mut Vec<Impact>, kind: Kind, surface: Vec3, relative: Vec3, mass: f32, radius: f32) {
        ocean::emit(events, Impact {
            kind, body: self.body.obj,
            point: self.frame.to_body(surface.as_dvec3()),
            velocity: self.frame.axes * relative.as_dvec3(),
            mass_kg: mass, radius_m: radius,
        });
    }
}

fn viscous(mu: f32) -> f32 {
    // Extra skin friction and entrained slush. Keep the control force finite
    // even in a very viscous mixture.
    (mu.max(0.001) * 1000.0).ln_1p().min(12.0) * 0.055
}

#[derive(Clone, Copy)]
struct Water {
    depth: f32,
    flow: Vec3,
    rho: f32,
    viscosity: f32,
    ice: f32,
    pressure: f32,
    air: f32,
}

impl Water {
    fn new(sea: Sea, s: Sample) -> Self {
        Self {
            depth: s.depth_m as f32,
            flow: sea.flow(s),
            rho: s.liquid.density_kg_m3,
            viscosity: s.liquid.viscosity_pa_s,
            ice: s.liquid.ice,
            pressure: s.pressure_pa, air: s.liquid.pressure_pa,
        }
    }

    /// The swimmer uses a stroke force and quadratic form drag. At rest in
    /// deep water only buoyancy and a small balancing kick remain. In the
    /// top metre a stronger scull maintains breathing height. Low density
    /// liquids need more work to stay afloat, high density ones less.
    fn speed(self, v: Vec3, cmd: &Cmd, pitch: f32, g: f32, stroke: f32) -> Vec3 {
        let (sy, cy) = cmd.yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let up = cmd.jump as i8 - cmd.duck as i8;
        let heading = Vec3::new(cy * cp, sy * cp, if up == 0 { sp } else { 0.0 });
        let mut wish = (heading * cmd.forward + Vec3::new(sy, -cy, 0.0) * cmd.side + Vec3::Z * up as f32).clamp_length_max(1.0);
        // Holding ascend should settle into a tread, not repeatedly launch
        // the player out of the water and take the swim controls away.
        if wish.z > 0.0 { wish.z *= ((self.depth - FLOAT_DEPTH) / 0.67).clamp(0.0, 1.0); }
        let rho = (self.rho / 1000.0).clamp(0.1, 3.0);
        let resistance = 1.0 + viscous(self.viscosity) + self.ice * 3.0;
        let thrust = if cmd.sprint { 3.65 } else if cmd.walk { 0.76 } else { 1.95 };
        let w = v - self.flow;
        let drive = wish * (thrust * (1.0 + 0.15 * stroke.sin()) * rho.sqrt());
        // Boyle compression applies to the lung fraction only. Use one
        // atmosphere for the breathing apparatus on near-vacuum worlds.
        let p0 = self.air.max(101_325.0);
        let gas = p0 / (p0 + (self.pressure - self.air).max(0.0));
        let body_density = 1.018 - 0.044 * gas;
        let immersed = (self.depth / (movement::HULL_HEIGHT * UNIT_M)).clamp(0.0, 1.0);
        let buoyancy = g * (rho * immersed / body_density - 1.0);
        // Diagonal input shortens the vertical vector but still requests
        // a dive. A partial tread here can hold Ctrl + forward at eye level.
        let active = if up < 0 { 1.0 } else { (wish.z.abs() * 1.55).clamp(0.0, 1.0) };
        let close = ((2.15 - self.depth) / 0.65).clamp(0.0, 1.0);
        let trim = close * (1.0 - active);
        let gentle = (g * (rho / body_density - 1.0)).clamp(-0.24, 0.34);
        // Treading and the weaker balancing kick at depth. The spring is
        // critically damped relative to water motion, not the global frame.
        let tread = (19.0 * (self.depth - FLOAT_DEPTH) - 6.15 * w.z).clamp(-5.0, 6.0);
        let target = gentle * (1.0 - active) * (1.0 - trim) + tread * trim;
        let kick = (target - buoyancy).clamp(-g * 1.6 - 4.0, g * 0.86 + 4.0);
        let next = w + (drive + Vec3::Z * (buoyancy + kick)) * TICK;
        // Backward drag update. Unlike an explicit v^2 step, this can't
        // reverse a high velocity on entry from a fall.
        let frontal = 0.105 + 0.074 * (1.0 - wish.length());
        let drag = 0.5 * self.rho * frontal * resistance / PLAYER_KG;
        self.flow + next / (1.0 + TICK * (drag * next.length() + 0.42 * resistance))
    }
}

/// When a lid forms around a swimmer, keep divers under it. Someone
/// treading water with their head clear can climb onto the new surface.
pub(super) fn clear_ice(p: &mut Player, world: &SandboxWorld, swim: &mut Swimmer) {
    let at = p.origin * UNIT_M;
    let half = movement::HULL_HALF * UNIT_M;
    let Some((bottom, top)) = world.ice_span(at, half) else { return };
    let height = if p.ducked { movement::HULL_HEIGHT_DUCK } else { movement::HULL_HEIGHT } * UNIT_M;
    // The unbroken surface can be appreciably below the new mean lid.
    // Classify a swimmer before the last wave disappears. Only use that
    // contact once. A diver rising against the ceiling must stay below it.
    let was_dry = swim.last_eye_m.take().map(|h| h >= -0.02);
    let eye = at.z + p.view_z() * UNIT_M;
    let reach = was_dry == Some(true) && top - eye < 0.72;
    if at.z >= top || (at.z + height <= bottom && !reach) { return; }
    let below = bottom - height - 0.006;
    let centre = Vec3::new(at.x, at.y, below + 0.5 * height);
    let inner = Vec3::new(half, half, 0.5 * height) - Vec3::splat(0.003);
    let diving = !was_dry.unwrap_or(eye >= top - 0.075)
        && world.terrain().and_then(|g| g.height(at.x, at.y)).is_some_and(|bed| below > bed)
        && !world.box_in_ground(centre, inner);
    p.origin.z = if diving { below } else { top + 0.004 } / UNIT_M;
    p.velocity.z = if diving { p.velocity.z.min(0.0) } else { p.velocity.z.max(0.0) };
}

/// A coarse tile can call a lakebed dry land. Once the collision grid
/// reveals water, its board datum is still mean sea level. A local tide
/// several metres below that datum would turn a landing into a free fall.
/// Finish the original placement at the actual surface once, before the
/// first step. Moving, changing modes or stepping deliberately cancels it.
fn resolve_arrival(sb: &mut Sandbox, world: &SandboxWorld, sea: Sea, sample: Option<Sample>, cmd: &Cmd) -> Option<Sample> {
    if cmd.forward != 0. || cmd.side != 0. || cmd.jump || cmd.duck || !sea.terrain.has_ocean {
        sb.swim.arriving = false;
        return sample;
    }
    let s = sample?;
    let feet = sb.player.origin * UNIT_M;
    // The visible terrain and the physics heightfield finish on different
    // ticks. A shallow intermediate tile may expose land more than once.
    if s.column_m <= FLOAT_DEPTH as f64 || world.ice_height(feet.x, feet.y).is_some() { return sample; }
    let level = feet.z + s.depth_m as f32;
    let z = level - FLOAT_DEPTH;
    if world.terrain().and_then(|t| t.height(feet.x, feet.y)).is_none_or(|bed| z < bed) { return sample; }
    sb.swim.arriving = false;
    sb.player.origin.z = z / UNIT_M;
    sb.prev_origin.z = sb.player.origin.z;
    sb.player.velocity.z = sea.flow(s).z / UNIT_M;
    sb.player.ground = None;
    sb.swim.wet = true;
    info!("water: resolved arriving swimmer at {:.3} m below the local surface", level - z);
    sea.at(sb.player.origin * UNIT_M)
}

// Only carry a free swimmer across a discontinuous change of the
// astronomical clock. Leave normal waves, impacts and dry jumps to
// the controller. The test for discontinuity matches ocean drift.
struct Support {
    jd: f64,
    tide_m: f64,
}

impl Support {
    fn shift(&self, jd: f64, tide_m: f64, metres_per_up: f64) -> Option<f32> {
        if (jd - self.jd).abs() * 86_400. <= 10. || metres_per_up <= 0. { return None; }
        let dz = ((tide_m - self.tide_m) / metres_per_up) as f32;
        (dz.is_finite() && dz.abs() > 0.01).then_some(dz)
    }
}

fn carry_swimmer(p: &mut Player, world: &mut SandboxWorld, dz: f32) -> f32 {
    use movement::MoveWorld;
    let from = p.origin;
    let to = from + Vec3::Z * (dz / UNIT_M);
    let trace = Tracer { world }.trace(from, to, p.ducked);
    if trace.start_solid { return 0.; }
    p.origin = trace.end;
    if trace.hit.is_some() && p.velocity.z * dz > 0. {
        p.velocity.z = 0.;
    }
    p.fall_velocity = 0.;
    (p.origin.z - from.z) * UNIT_M
}

fn follow_clock(sb: &mut Sandbox, world: &mut SandboxWorld, body: &SystemBody, terrain: &Terrain) {
    let Some(old) = sb.swim.support.take() else { return };
    let Some(sea) = terrain.sea.as_deref() else { return };
    if sea.julian_day() == old.jd { return; }
    let feet = sb.player.origin * UNIT_M;
    if sb.player.on_ground() || world.ice_height(feet.x, feet.y).is_some() { return; }
    let Some(dir) = body.from_drawn(world.frame.to_body(feet.as_dvec3())).try_normalize() else { return };
    // The tide is in catalogue metres along the reference sphere's
    // radius. Project the hull's local vertical through the same shape.
    let rate = dir.dot(body.from_drawn(world.frame.axes.z_axis));
    let Some(dz) = old.shift(sea.julian_day(), sea.datum_at(dir), rate) else { return };
    // Sweep the whole hull. A receding tide may leave no sample at
    // all, but the seabed, props and bridges must still stop the move.
    let distance = carry_swimmer(&mut sb.player, world, dz);
    sb.prev_origin.z = sb.player.origin.z;
    info!("water: clock jump moved swimmer {distance:.3} m for a tide change of {dz:.3} m");
}

pub(super) fn move_player(sb: &mut Sandbox, world: &mut SandboxWorld, b: &SystemBody, terrain: &Terrain, cmd: &Cmd) -> movement::Events {
    follow_clock(sb, world, b, terrain);
    let sea = Sea { body: b, terrain, frame: &world.frame };
    let mut sample = terrain.has_ocean.then(|| sea.at(sb.player.origin * UNIT_M)).flatten();
    if sb.swim.arriving {
        sample = resolve_arrival(sb, world, sea, sample, cmd);
    }
    let feet = sb.player.origin * UNIT_M;
    let v = sb.player.velocity * UNIT_M;
    let mut vars = sb.vars;
    let swim = &mut sb.swim;
    swim.wake_in = (swim.wake_in - TICK).max(0.0);
    let lid = world.ice_height(feet.x, feet.y);
    swim.last_eye_m = sample.filter(|s| lid.is_none() && s.depth_m >= 0.)
        .map(|s| sb.player.view_z() * UNIT_M - s.depth_m as f32);
    if let Some(z) = lid.filter(|z| feet.z >= *z - 0.01) {
        swim.swimming = false;
        swim.wet = false;
        if feet.z - z < 0.035 {
            vars.friction *= 0.14;
            vars.accelerate *= 0.22;
        }
        return movement::player_move(&mut sb.player, cmd, &vars, &mut Tracer { world }, TICK);
    }
    if let Some(s) = sample {
        let fluid = Water::new(sea, s);
        let h = fluid.depth;
        let across = v - fluid.flow;
        let surface = feet + Vec3::Z * h;
        if let Some(kind) = swim.crossing(h, across.z).filter(|_| lid.is_none()) {
            sea.hit(&mut sb.water_events, kind, surface, across, PLAYER_KG, 0.25);
        }
        // Hysteresis keeps a wave trough from changing the controls twice
        // in a tick. In deeper water a fast fall is arrested before the
        // next hull sweep, even if this tick crosses the whole surface.
        let crossing = h < 0.0 && h - across.z * TICK > 0.0;
        if h > 0.0 || crossing {
            let ratio = (h / FLOAT_DEPTH).clamp(0.0, 1.0);
            let was_swimming = swim.swimming;
            // Walk while the bottom can take a stride. Transition near
            // chest depth. In shallower surf, trying to swim forward while
            // the hull is still on sand would pin the player in place.
            let entry = if was_swimming { 0.76 } else { 0.92 } * FLOAT_DEPTH;
            swim.swimming = h > entry && s.column_m > entry as f64;
            if swim.swimming {
                if lid.is_none() && let Some(state) = terrain.sea.as_deref()
                    && let Some(dir) = b.from_drawn(world.frame.to_body(feet.as_dvec3())).try_normalize() {
                    swim.support = Some(Support { jd: state.julian_day(), tide_m: state.datum_at(dir) });
                }
                if lid.is_none() && across.truncate().length() > 0.35 && h < 1.55 && swim.wake_in == 0.0 {
                    sea.hit(&mut sb.water_events, Kind::Wake, surface, across, PLAYER_KG, 0.30);
                    swim.wake_in = (0.32 / across.length()).clamp(0.07, 0.31);
                }
                swim.stroke = (swim.stroke + TICK * if cmd.sprint { 7.8 } else { 5.6 }).rem_euclid(std::f32::consts::TAU);
                let velocity = fluid.speed(v, cmd, sb.pitch, sb.gravity, swim.stroke);
                movement::swim_move(&mut sb.player, cmd, &vars, &mut Tracer { world }, velocity, TICK);
                return movement::Events::default();
            }
            // Wading keeps the normal step, hull, jump and slope tests. The
            // immersed share limits stride and lets a current push the legs.
            let share = ratio * (fluid.rho / 1000.0).sqrt();
            let pace = (1.0 + share * (1.3 + viscous(fluid.viscosity) + fluid.ice * 4.0)).recip();
            vars.walk_speed *= pace;
            vars.run_speed *= pace * pace.sqrt();
            vars.slow_speed *= pace;
            vars.jump_power *= pace.sqrt();
            vars.gravity *= (1.0 - 0.68 * share).max(0.25);
            let swept = ((h - across.z.min(0.0) * TICK).min(s.column_m as f32) / 1.37).clamp(0.0, 1.0);
            let drag = 0.5 * fluid.rho * 0.28 * swept / PLAYER_KG;
            let velocity = fluid.flow + across / (1.0 + TICK * drag * across.length());
            sb.player.velocity = velocity / UNIT_M;
            if !sb.player.on_ground() { sb.player.fall_velocity = -sb.player.velocity.z; }
        } else {
            swim.swimming = false;
        }
    } else {
        swim.swimming = false;
        swim.wet = false;
    }
    movement::player_move(&mut sb.player, cmd, &vars, &mut Tracer { world }, TICK)
}

impl Swimmer {
    // A cavity opening under a plunging body can briefly uncover its feet.
    // That cannot be an exit while still moving into the water. Wait for
    // outward motion before arming a second entry. Even a slow retreat
    // rearms the gate, but only a crossing with momentum throws spray.
    fn crossing(&mut self, depth: f32, relative_z: f32) -> Option<Kind> {
        if self.wet {
            if depth < -0.02 && relative_z >= 0. {
                self.wet = false;
                return (relative_z > 0.2).then_some(Kind::Exit);
            }
        } else if depth > 0.015 {
            self.wet = true;
            return (relative_z < -0.2).then_some(Kind::Entry);
        }
        None
    }

    pub fn step(&self, left: bool, p: &Player, world: &SandboxWorld, body: &SystemBody, terrain: &Terrain, events: &mut Vec<Impact>) -> bool {
        if !self.wet || world.ice_height(p.origin.x * UNIT_M, p.origin.y * UNIT_M).is_some() { return false; }
        let sea = Sea { body, terrain, frame: &world.frame };
        let v = p.velocity * UNIT_M;
        let side = Vec3::Z.cross(v).normalize_or_zero() * if left { 0.12 } else { -0.12 };
        let foot = p.origin * UNIT_M + side;
        let Some(s) = sea.at(foot).filter(|s| s.depth_m > 0.0) else { return false };
        let thrust = 0.9 + v.length() * 0.36;
        sea.hit(events, Kind::Splash, foot + Vec3::Z * s.depth_m as f32, v - sea.flow(s) - Vec3::Z * thrust, 7.0, 0.11);
        true
    }
}

pub(super) fn board_wake(sb: &mut Sandbox, world: &SandboxWorld, body: &SystemBody, terrain: &Terrain, pos: Vec3, vel: Vec3, dt: f32) {
    sb.swim.support = None;
    if !terrain.has_ocean || world.ice_height(pos.x, pos.y).is_some() { return; }
    sb.swim.board_in = (sb.swim.board_in - dt).max(0.0);
    if sb.swim.board_in > 0.0 || vel.length_squared() < 0.12 { return; }
    let sea = Sea { body, terrain, frame: &world.frame };
    if let Some(s) = sea.at(pos).filter(|s| (-0.22..1.0).contains(&s.depth_m)) {
        sea.hit(&mut sb.water_events, Kind::Wake, pos + Vec3::Z * s.depth_m as f32, vel - sea.flow(s), 65.0, 0.15);
        sb.swim.board_in = (0.36 / vel.length()).clamp(0.06, 0.24);
    }
}

pub(super) fn report(world: &mut World) {
    let mut bodies = world.query::<(&SystemBody, &Terrain)>();
    let sb = world.resource::<Sandbox>();
    let Some(w) = &sb.world else { info!("water: no sandbox world"); return };
    let Some((body, terrain)) = bodies.iter(world).find(|(b, _)| b.obj == w.frame.obj) else { return };
    let sea = Sea { body, terrain, frame: &w.frame };
    let feet = sb.player.origin * UNIT_M;
    if let Some(keys) = world.get_resource::<super::WalkInput>() {
        info!("water input: forward {:.2} side {:.2} dive {} ascend {} sprint {}",
            keys.forward, keys.side, keys.duck, keys.jump, keys.sprint);
    }
    if let Some(a) = world.get_resource::<super::weapons::Arsenal>() {
        info!("water player: health {} grounded {}", a.health, sb.player.on_ground());
    }
    if let Some(lid) = w.ice_height(feet.x, feet.y) {
        info!("water: solid ice {:.3} m below feet", feet.z - lid);
    }
    if let Some(s) = sea.at(feet) {
        let view = sea.at(sb.eye);
        let vd = view.map_or(f64::NAN, |x| x.depth_m);
        let p = view.map_or(s.pressure_pa, |x| x.pressure_pa);
        info!("water: swim {} feet {:.3} m eye {:.3} m column {:.3} m pressure {:.1} Pa speed {:.3} m/s vertical {:.3} m/s", sb.swim.swimming, s.depth_m, vd, s.column_m, p, sb.player.velocity.length() * UNIT_M, sb.player.velocity.z * UNIT_M);
    } else {
        info!("water: dry");
    }
    for prop in w.props() {
        let Some((at, v)) = w.motion(prop.id) else { continue };
        if let Some(s) = sea.at(at) {
            info!("water: prop {} {:?} centre depth {:.3} m immersed {:.3} speed {:.3} m/s vertical {:.3} m/s", prop.id, prop.surface, s.depth_m, prop.immersion(), v.length(), v.z);
        }
    }
}


/// Find the first change of medium in front of an eye, stopping at the
/// nearest solid. A downward ray from land may not have a sample until it
/// reaches the coast. Refine that crossing too, not just a change of sign.
pub(super) fn crossing(sea: Sea, eye: Vec3, dir: Vec3, range: f32) -> Option<(f32, Sample, bool)> {
    boundaries(sea, eye, dir, range, sea.at(eye)).next()
}

// A grazing trajectory can leave one crest, travel through air and then
// enter another. Keep both sides of each bracket so the next search starts
// on the correct side even when the refined root rounds back onto a wave.
fn boundaries(sea: Sea<'_>, eye: Vec3, dir: Vec3, range: f32, last: Option<Sample>) -> impl Iterator<Item = (f32, Sample, bool)> + '_ {
    medium_changes(range, last, move |d| sea.at(eye + dir * d), |s| s.depth_m as f32)
}

fn medium_changes<T: Copy>(
    range: f32, mut last: Option<T>, sample: impl Fn(f32) -> Option<T>, depth: impl Fn(T) -> f32 + Copy,
) -> impl Iterator<Item = (f32, T, bool)> {
    let submerged = move |s: Option<T>| s.is_some_and(|s| depth(s) > 0.0);

    let mut t = 0.0_f32;
    std::iter::from_fn(move || {
        let below = submerged(last);
        while t < range {
            // A 40 cm wet chord can halve a pistol round's speed. Retain
            // this precision through the whole firing range, including
            // shots over a crest at the far end. Grow only beyond it.
            let dt = last.map_or(0.24, |s| (depth(s).abs() * 0.52).clamp(0.14, 2.5));
            let mut lo = t;
            t = (t + dt.max((t - 100.0) * 0.012)).min(range);
            let prev = last;
            last = sample(t);
            if submerged(last) == below { continue; }
            let mut hi = t;
            let mut wet = if below { prev } else { last };
            for _ in 0..10 {
                let m = (lo + hi) * 0.5;
                let tap = sample(m);
                let immersed = submerged(tap);
                if immersed { wet = tap; }
                if immersed == below { lo = m } else { hi = m }
            }
            return Some(((lo + hi) * 0.5, wet?, below));
        }
        None
    })
}

pub(super) fn shot(
    sea: Sea, events: &mut Vec<Impact>, trails: &mut Vec<Trail>, eye: Vec3,
    dir: Vec3, range: f32, kind: super::weapons::Kind,
) -> f32 {
    use super::weapons::Kind as Gun;
    let (mass, radius, speed) = match kind {
        Gun::Crowbar => (1.6, 0.033, 9.0),
        Gun::Shotgun => (0.0035, 0.0041, 388.0),
        Gun::Smg => (0.0075, 0.0045, 410.0),
        _ => (0.008, 0.0045, 351.0),
    };
    let start = sea.at(eye);
    let melee = kind == Gun::Crowbar;
    let mut v = speed;
    let mut wet = start.filter(|s| s.depth_m > 0.0);
    let mut from = 0.0;
    let mut immersed = |v: f32, a: f32, b: f32, sample: Sample| {
        if melee { return speed * 0.6; }
        // A slushy skin can have a very different viscosity to the fluid
        // beneath it. Take the bulk properties along the immersed chord.
        let mid = sea.at(eye + dir * ((a + b) * 0.5)).unwrap_or(sample).liquid;
        let drag = Resistance::new(mid.density_kg_m3, mid.viscosity_pa_s, radius, mass);
        let source = Impact {
            kind: Kind::Shot, body: sea.body.obj, point: sea.frame.to_body((eye + dir * a).as_dvec3()),
            velocity: sea.frame.axes * dir.as_dvec3() * v as f64, radius_m: radius, mass_kg: mass,
        };
        if let Some(mut trail) = Trail::new(source, drag, sample.velocity_mps, mid, sample.depth_m as f32,
            sample.pressure_pa, b - a) {
            // Inclined shots can follow the slope of a crest. Stop the
            // rising bubbles at the actual waterline of this wet segment.
            if let Some(end) = sea.at(eye + dir * (a + trail.span())) {
                trail.set_end_depth(end.depth_m as f32);
            }
            trail.emit(trails);
        }
        drag.speed(v, b - a)
    };
    for (distance, sample, leaving) in boundaries(sea, eye, dir, range, start) {
        if leaving {
            v = immersed(v, from, distance, wet.unwrap_or(sample));
            if v < 0.85 { return 0.0; }
        }
        if sample.liquid.ice < 0.965 {
            let kind = if melee { Kind::Splash } else { Kind::Shot };
            sea.hit(events, kind, eye + dir * distance, dir * v - sea.flow(sample), mass, radius);
        }
        from = distance;
        wet = (!leaving).then_some(sample);
    }
    if let Some(sample) = wet { v = immersed(v, from, range, sample); }
    v / speed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocean_time_jump_changes_support_only_across_a_discontinuity() {
        let old = Support { jd: 2_460_000., tide_m: 11. };
        // Ordinary play, a fast wave, a clock jump over slack tide and a
        // malformed local projection cannot move the player this way.
        assert_eq!(old.shift(old.jd + 1. / 86_400., -7., 1.), None);
        assert_eq!(old.shift(old.jd, 9., 1.), None);
        assert_eq!(old.shift(old.jd + 1., 11.002, 1.), None);
        assert_eq!(old.shift(old.jd + 0.25, -1., 0.), None);
        assert_eq!(old.shift(old.jd + 0.25, -1., 0.5), Some(-24.));
        assert_eq!(old.shift(old.jd - 0.25, 17., 1.5), Some(4.));
    }

    #[test]
    fn ocean_time_jump_sweeps_to_the_bed_without_imparting_fall_speed() {
        use crate::sandbox::{ObjectRef, TerrainGrid};
        let frame = LocalFrame::at(ObjectRef::Body(0), DVec3::ONE, DVec3::Z * 6.37e6);
        let mut world = SandboxWorld::new(frame, TICK);
        world.set_terrain(TerrainGrid { n: 33, cell: 1., heights: vec![-1.; 33 * 33] });
        let mut p = Player::at(Vec3::Z * (7. / UNIT_M));
        p.velocity = Vec3::new(16., 0., -14.);
        let drop = carry_swimmer(&mut p, &mut world, -24.);
        assert!((-8.001..-7.96).contains(&drop), "{drop}");
        assert_eq!(p.velocity, Vec3::X * 16.);
        assert_eq!(p.fall_velocity, 0.);
        let rise = carry_swimmer(&mut p, &mut world, 5.);
        assert!((rise - 5.).abs() < 0.001);
    }

    fn ocean(depth: f32) -> Water {
        Water { depth, flow: Vec3::ZERO, rho: 1026.0, viscosity: 0.001, ice: 0.0, pressure: 101_325.0 + 10_000.0 * depth, air: 101_325.0 }
    }

    #[test]
    fn ocean_falling_through_a_cavity_is_one_entry() {
        let mut swimmer = Swimmer::default();
        assert_eq!(swimmer.crossing(0.04, -2.89), Some(Kind::Entry));
        for (depth, v) in [(-0.11, -3.09), (0.02, -3.15), (-0.08, -3.22), (0.04, -3.23), (1.34, -1.9)] {
            assert_eq!(swimmer.crossing(depth, v), None);
        }
        assert_eq!(swimmer.crossing(-0.12, 1.53), Some(Kind::Exit));
        assert_eq!(swimmer.crossing(0.031, -1.5), Some(Kind::Entry));
        assert_eq!(swimmer.crossing(-0.031, 0.02), None);
        assert_eq!(swimmer.crossing(0.1, -1.0), Some(Kind::Entry));
    }

    #[test]
    fn ocean_tread_water_then_dive_and_surface() {
        let mut depth = 1.25;
        let mut v = -Vec3::Z * 0.8;
        for (ticks, cmd, expected) in [
            (240, Cmd::default(), 1.08..=1.10),
            (180, Cmd { duck: true, ..default() }, 3.0..=5.5),
            (600, Cmd { jump: true, ..default() }, 1.08..=1.10),
        ] {
            for t in 0..ticks {
                v = ocean(depth).speed(v, &cmd, 0.0, 9.81, t as f32 * 0.1);
                depth -= TICK * v.z;
                if cmd.jump { assert!(depth > 0.65, "launched out of the water at {depth}"); }
            }
            assert!(expected.contains(&depth), "{cmd:?} {depth} {v:?}");
        }
    }

    #[test]
    fn ocean_diagonal_dive_clears_the_surface_before_treading() {
        let mut depth = FLOAT_DEPTH;
        let mut v = Vec3::X * 1.5;
        let cmd = Cmd { duck: true, forward: 1.0, ..default() };
        for i in 0..150 {
            v = ocean(depth).speed(v, &cmd, 0.01, 9.81, i as f32 * 0.1);
            depth -= TICK * v.z;
        }
        assert!(depth > 2.25 && v.x > 0.5 && v.z < -0.5, "{depth} {v:?}");
    }

    #[test]
    fn ocean_current_density_pressure_and_slush_change_a_swim() {
        let s = ocean(4.0);
        let pace = |s: Water, sprint| {
            let mut v = Vec3::ZERO;
            for _ in 0..320 {
                v = s.speed(v, &Cmd { forward: 1.0, sprint, ..default() }, 0.0, 9.81, 0.0);
            }
            v
        };
        let normal = pace(s, false);
        assert!((1.1..1.8).contains(&normal.x));
        assert!(pace(s, true).x > normal.x);
        assert!(pace(Water { flow: Vec3::X * 0.42, ..s }, false).x > normal.x + 0.4);
        assert!(pace(Water { viscosity: 0.5, ice: 0.2, ..s }, false).x < normal.x * 0.8);
        let fresh = Water { rho: 1000.0, ..s };
        assert!(pace(Water { pressure: 5.0e6, ..fresh }, false).z < pace(fresh, false).z);
    }

    #[test]
    fn ocean_grazing_shot_resolves_multiple_wet_chords_at_full_range() {
        for sign in [-1.0_f32, 1.0] {
            let wave = |d: f32| Some(sign * (0.19 - (d - 71.43).abs().min((d - 77.11).abs())).max(-0.48));
            let crossings: Vec<_> = medium_changes(78., wave(0.), wave, |z| z).collect();
            assert_eq!(crossings.len(), 4);
            for ((d, sample, out), target) in crossings.into_iter().zip([71.24, 71.62, 76.92, 77.30]) {
                assert!((d - target).abs() < 0.001 && sample > 0.);
                assert_eq!(out, (target == 71.62 || target == 77.30) == (sign > 0.));
            }
        }
        let beach = |d: f32| (d > 57.23 && d < 57.56).then_some(0.12_f32);
        let crossings: Vec<_> = medium_changes(78., None, beach, |z| z).collect();
        assert_eq!(crossings.len(), 2);
        assert!((crossings[1].0 - crossings[0].0 - 0.33).abs() < 0.001);
    }

    #[test]
    fn ocean_penetration_depends_on_ballistics_and_density() {
        let share = |rho, mu, length| Resistance::new(rho, mu, 0.0045, 0.008).speed(351.0, length) / 351.0;
        assert_eq!(share(1000.0, 0.001, 0.0), 1.0);
        let wet = share(1000.0, 0.001, 1.0);
        assert!((0.1..0.2).contains(&wet));
        assert!(share(450.0, 0.001, 1.0) > wet);
        assert!(share(1000.0, 0.001, 3.0) < 0.01);
        assert!(share(1000.0, 4.0, 1.0) < wet * 0.8);
        assert_eq!(share(1000.0, 4.0, 5.0), 0.0);
        let drag = Resistance::new(1000.0, 0.015, 0.0045, 0.008);
        let half = drag.speed(351.0, 0.5);
        let split = drag.speed(half, 0.5) / 351.0;
        assert!((split - share(1000.0, 0.015, 1.0)).abs() < 1e-6);
    }
}
