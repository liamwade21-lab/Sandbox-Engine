//! Compact pressure impulses. Store their origins in rotating body coordinates.
//! A dispersing group carries a depressed cavity, a leading rim and secondary
//! waves. A trailing packet of foam survives the mechanical displacement.

use super::*;

pub(super) const MAX: usize = 48;
pub(super) const SMALL: f32 = 11.5;
pub(super) const LARGE: f32 = 1280.0;

/// `Skim`: spray beaten up by something passing low and fast without touching. The water takes it as a blast. It's heard as a wash, this
/// loud (0..1): as blasts, many a second, it was one roar whatever the height and the speed (the user, 2026-12-25).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Kind { Entry, Exit, Wake, Shot, Splash, Blast, Skim(f32) }

#[derive(Clone, Copy, Debug)]
pub(crate) struct Impact {
    pub kind: Kind,
    pub body: ObjectRef,
    pub point: DVec3,
    pub velocity: DVec3,
    pub mass_kg: f32,
    pub radius_m: f32,
}

pub(crate) fn emit(events: &mut Vec<Impact>, e: Impact) {
    if !e.point.is_finite() || !e.velocity.is_finite() || !e.mass_kg.is_finite()
        || !e.radius_m.is_finite() || e.radius_m <= 0. || e.mass_kg <= 0. { return; }
    // One fast contact can cross many simulation ticks before the next draw.
    // Coalesce nearby repeated contacts, never drop an entry for a small wake.
    if matches!(e.kind, Kind::Wake | Kind::Shot) && events.iter().rev().take(12).any(|p|
        p.body == e.body && p.kind == e.kind && p.point.distance_squared(e.point) <
            (0.5 * e.radius_m as f64).clamp(0.065, 2.0).powi(2)) { return; }
    if events.len() >= MAX {
        let Some(i) = events.iter().position(|p| p.kind == Kind::Wake) else { return };
        if e.kind == Kind::Wake { return; }
        events.swap_remove(i);
    }
    events.push(e);
}

/// Impacts reported by the planetary collision simulation. The host may
/// move or change radius before its new terrain and tide have been fitted.
/// Queue a direction in the rotating body frame, never a world position.
#[derive(Resource, Default)]
pub(crate) struct Strikes(Vec<Strike>);

struct Strike {
    body: ObjectRef,
    dir: DVec3,
    velocity: DVec3,
    energy: f64,
    radius: f64,
}

impl Strikes {
    pub(crate) fn report(&mut self, body: ObjectRef, normal: DVec3, incident: DVec3, energy: f64, radius: f64) {
        let Some(dir) = normal.try_normalize() else { return };
        if !(energy.is_finite() && energy > 1. && radius.is_finite() && radius > 0. && incident.is_finite()) {
            return;
        }
        let hit = Strike { body, dir, velocity: incident, energy, radius };
        // A fragment cloud can have hundreds of small, concurrent events.
        if self.0.len() < 32 { self.0.push(hit); }
        else if let Some(lo) = self.0.iter_mut().min_by(|a,b| a.energy.total_cmp(&b.energy))
            && energy > lo.energy { *lo = hit; }
    }

    pub(super) fn clear(&mut self) { self.0.clear(); }

    pub(super) fn couple(&mut self, b: &SystemBody, terrain: &Terrain, events: &mut Vec<Impact>) {
        let Some(sea) = terrain.sea.as_deref() else { return self.clear() };
        for s in self.0.drain(..).filter(|s| s.body == b.obj) {
            // Only the near field is resolved by this pool. The planetary
            // simulation already owns crater excavation, ejecta and heating.
            let at = s.dir * b.radius_m;
            let distance = sea.basis.origin.distance(at);
            if distance > 2650. { continue; }
            let point = b.to_shape(at);
            let Some(q) = sample(b, terrain, point) else { continue };
            let Some(hit) = s.contact(point, q) else { continue };
            info!("ocean: collision on {:?}, {:.1} m away, {:.2e} J incident, {:.2} m column, {:.2} m/s coupled",
                b.obj, distance, s.energy, q.column_m, hit.velocity.length());
            emit(events, hit);
        }
    }
}

