//! A supernova as Universe Sandbox draws it (port guide §9.2 row 14; the decompile's `docs/systems/rendering-impacts.md`
//! §5.9, "RI"): 60 glowing blobs (`Nova` particles at US's High setting) flying out from the dying star at 1 to 10 % of
//! light's speed and swelling as they go, and one light at the star's place following the shell's light curve. Both come
//! from the core's report in a frame its world was stepped (`ReportEvent::Supernova`, `SupernovaLight`,
//! `ShellDissipated`); the blobs move with the world's simulated time (frozen while paused), in the world's frame, shown
//! through the collision's `Shown` as everything of it is. The blobs are drawn by `draw/effects.rs` from [`NovaLook`]; the
//! light goes to SE's lighting through `LooseLights::set(LooseSource::Novas, ..)`, a full sun.
//!
//! US's: the blobs' count, speeds, growth, slow-down, size and colour column, and the shader's inputs (`NovaRenderer`,
//! `Nova.cs`; every number with its line). Ours: the random draws come from .NET's generator seeded by the star's id
//! (`marks::Draws`); the light ends with its shell (`tune::NOVA_LIGHT_ENDS`; US leaves it on at its last value); the
//! light's temperature, which SE's lighting needs for its colour, is the blackbody temperature whose light colour (US's
//! own ramp for hot bodies' lights, `tables/blackbody_ldr_ramp_1x512.csv`) points the nearest way to US's nova light
//! colour (`crab_nebula_lookup`); a nova whose collision ends goes with it; at most `tune::NOVA_POOL` at once, the oldest
//! replaced.

use std::sync::{Arc, OnceLock};

use bevy::math::DVec3;
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;
use se_core::usim::explosion::ShellId;
use se_core::usim::{BodyId, ReportEvent};

use super::assets::read_usim;
use super::body_override::{LooseLight, LooseLights, LooseSource, StarLight};
use super::draw::effects::{NOVA_BLOBS, NovaBlob, NovaLook};
use super::marks::Draws;
use super::sound::StepWatch;
use super::tune;
use super::worlds::ThrowWorlds;
use crate::camera::FlyCamera;
use crate::data::SeData;
use crate::universe::{ScaledSpace, SimTime};

/// Light's speed (m/s) as `Nova.cs:219, :300` write it, and the colour's speed scale (`NovaRenderer.cs`, RI §5.9).
const C: f64 = 299_792_458.0;
const COLOUR_SPEED: f64 = 29_979_245.8;
/// A blob's centre speed and growth speed, in light's (`Nova.cs:219, :300`), both times 1.25 as they move
/// (`NovaRenderer.cs:114-116, :143-145`).
const BLOB_SPEED: (f64, f64) = (0.01, 0.1);
const BLOB_GROWTH: (f64, f64) = (0.005, 0.05);
const MOVE_FACTOR: f64 = 1.25;
/// The blobs slow from this age to a stop at the next (s: 375 and 30,000 years; `NovaRenderer.cs:114-116`).
const SLOW_FROM_S: f64 = 11_834_100_000.0;
const STOPPED_AT_S: f64 = 946_728_000_000.0;
/// `NovaRenderer.MaxAge` (s, 200,000 years) and the radius cap (`NovaRenderer.cs:49, :143-145`).
const MAX_AGE_S: f64 = 6_311_520_000_000.0;
const MAX_RADIUS_M: f64 = 8.70368613E+26;
/// `NovaRenderer.ScaleBias` (the prefab's 1.62, RI §3.5) and the Sun's luminosity the shader's `_LuminositySun` takes.
const SCALE_BIAS: f64 = 1.62;
const SUN_W: f64 = 3.846E+26;

/// One blob (`AddParticle`, RI §5.9): its velocity in its world, its start radius and growth speed, `DoubleData.z`, its
/// turn (`Rotation.w · 180` degrees, in radians here).
#[derive(Clone, Debug)]
struct Blob {
    velocity: DVec3,
    radius0: f64,
    growth: f64,
    seed: f32,
    angle: f32,
}

