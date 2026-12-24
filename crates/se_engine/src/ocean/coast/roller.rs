//! Detect the leading edge of bores on the wet shelf. A height field
//! cannot turn back over itself, so the steepest part feeds a short
//! ballistic sheet and a fan of spray in ocean_spray.wesl.
//! See Thürey et al., Real-time Breaking Waves for Shallow Water Simulations.
use super::{Coast, DVec3, MID, SIDE, Vec2, smooth};

/// In body space, before the ellipsoid scale and the camera transform.
#[derive(Clone, Copy, Debug)]
pub(in crate::ocean) struct Roller {
    pub point: DVec3,
    pub heading: DVec3,
    pub fall: f32,
    pub width: f32,
    pub load: f32,
    pub lateral: f32,
    pub phase: f32,
    score: f32,
}

pub(in crate::ocean) struct Jet {
    pub up: f32,
    pub strength: f32,
    pub duration: f32,
    pub speed: f32,
}

impl Roller {
    // The sheet lands h below its lip. The acoustic return and spray
    // both use this trajectory, including damping in slush or syrup.
    pub(in crate::ocean) fn jet(&self, gravity: f32, nu: f32, ice: f32) -> Jet {
        let h = self.fall;
        let speed = (gravity * h).sqrt();
        let loss = (1.0 + 65. * nu / (h * speed).max(0.01)).sqrt().recip();
        let aperture = 1. - smooth(0.28, 0.75, ice);
        let up = speed * loss * (0.28 + 0.23 * self.load);
        Jet {
            up, strength: self.load * loss * aperture,
            duration: (up + (up * up + 2. * gravity * h).sqrt()) / gravity,
            speed: speed * loss * (0.48 + 0.29 * self.load),
        }
    }
}

pub(in crate::ocean) const LIMIT: usize = 96;

