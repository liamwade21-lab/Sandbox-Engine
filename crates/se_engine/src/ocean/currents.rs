//! Mean transport in the active ocean patch. Oscillatory velocity stays in
//! Spectrum, and the staggered coast grid resolves swash and return shear.

use super::{Basis, DVec3, Liquid, Spectrum, State, Terrain, Vec2, Vec4, smooth};
use std::f64::consts::TAU;

#[derive(Default)]
pub(super) struct Transport {
    previous: Option<DVec3>,
    target: Option<Profile>,
    wind: DVec3,
    mixed: f64,
    chart: Option<Box<Chart>>,
    anchor: DVec3,
    axis: DVec3,
    shelf: Option<Shelf>,
    elapsed: f64,
    paused_frames: u8,
}

#[derive(Clone, Copy)]
struct Shelf {
    elevation: f64,
    uphill: DVec3,
}

/// Keep the wind component separate. The astronomical and breaker currents
/// can move the whole water column, unlike the surface wind stress.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Profile {
    surface: DVec3,
    wind: DVec3,
}

impl Profile {
    fn mix(self, other: Self, w: f64) -> Self {
        Self { surface: self.surface.lerp(other.surface, w), wind: self.wind.lerp(other.wind, w) }
    }

    fn at_depth(self, h: f64, below: f64, mixed: f64, nu: f64) -> DVec3 {
        if below <= 0. { return self.surface; }
        if below >= h { return DVec3::ZERO; }
        // A wind-mixed layer above a much more persistent tidal response.
        // Below the 150 m reference layer of Tide::flow recover the lower
        // long-wave admittance sqrt(g/h) of the deep basin.
        let deep = if h <= 150. { 1. } else { 1. + (-below / 150.).exp_m1() * (1. - (150. / h).sqrt()) };
        let flow = (self.surface - self.wind) * deep + self.wind * (-below / mixed.max(0.5)).exp();
        let z = below / h;
        let re = self.surface.length() * h / nu.max(1e-9);
        let turbulent = smooth(500., 4000., re as f32) as f64;
        let viscous = 1. - z * z;
        flow * (viscous + turbulent * ((1. - z).powf(1. / 7.) - viscous))
    }
}

fn tangent(v: DVec3, up: DVec3) -> DVec3 {
    v - up * v.dot(up)
}

impl Transport {
    // A short centred transect in each direction resolves the beach, not
    // individual rocks. Keep the survey axes continuous over the poles.
    fn survey(&mut self, frame: Basis, dt: f64, bed: impl Fn(DVec3) -> Option<f64>) -> (Option<Shelf>, f64) {
        let travel = self.previous.replace(frame.origin).map_or(f64::INFINITY, |p| frame.origin.distance(p));
        let reset = !(0.0..=10.).contains(&dt) || travel > (frame.radius * 0.05).min(160.);
        let span = (frame.radius * 0.035).min(20.);
        self.elapsed += dt;
        self.paused_frames = if dt == 0. { self.paused_frames.saturating_add(1) } else { 0 };
        if reset || self.elapsed >= 0.25 || self.paused_frames >= 8 || frame.origin.distance(self.anchor) >= span * 0.125 {
            self.elapsed = 0.;
            self.paused_frames = 0;
            self.anchor = frame.origin;
            self.axis = if reset { frame.east } else { tangent(self.axis, frame.up).normalize_or(frame.east) };
            self.shelf = bed(frame.up).filter(|h| h.is_finite()).map(|elevation| {
                let slope = |dir: DVec3| {
                    let height = |offset: f64| bed((frame.origin + dir * offset).normalize_or(frame.up)).filter(|h| h.is_finite());
                    match (height(span), height(-span)) {
                        (Some(a), Some(b)) => ((a - b) / (2. * span)).clamp(-0.35, 0.35),
                        _ => 0.,
                    }
                };
                let other = frame.up.cross(self.axis);
                let uphill = if elevation.abs() <= 80. {
                    self.axis * slope(self.axis) + other * slope(other)
                } else {
                    DVec3::ZERO
                };
                Shelf { elevation, uphill }
            });
        }
        let local = self.shelf.map(|s| Shelf {
            elevation: s.elevation + (frame.origin - self.anchor).dot(s.uphill),
            uphill: tangent(s.uphill, frame.up),
        });
        // A change of observer is not a change in wind at the same location.
        // A time step or a travelled distance can replace the old history.
        let blend = if reset || dt == 0. { 1. } else { -(-dt / 1.8 - travel / 9.).exp_m1() };
        (local, blend)
    }

