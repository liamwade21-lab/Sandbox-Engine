//! The bridge: each frame every collision's world is stepped (its clock keeps it on the game's: `clock.rs`), then what
//! the rest of the game reads is written, in the frame of the collision's main body (`frames::Shown`). A body that
//! stands for a catalog body writes its `BodyOverride` (its place, the anchor while it is the main body; turn, radius,
//! mass; a star's light; gone when it died); every other body goes into [`ThrownBodies`], rebuilt each frame, which is
//! all the drawing reads, the star-like ones listed again in [`ThrownStars`] with their kind and light. A collision just
//! started gets its system's suns first, and after each frame they are put where their stars are and given their light
//! (`worlds/suns.rs`). Nothing non-finite is ever written: a collision whose world turns non-finite is ended first. Runs
//! in `PostUpdate` after `SystemSteps::Select` and before `SystemSteps::Bodies`, so it asks the ephemeris for the
//! anchors itself. With no collision it returns at once.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;
use se_core::usim::surface::HeightMaps;
use se_core::usim::{Body, BodyId, FrameOutput, StarKind, SubstepBudget, Tags};

use super::surface::{Gate, SurfaceHook};
use super::worlds::{Collision, End, GameFrame, Kind, ThrowWorlds};
use super::{BodyOverrides, frames, tune};
use crate::data::SeData;
use crate::universe::{SimTime, TimingMode};

/// A world body that stands for no catalog body, as the drawing needs it.
#[derive(Clone, Copy, Debug)]
pub struct ThrownBody {
    pub pos: UPos,
    pub radius_m: f64,
    /// Its mass (kg): the panel's path preview at a thrown body pulls with it.
    pub mass_kg: f64,
    pub orient: DQuat,
    /// For a thrown body, its tidal shape (`frames::stretch` of the core's deformation): the semi-axes over `radius_m`
    /// along the axes of `shape_frame` (body frame to the ellipsoid's axes); a sphere (1, the identity) for a fragment
    /// or before the body's first deformation frame.
    pub shape: DVec3,
    pub shape_frame: DQuat,
    /// Its surface temperature (K; 0 for a body without one).
    pub temperature_k: f32,
    pub kind: Kind,
    /// The target of the collision it belongs to.
    pub collision: ObjectRef,
    /// Its id in its world: stable for its life, so a fragment's look drawn from it at birth stays (`fragments.rs`).
    pub id: BodyId,
    /// Where its collision is shown (`frames::Shown::centre`, its main body's place): the drawing scales the whole
    /// collision into the far space by this one point, as a planet's parts share its centre's factor.
    pub centre: UPos,
    pub density_kg_m3: f64,
    /// The power it radiates (W; US's `RadiatedPower`, 0 without a temperature): its glow's brightness.
    pub radiated_power_w: f64,
    /// Its particle's lifetime energy, start energy and inverse start energy (US's `ParticleComponent`; all 0 for a body
    /// without one): gas fades by them.
    pub energy: f64,
    pub start_energy: f64,
    pub inverse_start_energy: f64,
    /// It is a black hole (US's `BlackHole` tag): not drawn as a rock.
    pub black_hole: bool,
    /// For a thrown body, the material whose colour US draws it in (`MaterialData.Hashcode`, rendering-surface.md
    /// §5.18): its radial profile's outermost layer, else its most prevalent material; `None` for a fragment or a body
    /// with no material.
    pub outer_material: Option<i32>,
    /// For a thrown body, its own height maps as the core made them (`Body::height_maps`: the maps its surface tile is
    /// seeded from), which the drawing uses; `None` for a fragment or a body without an appearance.
    pub height_maps: Option<HeightMaps>,
}

/// This frame's thrown bodies and fragments of every collision.
#[derive(Resource, Default)]
pub struct ThrownBodies(pub Vec<ThrownBody>);

