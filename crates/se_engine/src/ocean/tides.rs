//! Equilibrium tide. The missing monopole and dipole are the potential
//! offset and the free fall of the whole planet. Neither moves its ocean.
use super::*;
use bevy::math::DMat3;
use se_core::rotation::{RotationLock, RotationModel};

#[derive(Clone, Copy, Debug)]
pub(super) struct Tide {
    tensor: DMat3,
    pub range: f64,
    pub sources: u32,
    pub unconstrained: f64,
    pub permanent: f64,
    pub response: f64,
}

impl Default for Tide {
    fn default() -> Self { Self { tensor: DMat3::ZERO, range: 0., sources: 0, unconstrained: 0., permanent: 0., response: 1. } }
}

impl Tide {
    fn pull(&mut self, direction: DVec3, amplitude: f64) {
        if !amplitude.is_finite() || amplitude < 1e-6 { return; }
        let d = direction;
        let dyad = DMat3::from_cols(d * d.x, d * d.y, d * d.z);
        self.tensor += (dyad * 1.5 - DMat3::IDENTITY * 0.5) * amplitude;
        self.range += amplitude;
        self.sources += 1;
    }
    // A synchronously locked body already carries the mean equilibrium
    // figure in its radius and terrain datum. Remove that static quadrupole
    // before bounding the forcing. The difference retains eccentricity,
    // libration, motion of the other bodies and changes to the live orbit.
    fn synchronous(&mut self, dir: DVec3, amplitude: f64, permanent: f64) {
        if !permanent.is_finite() || permanent <= 0. {
            self.pull(dir, amplitude);
            return;
        }
        let mut live = Self::default();
        let mut reference = Self::default();
        live.pull(dir, amplitude);
        reference.pull(DVec3::X, permanent);
        let residual = live.tensor - reference.tensor;
        self.tensor += residual;
        // For a traceless symmetric tensor the spectral radius cannot
        // exceed sqrt(2/3) times its Frobenius norm.
        let norm = residual.x_axis.length_squared() + residual.y_axis.length_squared()
            + residual.z_axis.length_squared();
        self.range += (norm * (2. / 3.)).sqrt();
        self.permanent += permanent;
        self.sources += 1;
    }

    fn respond(&mut self, gravity: f32, radius: f64, depth: f32) {
        self.unconstrained = self.range;
        self.response = solid_response(gravity as f64, radius);
        self.range *= self.response;
        self.tensor *= self.response;
        // Linear theory breaks down near a Roche encounter. Retain a
        // margin for breakers on the meshed shelf. Ease toward the maximum
        // without a kink in the vertical speed or phase of the cycle.
        let cap = (depth as f64 * 0.18).min(0.008 * radius).clamp(0.3, super::SHELF_M - 8.);
        let shoulder = 0.5 * cap;
        if self.range > shoulder {
            let height = shoulder * (1. + ((self.range - shoulder) / shoulder).tanh());
            self.tensor *= height / self.range;
            self.range = height;
        }
    }

    pub fn gradient(self, up: DVec3) -> DVec3 {
        let v = self.tensor * up;
        (v - up * v.dot(up)) * 2.
    }

    pub fn shelf(self) -> f64 { (self.range + 8.).clamp(12., super::SHELF_M) }

    // Six independent entries of the quadrupole. Reconstruct its value
    // on the full sphere so the horizon does not rise as the eye moves.
    pub(super) fn coefficients(self) -> [Vec4; 2] {
        let m = self.tensor;
        [DVec3::new(m.x_axis.x, m.y_axis.y, m.z_axis.z).as_vec3().extend(0.),
            (2. * DVec3::new(m.x_axis.y, m.y_axis.z, m.z_axis.x)).as_vec3().extend(0.)]
    }

    pub fn level(self, up: DVec3) -> f64 { up.dot(self.tensor * up) }
    pub fn flow(self, up: DVec3, g: f32, depth: f32) -> DVec3 {
        // Gradient of the equilibrium bulge times the long-wave admittance.
        (self.gradient(up) * (g as f64 / depth.clamp(4., 150.) as f64).sqrt()).clamp_length_max(6.)
    }
}