    fn approach(&mut self, current: Profile, target: Profile, blend: f64, paused: bool) -> Profile {
        // Pausing mid-transition must not complete the transition. A new
        // site, a changed wind override or a newly loaded bed still applies.
        if paused && self.target == Some(target) { return current; }
        self.target = Some(target);
        current.mix(target, blend)
    }
}

fn coriolis(day_hours: f64, up: DVec3) -> f64 {
    if day_hours == 0. || !day_hours.is_finite() { return 0.; }
    2. * TAU * up.y / (3600. * day_hours)
}

const EXCHANGE: f64 = 1. / 10800.;

fn wind_layer(u: f64, f: f64, liquid: Liquid) -> (f64, f64) {
    let u = u.min(65.);
    let cd = (0.49 + 0.065 * u.clamp(10., 26.)) * 0.001;
    let stress = cd * u * u * liquid.air_kg_m3.max(0.) as f64 / liquid.density_kg_m3 as f64;
    let mixed = (0.14 * stress.sqrt() / f.hypot(EXCHANGE)).clamp(0.5, 80.);
    (stress, mixed)
}

// Steady forced slab with linear exchange and quadratic bottom drag.
// Eliminate direction first: u * hypot(r + C u / h, f) = stress / (rho D).
fn wind_drift(up: DVec3, f: f64, wind: DVec3, h: f64, liquid: Liquid) -> DVec3 {
    let wind = tangent(wind, up);
    let u = wind.length();
    if u < 1e-6 || liquid.air_kg_m3 <= 0. { return DVec3::ZERO; }
    let (stress, mixed) = wind_layer(u, f, liquid);
    let layer = mixed.min(h);
    let forcing = stress / layer;
    let r = EXCHANGE + 3. * liquid.kinematic_viscosity() as f64 / layer.powi(2);
    let drag = 0.004 * (mixed / h).min(1.).powi(2) / h;
    let mut speed = (forcing / r.hypot(f)).min((forcing / drag).sqrt());
    for _ in 0..3 {
        let loss = r + drag * speed;
        let rate = loss.hypot(f);
        speed -= (speed * rate - forcing) / (rate + speed * drag * loss / rate);
    }
    let axis = wind.normalize_or_zero();
    let velocity = axis * (r + drag * speed) + axis.cross(up) * f;
    velocity.normalize_or_zero() * speed.min(0.055 * u).min(2.1)
}

#[derive(Default)]
struct Surf {
    setdown: f64,
    along: DVec3,
}

// Project each incoming train onto the shore normal and tangent. Opposing
// oblique trains can cancel even when their combined wave height is large.
fn surf(frame: Basis, waves: &Spectrum, uphill: DVec3, h: f64, g: f64, nu: f64) -> Surf {
    let slope = uphill.length();
    let hs = waves.hs as f64;
    if slope < 0.001 || hs < 0.001 || h > 8. * hs { return Surf::default(); }
    let normal = uphill / slope;
    let along = frame.up.cross(normal);
    let mut incident = 0.;
    let mut oblique = 0.;
    let mut variance = 0.;
    for m in &waves.train {
        let dir = (frame.east * m.x as f64 + frame.north * m.y as f64).normalize_or_zero();
        let a2 = (m.w as f64).powi(2);
        let inward = dir.dot(normal).max(0.);
        incident += a2 * inward * inward;
        oblique += a2 * inward * dir.dot(along);
        variance += a2;
    }
    if variance <= 1e-12 { return Surf::default(); }
    let confidence = smooth(0.001, 0.015, slope as f32) as f64;
    let kh = (TAU * h / (waves.peak as f64).max(0.1)).clamp(0.001, 12.);
    let q = 2. * kh / (2. * kh).sinh();
    let group = 0.5 * (1. + q);
    // Same group-speed gain and depth limit as spectrum::shoal. Before
    // breaking, the radiation stress lowers the effective hydraulic depth.
    let shoaled = hs / (2. * group * kh.tanh().sqrt()).max(0.28).sqrt();
    let height = shoaled.min(0.73 * h);
    let breaking = smooth(0.50, 1.22, (shoaled / (0.73 * h)) as f32) as f64;
    let setdown = q * height.powi(2) / (32. * h) * (1. - breaking) * confidence * incident / variance;
    // In depth-limited surf, E = rho g Hs²/16 varies as h². Deposit the
    // lost Sxy = E (cg/c) <cos(theta) sin(theta)> into the longshore flow.
    let acceleration = g * (height / h).powi(2) * group * slope.min(0.12) * oblique / (8. * variance);
    let drag = 0.012 / h;
    let orbital = 0.25 * height * (g / h).sqrt();
    let loss = drag * orbital + 3. * nu / h.powi(2);
    let speed = 2. * acceleration / (loss + (loss.powi(2) + 4. * drag * acceleration.abs()).sqrt());
    Surf { setdown, along: along * (speed.clamp(-1.8, 1.8) * breaking * confidence) }
}

