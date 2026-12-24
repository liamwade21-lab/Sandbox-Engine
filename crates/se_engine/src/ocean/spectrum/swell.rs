//! Incoming swell from the weather that could have generated it.
//!
//! Backtrace two source rings in three frequency bands along the fetch
//! survey's unobstructed arcs. Evaluate the same weather field at departure,
//! without a global ocean grid or a dependence on how long the player has
//! stayed on this body. This is sparse quadrature, not a hindcast database.

use super::*;
use se_core::weather::{Climate, sun_after, weather_at};

pub(super) struct Arrival {
    energy: [f64; LONG],
    pub(super) hs2: f64,
    pub(super) log_k: f64,
    pub(super) travel_s: f64,
    pub(super) range_m: f64,
    pub(super) motion: DVec3,
}

impl Default for Arrival {
    fn default() -> Self {
        Self { energy: [0.; LONG], hs2: 0., log_k: 0., travel_s: 0., range_m: 0., motion: DVec3::ZERO }
    }
}

impl Arrival {
    pub(super) fn weight(&self, i: usize) -> f64 {
        self.energy.get(i).copied().unwrap_or(0.)
    }
}

#[derive(Clone, Copy)]
struct Bin {
    k: f64,
    speed: f64,
    loss: f64,
}

// d omega / dk for the same gravity-capillary dispersion as the modes.
// The last term vanishes in deep water. Limit the path to the active
// thickness of the basin, independent of any particular near-shore tile.
fn bin(k: f64, g: f64, l: Liquid) -> Bin {
    let d = (l.depth_m as f64).max(0.5);
    let b = l.tension_n_m as f64 / l.density_kg_m3 as f64;
    let t = (k * d).tanh();
    let omega = ((g + b * k * k) * k * t).sqrt();
    let speed = ((g + 3. * b * k * k) * t + (g + b * k * k) * k * d * (1. - t * t))
        / (2. * omega);
    Bin { k, speed, loss: 4. * l.kinematic_viscosity() as f64 * k * k }
}

// Travel on the sphere. The propagation direction at the source is
// rarely the observer's compass direction. Keep it tangent to that shore.
fn path(frame: &Basis, out: DVec3, distance: f64) -> (DVec3, DVec3) {
    let (s, c) = (distance / frame.radius).sin_cos();
    (frame.up * c + out * s, frame.up * s - out * c)
}

fn partition(k: f64, source_peak: f64) -> f64 {
    // Equal intervals in log wavelength. A smooth spectral envelope avoids
    // snapping between swell trains as a remote storm builds and decays.
    let x = (k / source_peak).ln() / 0.55;
    0.68 * (-0.5 * x * x).exp()
}

fn surviving(bin: Bin, distance: f64, height: f64) -> f64 {
    // Observed open-ocean energy e-folding lengths run from about 2,800 km
    // for steep swell to >20,000 km. Scale with wavelength on other worlds.
    // https://doi.org/10.1029/2008GL037030
    let turbulent = smooth(0.025, 0.17, (bin.k * height) as f32) as f64;
    let waves = 140_000. + (19_600. - 140_000.) * turbulent;
    (-distance * (bin.k / (TAU * waves) + bin.loss / bin.speed)).exp()
}

// Positive flux towards the receiver. The azimuthal mean of max(cos,0)^4
// is 3/16. A steady wind has the same integrated energy at every heading.
fn spread(wind: DVec3, toward: DVec3) -> f64 {
    let alignment = wind.dot(toward).max(0.);
    (16. / 3.) * (alignment * alignment / wind.length_squared().max(1e-9)).powi(2)
}

struct Source {
    wind: DVec3,
    mobile: f64,
}

// Two independent quadrature nodes along each bearing. The length of
// water *beyond* the source limits the formation of its outgoing train.
const STATIONS: [(f64, f64); 2] = [(255_000., 0.46), (1_090_000., 0.54)];

