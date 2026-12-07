//! What a collision lights (architecture-throw.md B8, "P8d-A, the stars' look"; port guide §9.2 row 10): every frame,
//! after the bridge, the thrown stars and the hot bodies go to SE's own lighting as loose lights
//! ([`LooseLights`], which `system.rs` `sun_list` reads for every body and for the hero's and props' light).
//!
//! - Thrown stars ([`LooseSource::ThrownStars`]): every star, white dwarf and neutron star of [`ThrownStars`] (a black
//!   hole shines nothing) with its `ThrownBodies` entry's place, radius and temperature and its own luminosity: `full`, a
//!   sun like any other. Gone with its collision or when it is no longer there.
//! - Hot bodies ([`LooseSource::HotBodies`]): US's rule for who (`LightSystem.EmitsLight`, rendering-impacts.md §5.5: a
//!   body, not a fragment, not a black hole, whose surface is at least [`tune::HOT_LIGHT_K`]) and its colour (the
//!   blackbody's at its surface temperature, the temperature SE's lighting colours it by); its strength is its real
//!   visible output on SE's scale, `(R / R_sun)^2` times the visible Planck ratio of its surface against the Sun's
//!   ([`star_relative_luminance`], the ground's glow's), because SE lights by real flux and US's light strengths are
//!   Unity units with no meaning here. Not `full`: never a body's main light or the scale's reference, never shown
//!   brighter than the main sun. A hot thrown body (or what swallowed a target) has no `on`; a hot catalog target has
//!   `on` set to itself, so it lights its moons and not itself. At most [`tune::HOT_LIGHTS`] a frame, the strongest.
//!   Fragments are no lights: US's fragment lights are developer-only (`EnableFragmentLights` false).

use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::units::{SOLAR_LUMINOSITY_W, SOLAR_RADIUS_KM, SOLAR_TEFF};
use se_core::usim::StarKind;

use super::body_override::{LooseLight, LooseLights, LooseSource};
use super::bridge::{ThrownBodies, ThrownStars};
use super::worlds::{Kind, ThrowWorlds};
use super::{BodyOverrides, StarLight, tune};

/// SE's three wavelengths' `h c / (lambda k)` (K; 610, 550 and 465 nm), as `usim/blackbody.wesl` `star_relative_luminance`
/// and planet.wesl `thermal_emission` weigh a glowing surface (a test reads the shader's).
const PLANCK_C: [f64; 3] = [23587.0, 26160.0, 30942.0];
/// Their luminance weights (Rec. 709), as the shader's.
const LUMINANCE: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// The luminance of a surface at `t` K against a star's surface at `ts` K (Planck's law at SE's three wavelengths): the
/// CPU side of `usim/blackbody.wesl` `star_relative_luminance`, the rule the ground's glow and the hot fragments are
/// drawn by, so a hot body lights its neighbours as brightly as it is drawn. 0 below 1 K.
pub(super) fn star_relative_luminance(t: f64, ts: f64) -> f64 {
    if !(t >= 1.0) {
        return 0.0;
    }
    PLANCK_C.iter().zip(LUMINANCE).map(|(&c, w)| w * (c * (1.0 / ts - 1.0 / t)).exp() * (1.0 - (-c / ts).exp()) / (1.0 - (-c / t).exp())).sum()
}

/// A hot body's light as SE's lighting takes it: its visible output against the Sun's, `(R / R_sun)^2` times
/// [`star_relative_luminance`] against the Sun's surface, as a luminosity (W) with its surface temperature.
fn hot_light(radius_m: f64, temperature_k: f64) -> StarLight {
    let r = radius_m / (SOLAR_RADIUS_KM * 1000.0);
    StarLight { luminosity_w: SOLAR_LUMINOSITY_W * r * r * star_relative_luminance(temperature_k, SOLAR_TEFF), temperature_k }
}

/// Whether a surface at `t` K lights its neighbours (US's rule).
fn hot(t: f32) -> bool {
    t.is_finite() && t >= tune::HOT_LIGHT_K
}

/// Every frame after the bridge (and the supernovae), before SE's lighting: the thrown stars' and the hot bodies' lights.
pub(super) fn publish_lights(
    mut worlds: ResMut<ThrowWorlds>,
    thrown: Res<ThrownBodies>,
    stars: Res<ThrownStars>,
    overrides: Res<BodyOverrides>,
    mut lights: ResMut<LooseLights>,
    mut hot_list: Local<Vec<LooseLight>>,
) {
    if worlds.is_empty() && thrown.0.is_empty() {
        if lights.iter().next().is_some() {
            lights.set(LooseSource::ThrownStars, []);
            lights.set(LooseSource::HotBodies, []);
        }
        return;
    }
    let shining = stars.0.iter().filter(|s| s.kind != StarKind::BlackHole && s.luminosity_w > 0.0).filter_map(|s| {
        let b = thrown.0.get(s.index)?;
        let light = StarLight { luminosity_w: s.luminosity_w, temperature_k: f64::from(b.temperature_k) };
        Some(LooseLight { pos: b.pos, radius_m: b.radius_m, light, full: true, on: None })
    });
    lights.set(LooseSource::ThrownStars, shining);
    hot_list.clear();
    // Hot thrown bodies (also what swallowed a target): not fragments, not star-like (they shine as stars), not black holes.
    for (i, b) in thrown.0.iter().enumerate() {
        if b.kind == Kind::Thrown && !b.black_hole && stars.at(i).is_none() && hot(b.temperature_k) {
            // (A thrown planet's own light does not light it: its body's ground would be lit from its centre.)
            hot_list.push(LooseLight { pos: b.pos, radius_m: b.radius_m, light: hot_light(b.radius_m, f64::from(b.temperature_k)), full: false, on: b.planet });
        }
    }
    // Hot catalog targets (planets, moons: a star thrown at shines through its override), lighting all but themselves.
    for c in worlds.iter_mut() {
        let target = c.target;
        if matches!(target, ObjectRef::Star(_)) || !c.target_alive() {
            continue;
        }
        let Some(o) = overrides.get(target).filter(|o| !o.gone) else { continue };
        let Some(t) = c.main_body().filter(|b| StarKind::of(b).is_none()).and_then(|b| b.temperature).map(|t| t.surface) else { continue };
        if hot(t) {
            hot_list.push(LooseLight { pos: o.pos, radius_m: o.radius_m, light: hot_light(o.radius_m, f64::from(t)), full: false, on: Some(target) });
        }
    }
    strongest(&mut hot_list, tune::HOT_LIGHTS);
    lights.set(LooseSource::HotBodies, hot_list.iter().copied());
}