pub(super) fn update(terrain: &Terrain, sea: &mut State, day_hours: f64, dt: f64) {
    advance(sea, day_hours, dt, |dir| {
        if terrain.dent().and_then(|d| d.sea(dir)).is_some_and(|w| w < 0.5) { return None; }
        terrain.ground_height(dir)
    });
}

fn advance(sea: &mut State, day_hours: f64, dt: f64, bed: impl Fn(DVec3) -> Option<f64>) {
    let frame = sea.basis;
    let travel = sea.transport.previous.map_or(0., |origin| origin.distance(frame.origin));
    let (shelf, blend) = sea.transport.survey(frame, dt, &bed);
    let tide = sea.tide.flow(frame.up, sea.gravity, sea.liquid.depth_m);
    let level = sea.tide.level(frame.up);
    let next = transport(sea, shelf, day_hours, level, tide);
    let previous = Profile { surface: tangent(sea.current, frame.up), wind: tangent(sea.transport.wind, frame.up) };
    let changed = sea.transport.target != Some(next);
    let flow = sea.transport.approach(previous, next, blend, dt == 0.);
    sea.current = flow.surface;
    sea.transport.wind = flow.wind;
    sea.transport.mixed = wind_layer(sea.wind.length(), coriolis(day_hours, frame.up), sea.liquid).1;
    let step = spacing(frame);
    let chart = sea.transport.chart.take();
    if travel > step || !(0.0..=10.).contains(&dt) || !shelf.is_some_and(|s| (s.elevation - level).abs() < 80.) {
        return;
    }
    let mut chart = chart.unwrap_or_else(|| Box::new(Chart::new(frame, step)));
    chart.refresh(sea, day_hours, dt, changed, bed);
    sea.transport.chart = Some(chart);
}

fn transport(sea: &State, shelf: Option<Shelf>, day_hours: f64, level: f64, tide: DVec3) -> Profile {
    let frame = sea.basis;
    let liquid = sea.liquid;
    let g = sea.gravity as f64;
    let f = coriolis(day_hours, frame.up);
    let nu = liquid.kinematic_viscosity() as f64;
    let (depth, uphill) = shelf.map_or((liquid.depth_m as f64, DVec3::ZERO), |s| (level - s.elevation, s.uphill));
    // Use a representative wet depth across several metres of beach. This
    // also lets an observer just above the waterline see nearby shore drift.
    let relief = uphill.length() * frame.radius.min(160.) * 0.05;
    let depth = 0.5 * (depth + depth.hypot(relief));
    if depth <= 0.005 { return Profile::default(); }
    let waves = surf(frame, &sea.waves, uphill, depth, g, nu);
    let h = depth - waves.setdown;
    let wind = wind_drift(frame.up, f, sea.wind, h, liquid);
    let tide_loss = (3. * nu / h.powi(2)) / f.hypot(1. / 21600.);
    // Along a streamline du/ds = -Cb u/h. Integrate the *additional*
    // quadratic resistance over one shelf interval, relative to the basin
    // depth used by the tidal admittance. A deeper channel has less loss.
    let excess = (1. / h - 1. / liquid.depth_m.clamp(4., 150.) as f64).max(0.);
    let transmission = (-0.0025 * spacing(frame) * excess).exp();
    let open = 1. - liquid.ice as f64;
    // Block the cross-shore component where a bank is close. Never turn
    // head-on flow into a preferred left or right current.
    let normal = uphill.normalize_or_zero();
    let slope = uphill.length() as f32;
    let bank = smooth(0.001, 0.015, slope) * (1. - smooth(0.5, 3., (h / relief.max(0.001)) as f32));
    let steer = |v: DVec3| v - normal * (bank as f64 * v.dot(normal));
    let wind = steer(wind) * (open * open.sqrt());
    let mean = wind + steer(tide) * (transmission * (0.1 + 0.9 * open) / tide_loss.hypot(1.)) + waves.along * open;
    let wet = smooth(0.005, 0.12, h as f32) as f64;
    let limit = (0.32 * (g * h).sqrt()).min(6.);
    let gain = wet * limit / mean.length().max(limit);
    Profile { surface: mean * gain, wind: wind * gain }
}

