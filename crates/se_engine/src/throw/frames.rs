//! The pure conversions between a collision's world (`se_core::usim`) and SE: places, turns and spins. No Bevy.
//!
//! - **Places.** A world's coordinates are f64 metres, in SE's universe axes (no mirror flip: architecture-throw.md B3);
//!   the world is inertial and is shown in the frame of its main body: SE's place is `centre + (world place − the main
//!   body's world place)`, the centre being the anchor (the target's place on its catalog orbit this frame) plus the
//!   hand-over offset after a takeover ([`Shown`]).
//! - **Turns.** Both sides hold a body's turn as body frame to universe frame, and both put the pole on the body's +Y:
//!   SE's `Ephemeris::orientation` maps body +Y to the pole (`rotation.rs` `body_to_iau`, the ephemeris's
//!   `orientation(parent) * Y` as a parent's equator), and US's new bodies have their axis on body +Y
//!   (`usim::create` `orientation_from_axis`). So the fixed turn between the two body frames, [`BODY_TURN`], is the
//!   identity; it stays named so the one place to change it is here. US keeps the turn in f32.
//! - **Spins.** A world body's angular velocity is in its body frame (rad/s), as SE's would be; the core integrates it
//!   as `q · exp(ω dt / 2)` (`usim::spin` `integrate_orientation`), so SE's spin is taken from the catalog's turn the
//!   same way ([`body_spin`]). US's own sense for a new body (a positive period spins about body −Y) is only a
//!   creation detail: [`us_spin`] gives the creation path the period that spins the right way.

use bevy::math::{DQuat, DVec3, Quat};
use se_core::upos::UPos;
use se_core::usim::Spin;

use super::tune;

/// SE's body frame to US's body frame: the identity, as both put the pole on +Y (the module's notes; the test
/// `a_spinning_tilted_body_stays_on_its_catalog_turn` proves it).
pub const BODY_TURN: DQuat = DQuat::IDENTITY;

/// Where a collision is shown: the one conversion between its world's places and the game's, used by the drawing, the
/// overrides and every throw. The world stays inertial; it is shown in the frame that moves with its main body, whose
/// world place `main_m` is drawn at `centre` (the anchor, plus the hand-over offset once something swallowed the target),
/// so the main body never wanders from its orbit however hard it was hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub centre: UPos,
    pub main_m: DVec3,
}

impl Shown {
    /// SE's place of a world point.
    pub fn to_se(&self, world_m: DVec3) -> UPos {
        self.centre.offset_m(world_m - self.main_m)
    }

    /// The world point of an SE place.
    pub fn to_world(&self, p: UPos) -> DVec3 {
        self.main_m + p.delta_m(self.centre)
    }
}

/// SE's turn of a world body (`Body::rotation`, f32).
pub fn to_se_turn(rotation: Quat) -> DQuat {
    (rotation.as_dquat() * BODY_TURN).normalize()
}

/// A world body's turn (f32) of SE's.
pub fn to_world_turn(orient: DQuat) -> Quat {
    (orient * BODY_TURN.inverse()).normalize().as_quat()
}

/// A world body's angular velocity (its body frame, rad/s) of SE's spin in SE's body frame.
pub fn to_world_spin(spin: DVec3) -> DVec3 {
    BODY_TURN * spin
}

/// SE's spin of a catalog body at `jd` (its body frame, rad/s) from its turn over [`tune::SPIN_STEP_S`]:
/// `q(jd)⁻¹ q(jd + h) = exp(ω h / 2)`, exact for a body turning about a fixed axis at a steady rate. `h` is the step
/// the two dates really differ by, so the Julian date's rounding cancels.
pub fn body_spin(orientation_at: impl Fn(f64) -> DQuat, jd: f64) -> DVec3 {
    let later = jd + tune::SPIN_STEP_S / 86_400.0;
    let h = (later - jd) * 86_400.0;
    if !(h > 0.0) {
        return DVec3::ZERO;
    }
    scaled_axis(orientation_at(jd).inverse() * orientation_at(later)) / h
}

/// The creation path's spin for a body turned `orient` and spinning `spin` (SE's body frame): the axis is the pole in
/// the universe frame, and the period's sign follows US's rule (a positive period spins about body −Y, a negative one
/// about +Y, `usim::create` `angular_velocity_from_period`). The exact turn and spin are set on the made body afterwards
/// (US's own turn for an axis has its own prime meridian); this only keeps the creation path from drawing a spin.
pub fn us_spin(orient: DQuat, spin: DVec3) -> Spin {
    let w = to_world_spin(spin).y;
    Spin { axis: orient * BODY_TURN.inverse() * DVec3::Y, rotation_period_s: if w == 0.0 { 0.0 } else { -std::f64::consts::TAU / w } }
}

/// The angle (rad) between two turns.
pub fn turn_angle(a: DQuat, b: DQuat) -> f64 {
    scaled_axis(a.inverse() * b).length()
}

/// A body-frame direction at latitude and longitude (degrees) in SE's convention (`throw camera`, the ground): +Y the
/// north pole, longitude 0 on +X, east towards −Z.
pub fn surface_dir(lat_deg: f64, lon_deg: f64) -> DVec3 {
    let (lat, lon) = (lat_deg.to_radians(), lon_deg.to_radians());
    DVec3::new(lat.cos() * lon.cos(), lat.sin(), -lat.cos() * lon.sin())
}

