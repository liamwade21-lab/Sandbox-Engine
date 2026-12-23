//! Positions are directions in the unscaled body frame, never single
//! precision world positions. Only project onto a tile after subtracting
//! the centre, so the tread stays still even when the planet is moving.

use super::*;
use std::collections::VecDeque;

const MAX_TRACKS: usize = 192;
const MIN_COVER: f32 = 0.16;

/// The shape and radii here are the ones used for drawing the surface.
/// A contact on a roof, a vehicle, or another prop must be ruled out by
/// the caller's own collision test before looking up the powder.
#[derive(Clone, Copy)]
pub(crate) struct SnowSurface<'a> {
    pub body: ObjectRef,
    pub shape: DVec3,
    pub terrain: &'a Terrain,
}

#[derive(Clone, Copy)]
pub(crate) struct Spot {
    pub dir: DVec3,
    pub amount: f32,
}

impl SnowSurface<'_> {
    pub fn at(self, point: DVec3) -> Option<Spot> {
        let dir = (point / self.shape).try_normalize()?;
        let amount = self.terrain.powder(dir);
        (amount >= MIN_COVER).then_some(Spot { dir, amount })
    }

    /// Size in metres from the contact centre to the edge across and
    /// along the object. A small bevel cuts a box, a full one a ball.
    pub fn pad(self, tracks: &mut Tracks, spot: Spot, forward: DVec3, half: Vec2, bevel: f32, force: f32) {
        let half = half.clamp(Vec2::splat(0.014), Vec2::splat(2.5));
        let profile = Profile::Pad { half, bevel: bevel.clamp(0.0, half.min_element()) };
        tracks.insert(self.body, self.terrain.proc.seed, Stamp { dir: spot.dir, forward, profile, force });
    }
}

#[derive(Clone, Copy)]
enum Profile {
    Boot { left: bool },
    Pad { half: Vec2, bevel: f32 },
}

impl Profile {
    fn bounds(self) -> Vec2 {
        match self {
            Self::Boot { .. } => Vec2::new(0.105, 0.2),
            Self::Pad { half, .. } => half + Vec2::splat(0.055),
        }
    }

    // A broad, flat plate needs far fewer triangles per square metre
    // than a boot or an individual wheel.
    fn spacing(self) -> f32 {
        match self {
            Self::Boot { .. } => 1.0,
            Self::Pad { half, .. } => (half.min_element() * 12.0).clamp(1.0, 6.0),
        }
    }
}

#[derive(Clone, Copy)]
struct Stamp {
    dir: DVec3,
    forward: DVec3,
    profile: Profile,
    force: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Foot {
    pub dir: DVec3,
    pub forward: DVec3,
    pub left: bool,
    pub force: f32,
}

#[derive(Clone, Copy)]
struct Mark {
    stamp: Stamp,
    body: ObjectRef,
    seed: u64,
    id: u64,
    revision: u64,
    filled: f32,
}

impl Mark {
    fn layer(&self) -> u64 {
        (self.filled * 16.0) as u64
    }
}

#[derive(Default)]
pub(crate) struct Tracks {
    marks: VecDeque<Mark>,
    next: u64,
}

impl Tracks {
    pub(crate) fn press(&mut self, body: ObjectRef, seed: u64, foot: Foot) {
        let Foot { dir, forward, left, force } = foot;
        self.insert(body, seed, Stamp { dir, forward, profile: Profile::Boot { left }, force });
        if trace() {
            info!(
                "snow: step {} {} force {:.2} dir {:.9} {:.9} {:.9}",
                self.next,
                if foot.left { "left" } else { "right" },
                foot.force,
                foot.dir.x,
                foot.dir.y,
                foot.dir.z
            );
        }
    }

    fn insert(&mut self, body: ObjectRef, seed: u64, stamp: Stamp) -> u64 {
        if self.marks.len() >= MAX_TRACKS {
            self.marks.pop_front();
        }
        self.next = self.next.wrapping_add(1);
        self.marks.push_back(Mark { stamp, body, seed, id: self.next, revision: self.next, filled: 0.0 });
        self.next
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.marks.len()
    }

    /// The GPU weather probe measures the snow shaft *here*. Never apply
    /// it to a different valley or a previous planet. Rebuild a tile only
    /// when enough powder has fallen to change a tread visibly.
    pub(crate) fn snowfall(&mut self, body: ObjectRef, seed: u64, at: DVec3, radius: f64, mm: f32) {
        if !(mm > 0.0 && mm.is_finite()) {
            return;
        }
        let range2 = (120.0 / radius).powi(2);
        self.marks.retain_mut(|m| {
            if m.body != body || m.seed != seed || m.stamp.dir.distance_squared(at) > range2 {
                return true;
            }
            let old = m.layer();
            m.filled += mm / (43.0 * m.stamp.force.max(0.35));
            if trace() && old != m.layer() {
                info!("snow: fresh powder on step {} layer {}/16", m.id, m.layer().min(16));
            }
            m.filled < 1.0
        });
    }