/// A star-like body among this frame's [`ThrownBodies`] (a thrown star, white dwarf, neutron star or black hole, or
/// what a star thrown at left when it died): its kind and light. Its place, radius and temperature are its
/// `ThrownBodies` entry's, at `index`. `stars.rs` draws the stars, white dwarfs and neutron stars, `draw.rs` the black
/// holes; neither draws them as rocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThrownStar {
    /// Its entry in `ThrownBodies` this frame.
    pub index: usize,
    pub kind: StarKind,
    /// Its luminosity (W; US's `Luminosity`, 0 for a black hole).
    pub luminosity_w: f64,
}

/// This frame's star-like bodies of every collision, rebuilt with [`ThrownBodies`].
#[derive(Resource, Default)]
pub struct ThrownStars(pub Vec<ThrownStar>);

impl ThrownStars {
    /// The star-like body at `ThrownBodies` entry `index`, if it is one.
    pub fn at(&self, index: usize) -> Option<&ThrownStar> {
        self.0.iter().find(|s| s.index == index)
    }
}

/// `throw trace FILE`: one row per world body per frame, with the columns of the recordings' `frames.csv` (the
/// decompile's `docs/golden-traces.md` §1). `frame` counts the collision's frames from 0; `bodyId` is the entity index
/// (the port has no managed ids); `name` is the target's, the thrown body's kind, or `fragment`.
#[derive(Resource, Default)]
pub(super) struct ThrowTrace {
    file: Option<BufWriter<File>>,
}

impl ThrowTrace {
    const HEADER: &'static str =
        "frame,step,advance,simtime,index,version,bodyId,name,mass,radius,density,px,py,pz,vx,vy,vz,wx,wy,wz,tcore,tsurf,comp,alive,initial";

    pub(super) fn start(&mut self, path: &Path) -> std::io::Result<()> {
        let mut f = BufWriter::new(File::options().create(true).append(true).open(path)?);
        writeln!(f, "{}", Self::HEADER)?;
        self.file = Some(f);
        Ok(())
    }

    pub(super) fn stop(&mut self) -> bool {
        self.file.take().is_some_and(|mut f| f.flush().is_ok())
    }

    fn rows(&mut self, c: &mut Collision, out: &FrameOutput) {
        let Some(f) = self.file.as_mut() else { return };
        let frame = c.stats.frames.saturating_sub(1);
        let ids: Vec<BodyId> = c.world().bodies().filter(|(_, b)| !b.is_pending()).map(|(id, _)| id).collect();
        let labels: Vec<(BodyId, String, bool)> = ids.into_iter().map(|id| (id, c.label(id), c.is_initial(id))).collect();
        let world = c.world();
        let (step, simtime) = (world.state().elapsed_step_count, world.state().elapsed_time);
        for (id, label, initial) in labels {
            let Some(b) = world.body(id) else { continue };
            if writeln!(f, "{}", row(frame, step, out.advance_time, simtime, id, &label, b, initial)).is_err() {
                warn!("throw: trace: writing failed, the trace stops");
                self.file = None;
                return;
            }
        }
    }

    fn flush(&mut self) {
        if let Some(f) = self.file.as_mut() {
            let _ = f.flush();
        }
    }
}

/// One `frames.csv` row.
#[allow(clippy::too_many_arguments)]
fn row(frame: u64, step: i64, advance: f64, simtime: f64, id: BodyId, name: &str, b: &Body, initial: bool) -> String {
    let (p, v, w) = (b.position.value, b.velocity.value, b.angular_velocity.value);
    let (tcore, tsurf) = b.temperature.map_or((String::new(), String::new()), |t| (t.core.to_string(), t.surface.to_string()));
    let mut comp: Vec<(i32, f64)> = Vec::new();
    for bucket in &b.material_buckets {
        match comp.iter_mut().find(|c| c.0 == bucket.material_id) {
            Some(c) => c.1 += bucket.mass,
            None => comp.push((bucket.material_id, bucket.mass)),
        }
    }
    let comp: Vec<String> = comp.iter().map(|(m, kg)| format!("{m}:{kg:?}")).collect();
    format!(
        "{frame},{step},{advance:?},{simtime:?},{},{},{},{name},{:?},{:?},{:?},{:?},{:?},{:?},{:?},{:?},{:?},{:?},{:?},{:?},{tcore},{tsurf},{},1,{}",
        id.index,
        id.version,
        id.index,
        b.mass.value,
        b.radius.value,
        b.density.value,
        p.x,
        p.y,
        p.z,
        v.x,
        v.y,
        v.z,
        w.x,
        w.y,
        w.z,
        comp.join(";"),
        u8::from(initial)
    )
}

