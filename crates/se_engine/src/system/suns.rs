//! The suns at a place (architecture-throw.md B8, "P8d-A, the stars' look"): ONE list of what lights the system's
//! bodies, which both copies of SE's lighting take theirs from, `update_lighting` (every body's `BodyLighting`) and
//! `viltrumite/light.rs` `free_light` (the hero, the sandbox's props, the free camera), so the two cannot drift. It is
//! the system's star bodies that are not gone (with a `throw::BodyOverrides` light where one is set), then the loose
//! lights (`throw::LooseLights`: thrown stars, supernovae, hot bodies). With no loose light it is exactly the star list
//! both built before, in the same order, so every light is what it was, bit for bit.
//!
//! A `full` sun is a sun like any other: it can be a body's main light and the reference of the `(F/max)^0.35` scale. A
//! sun that is not `full` (a hot body) is never the main light, never the reference, and never shows brighter than the
//! main sun ([`intensities`]), so a glowing rock cannot dim the daylight. A sun with `on` set does not light that body.

use bevy::prelude::*;
use se_core::catalog::{Catalog, ObjectRef};
use se_core::units::METERS_PER_AU;
use se_core::upos::UPos;

use super::{LightingFade, SystemBody, illum_color, star_light};
use crate::stars::{StarSettings, star_render_color};
use crate::throw::{BodyOverrides, LooseLights};

/// One sun lighting the system.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sun {
    pub pos: UPos,
    /// Its luminosity (the Sun's).
    pub lum: f64,
    /// Its light's colour on planets (`illum_color`: brightest channel 1, the eye adapted).
    pub color: Vec3,
    pub radius_m: f64,
    /// Its effective temperature (K).
    pub teff: f64,
    /// A sun like any other; `false` for a hot body (see the module's notes).
    pub full: bool,
    /// The system body it sits on, which it does not light (a hot collision target).
    pub on: Option<ObjectRef>,
}

impl Sun {
    /// Its flux at `pos` (the Sun's at 1 AU = 1).
    pub fn flux_at(&self, pos: UPos) -> f64 {
        self.lum / (self.pos.delta_m(pos).length().max(1.0) / METERS_PER_AU).powi(2)
    }

    /// Whether it lights the body `obj` (every sun lights a place that is no body, `None`).
    pub fn lights(&self, obj: Option<ObjectRef>) -> bool {
        self.on.is_none() || self.on != obj
    }
}

/// The suns: the stars among `bodies` that are not gone, in their order, then every loose light with a luminosity and
/// a temperature above 0 (a loose light's colour is the blackbody's at its temperature, as a star's of no special kind).
pub(crate) fn sun_list<'a>(
    cat: &Catalog,
    bodies: impl IntoIterator<Item = &'a SystemBody>,
    overrides: &BodyOverrides,
    loose: &LooseLights,
    settings: &StarSettings,
) -> Vec<Sun> {
    let stars = bodies.into_iter().filter(|b| !b.gone).filter_map(|b| match b.obj {
        ObjectRef::Star(i) => {
            let (lum, teff) = star_light(cat, i, overrides);
            let rgb = Vec3::from_array(star_render_color(cat.stars[i as usize].class.kind, teff));
            Some(Sun { pos: b.pos, lum, color: illum_color(rgb, teff as f32, settings), radius_m: b.radius_m, teff, full: true, on: None })
        }
        _ => None,
    });
    let loose = loose.iter().filter(|l| l.light.luminosity_w > 0.0 && l.light.temperature_k > 0.0 && l.radius_m >= 0.0).map(|l| {
        let teff = l.light.temperature_k;
        let rgb = Vec3::from_array(se_core::star::blackbody_rgb(teff));
        Sun { pos: l.pos, lum: l.light.luminosity_suns(), color: illum_color(rgb, teff as f32, settings), radius_m: l.radius_m, teff, full: l.full, on: l.on }
    });
    stars.chain(loose).collect()
}

/// The suns lighting `obj` at `pos` (flux, index in `suns`), brightest first, but the brightest FULL sun always first:
/// a hot body never leads. With every sun full this is the plain sort by flux.
pub(crate) fn lights_at(suns: &[Sun], pos: UPos, obj: Option<ObjectRef>) -> Vec<(f64, usize)> {
    let mut lit: Vec<(f64, usize)> = suns.iter().enumerate().filter(|(_, s)| s.lights(obj)).map(|(i, s)| (s.flux_at(pos), i)).collect();
    lit.sort_by(|a, b| b.0.total_cmp(&a.0));
    if let Some(first_full) = lit.iter().position(|l| suns[l.1].full).filter(|&k| k > 0) {
        let main = lit.remove(first_full);
        lit.insert(0, main);
    }
    lit
}