/// A turn's axis times its angle (rad), the shorter way round; `atan2` keeps small angles exact.
fn scaled_axis(q: DQuat) -> DVec3 {
    let q = if q.w < 0.0 { -q } else { q };
    let v = DVec3::new(q.x, q.y, q.z);
    let s = v.length();
    if s == 0.0 { DVec3::ZERO } else { v / s * (2.0 * s.atan2(q.w)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use se_core::rotation::{RotationModel, SimpleRotation};
    use se_core::usim::{self, CreationRandom, FrameInput, Quirks, Settings, SubstepBudget, UsWorld};

    #[test]
    fn places_round_trip() {
        let centre = UPos::from_meters(DVec3::new(1.5e11, -2.0e10, 3.0e9));
        // The main body has drifted far in its inertial world; it is still drawn at the centre, the rest round it.
        let shown = Shown { centre, main_m: DVec3::new(1.41e9, -2.5e7, 3.0e5) };
        assert_eq!(shown.to_se(shown.main_m), centre);
        let m = shown.main_m + DVec3::new(-13_343_042.0, 12.5, 0.25);
        let p = shown.to_se(m);
        assert!((p.delta_m(centre) - (m - shown.main_m)).length() < 1e-3);
        assert!((shown.to_world(p) - m).length() < 1e-3);
        let q = centre.offset_m(DVec3::new(7.0e9, 0.0, -1.0));
        assert!(shown.to_se(shown.to_world(q)).delta_m(q).length() < 1e-3);
    }

    #[test]
    fn turns_and_spins() {
        let q = DQuat::from_euler(bevy::math::EulerRot::YXZ, 0.7, 0.4, -1.1);
        assert!(turn_angle(to_se_turn(to_world_turn(q)), q) < 1e-7);
        // A spin about a fixed axis is read back exactly from the turn it makes.
        let w = DVec3::new(0.0, 7.292e-5, 0.0);
        let spin = body_spin(|jd| q * DQuat::from_scaled_axis(w * (jd - 2_460_000.0) * 86_400.0), 2_460_123.375);
        assert!((spin - w).length() < 1e-12 * w.length() + 1e-15, "{spin}");
        // The creation path's spin: the pole is the body's +Y in the universe, a prograde spin a negative period.
        let s = us_spin(q, w);
        assert!((s.axis - q * DVec3::Y).length() < 1e-12);
        assert!((s.rotation_period_s + std::f64::consts::TAU / 7.292e-5).abs() < 1e-6);
        assert_eq!(us_spin(q, DVec3::ZERO).rotation_period_s, 0.0);
        // SE's latitude and longitude.
        assert!((surface_dir(90.0, 33.0) - DVec3::Y).length() < 1e-12);
        assert!((surface_dir(0.0, 90.0) - DVec3::NEG_Z).length() < 1e-12);
    }

    /// The pole proof: a tilted body spinning once a day (and once in two hours), made from the catalog's turn and spin at
    /// one instant and run for 60 frames at a speed that turns it a full radian, ends on the catalog's turn for the
    /// instant its world reached. A wrong pole or sense is off by radians; what is left is the core's f32 turn, whose
    /// rounding wanders by about 1e-7 rad a substep (1.3e-6 after 120 substeps, measured), so the run is kept to 60
    /// frames to stay inside 1e-6. (A planet of 5e24 kg and 6,000 km spinning once an hour is faster than it can hold
    /// together: the physics, as Universe Sandbox, then stretches it and slows its spin, so the periods are a day and two
    /// hours.)
    #[test]
    fn a_spinning_tilted_body_stays_on_its_catalog_turn() {
        for period_hours in [24.0, 2.0] {
            stays_on_its_catalog_turn(period_hours);
        }
    }

    fn stays_on_its_catalog_turn(period_hours: f64) {
        let model = RotationModel::Simple(SimpleRotation {
            period_hours,
            obliquity: 35.0,
            eq_ascend_node: 40.0,
            offset: 12.0,
            precession_years: 0.0,
        });
        // 600 s/s for each hour of the period: a sixth of a turn (a radian) in 60 frames of 1/60 s.
        let speed = 600.0 * period_hours;
        let jd0 = 2_461_000.25;
        let orient = model.orientation(jd0);
        let spin = body_spin(|jd| model.orientation(jd), jd0);
        assert!((spin.length() - std::f64::consts::TAU / (3600.0 * period_hours)).abs() < 1e-12, "{spin}");
        assert!(spin.normalize().dot(DVec3::Y) > 1.0 - 1e-12, "the spin is about the pole, body +Y: {spin}");
        let mut body = usim::from_mass_and_radius(
            "Throw test world",
            5.0e24,
            6.0e6,
            Some(us_spin(orient, spin)),
            Some(280.0),
            &mut CreationRandom::new(7),
        )
        .unwrap();
        // US's creation already spins it the right way about the right axis; the exact turn is set from the catalog.
        assert!((body.angular_velocity.value - to_world_spin(spin)).length() < 1e-12 * spin.length());
        body.rotation.value = to_world_turn(orient);
        body.angular_velocity.value = to_world_spin(spin);
        let mut w = UsWorld::new(Settings::default(), Quirks::game(), speed);
        let id = w.add_body(body).unwrap();
        let mut elapsed = 0.0;
        for tick in 0..60 {
            let dt = 1.0f32 / 60.0;
            let out = w.step_frame(FrameInput {
                delta_time: dt,
                smooth_delta_time: dt,
                speed,
                budget: SubstepBudget::Unbudgeted,
                fps: 60.0,
                tick_count: tick,
            });
            elapsed += out.advance_time;
        }
        assert!(elapsed > 500.0 * period_hours, "{elapsed} s");
        let got = to_se_turn(w.body(id).unwrap().rotation.value);
        let want = model.orientation(jd0 + elapsed / 86_400.0);
        let err = turn_angle(got, want);
        assert!(err < 1e-6, "period {period_hours} h: {err} rad after {elapsed} s ({} rad turned)", spin.length() * elapsed);
    }
}
