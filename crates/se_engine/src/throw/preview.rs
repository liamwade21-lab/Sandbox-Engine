//! The path a throw would take and where it lands (the spec's "The path preview"): pure maths, no Bevy. The thrown
//! body and the target alone: a two-body path in the target's frame, worked out analytically (the caller gives G times
//! both masses, which makes the target's own pull towards a big rock exact). It is a guide, not the simulation: US's
//! integrator also has the bodies' spin and shape, tides, and everything else in the collision.
//!
//! The path is stepped with the universal variable of Kepler's problem (Curtis, "Orbital Mechanics for Engineering
//! Students", §3.7), one exact conic step after another from the last state: it covers ellipses, parabolas, hyperbolas
//! and the straight fall of a throw aimed at the centre (where the classical elements do not exist) alike. The body
//! lands where its centre first comes within its own radius of the target's surface (first contact, as US's collision
//! test has it), the target taken as its ellipsoid grown by that radius.

use bevy::math::{DQuat, DVec3};

/// The target as the preview takes it: its turn, its semi-axes (m) and the gravitational parameter of the pair, G times
/// both masses (m³/s²).
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub orient: DQuat,
    pub semi: DVec3,
    pub mu: f64,
}

/// How a path ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    /// First contact `time_s` after the start, the body's centre at `contact` (from the target's centre); `surface` is
    /// the spot of the target's surface under it.
    Lands { contact: DVec3, surface: DVec3, time_s: f64 },
    /// It never touches: its closest approach (from the target's centre), `time_s` after the start.
    Misses { closest: DVec3, time_s: f64 },
}

/// A path: its points from the target's centre (m, SE's axes), the first the start, and how it ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub points: Vec<(DVec3, f64)>,
    pub end: End,
}

/// The longest a path is stepped, in steps.
const MAX_STEPS: usize = 4000;
/// A step moves the body about this share of its height over the target's grown surface ...
const STEP_OF_HEIGHT: f64 = 0.03;
/// ... but at least this share of the target's radius, and at most this share of its distance from the centre (the
/// angle a step turns through near the target).
const MIN_STEP_OF_RADIUS: f64 = 0.004;
const MAX_STEP_OF_DISTANCE: f64 = 0.05;
/// Bisection steps for the contact and the closest approach (2^-40 of a step).
const REFINE: usize = 40;

/// The path of a body of radius `radius_m` starting at `start` from the target's centre at `velocity` relative to it.
/// `None` when it starts touching or inside the target (the too-close rule refuses that throw) or a number is not
/// finite.
pub fn path(start: DVec3, velocity: DVec3, radius_m: f64, t: &Target) -> Option<Path> {
    if !(start.is_finite() && velocity.is_finite() && radius_m.is_finite() && t.mu.is_finite() && t.semi.min_element() > 0.0) {
        return None;
    }
    let grown = t.semi + DVec3::splat(radius_m.max(0.0));
    let height = |p: DVec3| (t.orient.inverse() * p / grown).length() - 1.0;
    if height(start) <= 0.0 {
        return None;
    }
    let size = grown.max_element();
    let mu = t.mu.max(0.0);
    let s0 = State { r: start, v: velocity, t: 0.0 };
    // A bound path is followed for one period at most: if it has not landed by then it never will.
    let energy = 0.5 * velocity.length_squared() - mu / start.length();
    let period = if energy < 0.0 && mu > 0.0 { std::f64::consts::TAU * (mu / (-2.0 * energy)).powf(1.5) / mu.sqrt() } else { f64::INFINITY };
    let mut states = vec![s0];
    let mut s = s0;
    let mut closest = 0;
    for _ in 0..MAX_STEPS {
        let r = s.r.length();
        let along = (STEP_OF_HEIGHT * (r - size)).max(MIN_STEP_OF_RADIUS * size).min(MAX_STEP_OF_DISTANCE * r);
        let speed = s.v.length().max(if mu > 0.0 { 0.05 * (mu / r).sqrt() } else { 0.0 });
        if !(speed > 0.0) {
            break;
        }
        let x = chi_for(&s, along / speed, mu);
        let n = step(&s, x, mu);
        if !n.r.is_finite() {
            break;
        }
        if height(n.r) <= 0.0 {
            // First contact inside this step: bisect the step's universal variable.
            let (mut lo, mut hi) = (0.0, x);
            for _ in 0..REFINE {
                let mid = 0.5 * (lo + hi);
                if height(step(&s, mid, mu).r) > 0.0 { lo = mid } else { hi = mid }
            }
            let c = step(&s, hi, mu);
            let local = t.orient.inverse() * c.r;
            let surface = t.orient * ((local / grown).normalize() * t.semi);
            let mut points: Vec<(DVec3, f64)> = states.iter().map(|s| (s.r, s.t)).collect();
            points.push((c.r, c.t));
            return Some(Path { points, end: End::Lands { contact: c.r, surface, time_s: c.t } });
        }
        if n.r.length() < states[closest].r.length() {
            closest = states.len();
        }
        states.push(n);
        s = n;
        // Past the closest approach and well away again, or round once: it misses.
        let away = s.r.dot(s.v) > 0.0 && s.r.length() > start.length().max(3.0 * size);
        if away || s.t > period {
            break;
        }
    }
    let closest = refine_closest(&states, closest, mu);
    Some(Path { points: states.iter().map(|s| (s.r, s.t)).collect(), end: End::Misses { closest: closest.r, time_s: closest.t } })
}

