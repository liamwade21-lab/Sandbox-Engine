//! Real air in thruster flight (step 6.3). **Ours (F), not Elite's**: Elite has no drag; the spec (F4) adds it where the port
//! has real air, only in thruster flight (never in supercruise or the glide).
//!
//! Drag is `0.5 x density x speed^2 x area x 1.0` against the motion relative to the air, with the area the hull's own outline
//! seen along the motion: for a closed surface that is half the sum of `|a . d|` over its triangles' area vectors `a` (exact for
//! a convex hull; a concave one counts its hidden folds too, so it comes out somewhat larger). The density comes from the
//! port's `AirModel`. Flight assist fights the drag as it fights gravity. Nothing here is tuned: the drag coefficient is the
//! spec's 1.0.
//!
//! The drag counts no air thicker than Earth's at sea level (`DRAG_DENSITY_MOST`; the user's 2026-11-30: "i want to fly fast
//! like on earth"). Before that the top speed in thick air came out lower by itself: full throttle over Venus (61.3 kg/m^3)
//! topped out at 26.8 m/s, against the ship's 160.7 m/s over Earth, and the user found other planets much slower. Never take
//! the limit out without asking them.
//!
//! Hot air's heat is left out: the spec asks for it through Elite's star-heat rule fed with the air's heat flux, and that rule's
//! numbers were not found in the exe (step 5.4: its form only), so it would be invented.

use glam::DVec3;

/// The spec's drag coefficient.
pub const DRAG_COEFFICIENT: f64 = 1.0;

/// The thickest air the drag counts (kg/m^3): Earth's at sea level (the standard atmosphere's 1.225). Thicker air drags as
/// this much does, so no planet's air holds the ship to less speed than Earth's (the user's 2026-11-30).
pub const DRAG_DENSITY_MOST: f64 = 1.225;

/// A triangle's area vector (half the cross product of two edges: its area along its normal).
pub fn area_vector(a: DVec3, b: DVec3, c: DVec3) -> DVec3 {
    0.5 * (b - a).cross(c - a)
}

/// The outline's area (m^2) seen along the unit direction `dir`, from a closed surface's area vectors.
pub fn outline_area(areas: &[DVec3], dir: DVec3) -> f64 {
    0.5 * areas.iter().map(|a| a.dot(dir).abs()).sum::<f64>()
}

/// How the ship flies (C15: real air acts only in thruster flight).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flight {
    Thrusters,
    Supercruise,
    Glide,
}

/// The drag for how the ship flies: `drag_acceleration` in thruster flight, nothing in supercruise or the glide (C15).
pub fn drag_in(flight: Flight, vel: DVec3, density: f64, area: f64, mass_kg: f64) -> DVec3 {
    match flight {
        Flight::Thrusters => drag_acceleration(vel, density, area, mass_kg),
        Flight::Supercruise | Flight::Glide => DVec3::ZERO,
    }
}

