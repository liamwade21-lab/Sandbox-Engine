//! Small set of through openings carried with the ice in body space.
//! A broken area outlives its pressure impulse. Both die with the local
//! sea state. Never retain an astronomical position in a shader float.
use super::Cover;
use super::super::{Basis, DVec3, Field, Impact, Kind, Liquid, Vec2, Vec4, smooth};

pub(crate) const MAX: usize = 8;
const MIN_RADIUS: f32 = 1.15;

// A pressure pulse travelling under intact ice cannot lift the whole
// plate. Keep part of its energy in three damped normal modes of the
// opening. Use a disk just inside the narrowest part of the fractured
// edge. All three trial functions have zero area integral, height and
// slope vanish at its boundary. For q = r² the radial weight is dq.
// Rayleigh quotients integral(|grad f|²) / integral(f²) on the unit
// disk are respectively 28, 16, and 372/5. See ice_response in WESL.
const EDGE: f32 = 0.85;
const WAVE_NUMBERS: [f32; 3] = [5.291_502_5, 4., 8.625_544];

#[derive(Clone, Copy, Default)]
struct Oscillation {
    age: f32,
    omega: [f32; 3],
    loss: [f32; 3],
    initial: [f32; 3],
    height: [f32; 3],
    rate: [f32; 3],
}

impl Oscillation {
    fn start(radius: f32, hit: Impact, l: Liquid, g: f32) -> Self {
        let mut motion = Self::default();
        let fluid = l.at_depth(1.);
        let oblique = hit.velocity.normalize_or_zero().cross(hit.point.normalize_or_zero()).length() as f32;
        let lift = (0.052 * radius).min(0.54);
        // A glancing blow feeds the asymmetric rocking mode. Deep,
        // vertical impacts produce a stronger circular rebound.
        motion.initial = [lift, lift * (0.68 + 2.65 * oblique), -0.52 * lift];
        for (i, kr) in WAVE_NUMBERS.into_iter().enumerate() {
            let k = kr / (EDGE * radius);
            let capillary = fluid.tension_n_m / fluid.density_kg_m3.max(1.);
            let freq = ((g + capillary * k * k) * k * (k * fluid.depth_m.max(0.1)).tanh()).sqrt();
            motion.omega[i] = freq;
            // Molecular damping plus dissipation from crushed ice at the rim.
            motion.loss[i] = 2. * fluid.kinematic_viscosity() * k * k + (0.048 + 0.007 * kr) * freq;
        }
        motion
    }

    fn advance(&mut self, dt: f32) {
        if self.age >= 120. { return; }
        self.age += dt.max(0.);
        if self.age >= 120. {
            self.height = [0.; 3];
            self.rate = [0.; 3];
            return;
        }
        // Build up the secondary motion as the incoming impulse spreads.
        let t = self.age;
        let coupling = 0.42 * self.omega[0];
        let start = (-coupling * t).exp();
        for i in 0..3 {
            let a = self.initial[i] * (-self.loss[i] * t).exp();
            let w = self.omega[i];
            let (sin, cos) = (w * t).sin_cos();
            self.height[i] = a * (1. - start) * sin;
            self.rate[i] = a * ((1. - start) * w * cos + coupling * start * sin) - self.loss[i] * self.height[i];
        }
    }

    fn apply(&self, d: Vec2, axis: Vec2, radius: f32, below: f32, out: &mut Field) {
        let span = EDGE * radius;
        let v = d / span;
        let q = v.length_squared();
        if q >= 1. { return; }
        let one = 1. - q;
        let angle = axis.dot(v);
        let shape = [1. - 4. * q, angle, 1. + q * (30. * q - 16.)];
        let radial = [12. * q - 6., -2. * angle, -18. + q * (108. - 120. * q)];
        let dq = 2. * one * v / span;
        for (i, kr) in WAVE_NUMBERS.into_iter().enumerate() {
            let weight = shape[i] * one * one;
            let mut grad = radial[i] * dq;
            if i == 1 { grad += axis * (one * one / span); }
            let k = kr / span;
            let rate = self.rate[i] * (-k * below.max(0.)).exp();
            out.height += self.height[i] * weight;
            out.slope += self.height[i] * grad;
            out.rise += rate * weight;
            out.flow += rate * grad / k;
        }
    }
}

