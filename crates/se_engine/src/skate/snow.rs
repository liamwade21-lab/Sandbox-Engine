//! Read completed Skate 3 ticks. Each wheel follows its own physical
//! contact. Pushing, braking and walking use the shoe bones in the pose.

use super::*;
use crate::sandbox::snow::{sole_point, spray::Spray};
use crate::terrain::snow::{self, Foot, SnowSurface, Tracks, Trail};

#[derive(Default)]
pub(crate) struct Contacts {
    shoes: [Option<(usize, usize)>; 2],
    wheels: [Option<Trail>; 4],
    brake: Option<Trail>,
    last_roll: u64,
    last_foot: u64,
    last_left: bool,
    walked_from: Option<DVec3>,
    landing: u64,
    pub(super) cover: f32,
    pub(crate) sound: Option<(bool, f32, f32, f32)>,
}

impl Contacts {
    pub(super) fn new(sim: &Sim) -> Self {
        let bone = |name: &str| sim.skeleton().bone_names.iter().position(|s| s.eq_ignore_ascii_case(name));
        let shoes = ["LEFT", "RIGHT"].map(|side| Some((bone(&format!("{side}FOOT"))?, bone(&format!("{side}TOEBASE"))?)));
        Self { shoes, ..default() }
    }
}

/// Return the planted shoe, in the local collision frame. A held board
/// and the rider's other shoe may be well above the ground.
fn shoe(sk: &Skater, world: &SandboxWorld, walking: bool) -> Option<(bool, Vec3, Vec3)> {
    sk.snow.shoes.iter().enumerate().filter_map(|(i, bones)| {
        let (ankle, toe) = (*bones)?;
        let ankle = sk.to_frame(world, sk.sim.bone_position(ankle)?);
        let toe = sk.to_frame(world, sk.sim.bone_position(toe)?);
        let mid = ankle.midpoint(toe);
        let point = sole_point(world, mid)?;
        let gap = mid.z - point.z;
        if !(-0.11..=0.25).contains(&gap) {
            return None;
        }
        let left = i == 0;
        if walking && sk.snow.last_foot > 0 && left == sk.snow.last_left {
            return None;
        }
        Some((gap, left, point, toe - ankle))
    }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, left, point, dir)| (left, point, dir))
}

pub(super) fn tick(sk: &mut Skater, world: &SandboxWorld, surface: SnowSurface, tracks: &mut Tracks, spray: &mut Spray) {
    let e = sk.sim.events();
    sk.snow.cover = 0.0;
    let walking = matches!(e.state.as_str(), "BipedGround" | "OffBoardPushing");
    if !walking {
        sk.snow.walked_from = None;
        sk.snow.last_foot = 0;
    }
    if !surface.terrain.has_snow() || e.airborne || e.grinding || e.state == "BipedAir" {
        sk.snow.wheels.fill(None);
        sk.snow.brake = None;
        return;
    }
    if e.landed {
        sk.snow.landing = e.tick + 5;
    }
    let landing = sk.snow.landing >= e.tick;
    let mut moved = 0;
    let mut touching = 0;
    if !walking {
        for (i, wheel) in sk.sim.wheel_contacts().into_iter().enumerate() {
            let spot = wheel.and_then(|pos| {
                let contact = sk.to_frame(world, pos);
                let p = sole_point(world, contact)?;
                let here = world.frame.to_body(p.as_dvec3());
                ((p.z - contact.z).abs() <= 0.079).then_some((surface.at(here)?, here))
            });
            let Some((spot, here)) = spot else {
                sk.snow.wheels[i] = None;
                continue;
            };
            touching += 1;
            let width = if sk.sliding { 0.032 } else { 0.016 };
            let pressure = if landing { (0.80 + sk.fall_speed * 0.09).min(1.35) } else if sk.sliding { 0.90 } else { 0.56 };
            if sk.snow.wheels[i].is_none() || landing {
                surface.pad(tracks, spot, world.frame.axes.x_axis, Vec2::splat(width * 1.35), width, pressure);
            }
            let trail = sk.snow.wheels[i].get_or_insert_default();
            let rolled = trail.drag(tracks, surface, spot, width, pressure);
            moved += rolled as usize;
            if landing || (rolled && e.ground_speed > 2.5 && (e.tick + 3 * i as u64) % 12 == 0) {
                let strength = if landing { 0.77 } else if sk.sliding { 0.44 } else { 0.19 };
                spray.kick(surface, here, width, strength * spot.amount, world.gravity);
            }
            sk.snow.cover = sk.snow.cover.max(spot.amount);
        }
    } else {
        sk.snow.wheels.fill(None);
    }
    // The animation latch is not sent by every stance. The brake
    // button is also mapped by keyboard controls and scripted rides.
    let braking = touching > 0 && e.ground_speed > 0.3 && (sk.braking || sk.ctl.pad.buttons & buttons::B != 0);
    let sliding = braking || sk.sliding;
    if sk.snow.cover > 0.0 && (landing || moved > 0 && e.tick >= sk.snow.last_roll + if sliding { 10 } else { 16 }) {
        let gain = if landing { 0.51 } else if sliding { 0.23 } else { (0.045 * e.ground_speed).min(0.14) };
        sk.snow.sound = Some((e.tick % 3 == 0, sk.snow.cover, gain, if landing { 0.78 } else { 0.69 + 0.03 * e.ground_speed.min(10.0) }));
        sk.snow.last_roll = e.tick;
        sk.snow.landing = 0;
        if snow::trace() {
            info!("snow: skate {touching} wheels at tick {} speed {:.2} landing {landing} sliding {sliding}", e.tick, e.ground_speed);
        }
    }
    if !braking {
        sk.snow.brake = None;
    }
    // The sound curve can stay high throughout a dismount and low for
    // an entire walk. Require travel under the rider, not a held flag.
    let rider = walking.then(|| world.frame.to_body(sk.rider(world).0.as_dvec3()));
    let step = rider.is_some_and(|pos| {
        let from = *sk.snow.walked_from.get_or_insert(pos);
        let stride = if e.footstep > 0.0 { 0.50 } else { 0.68 };
        let delta = world.frame.axes.transpose() * (pos - from);
        delta.truncate().length() >= stride && e.tick >= sk.snow.last_foot + 17
    });
    if !step && !e.push_plant && !braking {
        return;
    }
    let Some((left, point, dir)) = shoe(sk, world, walking) else {
        sk.snow.brake = None;
        return;
    };
    if step {
        sk.snow.walked_from = rider;
    }
    let Some(spot) = surface.at(world.frame.to_body(point.as_dvec3())) else {
        sk.snow.brake = None;
        return;
    };
    sk.snow.cover = sk.snow.cover.max(spot.amount);
    let brake_down = braking && sk.snow.brake.is_none();
    if braking {
        sk.snow.brake.get_or_insert_default().drag(tracks, surface, spot, 0.057, 0.81);
    }
    if step || e.push_plant || brake_down {
        let foot = Foot { left, dir: spot.dir, forward: world.frame.axes * dir.as_dvec3(), force: if step { 0.85 } else { 1.02 } };
        tracks.press(surface.body, surface.terrain.proc.seed, foot);
        spray.kick(surface, world.frame.to_body(point.as_dvec3()), 0.06, 0.38 * spot.amount, world.gravity);
        sk.snow.sound = Some((left, spot.amount, 0.39, 1.04));
        if step {
            sk.snow.last_foot = e.tick;
            sk.snow.last_left = left;
        }
        if snow::trace() {
            info!("snow: skate shoe at tick {} left {left} walking {walking} braking {braking}", e.tick);
        }
    }
}