// Nine by nine velocity nodes plus one bed sample around each edge for
// centred differences. Grid coordinates stay attached to the body even
// when the observer or render origin moves.
const SIDE: usize = 11;
const COUNT: usize = SIDE * SIDE;
const MID: f64 = (SIDE / 2) as f64;

fn spacing(frame: Basis) -> f64 { (0.012 * frame.radius).min(24.) }

#[derive(Clone, Copy, Default)]
struct Node {
    bed: Option<f64>,
    flow: Option<Profile>,
    target: Option<Profile>,
}

struct Chart {
    frame: Basis,
    step: f64,
    nodes: [Node; COUNT],
    cursor: usize,
    elapsed: f64,
    paused_frames: u8,
}

impl Chart {
    fn new(frame: Basis, step: f64) -> Self {
        Self { frame, step, nodes: [Node::default(); COUNT], cursor: 0, elapsed: 0., paused_frames: 0 }
    }

    fn direction(&self, i: usize) -> DVec3 {
        let x = (i % SIDE) as f64 - MID;
        let y = (i / SIDE) as f64 - MID;
        (self.frame.origin + (self.frame.east * x + self.frame.north * y) * self.step).normalize()
    }

    fn shift(&mut self, dx: i32, dy: i32, bed: &impl Fn(DVec3) -> Option<f64>) {
        let origin = self.frame.origin + self.step * (self.frame.east * dx as f64 + self.frame.north * dy as f64);
        let up = origin.normalize();
        let east = tangent(self.frame.east, up).normalize_or(self.frame.east);
        let radius = self.frame.radius;
        self.frame = Basis { origin: up * radius, up, east, north: up.cross(east), radius };
        self.nodes = std::array::from_fn(|i| {
            let x = (i % SIDE) as i32 + dx;
            let y = (i / SIDE) as i32 + dy;
            if (0..SIDE as i32).contains(&x) && (0..SIDE as i32).contains(&y) {
                self.nodes[y as usize * SIDE + x as usize]
            } else {
                Node { bed: bed(self.direction(i)).filter(|z| z.is_finite()), ..Node::default() }
            }
        });
    }

    fn shelf(&self, i: usize) -> Option<Shelf> {
        let elevation = self.nodes[i].bed?;
        let derivative = |stride: usize| -> Option<f64> {
            Some(((self.nodes[i + stride].bed? - self.nodes[i - stride].bed?) / (2. * self.step)).clamp(-0.35, 0.35))
        };
        let uphill = self.frame.east * derivative(1)? + self.frame.north * derivative(SIDE)?;
        Some(Shelf { elevation, uphill })
    }