/// A body's place, velocity and time since the start.
#[derive(Clone, Copy, Debug)]
struct State {
    r: DVec3,
    v: DVec3,
    t: f64,
}

/// The closest approach between the sampled states round `i`: the distance is smallest on one side of it, so a golden
/// section over the universal variable from the state before.
fn refine_closest(states: &[State], i: usize, mu: f64) -> State {
    if i == 0 || i + 1 >= states.len() {
        return states[i];
    }
    let s = states[i - 1];
    // The universal variable from `s` to the state after `i`: the steps' own values are not kept, so it is found again.
    let span = chi_for(&s, states[i + 1].t - s.t, mu);
    let (mut lo, mut hi) = (0.0, span);
    let g = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..REFINE {
        let (a, b) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if step(&s, a, mu).r.length() < step(&s, b, mu).r.length() { hi = b } else { lo = a }
    }
    step(&s, 0.5 * (lo + hi), mu)
}

/// The universal variable that carries `s` forward by `dt` seconds (Newton on the universal Kepler equation from the
/// first-order guess; `dt` is short against the path, so a few iterations).
fn chi_for(s: &State, dt: f64, mu: f64) -> f64 {
    if mu <= 0.0 {
        return dt;
    }
    let sq = mu.sqrt();
    let r0 = s.r.length();
    let mut x = sq * dt / r0;
    for _ in 0..20 {
        let n = step(s, x, mu);
        let f = n.t - s.t - dt;
        // dt/dx = r / sqrt(mu).
        let dx = f * sq / n.r.length();
        x -= dx;
        if dx.abs() <= 1e-12 * x.abs().max(1e-300) {
            break;
        }
    }
    x
}

/// `s` carried forward by the universal variable `x` (Curtis §3.7, Algorithm 3.4's Lagrange coefficients); with no
/// gravity, a straight line for `x` seconds.
fn step(s: &State, x: f64, mu: f64) -> State {
    if mu <= 0.0 {
        return State { r: s.r + s.v * x, v: s.v, t: s.t + x };
    }
    let sq = mu.sqrt();
    let r0 = s.r.length();
    let vr0 = s.r.dot(s.v) / r0;
    let alpha = 2.0 / r0 - s.v.length_squared() / mu;
    let z = alpha * x * x;
    let (c, sz) = (stumpff_c(z), stumpff_s(z));
    let x2 = x * x;
    let x3 = x2 * x;
    let dt = (r0 * vr0 / sq * x2 * c + (1.0 - alpha * r0) * x3 * sz + r0 * x) / sq;
    let f = 1.0 - x2 / r0 * c;
    let g = dt - x3 / sq * sz;
    let r = s.r * f + s.v * g;
    let rl = r.length();
    let fdot = sq / (rl * r0) * (alpha * x3 * sz - x);
    let gdot = 1.0 - x2 / rl * c;
    State { r, v: s.r * fdot + s.v * gdot, t: s.t + dt }
}

