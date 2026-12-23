//! Stamp at the movement tick, before interpolation or another physics tick
//! changes the support. A crunch and a depression are the same contact.

use super::*;
use crate::terrain::snow::{Foot, SnowSurface};
pub(crate) mod spray;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Step,
    PushOff,
    Land(f32),
}

pub(crate) fn sole_point(world: &SandboxWorld, sole: Vec3) -> Option<Vec3> {
    let origin = sole + Vec3::Z * 0.16;
    let cast = |p| world.ray(p, Vec3::NEG_Z, 0.61, None);
    // A vertical ray exactly on a height field edge can miss both
    // triangles. Retry just inside a face, keeping the stamp centred.
    // Never retry through a prop, a roof or a steep face.
    let hit = cast(origin).or_else(|| cast(origin + Vec3::new(0.001, 0.0005, 0.0)))?;
    (hit.met == Met::Ground && hit.normal.z >= movement::WALKABLE_Z).then(|| sole.with_z(hit.point.z))
}

pub(super) fn contact(sb: &mut Sandbox, world: &SandboxWorld, b: &SystemBody, t: &Terrain, action: Action) -> f32 {
    let player = &sb.player;
    let (origin, both, load) = match action {
        Action::Step => {
            let speed = player.velocity.truncate().length();
            let load = if player.ducked { 0.72 } else { 0.83 + 0.29 * (speed / 400.0).min(1.0) };
            (player.origin, false, load)
        }
        Action::PushOff => (sb.prev_origin, true, 1.05),
        Action::Land(speed) => (player.origin, true, (0.75 + speed * 0.0018).min(1.32)),
    };
    let gravity = (sb.gravity / 9.81).max(0.01).powf(0.18).clamp(0.63, 1.18);
    let mut snow: f32 = 0.0;
    for left in [sb.step_left, !sb.step_left].into_iter().take(if both { 2 } else { 1 }) {
        // The player's local frame is east, north, up. Boots turn slightly
        // outward. Keep the feet under his shoulders when he backpedals.
        let sign = if left { 1.0 } else { -1.0 };
        let yaw = sb.yaw;
        let side = Vec3::new(-yaw.sin(), yaw.cos(), 0.0);
        let width = if both || player.ducked { 0.136 } else { 0.104 };
        let sole = origin * UNIT_M + side * (sign * width);
        let Some(point) = sole_point(world, sole) else { continue };
        let surface = SnowSurface { body: b.obj, shape: b.drawn_shape(), terrain: t };
        let Some(spot) = surface.at(world.frame.to_body(point.as_dvec3())) else { continue };
        let toe = (yaw + sign * 0.105) as f64;
        let forward = world.frame.axes * DVec3::new(toe.cos(), toe.sin(), 0.0);
        let foot = Foot { dir: spot.dir, forward, left, force: (load * gravity).min(1.35) };
        sb.tracks.press(b.obj, t.proc.seed, foot);
        if both {
            let strength = if load > 1.0 { 0.71 } else { 0.43 };
            sb.spray.kick(surface, world.frame.to_body(point.as_dvec3()), 0.075, strength * spot.amount, sb.gravity);
        }
        snow = snow.max(spot.amount);
    }
    snow
}

pub(super) const STEPS: [&str; 8] = [
    "weather/step1.ogg",
    "weather/step2.ogg",
    "weather/step3.ogg",
    "weather/step4.ogg",
    "weather/step5.ogg",
    "weather/step6.ogg",
    "weather/step7.ogg",
    "weather/step8.ogg",
];

impl Sandbox {
    /// Send snow through the same bounded, pitched effects mixer as
    /// boots. Contacts heard from outside the player use spatial sound.
    pub(crate) fn crunch(&mut self, left: bool, cover: f32, gain: f32, pitch: f32, at: Option<Vec3>) {
        if gain <= 0.0 {
            return;
        }
        let mut cue = self.snow_sound.step(left, cover, gain, pitch);
        cue.at = at;
        self.cues.push(cue);
    }
}