/// Height relative to a deforming bed. For a homogeneous elastic sphere,
/// 1 + k2 - h2 = A/(1+A), with A = 19 shear / (2 rho g R). The engine
/// has mass and radius but no seismic profile. Interpolate estimated
/// effective rigidities for ice dominated and rocky interiors by density.
fn solid_response(g: f64, radius: f64) -> f64 {
    let rho = 3. * g / (4. * std::f64::consts::PI * se_core::units::G * radius.max(1.));
    let rock = smooth(2150., 4100., rho as f32) as f64;
    let shear = 3.5e9 + (78.0e9 - 3.5e9) * rock;
    let a = 9.5 * shear / (rho * g * radius).max(1.);
    a / (1. + a)
}

/// Mean of 1/r^3 over time on a Kepler orbit, as distinct from 1/a^3.
fn mean_inverse_cube(axis: f64, eccentricity: f64) -> f64 {
    if axis <= 0. || !(0.0..1.0).contains(&eccentricity) { return 0.; }
    (axis * (1. - eccentricity * eccentricity).sqrt()).powi(-3)
}

fn source_mass(obj: ObjectRef, cat: &se_core::catalog::Catalog) -> f64 {
    match obj {
        ObjectRef::Star(i) => cat.stars.get(i as usize).filter(|s| !s.barycenter).map(|s| s.mass_kg),
        ObjectRef::Body(i) => cat.bodies.get(i as usize).map(se_core::liquid::physical_mass_kg),
        _ => None,
    }.unwrap_or(0.)
}

// One gravitational model for both the current pose and the Wiki forecast.
struct Forcing {
    k: f64,
    radius: f64,
    lock: Option<(ObjectRef, f64)>,
}

impl Forcing {
    fn new(body: ObjectRef, cat: &se_core::catalog::Catalog, radius: f64, g: f32) -> Self {
        let lock = if let ObjectRef::Body(i) = body && let Some(record) = cat.bodies.get(i as usize)
            && let Some(orb) = record.orbit.as_ref()
            && let Some(parent) = se_core::ephemeris::Ephemeris::new(cat).parent_of(body)
            && (record.lock != RotationLock::None || matches!(record.rotation, RotationModel::Iau(_))
                && matches!(parent, ObjectRef::Body(_))) && !orb.binary
        {
            Some((parent, mean_inverse_cube(orb.semi_major_axis, orb.eccentricity)))
        } else { None };
        Self { k: se_core::units::G * radius.powi(2) / g as f64, radius, lock }
    }

    #[inline]
    fn add(&self, tide: &mut Tide, rot: bevy::math::DQuat, dp: DVec3, other: ObjectRef, radius: f64, mass: f64) {
        let d2 = dp.length_squared();
        if mass <= 0. || d2 < (self.radius + radius).powi(2) { return; }
        let d = d2.sqrt();
        let amplitude = self.k * mass / (d * d2);
        if amplitude > 1e-6 {
            let dir = rot * (dp / d);
            if let Some((parent, inverse)) = self.lock && parent == other {
                tide.synchronous(dir, amplitude, self.k * mass * inverse);
            } else { tide.pull(dir, amplitude); }
        }
    }
}

pub(super) fn at_body(
    b: &SystemBody, bodies: &Query<&SystemBody>, cat: &se_core::catalog::Catalog,
    overrides: &crate::throw::BodyOverrides, g: f32, depth: f32,
) -> Tide {
    let mut tide = Tide::default();
    let forcing = Forcing::new(b.obj, cat, b.radius_m, g);
    let rot = b.orient.inverse();
    for other in bodies {
        if other.gone || other.obj == b.obj { continue; }
        let mass = overrides.get(other.obj).map_or_else(|| source_mass(other.obj, cat), |o| o.mass_kg);
        forcing.add(&mut tide, rot, other.pos.delta_m(b.pos), other.obj, other.radius_m, mass);
    }
    tide.respond(g, b.radius_m, depth);
    tide
}

// An eye near one body may be looking at another through a telescope.
// Keep a small set of quadrupoles for the largest apparent oceans. They
// need no spray, local grid or wave update. The screen space cutoff
// includes zoom and only starts to reduce contrast below 24 pixels radius.
pub(super) fn apparent(px: f64) -> f32 { smooth(3., 24., px as f32) }

