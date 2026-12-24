//! Contacts for actors whose own flight controller resolves the collision.
//! Sweep in the rotating body frame before touchdown discards the velocity.
//! No previous-frame position survives a warp, body resize or camera cut.

use super::{DVec3, Impact, Kind, ObjectRef, Sample, SystemBody, Terrain, emit, sample};

/// Radial support in drawn metres for controllers that ride the sea. Keep
/// the loaded terrain level, since pilots and the hero use it when moving
/// between terrain tiles. A receding tide can expose the bed below datum.
#[derive(Clone, Copy)]
pub(crate) struct Support {
    pub radial: f64,
    pub level: u8,
    pub afloat: bool,
    pub ice: bool,
}

impl Support {
    pub fn ground(self) -> (f64, Option<u8>) { (self.radial, Some(self.level)) }
}

fn contact_level(bed: f64, water: f64, scale: f64, freeboard: Option<f32>) -> (f64, bool) {
    let afloat = (water - bed) * scale >= 0.001;
    let height = if afloat { water * scale + f64::from(freeboard.unwrap_or(0.)) } else { bed * scale };
    (height, afloat)
}

/// Same column, tide and near-surface wave field as ocean::sample. These
/// controllers carry a BodyInfo (drawn radius and axial scales) instead of
/// a SystemBody. Reuse the native terrain result on inactive planets.
pub(crate) fn support(radius: f64, shape: DVec3, terrain: Option<&Terrain>, local: DVec3) -> Option<Support> {
    let t = terrain?;
    let sea = t.sea.as_deref()?;
    let dir = (local / shape).try_normalize()?;
    let (bed, level) = t.ground_sample(dir)?;
    if bed > sea.tide.shelf() || !t.admits_sea(dir) { return None; }
    let k = (dir * shape).length();
    let cover = sea.ice_cover();
    let freeboard = (cover.fraction >= 0.935 && !sea.fractures.open(dir * radius)).then(|| cover.freeboard());
    let water = if freeboard.is_some() { sea.tide.level(dir) } else { sea.field(bed, dir * radius, 0.).0 };
    let (height, afloat) = contact_level(bed, water, k * radius / t.radius, freeboard);
    Some(Support { radial: radius * k + height, level, afloat, ice: afloat && freeboard.is_some() })
}

pub(crate) struct Pass {
    /// Lowest support point at the start and end of the tick in drawn metres.
    pub from: DVec3,
    pub to: DVec3,
    pub velocity: DVec3,
    pub mass_kg: f32,
    pub radius_m: f32,
}

/// Closest approach to the underlying ellipsoid, expressed as a fraction
/// along the segment. A fast chord can start AND finish outside the sea.
fn closest(a: DVec3, b: DVec3) -> f64 {
    let d = b - a;
    (-a.dot(d) / d.length_squared().max(1e-20)).clamp(0., 1.)
}

impl Pass {
    /// `stopped` marks contact at the controller's last legal position.
    /// The swept endpoint can be exactly on the surface.
    pub(crate) fn sweep(&self, b: &SystemBody, t: &Terrain, stopped: bool, events: &mut Vec<Impact>) {
        if b.gone || self.velocity.length_squared() < 0.36 || t.sea.is_none() { return; }
        let a = b.from_shape(self.from);
        let z = b.from_shape(self.to);
        let mid = closest(a, z);
        // Cheap rejection for high flight. Never march from orbit or query
        // the far side of an unloaded planet for a low pass.
        if a.lerp(z, mid).length() - b.radius_m > 512. * b.scale().max(1.) { return; }
        self.trace(b.obj, mid, stopped, |p| sample(b, t, p), events);
    }