/// SE's intensities of a point's lights, its main light first (`LightingFade::planet_intensities`), each given as
/// (flux, whether it can set the scale, whether it is capped): a capped light (a hot body) never shows brighter than the
/// main light. Uncapped lights get exactly SE's values.
pub(crate) fn intensities(fade: &LightingFade, lights: impl IntoIterator<Item = (f64, bool, bool)>) -> Vec<f32> {
    let (pairs, capped): (Vec<(f64, bool)>, Vec<bool>) = lights.into_iter().map(|(flux, star, cap)| ((flux, star), cap)).unzip();
    let mut k = fade.planet_intensities(&pairs);
    if let Some(&main) = k.first() {
        for (k, _) in k.iter_mut().zip(&capped).skip(1).filter(|(_, c)| **c) {
            *k = k.min(main);
        }
    }
    k
}

#[cfg(test)]
mod tests {
    use bevy::math::{DQuat, DVec3};

    use super::*;
    use crate::throw::body_override::{LooseLight, LooseSource};
    use crate::throw::{BodyOverride, StarLight};

    fn catalog() -> Catalog {
        let mut cat = Catalog::new();
        cat.load_sc(
            "StarBarycenter \"Duo\" { RA 1 Dec 2 Dist 20 }
Star \"Duo A\" { ParentBody \"Duo\" Class \"G2V\" MassSol 1 Orbit { SemiMajorAxis 0.1 Period 0.05 } }
Star \"Duo B\" { ParentBody \"Duo\" Class \"M3V\" MassSol 0.3 Orbit { SemiMajorAxis 0.1 Period 0.05 ArgOfPericenter 180 } }
Planet \"Round\" { ParentBody \"Duo\" Radius 6000 Mass 1 Orbit { SemiMajorAxis 2 } }
",
            "t.sc",
        );
        cat.finalize();
        cat
    }

    fn body(obj: ObjectRef, x: f64) -> SystemBody {
        SystemBody::new(obj, 7.0e8, matches!(obj, ObjectRef::Star(_)), UPos::from_meters(DVec3::new(x, 0.0, 0.0)), DQuat::IDENTITY, DVec3::ONE)
    }

    fn loose(x: f64, lum_suns: f64, t: f64, full: bool, on: Option<ObjectRef>) -> LooseLight {
        let light = StarLight { luminosity_w: lum_suns * se_core::units::SOLAR_LUMINOSITY_W, temperature_k: t };
        LooseLight { pos: UPos::from_meters(DVec3::new(x, 0.0, 0.0)), radius_m: 6.0e6, light, full, on }
    }