/// One supernova (`Nova`, RI §3.5).
#[derive(Clone, Debug)]
struct Nova {
    collision: ObjectRef,
    name: String,
    shell: ShellId,
    /// The light's place (the star's at the explosion) and the blobs' origin (`star.Position + 2 · star.Velocity ·
    /// TimeDelta`), world m; the star's velocity (the blobs' `StartVelocity`).
    light_at_m: DVec3,
    origin_m: DVec3,
    start_velocity: DVec3,
    progenitor_radius_m: f64,
    gradient: f32,
    /// Simulated seconds since it began.
    age: f64,
    /// `Nova.Luminosity` (W): the shell's while it is there.
    luminosity: f64,
    shell_alive: bool,
    blobs: Vec<Blob>,
    /// This frame's places (SE) of the light and the blobs, and the blobs' radii (m).
    shown_light: UPos,
    shown_blobs: Vec<(UPos, f64)>,
}

/// The supernovae alive.
#[derive(Resource, Default)]
pub(super) struct Novas {
    watch: StepWatch<()>,
    novas: Vec<Nova>,
    /// Lights were published last frame (so the list is emptied once when they stop).
    published: bool,
}

/// `∫ slow` over a blob's age: 1 until 375 years, falling linearly to 0 at 30,000 (`NovaRenderer.cs:114-116`).
fn slowed_time(age: f64) -> f64 {
    let span = STOPPED_AT_S - SLOW_FROM_S;
    let t = age.clamp(0.0, STOPPED_AT_S);
    if t <= SLOW_FROM_S { t } else { SLOW_FROM_S + (t - SLOW_FROM_S) - (t - SLOW_FROM_S).powi(2) / (2.0 * span) }
}

/// A random unit vector (Unity's `Random.onUnitSphere`).
fn unit_vector(d: &mut Draws) -> DVec3 {
    let z = d.range((-1.0, 1.0));
    let phi = d.range((0.0, std::f64::consts::TAU));
    let r = (1.0 - z * z).max(0.0).sqrt();
    DVec3::new(r * phi.cos(), r * phi.sin(), z)
}

/// The blobs of a star of radius `r` moving at `velocity` (`Nova.Initialize` :193-267, `AddParticle` :286-306).
fn blobs(d: &mut Draws, velocity: DVec3, r: f64) -> Vec<Blob> {
    let mut dir = unit_vector(d);
    (0..NOVA_BLOBS)
        .map(|_| {
            let v = velocity + dir * d.range(BLOB_SPEED) * C;
            dir = unit_vector(d);
            let growth = C * d.range(BLOB_GROWTH);
            let seed = d.range((0.1, 1.0)) as f32;
            let (x, y, z) = (d.range((-180.0, 180.0)), d.range((-180.0, 180.0)), d.range((-180.0, 180.0)));
            // Unity's `Euler(x, y, z)` (z, then x, then y); only its w is read: `Rotation.w · 180` degrees.
            let q = Quat::from_euler(EulerRot::YXZ, (y as f32).to_radians(), (x as f32).to_radians(), (z as f32).to_radians());
            Blob { velocity: v, radius0: 2.0 * r, growth, seed, angle: (q.w * 180.0).to_radians() }
        })
        .collect()
}

impl Nova {
    /// A blob's place (world m) and radius (m) at the nova's age (`NovaRenderer.LateUpdate` :99-217 summed over its frames).
    fn blob_at(&self, b: &Blob) -> (DVec3, f64) {
        let s = slowed_time(self.age);
        let pos = self.origin_m + self.start_velocity * self.age + (b.velocity - self.start_velocity) * (MOVE_FACTOR * s);
        (pos, (b.radius0 + b.growth * MOVE_FACTOR * s).min(MAX_RADIUS_M))
    }

    /// Its light while it shines: its shell's, or (US's own, `tune::NOVA_LIGHT_ENDS` off) its last for good.
    fn light(&self) -> Option<LooseLight> {
        (self.shell_alive || !tune::NOVA_LIGHT_ENDS).then(|| LooseLight {
            pos: self.shown_light,
            radius_m: self.progenitor_radius_m,
            light: StarLight { luminosity_w: self.luminosity, temperature_k: f64::from(light_temperature(self.gradient)) },
            full: true,
            on: None,
        })
    }
}

/// The blackbody temperature (K) whose light colour points the nearest way to US's nova light colour for a colour
/// column (RI §5.9: `normalize(lut[16g] 0.5 + lut[16g + 64] 0.3 + lut[16g + 128] 0.2 + lut[16g + 192] 0.1)`, the lookup's
/// raw values, rows from the bottom), per column; the shipped tables are read once. 5,772 K where they cannot be read.
fn light_temperature(gradient: f32) -> f32 {
    static TABLE: OnceLock<[f32; 16]> = OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let made = nova_temperatures();
        if let Err(e) = &made {
            warn!("throw: the supernova light's colour tables did not load ({e}): its light is 5772 K");
        }
        made.unwrap_or([5772.0; 16])
    });
    t[((16.0 * gradient) as usize).min(15)]
}

