//! Which body, and which spot on it, is under the cursor (the spec's "Aiming"): pure geometry, no Bevy. Every place is
//! relative to the camera (m, SE's universe axes) and the ray is a unit direction from it. In this order:
//! 1. a body drawn big enough that the ray hits, as its ellipsoid as it is now ([`Solid`]), the nearest first (a nearer
//!    body hides a farther one);
//! 2. else a solid the ray passes within [`tune::BESIDE_RADII`] of its radii is aimed past ([`Picked::Beside`]): the
//!    throw goes at the point of the ray nearest its centre, so a fast throw there misses and a slow one bends down onto
//!    it (the path preview shows which);
//! 3. else a smaller body by its screen marker within [`tune::MARKER_PICK_PX`] of the cursor ([`Point`]), aimed at its
//!    centre. The caller gives only the markers the player can see (a hidden one is never aimed at).

use bevy::math::{DQuat, DVec3};

use super::tune;

/// A body hit as an ellipsoid: its centre from the camera, its turn (body frame to universe) and its semi-axes (m).
#[derive(Clone, Copy, Debug)]
pub struct Solid {
    pub centre: DVec3,
    pub orient: DQuat,
    pub semi: DVec3,
    /// Destroyed (`SystemBody::gone`): never hit.
    pub gone: bool,
}

/// A body too small on screen to hit as a solid: its centre from the camera and how far (logical px) the cursor is
/// from its marker.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub centre: DVec3,
    pub px: f32,
}

/// What the cursor is on: the index into the solids or the points, the distance from the camera along the ray (to the
/// spot hit, or to a point's centre) and, for a solid, the spot on its surface (body frame, m).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Picked {
    Solid { index: usize, distance_m: f64, spot: DVec3 },
    Point { index: usize, distance_m: f64 },
    /// Past a solid: the point of the ray nearest its centre (from the camera).
    Beside { index: usize, distance_m: f64, point: DVec3 },
}

/// The distance along the unit ray `dir` from the camera to where it first meets `s`'s surface, in front of the camera;
/// `None` when it misses, or when the camera is inside it.
pub fn ray_ellipsoid(dir: DVec3, s: &Solid) -> Option<f64> {
    if s.gone || !(s.semi.min_element() > 0.0) {
        return None;
    }
    // In the body frame scaled to the unit sphere: |o + t d| = 1.
    let inv = s.orient.inverse();
    let o = inv * -s.centre / s.semi;
    let d = inv * dir / s.semi;
    let (a, b, c) = (d.length_squared(), o.dot(d), o.length_squared() - 1.0);
    let disc = b * b - a * c;
    if c <= 0.0 || disc < 0.0 || a <= 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    (t > 0.0).then_some(t)
}

