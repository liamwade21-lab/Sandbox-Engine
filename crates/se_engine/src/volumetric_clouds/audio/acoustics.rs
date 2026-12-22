//! Travel in the planet's frame, so neither spin nor a change of floating origin moves a bolt.
//! Sample the loaded terrain, never request more terrain or a GPU building list for sound.

use super::*;
use crate::scatter::probe::BuildingProbe;
use crate::terrain::TileCaches;
use crate::viltrumite::air::AirModel;

pub(super) fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn air_gain(pa: f64) -> f32 {
    if !pa.is_finite() || pa <= 8.0 {
        return 0.0;
    }
    let p = pa as f32;
    smooth(8.0, 180.0, p) * (p / 101_325.0).powf(0.24).min(1.12)
}

#[derive(Clone, Copy, Default)]
struct Surface {
    offset: Vec3,
    strength: f32,
}

#[derive(Default)]
pub(super) struct Surroundings {
    pub ground: f32,
    pub water: bool,
    walls: [Surface; 8],
    town: f32,
    job: Option<Task<f32>>,
    sampled: Option<(DVec3, u8)>,
}

impl Surroundings {
    fn clear_town(&mut self) {
        self.job = None;
        self.town = 0.0;
        self.sampled = None;
    }

    // Four rings of elevation probes. Sample at most four times a second, and reuse
    // existing building collision boxes on foot. In free flight density is a proxy.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        e: Entity,
        body: &SystemBody,
        t: &Terrain,
        pos: DVec3,
        buildings: &BuildingProbe,
        cities: bool,
        caches: &TileCaches,
        data: &crate::data::SeData,
    ) {
        self.walls.fill(Surface::default());
        if t.proc.kind.is_giant() {
            self.ground = f32::INFINITY;
            return;
        }
        let sphere = pos / body.drawn_shape();
        let up = sphere.normalize_or(DVec3::Y);
        let altitude = sphere.length() - t.radius;
        let sample = t.surface_sample(up);
        let (base, level) = sample.unwrap_or((t.ground_mid_m() as f64, 0));
        self.ground = ((altitude - base) * body.scale()).max(0.0) as f32;
        self.water = t.has_ocean && t.sea_at(up) == Some(true);
        if self.ground > 1800.0 {
            self.clear_town();
            return;
        }
        let east = DVec3::new(up.z, 0.0, -up.x).normalize_or(DVec3::Z);
        let north = up.cross(east);
        let directions = std::array::from_fn::<_, 8, _>(|i| {
            let (s, c) = (i as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
            east * c + north * s
        });
        for (wall, dir) in self.walls.iter_mut().zip(directions) {
            for r in [65.0, 225.0, 620.0, 1350.0] {
                let toward = (sphere + dir * (r / body.scale())).normalize_or(up);
                if let Some((h, _)) = t.surface_sample(toward) {
                    let delta = toward * (t.radius + h) * body.drawn_shape() - pos;
                    let rise = delta.dot(up);
                    let strength = smooth(0.035, 0.43, (rise / r) as f32) * (1.0 - r as f32 / 3700.0);
                    if strength > wall.strength {
                        *wall = Surface { offset: delta.as_vec3(), strength };
                    }
                }
            }
        }
        if !cities || self.ground > 600.0 || self.water || t.civ.is_none() {
            self.clear_town();
            return;
        }
        if buildings.arrived && buildings.body == Some(e) && !buildings.list.is_empty() {
            self.clear_town();
            for b in buildings.list.iter().filter(|b| b.kind != 4) {
                let dist = b.box_distance(pos);
                if dist > 230.0 {
                    continue;
                }
                let delta = b.middle() - pos;
                let horizontal = delta - up * delta.dot(up);
                let unit = horizontal.normalize_or(east);
                let azimuth = unit.dot(north).atan2(unit.dot(east));
                let slot = ((azimuth / std::f64::consts::FRAC_PI_4).round() as i32).rem_euclid(8) as usize;
                let above = b.size.z - (pos - b.foot).dot(b.up) as f32;
                let strength = (above / (dist as f32 + 8.0)).clamp(0.0, 1.0) * (1.0 - dist as f32 / 290.0);
                if strength > self.walls[slot].strength {
                    self.walls[slot] = Surface { offset: (unit * dist.max(2.0)).as_vec3(), strength };
                }
            }
        } else {
            // Tie a result to its original location, including negative results. Don't keep
            // decoding a rural lights tile, or bring a city's walls along on a fast flight.
            if sample.is_none() || t.town_blocked(up, level) {
                self.clear_town();
                return;
            }
            if let Some((at, lod)) = self.sampled {
                let distance = at.distance(pos);
                if distance > 175.0 {
                    self.clear_town();
                } else if distance > 35.0 || lod != level {
                    self.job = None;
                    self.sampled = None;
                }
            }
            if let Some(value) = self.job.as_mut().and_then(check_ready) {
                self.town = value;
                self.job = None;
            }
            if self.sampled.is_none()
                && let Some(ctx) = t.town_ctx(caches)
            {
                let vfs = data.vfs.clone();
                self.sampled = Some((pos, level));
                self.job = Some(AsyncComputeTaskPool::get().spawn(async move { ctx.town_at(up, base as f32, &vfs) }));
            }
            let town = self.town.sqrt() * (1.0 - smooth(40.0, 600.0, self.ground));
            for (i, (wall, dir)) in self.walls.iter_mut().zip(directions).enumerate() {
                let strength = town * (0.46 + 0.1 * ((i * 3) % 5) as f32);
                if strength > wall.strength {
                    *wall = Surface { offset: dir.as_vec3() * (18.0 + 7.0 * ((i * 7) % 9) as f32), strength };
                }
            }
        }
    }

    pub fn enclosure(&self) -> f32 {
        (self.walls.iter().map(|s| s.strength).sum::<f32>() * 0.23).min(1.0)
    }

    // A low bolt behind a nearby facade loses its sharp attack. A bolt overhead
    // or inside the same street still has a clear path to the listener.
    pub fn shadow(&self, ray: DVec3) -> f32 {
        let direction = ray.normalize_or_zero().as_vec3();
        let length2 = ray.length_squared() as f32;
        self.walls
            .iter()
            .filter(|w| w.strength > 0.0 && w.offset.length_squared() < length2)
            .map(|w| {
                let facing = direction.dot(w.offset.normalize_or_zero());
                0.68 * smooth(0.79, 0.97, facing) * w.strength
            })
            .fold(0.0, f32::max)
    }

    fn echoes(&self, at: Vec3, speed: f32, channel: [Vec3; 3]) -> [Echo; 2] {
        let mut paths = [Echo::default(); 2];
        let distance = at.length();
        let dir = at.normalize_or(Vec3::Y);
        // Diffuse return of the long channel in open air. Local reflectors can replace
        // either path. The excess travel is source -> wall -> ear minus source -> ear.
        let across = dir.any_orthonormal_vector();
        let far = smooth(400.0, 9800.0, distance);
        for (i, (sign, delay)) in [(1.0, 0.19 + 0.33 * far), (-1.0, 0.57 + 0.85 * far)].into_iter().enumerate() {
            paths[i] =
                Echo { dir: (dir * 0.72 + across * sign).normalize_or_zero(), delay, gain: (0.10 + 0.11 * far) / (1.0 + 0.45 * i as f32) };
        }
        // A bolt isn't a point. Sound from the upper channel can arrive
        // well after the nearest crack, from a different direction. Keep
        // distinct returns and let stronger surrounding walls replace them.
        for point in channel {
            let delay = (point.length() - distance) / speed;
            if !(0.085..3.8).contains(&delay) {
                continue;
            }
            let i = usize::from(delay > 0.61);
            let gain = (0.21 + 0.09 * far) / (1.0 + delay * 0.20);
            if gain > paths[i].gain {
                paths[i] = Echo { dir: point.normalize_or(dir), delay, gain };
            }
        }
        for wall in self.walls {
            if wall.strength < 0.05 {
                continue;
            }
            let length = wall.offset.length();
            let delay = ((at - wall.offset).length() + length - distance) / speed;
            if !(0.012..3.8).contains(&delay) {
                continue;
            }
            let gain = 0.48 * wall.strength / (1.0 + 0.00085 * length);
            let echo = Echo { dir: wall.offset.normalize_or_zero(), delay, gain };
            let i = if (paths[0].delay - delay).abs() < 0.028 {
                0
            } else if (paths[1].delay - delay).abs() < 0.028 || paths[1].gain < paths[0].gain {
                1
            } else {
                0
            };
            if gain > paths[i].gain {
                paths[i] = echo;
            }
        }
        paths
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Echo {
    pub dir: Vec3,
    pub delay: f32,
    pub gain: f32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Arrival {
    pub dir: Vec3,
    /// Distance for timbre and attenuation, adjusted for giant storm dimensions.
    pub range_m: f32,
    pub seed: u32,
    pub echoes: [Echo; 2],
    pub blocked: f32,
    pub delay: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Wavefront {
    pub emitted: f64,
    pub points: [DVec3; 3],
    pub seed: u32,
}

fn segment(a: DVec3, b: DVec3) -> DVec3 {
    let line = b - a;
    a + line * (-a.dot(line) / line.length_squared().max(1.0e-8)).clamp(0.0, 1.0)
}

impl Wavefront {
    pub fn closest(&self, listener: DVec3) -> DVec3 {
        let [a, b, c] = self.points.map(|p| p - listener);
        let (u, v) = (segment(a, b), segment(b, c));
        if u.length_squared() < v.length_squared() { u } else { v }
    }
}

pub(super) fn travel_secs(ray: DVec3, speed: f64, wind: DVec3) -> f64 {
    // A wind towards the listener advances the wave. Bound the correction for fast jets.
    let headwind = wind.dot(ray.normalize_or_zero()).clamp(-0.25 * speed, 0.25 * speed);
    ray.length() / (speed - headwind)
}

pub(super) fn arrival(
    ray: DVec3,
    speed: f64,
    wave: &Wavefront,
    listener: DVec3,
    delay: f32,
    scene: &Surroundings,
    blocked: f32,
) -> Arrival {
    Arrival {
        dir: ray.normalize_or(DVec3::Y).as_vec3(),
        range_m: ray.length() as f32,
        echoes: scene.echoes(ray.as_vec3(), speed as f32, wave.points.map(|p| (p - listener).as_vec3())),
        seed: wave.seed,
        delay: delay.max(0.0),
        blocked,
    }
}

pub(super) struct Listener<'a> {
    pub body: &'a SystemBody,
    pub terrain: &'a Terrain,
    pub pos: DVec3,
    pub air: AirModel,
    pub wind: DVec3,
    pub sound_speed: f64,
}

impl Listener<'_> {
    pub fn travel(&self, ray: DVec3) -> f64 {
        let middle = (self.pos + ray * 0.5) / self.body.drawn_shape();
        let speed = self.air.at(middle.length() - self.terrain.radius).sound_speed;
        let mean = if speed > 0.0 { speed * 0.75 + self.sound_speed * 0.25 } else { self.sound_speed };
        travel_secs(ray, mean, self.wind)
    }

    pub fn obstruction(&self, ray: DVec3) -> f32 {
        if self.terrain.proc.kind.is_giant() {
            return 0.0;
        }
        let mut blocked: f32 = 0.0;
        for f in [0.015, 0.05, 0.12, 0.25, 0.45, 0.70, 0.89] {
            let p = (self.pos + ray * f) / self.body.drawn_shape();
            if let Some((ground, _)) = self.terrain.surface_sample(p.normalize_or(DVec3::Y)) {
                blocked = blocked.max(smooth(2.0, 50.0, (ground + self.terrain.radius - p.length()) as f32));
            }
        }
        blocked
    }
}

#[test]
fn lightning_rolls_across_the_channel_and_off_a_wall() {
    let open = Surroundings::default();
    let strike = DVec3::X * 680.0;
    let wave = Wavefront { emitted: 0.0, seed: 93, points: [strike * 1.5, strike * 1.25, strike] };
    let a = arrival(strike, 340.0, &wave, DVec3::ZERO, 0.0, &open, 0.0);
    assert!((a.echoes[0].delay - 0.5).abs() < 1.0e-5);
    assert!((a.echoes[1].delay - 1.0).abs() < 1.0e-5);
    let mut wall = open;
    wall.walls[4] = Surface { offset: Vec3::NEG_X * 51.0, strength: 1.0 };
    assert!(wall.shadow(-strike) > 0.55);
    assert_eq!(wall.shadow(strike), 0.0);
    assert_eq!(wall.shadow(-DVec3::X * 45.0), 0.0);
    assert_eq!(wall.shadow(DVec3::Y * 1000.0), 0.0);
    for speed in [340.0, 170.0] {
        let a = arrival(strike, speed, &wave, DVec3::ZERO, 0.0, &wall, 0.0);
        let b = a.echoes.iter().find(|e| e.dir.x < -0.9).unwrap();
        assert!((b.delay as f64 - 102.0 / speed).abs() < 1.0e-5);
        assert!(b.gain > 0.35 && b.gain < 0.5);
    }
    let a = arrival(DVec3::ZERO, 340.0, &wave, DVec3::ZERO, 0.0, &wall, 0.0);
    assert!(a.dir.is_finite() && a.echoes.iter().all(|e| e.dir.is_finite() && e.delay.is_finite()));
}