#[derive(Clone, Copy)]
struct Opening {
    centre: DVec3,
    axis: DVec3,
    radius: f32,
    original: f32,
    growth: f32,
    motion: Oscillation,
}

#[derive(Default)]
pub(crate) struct Fractures {
    holes: Vec<Opening>,
    revision: u64,
}

// Timco and O'Brien's empirical sea ice flexural strength in pascals.
// Approximate how much salt stays in a consolidated plate. For other
// solvents use a weaker, density scaled solid and the local phase fraction.
fn strength(l: Liquid) -> f32 {
    let cold = (273.15 - l.temperature_k).clamp(0.8, 22.9);
    let brine = (0.16 * l.salinity * (49.185 / cold + 0.532)).clamp(0., 0.24);
    let water = 1.76e6 * (-5.88 * brine.sqrt()).exp();
    let other = 0.58e6 * (l.density_kg_m3 / 920.).clamp(0.35, 2.);
    (l.water * water + (1. - l.water) * other) * (0.33 + 0.67 * l.ice)
}

// Energy available normal to a plate, less work against bending,
// crushing and the weight of displaced rubble. The strain and energy
// fractions are game closures, not structural load limits.
fn opening_radius(e: Impact, l: Liquid, g: f32, thickness: f32) -> f32 {
    let up = e.point.normalize_or(DVec3::Y);
    let normal = e.velocity.dot(up).abs().min(100_000.) as f32;
    let speed = match e.kind {
        Kind::Entry | Kind::Exit => normal,
        Kind::Blast | Kind::Skim(_) => e.velocity.length().min(100_000.) as f32,
        Kind::Shot | Kind::Splash | Kind::Wake => return 0.,
    };
    let h = thickness.max(0.02);
    let mass = e.mass_kg.min(1.0e12);
    let load = 0.5 * mass * speed * speed;
    let work_per_area = (0.072 * strength(l) + 0.5 * l.density_kg_m3 * g * h) * h;
    let area = (0.38 * load / work_per_area).max(0.);
    (area / std::f32::consts::PI).sqrt().min(48.)
}

// Keep the two harmonics in sync with ice_front in planet.wesl. The
// narrow visual bevel sits on this line. Collision samples cell centres.
fn lip(angle: f32) -> f32 {
    1. + 0.090 * (angle * 5.).cos() + 0.053 * (angle * 8.).sin()
}

impl Fractures {
    pub(crate) fn len(&self) -> usize { self.holes.len() }
    pub(crate) fn revision(&self) -> u64 { self.revision }
    pub(crate) fn open(&self, point: DVec3) -> bool {
        self.holes.iter().any(|h| {
            let delta = point - h.centre;
            let r = h.radius as f64;
            let up = h.centre.normalize_or(DVec3::Y);
            let horizontal = delta - up * delta.dot(up);
            if horizontal.length_squared() > (1.15 * r).powi(2) || point.dot(up) < 0. { return false; }
            let x = delta.dot(h.axis);
            let y = delta.dot(up.cross(h.axis));
            x.hypot(y) < r * lip(y.atan2(x) as f32) as f64
        })
    }

    pub(in crate::ocean) fn break_at(&mut self, at: DVec3, event: Impact, l: Liquid, g: f32, cover: Cover) -> Option<f32> {
        if l.ice < 0.59 { return None; }
        let r = opening_radius(event, l, g, cover.thickness());
        if r < MIN_RADIUS { return None; }
        if self.holes.iter().any(|h| at.distance(h.centre) as f32 + r <= h.radius) {
            return None;
        }
        // Prefer the larger impact if the centres almost coincide.
        self.holes.retain(|h| at.distance(h.centre) as f32 > r * 0.18 || h.radius >= r);
        if self.holes.len() == MAX { self.holes.remove(0); }
        let basis = Basis::new(at);
        let axis = (event.velocity - basis.up * event.velocity.dot(basis.up))
            .try_normalize().unwrap_or(basis.east);
        let motion = Oscillation::start(r, event, l, g);
        self.holes.push(Opening { centre: at, axis, radius: r, original: r, growth: 0., motion });
        self.revision = self.revision.wrapping_add(1);
        Some(r)
    }

