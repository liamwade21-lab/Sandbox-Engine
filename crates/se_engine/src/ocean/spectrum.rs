//! Continuous directional wave spectrum. Each mode travels round a great circle.
//! The origin phase is evaluated in f64 on the sphere. Its local derivative
//! gives the GPU and the point sampler the same metre scale tangent plane.

use super::*;
use std::f64::consts::TAU;

mod bound;
mod swell;

pub(super) const PER_BAND: usize = 32;
// The longest band covers nearly twice the log bandwidth and carries
// the narrow wind peak. Sparse directional sampling makes a cross sea
// form a visible repeating lattice from aircraft. Spend the extra modes
// here only. Retain the variance per interval as the count changes.
pub(super) const LONG: usize = 128;
pub(super) const GEOMETRY: usize = LONG + PER_BAND;
pub(super) const GROUPS: usize = LONG / 4;
pub(super) const CURVES: usize = GEOMETRY / 4;
pub(super) const N: usize = LONG + 3 * PER_BAND;

fn band_of(i: usize) -> usize {
    if i < LONG { 0 } else { 1 + (i - LONG) / PER_BAND }
}
pub(super) const SPANS: [f32; 4] = [1728.0, 216.0, 27.0, 3.375];
const EDGE: [f64; 5] = [970.0, 15.0, 1.9, 0.235, 0.028];

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Field {
    pub height: f32,
    pub slope: Vec2,
    pub crest: f32,
    pub flow: Vec2,
    pub rise: f32,
    pub foam: f32,
}

#[derive(Clone, Copy)]
struct Mode {
    axis: DVec3,
    k: f64,
    omega: f64,
    phase: f64,
    weight: f64,
}

pub(super) struct Spectrum {
    modes: [Mode; N],
    fetch: fetch::Fetch,
    incoming: swell::Arrival,
    pub train: [Vec4; N],
    /// Symmetric horizontal strain (diagonal difference, twice the cross
    /// term) and surface orbital velocity, per unit of trace compression.
    pub orbital: [Vec4; GEOMETRY],
    pub peak: f32,
    pub hs: f32,
    pub steepness: f32,
    pub variance: Vec4,
    pub curve: [Vec4; CURVES],
    pub bound: [Vec4; GROUPS],
    pub compression: f32,
    pub cutoff: f32,
    pub area: f32,
}

fn frequency(k: f64, gravity: f64, depth: f64, tension: f64, density: f64) -> f64 {
    ((gravity + tension / density * k * k) * k * (k * depth).tanh()).sqrt()
}

