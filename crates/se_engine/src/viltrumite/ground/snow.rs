//! Follow the walk blend's left and right foot events. The actual drawn
//! sole supplies both the centre and the toe direction, including when he
//! turns or runs backwards. Never use the chase camera as a contact.

use super::*;
use crate::sandbox::Sandbox;
use crate::terrain::snow::{self, Foot, SnowSurface};
use crate::viltrumite::{State, hero::Pose, sound::air_share};

#[derive(Default)]
pub(in crate::viltrumite) struct SnowGait {
    body: Option<ObjectRef>,
    phase: f32,
    feet: Option<Feet>,
    on_ground: bool,
    moving: bool,
}

fn crossed(previous: f32, phase: f32) -> Option<usize> {
    if phase < previous {
        Some(0)
    } else if previous < 0.5 && phase >= 0.5 {
        Some(1)
    } else {
        None
    }
}

pub(super) fn contacts(hero: &mut Hero, body: Option<&(BodyInfo, DVec3)>, solids: Option<&Solids>, feet: Option<Feet>, sb: &mut Sandbox) {
    let Some((b, local)) = body.filter(|_| !hero.carried) else {
        hero.snow_gait = SnowGait::default();
        return;
    };
    let phase = hero.director.phase();
    let on_ground = hero.state.on_foot();
    let speed = hero.readout.speed as f32;
    let moving = hero.state == State::Grounded && matches!(hero.director.pose, Pose::Walk | Pose::Run | Pose::Sprint) && speed > 0.25;
    let now = SnowGait { body: Some(b.obj), phase, feet: feet.filter(|_| on_ground), on_ground, moving };
    let prev = std::mem::replace(&mut hero.snow_gait, now);
    let Some(terrain) = b.terrain.filter(|t| t.has_snow() && prev.body == Some(b.obj)) else { return };
    let landing = on_ground && !prev.on_ground;
    let push = prev.on_ground && matches!(hero.state, State::Jump | State::Flight | State::Hover);
    let step = (moving && prev.moving).then(|| crossed(prev.phase, phase)).flatten();
    if !landing && !push && step.is_none() {
        return;
    }
    let Some(feet) = (if push { prev.feet } else { feet }) else { return };
    // The capsule may be supported by a roof even if a foot hangs over
    // the edge. At takeoff the capsule has already left its support.
    if !push {
        let ground = support_height(b, *local, None, 0.0);
        if with_roof(ground, solids, *local, tune::STAND_M).radial > ground.radial {
            return;
        }
    }
    let surface = SnowSurface { body: b.obj, terrain, shape: b.shape * (b.radius / terrain.radius) };
    let gravity = (hero.readout.gravity_g as f32).max(0.01).powf(0.18).clamp(0.63, 1.18);
    let run = (speed / 9.0).min(1.0);
    let (kind, load, gain, pitch) = if landing {
        let hard = hero.state == State::HardLanding;
        ("landing", if hard { 1.67 } else { 1.27 }, 0.61, if hard { 0.66 } else { 0.82 })
    } else if push {
        ("push", 1.20, 0.42, 1.03)
    } else {
        ("step", 0.9 + 0.36 * run, 0.24 + 0.22 * run, 0.91 + 0.23 * run)
    };
    let mut cover = 0.0_f32;
    for (i, pts) in feet.pts.iter().enumerate() {
        if step.is_some_and(|k| k != i) {
            continue;
        }
        let heel = pts[..4].iter().copied().sum::<DVec3>() / 4.0;
        let toe = pts[4..].iter().copied().sum::<DVec3>() / 4.0;
        let centre = heel.midpoint(toe);
        let Some(spot) = surface.at(centre) else { continue };
        let terrain_height = support_height(b, centre, None, 0.0);
        if terrain_height.level.is_none() || with_roof(terrain_height, solids, centre, 0.0).radial > terrain_height.radial {
            continue;
        }
        let forward = (toe - heel).normalize_or(b.orient.inverse() * hero.rot * DVec3::NEG_Z);
        let foot = Foot { dir: spot.dir, forward, left: i == 0, force: (gravity * load).min(1.7) };
        sb.tracks.press(b.obj, terrain.proc.seed, foot);
        if (push || landing || speed > 4.0) && crate::sandbox::enabled() {
            let strength = if landing { 1.18 } else if push { 0.88 } else { 0.46 };
            let at = centre.normalize_or(spot.dir) * terrain_height.radial;
            sb.spray.kick(surface, at, 0.067, strength * spot.amount, hero.readout.gravity_g as f32 * 9.81);
        }
        cover = cover.max(spot.amount);
    }
    if cover > 0.0 {
        if snow::trace() {
            bevy::log::info!("snow: Viltrumite {kind} phase {phase:.3} speed {speed:.2}");
        }
        // The hero's sounds fade with local air pressure, even at ground level.
        sb.crunch(step == Some(0) || push, cover, gain * air_share(hero.flow.air.pressure_pa), pitch, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foot_events_cross_once_per_half_cycle() {
        let sequence = [0.27, 0.45, 0.5, 0.5, 0.89, 0.02, 0.21, 0.36, 0.68, 0.99, 0.0];
        let feet: Vec<_> = sequence.windows(2).filter_map(|p| crossed(p[0], p[1])).collect();
        assert_eq!(feet, [1, 0, 1, 0]);
    }
}
