//! The suns at a place (architecture-throw.md B8, "P8d-A, the stars' look"): ONE list of what lights the system's
//! bodies, which both copies of SE's lighting take theirs from, `update_lighting` (every body's `BodyLighting`) and
//! `viltrumite/light.rs` `free_light` (the hero, the sandbox's props, the free camera), so the two cannot drift. It is
//! the system's star bodies that are not gone (with a `throw::BodyOverrides` light where one is set), then the loose
//! lights (`throw::LooseLights`: thrown stars, supernovae, hot bodies). With no loose light it is exactly the star list
//! both built before, in the same order, so every light is what it was, bit for bit.
//!
//! A `full` sun is a sun like any other: it can be a body's main light and the reference of the `(F/max)^0.35` scale. A
//! sun that is not `full` (a hot body) is never the main light while a full sun lights the place, never the reference,
//! and never shows brighter than the main sun ([`shown`]), so a glowing rock cannot dim the daylight; with no full sun at
//! all it still lights (its neighbours are lit), shown no brighter than a main sun would be. A sun with `on` set does
//! not light that body. A loose light whose luminosity, temperature or radius is not a finite number of 0 or more (above
//! 0 for the first two) is dropped.

use bevy::prelude::*;
use se_core::catalog::{Catalog, ObjectRef};
use se_core::units::METERS_PER_AU;
use se_core::upos::UPos;

use super::{LightingFade, SystemBody, illum_color, star_light};
use crate::stars::{StarSettings, star_render_color};
use crate::throw::body_override::LooseLight;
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

