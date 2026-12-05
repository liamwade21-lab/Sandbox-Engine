//! `BodyOverrides`: the one way anything changes a catalog body of the active system for a while (where it is, how it
//! is turned, its size and shape, its mass, whether it is there at all, a star's light). Whoever runs a simulation
//! writes it each frame before `system.rs` `update_bodies`, which puts it on the body's `SystemBody`; everything that
//! draws, lights or pulls with a body reads that (`throw/CLAUDE.md` lists who). It ends when the active system or the
//! catalog changes (`super::end_overrides`).

use std::collections::HashMap;

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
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
}

/// What a body is this frame instead of what its catalog record and orbit say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyOverride {
    pub pos: UPos,
    pub orient: DQuat,
    /// The drawn equatorial radius; the ground, sea, clouds, sky and scatter scale by it over the catalog's.
    pub radius_m: f64,
    /// The ellipsoid's semi-axes relative to `radius_m` (`SystemBody::shape`).
    pub shape: DVec3,
    pub mass_kg: f64,
    /// Destroyed: nothing of it is drawn, it lights, shades and pulls nothing.
    pub gone: bool,
    /// A star's light; `None` keeps the catalog's.
    pub star: Option<StarLight>,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_remove_clear() {
        let mut o = BodyOverrides::default();
        assert!(o.is_empty() && o.get(ObjectRef::Body(3)).is_none());
        let v = BodyOverride { pos: UPos::ZERO, orient: DQuat::IDENTITY, radius_m: 1.0, shape: DVec3::ONE, mass_kg: 2.0, gone: false, star: None };
        o.set(ObjectRef::Body(3), v);
        assert_eq!(o.get(ObjectRef::Body(3)), Some(&v));
        assert!(o.get(ObjectRef::Star(3)).is_none());
        assert_eq!(o.remove(ObjectRef::Body(3)), Some(v));
        assert!(o.is_empty());
        o.set(ObjectRef::Star(1), v);
        o.clear();
        assert!(o.is_empty());
    }
}