    /// Rebuild only when this tile's marks change. The guard band is wider
    /// than the scattering at the toe, so a sole can cross two tile edges.
    pub(super) fn nearby(&self, body: ObjectRef, seed: u64, key: TileKey, radius: f64, shape: DVec3) -> (u64, Vec<Print>) {
        let center = key.center_dir();
        let (u, v, side) = key.uv_rect();
        let inv_scale = 1.0 / shape.min_element().max(0.01);
        let mut prints = Vec::new();
        let mut axes = None;
        let mut revision: u64 = 0;
        for m in self.marks.iter().rev() {
            if m.body != body || m.seed != seed {
                continue;
            }
            let bounds = m.stamp.profile.bounds();
            let reach = side * 1.52 * radius + ((bounds.x + bounds.y) as f64 + 0.02) * inv_scale;
            let at = m.stamp.dir;
            if (at - center).length_squared() * radius * radius > reach * reach {
                continue;
            }
            let up = (at / shape).normalize();
            let f = m.stamp.forward;
            let along = (f - up * up.dot(f)).normalize_or(up.any_orthonormal_vector());
            let across = up.cross(along);
            let origin = ((at - center) * radius).as_vec3();
            // Reject marks in the circumscribing disk but outside the tile.
            let (du, dv) = *axes.get_or_insert_with(|| {
                let axis = |x: f64, y: f64| ((key.face.uv_to_dir(x, y) - center) * radius).as_vec3();
                let zero = axis(u, v);
                (axis(u + side, v) - zero, axis(u, v + side) - zero)
            });
            // Project the rotated footprint on each edge normal. A blanket
            // margin would schedule several needless jobs per tiny moon tile.
            let longitudinal = (along / shape).as_vec3();
            let lateral = (across / shape).as_vec3();
            let limit = |edge: Vec3, other: Vec3| {
                let n = other.cross(center.as_vec3()).normalize_or_zero();
                let reach = (bounds.y + 0.009) * n.dot(longitudinal).abs() + (bounds.x + 0.011) * n.dot(lateral).abs();
                origin.dot(n).abs() > 0.5 * edge.dot(n).abs() + reach
            };
            if limit(du, dv) || limit(dv, du) {
                continue;
            }
            let sign = if matches!(m.stamp.profile, Profile::Boot { left: false }) { -1.0 } else { 1.0 };
            // Remove radial displacement before projecting. On a flattened
            // world the ellipsoid normal and the radius can differ enough to
            // slide a print many metres on a high mountain.
            let tangent = |axis: DVec3| (axis * shape - at * at.dot(axis * shape)).as_vec3();
            prints.push(Print {
                origin,
                along: tangent(along),
                outside: tangent(across) * sign,
                profile: m.stamp.profile,
                bounds,
                spacing: m.stamp.profile.spacing(),
                force: m.stamp.force * (1.0 - m.layer() as f32 / 16.0),
                scatter: (m.id % 257) as f32 * 2.39996,
            });
            revision = revision.wrapping_mul(0x100000001b3) ^ (m.revision << 4 | m.layer());
            if prints.len() == 48 {
                break;
            }
        }
        (if prints.is_empty() { 0 } else { revision.max(1) }, prints)
    }
}

/// A wheel or a sliding edge. Extend a straight rut in place so one metre
/// costs one mark, independent of frame rate. Break at lift off or a turn.
#[derive(Clone, Copy, Default)]
pub(crate) struct Trail {
    segment: Option<Segment>,
}

#[derive(Clone, Copy)]
struct Segment {
    body: ObjectRef,
    seed: u64,
    start: DVec3,
    last: DVec3,
    id: Option<u64>,
}

impl Trail {
    pub fn end(&mut self) {
        self.segment = None;
    }

    pub fn drag(&mut self, tracks: &mut Tracks, surface: SnowSurface, spot: Spot, width: f32, force: f32) -> bool {
        self.extend(tracks, surface.body, surface.terrain.proc.seed, surface.shape * surface.terrain.radius, spot.dir, width, force)
    }