/// The drag's acceleration (m/s^2) for a velocity relative to the air, the air's density (kg/m^3; counted up to
/// `DRAG_DENSITY_MOST`), the outline's area along the motion (m^2) and the ship's mass (kg).
pub fn drag_acceleration(vel: DVec3, density: f64, area: f64, mass_kg: f64) -> DVec3 {
    if density <= 0.0 || mass_kg <= 0.0 {
        return DVec3::ZERO;
    }
    -0.5 * density.min(DRAG_DENSITY_MOST) * vel.length() * vel * area * DRAG_COEFFICIENT / mass_kg
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit cube's outline: 1 m^2 along an axis, sqrt 2 along a face diagonal, sqrt 3 along the body diagonal; the drag is
    /// against the motion and grows with the square of the speed.
    #[test]
    fn a_cubes_outline_and_the_drag() {
        let v = |x: f64, y: f64, z: f64| DVec3::new(x, y, z);
        let c = [v(0., 0., 0.), v(1., 0., 0.), v(1., 1., 0.), v(0., 1., 0.), v(0., 0., 1.), v(1., 0., 1.), v(1., 1., 1.), v(0., 1., 1.)];
        // Two triangles a face, wound outwards.
        let faces = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
        let mut areas = Vec::new();
        for f in faces {
            areas.push(area_vector(c[f[0]], c[f[1]], c[f[2]]));
            areas.push(area_vector(c[f[0]], c[f[2]], c[f[3]]));
        }
        assert!((outline_area(&areas, DVec3::X) - 1.0).abs() < 1e-12);
        assert!((outline_area(&areas, v(1., 1., 0.).normalize()) - 2f64.sqrt()).abs() < 1e-12);
        assert!((outline_area(&areas, v(1., 1., 1.).normalize()) - 3f64.sqrt()).abs() < 1e-12);
        let a1 = drag_acceleration(v(100., 0., 0.), 1.2, 70.0, 45_000.0);
        let a2 = drag_acceleration(v(200., 0., 0.), 1.2, 70.0, 45_000.0);
        assert!(a1.x < 0.0 && a1.y == 0.0 && (a2.x / a1.x - 4.0).abs() < 1e-12);
        assert!((a1.x + 0.5 * 1.2 * 100.0 * 100.0 * 70.0 / 45_000.0).abs() < 1e-12);
        assert_eq!(drag_acceleration(v(100., 0., 0.), 0.0, 70.0, 45_000.0), DVec3::ZERO);
    }

    /// The user's 2026-11-30: no planet's air slows the ship more than Earth's. A minute of full throttle through Venus's air
    /// at the ground (61.3 kg/m^3, where it topped out at 26.8 m/s) ends at the speed it ends at in Earth's at sea level, and
    /// that is the ship's own top speed; air thinner than Earth's drags as it always did.
    #[test]
    fn thick_air_drags_no_more_than_earths() {
        use crate::flight::{step, Input, Motion};
        let v = DVec3::new(0.0, 0.0, -150.0);
        assert_eq!(drag_acceleration(v, 61.3, 92.0, 45_000.0), drag_acceleration(v, DRAG_DENSITY_MOST, 92.0, 45_000.0));
        assert!((drag_acceleration(v, 0.6, 92.0, 45_000.0).z / drag_acceleration(v, 1.2, 92.0, 45_000.0).z - 0.5).abs() < 1e-12);
        let mass_t = crate::data::JOURNAL_UNLADEN_MASS + 2.0;
        let (block, full_top) = crate::data::sidewinder_block(2.0, mass_t);
        let top = |density: f64| {
            let mut m = Motion::default();
            let input = Input { forward: 1.0, flight_assist: true, ..Input::default() };
            for _ in 0..3600 {
                let drag = drag_in(Flight::Thrusters, m.vel, density, 92.0, mass_t * 1000.0);
                step(&block, full_top, false, &input, drag, &mut m, 1.0 / 60.0);
            }
            m.vel.length()
        };
        let (earth, venus) = (top(1.225), top(61.3));
        eprintln!("full throttle: {earth:.1} m/s in Earth's air, {venus:.1} m/s in Venus's, the ship's top speed {:.1}", block.top_speed);
        assert_eq!(venus, earth);
        assert!(earth > 0.99 * block.top_speed, "Earth's air leaves the ship its top speed: {earth} of {}", block.top_speed);
    }

    /// C15: in thick air the drag acts in thruster flight, not in supercruise or the glide.
    #[test]
    fn air_acts_only_in_thruster_flight() {
        let vel = DVec3::new(0.0, 0.0, -2500.0);
        assert!(drag_in(Flight::Thrusters, vel, 1.2, 70.0, 45_000.0).length() > 0.0);
        assert_eq!(drag_in(Flight::Supercruise, vel, 1.2, 70.0, 45_000.0), DVec3::ZERO);
        assert_eq!(drag_in(Flight::Glide, vel, 1.2, 70.0, 45_000.0), DVec3::ZERO);
    }
}