fn csv_rows(file: &str) -> Result<Vec<Vec<f32>>, String> {
    let text = String::from_utf8(read_usim(file)?).map_err(|e| format!("{file}: {e}"))?;
    text.lines().skip(1).map(|l| l.split(',').map(|v| v.trim().parse::<f32>().map_err(|e| format!("{file}: {e}"))).collect()).collect()
}

fn nova_temperatures() -> Result<[f32; 16], String> {
    let crab = csv_rows("tables/crab_nebula_lookup_16x16.csv")?;
    let ramp = csv_rows("tables/blackbody_ldr_ramp_1x512.csv")?;
    if crab.len() != 256 || ramp.len() != 512 || crab.iter().chain(&ramp).any(|r| r.len() < 6) {
        return Err("a table of the wrong size".into());
    }
    // (The ramp spans 0..31,000 K over its 512 rows, `v = T / 31000`.)
    let ramp_dirs: Vec<(f32, Vec3)> = ramp.iter().enumerate().map(|(i, r)| ((i as f32 + 0.5) / 512.0 * 31000.0, Vec3::new(r[1], r[2], r[3]).normalize_or_zero())).collect();
    let mut out = [0.0; 16];
    for (col, t) in out.iter_mut().enumerate() {
        let px = |i: usize| Vec3::new(crab[i][3], crab[i][4], crab[i][5]) / 255.0;
        let colour = (px(col) * 0.5 + px(col + 64) * 0.3 + px(col + 128) * 0.2 + px(col + 192) * 0.1).normalize_or_zero();
        *t = ramp_dirs.iter().max_by(|a, b| a.1.dot(colour).total_cmp(&b.1.dot(colour))).map_or(5772.0, |r| r.0);
    }
    Ok(out)
}

impl Novas {
    fn start(&mut self, c: (ObjectRef, &str), e: (BodyId, ShellId, DVec3, DVec3, f64), dt: f64) {
        let (id, shell, position, velocity, radius) = e;
        let mut d = Draws::new(id);
        let gradient = d.unit() as f32;
        let nova = Nova {
            collision: c.0,
            name: c.1.to_string(),
            shell,
            light_at_m: position,
            origin_m: position + 2.0 * velocity * dt,
            start_velocity: velocity,
            progenitor_radius_m: radius,
            gradient,
            age: 0.0,
            // `max(ΔL, 1)` until the shell's first light (`ExpandExplosionSystem` :146-155).
            luminosity: 1.0,
            shell_alive: true,
            blobs: blobs(&mut d, velocity, radius),
            shown_light: UPos::ZERO,
            shown_blobs: Vec::new(),
        };
        info!(
            "throw: a supernova in {}'s collision: {} blobs from a star of {:.0} km, its light published (colour column {:.2}, {:.0} K)",
            nova.name,
            nova.blobs.len(),
            radius / 1000.0,
            gradient,
            light_temperature(gradient)
        );
        if self.novas.len() >= tune::NOVA_POOL {
            self.novas.remove(0);
        }
        self.novas.push(nova);
    }

    /// `throw effects`' lines.
    pub fn summary(&self) -> Vec<String> {
        self.novas
            .iter()
            .map(|n| {
                format!(
                    "supernova in {}'s collision: {:.1} days, {} blobs, light {:.3e} W ({})",
                    n.name,
                    n.age / 86400.0,
                    n.blobs.len(),
                    n.luminosity,
                    if n.light().is_some() { "published" } else { "ended" }
                )
            })
            .collect()
    }
}