fn integrate(
    frame: &Basis, g: f64, l: Liquid, modes: &[Mode; N],
    rays: impl Iterator<Item = (DVec3, f64)>, sample: impl Fn(DVec3, f64) -> Source,
) -> Arrival {
    let mut result = Arrival::default();
    if l.air_kg_m3 <= 0. || l.ice >= 0.999 || frame.radius * 1.571 < STATIONS[0].0 { return result; }
    let scale = (9.81 / g).sqrt().clamp(0.32, 1.56);
    let bins = [57., 145., 369.].map(|w| bin(TAU / (w * scale), g, l));
    let threshold = onset(g, l);
    let mut weights = [[0.; LONG]; 3];
    let mut received = [0.; 3];
    let headings: [DVec3; LONG] = std::array::from_fn(|i| {
        let m = modes[i];
        (m.axis - frame.up * frame.up.dot(m.axis)).normalize_or_zero()
    });
    for (out, runway) in rays {
        for (distance, fraction) in STATIONS {
            if runway <= distance { continue; }
            let length = (runway - distance).min(1.2 * distance);
            let gate = smooth(0., 0.30, (length / distance) as f32) as f64;
            let (point, toward) = path(frame, out, distance);
            for (band, &bin) in bins.iter().enumerate() {
                let travel = distance / bin.speed;
                let source = sample(point, travel);
                let beam = spread(source.wind, toward);
                if source.mobile <= 0. || beam <= 0. { continue; }
                let (height, peak) = wind_waves(g, l, source.wind.length(), length, threshold);
                let e = (height * source.mobile).powi(2) * partition(bin.k, peak)
                    * surviving(bin, distance, height) * gate * beam * fraction
                    * (0.26 / fetch::RAYS as f64);
                if e <= 1e-14 { continue; }
                result.travel_s += travel * e;
                result.range_m += distance * e;
                result.motion -= out * e;
                result.log_k += bin.k.ln() * e;
                received[band] += e;
                for (weight, heading) in weights[band].iter_mut().zip(headings) {
                    *weight += e * (0.5 - 0.5 * heading.dot(out)).clamp(0., 1.).powi(7);
                }
            }
        }
    }
    result.hs2 = received.iter().sum();
    if result.hs2 > 0. {
        result.travel_s /= result.hs2;
        result.range_m /= result.hs2;
        result.log_k /= result.hs2;
        result.motion /= result.hs2;
    }
    // Preserve the variance of each arriving band even when the procedural
    // directions sparsely sample it. Weight near the mode poles tends to zero.
    for (band, &height2) in received.iter().enumerate() {
        if height2 == 0. { continue; }
        let mut sum = 0.;
        for (a, m) in weights[band].iter_mut().zip(modes) {
            let r = (m.k / bins[band].k).ln() / 0.41;
            let latitude = frame.up.dot(m.axis);
            *a *= m.weight * (-0.5 * r * r).exp() * (1. - latitude * latitude).clamp(0., 0.25);
            sum += *a;
        }
        if sum > 0. {
            for (energy, a) in result.energy.iter_mut().zip(weights[band]) {
                *energy += a * (height2 / sum);
            }
        }
    }
    result
}

