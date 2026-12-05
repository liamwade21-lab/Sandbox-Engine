//! The bridge: each frame every collision's world is stepped, then what the rest of the game reads is written. A body
//! that stands for a catalog body writes its `BodyOverride` (place = anchor + world metres, turn, radius, mass; gone
//! when it died); every other body goes into [`ThrownBodies`], rebuilt each frame, which is all the drawing reads. Runs
//! in `PostUpdate` after `SystemSteps::Select` and before `SystemSteps::Bodies`, so it asks the ephemeris for the
//! anchors itself. With no collision it returns at once.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use bevy::math::DQuat;
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;
use se_core::usim::{Body, BodyId, FrameInput, FrameOutput, SubstepBudget};

use super::worlds::{Collision, Kind, ThrowWorlds};
use super::{BodyOverrides, frames, tune};
use crate::data::SeData;
use crate::universe::{SimTime, TimingMode};

/// A world body that stands for no catalog body, as the drawing needs it.
#[derive(Clone, Copy, Debug)]
pub struct ThrownBody {
    pub pos: UPos,
    pub radius_m: f64,
    pub orient: DQuat,
    /// Its surface temperature (K; 0 for a body without one).
    #[expect(dead_code, reason = "the design's field for the real look (P8): the stand-ins do not glow")]
    pub temperature_k: f32,
    pub kind: Kind,
    /// The target of the collision it belongs to.
    #[expect(dead_code, reason = "the design's field for the panel and the look (P8)")]
    pub collision: ObjectRef,
}

/// This frame's thrown bodies and fragments of every collision.
#[derive(Resource, Default)]
pub struct ThrownBodies(pub Vec<ThrownBody>);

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

/// Steps every collision one frame and writes the overrides and [`ThrownBodies`].
#[allow(clippy::too_many_arguments)]
pub(super) fn step_worlds(
    mut worlds: ResMut<ThrowWorlds>,
    mut thrown: ResMut<ThrownBodies>,
    mut overrides: ResMut<BodyOverrides>,
    mut trace: ResMut<ThrowTrace>,
    data: Res<SeData>,
    sim: Res<SimTime>,
    time: Res<Time>,
    real: Res<Time<Real>>,
    mode: Res<TimingMode>,
    mut rate: Local<FrameRate>,
) {
    if worlds.is_empty() {
        if !thrown.0.is_empty() {
            thrown.0.clear();
        }
        return;
    }
    let fps = rate.update(real.delta_secs(), &mode);
    // Paused or running backwards: the worlds freeze (US's physics cannot run backwards). The frame time is 0 too: US
    // eases radii by real time even at speed 0, and a speed reaches the world a frame late, which would let it run on.
    let frozen = sim.paused || !(sim.rate > 0.0);
    let (speed, dt) = if frozen { (0.0, 0.0) } else { (sim.rate, time.delta_secs()) };
    let (origin, n) = (worlds.origin(), worlds.len() as f64);
    let tick_count = origin.elapsed().as_millis() as i32;
    let eph = Ephemeris::new(&data.catalog);
    thrown.0.clear();
    for c in worlds.iter_mut() {
        // Each world takes its share of the frame's real time: its clock runs N times fast for N worlds.
        let mut clock = || origin.elapsed().as_secs_f64() * n;
        let budget = if mode.real_time { SubstepBudget::RealTime(&mut clock) } else { SubstepBudget::Unbudgeted };
        let out = c.world().step_frame(FrameInput { delta_time: dt, smooth_delta_time: dt, speed, budget, fps, tick_count });
        c.after_frame(out, real.delta_secs());
        trace.rows(c, &out);
        let anchor = eph.position(c.target, sim.jd);
        overrides.set(c.target, c.target_override(anchor));
        let target = c.target;
        let name = c.name.clone();
        for (id, b, kind) in c.others() {
            if !(b.position.value.is_finite() && b.radius.value.is_finite()) {
                error!("throw: {name}'s collision: body {id:?} has a non-finite place or radius ({:?}, {})", b.position.value, b.radius.value);
                continue;
            }
            thrown.0.push(ThrownBody {
                pos: frames::to_se_place(anchor, b.position.value),
                radius_m: b.radius.value,
                orient: frames::to_se_turn(b.rotation.value),
                temperature_k: b.temperature.map_or(0.0, |t| t.surface),
                kind,
                collision: target,
            });
        }
    }
    trace.flush();
}

/// A one-line summary of a collision for `throw state`.
pub(super) fn state_line(c: &mut Collision) -> String {
    let [thrown, solid, gas] = c.counts();
    let main = c.main_body().map(|b| (b.mass.value, b.radius.value, b.temperature.map_or(f32::NAN, |t| t.surface), b.position.value.length()));
    let what = if c.target_alive() { c.name.clone() } else { format!("{} gone; main body", c.name) };
    let main = match main {
        Some((m, r, t, off)) => {
            format!("{what}: {m:.6e} kg, radius {:.3} km, surface {t:.2} K, {:.3} km from the orbit's place", r / 1000.0, off / 1000.0)
        }
        None => format!("{what}: none left"),
    };
    let s = c.stats;
    format!(
        "{main}; bodies: thrown {thrown}, solid fragments {solid}, gas fragments {gas}; births {}, deaths {}, misses removed {}; \
         frame {}, ran {:.1} s of {:.1} s asked (lag {:.2} s, real speed {:.1} s/s); quirks {}",
        s.births,
        s.deaths,
        s.removed_far,
        s.frames,
        s.ran_s,
        s.asked_s,
        s.lag_s,
        s.real_speed,
        c.quirks.name()
    )
}
