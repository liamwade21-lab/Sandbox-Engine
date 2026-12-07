//! The camera shake at an impact: SE's own (US has none; the spec's "Sound and shake"). An impact of two major bodies
//! (a collision's, never a fragment's) shakes the view when the camera is within [`tune::SHAKE_RADII`] of the struck
//! body's radii of the contact (so always when it stands on that body's ground), by the impact's power reaching it (the
//! report's energy over the time the core spreads it, falling with distance), dying away in a few seconds. It turns the
//! view alone, after the camera's transform is set from `FlyCamera`, exactly as the Viltrumite mod's shake does
//! (`viltrumite/impact.rs` `apply_shake`, with the clouds' `ViewShake`): the camera, the player and everything physical
//! never move. Off in photo mode. With no shake alive nothing is done or written.

use std::f64::consts::{PI, TAU};

use bevy::prelude::*;
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;
use se_core::usim::{BodyId, ReportEvent, UsWorld};

use super::frames::Shown;
use super::sound::StepWatch;
use super::tune;
use super::worlds::ThrowWorlds;
use crate::camera::{FlyCamera, MainCamera};
use crate::data::SeData;
use crate::exposure::PhotoMode;
use crate::universe::SimTime;
use crate::volumetric_clouds::ViewShake;

/// One impact's shake: when it began (the shake's clock) and its strength (0..1).
#[derive(Clone, Copy, Debug)]
struct Kick {
    born: f64,
    strength: f64,
}

impl Kick {
    fn now(&self, clock: f64) -> f64 {
        self.strength * (-(clock - self.born) / tune::SHAKE_DECAY_S).exp()
    }
}

/// The last impact that shook (or would have), for `throw shake`.
#[derive(Clone, Debug)]
struct Last {
    collision: String,
    power_w: f64,
    distance_m: f64,
    radii: f64,
    strength: f64,
    /// Not shown: photo mode was on.
    photo: bool,
    born: f64,
    /// The largest turn the view was given since (degrees), and how long until it ended (s).
    peak_deg: f64,
    settled_s: Option<f64>,
}

/// The shakes alive.
#[derive(Resource, Default)]
pub(super) struct CameraShake {
    watch: StepWatch<()>,
    kicks: [Option<Kick>; tune::SHAKE_KICKS],
    /// Real seconds, counted while a shake lives.
    clock: f64,
    last: Option<Last>,
}

/// A shake's strength (0..1) for an impact of `power_w` W whose contact is `distance_m` from the camera, its crater's
/// estimated final radius `crater_m` and its struck body's radius `radius_m` (none beyond [`tune::SHAKE_RADII`] of it).
pub(super) fn kick_strength(power_w: f64, distance_m: f64, crater_m: f64, radius_m: f64) -> f64 {
    let radii = distance_m / radius_m;
    if !(radii < tune::SHAKE_RADII) || !(power_w > 0.0) {
        return 0.0;
    }
    let edge = ((tune::SHAKE_RADII - radii) / tune::SHAKE_EDGE_RADII).clamp(0.0, 1.0);
    let flux = power_w / (4.0 * PI * distance_m.max(crater_m).powi(2));
    let s = (flux.log10() - tune::SHAKE_LOG_FLUX_FELT) / (tune::SHAKE_LOG_FLUX_FULL - tune::SHAKE_LOG_FLUX_FELT);
    if s.is_finite() { s.clamp(0.0, 1.0) * edge } else { 0.0 }
}

/// An impact that started this frame in `w`, as the shake sees it: its power (W), its contact point through `shown`
/// (US's impact point: the struck body's centre plus its radius along the first normal), its crater's estimated final
/// radius and the struck body's radius (m). `None` for an impact the core has no record of or one that is not two
/// major bodies' (a fragment's).
pub(super) fn impact(w: &UsWorld, primary: BodyId, secondary: BodyId, energy: f64, shown: &Shown) -> Option<(f64, UPos, f64, f64)> {
    let imp = w.pairs().find_map(|(_, pe)| pe.impact_event.filter(|i| i.primary == Some(primary) && i.secondary == Some(secondary)))?;
    let (p, s) = (w.body(primary)?, w.body(secondary)?);
    if p.major_collider.is_none() || s.major_collider.is_none() || !(imp.max_duration > 0.0) {
        return None;
    }
    let r = p.radius.value;
    let at = shown.to_se(p.position.value + imp.world_normal_initial.as_dvec3() * r);
    Some((energy / imp.max_duration, at, imp.estimated_final_surface_radius, r))
}