impl Spectrum {
    pub(in crate::ocean) fn offshore(
        &mut self, frame: &Basis, climate: &Climate, sun: DVec3, jd: f64, l: Liquid, g: f32, kelvin: f32,
    ) {
        self.incoming = integrate(frame, g as f64, l, &self.modes,
            self.fetch.swell_paths(frame), |p, travel| {
                let star = sun_after(climate, sun, -travel);
                let weather = weather_at(climate, p, star, jd - travel / 86_400.);
                let basis = Basis::new(p * frame.radius);
                let (wind, _) = weather_wind(&basis, weather, l.air_kg_m3);
                let temperature = local_temperature(&basis, star, climate.tidal_lock, kelvin, l);
                let width = (l.freeze_k * 0.008).clamp(0.2, 3.0);
                let ice = smooth(-width, width, l.freeze_k - temperature);
                let gas = smooth(-width, width, temperature - l.boil_k);
                let mobile = (1. - ice).powi(2) * (1. - 0.28 * gas);
                Source { wind, mobile: mobile as f64 }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn exposed(wind: f64, length: f64, mobile: f64) -> Arrival {
        let f = Basis::new(DVec3::X * 6_371_000.);
        let l = Liquid::default();
        let sea = Spectrum::new(l, 9.81);
        integrate(&f, 9.81, l, &sea.modes, [(-f.east, length)].into_iter(), |p, _| {
            Source { wind: DVec3::Y.cross(p) * wind, mobile }
        })
    }

    #[test]
    fn arriving_energy_needs_open_water_and_a_source_aimed_at_the_receiver() {
        let incoming = exposed(19., 2e6, 1.);
        assert!(incoming.hs2 > 0.1 && incoming.travel_s > 10_000.);
        assert!((incoming.energy.iter().sum::<f64>() - incoming.hs2).abs() < 1e-10);
        assert!(incoming.motion.dot(-DVec3::Z) > 0.99);
        assert_eq!(exposed(-19., 2e6, 1.).hs2, 0.);
        assert_eq!(exposed(19., 110_000., 1.).hs2, 0.);
        assert_eq!(exposed(19., 2e6, 0.).hs2, 0.);
        assert!(exposed(19., 500_000., 1.).hs2 < incoming.hs2);
        assert_eq!(exposed(19., 2e6, 1.).energy, incoming.energy);
    }

    #[test]
    fn deep_swell_disperses_and_viscous_liquid_damps_it_in_transit() {
        let l = Liquid { depth_m: 2000., ..default() };
        let k = TAU / 143.;
        let long = bin(k, 9.81, l);
        let short = bin(4. * k, 9.81, l);
        let diffuse = bin(k, 9.81, Liquid { viscosity_pa_s: 1., ..l });
        assert!((long.speed - 0.5 * (9.81 / k).sqrt()).abs() < 1e-4);
        assert!((long.speed / short.speed - 2.).abs() < 1e-4);
        let distant = surviving(long, 1e6, 2.);
        assert!(distant > 0.5 && distant < surviving(long, 1e5, 2.));
        assert!(surviving(short, 1e6, 2.) < distant);
        assert!(surviving(diffuse, 1e6, 2.) < distant * 0.7);
    }

    #[test]
    fn source_clock_separates_a_remote_impulse_into_arriving_bands() {
        let f = Basis::new(DVec3::X * 6_371_000.);
        let l = Liquid { depth_m: 2000., ..default() };
        let sea = Spectrum::new(l, 9.81);
        let moment = |lambda: f64| {
            let time = STATIONS[0].0 / bin(TAU / lambda, 9.81, l).speed;
            let calls = Cell::new(0);
            let train = integrate(&f, 9.81, l, &sea.modes, [(-f.east, 600_000.)].into_iter(),
                |p, t| {
                    calls.set(calls.get() + 1);
                    let wind = if (t - time).abs() < 5. { 19. } else { 0. };
                    Source { wind: DVec3::Y.cross(p) * wind, mobile: 1. }
                });
            assert_eq!(calls.get(), 3);
            assert!(train.hs2 > 0. && (train.travel_s - time).abs() < 1e-6);
            assert!(((TAU / lambda).ln() - train.log_k).abs() < 1e-6);
            train
        };
        let long = moment(369.);
        let short = moment(57.);
        assert!(long.travel_s < short.travel_s * 0.45);
    }

    #[test]
    fn source_paths_stay_tangent_on_both_sides_of_a_pole() {
        let f = Basis::new(DVec3::Y * 2_000_000.);
        for bearing in [f.north, f.east, -f.east] {
            let (point, heading) = path(&f, bearing, 1_000_000.);
            let end = point * 0.5_f64.cos() + heading * 0.5_f64.sin();
            assert!(point.dot(heading).abs() < 1e-12);
            assert!(end.distance(f.up) < 1e-12);
        }
    }
}