/// Keeps the `n` most luminous of `list`.
fn strongest(list: &mut Vec<LooseLight>, n: usize) {
    if list.len() > n {
        list.sort_by(|a, b| b.light.luminosity_w.total_cmp(&a.light.luminosity_w));
        list.truncate(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use se_core::upos::UPos;

    /// The CPU's ratio is the shader's: the same constants in `usim/blackbody.wesl`, 1 for the Sun against itself, and
    /// the ground glow's measured scale (2,000 K is 36 times sunlit ground of albedo 0.3 at 1 AU: `surface/draw.rs`).
    #[test]
    fn the_visible_ratio_is_the_shaders() {
        let wesl = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/shaders/usim/blackbody.wesl")).unwrap();
        let body = &wesl[wesl.find("fn star_relative_luminance").unwrap()..];
        let body = &body[..body.find("\n}").unwrap()];
        assert!(body.contains("vec3<f32>(23587.0, 26160.0, 30942.0)") && body.contains("vec3<f32>(0.2126, 0.7152, 0.0722)"), "{body}");
        assert_eq!(PLANCK_C, [23587.0, 26160.0, 30942.0]);
        assert!((star_relative_luminance(SOLAR_TEFF, SOLAR_TEFF) - 1.0).abs() < 1e-12);
        assert_eq!(star_relative_luminance(0.5, SOLAR_TEFF), 0.0);
        assert_eq!(star_relative_luminance(f64::NAN, SOLAR_TEFF), 0.0);
        // Sunlit ground of albedo 0.3 at 1 AU shines 0.3 (R_sun / AU)^2 of the Sun's surface.
        let sunlit = 0.3 * (SOLAR_RADIUS_KM * 1000.0 / se_core::units::METERS_PER_AU).powi(2);
        let k = star_relative_luminance(2000.0, SOLAR_TEFF) / sunlit;
        assert!((30.0..42.0).contains(&k), "{k}");
        // A Moon-sized body at 3,000 K: (R / R_sun)^2 = 6.24e-6 times a ratio of about 0.016, some 1e-7 of the Sun's
        // output (from 20,000 km away it outshines the Sun 5 times over, as its disc and its surface say).
        let l = hot_light(1.7374e6, 3000.0).luminosity_w / SOLAR_LUMINOSITY_W;
        assert!((8.0e-8..1.2e-7).contains(&l), "{l}");
    }

    /// The threshold is where US's shipped ramp (box-averaged 1x512, 0 to 31,000 K) reaches an HSL lightness of 0.003.
    #[test]
    fn the_hot_threshold_is_the_ramps() {
        let text = String::from_utf8(super::super::assets::read_usim("tables/blackbody_ldr_ramp_1x512.csv").unwrap()).unwrap();
        let rows: Vec<Vec<f64>> = text.lines().skip(1).map(|l| l.split(',').map(|v| v.parse().unwrap()).collect()).collect();
        let lightness = |t: f64| {
            let x = 511.0 * 3.225_806e-5 * t;
            let (i, j) = ((x as usize).min(511), (x as usize + 1).min(511));
            let c: Vec<f64> = (1..4).map(|k| rows[i][k] + (rows[j][k] - rows[i][k]) * x.fract()).collect();
            (c.iter().cloned().fold(f64::MIN, f64::max) + c.iter().cloned().fold(f64::MAX, f64::min)) / 2.0
        };
        let k = f64::from(tune::HOT_LIGHT_K);
        assert!(lightness(k - 0.5) < 0.003 && lightness(k + 0.5) >= 0.003, "{} {}", lightness(k - 0.5), lightness(k + 0.5));
        assert!(!hot(675.0) && hot(676.0) && !hot(f32::NAN));
    }

    /// At most the strongest `n` are kept.
    #[test]
    fn only_the_strongest_hot_bodies_light() {
        let light = |w: f64| LooseLight { pos: UPos::ZERO, radius_m: 1.0, light: StarLight { luminosity_w: w, temperature_k: 3000.0 }, full: false, on: None };
        let mut list: Vec<LooseLight> = (1..=12).map(|w| light(w as f64)).collect();
        strongest(&mut list, 8);
        assert_eq!(list.iter().map(|l| l.light.luminosity_w as i32).collect::<Vec<_>>(), [12, 11, 10, 9, 8, 7, 6, 5]);
        let mut few = vec![light(1.0), light(3.0)];
        strongest(&mut few, 8);
        assert_eq!(few.len(), 2);
    }
}