/// The smoothed frame time the worlds' frame rate is read from (`None` until the first frame).
#[derive(Default)]
pub(super) struct FrameRate(Option<f32>);

impl FrameRate {
    /// US's `FPSCounter.FPS` for this frame: the game's real frame rate, smoothed; in a test run's fixed-frame timing
    /// the rate its clock steps at, so runs repeat (the fragment budget reads it). Never 0 or NaN.
    fn update(&mut self, real_dt: f32, mode: &TimingMode) -> f32 {
        let fps = if mode.real_time {
            if real_dt.is_finite() && real_dt > 0.0 {
                let avg = self.0.map_or(real_dt, |a| a + (real_dt - a) * tune::FPS_SMOOTHING);
                self.0 = Some(avg);
            }
            self.0.map_or(tune::FPS_UNTIL_READING, |a| 1.0 / a)
        } else {
            mode.fps as f32
        };
        if fps.is_finite() && fps > 0.0 { fps } else { tune::FPS_UNTIL_READING }
    }
}

/// How quickly a collision target's drawn stretch follows its deformation (s of the game's frame clock: real time, or
/// a test run's fixed frames; ours). The target is drawn with the nearest shape along its own axes (`TargetRest`), and a
/// tidal bulge sweeps those axes as the planet spins under it: at 100,000x Earth turns 7 degrees a frame and the drawn
/// shape breathed by ±1.2 % (±80 km) at about 5 Hz under a 5 solar mass black hole at 3 million km (measured
/// 2026-12-07, its largest step a frame 1.2 %); 0.3 s brings that to ±0.2 % (largest step 0.12 %), while a change
/// slower than a second (the bulge's sweep at up to about 10,000x) is followed 0.3 s late.
const STRETCH_SMOOTHING_S: f64 = 0.3;
/// A target's stretch within this of its rest on every axis (a factor; ours) is drawn as its catalog shape exactly: what
/// the core's own settling leaves of a deformation nothing pulls (2e-6, measured at 100,000x with only a 10 km rock in
/// its world), and what a relaxed stretch comes back to, 64 m on Earth (under a pixel from orbit).
const STRETCH_AT_REST: f64 = 1.0e-5;

/// One collision target's drawn stretch: its deformation's lengths along its own axes at rest (`frames::axis_lengths`
/// when its collision was first seen), the stretch drawn now (factors on its catalog shape) and the collision's frame
/// count at the last look (a count not past it is a new collision on the same body, or a world not stepped since).
struct Rest {
    frames: u64,
    lengths: DVec3,
    drawn: DVec3,
}

/// Every collision target's [`Rest`].
#[derive(Default)]
pub(super) struct TargetRest(HashMap<ObjectRef, Rest>);