    fn extend(&mut self, tracks: &mut Tracks, body: ObjectRef, seed: u64, scale: DVec3, at: DVec3, width: f32, force: f32) -> bool {
        let start = Segment { body, seed, start: at, last: at, id: None };
        let s = self.segment.get_or_insert(start);
        let delta = (at - s.last) * scale;
        let moved = delta.length();
        if s.body != body || s.seed != seed || moved > 2.5 {
            // A reset can land at the same coordinates on another world.
            *s = start;
            return false;
        }
        let width = width.clamp(0.014, 1.5);
        if moved < (width as f64 * 1.6).clamp(0.038, 0.16) {
            return false;
        }
        let old = (s.last - s.start) * scale;
        let chord = old + delta;
        let tolerance = (width as f64 * 0.42).clamp(0.008, 0.075);
        let join = old.dot(delta) > 0.0 && chord.length_squared() <= 1.6 * 1.6
            && old.cross(chord).length_squared() < tolerance * tolerance * chord.length_squared();
        let previous = s.id.filter(|_| join).and_then(|id| {
            tracks.marks.iter_mut().rev().find(|m| {
                m.id == id && m.body == body && m.seed == seed && m.layer() == 0
                    && matches!(m.stamp.profile, Profile::Pad { half, .. } if (half.x - width).abs() < width * 0.25)
            })
        });
        if previous.is_none() {
            s.start = s.last;
        }
        let forward = (at - s.start) * scale;
        let half = Vec2::new(width, width + forward.length() as f32 * 0.5);
        let stamp = Stamp {
            dir: (at + s.start).normalize_or(at),
            forward,
            force,
            profile: Profile::Pad { half, bevel: width },
        };
        s.id = Some(if let Some(m) = previous {
            tracks.next = tracks.next.wrapping_add(1);
            // Keep the random grain at the lip fixed while extending it.
            m.revision = tracks.next;
            m.stamp = stamp;
            m.id
        } else {
            tracks.insert(body, seed, stamp)
        });
        s.last = at;
        true
    }
}

#[derive(Clone, Copy)]
pub(super) struct Print {
    pub origin: Vec3,
    pub along: Vec3,
    pub outside: Vec3,
    pub force: f32,
    profile: Profile,
    pub bounds: Vec2,
    pub spacing: f32,
    scatter: f32,
}

impl Print {
    pub fn coords(&self, p: Vec3) -> Vec2 {
        let rel = p - self.origin;
        Vec2::new(rel.dot(self.outside), rel.dot(self.along))
    }

    /// Signed distance to a rounded rectangle in sole coordinates, in metres.
    fn pad(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
        let q = Vec2::new(x.abs() - w + r, y.abs() - h + r);
        q.max(Vec2::ZERO).length() + q.max_element().min(0.0) - r
    }