/// The body under the cursor, in the module's order: the nearest solid the ray meets; else the solid it passes nearest
/// (in its radii, within [`tune::BESIDE_RADII`]); else the point within [`tune::MARKER_PICK_PX`] of the cursor nearest
/// it on screen.
pub fn pick(dir: DVec3, solids: &[Solid], points: &[Point]) -> Option<Picked> {
    let solid = solids
        .iter()
        .enumerate()
        .filter_map(|(i, s)| ray_ellipsoid(dir, s).map(|t| (i, t)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((index, t)) = solid {
        let s = &solids[index];
        return Some(Picked::Solid { index, distance_m: t, spot: s.orient.inverse() * (dir * t - s.centre) });
    }
    let beside = solids
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.gone && s.centre.dot(dir) > 0.0 && s.semi.max_element() > 0.0)
        .map(|(i, s)| (i, s.centre.dot(dir), (s.centre - dir * s.centre.dot(dir)).length() / s.semi.max_element()))
        .filter(|x| x.2 < tune::BESIDE_RADII)
        .min_by(|a, b| a.2.total_cmp(&b.2));
    if let Some((index, t, _)) = beside {
        return Some(Picked::Beside { index, distance_m: t, point: dir * t });
    }
    let point = points.iter().enumerate().filter(|(_, p)| p.px < tune::MARKER_PICK_PX).min_by(|a, b| a.1.px.total_cmp(&b.1.px));
    point.map(|(index, p)| Picked::Point { index, distance_m: p.centre.length() })
}

/// A surface spot's latitude and longitude (degrees) on an ellipsoid of semi-axes `semi`: the spot is
/// `frames::surface_dir(lat, lon) * semi`, so a throw at that latitude and longitude aims at it exactly.
pub fn lat_lon(spot: DVec3, semi: DVec3) -> (f64, f64) {
    let d = (spot / semi).normalize();
    (d.y.clamp(-1.0, 1.0).asin().to_degrees(), (-d.z).atan2(d.x).to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::throw::frames::surface_dir;

    fn sphere(centre: DVec3, r: f64) -> Solid {
        Solid { centre, orient: DQuat::IDENTITY, semi: DVec3::splat(r), gone: false }
    }

    #[test]
    fn a_ray_hits_and_misses_a_sphere() {
        let s = sphere(DVec3::new(0.0, 0.0, -10.0), 2.0);
        assert!((ray_ellipsoid(DVec3::NEG_Z, &s).unwrap() - 8.0).abs() < 1e-12);
        // Just inside the limb, just outside it, and behind the camera.
        let edge = |x: f64| DVec3::new(x, 0.0, -10.0).normalize();
        assert!(ray_ellipsoid(edge(1.99), &s).is_some());
        assert!(ray_ellipsoid(edge(2.05), &s).is_none());
        assert!(ray_ellipsoid(DVec3::Z, &s).is_none());
        // The camera inside it: no hit.
        assert!(ray_ellipsoid(DVec3::NEG_Z, &sphere(DVec3::new(0.0, 0.0, -1.0), 2.0)).is_none());
    }

    /// A flattened ellipsoid turned 90° about X: its short axis (body Y, the pole) points along the view.
    #[test]
    fn a_ray_hits_a_flattened_turned_ellipsoid() {
        let s = Solid {
            centre: DVec3::new(0.0, 0.0, -100.0),
            orient: DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2),
            semi: DVec3::new(10.0, 5.0, 10.0),
            gone: false,
        };
        // Body +Y turns onto universe +Z: the camera looks down on the pole, 5 m above the centre's plane.
        let t = ray_ellipsoid(DVec3::NEG_Z, &s).unwrap();
        assert!((t - 95.0).abs() < 1e-9, "{t}");
        let Some(Picked::Solid { spot, .. }) = pick(DVec3::NEG_Z, &[s], &[]) else { panic!() };
        assert!((spot - DVec3::new(0.0, 5.0, 0.0)).length() < 1e-9, "{spot}");
        assert!((lat_lon(spot, s.semi).0 - 90.0).abs() < 1e-6);
        // Off the centre by 9 m along universe X (body X): inside the 10 m equator, outside a 5 m sphere's reach.
        let dir = DVec3::new(9.0, 0.0, -95.0).normalize();
        assert!(ray_ellipsoid(dir, &s).is_some());
        assert!(ray_ellipsoid(DVec3::new(10.5, 0.0, -95.0).normalize(), &s).is_none());
    }

    #[test]
    fn the_nearer_body_wins_and_a_gone_one_is_skipped() {
        let near = sphere(DVec3::new(0.0, 0.0, -10.0), 2.0);
        let far = sphere(DVec3::new(0.0, 0.0, -100.0), 30.0);
        assert!(matches!(pick(DVec3::NEG_Z, &[far, near], &[]), Some(Picked::Solid { index: 1, .. })));
        // A drawn body the ray hits comes before any marker, in front of it or behind.
        let behind = Point { centre: DVec3::new(0.0, 0.0, -50.0), px: 3.0 };
        let front = Point { centre: DVec3::new(0.0, 0.0, -5.0), px: 10.0 };
        assert!(matches!(pick(DVec3::NEG_Z, &[near], &[behind, front]), Some(Picked::Solid { index: 0, .. })));
        // On empty sky, the marker nearest the cursor.
        assert_eq!(pick(DVec3::X, &[near], &[behind, front]), Some(Picked::Point { index: 0, distance_m: 50.0 }));
        // Too far from the cursor on screen: not picked.
        assert_eq!(pick(DVec3::X, &[], &[Point { centre: DVec3::X, px: 14.5 }]), None);
        // Gone: the far body behind it is hit.
        let gone = Solid { gone: true, ..near };
        assert!(matches!(pick(DVec3::NEG_Z, &[gone, far], &[]), Some(Picked::Solid { index: 1, .. })));
    }

    /// Off the limb: aimed past the body at the ray's point nearest its centre, out to two radii from it.
    #[test]
    fn aimed_past_a_body_off_its_limb() {
        let s = sphere(DVec3::new(0.0, 0.0, -100.0), 10.0);
        let dir = DVec3::new(15.0, 0.0, -100.0).normalize();
        let Some(Picked::Beside { index: 0, distance_m, point }) = pick(dir, &[s], &[]) else { panic!() };
        assert!((point - dir * distance_m).length() < 1e-9 && (point - s.centre).dot(dir).abs() < 1e-9);
        assert!(pick(DVec3::new(25.0, 0.0, -100.0).normalize(), &[s], &[]).is_none());
        // Aiming beside a drawn body comes before a marker (the reviewer's click beside Earth that went to an asteroid
        // 1.35 AU away); a marker is aimed at only past the beside zone.
        let p = Point { centre: DVec3::new(0.0, 0.0, -3.0e11), px: 2.0 };
        assert!(matches!(pick(dir, &[s], &[p]), Some(Picked::Beside { index: 0, .. })));
        assert!(matches!(pick(DVec3::new(25.0, 0.0, -100.0).normalize(), &[s], &[p]), Some(Picked::Point { index: 0, .. })));
        assert!(pick(DVec3::new(15.0, 0.0, 100.0).normalize(), &[s], &[]).is_none(), "behind the camera");
    }

    #[test]
    fn the_spot_s_latitude_and_longitude() {
        let semi = DVec3::new(6378.0, 6357.0, 6378.0);
        let orient = DQuat::from_rotation_y(0.7) * DQuat::from_rotation_x(0.3);
        let (lat, lon) = (40.75, -73.98);
        let spot = surface_dir(lat, lon) * semi;
        // The camera 20,000 m out along the spot's direction from the turned body: the ray comes straight in.
        let centre = DVec3::new(1.0e5, -2.0e4, 3.0e4);
        let at = centre + orient * spot;
        let camera_dir = (orient * spot).normalize();
        let s = Solid { centre: centre - (at + camera_dir * 2.0e4), orient, semi, gone: false };
        let dir = (at - (at + camera_dir * 2.0e4)).normalize();
        let Some(Picked::Solid { spot: hit, distance_m, .. }) = pick(dir, &[s], &[]) else { panic!() };
        assert!((distance_m - 2.0e4).abs() < 1e-6, "{distance_m}");
        let (la, lo) = lat_lon(hit, semi);
        assert!((la - lat).abs() < 1e-9 && (lo - lon).abs() < 1e-9, "{la} {lo}");
    }
}