impl Coast {
    pub(in crate::ocean) fn rollers(&self, eye: DVec3, out: &mut Vec<Roller>) {
        out.clear();
        let Some(grid) = self.grid.as_deref() else { return };
        if grid.age < 0.05 { return; }
        let frame = grid.frame;
        let offset = frame.project(eye - frame.origin).as_vec2();
        let end = SIDE - 4;
        let surface = &grid.surface;
        let motion = &grid.motion;
        let bottom = &grid.cells;
        let g = self.gravity.max(0.04);
        for y in 4..end {
            for x in 4..end {
                let i = y * SIDE + x;
                let a = surface[i];
                if a.w <= 0.04 || bottom[i].h < 0.075 || (motion[i].w < 0.015 && a.y < 0.025) { continue; }
                let p = Vec2::new(x as f32 - MID, y as f32 - MID);
                let d2 = p.distance_squared(offset);
                if d2 >= 39_f32.powi(2) { continue; }
                for (stride, axis, side) in [(1, Vec2::X, SIDE), (SIDE, Vec2::Y, 1)] {
                    let ortho = Vec2::ONE - axis;
                    let ahead = surface[i + stride].x < surface[i - stride].x;
                    let (upstream, next, down, sign) = if ahead {
                        (i - stride, i + stride, i + 2 * stride, 1.)
                    } else {
                        (i + stride, i - stride, i - 2 * stride, -1.)
                    };
                    let b = surface[next];
                    let jump = a.x - b.x;
                    if jump < 0.112 || b.w < 0.03 || bottom[next].h < 0.015 { continue; }
                    let before = surface[upstream].x - a.x;
                    let after = b.x - surface[down].x;
                    if jump <= before || jump < after { continue; }
                    // Quadratic maximum of the face slope. When the steepest
                    // face changes, the old and new fits meet at half a cell.
                    let shift = 0.5 * (after - before) / (2. * jump - before - after).max(1e-6);
                    let ahead_v = axis * sign;
                    let across = (surface[i - side].x + surface[next - side].x
                        - surface[i + side].x - surface[next + side].x) * 0.25;
                    let dir = (ahead_v * jump + ortho * across).normalize();
                    let cos = dir.dot(ahead_v);
                    let weight = smooth(0.50, 0.92, cos);
                    if weight <= 0.001 { continue; }
                    let u = motion[i] * 0.66 + motion[next] * 0.34;
                    let flow = Vec2::new(u.x, u.y);
                    let speed = flow.dot(dir);
                    let column = bottom[i].h;
                    let froude = speed / (column * g).sqrt();
                    let steep = jump / cos;
                    let loading = smooth(0.08, 0.55, froude) * smooth(0.11, 0.43, steep)
                        * smooth(0.015, 0.46, u.w + 0.68 * a.y + 0.27 * b.y);
                    let load = weight * loading * a.w.min(b.w)
                        * (1. - smooth(25. * 25., 39. * 39., d2));
                    if load < 0.012 { continue; }
                    let high = a.x + (0.5 - shift) * before;
                    let low = b.x - (0.5 + shift) * after;
                    let drop = (high - low).clamp(0.65 * jump, 1.94 * jump).min(2.75);
                    let start = p + ahead_v * (shift - 0.13);
                    let up = (frame.origin + frame.lift(start)).normalize();
                    let z = (high.max(a.x - 0.09 * jump) - 0.085 * drop) + grid.level;
                    let point = up * (frame.radius + z as f64);
                    let heading = frame.lift(dir);
                    // Follow the row along the front. A camera translation
                    // changes p and travelled by opposite cell counts.
                    let phase = (p + grid.travelled).dot(ahead_v.perp()).rem_euclid(256.);
                    out.push(Roller {
                        point, heading, fall: drop, width: 0.74 / cos,
                        load, lateral: flow.dot(dir.perp()), phase,
                        score: load * drop / (10. + d2),
                    });
                }
            }
        }
        if out.len() > LIMIT {
            // A saturated shore keeps the closest resolved breakers.
            out.select_nth_unstable_by(LIMIT, |a, b| b.score.total_cmp(&a.score));
            out.truncate(LIMIT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocean::{Basis, coast::Grid};
    use bevy::math::Vec4;

    #[test]
    fn a_steepening_bore_throws_spray_forward_only_over_a_wet_bed() {
        let origin = DVec3::Z * 6_371_000.;
        let mut grid = Grid::new(Basis::new(origin), 0., 0, &|_| Some(-0.85));
        grid.age = 4.;
        for i in 0..grid.cells.len() {
            let x = (i % SIDE) as f32 - MID;
            let z = if x > 0. { 0.03 } else { 0.78 };
            grid.cells[i].h = z + 0.85;
            grid.surface[i] = Vec4::new(z, 0.72, 1., 1.);
            grid.motion[i] = Vec4::new(3.2, 0.1, 0.13, 0.51);
        }
        let mut coast = Coast { grid: Some(Box::new(grid)), gravity: 9.81, ..Coast::default() };
        let mut breakers = Vec::new();
        coast.rollers(origin, &mut breakers);
        assert!((35..=LIMIT).contains(&breakers.len()));
        for b in &breakers {
            assert!(b.heading.dot(DVec3::X) > 0.999);
            assert!((b.fall - 0.75).abs() < 0.001 && b.load > 0.);
            assert!((b.point.length() - origin.length() - 0.71625).abs() < 0.001);
        }
        let a = breakers.iter().min_by_key(|b| (b.point.y - 8.5).abs() as u32).unwrap();
        let (pos, phase) = (a.point, a.phase);
        let j = a.jet(9.81, 1e-6, 0.);
        let fall = j.duration * (4.905 * j.duration - j.up);
        assert!((fall - a.fall).abs() < 1e-5);
        assert!(a.jet(1.62, 1e-6, 0.).duration > 2. * j.duration);
        assert!(a.jet(9.81, 0.2, 0.).speed < j.speed * 0.6);
        assert_eq!(a.jet(9.81, 1e-6, 0.82).strength, 0.);
        coast.grid.as_mut().unwrap().shift(-4, 4, &|_| Some(-0.85));
        coast.rollers(origin, &mut breakers);
        assert!(breakers.iter().any(|b| pos.distance(b.point) < 0.005 && b.phase == phase));
        for v in &mut coast.grid.as_mut().unwrap().motion { v.x = -3.2; }
        coast.rollers(origin, &mut breakers);
        assert!(breakers.is_empty());
        let grid = coast.grid.as_mut().unwrap();
        for i in 0..grid.cells.len() {
            grid.motion[i].x = 3.2;
            if i % SIDE >= SIDE / 2 { grid.cells[i].h = 0.; }
        }
        coast.rollers(origin, &mut breakers);
        assert!(breakers.is_empty());
    }
}