impl TargetRest {
    /// The target's drawn shape this frame, from its catalog shape (`catalog`), `dt` s after the last: stretched along
    /// its own axes (the nearest shape without a turn: the readers of a planet's shape take no turned one yet,
    /// `throw/CLAUDE.md`), smoothed over [`STRETCH_SMOOTHING_S`]. The catalog's exactly while its deformation is within
    /// [`STRETCH_AT_REST`] of the one it began with, and for a body without one (a black hole).
    fn shape(&mut self, c: &mut Collision, catalog: DVec3, dt: f64) -> DVec3 {
        let (target, frames) = (c.target, c.stats.frames);
        let Some(f) = c.main_body().and_then(|b| b.deformation_state.as_deref()).map(|d| d.deformation) else { return catalog };
        let lengths = frames::axis_lengths(&f);
        let rest = self.0.entry(target).or_insert(Rest { frames, lengths, drawn: DVec3::ONE });
        // Not stepped since it was seen (a world held for its seed, or a new collision): what it is now is its rest.
        if rest.frames >= frames {
            (rest.lengths, rest.drawn) = (lengths, DVec3::ONE);
        }
        rest.frames = frames;
        rest.drawn = follow(rest.drawn, frames::target_stretch(lengths, rest.lengths), dt);
        catalog * rest.drawn
    }
}

/// The drawn stretch `dt` s on from `drawn`, following `stretch` (both factors on the catalog shape): exactly 1 within
/// [`STRETCH_AT_REST`] of it, smoothed over [`STRETCH_SMOOTHING_S`], and exactly what it follows once a step is too
/// small to tell (so the catalog's shape comes back bit for bit).
fn follow(drawn: DVec3, stretch: DVec3, dt: f64) -> DVec3 {
    let want = if (stretch - DVec3::ONE).abs().max_element() < STRETCH_AT_REST { DVec3::ONE } else { stretch };
    let k = if dt > 0.0 { 1.0 - (-dt / STRETCH_SMOOTHING_S).exp() } else { 0.0 };
    let next = drawn + (want - drawn) * k;
    if (want - next).abs().max_element() < STRETCH_AT_REST * 1.0e-3 { want } else { next }
}