pub(super) fn visible_oceans<T: Copy>(
    candidates: impl Iterator<Item = (T, f64)>,
) -> impl Iterator<Item = T> {
    let mut slots = [None::<(T, f64)>; 8];
    for (item, px) in candidates {
        if !px.is_finite() || px <= 3. { continue; }
        let mut next = Some((item, px));
        for slot in &mut slots {
            let Some((_, score)) = next else { break };
            if slot.is_none_or(|(_, previous)| score > previous) {
                std::mem::swap(slot, &mut next);
            }
        }
    }
    slots.into_iter().flatten().map(|(id, _)| id)
}

pub(super) fn gravity(b: &SystemBody, t: &Terrain, overrides: &crate::throw::BodyOverrides) -> f32 {
    overrides.get(b.obj).filter(|o| o.mass_kg > 0.).map_or(t.gravity,
        |o| (se_core::units::G * o.mass_kg / b.radius_m.powi(2)) as f32).clamp(0.04, 500.)
}

pub(super) fn distant<'a>(
    candidates: impl Iterator<Item = (&'a SystemBody, &'a Terrain)>, bodies: &Query<&SystemBody>,
    cat: &se_core::catalog::Catalog, overrides: &crate::throw::BodyOverrides,
) -> [Vec4; 24] {
    let mut views = [Vec4::ZERO; 24];
    let projected = candidates.filter(|(b, t)| {
        !b.gone && b.radius_m >= 1. && t.has_ocean && !t.suspended && t.liquid.is_some()
    }).map(|(b, t)| ((b, t), b.px_radius));
    for ((b, t), dst) in visible_oceans(projected).zip(views.chunks_exact_mut(3)) {
        let Some(liquid) = t.liquid else { continue };
        let tide = at_body(b, bodies, cat, overrides, gravity(b, t, overrides), liquid.depth_m);
        // Match the nearby key including the terrain seed, even if two
        // worlds have been given exactly the same radius in the catalog.
        dst[0] = Vec4::new(t.radius as f32, (t.proc.seed % 10_000) as f32 / 10000.,
            tide.shelf() as f32, apparent(b.px_radius));
        dst[1..].copy_from_slice(&tide.coefficients());
    }
    views
}

// Store the tide tensor, not the height at the camera. A moving player can
// inspect a different coast without triggering another orbit solve. There
// is no attempt to project future collisions or interactive orbit edits.
pub(super) const INTERVALS: usize = 192;

pub(super) struct Forecast {
    pub body: ObjectRef,
    pub hours: u32,
    pub start: f64,
    pub series: Vec<Tide>,
}

impl Forecast {
    pub fn new<'a>(
        b: &SystemBody, sea: &State, cat: &se_core::catalog::Catalog,
        bodies: impl Iterator<Item = &'a SystemBody>, hours: u32,
    ) -> Self {
        let dates = (0..=INTERVALS).map(|i|
            sea.jd + hours as f64 * i as f64 / (24. * INTERVALS as f64));
        let series = project(b, sea, cat, bodies, dates);
        Self { body: b.obj, hours, start: sea.jd, series }
    }
}

/// A static sample of the possible tides. Terrain workers share the
/// orbital solutions. They only need to project them once per road tile.
#[derive(Default, Clone)]
pub(crate) struct HighWater(std::sync::Arc<[Tide]>);

impl HighWater {
    fn level(&self, up: DVec3) -> f32 {
        self.0.iter().map(|t| t.level(up) as f32).fold(0., f32::max)
    }

    /// Keep the existing two metre beach on small tides. On worlds with
    /// larger tides allow 45 cm of freeboard over routine high water.
    pub(crate) fn land_min_m(&self, up: DVec3) -> f32 {
        (self.level(up) + 0.45).max(2.)
    }
}