    fn trace(&self, body: ObjectRef, mid: f64, stopped: bool, query: impl Fn(DVec3) -> Option<Sample>, events: &mut Vec<Impact>) {
        let distance = self.to.distance(self.from);
        let speed = self.velocity.length();
        let r = self.radius_m as f64;
        // Use fewer, broader pressure footprints at high speed. Emitting
        // seven independent shocks per tick at 580 m/s saturated the pulse
        // pool before the diver could actually hit the surface.
        let spacing = (2.4 * r + 0.14 * speed.sqrt()).clamp(1.6, 24.);
        let minimum_down = 0.45 + 0.025 * speed;
        let mut last = query(self.from);
        let mut prev = self.from;
        let mut collided = false;
        let mut start = 0.;
        for end in [mid, 1.] {
            if end <= start { continue; }
            let count = (distance * (end - start) / spacing).ceil().clamp(1., 8.) as usize;
            let interval = distance * (end - start) / count as f64;
            for i in 1..=count {
                let u = start + (end - start) * (i as f64 / count as f64);
                let point = self.from.lerp(self.to, u);
                let now = query(point);
                if let Some(s) = now {
                    let up = point.normalize_or(DVec3::Y);
                    let down = -self.velocity.dot(up);
                    // Skimming a row of crests leaves a continuous trail. A
                    // plunge, even at a shallow angle, cuts a distinct cavity.
                    let plunge = down.abs() > minimum_down;
                    let mut hit = None;
                    if let Some(old) = last && (old.depth_m > 0.) != (s.depth_m > 0.)
                        && let Some((p, water)) = crossing(prev, point, old, s, &query) {
                        let entering = s.depth_m > 0.;
                        let inward = -self.velocity.dot(p.normalize_or(up));
                        if entering == (inward > 0.) && inward.abs() > minimum_down {
                            hit = Some((if entering { Kind::Entry } else { Kind::Exit }, p, water));
                        }
                    }
                    if stopped && end == 1. && i == count && !collided && hit.is_none() && down > 0.45
                        && s.depth_m >= -0.02 - if s.liquid.ice >= 0.935 { 0.14 } else { 0. }
                        && (plunge || down > 4.) {
                        hit = Some((Kind::Entry, point, s));
                    }
                    if let Some((kind, p, water)) = hit {
                        collided = true;
                        emit(events, Impact {
                            kind, body, point: p + p.normalize_or(up) * water.depth_m,
                            velocity: self.velocity - water.velocity_mps, mass_kg: self.mass_kg, radius_m: self.radius_m,
                        });
                    } else if !collided && distance > 1e-5 {
                        self.wake(body, point, s, up, interval, events);
                    }
                }
                prev = point;
                last = now;
            }
            start = end;
        }
    }

    fn wake(&self, body: ObjectRef, point: DVec3, s: Sample, up: DVec3, interval: f64, events: &mut Vec<Impact>) {
        let r = self.radius_m as f64;
        let lateral = self.velocity - up * self.velocity.dot(up);
        let speed = lateral.length();
        if speed < 0.7 || s.depth_m > 3. * r || s.liquid.ice >= 0.935 { return; }
        let gap = (-s.depth_m).max(0.);
        // Couple only the air entrained by the moving object while clear
        // of the water. A shallow pass spreads over a wider footprint as
        // height increases. In vacuum only direct contact drives the wake.
        let rho = s.liquid.air_kg_m3 as f64;
        let q = 0.5 * rho * speed * speed;
        let reach = (r * (1. + (q / 45.).sqrt())).min(70.);
        if gap >= reach { return; }
        // The air accelerated along this length of path has mass rho*A*dx.
        // Weight each packet by its swept length so a shorter render tick
        // doesn't pump extra energy into a low pass. Direct immersion loads
        // a denser fluid. Neither can transfer more than the body's mass.
        let along = interval * speed / self.velocity.length();
        let volume = std::f64::consts::PI * r * r * along;
        let direct = (s.depth_m / (0.2 * r)).clamp(0., 1.);
        let air = rho * (1. - gap / reach).powi(2);
        let mass = (volume * (air + direct * (s.liquid.density_kg_m3 as f64 - air))).min(self.mass_kg as f64);
        if mass < 1e-5 { return; }
        // The approach speed belongs only to the entry, never to the wake.
        let footprint = (r + gap * 0.11).hypot(along * 0.34);
        emit(events, Impact {
            kind: Kind::Wake, body, point: point + up * s.depth_m,
            velocity: lateral - s.velocity_mps,
            mass_kg: mass as f32, radius_m: footprint as f32,
        });
    }
}