/// Stumpff's C(z) and S(z), with their series near 0.
fn stumpff_c(z: f64) -> f64 {
    if z > 1e-6 {
        (1.0 - z.sqrt().cos()) / z
    } else if z < -1e-6 {
        ((-z).sqrt().cosh() - 1.0) / -z
    } else {
        0.5 - z / 24.0 + z * z / 720.0
    }
}

fn stumpff_s(z: f64) -> f64 {
    if z > 1e-6 {
        let s = z.sqrt();
        (s - s.sin()) / (s * s * s)
    } else if z < -1e-6 {
        let s = (-z).sqrt();
        (s.sinh() - s) / (s * s * s)
    } else {
        1.0 / 6.0 - z / 120.0 + z * z / 5040.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MU: f64 = 3.986_004_418e14;
    const R: f64 = 6.371e6;

    fn earth() -> Target {
        Target { orient: DQuat::IDENTITY, semi: DVec3::splat(R), mu: MU }
    }

    /// Aimed at the centre: the straight fall's time against the two-body formulas, from rest (a radial ellipse) and at
    /// the escape speed (a radial parabola).
    #[test]
    fn a_head_on_path_s_arrival_time() {
        let (r0, rock) = (6.0e7, 5.0e4);
        let contact = R + rock;
        // From rest: t = sqrt(r0³ / 2µ) (sqrt(x (1 - x)) + acos(sqrt(x))), x = contact / r0.
        let x = contact / r0;
        let want = (r0.powi(3) / (2.0 * MU)).sqrt() * ((x * (1.0 - x)).sqrt() + x.sqrt().acos());
        let p = path(DVec3::new(0.0, 0.0, r0), DVec3::ZERO, rock, &earth()).unwrap();
        let End::Lands { contact: c, surface, time_s } = p.end else { panic!("{:?}", p.end) };
        assert!((time_s / want - 1.0).abs() < 1e-6, "{time_s} against {want}");
        assert!((c.length() - contact).abs() < 1.0 && (surface - DVec3::new(0.0, 0.0, R)).length() < 1.0, "{c} {surface}");
        // At the escape speed, inward: t = (2/3) (r0^1.5 - contact^1.5) / sqrt(2µ).
        let v = (2.0 * MU / r0).sqrt();
        let want = 2.0 / 3.0 * (r0.powf(1.5) - contact.powf(1.5)) / (2.0 * MU).sqrt();
        let p = path(DVec3::new(r0, 0.0, 0.0), DVec3::new(-v, 0.0, 0.0), rock, &earth()).unwrap();
        let End::Lands { time_s, .. } = p.end else { panic!() };
        assert!((time_s / want - 1.0).abs() < 1e-6, "{time_s} against {want}");
        // The points run from the start to the contact, in time order.
        assert_eq!(p.points[0], (DVec3::new(r0, 0.0, 0.0), 0.0));
        assert!(p.points.windows(2).all(|w| w[1].1 > w[0].1));
    }

    /// Fast past the limb: a hyperbola, whose closest approach is its periapsis p / (1 + e).
    #[test]
    fn a_hyperbolic_miss_s_closest_approach() {
        let r = DVec3::new(-5.0e7, 2.0e7, 0.0);
        let v = DVec3::new(2.0e4, 0.0, 0.0);
        let h = r.cross(v).length();
        let e_vec = v.cross(r.cross(v)) / MU - r / r.length();
        let periapsis = h * h / MU / (1.0 + e_vec.length());
        assert!(e_vec.length() > 1.0 && periapsis > R);
        let p = path(r, v, 1.0e4, &earth()).unwrap();
        let End::Misses { closest, time_s } = p.end else { panic!("{:?}", p.end) };
        assert!((closest.length() / periapsis - 1.0).abs() < 1e-6, "{} against {periapsis}", closest.length());
        assert!(time_s > 0.0 && p.points.last().unwrap().0.length() > r.length(), "the line runs on past");
        // The energy is kept along the path.
        let energy = |s: &State| 0.5 * s.v.length_squared() - MU / s.r.length();
        let s0 = State { r, v, t: 0.0 };
        let s1 = step(&s0, chi_for(&s0, 3600.0, MU), MU);
        assert!((energy(&s1) / energy(&s0) - 1.0).abs() < 1e-9 && (s1.t - 3600.0).abs() < 1e-6);
    }

    /// A slow throw at the limb, which bends far down: its contact against a fine numerical integration (RK4, 1 s steps).
    #[test]
    fn a_slow_bent_path_against_integration() {
        let (start, rock) = (DVec3::new(5.0e7, 2.0e7, 0.0), 3.4e6);
        let aimed = DVec3::new(0.0, R * 0.98, 0.0);
        let v = (aimed - start).normalize() * 2000.0;
        let End::Lands { contact, time_s, .. } = path(start, v, rock, &earth()).unwrap().end else { panic!() };
        let acc = |r: DVec3| -r * MU / r.length().powi(3);
        let (mut r, mut u, mut t, h) = (start, v, 0.0, 1.0);
        while r.length() > R + rock {
            let (k1r, k1v) = (u, acc(r));
            let (k2r, k2v) = (u + k1v * h / 2.0, acc(r + k1r * h / 2.0));
            let (k3r, k3v) = (u + k2v * h / 2.0, acc(r + k2r * h / 2.0));
            let (k4r, k4v) = (u + k3v * h, acc(r + k3r * h));
            r += (k1r + k2r * 2.0 + k3r * 2.0 + k4r) * h / 6.0;
            u += (k1v + k2v * 2.0 + k3v * 2.0 + k4v) * h / 6.0;
            t += h;
        }
        assert!((time_s - t).abs() < 2.0, "{time_s} against {t}");
        assert!((contact - r).length() < 3.0e4, "{contact} against {r}");
    }

    /// Thrown sideways at the circular speed: round once and never down.
    #[test]
    fn an_orbit_speed_throw_never_lands() {
        let r0 = 2.0e7;
        let p = path(DVec3::new(r0, 0.0, 0.0), DVec3::new(0.0, 0.0, (MU / r0).sqrt()), 1.0e4, &earth()).unwrap();
        let End::Misses { closest, time_s } = p.end else { panic!("{:?}", p.end) };
        assert!((closest.length() / r0 - 1.0).abs() < 1e-6);
        let period = std::f64::consts::TAU * (r0.powi(3) / MU).sqrt();
        assert!(p.points.last().unwrap().1 >= period && time_s <= period * 1.01);
    }

    /// A start touching the target (the too-close rule's sphere: its radius plus the rock's) has no path; one just clear
    /// of it lands at once. A flattened target is met at its own surface.
    #[test]
    fn a_path_starting_inside_the_too_close_sphere() {
        let rock = 1.0e5;
        assert!(path(DVec3::new(R + rock * 0.5, 0.0, 0.0), DVec3::new(-1.0e4, 0.0, 0.0), rock, &earth()).is_none());
        assert!(path(DVec3::new(R * 0.5, 0.0, 0.0), DVec3::ZERO, rock, &earth()).is_none());
        let p = path(DVec3::new(R + rock * 1.01, 0.0, 0.0), DVec3::new(-1.0e4, 0.0, 0.0), rock, &earth()).unwrap();
        let End::Lands { time_s, .. } = p.end else { panic!() };
        assert!(time_s < 0.01 * rock / 1.0e4 * 2.0, "{time_s}");
        // Flattened 1/3 at the poles, turned so the pole lies along X: a fall along X meets it at 2R/3.
        let flat = Target { orient: DQuat::from_rotation_z(-std::f64::consts::FRAC_PI_2), semi: DVec3::new(R, R * 2.0 / 3.0, R), mu: MU };
        let p = path(DVec3::new(3.0 * R, 0.0, 0.0), DVec3::new(-1.0e4, 0.0, 0.0), 1.0, &flat).unwrap();
        let End::Lands { surface, .. } = p.end else { panic!() };
        assert!((surface.length() - R * 2.0 / 3.0).abs() < 10.0, "{surface}");
    }
}