    pub(in crate::ocean) fn excite(&mut self, dt: f32) {
        for h in &mut self.holes { h.motion.advance(dt); }
    }

    pub(in crate::ocean) fn advance(&mut self, l: Liquid, cover: Cover, shift: DVec3, elapsed: f64) {
        if self.holes.is_empty() { return; }
        if l.ice < 0.54 || elapsed < -0.001 {
            self.holes.clear();
            self.revision = self.revision.wrapping_add(1);
            return;
        }
        // Stefan conduction through new ice. Map fractional recovered
        // bending strength (height squared) to a marginal frozen area.
        // Limit collider updates to a fraction of the 75 cm cell size.
        let k = 0.42 + 1.78 * l.water;
        let latent = 1.4e5 + 1.94e5 * l.water;
        let cold = (l.freeze_k - l.temperature_k).max(0.);
        let h2 = 2. * k * cold * elapsed.max(0.) as f32 /
            (l.density_kg_m3.max(1.) * cover.submerged_fraction * latent);
        let strength_h = (0.65 * cover.thickness()).max(0.08);
        let mut changed = false;
        self.holes.retain_mut(|h| {
            if shift != DVec3::ZERO {
                let up = (h.centre + shift).normalize_or(h.centre.normalize_or(DVec3::Y));
                h.centre = up * h.centre.length();
                h.axis = (h.axis - up * up.dot(h.axis)).normalize_or(h.axis);
            }
            h.growth += h2 / strength_h.powi(2);
            let r = h.original * (1. - h.growth).max(0.).sqrt();
            if r < 0.44 { changed = true; return false; }
            if h.radius - r >= 0.22 { changed = true; h.radius = r; }
            true
        });
        if changed { self.revision = self.revision.wrapping_add(1); }
    }

    pub(in crate::ocean) fn pack(&self, basis: &Basis) -> ([Vec4; MAX], [Vec4; MAX]) {
        let mut data = [Vec4::ZERO; MAX];
        let mut modes = [Vec4::ZERO; MAX];
        for (i, h) in self.holes.iter().filter(|h| h.centre.distance_squared(basis.origin) < 2200_f64.powi(2)).enumerate() {
            let p = basis.project(h.centre - basis.origin).as_vec2();
            let tangent = basis.project(h.axis);
            data[i] = Vec4::new(p.x, p.y, h.radius, tangent.y.atan2(tangent.x) as f32);
            let axis = tangent.normalize_or_zero().as_vec2() * h.motion.height[1];
            modes[i] = Vec4::new(h.motion.height[0], axis.x, axis.y, h.motion.height[2]);
        }
        (data, modes)
    }

