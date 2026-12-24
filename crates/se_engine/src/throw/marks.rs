//! What an impact leaves on the struck body, as Universe Sandbox draws it (port guide §9.2 rows 11 and 12; the
//! decompile's `docs/systems/rendering-impacts.md`, "RI"): the shockwave ring on a star, white dwarf or neutron star hit
//! by a body (`Shockwave`, RI §5.3), and a glow mark where a fragment lands (`ParentedParticleRenderer`, RI §5.4). Both
//! come from the core's impact events in a frame their world was stepped (`ReportEvent::ImpactStarted`, as `shake.rs`
//! reads them; US's `ImpactEventSystem.CreateVisualEffects`, RI §5.2), age with the world's simulated time (US's
//! `TimeDelta`: frozen while paused), and are drawn by `draw/effects.rs` from [`ImpactLook`].
//!
//! US's: the gates (hardness, particles, generations, which bodies take a ring), the ring's reach, speed, brightness and
//! temperature, the marks' size, colour, life and envelope; every number with its file and line. Ours: the random draws
//! (US's `ThreadSafeRandom` and `MathS.Random`, unseeded) come from .NET's generator seeded by the impactor's id, so runs
//! repeat; a mark lies on the struck body's ground as drawn (`Terrain`, a collision's dent included) while the camera is
//! near (`tune::MARK_GROUND_RADII`), on its radius from further (US: on its undisplaced sphere, under the ground's
//! heights); a ring is drawn round (US applies the body's `VisualDeformation`); the pools (`tune::RING_POOL`,
//! `tune::MARK_POOL`: past them the oldest goes); a ring or mark whose body or collision is gone goes with it.

use std::sync::Arc;

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::upos::UPos;
use se_core::usim::body::ParticleType;
use se_core::usim::materials::material;
use se_core::usim::rng::DotNetRandom;
use se_core::usim::{Body, BodyId, ReportEvent, StarKind};

use super::bridge::ThrownBodies;
use super::draw::effects::{ImpactLook, MarkInstance, RingInstance};
use super::fragments::{hsl_to_rgb, id_hash};
use super::sound::StepWatch;
use super::tune;
use super::worlds::ThrowWorlds;
use crate::camera::FlyCamera;
use crate::ship::ground_on;
use crate::system::SystemBody;
use crate::terrain::Terrain;
use crate::universe::ScaledSpace;

/// No visuals below this hardness (`ImpactEventSystem.cs:1051`, the f32 literal 0.02).
const HARDNESS_GATE: f64 = 0.019999999552965164;
/// The ring's reach is floored at this (`ImpactEventSystem.cs:1055`).
const REACH_FLOOR: f64 = 0.05000000074505806;
/// `NBodyGlobalOptions.ShockWaveRangeMultiplier` (`NBody/NBodyOptions.cs:54`).
const SHOCKWAVE_RANGE: f64 = 0.1;
/// The ring's shell sits at this of the drawn radius (`Shockwave.cs:33, :43`).
const SHELL_SCALE: f64 = 1.01;
/// The ring's temperature is the body's visual temperature times this (`Shockwave.cs:59-63`) and its brightness
/// `(1 - ext / max) · 10 · Multiplier` (`Shockwave.cs:64, :67`).
const RING_TEMPERATURE: f64 = 1.5;
const RING_BRIGHTNESS: f64 = 10.0;
/// The speed of sound of a body with no composition (`CompositionComponent.GetSpeedOfSound`, RI §3.2), m/s.
const SPEED_OF_SOUND_DEFAULT: f64 = 1000.0;
/// A mark's size ratio's clamp and its random factor (`ImpactEventSystem.cs:1111`), its life in simulated seconds
/// (`ParentedParticleRenderer.cs:102`), the envelope's split (`:80`).
const MARK_RATIO: (f64, f64) = (0.01, 0.1);
const MARK_SIZE_DRAW: (f64, f64) = (2.0, 4.0);
const MARK_LIFE_S: (f64, f64) = (1500.0, 3000.0);
const MARK_PEAK: f64 = 0.95;

/// `MaterialData.SpeedOfSound` of US's 13 materials (the decompile's `data/t08/materials.json`, RI §3.2), m/s.
fn speed_of_sound(name: &str) -> f64 {
    match name {
        "Iron" => 10000.0,
        "Water" => 1433.0,
        "Hydrogen" | "Helium" => 340.0,
        _ => 6000.0,
    }
}