/// Each frame after the bridge: in every stepped collision a supernova begins, follows its shell's light, ages with the
/// frame's simulated time and loses its light with its shell; every nova is placed through its collision's `Shown`; the
/// lights that shine go to [`LooseLights`].
pub(super) fn take_novas(mut novas: ResMut<Novas>, mut worlds: ResMut<ThrowWorlds>, mut lights: ResMut<LooseLights>, data: Res<SeData>, sim: Res<SimTime>) {
    let n = &mut *novas;
    if worlds.is_empty() && n.watch.is_empty() && n.novas.is_empty() && !n.published {
        return;
    }
    let eph = Ephemeris::new(&data.catalog);
    n.watch.begin();
    let mut alive = Vec::new();
    for c in worlds.iter_mut() {
        alive.push(c.target);
        let stepped = n.watch.observe(c.target, c.stats.frames, || ()).stepped;
        let shown = c.shown(eph.position(c.target, sim.jd));
        let (collision, name) = (c.target, c.name.clone());
        let w = c.world();
        if stepped {
            let dt = w.simulation().time_delta;
            for nova in n.novas.iter_mut().filter(|v| v.collision == collision) {
                nova.age += dt;
            }
            for e in &w.report().events {
                match *e {
                    ReportEvent::Supernova { id, shell, position, velocity, progenitor_radius, .. } => {
                        n.start((collision, &name), (id, shell, position, velocity, progenitor_radius), dt);
                    }
                    ReportEvent::SupernovaLight { shell, luminosity } => {
                        for v in n.novas.iter_mut().filter(|v| v.collision == collision && v.shell == shell && v.shell_alive) {
                            v.luminosity = luminosity;
                        }
                    }
                    ReportEvent::ShellDissipated { shell } => {
                        for v in n.novas.iter_mut().filter(|v| v.collision == collision && v.shell == shell && v.shell_alive) {
                            v.shell_alive = false;
                            let ends = if tune::NOVA_LIGHT_ENDS { "its light ends with it" } else { "its light stays on (US's own)" };
                            info!("throw: the supernova's shell in {name}'s collision dissipated after {:.1} days at {:.3e} W: {ends}", v.age / 86400.0, v.luminosity);
                        }
                    }
                    _ => {}
                }
            }
        }
        for v in n.novas.iter_mut().filter(|v| v.collision == collision) {
            v.shown_light = shown.to_se(v.light_at_m);
            let places: Vec<(UPos, f64)> = v.blobs.iter().map(|b| v.blob_at(b)).map(|(p, r)| (shown.to_se(p), r)).collect();
            v.shown_blobs = places;
        }
    }
    n.watch.finish();
    n.novas.retain(|v| {
        let keep = alive.contains(&v.collision) && v.age <= MAX_AGE_S;
        if !keep {
            info!("throw: the supernova in {}'s collision is gone (its collision ended or it reached US's 200,000 years)", v.name);
        }
        keep
    });
    let shining: Vec<LooseLight> = n.novas.iter().filter_map(Nova::light).collect();
    if !shining.is_empty() || n.published {
        n.published = !shining.is_empty();
        lights.set(LooseSource::Novas, shining);
    }
}

