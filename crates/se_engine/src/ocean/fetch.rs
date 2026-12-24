//! Finite fetch from a body-fixed fan of great-circle soundings. Wind direction
//! reweights the fan; changing camera yaw or the draw list cannot move a ray.

use super::{Basis, DVec3, Terrain, smooth};
use crate::terrain::{GRID, MAX_GEOM_LEVEL, sample_grid};
use se_core::planet_tiles::{CubeFace, TileKey};
use std::f64::consts::{FRAC_PI_2, TAU};

pub(super) const RAYS: usize = 16;
const LIMIT: f64 = 2_000_000.;
// No measured exposure until the terrain is available.
const UNKNOWN: f64 = 60_000.;

pub(super) struct Fetch {
    rays: [f64; RAYS],
    reaches: [f32; RAYS],
    east: DVec3,
    origin: Option<DVec3>,
    cursor: usize,
    elapsed: f32,
    paused_frames: u8,
    depth: f64,
    upwind: DVec3,
    pub metres: f32,
    pub exposure: f32,
    pub swell_dir: DVec3,
}

impl Default for Fetch {
    fn default() -> Self {
        Self {
            rays: [UNKNOWN; RAYS], reaches: [0.; RAYS], east: DVec3::X, origin: None, cursor: 0, elapsed: 0.,
            paused_frames: 0, depth: 0., upwind: DVec3::ZERO,
            metres: UNKNOWN as f32, exposure: 0., swell_dir: DVec3::ZERO,
        }
    }
}

fn extent(radius: f64) -> f64 {
    (radius * FRAC_PI_2).clamp(1., LIMIT)
}

// Choose a fixed *physical* sampling scale, finer than the gap between
// soundings. Do not select tiles by what the camera is drawing this frame.
fn elevation(terrain: &Terrain, dir: DVec3, distance: f64) -> Option<f64> {
    let dent = terrain.dent();
    if dent.and_then(|d| d.sea(dir)).is_some_and(|x| x < 0.5) { return Some(1e5); }
    // A low-resolution parent may be dry when the actual beach is under
    // water. Use the same drawn triangles as collision throughout the bay.
    if distance <= 1024. {
        let local = terrain.ground_height(dir).filter(|h| h.is_finite());
        if local.is_some() || distance == 0. { return local; }
    }
    let (face, u, v) = CubeFace::from_dir(dir);
    let step = (distance * 0.08).max(1.);
    let root = terrain.radius * FRAC_PI_2 / (GRID - 1) as f64;
    let level = (root / step).log2().ceil().clamp(0., MAX_GEOM_LEVEL as f64) as u8;
    let n = 1u32 << level;
    let index = |s: f64| ((s * n as f64) as u32).min(n - 1);
    let mut key = TileKey { face, level, row: index(v), col: index(u) };
    loop {
        if let Some(h) = terrain.node_grid(&key) {
            let height = sample_grid(key, h, u, v) + dent.and_then(|d| d.dent_m(dir)).unwrap_or(0.);
            return height.is_finite().then_some(height);
        }
        let Some(parent) = key.parent() else { break };
        key = parent;
    }
    // A split tile can have its children resident without its root. Beyond
    // the horizon only procedural surfaces have a local coarse fallback.
    terrain.ground_height(dir).or_else(|| {
        let layers = terrain.tile_layers()?;
        if layers.bump.is_some() || terrain.proc.se.is_none() { return None; }
        Some(terrain.proc.height_m_lod(dir, 2. * step) + dent.and_then(|d| d.dent_m(dir)).unwrap_or(0.))
    }).filter(|h| h.is_finite())
}

fn trace(
    basis: &Basis, dir: DVec3, level: f64, centre: Option<f64>,
    height: &impl Fn(DVec3, f64) -> Option<f64>,
) -> f64 {
    let end = extent(basis.radius);
    let mut last: Option<(f64, f64)> = centre.filter(|z| *z < level).map(|z| (0., z));
    let mut distance = 2_f64.min(end);
    loop {
        let (s, c) = (distance / basis.radius).sin_cos();
        let p = basis.up * c + dir * s;
        let Some(z) = height(p, distance).filter(|z| z.is_finite()) else {
            return last.map_or(UNKNOWN.min(end), |(r, _)| r.max(1.));
        };
        if z < level {
            last = Some((distance, z));
        } else if let Some((r, previous)) = last {
            let fraction = ((level - previous) / (z - previous)).clamp(0., 1.);
            return (r + (distance - r) * fraction).max(1.);
        } else if distance >= 180. {
            // An observer a little way up the beach can still see incoming seas.
            return 1.;
        }
        if distance >= end { return if last.is_some() { end } else { 1. }; }
        distance = (distance * 1.95).min(end);
    }
}