/// `Composition.GetSpeedOfSound()`: the most prevalent material's (by mass), else 1,000 m/s (RI §3.2).
fn body_speed_of_sound(b: &Body) -> f64 {
    let mut sums: Vec<(i32, f64)> = Vec::new();
    for bucket in &b.material_buckets {
        match sums.iter_mut().find(|s| s.0 == bucket.material_id) {
            Some(s) => s.1 += bucket.mass,
            None => sums.push((bucket.material_id, bucket.mass)),
        }
    }
    let most = sums.into_iter().reduce(|a, s| if s.1 > a.1 { s } else { a });
    most.and_then(|(id, _)| material(id)).map_or(SPEED_OF_SOUND_DEFAULT, |m| speed_of_sound(m.name))
}

/// What a ring or mark is drawn on: its collision's catalog target, or a body of the collision the game draws itself (a
/// thrown body, a main body after a takeover).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Host {
    Target,
    Thrown(BodyId),
}

/// One shockwave ring (`Shockwave`, RI §3.3).
#[derive(Clone, Debug)]
struct Ring {
    collision: ObjectRef,
    host: Host,
    /// The struck body in its world.
    body: BodyId,
    /// The impact's direction in the body's frame.
    dir: DVec3,
    max_extents: f64,
    speed: f64,
    multiplier: f64,
    offset: f32,
    extents: f64,
    /// The struck body's visual temperature (K), followed each stepped frame.
    temperature: f64,
}

/// One glow mark (`ParentedParticleRenderer.Particle`, RI §3.4).
#[derive(Clone, Debug)]
struct Mark {
    collision: ObjectRef,
    host: Host,
    body: BodyId,
    dir: DVec3,
    /// Its side in the body's radii (`2 · radius`).
    size: f64,
    energy: f64,
    inverse_start_energy: f64,
    /// sRGB, before the envelope.
    color: [f32; 3],
}

/// The rings and marks alive.
#[derive(Resource, Default)]
pub(super) struct ImpactMarks {
    watch: StepWatch<()>,
    rings: Vec<Ring>,
    marks: Vec<Mark>,
    /// Made since the start (for `throw effects`).
    made: [u64; 2],
    /// The log's count of each collision's glow marks (no line a mark: they come and go by the hundred).
    counts: Vec<MarkCount>,
}

/// A collision's glow marks for the log: made since its last count line, and the real seconds since it
/// ([`tune::LOG_COUNT_S`]). Its first mark is announced once; then a count at most that often while marks are made.
struct MarkCount {
    collision: ObjectRef,
    made: u64,
    since_s: f64,
}

/// The reach `num` of an impact (RI §5.2): `2 · min(Rs / (π R), 1)`, floored at 0.05.
fn reach(estimated_final_surface_radius: f64, radius: f64) -> f64 {
    ((2.0 * estimated_final_surface_radius / radius / (std::f64::consts::PI * 2.0)).clamp(0.0, 1.0) * 2.0).max(REACH_FLOOR)
}

/// The mark's envelope at life left `f` (`ParentedParticleRenderer.cs:80`): 0 at birth, 1 at 0.95, then `(f / 0.95)^4`.
fn envelope(f: f64) -> f64 {
    if f > MARK_PEAK { ((1.0 - f) * 20.0).powi(8) } else { (f / MARK_PEAK).powi(4) }
}

/// Unity's `Color.Saturate(d)` (RI §5.2): HSL saturation plus `d`, clamped to 0..1.
fn saturate_by(c: [f32; 3], d: f32) -> [f32; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let l = (mx + mn) * 0.5;
    if mx == mn {
        return c;
    }
    let delta = mx - mn;
    let s = if l > 0.5 { delta / (2.0 - mx - mn) } else { delta / (mx + mn) };
    let h = if mx == c[0] {
        (c[1] - c[2]) / delta + if c[1] < c[2] { 6.0 } else { 0.0 }
    } else if mx == c[1] {
        (c[2] - c[0]) / delta + 2.0
    } else {
        (c[0] - c[1]) / delta + 4.0
    } / 6.0;
    hsl_to_rgb(h, (s + d).clamp(0.0, 1.0), l)
}

/// The random draws of an effect's look (a mark's, a ring's, a supernova's): .NET's generator seeded by a body's id
/// (ours: US's `ThreadSafeRandom` and `UnityEngine.Random` are unseeded), so runs repeat.
pub(super) struct Draws(DotNetRandom);