    // The pulse sees a clamped boundary inside the rough fracture lip.
    // Include the derivative of the taper for the normal seen by a hull.
    pub(in crate::ocean) fn constrain(&self, basis: &Basis, xy: Vec2, ice: f32, below: f32, base: Field, f: &mut Field) {
        if self.holes.is_empty() { return; }
        let mut q = 1.;
        let mut grad = Vec2::ZERO;
        let mut movement = Field::default();
        for h in &self.holes {
            if h.centre.distance_squared(basis.origin) >= 2200_f64.powi(2) { continue; }
            let v = xy - basis.project(h.centre - basis.origin).as_vec2();
            let t = v.length_squared() / h.radius.powi(2);
            if t < EDGE * EDGE {
                let axis = basis.project(h.axis).normalize_or_zero().as_vec2();
                h.motion.apply(v, axis, h.radius, below, &mut movement);
            }
            if t < q {
                q = t;
                grad = 2. * v / h.radius.powi(2);
            }
        }
        let solid = smooth(0.54, 0.935, ice);
        let u = ((q - 0.16) / 0.55).clamp(0., 1.);
        let w = 1. - solid * u * u * (3. - 2. * u);
        let slope = grad * (-solid * 6. * u * (1. - u) / 0.55);
        f.slope = base.slope + (f.slope - base.slope) * w + (f.height - base.height) * slope;
        f.height = base.height + (f.height - base.height) * w;
        f.rise = base.rise + (f.rise - base.rise) * w;
        f.flow = base.flow + (f.flow - base.flow) * w;
        f.foam = base.foam + (f.foam - base.foam) * w;
        f.height += movement.height;
        f.slope += movement.slope;
        f.rise += movement.rise;
        f.flow += movement.flow;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> (Liquid, Cover, Impact) {
        let l = Liquid { salinity: 0.035, ..Liquid::default() }.at_temperature(253.);
        let c = Cover::from_liquid(l, DVec3::ZERO);
        let p = DVec3::X * 6.37e6;
        (l, c, Impact { kind: Kind::Entry, body: se_core::catalog::ObjectRef::Body(2),
            point: p, velocity: DVec3::NEG_X * 470., mass_kg: 100., radius_m: 0.34 })
    }

    #[test]
    fn load_breaks_a_plate_but_skimming_and_light_landings_do_not() {
        let (l, c, hit) = inputs();
        let mut pack = Fractures::default();
        for v in [DVec3::NEG_X * 8., DVec3::Z * 2000.] {
            assert!(pack.break_at(hit.point, Impact { velocity: v, ..hit }, l, 9.81, c).is_none());
        }
        assert_eq!(pack.len(), 0);
        assert!(pack.break_at(hit.point, hit, l, 9.81, c).is_some());
        let r = pack.holes[0].radius;
        assert!((2.0..10.0).contains(&r));
        assert!(pack.open(hit.point + DVec3::X * 30.));
        assert!(!pack.open(-hit.point));
        assert!(pack.break_at(hit.point, hit, l, 9.81, c).is_none());
        assert!(r > opening_radius(hit, l, 9.81, 2. * c.thickness()));
        assert!(r < opening_radius(hit, l, 0.6, c.thickness()));
        assert!(r > opening_radius(hit, Liquid { salinity: 0., ..l }, 9.81, c.thickness()));
        let basis = Basis::new(hit.point);
        let sheet = pack.pack(&basis).0[0];
        assert_eq!(sheet.z, r);
        for i in 0..94 {
            let theta = i as f32 * 0.125;
            let side = Vec2::from_angle(theta);
            let limit = lip(theta - sheet.w) * r;
            assert!(pack.open(hit.point + basis.lift(side * (limit - 0.01))));
            assert!(!pack.open(hit.point + basis.lift(side * (limit + 0.01))));
        }
    }

    #[test]
    fn clamped_plate_tapers_slope_across_the_rim_then_knits_together() {
        let (l, c, hit) = inputs();
        let mut pack = Fractures::default();
        assert!(pack.break_at(hit.point, hit, l, 9.81, c).is_some());
        let basis = Basis::new(hit.point);
        let r = pack.holes[0].radius;
        let sample = |x: f32| {
            let mut f = Field { height: 1. + x * 0.21, slope: Vec2::X * 0.21, foam: 1., ..Default::default() };
            pack.constrain(&basis, Vec2::X * x, 1., 0., Field::default(), &mut f);
            f
        };
        for i in 0..111 {
            let x = i as f32 * 0.01 * r;
            let slope = (sample(x + 0.001).height - sample(x - 0.001).height) / 0.002;
            assert!((sample(x).slope.x - slope).abs() < 0.002, "x={x}, slope={slope}");
        }
        assert_eq!(sample(0.).height, 1.);
        assert_eq!(sample(r * 0.95).height, 0.);
        let shift = DVec3::Z * 22.;
        let revision = pack.revision();
        pack.advance(l, c, shift, 1.);
        assert!(!pack.open(hit.point));
        assert!(pack.open(hit.point + shift));
        pack.advance(l, c, DVec3::ZERO, 30. * 86400.);
        assert_eq!(pack.len(), 0);
        assert_ne!(revision, pack.revision());
    }

    #[test]
    fn limited_pool_releases_the_oldest_and_resets_on_thaw_or_rewind() {
        let (l, c, hit) = inputs();
        for (state, dt) in [(l, -5.), (l.at_temperature(298.), 1.)] {
            let mut pack = Fractures::default();
            for i in 0..MAX + 7 {
                let p = hit.point + DVec3::Y * (i as f64 * 28.);
                assert!(pack.break_at(p, hit, l, 9.81, c).is_some());
                assert!(pack.len() <= MAX && pack.open(p));
            }
            assert!(!pack.open(hit.point));
            pack.advance(state, c, DVec3::ZERO, dt);
            assert_eq!(pack.len(), 0);
        }
    }

    #[test]
    fn an_opening_rings_without_injecting_volume_or_moving_the_rim() {
        let (l, c, hit) = inputs();
        let mut holes = Fractures::default();
        let r = holes.break_at(hit.point, hit, l, 9.81, c).unwrap();
        let basis = Basis::new(hit.point);
        let measure = |holes: &Fractures, xy: Vec2, below: f32| {
            let mut sample = Field::default();
            holes.constrain(&basis, xy, 1., below, Field::default(), &mut sample);
            sample
        };
        assert_eq!(measure(&holes, Vec2::ZERO, 0.).height, 0.);
        let mut crest = 0_f32;
        for _ in 0..24 {
            holes.excite(0.13);
            let mut sum = 0.;
            for i in 0..1024 {
                let v = Vec2::X * (r * EDGE * ((i as f32 + 0.5) / 1024.).sqrt());
                let a = measure(&holes, v, 0.);
                let b = measure(&holes, -v, 0.);
                sum += a.height + b.height;
                crest = crest.max(a.height.abs());
            }
            assert!(sum.abs() / 2048. < 2e-6, "net height {}", sum / 2048.);
            let wall = measure(&holes, Vec2::Y * (r * EDGE), 0.);
            assert!(wall.slope.length() < 1e-5 && wall.height.abs() < 1e-6);
            let at = Vec2::new(0.28, 0.16) * r;
            let live = measure(&holes, at, 0.);
            let mid = |x| measure(&holes, at + Vec2::X * x, 0.).height;
            assert!((live.slope.x - (mid(0.001) - mid(-0.001)) * 500.).abs() < 0.0002);
            let deep = measure(&holes, at, r * 4.);
            assert!((live.height - deep.height).abs() < 1e-6);
            assert!(deep.rise.abs() + deep.flow.length() < 1e-5);
            let mut ahead = holes.holes[0].motion;
            ahead.advance(0.001);
            let mut next = Field::default();
            ahead.apply(at, Vec2::X, r, 0., &mut next);
            assert!(((next.height - live.height) * 1000. - live.rise).abs() < 0.008);
        }
        assert!(crest > 0.015, "no rebound {crest}");
        holes.excite(140.);
        assert_eq!(measure(&holes, Vec2::ZERO, 0.).height, 0.);
    }

    #[test]
    fn the_same_opening_oscillates_more_slowly_in_low_gravity() {
        let (l, _, hit) = inputs();
        let a = Oscillation::start(4., hit, l, 9.81);
        let b = Oscillation::start(4., hit, l, 1.62);
        assert!((a.omega[0] / b.omega[0] - (9.81_f32 / 1.62).sqrt()).abs() < 0.01);
        let thick = Liquid { viscosity_pa_s: 4.0, ..l.at_depth(1.) };
        let c = Oscillation::start(4., hit, thick, 9.81);
        assert!(c.loss[2] > a.loss[2]);
    }
}