impl Fetch {
    // Bearings point from the observer towards the potential source.
    // Reproject the basis when the camera moves between fetch soundings.
    pub(super) fn swell_paths(&self, basis: &Basis) -> impl Iterator<Item = (DVec3, f64)> + '_ {
        let east = (self.east - basis.up * basis.up.dot(self.east)).normalize_or(basis.east);
        let north = basis.up.cross(east);
        self.reaches.iter().enumerate().map(move |(i, &d)| {
            let (s, c) = (TAU * i as f64 / RAYS as f64).sin_cos();
            (east * c + north * s, d as f64)
        })
    }

    pub(super) fn sample(&mut self, terrain: &Terrain, basis: &Basis, wind: DVec3, level: f64, dt: f32) {
        self.survey(basis, wind, level, dt, |p, d| elevation(terrain, p, d));
    }

    fn survey(&mut self, basis: &Basis, wind: DVec3, level: f64, dt: f32, height: impl Fn(DVec3, f64) -> Option<f64>) {
        let moved = self.origin.map_or(f64::INFINITY, |p| p.distance(basis.origin));
        let reset = moved > (0.05 * basis.radius).min(50_000.) || !dt.is_finite() || !(0.0..=30.).contains(&dt);
        let east = if reset { basis.east } else {
            (self.east - basis.up * basis.up.dot(self.east)).normalize_or(basis.east)
        };
        let north = basis.up.cross(east);
        let direction = |i: usize| {
            let (s, c) = (TAU * i as f64 / RAYS as f64).sin_cos();
            c * east + s * north
        };
        self.east = east;
        let upwind = -wind.normalize_or(east);
        let paused = dt == 0.;
        let turned = self.upwind.dot(upwind) < 0.999999;
        if turned || !paused { self.upwind = upwind; }
        self.elapsed += dt.max(0.);
        self.paused_frames = if paused { self.paused_frames.saturating_add(1) } else { 0 };
        let due = reset || moved >= 12. || self.elapsed >= 0.10 || self.paused_frames >= 6;
        let mut changed = turned;
        if due || paused {
            let Some(z) = height(basis.up, 0.).filter(|z| z.is_finite()) else {
                // Do not commit an unloaded survey. Retry immediately on arrival.
                self.origin = None;
                self.metres = self.metres.min(extent(basis.radius) as f32);
                return;
            };
            let depth = level - z;
            let crossed = (self.depth > 0.) != (depth > 0.);
            let refined = moved < 2. && (self.depth - depth).abs() > (0.02 * depth.abs()).max(0.25);
            let rebuild = reset || crossed || refined || (paused && moved >= 5.);
            if due || rebuild {
                for _ in 0..if rebuild { RAYS } else { 1 } {
                    let i = self.cursor;
                    let distance = trace(basis, direction(i), level, Some(z), &height);
                    changed |= (distance - self.rays[i]).abs() > 0.001 * distance;
                    self.rays[i] = distance;
                    self.cursor = (i + 5) % RAYS;
                }
                self.depth = depth;
                self.elapsed = 0.;
                self.paused_frames = 0;
                self.origin = Some(basis.origin);
            }
        }
        let (mut sum, mut norm, mut open, mut swell) = (0_f64, 0_f64, 0_f64, DVec3::ZERO);
        for (i, &distance) in self.rays.iter().enumerate() {
            let ray = direction(i);
            let weight = ray.dot(upwind).max(0.).powi(8);
            sum += weight * distance.sqrt();
            norm += weight;
            let visible = smooth(120_000., 850_000., distance as f32) as f64;
            open += visible;
            swell -= ray * visible;
        }
        // The simulation clock stops on pause, but the renderer can finish
        // loading a lake and the player can change the wind. Reconcile those
        // inputs without advancing phase or drifting during a static pause.
        let alpha = if reset || (paused && changed) { 1. } else { 1. - (-dt / 1.8).exp() };
        if alpha == 0. { return; }
        // Smooth in amplitude space because developing Hs is proportional to sqrt(F).
        let old = self.metres.sqrt();
        self.metres = (old + alpha * ((sum / norm.max(1e-8)) as f32 - old))
            .powi(2).clamp(1., extent(basis.radius) as f32);
        self.exposure += alpha * ((open / RAYS as f64) as f32 - self.exposure);
        self.swell_dir = self.swell_dir.lerp(swell / open.max(1.), alpha as f64);
        for (reach, ray) in self.reaches.iter_mut().zip(self.rays) {
            *reach += alpha * (ray as f32 - *reach);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn basis() -> Basis { Basis::new(DVec3::Z * 6_371_000.) }

    #[test]
    fn a_paused_visitor_retries_the_first_available_terrain() {
        let b = basis();
        let mut f = Fetch::default();
        for missing in [None, Some(f64::NAN)] {
            f.survey(&b, b.east, 0., 0., |_, _| missing);
            assert!(f.origin.is_none());
        }
        f.survey(&b, b.east, 0., 0., |_, _| Some(-68_000.));
        assert!(f.metres > 1.9e6 && f.exposure > 0.99);
    }

    #[test]
    fn paused_dry_parent_is_replaced_by_the_wet_child_and_its_shore() {
        let b = Basis::new(DVec3::Z * 2_574_910.);
        let mut f = Fetch::default();
        let sample = |f: &mut Fetch, z: f64, radius: f64| {
            f.survey(&b, b.east, -4., 0., |_, d| Some(z + (-4. - z) * d / radius));
        };
        f.survey(&b, b.east, -4., 0., |_, _| Some(27.628));
        assert_eq!(f.metres, 1.);
        sample(&mut f, -23.889, 3100.);
        assert!((f.metres - 3100.).abs() < 0.1);
        // A distant tile refines without any change at the centre.
        for _ in 0..6 * RAYS { sample(&mut f, -23.889, 7800.); }
        assert!((f.metres - 7800.).abs() < 0.1);
        let stable = f.metres;
        for _ in 0..100 { sample(&mut f, -23.889, 7800.); }
        assert_eq!(f.metres, stable);
    }

    #[test]
    fn observer_up_the_beach_can_still_measure_incoming_water() {
        let b = basis();
        let shore = |_: DVec3, d: f64| Some((124. - d).max(d - 8000.));
        let fetch = trace(&b, b.east, 0., Some(124.), &shore);
        assert!((fetch - 8000.).abs() < 0.1);
    }

    #[test]
    fn wet_distance_tracks_the_tidal_datum_and_obstructions() {
        let b = basis();
        let beach = |_: DVec3, distance: f64| Some(distance * 0.002 - 2.);
        let low = trace(&b, b.east, 0., Some(-2.), &beach);
        let high = trace(&b, b.east, 1., Some(-2.), &beach);
        assert!((low - 1000.).abs() < 0.01 && (high - 1500.).abs() < 0.01);
        let blocked = trace(&b, b.east, 0., Some(-2.), &|_, d| Some(if d > 500. && d < 1500. { 1. } else { -2. }));
        assert!((250.0..1500.0).contains(&blocked));
        let missing = trace(&b, b.east, 0., None, &|_, _| None);
        assert_eq!(missing, UNKNOWN);
    }

    #[test]
    fn a_small_lake_cannot_supply_distant_swell() {
        let b = basis();
        let mut f = Fetch::default();
        f.survey(&b, b.east, 0., 0., |_, d| Some(d - 820.));
        assert!((f.metres - 820.).abs() < 0.01);
        assert_eq!(f.exposure, 0.);
        let tiny = Basis::new(DVec3::Y * 100.);
        f.survey(&tiny, tiny.east, 0., 0., |_, _| Some(-100.));
        assert!((f.metres - 157.08).abs() < 0.01);
        assert_eq!(f.exposure, 0.);
        f.survey(&b, b.east, 0., 0., |_, _| Some(-100.));
        assert!((f.metres - LIMIT as f32).abs() < 1.);
        assert_eq!(f.exposure, 1.);
        assert!(f.swell_dir.length() < 0.0001);
    }

    #[test]
    fn upwind_water_and_remote_openings_have_separate_directions() {
        let b = basis();
        let coast = |p: DVec3, _: f64| Some(6_371_000. * p.x - 40.);
        let mut f = Fetch::default();
        f.survey(&b, b.east, 0., 0., coast);
        assert!(f.metres > 1_500_000.);
        assert!(f.exposure > 0.35 && f.exposure < 0.7);
        assert!(f.swell_dir.dot(b.east) > 0.3);
        let before = f.metres;
        f.survey(&b, -b.east, 0., 0., coast);
        assert!(f.metres < 100.);
        f.survey(&b, b.east, 0., 0., coast);
        assert_eq!(before, f.metres);
        f.survey(&b, -b.east, 0., 1. / 60., coast);
        assert!(f.metres < before && f.metres > 0.97 * before);
        for _ in 0..240 { f.survey(&b, -b.east, 0., 0.1, coast); }
        assert!(f.metres < 100.);
        assert!(f.swell_dir.dot(b.east) > 0.3);
    }

    #[test]
    fn stationary_updates_have_bounded_query_cost_and_no_axis_jump() {
        let mut b = basis();
        let calls = Cell::new(0);
        let bed = |p: DVec3, _: f64| {
            calls.set(calls.get() + 1);
            Some(6_371_000. * p.x - 700.)
        };
        let mut f = Fetch::default();
        f.survey(&b, DVec3::NEG_X, 0., 0., bed);
        let before = f.metres;
        b.east = DVec3::NEG_X;
        b.north = DVec3::NEG_Y;
        calls.set(0);
        for _ in 0..60 { f.survey(&b, DVec3::NEG_X, 0., 1. / 60., bed); }
        assert!(calls.get() > 0 && calls.get() < 250);
        assert!((f.metres - before).abs() < 0.1);
    }
}