impl Draws {
    pub fn new(id: BodyId) -> Draws {
        Draws(DotNetRandom::new(id_hash(id) as i32))
    }

    pub fn unit(&mut self) -> f64 {
        self.0.next_double()
    }

    pub fn range(&mut self, (lo, hi): (f64, f64)) -> f64 {
        lo + (hi - lo) * self.unit()
    }
}

/// A body's generation (`Body.Generation`, RI §3.2): 0 for a made body, the fragment generation for a fragment or core.
fn generation(b: &Body) -> i32 {
    b.fragment_info.as_ref().map_or(0, |f| f.generation)
}

fn particle(b: &Body) -> Option<ParticleType> {
    b.managed.as_ref().and_then(|m| m.particle.as_ref()).map(|p| p.ty)
}

impl ImpactMarks {
    /// One impact's ring or mark (`CreateVisualEffects`, RI §5.2), if US makes one.
    fn create(&mut self, (collision, name): (ObjectRef, &str), host: Host, ids: (BodyId, BodyId), impactee: &Body, impactor: &Body, e: (f64, f64, Vec3)) {
        let (hardness, final_radius, normal) = e;
        if hardness < HARDNESS_GATE || particle(impactee).is_some() {
            return;
        }
        let dir = (impactee.rotation.value.inverse() * normal).as_dvec3().normalize_or_zero();
        let r = impactee.radius.value;
        let mut draws = Draws::new(ids.1);
        match particle(impactor) {
            // A ring only on a body with no surface grid: in Throw a star, white dwarf or neutron star (black holes never
            // get an impact event), both generations at most 1 (`EntityUtil.cs:5-24`, RI §5.2).
            None => {
                let starlike = StarKind::of(impactee).is_some_and(|k| k != StarKind::BlackHole);
                if !starlike || generation(impactor) > 1 || generation(impactee) > 1 {
                    return;
                }
                let max_extents = (reach(final_radius, r) * SHOCKWAVE_RANGE).clamp(0.0, 1.0);
                let ring = Ring {
                    collision,
                    host,
                    body: ids.0,
                    dir,
                    max_extents,
                    speed: body_speed_of_sound(impactee),
                    multiplier: hardness,
                    offset: draws.unit() as f32,
                    extents: 0.0,
                    temperature: impactee.temperature.map_or(0.0, |t| f64::from(t.surface)),
                };
                info!(
                    "throw: a shockwave ring on a star of {name}'s collision: reach {max_extents:.3}, {:.0} m/s, lives {:.0} s",
                    ring.speed,
                    max_extents * std::f64::consts::PI * r / ring.speed
                );
                if self.rings.len() >= tune::RING_POOL {
                    self.rings.remove(0);
                }
                self.rings.push(ring);
                self.made[0] += 1;
            }
            Some(ty) => {
                let color = [draws.range((0.9, 1.0)), draws.range((0.4, 0.5)), draws.range((0.1, 0.2))].map(|c| c as f32);
                let color = saturate_by(color, draws.range((0.0, 2.0)) as f32);
                // US also gates a mark on the struck body's `Heat.EmitsLight` (RI §5.2, §5.4; it defaults to true, RI
                // §3.2): the core hands no such value out, so every struck body takes marks, as with US's default.
                let decal = match ty {
                    ParticleType::None => true,
                    ParticleType::Ice => generation(impactor) == 0,
                    _ => false,
                };
                if !decal {
                    return;
                }
                let radius = (impactor.radius.value / r).clamp(MARK_RATIO.0, MARK_RATIO.1) * draws.range(MARK_SIZE_DRAW);
                let energy = draws.range(MARK_LIFE_S);
                if self.marks.len() >= tune::MARK_POOL {
                    self.marks.remove(0);
                }
                match self.counts.iter_mut().find(|c| c.collision == collision) {
                    Some(c) => c.made += 1,
                    None => {
                        info!("throw: the first glow mark in {name}'s collision (it lasts {energy:.0} simulated s; a count every {} s follows)", tune::LOG_COUNT_S);
                        self.counts.push(MarkCount { collision, made: 0, since_s: 0.0 });
                    }
                }
                self.marks.push(Mark { collision, host, body: ids.0, dir, size: 2.0 * radius, energy, inverse_start_energy: 1.0 / energy, color });
                self.made[1] += 1;
            }
        }
    }

