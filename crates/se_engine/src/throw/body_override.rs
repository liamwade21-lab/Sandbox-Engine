//! `BodyOverrides`: the one way anything changes a catalog body of the active system for a while (where it is, how it
//! is turned, its size and shape, its mass, whether it is there at all, a star's light). Whoever runs a simulation
//! writes it each frame before `system.rs` `update_bodies`, which puts it on the body's `SystemBody`; everything that
//! draws, lights or pulls with a body reads that (`throw/CLAUDE.md` lists who). It ends when the active system or the
//! catalog changes (`super::end_overrides`).

use std::collections::HashMap;

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use se_core::catalog::{Catalog, ObjectRef};
use se_core::upos::UPos;

/// A star's light in place of its catalog luminosity and temperature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StarLight {
    pub luminosity_w: f64,
    pub temperature_k: f64,
}

impl StarLight {
    /// The luminosity in the Sun's (the unit `system.rs` lights with).
    pub fn luminosity_suns(&self) -> f64 {
        self.luminosity_w / se_core::units::SOLAR_LUMINOSITY_W
    }

    /// Whether a star showing `shown` (its sprite's mesh, its sphere's material) must be redrawn for this light: only past
    /// [`LUMINOSITY_STEP`] or [`TEMPERATURE_STEP`] of what is shown, so a light that changes every frame rewrites rarely.
    pub fn differs_visibly(&self, shown: &StarLight) -> bool {
        (self.luminosity_w - shown.luminosity_w).abs() > LUMINOSITY_STEP * shown.luminosity_w
            || (self.temperature_k - shown.temperature_k).abs() > TEMPERATURE_STEP * shown.temperature_k
    }
}

/// How far (a share of what is shown) a star's override luminosity and temperature may drift before its sprite and sphere
/// are redrawn (the eye hardly sees 2 % of brightness or 1 % of colour temperature).
pub const LUMINOSITY_STEP: f64 = 0.02;
pub const TEMPERATURE_STEP: f64 = 0.01;

/// What a star shows now against the light it should show (`want`): `Some(new)` when it must be redrawn (with the light to
/// show, `None` for the catalog's own), `None` when what it shows may stay.
pub fn star_redraw(shown: Option<StarLight>, want: Option<StarLight>) -> Option<Option<StarLight>> {
    match (shown, want) {
        (Some(s), Some(w)) if !w.differs_visibly(&s) => None,
        (None, None) => None,
        _ => Some(want),
    }
}

/// What a body is this frame instead of what its catalog record and orbit say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyOverride {
    pub pos: UPos,
    pub orient: DQuat,
    /// The drawn equatorial radius; the ground, sea, clouds, sky and scatter scale by it over the catalog's.
    pub radius_m: f64,
    /// The ellipsoid's semi-axes relative to `radius_m` (`SystemBody::shape`), along the axes of `shape_frame`.
    pub shape: DVec3,
    /// The turn from the body's own frame to the ellipsoid's principal axes (`SystemBody::shape_frame`): the identity
    /// for the catalog's own flattening about the spin axis, a tidal bulge's axes while one stretches the body.
    pub shape_frame: DQuat,
    pub mass_kg: f64,
    /// Destroyed: nothing of it is drawn, it lights, shades and pulls nothing.
    pub gone: bool,
    /// Its surface temperature now (K), which its ground glows by (`SystemBody::temperature_k`): a thrown planet's
    /// (`thrown_planets.rs`); `None` keeps SE's own look (every other body).
    pub temperature_k: Option<f32>,
    /// A star's light; `None` keeps the catalog's.
    pub star: Option<StarLight>,
}

/// What identifies a catalog body when something started changing it (its first name, catalog radius and mass): when
/// the catalog is edited in place (`Catalog::edits`), an override or collision whose record no longer matches ends, and
/// the others go on (an edit elsewhere, such as a procedural multiple star made real, changes nothing of theirs).
#[derive(Clone, Debug, PartialEq)]
pub struct RecordId {
    pub name: String,
    pub radius_km: f64,
    pub mass_kg: f64,
}

impl RecordId {
    /// `obj`'s record as the catalog has it now (`None` for what is not a body or a star, or not there).
    pub fn of(cat: &Catalog, obj: ObjectRef) -> Option<RecordId> {
        let (names, radius_km, mass_kg) = match obj {
            ObjectRef::Body(i) => cat.bodies.get(i as usize).map(|b| (&b.names, b.radius_km, b.mass_kg))?,
            ObjectRef::Star(i) => cat.stars.get(i as usize).map(|s| (&s.names, s.radius_km, s.mass_kg))?,
            _ => return None,
        };
        Some(RecordId { name: names.first().cloned().unwrap_or_default(), radius_km, mass_kg })
    }

    /// Whether `obj`'s record is still this one (the numbers bit for bit).
    pub fn matches(&self, cat: &Catalog, obj: ObjectRef) -> bool {
        RecordId::of(cat, obj).is_some_and(|r| {
            r.name == self.name && r.radius_km.to_bits() == self.radius_km.to_bits() && r.mass_kg.to_bits() == self.mass_kg.to_bits()
        })
    }
}

#[derive(Resource, Default, Debug)]
pub struct BodyOverrides {
    map: HashMap<ObjectRef, BodyOverride>,
}

impl BodyOverrides {
    /// The override of `obj`; no hashing while the resource is empty.
    pub fn get(&self, obj: ObjectRef) -> Option<&BodyOverride> {
        if self.map.is_empty() { None } else { self.map.get(&obj) }
    }