/// Each boot gets four recordings, shuffled without a back to back
/// repeat. This random stream doesn't affect weapon spread or prop sounds.
pub(super) struct Sounds {
    rng: audio::Rng,
    previous: [usize; 2],
    unused: [u8; 2],
}

impl Default for Sounds {
    fn default() -> Self {
        Self { rng: audio::Rng(0x5a03_74c2), previous: [4; 2], unused: [15; 2] }
    }
}

impl Sounds {
    pub(super) fn step(&mut self, left: bool, amount: f32, gain: f32, rate: f32) -> audio::Cue {
        let boot = (!left) as usize;
        let bag = &mut self.unused[boot];
        if *bag == 0 {
            *bag = 15;
        }
        let options = *bag & !(1 << self.previous[boot]);
        let n = self.rng.pick(options.count_ones() as usize);
        let index = (0..4).filter(|i| options & (1 << i) != 0).nth(n).unwrap_or(0);
        self.previous[boot] = index;
        *bag &= !(1 << index);
        let volume = gain * (0.54 + 0.46 * amount) * self.rng.range(0.94, 1.05);
        let pitch = rate * self.rng.range(0.944, 1.056) * (1.10 - 0.10 * amount);
        let path = STEPS[2 * index + boot];
        if crate::terrain::snow::trace() {
            info!("snow: cue {path} volume {volume:.5} pitch {pitch:.5} cover {amount:.3}");
        }
        audio::Cue::new(path, volume, pitch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_boots_find_the_ground_on_exact_grid_lines() {
        let frame = LocalFrame::at(ObjectRef::Body(3), DVec3::ONE, DVec3::Y * 6378137.0);
        let mut world = SandboxWorld::new(frame, TICK);
        let heights = (0..GRID_N * GRID_N).map(|i| (i % GRID_N) as f32 * 0.02).collect();
        world.set_terrain(TerrainGrid { n: GRID_N, cell: GRID_CELL, heights });
        for i in -8..=8 {
            let anchor = Vec3::splat(i as f32 * GRID_CELL);
            for side in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y] {
                let foot = anchor + side * 0.136;
                let z = world.terrain().unwrap().height(foot.x, foot.y).unwrap();
                let sole = foot.with_z(z);
                let landed = sole_point(&world, sole).expect("missing boot on a terrain seam");
                assert_eq!(landed.truncate(), sole.truncate());
                assert!((landed.z - z).abs() < 0.001);
                assert!(sole_point(&world, sole + Vec3::Z).is_none());
            }
        }
    }

    #[test]
    fn snow_steps_all_decode_and_are_short_distinct_recordings() {
        let mut heard = std::collections::HashSet::new();
        for path in STEPS {
            let bytes = std::fs::read(crate::config::asset_file(path.as_ref()).unwrap()).unwrap();
            let wave = crate::pitched_audio::Wave::decode(&AudioSource { bytes: bytes.into() }).unwrap();
            assert_eq!(wave.reported_rate(), 48000);
            assert!((12000..25000).contains(&wave.frames()));
            assert!(heard.insert(wave.frames()));
        }
    }

    #[test]
    fn eight_steps_then_a_new_shuffle_with_no_repeat() {
        let mut sounds = Sounds::default();
        let mut previous: [Option<String>; 2] = default();
        for _ in 0..12 {
            let mut heard = std::collections::HashSet::new();
            for k in 0..8 {
                let cue = sounds.step(k % 2 == 0, 0.9, 0.4, 1.0);
                let audio::Sound::Wave(path) = cue.sound else { panic!() };
                assert!(heard.insert(path.clone()));
                assert_ne!(previous[k % 2].replace(path.clone()), Some(path));
                assert!((0.89..1.11).contains(&cue.pitch));
                assert!(cue.volume > 0.3 && cue.volume < 0.46);
            }
        }
    }
}