/// Refine on the actual moving water surface. A dry or unloaded sample
/// between two wet queries invalidates that bracket.
fn crossing(mut a: DVec3, mut b: DVec3, mut first: Sample, mut last: Sample, query: impl Fn(DVec3) -> Option<Sample>) -> Option<(DVec3, Sample)> {
    for _ in 0..6 {
        let t = first.depth_m / (first.depth_m - last.depth_m);
        let p = a.lerp(b, t.clamp(0., 1.));
        let s = query(p)?;
        if s.depth_m.abs() < 0.003 { return Some((p, s)); }
        if (first.depth_m > 0.) == (s.depth_m > 0.) {
            (a, first) = (p, s);
        } else {
            (b, last) = (p, s);
        }
    }
    Some(if first.depth_m.abs() < last.depth_m.abs() { (a, first) } else { (b, last) })
}

/// The draw's coarse laser march can end several metres past the sea.
/// Refine along the ray against the same wave field, keeping the beam
/// within its actual range. No intersection when aiming into empty air.
pub(crate) fn beam(
    from: DVec3, dir: DVec3, mut distance: f64, range: f64,
    query: impl Fn(DVec3) -> Option<Sample>,
) -> Option<(f64, Sample)> {
    for _ in 0..6 {
        let at = from + dir * distance;
        let s = query(at)?;
        let incidence = -dir.dot(s.normal);
        if incidence <= 0.001 { return None; }
        if s.depth_m.abs() < 0.015 { return Some((distance, s)); }
        distance -= s.depth_m * at.normalize_or(DVec3::Y).dot(s.normal) / incidence;
        if !(0.0..=range).contains(&distance) { return None; }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use se_core::liquid::Liquid;

    fn pass(from: DVec3, to: DVec3) -> Pass {
        Pass { from, to, velocity: (to - from) * 60., mass_kg: 95., radius_m: 0.34 }
    }

    fn water(depth_m: f64) -> Sample {
        Sample {
            level_m: 0., depth_m, column_m: 120., velocity_mps: DVec3::Y * 1.5, normal: DVec3::Z,
            pressure_pa: 101325., foam: 0., liquid: Liquid::default(),
        }
    }

    fn run(p: &Pass, stopped: bool, query: impl Fn(DVec3) -> Option<Sample>) -> Vec<Impact> {
        let mut events = vec![];
        p.trace(ObjectRef::Body(1), closest(p.from, p.to), stopped, query, &mut events);
        events
    }

    #[test]
    fn ocean_dive_finds_contact_between_ticks_before_velocity_is_zeroed() {
        let r = 6_371_000.;
        let p = pass(DVec3::Z * (r + 380.), DVec3::new(60., 0., r - 120.));
        let events = run(&p, true, |x| Some(water(r + 1.75 - x.z)));
        let hits: Vec<_> = events.iter().filter(|e| e.kind == Kind::Entry).collect();
        assert_eq!(hits.len(), 1);
        assert!((hits[0].point - p.from.lerp(p.to, 378.25 / 500.)).length() < 0.001);
        assert_eq!(hits[0].velocity, p.velocity - 1.5 * DVec3::Y);
        assert_eq!(hits[0].mass_kg, p.mass_kg);
        assert_eq!(hits[0].radius_m, p.radius_m);
    }

    #[test]
    fn ocean_both_ends_airborne_on_a_small_body() {
        // Closest approach inside the liquid, halfway between two probes.
        let p = pass(DVec3::new(-86., 0., 99.9), DVec3::new(6., 0., 99.9));
        let events = run(&p, false, |x| Some(water(100. - x.length())));
        let mut hits = events.iter().filter(|e| e.kind != Kind::Wake);
        let (entry, exit) = (hits.next().unwrap(), hits.next().unwrap());
        assert_eq!((entry.kind, exit.kind), (Kind::Entry, Kind::Exit));
        assert!(entry.point.x < -4. && exit.point.x > 4.);
        assert!(hits.next().is_none());
    }

    #[test]
    fn ocean_fast_level_flight_trails_the_hull_only_near_water() {
        let p = pass(DVec3::Z * 6_371_003., DVec3::new(40., 0., 6_371_003.));
        let wake = run(&p, false, |_| Some(water(-3.)));
        assert!(wake.len() > 1 && wake.len() <= 8);
        assert!(wake.iter().all(|e| e.kind == Kind::Wake && e.point.z == 6_371_000.));
        assert!(wake.windows(2).all(|w| w[0].point.x < w[1].point.x));
        let higher = run(&p, false, |_| Some(water(-14.)));
        assert!(higher[0].mass_kg < wake[0].mass_kg);
        assert!(run(&p, false, |_| Some(water(-130.))).is_empty());
        let mut vacuum = water(-1.);
        vacuum.liquid.air_kg_m3 = 0.;
        assert!(run(&p, false, |_| Some(vacuum)).is_empty());
        vacuum.depth_m = 0.2;
        assert!(!run(&p, false, |_| Some(vacuum)).is_empty());
    }

    #[test]
    fn ocean_wake_energy_follows_swept_air_mass_not_tick_count() {
        let from = DVec3::Z * 6_371_003.;
        let mut p = pass(from, from + DVec3::X * (580. / 60.));
        let whole = run(&p, false, |_| Some(water(-3.)));
        assert!((2..=3).contains(&whole.len()));
        p.to = p.from.lerp(p.to, 0.5);
        let half = run(&p, false, |_| Some(water(-3.)));
        let kg = |events: &[Impact]| events.iter().map(|e| e.mass_kg).sum::<f32>();
        assert!((kg(&whole) - 2. * kg(&half)).abs() < 0.001);
        let dive = pass(from, from + DVec3::new(0.1, 0., -18.));
        let hits = run(&dive, true, |p| Some(water(6_371_000. - p.z)));
        assert_eq!(hits.iter().filter(|e| e.kind == Kind::Entry).count(), 1);
        assert!(hits.iter().filter(|e| e.kind == Kind::Wake).all(|e| e.velocity.z.abs() < 1.));
    }

    #[test]
    fn ocean_beam_stops_at_the_wave_only_within_range() {
        let from = 6_371_100. * DVec3::Z;
        let query = |p: DVec3| Some(water(6_371_002. - p.z));
        let dir = DVec3::new(0.6, 0., -0.8);
        let (distance, _) = beam(from, dir, 130., 3000., query).unwrap();
        assert!((distance - 122.5).abs() < 0.001);
        assert!(beam(from, dir, 120., 120., query).is_none());
        assert!(beam(from, -dir, 130., 3000., query).is_none());
        assert!(beam(from, dir, 130., 3000., |_| None).is_none());
    }

    #[test]
    fn ocean_contact_recedes_to_the_bed_or_rides_the_live_surface() {
        assert_eq!(contact_level(-30., -2.0, 1.25, None), (-2.5, true));
        assert_eq!(contact_level(-1.5, -2.0, 1.25, None), (-1.875, false));
        assert_eq!(contact_level(1., 2.5, 0.5, None), (1.25, true));
        assert_eq!(contact_level(-3., 2., 2.0, Some(0.125)), (4.125, true));
        assert_eq!(contact_level(-1., -2., 2.0, Some(0.125)), (-2., false));
    }

    #[test]
    fn ocean_controller_floor_in_trough_and_dry_or_missing_ground() {
        let p = pass(DVec3::Z * 1020., DVec3::Z * 1000.);
        let trough = |x: DVec3| Some(water(999. - x.z));
        assert!(run(&p, false, trough).is_empty());
        // Crossing the old mean surface alone cannot create an impact.
        assert!(run(&p, true, trough).is_empty());
        let hit = pass(p.from, DVec3::Z * 999.);
        let e = run(&hit, true, trough);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].kind, Kind::Entry);
        assert_eq!(e[0].point.z, 999.);
        assert!(run(&p, true, |_| None).is_empty());
        let coast = run(&p, false, |x| ((x.z - 1008.).abs() > 0.01).then(|| water(1008. - x.z)));
        assert!(coast.is_empty());
    }
}