/// Each frame after the bridge: every impact that started in a stepped collision gives a shake by its power where the
/// camera is (none in photo mode).
#[allow(clippy::too_many_arguments)]
pub(super) fn take_kicks(
    mut shake: ResMut<CameraShake>,
    mut worlds: ResMut<ThrowWorlds>,
    data: Res<SeData>,
    sim: Res<SimTime>,
    cam: Res<FlyCamera>,
    photo: Res<PhotoMode>,
) {
    let sh = &mut *shake;
    if worlds.is_empty() && sh.watch.is_empty() {
        return;
    }
    let eph = Ephemeris::new(&data.catalog);
    sh.watch.begin();
    for c in worlds.iter_mut() {
        if !sh.watch.observe(c.target, c.stats.frames, || ()).stepped {
            continue;
        }
        let shown = c.shown(eph.position(c.target, sim.jd));
        let name = c.name.clone();
        let w = c.world();
        for e in &w.report().events {
            let ReportEvent::ImpactStarted { primary, secondary, estimated_total_energy, .. } = *e else { continue };
            let Some((power_w, at, crater_m, radius_m)) = impact(w, primary, secondary, estimated_total_energy, &shown) else { continue };
            let distance_m = cam.pos.delta_m(at).length();
            let strength = kick_strength(power_w, distance_m, crater_m, radius_m);
            if strength <= tune::SHAKE_END {
                continue;
            }
            let on = photo.0 == 0;
            info!(
                "throw: shake from {name}'s collision: {power_w:.3e} W, {:.1} km from the contact ({:.2} radii), strength {strength:.3}{}",
                distance_m / 1000.0,
                distance_m / radius_m,
                if on { "" } else { " (photo mode: not shown)" }
            );
            let clock = sh.clock;
            sh.last = Some(Last { collision: name.clone(), power_w, distance_m, radii: distance_m / radius_m, strength, photo: !on, born: clock, peak_deg: 0.0, settled_s: None });
            if on {
                let weakest = (0..sh.kicks.len()).min_by(|&a, &b| strength_of(&sh.kicks[a], clock).total_cmp(&strength_of(&sh.kicks[b], clock)));
                sh.kicks[weakest.unwrap_or(0)] = Some(Kick { born: clock, strength });
            }
        }
    }
    sh.watch.finish();
}

/// A slot's strength now (0 for a free one).
fn strength_of(k: &Option<Kick>, clock: f64) -> f64 {
    k.map_or(0.0, |k| k.now(clock))
}

/// The turn the shakes give the view at `clock` (radians: yaw, pitch) for a combined strength `s` (0..1).
pub(super) fn turn_at(s: f64, clock: f64) -> Vec2 {
    let a = (tune::SHAKE_MAX_DEG * s).to_radians();
    let n = |hz: f64, phase: f64| (clock * TAU * hz + phase).sin();
    let [y1, y2, p1, p2] = tune::SHAKE_HZ;
    let t = Vec2::new(((0.6 * n(y1, 0.3) + 0.4 * n(y2, 1.7)) * a) as f32, ((0.55 * n(p1, 2.9) + 0.45 * n(p2, 0.8)) * a) as f32);
    // (Never more than the strength's turn in all.)
    if t.length() > a as f32 { t * (a as f32 / t.length()) } else { t }
}

/// After the camera's transform is set from `FlyCamera`: the shakes alive turn the view (and the clouds' view with it),
/// and die away. Nothing in photo mode; nothing at all once none is alive.
pub(super) fn apply_shake(
    mut shake: ResMut<CameraShake>,
    time: Res<Time>,
    photo: Res<PhotoMode>,
    mut cams: Query<&mut Transform, With<MainCamera>>,
    mut view: ResMut<ViewShake>,
) {
    let sh = &mut *shake;
    if sh.kicks.iter().all(Option::is_none) {
        return;
    }
    sh.clock += time.delta_secs_f64();
    let clock = sh.clock;
    let mut sum = 0.0;
    for k in &mut sh.kicks {
        let now = strength_of(k, clock);
        if now < tune::SHAKE_END {
            *k = None;
        }
        sum += now * now;
    }
    let s = sum.sqrt().min(1.0);
    if let Some(last) = sh.last.as_mut().filter(|l| l.settled_s.is_none()) {
        if sh.kicks.iter().all(Option::is_none) {
            last.settled_s = Some(clock - last.born);
        }
    }
    if photo.0 != 0 || sh.kicks.iter().all(Option::is_none) {
        return;
    }
    let t = turn_at(s, clock);
    if let Some(last) = sh.last.as_mut() {
        last.peak_deg = last.peak_deg.max(f64::from(t.length()).to_degrees());
    }
    let turn = Quat::from_euler(EulerRot::YXZ, t.x, t.y, 0.0);
    // (Added to the Viltrumite mod's, if it shakes this frame too: the clouds' view takes both.)
    view.add(turn.as_dquat());
    for mut tf in &mut cams {
        tf.rotation = (tf.rotation * turn).normalize();
    }
}