impl Strike {
    fn contact(&self, point: DVec3, q: Sample) -> Option<Impact> {
        let speed = self.velocity.length();
        if speed < 0.5 || !speed.is_finite() || q.column_m < 0.01 { return None; }
        // Hydrocode studies find wave transfer of order one percent, with
        // considerable energy lost to the atmosphere and the bed. Bound the
        // represented fraction by the fluid actually in the impact column.
        let path = (q.column_m / (self.radius * 2.)).clamp(0., 1.);
        let fluid = (1. - 0.32 * q.liquid.vapor) as f64;
        // A solid sheet gets the impact first. State::add couples only
        // a through break to the liquid on fully frozen seas.
        // Pulse::new applies 0.34 to a blast. Keep the same angle and mass
        // ratio as a real projectile, then cap at the local field's scale.
        let mass = (2. * self.energy / speed.powi(2)).clamp(1e-4, 1e12);
        let velocity = self.velocity.clamp_length_max(1.0e5) * (0.014 * path * fluid / 0.34).sqrt();
        Some(Impact {
            kind: Kind::Blast, body: self.body, point, velocity, mass_kg: mass as f32,
            radius_m: self.radius.min(100.) as f32,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Pulse {
    pub source: Impact,
    pub age: f32,
    pub width: f32,
    pub amp: f32,
    pub speed: f32,
    pub decay: f32,
    pub tangent: DVec3,
    pub axis: DVec3,
    pub drift: DVec3,
    pub lifetime: f32,
    pub seed: u32,
    pub trail_m: f32,
}

impl Pulse {
    pub fn new(e: Impact, gravity: f32, fluid: Liquid, current: DVec3, seed: u32) -> Self {
        let up = e.point.normalize_or(DVec3::Y);
        let normal = e.velocity.dot(up).abs() as f32;
        let tangent = e.velocity - up * e.velocity.dot(up);
        let along = tangent.length() as f32;
        let speed = normal.hypot(along * if e.kind == Kind::Wake { 0.35 } else { 0.20 });
        let radius = e.radius_m.clamp(0.012, 100.);
        let rho = fluid.density_kg_m3;
        let g = gravity.max(0.04);
        let transfer = match e.kind {
            Kind::Wake => 0.008, Kind::Exit => 0.025, Kind::Blast | Kind::Skim(_) => 0.34,
            Kind::Shot => 0.022, Kind::Entry | Kind::Splash => 0.11,
        };
        // Lifting a mass proportional to rho * r³ through height r costs rho*g*r⁴.
        // The density ratio and normal incidence limit the transferred energy.
        let displaced = (4.18879 * rho * radius.powi(3)).max(0.01);
        let coupling = (displaced / e.mass_kg).sqrt().clamp(0.15, 1.);
        let energy = transfer * 0.5 * e.mass_kg * speed.min(100_000.).powi(2) * coupling;
        let lift = (energy / (rho * g)).sqrt().sqrt();
        let width = (radius * 0.65 + 0.84 * lift).clamp(0.075, if e.kind == Kind::Wake { 14. } else { 105. });
        let damp = (1. + fluid.kinematic_viscosity() * 50.).sqrt().recip() * (1. - fluid.ice);
        let amp = (0.34 * lift).min(width * 0.61) * damp;
        let speed = ((g * width + fluid.tension_n_m / (rho * width)) * 0.82).sqrt().max(0.1);
        let decay = (0.23 * speed / width + 4. * fluid.kinematic_viscosity() / (width * width)).clamp(0.055, 3.2);
        Self {
            source: e, width, amp, speed, decay, age: 0., seed, trail_m: 0.,
            tangent, axis: tangent.normalize_or_zero(), drift: current,
            lifetime: (4.2 / decay).clamp(1.1, 35.),
        }
    }

    /// Reduce the energy transferred in troughs or on the lee face.
    /// Modulate the transfer efficiency, keeping the measured mass and
    /// speed as an upper bound. No dependence on render frame count.
    pub fn load(&mut self, height: f32, hs: f32, facing: f32) {
        if self.source.kind != Kind::Wake || self.tangent.length_squared() < 25. { return; }
        let crest = (height / hs.max(0.12)).clamp(-0.62, 0.62);
        let fraction = smooth(-0.38, 0.32, crest + facing * 1.8);
        let strength = smooth(0.025, 0.53, hs) * smooth(5., 28., self.tangent.length() as f32);
        let coupling = 1. - 0.90 * strength * (1. - fraction);
        self.source.mass_kg *= coupling;
        self.amp *= coupling.sqrt().sqrt();
    }

    /// The footprint of a fast mover is a line load. Bridge only points
    /// from a compatible path. Otherwise unrelated moving props would tow
    /// each other's wakes. A normal splash continues to use a radial impulse.
    pub fn bridge(&mut self, pulses: &[Self], g: f32, fluid: Liquid) {
        let speed = self.tangent.length() as f32;
        if self.source.kind != Kind::Wake || speed < 5. { return; }
        let up = self.source.point.normalize_or(DVec3::Y);
        let mut best = (speed * 0.14 + self.width).min(115.) as f64;
        let mut axis = DVec3::ZERO;
        for p in pulses {
            if p.source.kind != Kind::Wake || p.age > 0.16 || self.axis.dot(p.axis) < 0.88
                || (p.tangent.length() - speed as f64).abs() > 0.37 * speed as f64 { continue; }
            let from = p.source.point + p.drift * p.age as f64;
            let sep = self.source.point - from;
            let delta = sep - up * up.dot(sep);
            let gap = delta.length();
            if gap < 0.05 || gap >= best || delta.dot(self.axis) < 0.95 * gap { continue; }
            axis = delta / gap;
            best = gap;
        }
        if axis == DVec3::ZERO { return; }
        self.trail_m = best as f32;
        self.axis = axis;
        // Work per metre, before spreading. The pressure impulse has a
        // stronger acoustic component at high speed. Its lateral displacement
        // still cannot exceed the kinetic energy of the swept fluid.
        let c = 0.024 + 0.091 * smooth(75., 415., speed);
        let work = 0.5 * c * self.source.mass_kg * speed.min(30_000.).powi(2);
        let head = work / (self.trail_m * fluid.density_kg_m3 * g.max(0.04));
        let r = self.source.radius_m;
        let radial = (r * r - (0.34 * self.trail_m).powi(2)).max((0.23 * r).powi(2)).sqrt();
        self.width = (0.84 * radial + 0.96 * head.cbrt()).clamp(0.16, 20.);
        let viscosity = fluid.kinematic_viscosity();
        let mobile = (1. - fluid.ice) / (1. + 50. * viscosity).sqrt();
        self.amp = (head / (self.width * 1.38)).sqrt().min(0.55 * self.width) * mobile;
        self.speed = ((g * self.width + fluid.tension_n_m / (fluid.density_kg_m3 * self.width)) * 0.82).sqrt().max(0.1);
        self.decay = (0.21 * self.speed / self.width + 4. * viscosity / self.width.powi(2)).clamp(0.055, 3.2);
        self.lifetime = (4.2 / self.decay).clamp(1.1, 35.);
    }

    fn shape(&self) -> (f32, f32) {
        // Dimensionless gravity time. The free surface rebounds into a jet
        // as the two sides of a cavity meet. A wake has no central jet.
        let t = self.age * self.speed / self.width;
        let wake = self.source.kind == Kind::Wake;
        let hole = (if wake { 0.65 } else { 1.45 }) * (-1.14 * t * t).exp();
        let rebound = if wake { 0. } else { 0.72 * (-5. * (t - 1.5).powi(2)).exp() };
        (hole - rebound, (-2.28 * t * hole + 10. * (t - 1.5) * rebound) * self.speed / self.width)
    }

    pub fn pack(&self, basis: &Basis) -> (Vec4, Vec4, Vec4) {
        let p = self.source.point + self.drift * self.age as f64;
        let xy = basis.project(p - basis.origin).as_vec2();
        let wake = self.source.kind == Kind::Wake;
        let skew = if self.trail_m > 0. { -self.trail_m } else if wake { 0.91 } else {
            (self.tangent.length() / self.source.velocity.length().max(0.1)) as f32 * 0.38
        };
        let axis = basis.project(self.axis).as_vec2().normalize_or_zero();
        let travel = self.speed * self.age;
        let front = self.width * 0.91 + travel;
        let band = self.width * 0.395 + 0.125 * travel;
        let amp = self.amp * (-self.age * self.decay).exp() * (self.width / (self.width + travel)).sqrt();
        let foam = (-self.age * self.decay * 0.57).exp() * (self.amp / self.width * 3.4).min(1.)
            * if self.trail_m > 0. { 0.94 } else if wake { 0.35 } else { 0.88 };
        let (bowl, _) = self.shape();
        // Integral of the radial Mexican hat is nearly zero about its
        // annulus. Add the displaced Gaussian's volume to the leading rim.
        let balance = if self.trail_m > 0. {
            // Per unit length, the two shoulders lift one Gaussian trench.
            bowl * 0.65 * self.width / (2. * band)
        } else { bowl * (0.65 * self.width).powi(2) / (2. * front * band * std::f32::consts::PI.sqrt()) };
        (xy.extend(band).extend(front), axis.extend(skew).extend(amp),
            Vec4::new(foam, self.width, bowl, balance))
    }

    pub fn at(&self, basis: &Basis, xy: Vec2, below: f32, field: &mut Field) {
        let (a, b, c) = self.pack(basis);
        let offset = xy - a.xy();
        let mut radial = offset;
        let mut gradient = Vec2::ZERO;
        let mut lobe = 1.;
        if b.z < 0. {
            let along = offset.dot(b.xy());
            let half = (c.y * 0.92).min(-0.47 * b.z);
            if along < b.z - half || along > half { return; }
            radial -= b.xy() * along;
            let d = (-along).min(along - b.z);
            let u = (0.5 + d * (0.5 / half)).clamp(0., 1.);
            lobe = u * u * (3. - 2. * u);
            gradient = b.xy() * (3. * u * (1. - u) / half) * if -along < along - b.z { -1. } else { 1. };
        }
        let distance = radial.length();
        if distance > a.w + 4.0 * a.z { return; }
        // A raw polar lobe has no unique value at its centre. Round the
        // core over the actual cavity radius. Its value and derivative at
        // the edge match the directional outer packet (ocean_common.wesl).
        let sigma2 = (0.65 * c.y).powi(2);
        let dir = radial / distance.max(1e-7);
        if b.z > 0. {
            let t = (distance * distance / sigma2).min(1.);
            let inv = (distance * distance + 0.5 * sigma2 * (1. - t).powi(2)).sqrt().recip();
            let axis = radial * inv;
            let front = axis.dot(b.xy()).max(0.);
            lobe = 1. - b.z * front * front;
            gradient = (-2. * b.z * front * inv) * (b.xy() - t * front * axis);
        }
        // Zero radial derivative on the centre line, including a swept
        // trench. Only change the innermost part of the annulus.
        let inner = (distance / (0.32 * c.y)).min(1.);
        let r = distance * inner * (2. - inner);
        let x = (r - a.w) / a.z;
        let rim = (-x * x).exp();
        let hole = (-distance * distance / sigma2).exp();
        let annulus = 1. - 2. * x * x + c.w;
        let h = rim * annulus - c.z * hole;
        let grad = -2. * x * (annulus + 2.) * rim;
        let strength = b.w * lobe;
        let slope = strength * (grad * inner * (4. - 3. * inner) / a.z + 2. * c.z * distance * hole / sigma2);
        let (_, dbowl) = self.shape();
        let dbalance = if b.z < 0. {
            dbowl * 0.65 * c.y / (2. * a.z) - c.w * self.speed * 0.125 / a.z
        } else {
            dbowl * sigma2 / (2. * a.w * a.z * std::f32::consts::PI.sqrt())
                - c.w * self.speed * (1. / a.w + 0.125 / a.z)
        };
        let decay = self.decay + 0.5 * self.speed / (self.width + self.age * self.speed);
        let dz = grad * (-self.speed * (1. + 0.125 * x) / a.z) + rim * dbalance - hole * dbowl;
        field.height += strength * h;
        field.slope += dir * slope + gradient * (b.w * h);
        // The Fourier peak of the Mexican hat at this width is k=2/band.
        // Surface height stays the same for every depth query. Orbital
        // velocity from short waves vanishes first below the interface.
        // The wider rebound and the annular packet penetrate differently.
        let annular = (-2. * below.max(0.) / a.z.max(0.004)).exp();
        let central = (-below.max(0.) / (0.65 * c.y).max(0.004)).exp();
        let collapse = hole * (c.z * decay - dbowl);
        field.rise += strength * ((dz - h * decay) * annular + collapse * (central - annular));
        field.flow += dir * (inner * strength * self.speed * (rim * annular + 0.36 * c.z * hole * central) / c.y);
        let churn = if b.z < 0. { 0.67 } else { 0.16 * c.z.abs() };
        let foam = (lobe * c.x * (rim + churn * hole)).clamp(0., 1.);
        field.foam += (1. - field.foam) * foam;
    }

    /// A train of packets cannot be culled on amplitude alone. At high
    /// speed a pool full of wave crests would then lock out all the weaker
    /// troughs and break the connection to the rider. Retire the oldest
    /// fast wake first, even during a turn or a change of speed. Its entrained foam lives on in the history atlas.
    pub fn insert(self, pool: &mut Vec<Self>) -> bool {
        if pool.len() >= MAX {
            let replacing_trail = self.source.kind == Kind::Wake && self.tangent.length_squared() >= 25.;
            let tail = replacing_trail.then(|| {
                pool.iter().enumerate().filter(|(_, p)| {
                    p.source.kind == Kind::Wake && p.tangent.length_squared() >= 25.
                }).max_by(|(_, a), (_, b)| a.age.total_cmp(&b.age))
            }).flatten();
            let i = match tail {
                Some((i, _)) => i,
                None => {
                    let (i, weakest) = pool.iter().enumerate()
                        .min_by(|a, b| a.1.power().total_cmp(&b.1.power())).unwrap();
                    if weakest.power() > self.amp && self.source.kind == Kind::Wake { return false; }
                    i
                }
            };
            pool.swap_remove(i);
        }
        pool.push(self);
        true
    }

    pub fn power(&self) -> f32 {
        self.amp * (-self.age * self.decay).exp()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(v: f64, mass: f32) -> Impact {
        Impact { kind: Kind::Entry, body: ObjectRef::Body(2), point: DVec3::Z * 6.0e6,
            velocity: DVec3::NEG_Z * v, mass_kg: mass, radius_m: 0.3 }
    }

    #[test]
    fn thrown_objects_use_the_incident_energy_and_actual_liquid_column() {
        let normal = DVec3::Z;
        let velocity = DVec3::new(3000., 0., -4000.);
        let object = ObjectRef::Body(7);
        let mut strikes = Strikes::default();
        let incident = 1.25e13;
        strikes.report(object, normal, velocity, incident, 4.);
        let h = &strikes.0[0];
        let water = Sample { level_m: 0., depth_m: 0., column_m: 16., velocity_mps: DVec3::ZERO,
            normal, pressure_pa: 1.0e5, foam: 0., liquid: default() };
        let point = DVec3::Z * 6.371e6;
        let full = h.contact(point, water).unwrap();
        assert_eq!(full.body, object);
        assert_eq!(full.point, point);
        assert_eq!(full.kind, Kind::Blast);
        assert_eq!(full.mass_kg, 1.0e6);
        assert!(full.velocity.normalize().dot(velocity.normalize()) > 0.999999);
        let energy = 0.34 * 0.5 * full.mass_kg as f64 * full.velocity.length_squared();
        assert!((energy / incident - 0.014).abs() < 1e-7);
        let shallow = h.contact(point, Sample { column_m: 2., ..water }).unwrap();
        assert!((shallow.velocity.length() / full.velocity.length() - 0.5).abs() < 1e-6);
        let boiling = h.contact(point, Sample { liquid: Liquid { vapor: 1., ..default() }, ..water }).unwrap();
        assert!(boiling.velocity.length() > 0.7 * full.velocity.length());
        assert!(boiling.velocity.length() < full.velocity.length());
        assert!(h.contact(point, Sample { column_m: 0., ..water }).is_none());
        assert!(h.contact(point, Sample { liquid: Liquid { ice: 1., ..default() }, ..water }).is_some());
        for _ in 0..140 { strikes.report(object, normal, velocity, 2.0e3, 0.06); }
        strikes.report(object, normal, velocity, f64::INFINITY, 0.5);
        strikes.report(object, normal, velocity, 1.0e14, 4.);
        assert_eq!(strikes.0.len(), 32);
        assert_eq!(strikes.0.iter().filter(|s| s.energy >= incident).count(), 2);
    }

    #[test]
    fn swept_wake_has_no_tick_gaps_and_does_not_bridge_unrelated_paths() {
        let wake = |x: f64, scale: f32| {
            let e = Impact { kind: Kind::Wake, point: DVec3::new(x, 0., 6.0e6),
                radius_m: 0.55_f32.hypot(0.34 * scale), mass_kg: scale * 0.425,
                velocity: DVec3::X * 580., ..hit(1., 1.) };
            Pulse::new(e, 9.81, default(), DVec3::ZERO, 0)
        };
        let p = wake(0., 3.);
        let mut a = wake(3., 3.);
        let mut b = wake(6., 3.);
        a.bridge(&[p], 9.81, default());
        b.bridge(&[p, a], 9.81, default());
        let mut single = wake(6., 6.);
        single.bridge(&[p], 9.81, default());
        assert!((a.trail_m - 3.).abs() < 0.01);
        let basis = Basis::new(p.source.point);
        for i in 0..61 {
            let xy = Vec2::X * (i as f32 * 0.1);
            let mut f = Field::default();
            let mut control = Field::default();
            a.at(&basis, xy, 0., &mut f);
            b.at(&basis, xy, 0., &mut f);
            single.at(&basis, xy, 0., &mut control);
            assert!(f.height < -0.1 && f.foam > 0.16 && f.slope.is_finite());
            assert!((f.height - control.height).abs() < 0.015);
        }
        let mut other = wake(5., 5.);
        other.axis = DVec3::Y;
        other.bridge(&[p], 9.81, default());
        assert_eq!(other.trail_m, 0.);
    }

    #[test]
    fn troughs_remain_linked_when_the_pool_is_full_of_stronger_crests() {
        let mut pool: Vec<Pulse> = Vec::with_capacity(MAX);
        let blast = Pulse::new(hit(460., 80.), 9.81, default(), DVec3::ZERO, 0);
        assert!(blast.insert(&mut pool));
        for i in 1..=(MAX * 9) {
            let speed = if i <= 90 { 118. } else { 580. };
            let e = Impact { kind: Kind::Wake, point: DVec3::new(3.2 * i as f64, 0., 6.0e6),
                radius_m: 1.23, mass_kg: 1.2, velocity: DVec3::X * speed, ..hit(1., 1.) };
            let mut p = Pulse::new(e, 9.81, default(), DVec3::ZERO, i as u32);
            p.load(if i % 126 < MAX { 0.5 } else { -0.5 }, 0.8, 0.);
            p.bridge(&pool, 9.81, default());
            if i > 1 && i != 91 { assert!((p.trail_m - 3.2).abs() < 0.01); }
            assert!(p.insert(&mut pool));
            for q in &mut pool { q.age += (3.2 / speed) as f32; }
        }
        assert_eq!(pool.len(), MAX);
        assert!(pool.iter().any(|q| q.source.kind == Kind::Entry));
        assert!(pool.iter().filter(|q| q.source.kind == Kind::Wake).all(|q| q.age < 0.27));
    }

    #[test]
    fn fast_wake_shelters_behind_crests_but_never_exceeds_swept_work() {
        let mut event = hit(100., 2.5);
        event.kind = Kind::Wake;
        event.velocity = DVec3::X * 160.;
        event.point = DVec3::Y * 1000.;
        let mut forward = Pulse::new(event, 9.81, Liquid::default(), DVec3::ZERO, 1);
        let mut lee = forward;
        let mut calm = forward;
        forward.load(0.3, 0.9, 0.06);
        lee.load(-0.3, 0.9, -0.06);
        calm.load(-0.3, 0.0, -0.06);
        assert_eq!(calm.source.mass_kg, event.mass_kg);
        assert!(forward.source.mass_kg <= event.mass_kg);
        assert!(lee.source.mass_kg > 0. && lee.source.mass_kg < forward.source.mass_kg * 0.4);
    }

    #[test]
    fn larger_energy_displaces_more_but_the_ring_decays() {
        let make = |e| Pulse::new(e, 9.81, Liquid::default(), DVec3::ZERO, 0);
        let mut fast = make(hit(1200., 90.));
        assert!(fast.amp > make(hit(35., 90.)).amp);
        assert!(fast.amp > make(hit(1200., 2.)).amp);
        let basis = Basis::new(fast.source.point);
        let mut f = Field::default();
        fast.at(&basis, Vec2::ZERO, 0., &mut f);
        assert!(f.height < 0.);
        fast.age = fast.width * 2. / fast.speed;
        let mut rim = Field::default();
        fast.at(&basis, Vec2::X * fast.pack(&basis).0.w, 0., &mut rim);
        assert!(rim.height > 0. && rim.height < fast.amp);
    }

    #[test]
    fn high_frequency_packet_does_not_kick_deep_swimmers() {
        let p = Pulse::new(hit(85., 1.2), 9.81, default(), DVec3::ZERO, 92);
        let b = Basis::new(p.source.point);
        let sample = |z: f32| {
            let mut f = Field::default();
            p.at(&b, Vec2::X * p.width * 0.97, z, &mut f);
            f
        };
        let surface = sample(0.);
        let shallow = sample(p.width * 0.08);
        let deep = sample(12. * p.width);
        assert_eq!(surface.height, deep.height);
        assert_eq!(surface.slope, deep.slope);
        assert!(surface.flow.length() > 0.01);
        assert!(shallow.flow.length() < surface.flow.length());
        assert!(deep.flow.length() < 1e-5 && deep.rise.abs() < 1e-5);
    }

    #[test]
    fn oblique_contacts_have_one_height_and_a_continuous_normal_at_the_centre() {
        for kind in [Kind::Wake, Kind::Entry] {
            let mut event = hit(22., 60.);
            event.kind = kind;
            event.velocity.x = 340.;
            let p = Pulse::new(event, 9.81, default(), DVec3::ZERO, 16);
            let b = Basis::new(p.source.point);
            let along = b.project(p.axis).as_vec2().normalize();
            let sample = |v| {
                let mut result = Field::default();
                p.at(&b, v, 0., &mut result);
                result
            };
            let centre = sample(Vec2::ZERO);
            assert!(centre.slope.length() < 1e-5 && centre.flow.length() < 1e-5);
            let eps = 0.0005 * p.width;
            for dir in [along, -along, along.perp(), (along + along.perp()).normalize()] {
                let beside = sample(eps * dir);
                assert!((beside.height - centre.height).abs() < 0.00002 * p.width);
                assert!(beside.slope.length() < 0.015 && beside.flow.length() < 0.01);
                for frac in [0.11, 0.32, 0.45, 0.65, 0.92, 1.27] {
                    let at = p.width * frac * dir;
                    let dx = |v| (sample(at + eps * v).height - sample(at - eps * v).height) / (2. * eps);
                    let diff = (Vec2::new(dx(Vec2::X), dx(Vec2::Y)) - sample(at).slope).length();
                    assert!(diff < 0.005, "{kind:?} at {frac} radius, gradient error {diff}");
                }
            }
        }
    }

    #[test]
    fn displaced_volume_rebounds_and_radial_speeds_follow_the_rim() {
        let mut p = Pulse::new(hit(780., 90.), 9.81, default(), DVec3::ZERO, 7);
        let b = Basis::new(p.source.point);
        let sample = |p: &Pulse, r: f32| {
            let mut f = Field::default();
            p.at(&b, Vec2::X * r, 0., &mut f);
            f
        };
        let t = p.width / p.speed;
        let mut v = 0.;
        let mut absolute = 0.;
        for i in 0..800 {
            let r = (i as f32 + 0.5) * 0.005 * p.width;
            let dv = sample(&p, r).height * r;
            v += dv;
            absolute += dv.abs();
        }
        assert!(v.abs() < 0.012 * absolute);
        p.age = 1.5 * t;
        assert!(sample(&p, 0.).height > 0.);
        let r = 2.74 * p.width;
        let rise = sample(&p, r).rise;
        let dt = t * 0.0005;
        p.age += dt;
        let z = sample(&p, r).height;
        p.age -= 2. * dt;
        assert!((rise - (z - sample(&p, r).height) / (2. * dt)).abs() < 0.005);
    }

    #[test]
    fn event_queue_is_bounded_and_rejects_invalid_hits() {
        let mut events = vec![];
        emit(&mut events, hit(f64::NAN, 2.));
        assert!(events.is_empty());
        for _ in 0..400 { emit(&mut events, hit(40., 2.)); }
        assert_eq!(events.len(), MAX);
    }
}
