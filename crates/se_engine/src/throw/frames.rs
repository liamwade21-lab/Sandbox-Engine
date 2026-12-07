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

use bevy::math::{DMat3, DQuat, DVec3, Mat3, Quat, Vec3};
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

/// A body's tidal shape as drawn: the semi-axes over its radius (`axes`), along the axes of `frame` (the turn from SE's
/// body frame to the ellipsoid's principal axes): `BodyOverride::shape` and `shape_frame`'s meaning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub axes: DVec3,
    pub frame: DQuat,
}

impl Stretch {
    /// A sphere.
    pub const NONE: Stretch = Stretch { axes: DVec3::ONE, frame: DQuat::IDENTITY };
}

/// The shape the core's deformation draws (`DeformationState::eigenvectors`, row k the unit axis of `eigenvalues[k]` in
/// US's body frame, and `eigenvalues`, the semi-axes over the radius; tides' module doc): each axis is paired with the
/// body axis it lies nearest, pointing its way, so a body only flattened about its pole has the identity frame and its
/// axes in x, y, z order. `None` before the body's first deformation frame (US's zeros) or for anything not finite.
pub fn stretch(eigenvectors: Mat3, eigenvalues: Vec3) -> Option<Stretch> {
    let values = eigenvalues.as_dvec3();
    if !(values.min_element() > 0.0) || !values.is_finite() {
        return None;
    }
    // A sphere has no axes: the identity frame, so a rock at rest (US's identity deformation) is drawn exactly round.
    if values.x == values.y && values.y == values.z {
        return Some(Stretch { axes: values, frame: DQuat::IDENTITY });
    }
    let rows = [0, 1, 2].map(|k| BODY_TURN.inverse() * eigenvectors.row(k).as_dvec3());
    if rows.iter().any(|r| !r.is_finite() || r.length_squared() == 0.0) {
        return None;
    }
    const PAIRINGS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let along = |row: usize, axis: usize| rows[row][axis].abs();
    let p = PAIRINGS.into_iter().max_by(|a, b| {
        let fit = |p: &[usize; 3]| (0..3).map(|i| along(p[i], i)).sum::<f64>();
        fit(a).total_cmp(&fit(b))
    })?;
    let toward = |i: usize| {
        let r = rows[p[i]];
        if r[i] < 0.0 { -r } else { r }
    };
    // Made orthonormal and right-handed (the core's axes are f32; an ellipsoid is the same with an axis reversed).
    let x = toward(0).normalize();
    let y = (toward(1) - x * x.dot(toward(1))).try_normalize()?;
    let z = x.cross(y);
    let frame = DQuat::from_mat3(&DMat3::from_cols(x, y, z)).normalize();
    Some(Stretch { axes: DVec3::new(values[p[0]], values[p[1]], values[p[2]]), frame })
}

/// The radii along the body's own axes of the ellipsoid a deformation `f` draws (the unit sphere through `F`, the points
/// `x` with `|F⁻¹ x| = 1`, so along an axis `e` the radius is `1 / |F⁻¹ e|`): the nearest shape without a turn (a
/// collision's target is drawn so: `throw/CLAUDE.md`). Not `|F e|`, where an axis's own point ends up: with the bulge
/// between two axes that is longer than the ellipsoid there. A singular or non-finite `F` gives 0 on every axis, which
/// [`target_stretch`] takes as unusable (the catalog's shape).
pub fn axis_lengths(f: &DMat3) -> DVec3 {
    let det = f.determinant();
    if det == 0.0 || !det.is_finite() {
        return DVec3::ZERO;
    }
    let inv = f.inverse();
    // SE's body axis e is US's `BODY_TURN * e`; the turn back does not change a length.
    let along = |e: DVec3| 1.0 / (inv * (BODY_TURN * e)).length();
    let r = DVec3::new(along(DVec3::X), along(DVec3::Y), along(DVec3::Z));
    if r.is_finite() { r } else { DVec3::ZERO }
}