    /// The log's count of `collision`'s glow marks, `real_dt` real seconds on: one line at most every
    /// [`tune::LOG_COUNT_S`] while marks are made (how many, and how many are alive).
    fn count_marks(&mut self, collision: ObjectRef, name: &str, real_dt: f64) {
        let Some(c) = self.counts.iter_mut().find(|c| c.collision == collision) else { return };
        c.since_s += real_dt.max(0.0);
        if c.since_s < tune::LOG_COUNT_S {
            return;
        }
        if c.made > 0 {
            let alive = self.marks.iter().filter(|k| k.collision == collision).count();
            info!("throw: {name}'s collision: {} more glow marks in the last {:.0} s ({alive} alive)", c.made, c.since_s);
        }
        (c.made, c.since_s) = (0, 0.0);
    }

    /// `throw effects`' line.
    pub fn summary(&self) -> String {
        format!("{} rings and {} glow marks alive ({} and {} made)", self.rings.len(), self.marks.len(), self.made[0], self.made[1])
    }
}

/// Each frame after the bridge: in every stepped collision the rings and marks age by the frame's simulated time and go
/// when done or when their body or collision is gone; then each impact that started makes its ring or mark.
pub(super) fn take_impacts(
    mut marks: ResMut<ImpactMarks>, mut worlds: ResMut<ThrowWorlds>, thrown: Res<ThrownBodies>, real: Res<Time<Real>>,
    mut water: ResMut<crate::ocean::Strikes>,
) {
    let (m, real_dt) = (&mut *marks, f64::from(real.delta_secs()));
    if worlds.is_empty() && m.watch.is_empty() && m.rings.is_empty() && m.marks.is_empty() {
        return;
    }
    m.watch.begin();
    let mut alive = Vec::new();
    for c in worlds.iter_mut() {
        alive.push(c.target);
        if !m.watch.observe(c.target, c.stats.frames, || ()).stepped {
            continue;
        }
        let (collision, name) = (c.target, c.name.clone());
        let w = c.world();
        let dt = w.simulation().time_delta;
        // `Shockwave.Update` (RI §5.3): done past its reach, else its extents grow at the speed of sound in
        // half-circumferences; it follows the body's temperature.
        let before = m.rings.len();
        m.rings.retain_mut(|r| {
            if r.collision != collision {
                return true;
            }
            let Some(b) = w.body(r.body) else { return false };
            if r.extents > r.max_extents {
                return false;
            }
            r.extents += dt * r.speed / (b.radius.value * std::f64::consts::PI);
            r.temperature = b.temperature.map_or(r.temperature, |t| f64::from(t.surface));
            true
        });
        if m.rings.len() < before {
            info!("throw: {} shockwave ring(s) in {name}'s collision finished", before - m.rings.len());
        }
        // `UpdateParticles` (RI §5.4): the energy runs down with simulated time.
        m.marks.retain_mut(|k| {
            if k.collision != collision {
                return true;
            }
            k.energy -= dt;
            k.energy > 0.0 && w.body(k.body).is_some()
        });
        m.count_marks(collision, &name, real_dt);
        for e in &w.report().events {
            let ReportEvent::ImpactStarted { primary, secondary, .. } = *e else { continue };
            let imp = w.pairs().find_map(|(_, pe)| pe.impact_event.filter(|i| i.primary == Some(primary) && i.secondary == Some(secondary)));
            let (Some(imp), Some(p), Some(s)) = (imp, w.body(primary), w.body(secondary)) else { continue };
            let host = if thrown.0.iter().any(|t| t.collision == collision && t.id == primary) { Host::Thrown(primary) } else { Host::Target };
            if matches!(host, Host::Target) {
                let inverse = super::frames::to_se_turn(p.rotation.value).inverse();
                let normal = inverse * imp.world_normal_initial.as_dvec3();
                let relative = inverse * (s.velocity.value - p.velocity.value);
                let velocity = relative.normalize_or(-normal) * imp.average_speed;
                water.report(collision, normal, velocity, imp.estimated_total_energy, s.radius.value);
            }
            m.create((collision, &name), host, (primary, secondary), p, s, (imp.hardness, imp.estimated_final_surface_radius, imp.world_normal_initial));
        }
    }
    m.watch.finish();
    m.rings.retain(|r| alive.contains(&r.collision));
    m.marks.retain(|k| alive.contains(&k.collision));
    m.counts.retain(|c| alive.contains(&c.collision));
}