/// Builds this frame's [`NovaLook`]: every blob in camera-relative render space at its nova's far-space factor, sorted
/// back to front (US's sort by distance); writes nothing while there is no nova (only the frame that empties it).
pub(super) fn build_nova_look(novas: Res<Novas>, mut look: ResMut<NovaLook>, cam: Res<FlyCamera>, space: Res<ScaledSpace>, time: Res<Time>) {
    if novas.novas.is_empty() {
        if !look.is_empty() {
            *look = NovaLook::default();
        }
        return;
    }
    let mut out: Vec<(f64, NovaBlob)> = Vec::with_capacity(novas.novas.len() * NOVA_BLOBS);
    for v in &novas.novas {
        if v.shown_blobs.len() != v.blobs.len() {
            continue;
        }
        let k = space.factor(v.shown_light.delta_m(cam.pos).length());
        let render: Vec<(Vec3, f32)> = v.shown_blobs.iter().map(|(p, r)| ((p.delta_m(cam.pos) * k).as_vec3(), (r * k * SCALE_BIAS) as f32)).collect();
        // `_WorldPosition` and `_Radius` (render space); `_RealRadius` (m) from the world's places.
        let centroid = render.iter().map(|p| p.0).sum::<Vec3>() / render.len() as f32;
        let radius = render.iter().map(|(p, s)| p.distance(centroid) + s).fold(0.0f32, f32::max);
        let world: Vec<(DVec3, f64)> = v.blobs.iter().map(|b| v.blob_at(b)).collect();
        let mean = world.iter().map(|p| p.0).sum::<DVec3>() / world.len() as f64;
        let real = world.iter().map(|(p, r)| p.distance(mean) + r).fold(0.0f64, f64::max).max(1.0);
        let age = (1.0 - v.age / MAX_AGE_S).clamp(0.0, 1.0);
        let emission = v.luminosity / (4.0 * std::f64::consts::PI * real * real) / 1000.0;
        let nova = [real as f32, age as f32, (v.luminosity / SUN_W) as f32, emission as f32];
        for (b, (p, size)) in v.blobs.iter().zip(&render) {
            let speed = (b.velocity.length_squared() / (COLOUR_SPEED * COLOUR_SPEED) * age).clamp(0.0, 1.0) as f32;
            out.push((
                f64::from(p.length()),
                NovaBlob { position: p.to_array(), size: *size, color: [speed, b.seed, v.gradient, b.angle], centre: centroid.to_array(), radius, nova },
            ));
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    *look = NovaLook { blobs: Arc::new(out.into_iter().map(|b| b.1).collect()), seconds: time.elapsed_secs_wrapped() };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blobs: 60, centres at 1.25 x 1-10 % of light's speed, radii starting at twice the star's and growing at 1.25 x
    /// 0.5-5 % of light's speed (RI §5.9); the slow-down's integral is US's per-frame sum.
    #[test]
    fn the_blobs_move_as_us() {
        let mut d = Draws::new(BodyId { index: 4, version: 1 });
        let v0 = DVec3::new(1000.0, 0.0, 0.0);
        let bs = blobs(&mut d, v0, 7.0e8);
        assert_eq!(bs.len(), 60);
        for b in &bs {
            let rel = (b.velocity - v0).length() / C;
            assert!((0.01..=0.1).contains(&rel), "{rel}");
            assert!((0.005 * C..=0.05 * C).contains(&b.growth) && b.radius0 == 1.4e9);
            assert!((0.1..=1.0).contains(&b.seed));
        }
        let nova = Nova {
            collision: ObjectRef::Body(1),
            name: String::new(),
            shell: ShellId { index: 1, version: 1 },
            light_at_m: DVec3::ZERO,
            origin_m: DVec3::ZERO,
            start_velocity: v0,
            progenitor_radius_m: 7.0e8,
            gradient: 0.5,
            age: 86400.0,
            luminosity: 1.0,
            shell_alive: true,
            blobs: bs.clone(),
            shown_light: UPos::ZERO,
            shown_blobs: Vec::new(),
        };
        let (p, r) = nova.blob_at(&bs[0]);
        assert!((p - (v0 * 86400.0 + (bs[0].velocity - v0) * 1.25 * 86400.0)).length() < 1.0);
        assert!((r - (1.4e9 + bs[0].growth * 1.25 * 86400.0)).abs() < 1.0);
        // The slow-down summed frame by frame (midpoints, a 3-year step) matches the closed form, on the slope and past it.
        let slow = |t: f64| 1.0 - ((t - SLOW_FROM_S) / (STOPPED_AT_S - SLOW_FROM_S)).clamp(0.0, 1.0);
        for end in [5.0e11, 1.0e12] {
            let (mut t, mut sum, dt) = (0.0, 0.0, 1.0e8);
            while t < end {
                sum += slow(t + 0.5 * dt) * dt;
                t += dt;
            }
            assert!((sum - slowed_time(t)).abs() / sum < 1e-6, "{sum} {}", slowed_time(t));
        }
        assert_eq!(slowed_time(1.0e9), 1.0e9);
    }

    /// The light: published while the shell lives; with US's fix switch it ends with the shell (US's own: kept on).
    #[test]
    fn the_light_ends_with_the_shell() {
        let mut n = Novas::default();
        n.start((ObjectRef::Body(1), "Sun"), (BodyId { index: 2, version: 1 }, ShellId { index: 1, version: 1 }, DVec3::ZERO, DVec3::ZERO, 7.0e8), 10.0);
        let v = &mut n.novas[0];
        v.luminosity = 1.6e36;
        assert_eq!(v.light().map(|l| (l.light.luminosity_w, l.full)), Some((1.6e36, true)));
        v.shell_alive = false;
        assert_eq!(v.light().is_none(), tune::NOVA_LIGHT_ENDS);
    }

    /// The light's temperature per colour column comes from the shipped tables and lies on the ramp.
    #[test]
    fn the_light_temperatures_come_from_the_tables() {
        let t = nova_temperatures().unwrap();
        assert!(t.iter().all(|&k| (0.0..31000.0).contains(&k) && k > 600.0), "{t:?}");
    }
}