/// Steps every collision one frame and writes the overrides and [`ThrownBodies`]. A collision that must end (a body
/// turned non-finite, or nothing left to do) ends here, its target restored, before anything of it is written.
#[allow(clippy::too_many_arguments)]
pub(super) fn step_worlds(
    mut worlds: ResMut<ThrowWorlds>,
    (mut thrown, mut stars): (ResMut<ThrownBodies>, ResMut<ThrownStars>),
    mut overrides: ResMut<BodyOverrides>,
    mut trace: ResMut<ThrowTrace>,
    data: Res<SeData>,
    sim: Res<SimTime>,
    time: Res<Time>,
    real: Res<Time<Real>>,
    mode: Res<TimingMode>,
    (mut rate, mut rest): (Local<FrameRate>, Local<TargetRest>),
    mut surface: SurfaceHook,
) {
    surface.begin(&worlds);
    if worlds.is_empty() {
        if !rest.0.is_empty() {
            rest.0.clear();
        }
        if !thrown.0.is_empty() {
            thrown.0.clear();
        }
        if !stars.0.is_empty() {
            stars.0.clear();
        }
        return;
    }
    let (origin, n) = (worlds.origin(), worlds.len() as f64);
    let g = GameFrame {
        jd: sim.jd,
        rate: sim.rate,
        // Paused or running backwards: the worlds freeze (`clock.rs` gives them no time at all: US eases radii by real
        // time even at speed 0).
        frozen: sim.paused || !(sim.rate > 0.0),
        dt: time.delta_secs(),
        real_dt: real.delta_secs(),
        fps: rate.update(real.delta_secs(), &mode),
        wall_ms: mode.real_time.then(|| origin.elapsed().as_millis() as i32),
    };
    let eph = Ephemeris::new(&data.catalog);
    // A collision just started gets its system's suns before its world's first frame.
    worlds.light(&data.catalog, &eph, &overrides, sim.jd);
    let mut ended = Vec::new();
    thrown.0.clear();
    stars.0.clear();
    for c in worlds.iter_mut() {
        // Each world takes its share of the frame's real time: its clock runs N times fast for N worlds.
        let mut clock = || origin.elapsed().as_secs_f64() * n;
        let budget = if mode.real_time { SubstepBudget::RealTime(&mut clock) } else { SubstepBudget::Unbudgeted };
        // The surface grid's hook: readbacks given back before the step, the frame's GPU jobs sent after it; a world
        // waiting for its target's seed is not stepped (its clock makes the time up afterwards); a world whose surface
        // job could not run ends as the safety net ends one.
        match surface.before_step(c, !mode.real_time) {
            Gate::Step => {
                let (out, end) = c.run_frame(&g, budget);
                trace.rows(c, &out);
                if let Some(end) = end {
                    ended.push((c.target, end));
                    continue;
                }
                surface.after_step(c, !mode.real_time);
            }
            Gate::Hold => {}
            Gate::End(end) => {
                ended.push((c.target, end));
                continue;
            }
        }
        let shown = c.shown(eph.position(c.target, sim.jd));
        let mut o = c.target_override(&shown);
        if !o.gone {
            o.shape = rest.shape(c, o.shape, f64::from(g.dt));
        }
        overrides.set(c.target, o);
        // The suns where the next frame's light comes from: their stars at this frame's end, with their light now (a star
        // in a collision of its own: its override's, written above if its collision ran first, else the frame before).
        c.place_suns(&eph, sim.jd, &overrides);
        let target = c.target;
        for (id, b, kind) in c.others() {
            if let Some(kind) = StarKind::of(b) {
                stars.0.push(ThrownStar { index: thrown.0.len(), kind, luminosity_w: b.luminosity.map_or(0.0, |l| l.value) });
            }
            let particle = b.managed.as_ref().and_then(|m| m.particle.as_ref());
            // A thrown body's tidal shape, truly turned (a fragment is drawn round).
            let stretch = if kind == Kind::Thrown { b.deformation_state.as_deref().and_then(|d| frames::stretch(d.eigenvectors, d.eigenvalues)) } else { None };
            let stretch = stretch.unwrap_or(frames::Stretch::NONE);
            thrown.0.push(ThrownBody {
                pos: shown.to_se(b.position.value),
                radius_m: b.radius.value,
                mass_kg: b.mass.value,
                orient: frames::to_se_turn(b.rotation.value),
                shape: stretch.axes,
                shape_frame: stretch.frame,
                temperature_k: b.temperature.map_or(0.0, |t| t.surface),
                kind,
                collision: target,
                id,
                centre: shown.centre,
                density_kg_m3: b.density.value,
                radiated_power_w: b.temperature.map_or(0.0, |t| t.radiated_power),
                energy: particle.map_or(0.0, |p| p.energy),
                start_energy: particle.map_or(0.0, |p| p.start_energy),
                inverse_start_energy: particle.map_or(0.0, |p| p.inverse_start_energy),
                black_hole: b.tags.contains(Tags::BLACK_HOLE),
                outer_material: if kind == Kind::Thrown { outer_material(b) } else { None },
                height_maps: if kind == Kind::Thrown { b.height_maps } else { None },
            });
        }
    }
    for (target, end) in ended {
        rest.0.remove(&target);
        let names = worlds.reset(Some(target), &mut overrides);
        match end {
            End::Broken(line) => error!("{line}"),
            End::Done => info!(
                "throw: {}'s collision ends by itself: nothing thrown is left and nothing touched it (its slot is free)",
                names.join(", ")
            ),
        }
    }
    trace.flush();
}

/// The material a body is drawn in (`AppearanceComponent.cs:1323-1352`): the outermost point of its radial profile
/// when it has one, else the material with the most mass (`GetMostPrevalentMaterial`).
fn outer_material(b: &Body) -> Option<i32> {
    if let Some(p) = b.profile_points.last() {
        return Some(p.material_id);
    }
    let mut sums: Vec<(i32, f64)> = Vec::new();
    for bucket in &b.material_buckets {
        match sums.iter_mut().find(|s| s.0 == bucket.material_id) {
            Some(s) => s.1 += bucket.mass,
            None => sums.push((bucket.material_id, bucket.mass)),
        }
    }
    sums.into_iter().reduce(|a, s| if s.1 > a.1 { s } else { a }).map(|s| s.0)
}