    pub fn set(&mut self, obj: ObjectRef, o: BodyOverride) {
        self.map.insert(obj, o);
    }

    pub fn remove(&mut self, obj: ObjectRef) -> Option<BodyOverride> {
        self.map.remove(&obj)
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// A light that is not one of the system's bodies (architecture-throw.md B8, "P8d-A, the stars' look"): a thrown star, a
/// supernova, a hot body. SE's lighting reads [`LooseLights`] beside the system's star bodies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LooseLight {
    /// Where it is, as [`BodyOverride::pos`].
    pub pos: UPos,
    pub radius_m: f64,
    /// Its luminosity and temperature: what `system::star_light` gives for a star.
    pub light: StarLight,
    /// `true`: a sun like any other (a thrown star, a supernova), which can be the main light and the reference; `false`
    /// (a hot body): never the reference, never brighter on screen than the main sun.
    pub full: bool,
    /// The system body it sits on, which it does not light.
    pub on: Option<ObjectRef>,
}

/// Who writes a list of [`LooseLights`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LooseSource {
    ThrownStars,
    HotBodies,
    Novas,
}

impl LooseSource {
    const ALL: usize = 3;

    fn slot(self) -> usize {
        match self {
            LooseSource::ThrownStars => 0,
            LooseSource::HotBodies => 1,
            LooseSource::Novas => 2,
        }
    }
}

/// The loose lights of this frame, one list per [`LooseSource`]; each writer replaces its own list every frame.
#[derive(Resource, Default, Debug)]
pub struct LooseLights {
    lists: [Vec<LooseLight>; LooseSource::ALL],
}

impl LooseLights {
    /// Replaces `who`'s list (the others are kept); the list's memory is reused.
    pub fn set(&mut self, who: LooseSource, lights: impl IntoIterator<Item = LooseLight>) {
        let list = &mut self.lists[who.slot()];
        list.clear();
        list.extend(lights);
    }

    /// Every loose light, the sources in [`LooseSource`]'s order.
    pub fn iter(&self) -> impl Iterator<Item = &LooseLight> {
        self.lists.iter().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each source replaces only its own list; `iter` gives them all.
    #[test]
    fn loose_lights_set_replaces_only_its_own_list() {
        let light = |r: f64| LooseLight {
            pos: UPos::ZERO,
            radius_m: r,
            light: StarLight { luminosity_w: 3.8e26, temperature_k: 5772.0 },
            full: true,
            on: None,
        };
        let radii = |l: &LooseLights| l.iter().map(|x| x.radius_m).collect::<Vec<_>>();
        let mut l = LooseLights::default();
        assert_eq!(l.iter().count(), 0);
        l.set(LooseSource::Novas, [light(1.0), light(2.0)]);
        l.set(LooseSource::ThrownStars, [light(3.0)]);
        assert_eq!(radii(&l), [3.0, 1.0, 2.0]);
        l.set(LooseSource::Novas, [light(4.0)]);
        assert_eq!(radii(&l), [3.0, 4.0]);
        l.set(LooseSource::HotBodies, [light(5.0)]);
        l.set(LooseSource::ThrownStars, []);
        assert_eq!(radii(&l), [5.0, 4.0]);
        l.set(LooseSource::Novas, std::iter::empty());
        l.set(LooseSource::HotBodies, []);
        assert_eq!(l.iter().count(), 0);
    }

    #[test]
    fn set_get_remove_clear() {
        let mut o = BodyOverrides::default();
        assert!(o.is_empty() && o.get(ObjectRef::Body(3)).is_none());
        let v = BodyOverride { pos: UPos::ZERO, orient: DQuat::IDENTITY, radius_m: 1.0, shape: DVec3::ONE, shape_frame: DQuat::IDENTITY, mass_kg: 2.0, gone: false, temperature_k: None, star: None };
        o.set(ObjectRef::Body(3), v);
        assert_eq!(o.get(ObjectRef::Body(3)), Some(&v));
        assert!(o.get(ObjectRef::Star(3)).is_none());
        assert_eq!(o.remove(ObjectRef::Body(3)), Some(v));
        assert!(o.is_empty());
        o.set(ObjectRef::Star(1), v);
        o.clear();
        assert!(o.is_empty());
    }

    #[test]
    fn a_star_is_redrawn_only_for_a_visible_change() {
        let l = |lum: f64, t: f64| StarLight { luminosity_w: lum, temperature_k: t };
        let shown = Some(l(100.0, 5000.0));
        assert_eq!(star_redraw(None, None), None);
        assert_eq!(star_redraw(None, shown), Some(shown));
        assert_eq!(star_redraw(shown, None), Some(None));
        // Half a per cent each way: what is shown stays.
        assert_eq!(star_redraw(shown, Some(l(100.5, 5025.0))), None);
        assert_eq!(star_redraw(shown, Some(l(99.5, 4975.0))), None);
        // Past 2 % of luminosity or 1 % of temperature: redrawn.
        assert_eq!(star_redraw(shown, Some(l(105.0, 5000.0))), Some(Some(l(105.0, 5000.0))));
        assert_eq!(star_redraw(shown, Some(l(100.0, 5060.0))), Some(Some(l(100.0, 5060.0))));
        // A slow drift redraws once per step, not every frame: 0.1 % a frame for 100 frames is a handful of redraws.
        let (mut s, mut redraws) = (shown, 0);
        for f in 1..=100 {
            if let Some(n) = star_redraw(s, Some(l(100.0 * 1.001f64.powi(f), 5000.0))) {
                s = n;
                redraws += 1;
            }
        }
        assert!((4..=5).contains(&redraws), "{redraws}");
    }
}