/// Where a host is drawn this frame: its centre, turn, drawn radius and shape, and its `Terrain` (the target's).
#[derive(Clone, Copy)]
struct Placed<'a> {
    pos: UPos,
    orient: DQuat,
    radius_m: f64,
    shape: DVec3,
    terrain: Option<&'a Terrain>,
}

fn placed<'a>(collision: ObjectRef, host: Host, thrown: &ThrownBodies, bodies: &'a Query<(&SystemBody, Option<&Terrain>)>) -> Option<Placed<'a>> {
    match host {
        Host::Target => bodies.iter().find(|(b, _)| b.obj == collision && !b.gone).map(|(b, t)| Placed { pos: b.pos, orient: b.orient, radius_m: b.radius_m, shape: b.shape, terrain: t }),
        Host::Thrown(id) => thrown
            .0
            .iter()
            .find(|t| t.collision == collision && t.id == id)
            .map(|t| Placed { pos: t.pos, orient: t.orient, radius_m: t.radius_m, shape: DVec3::ONE, terrain: None }),
    }
}

/// The hosts placed so far this frame: each is looked up once, not once for each of its rings and marks (a search of
/// every body for each of 786 marks cost 0.6 ms a frame).
type Hosts<'a> = Vec<((ObjectRef, Host), Option<Placed<'a>>)>;

/// [`placed`], found in `hosts` when it was placed already this frame.
fn placed_once<'a>(hosts: &mut Hosts<'a>, key: (ObjectRef, Host), thrown: &ThrownBodies, bodies: &'a Query<(&SystemBody, Option<&Terrain>)>) -> Option<Placed<'a>> {
    if let Some((_, p)) = hosts.iter().find(|(k, _)| *k == key) {
        return *p;
    }
    let p = placed(key.0, key.1, thrown, bodies);
    hosts.push((key, p));
    p
}