/// A collision target's stretch along its own axes: how far its deformation's length along each axis has moved from the
/// one it had at rest (`rest`, [`axis_lengths`] when the collision began), as factors on its catalog shape. The same
/// deformation as at rest gives exactly 1 on every axis (so exactly the catalog's shape), as does anything unusable.
pub fn target_stretch(lengths: DVec3, rest: DVec3) -> DVec3 {
    let ratio = lengths / rest;
    if ratio.is_finite() && ratio.min_element() > 0.0 { ratio } else { DVec3::ONE }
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

    /// The core's deformation as drawn: a body whose deformation has a known eigen-decomposition (rows of the core's
    /// `eigenvectors` its axes in US's body frame, eigenvalues ascending) comes out with those axes in SE's body frame
    /// at those lengths, its shape the core's `Eᵀ diag(λ) E`; a body only flattened about its pole (+Y, the shortest)
    /// has the identity frame; the core's zeros before its first deformation frame draw nothing.
    #[test]
    fn the_cores_deformation_is_drawn_along_its_axes() {
        let turn = DQuat::from_euler(bevy::math::EulerRot::YXZ, 0.9, 0.35, -0.6);
        let (short, mid, long) = (turn * DVec3::Z, turn * DVec3::X, turn * DVec3::Y);
        let values = Vec3::new(0.78, 0.97, 1.42);
        let e = Mat3::from_cols(short.as_vec3(), mid.as_vec3(), long.as_vec3()).transpose();
        let s = stretch(e, values).unwrap();
        let drawn = |p: DVec3| s.frame * ((s.frame.inverse() * p) * s.axes);
        let core = |p: DVec3| {
            let e = e.as_dmat3();
            e.transpose() * DMat3::from_diagonal(values.as_dvec3()) * e * p
        };
        for (axis, len) in [(short, 0.78), (mid, 0.97), (long, 1.42)] {
            let d = drawn(BODY_TURN.inverse() * axis);
            assert!((d.length() - len).abs() < 1e-6, "{d} against {len}");
            assert!(d.normalize().dot(BODY_TURN.inverse() * axis).abs() > 1.0 - 1e-6);
        }
        for p in [DVec3::new(0.3, -0.8, 0.5), DVec3::new(-1.0, 0.2, 0.1)] {
            assert!((drawn(p) - BODY_TURN.inverse() * core(BODY_TURN * p)).length() < 1e-6, "{p}");
        }
        // Flattened about its pole: Universe Sandbox's Earth at rest (the acceptance scene's eigenvalues).
        let rest = stretch(Mat3::from_cols(Vec3::Y, Vec3::X, Vec3::Z).transpose(), Vec3::new(0.998_846_65, 1.000_571, 1.000_582_5)).unwrap();
        assert_eq!(rest.frame, DQuat::IDENTITY);
        assert_eq!(rest.axes, DVec3::new(1.000_571f32 as f64, 0.998_846_65f32 as f64, 1.000_582_5f32 as f64));
        assert_eq!(stretch(Mat3::ZERO, Vec3::ZERO), None);
        // At rest (any eigenvectors, eigenvalues 1): exactly round, as drawn before.
        assert_eq!(stretch(Mat3::from_quat(turn.as_quat()), Vec3::ONE), Some(Stretch::NONE));
    }

    /// A target is drawn as its catalog shape stretched along its own axes as its deformation moves from rest: the
    /// deformation it began with gives the catalog's shape bit for bit, a stretch along x stretches x alone.
    #[test]
    fn a_targets_shape_is_the_catalog_one_until_its_deformation_moves() {
        let catalog = DVec3::new(1.0, 1.0 - 1.0 / 298.257, 1.0);
        let f0 = DMat3::from_diagonal(DVec3::new(1.000_571, 0.998_846_65, 1.000_582_5));
        let rest = axis_lengths(&f0);
        assert_eq!(target_stretch(axis_lengths(&f0), rest), DVec3::ONE);
        assert_eq!((catalog * target_stretch(axis_lengths(&f0), rest)).to_array().map(f64::to_bits), catalog.to_array().map(f64::to_bits));
        let f = DMat3::from_diagonal(DVec3::new(1.3, 0.9, 0.85)) * f0;
        let s = target_stretch(axis_lengths(&f), rest);
        assert!((s - DVec3::new(1.3, 0.9, 0.85)).length() < 1e-12, "{s}");
        // Diagonal: the ellipsoid's radii are the diagonal, as `|F e|` would say too.
        let d = DVec3::new(1.4, 1.0, 0.8);
        let l = axis_lengths(&DMat3::from_diagonal(d));
        assert!((l - d).length() < 1e-12, "{l}");
        // A 1.4 / 1.0 / 0.8 stretch turned 45 degrees about y: along x and z the ellipsoid's radius is
        // 1 / sqrt((1/1.4² + 1/0.8²) / 2) = 0.982 (`|F e|` gave sqrt((1.4² + 0.8²) / 2) = 1.140, 16 % more volume), and the
        // point found lies on the ellipsoid.
        let q = DMat3::from_quat(DQuat::from_rotation_y(std::f64::consts::FRAC_PI_4));
        let f = q * DMat3::from_diagonal(d) * q.transpose();
        let l = axis_lengths(&f);
        let both = 1.0 / ((1.0 / (1.4f64 * 1.4) + 1.0 / (0.8 * 0.8)) / 2.0).sqrt();
        assert!((both - 0.982).abs() < 5e-4 && (l - DVec3::new(both, 1.0, both)).length() < 1e-12, "{l}");
        assert!(((f.inverse() * (DVec3::X * l.x)).length() - 1.0).abs() < 1e-12);
        // Singular or not finite: 0, which keeps the catalog's shape.
        assert_eq!(axis_lengths(&DMat3::from_diagonal(DVec3::new(1.0, 0.0, 1.0))), DVec3::ZERO);
        assert_eq!(axis_lengths(&DMat3::from_diagonal(DVec3::new(1.0, f64::NAN, 1.0))), DVec3::ZERO);
        assert_eq!(target_stretch(DVec3::ZERO, axis_lengths(&f)), DVec3::ONE);
        // Nothing usable keeps the catalog's.
        assert_eq!(target_stretch(DVec3::ZERO, rest), DVec3::ONE);
        assert_eq!(target_stretch(l, DVec3::ZERO), DVec3::ONE);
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