// Trees, roads, street lamps and buildings should not disappear each time a
// tide comes in. Use a fixed set of orbital phases even after loading a save.
impl State {
    pub(crate) fn prepare_high_water<'a>(&self, b: &SystemBody, cat: &se_core::catalog::Catalog,
        bodies: impl Iterator<Item = &'a SystemBody>) -> &HighWater {
        self.intertidal.get_or_init(|| {
            if b.runtime { return HighWater::default(); }
            // A nonuniform solar day spacing avoids locking the samples
            // to one phase on a world with a short spin or orbital period.
            let dates = (0..96).map(|i| se_core::time::J2000 +
                (i as f64 * 0.6180339887498949).fract() * 365.2422);
            HighWater(project(b, self, cat, bodies, dates).into())
        })
    }

    pub(crate) fn banks(&self) -> Option<&HighWater> { self.intertidal.get() }
}

pub(super) fn project<'a>(
    b: &SystemBody, sea: &State, cat: &se_core::catalog::Catalog,
    bodies: impl Iterator<Item = &'a SystemBody>, dates: impl Iterator<Item = f64>,
) -> Vec<Tide> {
    let eph = se_core::ephemeris::Ephemeris::new(cat);
    let forcing = Forcing::new(b.obj, cat, b.radius_m, sea.gravity);
    // Keep a margin below the live one micrometre cutoff to admit
    // approaching sources. Skip the thousands of negligible asteroids.
    let sources: Vec<_> = bodies.filter_map(|o| {
        if o.obj == b.obj || o.gone || o.runtime { return None; }
        let m = source_mass(o.obj, cat);
        let d2 = o.pos.delta_m(b.pos).length_squared();
        (m > 0. && forcing.k * m > 0.01e-6 * d2 * d2.sqrt()).then_some((o.obj, o.radius_m, m))
    }).collect();
    dates.map(|jd| {
        let pos = eph.position(b.obj, jd);
        let rot = eph.orientation(b.obj, jd).inverse();
        let mut result = Tide::default();
        for &(obj, radius, mass) in &sources {
            forcing.add(&mut result, rot, eph.position(obj, jd).delta_m(pos), obj, radius, mass);
        }
        result.respond(sea.gravity, b.radius_m, sea.liquid.depth_m);
        result
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocean_navigation_uses_the_tide_on_both_sides_of_mean_sea() {
        // A planar beach in a small, loaded tile with the same sea mask
        // as a collision edit. No dry land at the midpoint at high tide.
        use crate::terrain::{GroundDent, snow};
        struct Beach { along: DVec3, offset: f64, flooded: bool }
        impl GroundDent for Beach {
            fn dent_m(&self, d: DVec3) -> Option<f64> { Some(self.offset + self.along.dot(d)) }
            fn sea(&self, _: DVec3) -> Option<f64> { Some(if self.flooded { 1. } else { 0. }) }
            fn molten_nearby(&self) -> bool { false }
            fn reach_m(&self) -> f64 { 40. }
        }
        let (mut t, point) = snow::test_patch(0.);
        t.has_ocean = true;
        let at = point.normalize();
        let toward = at.any_orthonormal_vector();
        let mut sea = State::new(Liquid::default(), 9.8, Basis::new(point), 2_451_545.);
        sea.tide.pull(at, 10.);
        t.sea = Some(Box::new(sea));
        let beach = |offset, flooded| std::sync::Arc::new(Beach {
            along: toward * (0.6 * point.length()), offset, flooded,
        });
        t.set_dent(Some(beach(1., true)));
        assert_eq!(t.sea_at(at), Some(true));
        assert!((t.surface_height(at) - 10.).abs() < 1e-6);
        let (land, out) = t.nearest_shore(at, t.radius, 1.).unwrap();
        assert!((15.8..16.3).contains(&point.distance(land * t.radius)));
        assert!(out.dot(toward) < -0.97);
        assert_eq!(t.sea_at(land), Some(false));
        assert_eq!(t.sea_at((land * t.radius + 2. * out).normalize()), Some(true));

        let sea = t.sea.as_mut().unwrap();
        sea.tide = Tide::default();
        sea.tide.pull(toward, 10.);
        t.set_dent(Some(beach(-2., true)));
        assert_eq!(t.sea_at(at), Some(false));
        assert!((t.surface_height(at) + 2.).abs() < 1e-6);
        let (land, out) = t.nearest_shore(at, t.radius, 1.).unwrap();
        assert!(out.dot(toward) < -0.97);
        assert_eq!(t.sea_at(land), Some(false));
        assert_eq!(t.sea_at((land * t.radius + 2. * out).normalize()), Some(true));
        // A boiled crater stays dry below the lowest tide.
        t.set_dent(Some(beach(-12., false)));
        assert_eq!(t.sea_at(at), Some(false));
        assert!((t.surface_height(at) + 12.).abs() < 1e-6);
        assert!(t.nearest_shore(at, t.radius, 1.).is_none());
    }

    #[test]
    fn chart_takes_both_moons_around_a_rotating_planet() {
        use se_core::{catalog::Catalog, ephemeris::Ephemeris, units::{EARTH_MASS_KG, G}};
        let mut cat = Catalog::new();
        cat.load_sc(
            "Star \"Sun\" { RA 1 Dec 2 Dist 10 Class \"G2V\" MassSol 1 }\n\
             Planet \"P\" { ParentBody \"Sun\" Radius 6100 Mass 1 RotationPeriod 26 Obliquity 12\n Orbit { SemiMajorAxis 1 } }\n\
             Moon \"A\" { ParentBody \"P\" Radius 1500 Mass 0.01\n Orbit { SemiMajorAxis 0.0025 Period 0.072 Eccentricity 0.035 } }\n\
             Moon \"B\" { ParentBody \"P\" Radius 950 Mass 0.002\n Orbit { SemiMajorAxis 0.0015 Period 0.034 Inclination 17 MeanAnomaly 11 } }\n",
            "two_moons.sc",
        );
        let jd = 2_451_545.25;
        let eph = Ephemeris::new(&cat);
        let bodies = ["P", "A", "B"].map(|name| {
            let obj = cat.find(name).unwrap();
            SystemBody::new(obj, eph.radius_m(obj), false, eph.position(obj, jd),
                eph.orientation(obj, jd), DVec3::ONE)
        });
        let b = &bodies[0];
        let r = b.radius_m;
        let sea = State::new(Liquid { depth_m: 900., ..Liquid::default() },
            9.81, Basis::new(DVec3::X * r), jd);
        let chart = Forecast::new(b, &sea, &cat, bodies.iter(), 24);
        let bank = sea.prepare_high_water(b, &cat, bodies.iter()).level(DVec3::X);
        assert!(bank > 0.25);
        let revisit = State::new(sea.liquid, sea.gravity, sea.basis, jd + 114.25);
        assert_eq!(bank, revisit.prepare_high_water(b, &cat, bodies.iter()).level(DVec3::X));
        let g = sea.gravity as f64;
        let mut range = (f64::INFINITY, f64::NEG_INFINITY);
        // Scalar Legendre potential in the inertial frame. No body frame
        // conversion of the sources or matrix operations from the chart.
        for hr in 0..=24 {
            let time = jd + hr as f64 / 24.;
            let pos = eph.position(b.obj, time);
            let tide = chart.series[hr * INTERVALS / 24];
            assert_eq!(tide.sources, 2);
            for up in [DVec3::X, DVec3::new(-0.4, 0.8, 0.9).normalize()] {
                let station = eph.orientation(b.obj, time) * up;
                let level = [(bodies[1].obj, 0.01), (bodies[2].obj, 0.002)]
                    .into_iter().map(|(obj, mass)| {
                        let v = eph.position(obj, time).delta_m(pos);
                        let cos = station.dot(v.normalize());
                        G * EARTH_MASS_KG * mass * r * r * (1.5 * cos * cos - 0.5)
                            / (g * v.length().powi(3))
                    }).sum::<f64>() * solid_response(g, r);
                let projected = tide.level(up);
                assert!((projected - level).abs() < 1e-9, "{hr}h: {projected} vs {level}");
            }
            range.0 = range.0.min(tide.level(DVec3::X));
            range.1 = range.1.max(tide.level(DVec3::X));
        }
        assert!(range.0 < -0.1 && range.1 > 0.25, "{range:?}");
    }

    #[test]
    fn telescopic_tide_follows_apparent_size_and_bounds_the_work() {
        let seen = visible_oceans([0.1, 2., 31., 19., 3., 1e6, 7., 42., 64., 3.1, 5., 41., f64::NAN]
            .into_iter().enumerate()).collect::<Vec<_>>();
        assert_eq!(seen, [5, 8, 7, 11, 2, 3, 6, 10]);
        assert_eq!(apparent(3.), 0.);
        assert_eq!(apparent(13.5), 0.5);
        assert_eq!(apparent(24.), 1.);
        assert_eq!(apparent(1e9), 1.);
        assert_eq!(visible_oceans([(42, 9999.)].into_iter()).collect::<Vec<_>>(), [42]);
    }

    #[test]
    fn shader_coefficients_preserve_both_sides_of_a_moon() {
        let mut t = Tide::default();
        t.pull(DVec3::new(-2., 3., 1.).normalize(), 270.);
        t.pull(DVec3::new(45., -95., 33.).normalize(), 34.);
        t.respond(3.2, 2.5e6, 420.);
        let [a, b] = t.coefficients();
        for i in 0..500 {
            let f = i as f64 * 0.15;
            let u = DVec3::new(f.cos(), (f * 0.125).sin(), f.sin()).normalize();
            let d = u.as_vec3();
            let gpu = (d * d).dot(a.truncate()) + (d * Vec3::new(d.y, d.z, d.x)).dot(b.truncate());
            assert!((gpu as f64 - t.level(u)).abs() < 0.00002);
        }
    }

    #[test]
    fn datum_removes_a_fixed_bulge_and_preserves_libration_and_range() {
        let mut t = Tide::default();
        t.synchronous(DVec3::X, 300., 300.);
        assert_eq!(t.level(DVec3::X), 0.);
        assert_eq!(t.range, 0.);
        t.synchronous(DVec3::X, 323., 300.);
        assert_eq!(t.level(DVec3::X), 23.);
        let mut libration = Tide::default();
        let axis = DVec3::new(1., 0., 0.04).normalize();
        libration.synchronous(axis, 300., 300.);
        assert!(libration.level((DVec3::X + DVec3::Z).normalize()) > 16.);
        assert!(libration.level((DVec3::X - DVec3::Z).normalize()) < -16.);
        let mean = mean_inverse_cube(1.2e9, 0.027);
        assert!(mean > 1.2e9_f64.powi(-3));
        assert!(mean < 1.16e9_f64.powi(-3));
        assert_eq!(mean_inverse_cube(-10., 1.2), 0.);
    }

    #[test]
    fn deformable_earth_and_shelf_bounds_preserve_the_quadrupole() {
        let k = solid_response(9.81, 6371000.);
        assert!((0.67..0.71).contains(&k));
        let mut last = 0.;
        for height in [0.4, 1., 5., 10., 20., 30., 40., 50., 100., 200., 1e5] {
            let mut t = Tide::default();
            t.pull(DVec3::X, height);
            t.respond(9.81, 6371000., 1000.);
            assert!(t.range > last && t.range <= super::super::SHELF_M - 8.);
            assert!(t.range < t.shelf());
            assert!(t.level(DVec3::X) + 2. * t.level(DVec3::Z) < 1e-9);
            last = t.range;
        }
    }

    #[test]
    fn lunar_and_solar_tides_have_two_bulges_and_spring_neap_cycles() {
        let a = |kg: f64, d: f64| se_core::units::G * kg * 6371000f64.powi(2) / (9.81 * d.powi(3));
        let moon = a(7.342e22, 384400000.);
        let sun = a(1.98847e30, 149597870700.);
        assert!((moon - 0.356).abs() < 0.003 && (sun - 0.164).abs() < 0.003);
        let mut t = Tide::default();
        t.pull(DVec3::X, moon);
        let mut neap = t;
        t.pull(-DVec3::X, sun);
        neap.pull(DVec3::Y, sun);
        assert_eq!(t.level(DVec3::X), t.level(-DVec3::X));
        assert!(t.level(DVec3::X) > neap.level(DVec3::X));
        assert!((t.level(DVec3::Y) + (sun + moon) * 0.5).abs() < 1e-9);
        assert!((t.level(DVec3::X) + t.level(DVec3::Y) + t.level(DVec3::Z)).abs() < 1e-9);
        assert!((a(7.342e22, 768800000.) * 8. - moon).abs() < 1e-9);
    }
}