    /// Change in height and how hard the snow was packed. The waist is
    /// narrower on the arch side. The heel and forefoot have separate lugs.
    /// A soft outer lip displaces powder without leaving a cookie cutter rim.
    pub fn imprint(&self, p: Vec2) -> Vec2 {
        let (x, y) = (p.x, p.y);
        if let Profile::Pad { half, bevel } = self.profile {
            let d = Self::pad(x, y, half.x, half.y, bevel);
            let edge = half.min_element().clamp(0.018, 0.072);
            let crumb = (x * 152.0 + self.scatter).sin() * (y * 106.0).cos();
            let ridge = 1.0 - ramp(0.0, 0.39 * edge, (d - edge * 0.26 + 0.002 * crumb).abs());
            let packed = (1.0 - ramp(-0.48 * edge, 0.16 * edge, d)) * self.force;
            let lip = ridge * self.force * (0.008 + 0.003 * crumb);
            return Vec2::new(lip - 0.043 * packed, (packed * 0.83).clamp(0.0, 1.0));
        }
        let waist = 1.0 - ramp(0.0, 0.06, (y + 0.036).abs());
        let toe = ramp(0.085, 0.157, y);
        let width = 0.056 + 0.009 * ramp(-0.06, 0.06, y) - 0.014 * waist - 0.008 * toe;
        let side = x - 0.011 * waist + 0.006 * toe;
        let mut d = Self::pad(side, y - 0.006, width, 0.15, if y > 0.0 { 0.052 } else { 0.035 });
        let crumb = (321.0 * x + 182.0 * y + self.scatter).sin() * (159.0 * x - 255.0 * y).cos();
        let clump = (x * 88.0 + y * 103.0 - self.scatter).cos();
        d += 0.0024 * crumb + 0.0023 * clump;
        let rim = (1.0 - ramp(0.001, 0.023, (d - 0.012).abs())) * (0.0085 + 0.004 * crumb + 0.003 * clump);
        let sole = 1.0 - ramp(-0.022, 0.014, d);
        let heel = 1.0 - ramp(-0.077, -0.052, y);
        let ball = ramp(-0.035, 0.014, y);
        let load = (0.46 + 0.54 * heel + 0.48 * ball) * (1.0 - 0.20 * toe);
        let chevron = (y + side.abs() * 0.48) * 214.0;
        let tread = ramp(-0.30, 0.68, chevron.sin()) * (1.0 - ramp(0.029, 0.040, side.abs()));
        let block = ramp(-0.35, 0.66, (y * 252.0 - x * 68.0).cos()) * ramp(0.035, 0.045, side.abs());
        let grooves = (tread + block) * (heel + ball) * (1.0 - ramp(-0.016, -0.005, d));
        let pack = load * sole * self.force;
        let depth = (0.043 * pack - 0.008 * grooves * self.force).max(0.0);
        Vec2::new(rim * self.force - depth, (pack - grooves * self.force * 0.25).clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_boot_reaches_both_tiles_and_only_its_own_world() {
        let mut tracks = Tracks::default();
        let radius = 6_378_137.0;
        let world = ObjectRef::Body(4);
        let shape = DVec3::new(1.0, 0.9966, 1.0);
        let k = TileKey { face: CubeFace::PosY, level: 20, col: 657821, row: 412389 };
        let (u, v, s) = k.uv_rect();
        let dir = k.face.uv_to_dir(u + s, v + 0.5 * s);
        let foot = Foot { dir, forward: DVec3::X, left: false, force: 1.0 };
        tracks.press(world, 42, foot);
        for tile in [k, TileKey { col: k.col + 1, ..k }, k.parent().unwrap()] {
            let (_, p) = tracks.nearby(world, 42, tile, radius, shape);
            assert_eq!(p.len(), 1);
            let pos = (dir * (radius + 3700.0) - tile.center_dir() * radius).as_vec3();
            assert!(p[0].coords(pos).length() < 0.0005, "foot moved at altitude");
        }
        assert!(tracks.nearby(world, 17, k, radius, shape).1.is_empty());
        assert!(tracks.nearby(ObjectRef::Body(8), 42, k, radius, shape).1.is_empty());
        assert!(tracks.nearby(world, 42, TileKey { row: k.row + 4, ..k }, radius, shape).1.is_empty());
    }

    #[test]
    fn sole_has_a_heel_a_raised_arch_and_a_lip_of_loose_snow() {
        let profile = Profile::Boot { left: true };
        let boot = Print {
            origin: Vec3::ZERO, along: Vec3::Y, outside: Vec3::X, force: 1.0, scatter: 0.0,
            profile, bounds: profile.bounds(), spacing: profile.spacing(),
        };
        let mark = |x, y| boot.imprint(Vec2::new(x, y));
        assert!(mark(0.0, -0.095).x < -0.032);
        assert!(mark(0.0, 0.068).x < -0.030);
        assert!(mark(0.0, -0.045).x > -0.027);
        assert!(mark(0.076, 0.067).x > 0.002);
        assert_eq!(mark(0.14, 0.1), Vec2::ZERO);
        assert!(mark(-0.042, -0.035).y < mark(0.042, -0.035).y);
    }

    #[test]
    fn new_snow_gradually_buries_only_local_steps_and_leaves_distant_steps_untouched() {
        let key = TileKey { face: CubeFace::PosY, level: 20, col: 524288, row: 524288 };
        let mut tracks = Tracks::default();
        let body = ObjectRef::Body(3);
        let foot = Foot { dir: key.center_dir(), forward: DVec3::Z, left: true, force: 1.0 };
        let radius = 6_378_137.0;
        let sample = |tracks: &Tracks| tracks.nearby(body, 4, key, radius, DVec3::ONE);
        tracks.press(body, 4, foot);
        let first = sample(&tracks);
        tracks.snowfall(body, 4, -foot.dir, radius, 90.0);
        tracks.snowfall(body, 5, foot.dir, radius, 90.0);
        tracks.snowfall(body, 4, foot.dir, radius, 0.1);
        assert_eq!(sample(&tracks).0, first.0);
        tracks.snowfall(body, 4, foot.dir, radius, 21.5);
        let soft = sample(&tracks);
        assert_ne!(soft.0, first.0);
        assert_eq!(soft.1[0].force, 0.5);
        tracks.snowfall(body, 4, foot.dir, radius, 22.0);
        assert!(tracks.is_empty());
    }

    #[test]
    fn dense_tracks_are_bounded() {
        let mut tracks = Tracks::default();
        let key = TileKey { face: CubeFace::PosZ, level: 20, row: 500000, col: 20000 };
        let world = ObjectRef::Body(4);
        let foot = Foot { dir: key.center_dir(), forward: DVec3::Y, left: true, force: 1.0 };
        for _ in 0..500 {
            tracks.press(world, 0, foot);
        }
        assert_eq!(tracks.marks.len(), MAX_TRACKS);
        let (_, marks) = tracks.nearby(world, 0, key, 6.0e6, DVec3::ONE);
        assert_eq!(marks.len(), 48);
    }

    #[test]
    fn a_wheel_extends_one_groove_but_cannot_join_across_an_ollie_or_teleport() {
        let world = ObjectRef::Body(4);
        let key = TileKey { face: CubeFace::PosZ, level: 20, row: 524288, col: 524288 };
        let r = 6_378_137.0;
        let d = key.center_dir();
        let mut trail = Trail::default();
        let mut tracks = Tracks::default();
        let at = |x: f64| (d * r + DVec3::X * x).normalize();
        let roll = |trail: &mut Trail, t: &mut Tracks, x| trail.extend(t, world, 7, DVec3::splat(r), at(x), 0.017, 0.7);
        let sample = |t: &Tracks, x| {
            let (revision, marks) = t.nearby(world, 7, key, r, DVec3::ONE);
            let packed = marks.iter().any(|p| p.imprint(p.coords(((at(x) - d) * r).as_vec3())).x < -0.015);
            (revision, packed)
        };
        assert!(!roll(&mut trail, &mut tracks, 0.0));
        assert!(roll(&mut trail, &mut tracks, 0.05));
        let first = sample(&tracks, 0.03);
        for i in 2..=20 {
            assert!(roll(&mut trail, &mut tracks, i as f64 * 0.05));
        }
        assert_eq!(tracks.len(), 1);
        assert_ne!(first.0, sample(&tracks, 0.99).0);
        for i in 0..=100 {
            assert!(sample(&tracks, i as f64 / 100.0).1);
        }
        trail.end();
        roll(&mut trail, &mut tracks, 1.95);
        roll(&mut trail, &mut tracks, 2.05);
        assert!(!sample(&tracks, 1.50).1);
        assert!(sample(&tracks, 2.0).1);
        assert!(!roll(&mut trail, &mut tracks, -2.0));
        assert_eq!(tracks.len(), 2);
    }

    #[test]
    fn a_trail_resets_even_at_matching_coordinates_on_a_new_world() {
        let mut tracks = Tracks::default();
        let mut trail = Trail::default();
        let mut roll = |body, seed, metres: f64| {
            let at = DVec3::new(metres, 0.0, 1000.0).normalize();
            trail.extend(&mut tracks, ObjectRef::Body(body), seed, DVec3::splat(1000.0), at, 0.02, 0.7)
        };
        assert!(!roll(4, 7, 0.0));
        assert!(roll(4, 7, 0.1));
        assert!(!roll(5, 7, 0.2));
        assert!(roll(5, 7, 0.3));
        assert!(!roll(5, 8, 0.4));
        assert_eq!(tracks.len(), 2);
    }

    #[test]
    fn pads_turn_with_the_object_cross_tile_edges_and_fill_with_fresh_snow() {
        let (t, _) = test_patch(1.0);
        let key = TileKey { face: CubeFace::PosZ, level: 18, col: 131072, row: 131072 };
        let (u, v, side) = key.uv_rect();
        let d = key.face.uv_to_dir(u + side - side * 0.01, v + side * 0.5);
        let surface = SnowSurface { body: ObjectRef::Body(6), terrain: &t, shape: DVec3::ONE };
        let mut tracks = Tracks::default();
        let at = surface.at(d * t.radius).unwrap();
        surface.pad(&mut tracks, at, DVec3::X, Vec2::new(0.21, 1.2), 0.07, 1.5);
        for k in [key, TileKey { col: key.col + 1, ..key }] {
            let (_, marks) = tracks.nearby(surface.body, t.proc.seed, k, t.radius, surface.shape);
            assert_eq!(marks.len(), 1);
            let p = marks[0];
            assert!(p.imprint(p.coords(p.origin + Vec3::X * 0.9)).x < -0.05);
            assert_eq!(p.imprint(p.coords(p.origin + Vec3::Y * 0.5)), Vec2::ZERO);
        }
        tracks.snowfall(surface.body, t.proc.seed, d, t.radius, 50.0);
        assert!(!tracks.is_empty());
        tracks.snowfall(surface.body, t.proc.seed, d, t.radius, 20.0);
        assert!(tracks.is_empty());
    }
}