    /// With no loose light the suns are the stars that are not gone, in their order, each with the light, colour and flux
    /// the two readers worked out themselves before (the same expressions, compared bit for bit), an override's light
    /// where one is set; the planet is no sun.
    #[test]
    fn without_loose_lights_the_suns_are_the_old_star_list_bit_for_bit() {
        let cat = catalog();
        let [a, b, planet] = ["Duo A", "Duo B", "Round"].map(|n| cat.find(n).unwrap());
        let mut bodies = vec![body(b, 3.0e11), body(planet, 1.0e11), body(a, -2.0e11)];
        let settings = StarSettings::default();
        let mut overrides = BodyOverrides::default();
        let none = LooseLights::default();
        let old = |bodies: &[SystemBody], overrides: &BodyOverrides| -> Vec<(UPos, f64, Vec3, f64, f64)> {
            bodies
                .iter()
                .filter(|b| !b.gone)
                .filter_map(|b| match b.obj {
                    ObjectRef::Star(i) => {
                        let (lum, teff) = star_light(&cat, i, overrides);
                        let rgb = star_render_color(cat.stars[i as usize].class.kind, teff);
                        Some((b.pos, lum, illum_color(Vec3::from_array(rgb), teff as f32, &settings), b.radius_m, teff))
                    }
                    _ => None,
                })
                .collect()
        };
        let check = |bodies: &[SystemBody], overrides: &BodyOverrides| {
            let suns = sun_list(&cat, bodies, overrides, &none, &settings);
            let want = old(bodies, overrides);
            assert_eq!(suns.len(), want.len());
            let at = UPos::from_meters(DVec3::new(1.2e11, 3.0e9, -4.0e9));
            for (s, w) in suns.iter().zip(&want) {
                assert_eq!((s.pos, s.lum.to_bits(), s.color, s.radius_m.to_bits(), s.teff.to_bits()), (w.0, w.1.to_bits(), w.2, w.3.to_bits(), w.4.to_bits()));
                assert!(s.full && s.on.is_none());
                // update_lighting's flux and free_light's flux, as each wrote it.
                let old_flux = w.1 / (w.0.delta_m(at).length().max(1.0) / METERS_PER_AU).powi(2);
                assert_eq!(s.flux_at(at).to_bits(), old_flux.to_bits());
            }
            // The plain sort by flux, brightest first.
            let lit = lights_at(&suns, at, None);
            assert!(lit.windows(2).all(|p| p[0].0 >= p[1].0) && lit.len() == want.len());
        };
        check(&bodies, &overrides);
        let o = BodyOverride { pos: bodies[0].pos, orient: DQuat::IDENTITY, radius_m: 7.0e8, shape: DVec3::ONE, shape_frame: DQuat::IDENTITY, mass_kg: 1.0e30, gone: false, star: Some(StarLight { luminosity_w: 2.0e27, temperature_k: 9000.0 }) };
        overrides.set(b, o);
        check(&bodies, &overrides);
        bodies[2].gone = true;
        check(&bodies, &overrides);
        assert_eq!(sun_list(&cat, &bodies, &overrides, &none, &settings).len(), 1, "a gone star lights nothing");
    }

    /// Loose lights come after the stars; a full one is a sun like any other and can lead; a hot one never leads, does
    /// not light the body it sits on, and is never shown brighter than the main light.
    #[test]
    fn loose_lights_join_the_suns_by_their_rules() {
        let cat = catalog();
        let [a, planet] = ["Duo A", "Round"].map(|n| cat.find(n).unwrap());
        let bodies = [body(a, 0.0)];
        let settings = StarSettings::default();
        let mut l = LooseLights::default();
        l.set(LooseSource::ThrownStars, [loose(1.0e11 + 1.0e9, 1.0, 5772.0, true, None)]);
        l.set(LooseSource::HotBodies, [loose(1.0e11 - 1.0e8, 1.0e-3, 3000.0, false, Some(planet)), loose(5.0e10, 0.0, 3000.0, false, None)]);
        let suns = sun_list(&cat, &bodies, &BodyOverrides::default(), &l, &settings);
        assert_eq!(suns.len(), 3, "a light of no luminosity is left out");
        assert!(suns[0].full && suns[1].full && !suns[2].full);
        assert_eq!(suns[1].color, illum_color(Vec3::from_array(se_core::star::blackbody_rgb(5772.0)), 5772.0, &settings));
        let at = UPos::from_meters(DVec3::new(1.0e11, 0.0, 0.0));
        // The thrown star 1e9 m away outshines the hot body 1e8 m away and the system's star 1e11 m away: it leads.
        let lit = lights_at(&suns, at, None);
        assert_eq!(lit.iter().map(|l| l.1).collect::<Vec<_>>(), [1, 2, 0]);
        // Without it the hot body is the brightest at that place, yet the full sun leads.
        let lit = lights_at(&[suns[0], suns[2]], at, None);
        assert!(lit[1].0 > lit[0].0);
        assert_eq!(lit.iter().map(|l| l.1).collect::<Vec<_>>(), [0, 1]);
        // It does not light the body it sits on.
        assert_eq!(lights_at(&suns, at, Some(planet)).iter().map(|l| l.1).collect::<Vec<_>>(), [1, 0]);
        // Capped at the main light's intensity; uncapped lights get SE's own.
        let fade = LightingFade::default();
        let flux = |k: usize| suns[k].flux_at(at);
        let k = intensities(&fade, [(flux(0), true, false), (flux(2), false, true)]);
        assert_eq!(k, vec![1.0, 1.0]);
        let plain = fade.planet_intensities(&[(flux(1), true), (flux(0), true)]);
        assert_eq!(intensities(&fade, [(flux(1), true, false), (flux(0), true, false)]), plain);
    }
}