    fn refresh(&mut self, sea: &State, day: f64, dt: f64, changed: bool, bed: impl Fn(DVec3) -> Option<f64>) {
        let delta = (self.frame.project(sea.basis.origin - self.frame.origin) / self.step).round().as_ivec2();
        let moved = delta.x != 0 || delta.y != 0;
        if moved { self.shift(delta.x, delta.y, &bed); }
        // Bootstrap one row per frame. Once filled, revisit three points
        // per frame to pick up streamed children and changes to the bed.
        let filling = self.cursor < COUNT;
        for _ in 0..if filling { SIDE } else { 3 } {
            let i = self.cursor % COUNT;
            self.nodes[i].bed = bed(self.direction(i)).filter(|z| z.is_finite());
            self.cursor = if self.cursor == 2 * COUNT - 1 { COUNT } else { self.cursor + 1 };
        }
        self.elapsed += dt;
        self.paused_frames = if dt == 0. { self.paused_frames.saturating_add(1) } else { 0 };
        if self.cursor < COUNT { return; }
        if moved || filling || self.elapsed >= 0.20 || self.paused_frames >= 8 || (dt == 0. && changed) {
            self.targets(sea, day, dt == 0.);
            self.elapsed = 0.;
            self.paused_frames = 0;
        }
        if dt > 0. {
            let blend = -(-dt / 1.8).exp_m1();
            for node in &mut self.nodes {
                if let (Some(prev), Some(next)) = (node.flow, node.target) {
                    node.flow = Some(prev.mix(next, blend));
                }
            }
        }
    }

    fn targets(&mut self, sea: &State, day: f64, paused: bool) {
        let base = Profile { surface: sea.current, wind: sea.transport.wind };
        for y in 1..SIDE - 1 {
            for x in 1..SIDE - 1 {
                let i = y * SIDE + x;
                let Some(shelf) = self.shelf(i) else {
                    self.nodes[i].flow = None;
                    self.nodes[i].target = None;
                    continue;
                };
                let up = self.direction(i);
                let level = sea.tide.level(up);
                let tide = sea.tide.flow(up, sea.gravity, sea.liquid.depth_m);
                let next = if shelf.elevation >= level {
                    Profile::default()
                } else {
                    transport(sea, Some(shelf), day, level, tide)
                };
                let node = &mut self.nodes[i];
                if shelf.elevation >= level || (paused && node.target != Some(next)) {
                    node.flow = Some(next);
                } else if node.flow.is_none() {
                    node.flow = Some(base);
                }
                node.target = Some(next);
            }
        }
    }

    fn sample(&self, at: DVec3, centre: DVec3, fallback: Profile) -> Profile {
        let r = (at.distance(centre) / self.step) as f32;
        if r >= 3.5 { return fallback; }
        let p = self.frame.project(at - self.frame.origin) / self.step + MID;
        if p.min_element() < 1. || p.max_element() >= (SIDE - 2) as f64 { return fallback; }
        let i = p.y as usize * SIDE + p.x as usize;
        let v = |n: usize| self.nodes[n].flow.unwrap_or(fallback);
        let row = |j| v(j).mix(v(j + 1), p.x.fract());
        let local = row(i).mix(row(i + SIDE), p.y.fract());
        // The centre has a fresh sounding. Prefer it at the listener and
        // fade to the regional mean before reaching the outer guard cells.
        let weight = smooth(0., 0.5, r) * (1. - smooth(2.5, 3.5, r));
        fallback.mix(local, weight as f64)
    }
}

fn local(sea: &State, at: DVec3) -> Profile {
    let base = Profile { surface: sea.current, wind: sea.transport.wind };
    sea.transport.chart.as_deref().map_or(base, |grid| grid.sample(at, sea.basis.origin, base))
}

/// Add before Coast::apply, which replaces orbital and mean flow together.
/// The caller adds the full central current back after the coastal blend.
pub(super) fn offset(sea: &State, at: DVec3, column: f64, below: f32) -> Vec2 {
    let h = column.max(0.);
    let profile = local(sea, at);
    let v = profile.at_depth(h, below as f64, sea.transport.mixed, sea.liquid.kinematic_viscosity() as f64);
    let cap = (0.32 * (sea.gravity as f64 * h).sqrt()).min(6.);
    sea.basis.project(v.clamp_length_max(cap) - sea.current).as_vec2()
}