/// The suns: the stars among `bodies` that are not gone, in their order, then every loose light with a finite luminosity
/// and temperature above 0 and a finite radius (a loose light's colour is the blackbody's at its temperature, as a star's of no special kind).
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
    let usable = |l: &&LooseLight| {
        let (w, t, r) = (l.light.luminosity_w, l.light.temperature_k, l.radius_m);
        w.is_finite() && w > 0.0 && t.is_finite() && t > 0.0 && r.is_finite() && r >= 0.0
    };
    let loose = loose.iter().filter(usable).map(|l| {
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

/// A body's main light at `pos`: the brightest FULL sun that lights it, else (no full sun lights it at all) the brightest
/// sun that does: a hot body with no sun still lights its neighbours, shown no brighter than a main sun ([`shown`]).
/// (flux, index in `suns`.)
pub(crate) fn main_light(suns: &[Sun], pos: UPos, obj: Option<ObjectRef>) -> Option<(f64, usize)> {
    let brightest = |full: bool| {
        let lighting = suns.iter().enumerate().filter(|(_, s)| s.lights(obj) && (s.full || !full));
        lighting.map(|(k, s)| (s.flux_at(pos), k)).max_by(|x, y| x.0.total_cmp(&y.0))
    };
    brightest(true).or_else(|| brightest(false))
}

/// One light on a body or a point: its flux (the Sun's at 1 AU = 1), the way to it, its colour, whether it can set the
/// scale (a full sun) and whether it is capped (a hot body; planet shine is neither).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lit {
    pub flux: f64,
    pub dir: Vec3,
    pub color: Vec3,
    pub star: bool,
    pub capped: bool,
}

impl Lit {
    /// Sun `k` of `suns` as a light at `pos` of flux `flux` (a [`lights_at`] entry).
    pub fn of_sun(suns: &[Sun], pos: UPos, (flux, k): (f64, usize)) -> Lit {
        let s = &suns[k];
        Lit { flux, dir: s.pos.delta_m(pos).normalize_or(bevy::math::DVec3::Y).as_vec3(), color: s.color, star: s.full, capped: !s.full }
    }
}

/// The lights a body or a point shows, from its suns' lights (main light first, [`lights_at`]) and any planet shine
/// after them: the main light stays first, the rest go by flux, at most `MAX_LIGHTS`; and their intensities (SE's
/// `LightingFade::planet_intensities`, its list ending at the first light too faint to count). A capped light (a hot
/// body) never shows brighter than the main light, or, with no full sun at all (a hot body leads), than 1, a main sun's
/// brightness, measured against the scale's floor. Every other light gets exactly SE's value. Both readers of the suns
/// (`update_lighting`, `free_light`) and the ships take their lights through this.
pub(crate) fn shown(fade: &LightingFade, lights: &mut Vec<Lit>) -> Vec<f32> {
    if let Some((_, rest)) = lights.split_first_mut() {
        rest.sort_by(|a, b| b.flux.total_cmp(&a.flux));
    }
    lights.truncate(super::MAX_LIGHTS);
    let mut k = fade.planet_intensities(&lights.iter().map(|l| (l.flux, l.star)).collect::<Vec<_>>());
    let cap = match (k.first(), lights.first()) {
        (Some(&main), Some(l)) if l.star => main,
        _ => 1.0,
    };
    for (k, l) in k.iter_mut().zip(lights.iter()) {
        if l.capped {
            *k = k.min(cap);
        }
    }
    k
}

#[cfg(test)]
mod tests {
    use bevy::math::{DQuat, DVec3};

    use super::*;
    use crate::throw::body_override::LooseSource;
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
        let o = BodyOverride { pos: bodies[0].pos, orient: DQuat::IDENTITY, radius_m: 7.0e8, shape: DVec3::ONE, shape_frame: DQuat::IDENTITY, mass_kg: 1.0e30, gone: false, temperature_k: None, star: Some(StarLight { luminosity_w: 2.0e27, temperature_k: 9000.0 }) };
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
        let lit = |ks: &[usize]| ks.iter().map(|&k| Lit::of_sun(&suns, at, (suns[k].flux_at(at), k))).collect::<Vec<_>>();
        assert_eq!(shown(&fade, &mut lit(&[0, 2])), vec![1.0, 1.0]);
        let plain = fade.planet_intensities(&[(suns[1].flux_at(at), true), (suns[0].flux_at(at), true)]);
        assert_eq!(shown(&fade, &mut lit(&[1, 0])), plain);
    }

    /// A loose light whose luminosity, temperature or radius is not finite, or is negative, is dropped.
    #[test]
    fn a_loose_light_of_bad_numbers_is_dropped() {
        let cat = catalog();
        let settings = StarSettings::default();
        let good = loose(1.0e11, 1.0, 5772.0, true, None);
        let bad = [
            LooseLight { light: StarLight { luminosity_w: f64::INFINITY, ..good.light }, ..good },
            LooseLight { light: StarLight { luminosity_w: f64::NAN, ..good.light }, ..good },
            LooseLight { light: StarLight { luminosity_w: -1.0, ..good.light }, ..good },
            LooseLight { light: StarLight { temperature_k: f64::INFINITY, ..good.light }, ..good },
            LooseLight { light: StarLight { temperature_k: -5.0, ..good.light }, ..good },
            LooseLight { radius_m: f64::INFINITY, ..good },
            LooseLight { radius_m: f64::NAN, ..good },
            LooseLight { radius_m: -1.0, ..good },
        ];
        let mut l = LooseLights::default();
        l.set(LooseSource::Novas, bad.iter().copied().chain([good]));
        let suns = sun_list(&cat, std::iter::empty::<&SystemBody>(), &BodyOverrides::default(), &l, &settings);
        assert_eq!(suns.len(), 1);
        assert_eq!(suns[0].lum, 1.0);
    }

    /// The lights a body gets (`update_lighting`: its main light, its suns cut to `MAX_LIGHTS`, then `shown`) and the
    /// lights a point gets (`free_light`: every sun, then `shown`) are the same lights with the same intensities: with no
    /// sun and one hot body (it lights, at most a main sun's brightness, measured from the scale's floor), with no sun
    /// and two, and with a full sun and a hot body (the hot body capped at the sun's intensity, as before).
    #[test]
    fn both_readers_take_the_same_lights_with_or_without_a_sun() {
        let cat = catalog();
        let a = cat.find("Duo A").unwrap();
        let settings = StarSettings::default();
        let fade = LightingFade::default();
        let at = UPos::from_meters(DVec3::new(1.0e11, 0.0, 0.0));
        let hot = |x: f64, lum: f64| loose(x, lum, 3000.0, false, None);
        let readers = |bodies: &[SystemBody], hot_lights: Vec<LooseLight>| {
            let mut l = LooseLights::default();
            l.set(LooseSource::HotBodies, hot_lights);
            let suns = sun_list(&cat, bodies, &BodyOverrides::default(), &l, &settings);
            let main = main_light(&suns, at, None);
            let mut body: Vec<Lit> = lights_at(&suns, at, None).into_iter().take(super::super::MAX_LIGHTS).map(|x| Lit::of_sun(&suns, at, x)).collect();
            let body_k = shown(&fade, &mut body);
            let mut point: Vec<Lit> = lights_at(&suns, at, None).into_iter().map(|x| Lit::of_sun(&suns, at, x)).collect();
            let point_k = shown(&fade, &mut point);
            assert_eq!((&body, &body_k), (&point, &point_k));
            // The body's main light is the first light shown.
            let main = main.unwrap();
            assert_eq!((main.0, Lit::of_sun(&suns, at, main)), (body[0].flux, body[0]));
            (suns, body, body_k)
        };
        // No sun, one hot body of 1e-3 of the Sun's light 1e8 m away (a flux of about 2,200): it lights, at 1.
        let (_, lights, k) = readers(&[], vec![hot(1.0e11 - 1.0e8, 1.0e-3)]);
        assert_eq!((lights.len(), k.clone()), (1, vec![1.0]));
        // A faint one 1 AU off (a flux of 6e-9, between SE's fade's end and its floor): dimmer than a main sun.
        let (_, _, k) = readers(&[], vec![hot(1.0e11 - METERS_PER_AU, 6.0e-9)]);
        assert!(k[0] > 0.0 && k[0] < 1.0, "{k:?}");
        // No sun, two hot bodies: the brighter leads, neither above 1.
        let (_, lights, k) = readers(&[], vec![hot(1.0e11 - 3.0e9, 1.0e-3), hot(1.0e11 - 1.0e8, 1.0e-3)]);
        assert!(lights[0].flux > lights[1].flux && k.iter().all(|&k| k > 0.0 && k <= 1.0), "{k:?}");
        // A full sun and a hot body: the sun leads at 1, the hot body capped at it (as before this repair).
        let (suns, lights, k) = readers(&[body(a, 0.0)], vec![hot(1.0e11 - 1.0e8, 1.0e-3)]);
        assert!(lights[0].star && !lights[1].star && suns[1].flux_at(at) > suns[0].flux_at(at));
        assert_eq!(k, vec![1.0, 1.0]);
    }
}