/// A one-line summary of a collision for `throw state`; `catalog_turn` is its target's turn in the catalog for the date
/// the world has reached (how far the drawn turn is from it shows the clock's work).
pub(super) fn state_line(c: &mut Collision, catalog_turn: DQuat) -> String {
    let [thrown, solid, gas] = c.counts();
    let off = c.offset_m().length();
    let main = c.main_body().map(|b| (b.mass.value, b.radius.value, b.temperature.map_or(f32::NAN, |t| t.surface), b.position.value.length()));
    let off_turn = c.target_alive().then(|| c.main_body().map(|b| frames::turn_angle(frames::to_se_turn(b.rotation.value), catalog_turn))).flatten();
    let off_turn = off_turn.map_or(String::new(), |a| format!(", turned {:.6} deg from the catalog's", a.to_degrees()));
    let what = if c.target_alive() { c.name.clone() } else { format!("{} gone; main body", c.name) };
    let main = match main {
        Some((m, r, t, drift)) => format!(
            "{what}: {m:.6e} kg, radius {:.3} km, surface {t:.2} K, {:.3} km from the orbit's place (its world has carried it {:.3} km){off_turn}",
            r / 1000.0,
            off / 1000.0,
            drift / 1000.0
        ),
        None => format!("{what}: none left"),
    };
    let (s, k) = (c.stats, c.clock);
    format!(
        "{main}; bodies: thrown {thrown}, solid fragments {solid}, gas fragments {gas}; births {}, deaths {}, removed far {}; \
         frame {}, game time {:.3} s, world time {:.3} s (lag {:.3} s; asked {:.1} s), real speed {:.1} s/s; frames handed: \
         last {:.3} s, longest {:.3} s; fastest body {:.3} km/s from the main body; quirks {}",
        s.births,
        s.deaths,
        s.removed_far,
        s.frames,
        k.game_s(),
        k.world_s(),
        k.lag_s(),
        s.asked_s,
        s.real_speed,
        s.last_frame_s,
        s.longest_frame_s,
        s.fastest_ms / 1000.0,
        c.quirks.name()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A target's drawn stretch: exactly the catalog's at rest and within `STRETCH_AT_REST` of it; a stretch is followed
    /// smoothly and reached exactly; when it relaxes the catalog's shape comes back bit for bit.
    #[test]
    fn a_targets_stretch_follows_and_comes_back_exactly() {
        let dt = 1.0 / 60.0;
        assert_eq!(follow(DVec3::ONE, DVec3::ONE, dt), DVec3::ONE);
        assert_eq!(follow(DVec3::ONE, DVec3::new(1.0 + 2.0e-6, 1.0 - 3.0e-6, 1.0), dt), DVec3::ONE);
        let stretch = DVec3::new(1.012, 0.985, 0.996);
        let first = follow(DVec3::ONE, stretch, dt);
        assert!(first.x > 1.0 && first.x < stretch.x && first.y < 1.0 && first.y > stretch.y, "{first}");
        let mut drawn = DVec3::ONE;
        for _ in 0..60 {
            drawn = follow(drawn, stretch, dt);
        }
        assert!((drawn - stretch).abs().max_element() < 0.04 * 0.015, "a second on: {drawn}");
        for _ in 0..600 {
            drawn = follow(drawn, stretch, dt);
        }
        assert_eq!(drawn, stretch);
        for _ in 0..600 {
            drawn = follow(drawn, DVec3::new(1.0, 1.0 + 4.0e-6, 1.0), dt);
        }
        assert_eq!(drawn, DVec3::ONE);
        // A frame with no time keeps what is drawn.
        assert_eq!(follow(first, stretch, 0.0), first);
    }
}