/// `throw shake`: the last impact's shake: its power, distance, strength, the largest turn given and when it ended.
pub(super) fn log_last(world: &mut World) {
    let sh = world.resource::<CameraShake>();
    let alive = sh.kicks.iter().flatten().count();
    match &sh.last {
        None => info!("throw: shake: none this run"),
        Some(l) => info!(
            "throw: shake: last from {}'s collision, {:.3e} W, {:.1} km from the contact ({:.2} radii), strength {:.3} (at most {:.3} deg), peak turn {:.3} deg, {}{}; {alive} alive",
            l.collision,
            l.power_w,
            l.distance_m / 1000.0,
            l.radii,
            l.strength,
            l.strength * tune::SHAKE_MAX_DEG,
            l.peak_deg,
            match (l.photo, l.settled_s) {
                (true, _) => "the view not turned".to_string(),
                (false, None) => "still shaking".to_string(),
                (false, Some(s)) => format!("settled after {s:.2} s"),
            },
            if l.photo { " (photo mode: not shown)" } else { "" }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EARTH_R: f64 = 6.371e6;

    /// A 100 km rock into Earth at 20 km/s (about 3.3e26 J spread over 75 s, a crater 608 km across) felt from 500 km
    /// shakes at full strength; from 6 Earth radii not at all; a 1 km rock from 500 km a third.
    #[test]
    fn strength_by_power_and_distance() {
        let big = kick_strength(4.4e24, 5.0e5, 6.08e5, EARTH_R);
        assert!(big > 0.99, "{big}");
        assert_eq!(kick_strength(4.4e24, 6.0 * EARTH_R, 6.08e5, EARTH_R), 0.0);
        let small = kick_strength(2.5e20, 5.0e5, 1.05e4, EARTH_R);
        assert!((0.25..0.4).contains(&small), "{small}");
        // It falls with distance, to nothing at the edge of 5 radii, and is never NaN.
        let near = kick_strength(3.3e22, 5.0e5, 8.0e4, EARTH_R);
        let far = kick_strength(3.3e22, 3.0 * EARTH_R, 8.0e4, EARTH_R);
        assert!(near > far && far > 0.0, "{near} {far}");
        assert_eq!(kick_strength(3.3e22, 5.0 * EARTH_R, 8.0e4, EARTH_R), 0.0);
        assert_eq!(kick_strength(f64::NAN, 5.0e5, 1.0, EARTH_R), 0.0);
        assert_eq!(kick_strength(1.0e20, 0.0, 0.0, EARTH_R), 0.0);
    }

    /// The turn is within the largest one, and a kick is over within a few seconds.
    #[test]
    fn the_turn_and_its_decay() {
        let most = tune::SHAKE_MAX_DEG.to_radians() as f32;
        for i in 0..600 {
            assert!(turn_at(1.0, f64::from(i) / 60.0).length() <= most * 1.0001);
        }
        assert_eq!(turn_at(0.0, 1.3), Vec2::ZERO);
        let k = Kick { born: 0.0, strength: 1.0 };
        let end = tune::SHAKE_DECAY_S * (1.0 / tune::SHAKE_END).ln();
        assert!(end < 5.0 && k.now(end + 1e-6) < tune::SHAKE_END && k.now(end - 0.1) > tune::SHAKE_END, "{end}");
    }

    /// An impact's shake and the Viltrumite mod's in one frame: the clouds' view gets the sum of both turns, whichever
    /// writes first; the next frame starts from none.
    #[test]
    fn two_shakes_in_a_frame_add_up() {
        use bevy::ecs::system::RunSystemOnce;
        use bevy::math::DQuat;
        let (a, b) = (turn_at(1.0, 0.37), Vec2::new(0.004, -0.009));
        let q = |t: Vec2| Quat::from_euler(EulerRot::YXZ, t.x, t.y, 0.0).as_dquat();
        // (The sum of the two turns' rotation vectors: for turns this small, the turn by the sum of their angles.)
        let sum = DQuat::from_scaled_axis(q(a).to_scaled_axis() + q(b).to_scaled_axis());
        assert!(sum.angle_between(q(a + b)).to_degrees() < 0.05);
        for first in [a, b] {
            let second = if first == a { b } else { a };
            let mut w = World::new();
            w.insert_resource(ViewShake::default());
            w.resource_mut::<ViewShake>().add(DQuat::from_rotation_z(0.3));
            w.run_system_once(crate::volumetric_clouds::clear_view_shake).unwrap();
            assert_eq!(w.resource::<ViewShake>().0, DQuat::IDENTITY);
            w.resource_mut::<ViewShake>().add(q(first));
            w.resource_mut::<ViewShake>().add(q(second));
            let off = w.resource::<ViewShake>().0.angle_between(sum);
            assert!(off < 1e-12, "{off}");
        }
    }
}