/// Builds this frame's [`ImpactLook`]; writes nothing while there is no ring or mark (only the frame that empties it).
pub(super) fn build_impact_look(
    marks: Res<ImpactMarks>,
    thrown: Res<ThrownBodies>,
    mut look: ResMut<ImpactLook>,
    cam: Res<FlyCamera>,
    space: Res<ScaledSpace>,
    bodies: Query<(&SystemBody, Option<&Terrain>)>,
) {
    if marks.rings.is_empty() && marks.marks.is_empty() {
        if !look.is_empty() {
            *look = ImpactLook::default();
        }
        return;
    }
    // Camera-relative render space at the host's far-space factor (as the fragments').
    let render = |p: &Placed, at: UPos| -> (Vec3, f64) {
        let k = space.factor(p.pos.delta_m(cam.pos).length());
        ((at.delta_m(cam.pos) * k).as_vec3(), k)
    };
    let mut hosts = Hosts::new();
    let mut rings = Vec::with_capacity(marks.rings.len());
    for r in &marks.rings {
        let Some(p) = placed_once(&mut hosts, (r.collision, r.host), &thrown, &bodies) else { continue };
        let (centre, k) = render(&p, p.pos);
        let n = p.orient * r.dir;
        let intensity = (1.0 - r.extents / r.max_extents) * RING_BRIGHTNESS * r.multiplier;
        rings.push(RingInstance {
            position: centre.to_array(),
            scale: (SHELL_SCALE * p.radius_m * k) as f32,
            rotation: DQuat::from_rotation_arc(DVec3::NEG_Z, n).as_quat().to_array(),
            normal: n.as_vec3().to_array(),
            extent: r.extents as f32,
            look: [intensity as f32, r.offset, (r.temperature * RING_TEMPERATURE) as f32, 0.0],
        });
    }
    let mut out = Vec::with_capacity(marks.marks.len());
    for m in &marks.marks {
        let Some(p) = placed_once(&mut hosts, (m.collision, m.host), &thrown, &bodies) else { continue };
        let env = envelope((m.energy * m.inverse_start_energy).clamp(0.0, 1.0));
        if env <= 0.0 {
            continue;
        }
        // On the ground as drawn while near (its dent included), on the drawn radius from afar.
        let near = p.pos.delta_m(cam.pos).length() < tune::MARK_GROUND_RADII * p.radius_m;
        let ground = if near { ground_on(p.radius_m, p.shape, p.terrain, m.dir).0 } else { p.radius_m };
        let n = p.orient * m.dir;
        let (centre, k) = render(&p, p.pos.offset_m(n * ground));
        out.push(MarkInstance {
            centre: centre.to_array(),
            half_side: (0.5 * m.size * p.radius_m * env * k) as f32,
            normal: n.as_vec3().to_array(),
            pad: 0.0,
            color: [m.color[0] * env as f32, m.color[1] * env as f32, m.color[2] * env as f32, 0.0],
        });
    }
    *look = ImpactLook { rings: Arc::new(rings), marks: Arc::new(out) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// US's reach and ring life (RI §5.2, §7): a full-reach ring on the Sun (hydrogen, 340 m/s) takes about 15 days.
    #[test]
    fn the_ring_reach_and_life_are_us() {
        let r_sun = 6.96e8;
        assert_eq!(reach(0.0, r_sun), REACH_FLOOR);
        assert_eq!(reach(1e12, r_sun), 2.0);
        let max_ext = (reach(1e12, r_sun) * SHOCKWAVE_RANGE).clamp(0.0, 1.0);
        let life_s = max_ext * std::f64::consts::PI * r_sun / speed_of_sound("Hydrogen");
        assert!((life_s / 86400.0 - 14.9).abs() < 0.1, "{life_s}");
        assert_eq!(speed_of_sound("Degenerate Matter"), 6000.0);
    }

    /// The envelope: 0 at birth, 1 at 95 % of its life left, half at about 80 %, 0 at the end (RI §5.4).
    #[test]
    fn the_mark_envelope_is_us() {
        assert_eq!(envelope(1.0), 0.0);
        assert!((envelope(0.95) - 1.0).abs() < 1e-12);
        assert!((envelope(0.975) - 0.0039).abs() < 1e-4);
        assert!((envelope(0.80) - 0.502).abs() < 0.01);
        assert_eq!(envelope(0.0), 0.0);
    }

    /// A ring only on a star, white dwarf or neutron star hit by a body (not on a planet or rock), with US's reach floor
    /// and its speed of sound; nothing below the hardness gate.
    #[test]
    fn rings_only_on_stars() {
        use se_core::usim::RockMix;
        use se_core::usim::create::{create_neutron_star, create_star, create_white_dwarf, database_to_black_hole, rock};
        let sun = tune::US_SOLAR_MASS_KG;
        let ids = (BodyId { index: 0, version: 1 }, BodyId { index: 1, version: 1 });
        let hit = rock(5.0e4, RockMix::Rock, true, Some(280.0)).unwrap();
        let rings = |target: &Body, hardness: f64| {
            let mut m = ImpactMarks::default();
            m.create((ObjectRef::Body(3), "test"), Host::Target, ids, target, &hit, (hardness, 1.0e3, Vec3::Y));
            (m.rings.len(), m.marks.len(), m.rings.first().map(|r| (r.max_extents, r.speed)))
        };
        let star = create_star(sun, 0.5).unwrap();
        assert_eq!(rings(&star, 1.0), (1, 0, Some((REACH_FLOOR * SHOCKWAVE_RANGE, body_speed_of_sound(&star)))));
        assert_eq!(rings(&star, 0.01).0, 0);
        assert_eq!(rings(&create_white_dwarf(0.6 * sun, tune::WHITE_DWARF_AGE_S).unwrap(), 1.0).0, 1);
        assert_eq!(rings(&create_neutron_star(1.4 * sun, tune::NEUTRON_STAR_AGE_S, 10.0).unwrap(), 1.0).0, 1);
        assert_eq!(rings(&database_to_black_hole(5.0 * sun).unwrap(), 1.0).0, 0);
        assert_eq!(rings(&rock(6.0e6, RockMix::Rock, true, Some(280.0)).unwrap(), 1.0), (0, 0, None));
    }

    /// Unity's `Saturate`: a grey stays, an orange pushed by 2 is fully saturated with its hue and lightness kept.
    #[test]
    fn saturate_keeps_hue_and_lightness() {
        assert_eq!(saturate_by([0.5, 0.5, 0.5], 1.0), [0.5, 0.5, 0.5]);
        let c = saturate_by([0.95, 0.45, 0.15], 2.0);
        let l = (c[0].max(c[1]).max(c[2]) + c[0].min(c[1]).min(c[2])) * 0.5;
        assert!((l - 0.55).abs() < 1e-5 && (c[0] - 1.0).abs() < 1e-5 && (c[2] - 0.1).abs() < 1e-5, "{c:?}");
        let same = saturate_by([0.95, 0.45, 0.15], 0.0);
        assert!(same.iter().zip([0.95, 0.45, 0.15]).all(|(a, b)| (a - b).abs() < 1e-5), "{same:?}");
    }
}