pub(super) fn random(seed: &mut u64) -> f64 {
    *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

// Capillary-gravity onset from balancing Donelan-Pierson growth with
// 4 nu k² damping (Hayes et al., 2013). Estimate the neutral wind at 10 m
// from the wind a half wavelength up using a Charnock + smooth-wall log law.
fn onset(g: f64, l: Liquid) -> f64 {
    if l.air_kg_m3 <= 0. { return f64::INFINITY; }
    let air = l.air_kg_m3 as f64;
    let rho = l.density_kg_m3 as f64;
    let viscosity = l.kinematic_viscosity() as f64;
    let tension = l.tension_n_m as f64 / rho;
    let capillary = (g / tension).sqrt();
    let temp = (l.temperature_k as f64).clamp(40., 1500.);
    let gas_nu = 1.716e-5 * (temp / 273.15).powf(1.5) * 383.55 / (temp + 110.4) / air;
    let mut threshold = f64::INFINITY;
    for ratio in [0.02, 0.04, 0.08, 0.16, 0.32, 0.64, 1.] {
        let k = capillary * ratio;
        let c = (g / k + tension * k).sqrt();
        let half = c * (1. + (4. * viscosity * k * rho / (0.194 * c * air)).sqrt());
        let mut friction = 0.06 * half;
        let mut rough = 0.;
        for _ in 0..3 {
            rough = (0.0144 * friction * friction / g + 0.11 * gas_nu / friction).clamp(1e-8, 0.02);
            friction = 0.41 * half / (0.5 * TAU / k / rough).ln().max(1.);
        }
        threshold = threshold.min(friction * (10. / rough).ln() / 0.41);
    }
    threshold
}

// Smooth intersection of finite-fetch growth and a developed sea. The
// asymptotes are exact, with no kink as the fetch passes through saturation.
fn limited(developed: f64, growing: f64) -> f64 {
    let x = growing.min(developed);
    x / (1. + (x / growing.max(developed).max(1e-10)).powi(6)).powf(1. / 6.)
}

fn wind_sea(g: f64, l: Liquid, speed: f64, fetch: f64) -> (f64, f64) {
    wind_waves(g, l, speed, fetch, onset(g, l))
}

fn wind_waves(g: f64, l: Liquid, speed: f64, fetch: f64, threshold: f64) -> (f64, f64) {
    let active = smooth(0.84, 1.22, (speed / threshold) as f32) as f64;
    let u = speed.clamp(0.1, 65.);
    // Wind stress changes the growth distance, not the limiting wave speed.
    // Relative to the terrestrial calibration of the JONSWAP fetch law.
    let stress = ((l.air_kg_m3 as f64 / 1.225) * (1025. / l.density_kg_m3 as f64)).clamp(0., 30.);
    let x = (g * fetch * stress / (u * u)).max(0.);
    let hs = active * u * u / g * limited(0.22, 0.0016 * x.sqrt());
    let period = u / g * limited(7.69, 0.286 * x.cbrt());
    // Solve omega² = g k tanh(k d) including finite basin depth.
    let k0 = (TAU / period.max(0.02)).powi(2) / g;
    let depth = (l.depth_m as f64).max(0.1);
    let mut k = k0.max((k0 / depth).sqrt());
    for _ in 0..3 {
        let kd = k * depth;
        let t = kd.tanh();
        k -= (k * t - k0) / (t + kd * (1. - t * t));
    }
    (hs.min(25.), k.clamp(TAU / 580., TAU / 0.25))
}

// Brumer et al. 2017, table 1, combined fit for whitecap area in percent
// (10 m neutral winds, 4.56 to 25.10 m/s). The extension above the data
// rolls over smoothly below 10%, rather than whitening an entire storm.
// https://doi.org/10.1175/JPO-D-17-0005.1
fn cap_percent(u: f32) -> f32 {
    let w = 0.0738 * (u - 4.23).max(0.).powf(1.42);
    if w <= 5.4 { w } else { 5.4 + 3.65 * (1. - (-(w - 5.4) / 3.65).exp()) }
}

// Invert the measured response of this spectrum and its foam shader.
// Initial overhead masks at nine winds, threshold 0.20, gave approximately
// ln(area in percent) = 6 - 3.6 c - 0.35 c² for normalized strain c.
// Account for a further 0.13 sigma inside the fully resolved region.
// Averages over the entire image had included the missing outer band.
// This sets a *local breaking criterion*. It cannot force any individual
// frame or protected bay to have that area.
fn cap_cutoff(agitation: f32) -> f32 {
    let log_area = (cap_percent(agitation) + 1e-5).ln();
    ((12.96 + 1.4 * (6. - log_area)).sqrt() - 3.6) / 0.7 + 0.13
}

impl Spectrum {
    pub(super) fn sample_fetch(&mut self, terrain: &Terrain, frame: &Basis, wind: DVec3, level: f64, dt: f32) {
        self.fetch.sample(terrain, frame, wind, level, dt);
    }

    pub(super) fn fetch_m(&self) -> f32 { self.fetch.metres }
    pub(super) fn exposure(&self) -> f32 { self.fetch.exposure }

    /// Significant height before any local attenuation, energy weighted
    /// source age, distance and the direction of travel on arrival.
    pub(super) fn arriving(&self) -> (f64, f64, f64, DVec3) {
        let a = &self.incoming;
        (a.hs2.sqrt(), a.travel_s, a.range_m, a.motion)
    }

    pub fn new(liquid: Liquid, gravity: f32) -> Self {
        let mut seed = liquid.seed ^ 0x4e20_549b_7c13;
        let offset = random(&mut seed);
        let modes = std::array::from_fn(|i| {
            let band = band_of(i);
            let count = if band == 0 { LONG } else { PER_BAND };
            let x = ((i % count) as f64 + random(&mut seed)) / count as f64;
            let k = TAU / (EDGE[band] * (EDGE[band + 1] / EDGE[band]).powf(x));
            // The sequence covers the sphere within each band, even for a small
            // number of samples in the narrow wind peak.
            let z = 2.0 * (0.754877666 * i as f64 + offset).fract() - 1.0;
            let az = TAU * (0.56984029 * i as f64 + random(&mut seed) * 0.096 + offset);
            let r = (1.0 - z * z).sqrt();
            Mode {
                axis: DVec3::new(az.cos() * r, z, az.sin() * r),
                k,
                omega: frequency(k, gravity as f64, liquid.depth_m.max(0.5) as f64,
                    liquid.tension_n_m as f64, liquid.density_kg_m3 as f64),
                phase: random(&mut seed) * TAU,
                weight: (0.5 + random(&mut seed)) * PER_BAND as f64 / count as f64,
            }
        });
        Self { modes, fetch: default(), incoming: default(), train: [Vec4::ZERO; N], orbital: [Vec4::ZERO; GEOMETRY], peak: 0., hs: 0., steepness: 0., variance: Vec4::ZERO, curve: [Vec4::ZERO; CURVES],
            bound: [Vec4::ZERO; GROUPS], compression: 0., cutoff: 4., area: 0. }
    }

    pub fn update(&mut self, frame: &Basis, secs: f64, l: Liquid, g: f32, wind: DVec3, storm: f32) {
        let gravity = g as f64;
        let wind_dir = wind.normalize_or(frame.east);
        let u = wind.length().min(65.);
        let fetch = (self.fetch_m() as f64).min(frame.radius * TAU * 0.25);
        let viscosity = l.kinematic_viscosity().clamp(1e-8, 2.) as f64;
        // Surface activity does not consume the entire liquid column.
        // Lose some wind work to vapour, with the strongest attenuation
        // in short waves passing through the aerated surface layer.
        let boil = l.vapor as f64;
        let mobile = (1.0 - l.ice as f64).powi(2) * (1.0 - 0.28 * boil);
        // Capillary length gives the buoyancy / tension length scale of
        // departing bubbles. Resolve broad overturning patches plus their
        // short ripples. The coalescence scale and amplitudes are estimates,
        // not a prediction of heat flux from a heated solid boundary.
        let cap = (l.tension_n_m as f64 / (gravity * l.density_kg_m3 as f64)).sqrt();
        let excess = ((l.temperature_k - l.boil_k) / l.boil_k.max(1.)).clamp(0., 0.2) as f64;
        let boil_size = (cap * (680. + 3700. * excess)).clamp(0.8, 7.);
        let boil_hs = (0.031 * boil_size * boil).min(l.depth_m as f64 * 0.24);
        let boil_k = TAU / boil_size;
        let (wind_hs, peak_k) = wind_sea(gravity, l, u, fetch);
        // Weak background beyond the surveyed distance. The resolved
        // arrivals from historical weather are added in variance below.
        let open = self.exposure() as f64 * smooth(0., 0.06, l.air_kg_m3) as f64;
        let swell_hs = (0.425 + 0.014 * u) * open * (0.72 + 0.38 * ((l.seed % 997) as f64 / 997.0));
        let swell_k = (TAU / (106.0 * (9.81 / gravity).sqrt())).clamp(TAU / 450., TAU / 35.);
        let mut energy = [0.0; N];
        let mut total = 0.;
        let mut thermal = [0.; N];
        let mut thermal_sum = 0.;
        for (i, m) in self.modes.iter().enumerate() {
            let cos = m.axis.dot(frame.up).clamp(-1., 1.);
            let tangent = m.axis - frame.up * cos;
            let dir = tangent.normalize_or(frame.east);
            let align = dir.dot(wind_dir).clamp(-1., 1.);
            let spread = (0.16 + 0.84 * (1.0 - (-m.k * 0.21).exp())).min(0.85);
            let direction = spread * 0.22 + (1.0 - spread) * (0.5 + 0.5 * align).powi(5);
            // Pierson-Moskowitz in log k with a finite fetch peak. Peak enhancement
            // in omega is narrow, so integrate it over the sampled interval.
            let ratio = peak_k / m.k;
            let sigma = if ratio > 1.0 { 0.083 } else { 0.105 };
            let peak = (-0.5 * ((ratio.sqrt().recip() - 1.) / sigma).powi(2)).exp();
            let pm = ratio.powi(2) * (-1.25 * ratio * ratio).exp() * 2.6f64.powf(peak);
            let remote = (-0.5 * ((m.k / swell_k).ln() / 0.41).powi(2)).exp();
            let viscous = (-2.0 * viscosity * m.k * m.k * (12. / m.omega).max(0.17)).exp();
            let e = (wind_hs.powi(2) * pm * direction + swell_hs.powi(2) * remote * (0.13 + 0.12 * dir.dot(self.fetch.swell_dir)))
                * m.weight * tangent.length_squared().min(0.25) * 4.;
            energy[i] = e.sqrt() * viscous;
            total += e;
            if boil > 0. {
                let a = m.k * cap;
                energy[i] *= (-boil * (0.18 + 0.74 * a.sqrt())).exp();
                let cell = (-0.5 * ((m.k / boil_k).ln() / 0.47).powi(2)).exp();
                let ripple = (-0.5 * ((a * 3.6).ln() / 0.67).powi(2)).exp();
                let power = (cell + 0.00048 * ripple) * m.weight * tangent.length_squared().min(0.25);
                thermal[i] = power * viscous * viscous;
                thermal_sum += power;
            }
            let k = frame.project(dir) * m.k;
            if i < GEOMETRY {
                // Horizontal displacement of an Airy orbit is -A d sin(phi).
                // Its compression tensor is A k cos(phi) d d^T. The sum's
                // dominant eigenvalue sees folds that a scalar trace misses,
                // such as two perpendicular swells in opposite phases.
                let d = frame.project(dir);
                let speed = d * (m.omega / m.k);
                self.orbital[i] = Vec4::new((d.x * d.x - d.y * d.y) as f32, (2. * d.x * d.y) as f32,
                    speed.x as f32, speed.y as f32);
                // Second derivative of asin(direction dot up) across
                // the propagation direction. The leading phase is large,
                // so reduce it in f64, then pass the local correction.
                let tan_lat = cos / tangent.length().max(0.015);
                self.curve[i / 4][i % 4] = (-0.5 * tan_lat / (m.k * frame.radius)) as f32;
            }
            let phase = (m.k * frame.radius * cos.asin() - m.omega * secs + m.phase).rem_euclid(TAU);
            self.train[i] = Vec4::new(k.x as f32, k.y as f32, phase as f32, 0.);
        }
        // For independent phases Hs = 4 sqrt(sum(A_i² / 2)).
        let local2 = wind_hs.powi(2) + swell_hs.powi(2);
        let all2 = local2 + self.incoming.hs2;
        let limit = all2.sqrt().min(l.depth_m as f64 * 0.52);
        let clip = mobile * limit / all2.sqrt().max(1e-12);
        let scale = clip * (local2 / (8.0 * total.max(1e-14))).sqrt();
        let thermal_scale = boil_hs.powi(2) / (8. * thermal_sum.max(1e-14));
        let mut variance = 0.0;
        let mut slope = 0.0;
        self.variance = Vec4::ZERO;
        for (i, m) in self.modes.iter().enumerate() {
            // A bound on ka avoids exploding short modes in a gale.
            let mut a = energy[i] * scale;
            if i < LONG && self.incoming.hs2 > 0. {
                a = (a * a + self.incoming.weight(i) * clip * clip / 8.).sqrt();
            }
            if boil > 0. {
                a = (a * a + thermal[i] * thermal_scale).sqrt();
            }
            let a = a.min((0.096 + 0.045 * storm as f64) / m.k);
            self.train[i].w = a as f32;
            variance += 0.5 * a * a;
            slope += 0.5 * (a * m.k).powi(2);
            let packet = self.train[i];
            self.variance[band_of(i)] += 0.5 * packet.xy().length_squared() * packet.w.powi(2);
        }
        self.bound = bound::weights(&self.train);
        self.hs = (4. * variance.sqrt()) as f32;
        let swell_share = swell_hs.powi(2) / local2.max(1e-12);
        let local_k = peak_k.ln() + (swell_k / peak_k).ln() * swell_share;
        let bulk = local_k + (self.incoming.log_k - local_k) * self.incoming.hs2 / all2.max(1e-12);
        let share = boil_hs.powi(2) / ((limit * mobile).powi(2) + boil_hs.powi(2)).max(1e-14);
        self.peak = (TAU / (bulk + (boil_k.ln() - bulk) * share).exp()) as f32;
        self.steepness = slope.sqrt() as f32;
        // Approximate the inverse tail probability of the normalized sum.
        // 5 m/s is usually glassy between crests. At gale force a substantial
        // fraction of the surface carries spume, even away from the coast.
        self.compression = (self.variance.x + self.variance.y).sqrt();
        let stress = (l.air_kg_m3 as f64 / 1.225 * 1025. / l.density_kg_m3 as f64).clamp(0., 20.).powf(0.32);
        let agitation = (u * stress * mobile.sqrt() / (1. + 85. * viscosity).sqrt()) as f32;
        self.cutoff = cap_cutoff(agitation);
        self.area = cap_percent(agitation) * 0.01 * smooth(0.025, 0.28, self.hs);
    }

    // Offshore breaking is a compression event. The resolved bands share
    // a common threshold with the GPU, including the thermal mobility term.
    pub fn breaking(&self, crest: f32) -> f32 {
        smooth(self.cutoff - 0.32, self.cutoff + 0.57, crest / self.compression.max(0.02))
    }

    pub fn at(&self, xy: Vec2, below: f32) -> Field {
        let mut out = Field::default();
        let mut shear = Vec2::ZERO;
        let mut sum = bound::Group::default();
        let dist = xy.abs().max_element();
        let weights = [SPANS[0], SPANS[1]].map(|span| 1. - smooth(0.34, 0.49, dist / span));
        // Only geometric modes affect buoyancy. Avoid an exponential
        // per wave when sampling at or above the surface.
        for (i, m) in self.modes[..GEOMETRY].iter().enumerate() {
            let mode = self.train[i];
            let weight = weights[(i >= LONG) as usize];
            if mode.w * weight < 1e-7 { continue; }
            let k = mode.xy();
            let (s, c) = (xy.dot(k) + mode.z).sin_cos();
            let a = mode.w * weight;
            let km = m.k as f32;
            let decay = if below > 0. { (-below * km).exp() } else { 1. };
            let q = if i < LONG {
                let w = self.bound[i / 4][i % 4];
                sum.add(k, Vec2::new(c, s) * (mode.w * w), m.omega as f32, decay);
                0.5 * (km - w * w) * mode.w
            } else {
                (mode.w * km * 0.65).min(0.09)
            };
            let offset = c + q * (2.0 * c * c - 1.0);
            let derivative = s * (1.0 + 4.0 * q * c);
            out.height += a * offset;
            out.slope -= k * (a * derivative);
            let strain = a * m.k as f32 * c;
            out.crest += strain;
            shear += self.orbital[i].xy() * strain;
            let speed = m.omega as f32 * a * decay;
            out.flow += k * (speed * c / m.k as f32);
            out.rise += speed * s * (1. + 4. * q * c * decay);
        }
        sum.apply(&mut out, weights[0]);
        out.crest = principal_compression(out.crest, shear);
        out.foam = self.breaking(out.crest);
        out
    }
}

fn principal_compression(trace: f32, shear: Vec2) -> f32 {
    0.5 * (trace + shear.length())
}

pub(super) fn shoal(depth: f32, hs: f32, peak_m: f32, f: &mut Field) {
    // Linear group speed falls in the surf zone. Conserve flux until a
    // depth-limited bore sheds its excess energy in the swash.
    // A unit variance compression is a more stable trigger across spectra
    // than one absolute slope threshold. The target area rises roughly with
    // the cube of effective wind. Resolve a finite width around its quantile.
    let kd = (std::f32::consts::TAU * depth.max(0.01) / peak_m.max(0.1)).clamp(0.01, 12.);
    let flux = (1.0 + 2.0 * kd / (2.0 * kd).sinh()) * kd.tanh().sqrt();
    let amplify = flux.max(0.28).sqrt().recip();
    let limit = 0.73 * depth.max(0.0);
    let breaker = smooth(0.50, 1.22, hs * amplify / limit.max(0.08));
    let swash = (0.12 + hs * 0.21).min(1.3);
    let gain = amplify.min((limit + swash) / hs.max(0.01)) * smooth(-swash, 0.05, depth);
    let spill = smooth(-0.12, 0.88, f.height / hs.max(0.02) * 2.8 + f.crest * 1.8);
    let shore = breaker * (0.08 + 0.84 * spill) * smooth(-swash, 0.015, depth);
    f.foam = (shore + f.foam).min(1.) * smooth(0.025, 0.28, hs);
    f.height *= gain;
    f.slope *= gain;
    f.rise *= gain;
    f.flow *= gain;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ocean(speed: f64, g: f32, l: Liquid, point: DVec3, t: f64) -> Spectrum {
        let basis = Basis::new(point);
        let mut ocean = Spectrum::new(l, g);
        ocean.update(&basis, t, l, g, basis.east * speed, smooth(11., 31., speed as f32));
        ocean
    }

    #[test]
    fn repeatable_modes_and_no_singularity_at_poles_or_cube_edges() {
        for d in [DVec3::X, DVec3::Y, DVec3::NEG_Y, DVec3::ONE.normalize(), DVec3::new(-1., 0., -1e-10)] {
            let sample = |seed| ocean(12., 9.81, Liquid { seed, ..default() }, d * 6.37e6, 8.3e8);
            let a = sample(901);
            assert_eq!(a.train, sample(901).train);
            assert_ne!(a.train, sample(902).train);
            for m in a.train { assert!(m.is_finite() && m.w >= 0.); }
            let f = a.at(Vec2::new(6., 3.), 0.);
            assert!(f.height.is_finite() && f.flow.is_finite() && f.slope.is_finite());
            assert!((0.0..=1.0).contains(&f.foam));
        }
    }

    #[test]
    fn moving_the_origin_preserves_a_crest_on_a_cube_edge() {
        let radius = 6.37e6;
        let p = DVec3::new(1., 0.7, -1.).normalize() * radius;
        let frame = Basis::new(p);
        let xy = Vec2::new(3.45, -2.71);
        let next = (p + frame.lift(xy)).normalize() * radius;
        let clock = 8.3e8;
        let a = ocean(9., 9.81, default(), p, clock).at(xy, 0.);
        let b = ocean(9., 9.81, default(), next, clock).at(Vec2::ZERO, 0.);
        assert!((a.height - b.height).abs() < 0.0002, "{} {}", a.height, b.height);
        assert!(a.slope.distance(b.slope) < 0.00025);
        assert!((a.rise - b.rise).abs() < 0.001);
    }

    #[test]
    fn slope_and_vertical_velocity_predict_actual_surface_motion() {
        let point = DVec3::X * 2.2e7;
        let f = |time| ocean(14., 8.7, default(), point, time);
        let now = f(0.);
        let delta = 0.001;
        let p = Vec2::new(-0.5, 2.);
        let sample = now.at(p, 0.);
        let dx = |axis: Vec2| (now.at(p + axis * delta, 0.).height
            - now.at(p - axis * delta, 0.).height) / (2. * delta);
        let rate = (f(0.001).at(p, 0.).height - f(-0.001).at(p, 0.).height) / 0.002;
        assert!((dx(Vec2::X) - sample.slope.x).abs() < 0.001);
        assert!((dx(Vec2::Y) - sample.slope.y).abs() < 0.001);
        assert!((sample.rise - rate).abs() < 0.001);
        assert!(now.at(p, 300.).flow.length() < 0.015);
    }

    #[test]
    fn stress_gravity_mobility_and_basin_depth_control_the_spectrum() {
        let f = |speed, gravity, fluid| ocean(speed, gravity, fluid, DVec3::Y * 1.9e6, 3.);
        let calm = f(1.0, 9.81, default());
        let wind = f(10.0, 9.81, default());
        let low = f(10.0, 2.5, default());
        let storm = f(33.0, 9.81, default());
        assert!(calm.hs < wind.hs && wind.hs < storm.hs && storm.hs <= 26.);
        assert!(low.hs > wind.hs && low.peak > wind.peak);
        assert!(storm.cutoff < wind.cutoff && wind.cutoff < calm.cutoff);
        let frozen = f(33., 9.81, Liquid { ice: 1., ..default() });
        assert_eq!(frozen.hs, 0.);
        let viscous = f(10., 9.81, Liquid { viscosity_pa_s: 95., ..default() });
        assert!(viscous.steepness < wind.steepness * 0.76);
        let shallow = f(33., 9.81, Liquid { depth_m: 2., ..default() });
        assert!(shallow.hs <= 1.041);
        let vacuum = f(10., 9.81, Liquid { air_kg_m3: 0., ..default() });
        assert_eq!(vacuum.hs, 0.);
    }

    #[test]
    fn surface_boiling_stirs_still_water_and_leaves_long_swells_mobile() {
        let p = DVec3::Y * 6.3e6;
        let hot = Liquid::default().at_temperature(394.);
        assert_eq!(hot.vapor, 1.);
        let calm = |g, t| ocean(0., g, Liquid { air_kg_m3: 0., ..hot }, p, t);
        let still = calm(9.81, 3.);
        let rare = calm(2., 3.);
        assert!(still.hs > 0.01 && still.hs < 0.25 && still.peak > 0.7);
        assert!(still.variance.w > 0. && rare.peak > still.peak && rare.hs > still.hs);
        assert_ne!(still.at(Vec2::ZERO, 0.).height, calm(9.81, 4.).at(Vec2::ZERO, 0.).height);
        let hot_sea = ocean(15., 9.81, hot, p, 3.);
        let cool = ocean(15., 9.81, Liquid { vapor: 0., ..hot }, p, 3.);
        assert!(hot_sea.hs > 0.3 * cool.hs && hot_sea.hs < 0.85 * cool.hs);
    }

    #[test]
    fn moderate_wind_starts_breaking_before_a_gale_and_storm_coverage_saturates() {
        assert_eq!(cap_percent(3.), 0.);
        assert!((1.3..1.42).contains(&cap_percent(12.)));
        assert!((5.0..5.3).contains(&cap_percent(24.)));
        assert!((8.0..10.).contains(&cap_percent(65.)));
        assert!(cap_cutoff(3.) > 3. && cap_cutoff(12.) < 1.6);
        for i in 1..=800 {
            let u = i as f32 * 0.1;
            assert!(cap_cutoff(u) >= 0.9 && cap_cutoff(u) <= cap_cutoff(u - 0.1) + 1e-5);
        }
    }

    #[test]
    fn perpendicular_swell_does_not_cancel_a_crest() {
        // A compressing train in x, expanding train in y and a 45 degree rotation.
        assert_eq!(principal_compression(0., Vec2::new(0.5, 0.)), 0.25);
        assert_eq!(principal_compression(0., Vec2::new(0., 0.5)), 0.25);
        assert_eq!(principal_compression(0.6, Vec2::ZERO), 0.3);
        assert_eq!(principal_compression(-0.7, Vec2::new(-0.7, 0.)), 0.);
    }

    #[test]
    fn dispersion_limits_and_surface_tension() {
        let w = |k, d, tension| frequency(k, 9.81, d, tension, 1000.);
        assert!((w(0.009, 0.1, 0.) / 0.009 - 0.981f64.sqrt()).abs() < 1e-6);
        assert!((w(0.1, 120., 0.).powi(2) - 0.981).abs() < 1e-8);
        assert!(w(800., 1., 0.072) > 2. * w(800., 1., 0.));
    }

    fn hydrocarbon() -> Liquid {
        Liquid {
            air_kg_m3: 4.8, density_kg_m3: 610., temperature_k: 94., viscosity_pa_s: 0.0008,
            tension_n_m: 0.028, depth_m: 200., hydrocarbon: 0.95, water: 0., ..default()
        }
    }

    #[test]
    fn capillary_onset_tracks_viscosity_atmosphere_and_solvent() {
        let water = Liquid::default();
        let lake = hydrocarbon();
        assert!((1.5..2.1).contains(&onset(9.81, water)));
        assert!((0.4..0.72).contains(&onset(1.354, lake)));
        let thick = Liquid { viscosity_pa_s: 0.04, ..water };
        let mid = Liquid { viscosity_pa_s: 0.01, ..water };
        assert!(onset(9.81, thick) > onset(9.81, mid) && onset(9.81, mid) > onset(9.81, water));
        let vacuum = Liquid { air_kg_m3: 0., ..water };
        assert_eq!(wind_sea(9.81, vacuum, 40., 1e6).0, 0.);
        assert_eq!(wind_sea(1.354, lake, 0.35, 100_000.).0, 0.);
    }

    #[test]
    fn developed_seas_saturate_and_shallow_water_shortens_the_peak() {
        let water = Liquid::default();
        let dense = Liquid { air_kg_m3: 5., ..water };
        let (small, short_k) = wind_sea(9.81, water, 15., 500.);
        let (large, long_k) = wind_sea(9.81, water, 15., 50_000.);
        assert!(small < 0.22 && (large / small - 10.).abs() < 0.1);
        assert!(short_k > long_k && wind_sea(9.81, dense, 15., 500.).0 > small);
        let (open, open_k) = wind_sea(9.81, water, 15., 2e6);
        assert!((4.8..5.2).contains(&open));
        assert!((wind_sea(9.81, dense, 15., 2e6).0 - open).abs() < 0.1);
        let shallow = Liquid { depth_m: 3., ..water };
        assert!(wind_sea(9.81, shallow, 15., 2e6).1 > open_k);
    }

    #[test]
    fn lake_storm_height_and_peak_period_match_hydrocarbon_scale() {
        let l = hydrocarbon();
        let g = 1.354;
        let frame = Basis::new(DVec3::X * 2_574_910.);
        let mut sea = Spectrum::new(l, g);
        sea.fetch.metres = 40_000.;
        sea.update(&frame, 2e8, l, g, frame.east * 1.5, 0.);
        let period = (std::f32::consts::TAU * sea.peak / g).sqrt();
        // Detelich et al. (2026), average storm on a large polar lake.
        assert!((0.15..0.48).contains(&sea.hs) && (6.0..10.5).contains(&period));
        sea.update(&frame, 2e8, l, g, frame.east * 1.7, 0.);
        assert!((0.3..0.55).contains(&sea.hs));
        sea.fetch.metres = 100_000.;
        sea.update(&frame, 2e8, l, g, frame.east * 4., 0.);
        assert!((2.0..3.3).contains(&sea.hs));
    }

    #[test]
    fn exposed_ocean_keeps_swell_without_local_wind() {
        let l = Liquid::default();
        let frame = Basis::new(DVec3::X * 6_371_000.);
        let mut sea = Spectrum::new(l, 9.81);
        sea.update(&frame, 0., l, 9.81, DVec3::ZERO, 0.);
        assert_eq!(sea.hs, 0.);
        sea.fetch.exposure = 0.8;
        sea.fetch.metres = 1_300_000.;
        sea.update(&frame, 0., l, 9.81, DVec3::ZERO, 0.);
        assert!(sea.hs > 0.2 && sea.peak > 65.);
        sea.update(&frame, 0., l, 9.81, frame.east * 34., 1.);
        assert!(sea.hs > 12. && sea.steepness > 0.1);
    }

    #[test]
    fn breakers_lose_amplitude_above_the_runup() {
        let mut f = Field { height: 2., crest: 0.15, ..default() };
        shoal(1., 2., 60., &mut f);
        assert!(f.height < 1.4 && f.foam > 0.5);
        shoal(-4., 2., 60., &mut f);
        assert_eq!(f.height, 0.);
    }
}