/// Row-major surface anomaly in the current tangent frame. Existing local
/// coastal foam follows the grid's resolved water and needs no extra drift.
pub(super) fn foam(sea: &State) -> [Vec4; 81] {
    if sea.transport.chart.is_none() { return [Vec4::ZERO; 81]; }
    std::array::from_fn(|i| {
        let xy = Vec2::new((i % 9) as f32 - 4., (i / 9) as f32 - 4.) * 24.;
        let at = sea.basis.origin + sea.basis.lift(xy);
        let flow = sea.basis.project(local(sea, at).surface - sea.current).as_vec2();
        (flow * (1. - sea.coast.sample(xy).w)).extend(0.).extend(0.)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn sea() -> State {
        State::new(Liquid::default(), 9.81, Basis::new(DVec3::Z * 6_371_000.), 0.)
    }

    #[test]
    fn signed_spin_turns_eastward_wind_towards_the_equator() {
        let flow = |y, day| {
            let frame = Basis::new(DVec3::new(0., y, 1.).normalize() * 6_371_000.);
            let velocity = wind_drift(frame.up, coriolis(day, frame.up), frame.east * 10., 100., Liquid::default());
            assert!(velocity.dot(frame.up).abs() < 1e-12);
            frame.project(velocity)
        };
        let n = flow(1., 23.93);
        let s = flow(-1., 23.93);
        assert!((0.06..0.11).contains(&n.length()) && n.y < 0. && n.x > 0.);
        assert_eq!(n.x, s.x);
        assert_eq!(n.y, -s.y);
        assert_eq!(s, flow(1., -23.93));
        assert_eq!(flow(0., 23.93).y, 0.);
        assert_eq!(flow(1., 0.).y, 0.);
        assert!(flow(1., 12.).y < n.y);
    }

    #[test]
    fn atmosphere_viscosity_and_ice_limit_drift_without_removing_the_tide() {
        let mut s = sea();
        s.wind = s.basis.east * 8.;
        let flow = |s: &State| transport(s, None, 24., 0., DVec3::ZERO).surface.length();
        let clear = flow(&s);
        s.liquid.air_kg_m3 = 0.;
        assert_eq!(flow(&s), 0.);
        let tide = s.basis.north * 0.25;
        let tidal = |s: &State| transport(s, None, 24., 0., tide).surface;
        assert!(tidal(&s).distance(tide) < 1e-8);
        s.liquid.ice = 1.;
        assert!((tidal(&s).length() - 0.025).abs() < 1e-6);
        s.liquid = Liquid { air_kg_m3: 5.4, density_kg_m3: 530., ..Liquid::default() };
        assert!(flow(&s) > 2. * clear);
        s.liquid.ice = 1.;
        assert_eq!(flow(&s), 0.);
        s.liquid = Liquid { depth_m: 0.5, ..Liquid::default() };
        let thin = flow(&s);
        s.liquid.viscosity_pa_s = 20.;
        assert!(flow(&s) < 0.1 * thin);
    }

    #[test]
    fn an_oblique_breaker_deposits_signed_alongshore_momentum() {
        let mut s = sea();
        s.waves.peak = 50.;
        s.waves.hs = 1.;
        let beach = DVec3::X * 0.05;
        let effect = |s: &State, h| surf(s.basis, &s.waves, beach, h, 9.81, 1e-6);
        let m = &mut s.waves.train[0];
        m.x = 0.1;
        m.w = 0.35;
        let normal = effect(&s, 3.);
        assert!(normal.setdown > 0. && normal.setdown < 0.02);
        assert_eq!(normal.along, DVec3::ZERO);
        s.waves.train[0].y = 0.05;
        let a = effect(&s, 1.);
        assert!(a.along.y > 0.1 && a.along.y < 1.8);
        assert_eq!(a.along.x, 0.);
        s.waves.train[0].y *= -1.;
        assert_eq!(effect(&s, 1.).along, -a.along);
        s.waves.train[1] = s.waves.train[0];
        s.waves.train[1].y *= -1.;
        assert_eq!(effect(&s, 1.).along, DVec3::ZERO);
        s.waves.train[1].w = 0.;
        s.waves.train[0].x *= -1.;
        assert_eq!(effect(&s, 1.).along, DVec3::ZERO);
        assert_eq!(effect(&s, 3.).setdown, 0.);
    }

    #[test]
    fn bank_blocks_cross_shore_flow_and_a_rising_tide_releases_it() {
        let s = sea();
        let tide = DVec3::new(0.12, 0.15, 0.);
        let shelf = Some(Shelf { elevation: 0., uphill: DVec3::X * 0.08 });
        let low = transport(&s, shelf, 24., 0., tide).surface;
        let high = transport(&s, shelf, 24., 4., tide).surface;
        assert!(low.x.abs() < 1e-9 && low.y > 0.10);
        assert!(high.distance(tide) < 0.004 && high.y > low.y);
        assert_eq!(transport(&s, shelf, 24., -30., tide).surface, DVec3::ZERO);
    }

    #[test]
    fn survey_is_bounded_and_recovers_from_paused_streaming_and_teleports() {
        let mut p = Transport::default();
        let frame = sea().basis;
        let count = Cell::new(0);
        let slope = |dir: DVec3| {
            count.set(count.get() + 1);
            Some(-1. + 0.045 * dir.x * frame.radius)
        };
        assert!(p.survey(frame, 0., |_| Some(f64::NAN)).0.is_none());
        for _ in 0..8 { p.survey(frame, 0., slope); }
        let (bed, blend) = p.survey(frame, 0., slope);
        assert!(bed.unwrap().uphill.distance(DVec3::X * 0.045) < 1e-6);
        assert_eq!(blend, 1.);
        assert_eq!(count.get(), 5);
        for _ in 0..120 { p.survey(frame, 1. / 120., slope); }
        assert!(count.get() <= 25);
        let step = Basis::new((frame.origin + DVec3::X).normalize() * frame.radius);
        let (bed, blend) = p.survey(step, 0.016, slope);
        assert!((bed.unwrap().elevation + 0.955).abs() < 1e-6);
        assert!((0.05..0.25).contains(&blend));
        let pole = Basis::new(DVec3::Y * frame.radius);
        let (bed, blend) = p.survey(pole, 0.016, |_| Some(-200.));
        assert_eq!(bed.unwrap().uphill, DVec3::ZERO);
        assert_eq!(blend, 1.);
        assert!(p.survey(pole, -0.5, |_| None).0.is_none());
    }

    #[test]
    fn interrupted_transition_holds_when_paused_and_is_frame_rate_independent() {
        let frame = sea().basis;
        let run = |hz| {
            let mut p = Transport::default();
            p.survey(frame, 0., |_| None);
            let mut flow = Profile::default();
            let target = |surface| Profile { surface, wind: DVec3::ZERO };
            for _ in 0..hz {
                let (_, blend) = p.survey(frame, 1. / hz as f64, |_| None);
                flow = p.approach(flow, target(DVec3::X), blend, false);
            }
            assert!(flow.surface.x > 0. && flow.surface.x < 1.);
            assert_eq!(p.approach(flow, target(DVec3::X), 1., true), flow);
            assert_eq!(p.approach(flow, target(DVec3::Y), 1., true), target(DVec3::Y));
            flow.surface
        };
        assert!(run(30).distance(run(240)) < 1e-12);
    }

    #[test]
    fn transport_is_bounded_across_gravity_depth_and_extreme_winds() {
        let mut s = sea();
        s.wind = s.basis.east * 100.;
        s.liquid.air_kg_m3 = 400.;
        for g in [0.04, 1.35, 9.81, 500.] {
            s.gravity = g;
            s.waves.update(&s.basis, 1e9, s.liquid, g, s.wind, 1.);
            for depth in [0., 0.01, 0.4, 1., 100., 69000.] {
                let shelf = Some(Shelf { elevation: -depth, uphill: DVec3::ZERO });
                let current = transport(&s, shelf, 1., 0., DVec3::Y * 6.).surface;
                assert!(current.is_finite() && current.length() <= 6. + 1e-10);
                assert!(current.length() <= 0.32 * (g as f64 * depth).sqrt() + 1e-10);
            }
        }
    }

    fn channel(dir: DVec3) -> Option<f64> {
        let x = (dir.x / dir.z * 6_371_000.).abs();
        Some(-22.5 + 18. * smooth(0., 48., x as f32) as f64)
    }

    #[test]
    fn channel_and_shoal_have_different_shear_and_foam_matches_surface_contacts() {
        let mut s = sea();
        s.wind = s.basis.north * 10.;
        for _ in 0..SIDE { advance(&mut s, 24., 0., channel); }
        let map = foam(&s);
        let at = s.basis.origin + s.basis.east * 48.;
        let shoal = local(&s, at);
        assert!(shoal.surface.y > s.current.y + 0.02);
        let tide = DVec3::Y * 0.4;
        let calm = sea();
        let drift = |h: f64| {
            transport(&calm, Some(Shelf { elevation: -h, uphill: DVec3::ZERO }), 24., 0., tide).surface
        };
        assert!(drift(22.5).y > drift(4.5).y && drift(4.5).y > drift(0.5).y);
        for (i, cell) in map.into_iter().enumerate() {
            let xy = Vec2::new((i % 9) as f32 - 4., (i / 9) as f32 - 4.) * 24.;
            let point = s.basis.origin + s.basis.lift(xy);
            let delta = offset(&s, point, -channel(point.normalize()).unwrap(), 0.);
            assert!(delta.distance(cell.truncate().truncate()) < 1e-6);
            if xy.abs().max_element() == 96. { assert_eq!(cell, Vec4::ZERO); }
        }
        let bottom = offset(&s, at, 4.5, 4.5);
        assert!((s.current + s.basis.lift(bottom)).length() < 1e-7);
    }

    #[test]
    fn tidal_motion_penetrates_below_the_wind_layer_and_respects_the_bed() {
        let flow = Profile { surface: DVec3::new(1., 1., 0.), wind: DVec3::X };
        let at = |z| flow.at_depth(100., z, 8., 1e-6);
        assert_eq!(at(0.), flow.surface);
        assert!(at(40.).x < 0.007 && at(40.).y > 0.9);
        assert!(at(99.).y > 0.4 && at(99.).y < at(40.).y);
        assert_eq!(at(100.), DVec3::ZERO);
        assert_eq!(at(101.), DVec3::ZERO);
        let deep = flow.at_depth(60000., 1500., 8., 1e-6);
        assert!((deep.y - 0.05).abs() < 0.001 && deep.x < 1e-12);
        let viscous = flow.at_depth(1., 0.5, 8., 0.05);
        assert!((viscous.y - 0.75).abs() < 1e-10);
    }

    #[test]
    fn chart_shift_preserves_a_fixed_contact_and_rejects_stale_data() {
        let mut s = sea();
        let start = s.basis;
        let at = start.origin + start.east * 48.;
        let count = Cell::new(0);
        let observed = |dir| {
            count.set(count.get() + 1);
            channel(dir)
        };
        s.wind = start.north * 9.;
        for _ in 0..SIDE { advance(&mut s, 24., 0., observed); }
        let fixed = local(&s, at);
        assert!(count.get() <= COUNT + 10);
        count.set(0);
        for _ in 0..60 { advance(&mut s, 24., 1. / 60., observed); }
        assert!(count.get() <= 3 * 60 + 5 * 5);
        assert!(fixed.surface.distance(local(&s, at).surface) < 1e-6);
        s.basis = Basis::new((start.origin + start.east * 13.).normalize() * start.radius);
        advance(&mut s, 24., 0., channel);
        assert!(fixed.surface.distance(local(&s, at).surface) < 1e-5);
        assert!(s.transport.chart.as_ref().unwrap().frame.origin.distance(start.origin) > 23.);
        s.basis = Basis::new(DVec3::Y * start.radius);
        advance(&mut s, 24., 0., |_| Some(-2000.));
        assert!(s.transport.chart.is_none());
        assert_eq!(foam(&s), [Vec4::ZERO; 81]);
    }

    #[test]
    fn a_changing_bed_cannot_supply_energy_to_still_water() {
        let mut s = sea();
        for i in 0..100 {
            advance(&mut s, 24., 1. / 60., |dir| channel(dir).map(|v| v + (i as f64 * 0.5).sin() * 6.));
            assert_eq!(foam(&s), [Vec4::ZERO; 81]);
        }
    }
}
