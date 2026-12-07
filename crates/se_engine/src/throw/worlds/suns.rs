//! The suns that only shine (architecture-throw.md B8; the spec's "Suns that only shine"): every star of the active
//! system is in every collision as a light-only body (`usim::light_only_sun`), so what a world simulates is heated by
//! its suns as in Universe Sandbox. They are added before a collision's first frame ([`ThrowWorlds::light`]) and placed
//! after each of its frames ([`Collision::place_suns`]), which also gives each the light its star has now: a star changed
//! by its own collision shines in every other one with its override's light, and a star that is gone shines no more (its
//! sun is taken out of the world, and put back when the star is back: a reset of the star's collision). A sun is no body
//! of the collision: nothing that is drawn, counted, removed, guarded or handed over
//! takes one (the `Body::is_light_only_sun` checks in `collision.rs`); only the safety net's check covers it with the rest
//! of the world.

use bevy::prelude::*;
use se_core::catalog::{Catalog, ObjectRef};
use se_core::climate;
use se_core::ephemeris::Ephemeris;
use se_core::star::StarKind as SeStarKind;
use se_core::usim::world::BodyEdit;
use se_core::usim::{self, BodyId, KillReason};

use super::{Collision, ThrowWorlds};
use crate::throw::BodyOverrides;

/// A star's light: luminosity (W) and temperature (K).
pub(super) type Light = (f64, f64);

/// A star of the system as a light-only sun is made from it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sun {
    pub star: ObjectRef,
    pub name: String,
    pub mass_kg: f64,
    pub radius_m: f64,
    /// Its light now: its override's while one is set, else the catalog's.
    pub light: Light,
    /// The catalog's light (`lum_bol` times SE's solar luminosity, and its temperature): what it goes back to.
    pub catalog: Light,
    /// The star is gone (`BodyOverride::gone`): it lights nothing until it is back.
    pub gone: bool,
}

/// A world body that stands for a star of the system.
#[derive(Clone, Debug)]
pub(super) struct Lit {
    pub star: ObjectRef,
    /// Its world body; `None` while its star is gone (it is taken out until the star is back).
    pub id: Option<BodyId>,
    pub name: String,
    /// The light it was last given, and the catalog's.
    pub light: Light,
    pub catalog: Light,
    /// The star's mass (kg) and radius (m), to make its sun again when it comes back.
    pub mass_kg: f64,
    pub radius_m: f64,
}

/// The stars of `target`'s system that light it, as the game's own lighting takes them (`climate.rs` `star_light_from`,
/// `climate/display.rs` `view_stars`): not barycentres, black holes or rogue planets' centres. Each with the catalog's
/// mass, radius, luminosity and temperature; a star's `BodyOverride.star` light takes the place of the last two while one
/// is set (a star changed by its own collision). A gone star is marked so (it lights nothing: B2, until it is back).
/// Whether the core can make a sun of each (above US's star line, a radius) is [`Collision::add_suns`]'s to find.
pub(super) fn system_suns(cat: &Catalog, target: ObjectRef, overrides: &BodyOverrides) -> Vec<Sun> {
    let Some(root) = cat.system_root(target) else { return Vec::new() };
    let stars = climate::system_stars(cat, root);
    // (The walk is not deduplicated: a star listed twice must not shine twice.)
    let once = stars.iter().enumerate().filter(|&(k, i)| !stars[..k].contains(i)).map(|(_, &i)| i);
    once.filter_map(|i| {
        let (star, st) = (ObjectRef::Star(i), &cat.stars[i as usize]);
        if matches!(st.class.kind, SeStarKind::BlackHole | SeStarKind::Planemo) {
            return None;
        }
        let set = overrides.get(star);
        let catalog = (st.lum_bol() * se_core::units::SOLAR_LUMINOSITY_W, st.teff);
        Some(Sun {
            star,
            name: st.names.first().cloned().unwrap_or_default(),
            mass_kg: st.mass_kg,
            radius_m: st.radius_km * 1000.0,
            light: set.and_then(|o| o.star).map_or(catalog, |l| (l.luminosity_w, l.temperature_k)),
            catalog,
            gone: set.is_some_and(|o| o.gone),
        })
    })
    .collect()
}

impl Collision {
    /// Adds a light-only sun for each of `suns` but the collision's own target (a star thrown at is the full body it
    /// already is in its world), each at its place for the game's date `jd` ([`Self::place_suns`]). A star the core
    /// cannot make a sun of (at or below US's star line: a brown dwarf; no radius: a black hole) is left out; a gone star
    /// gets its sun once it is back. Returns the log line.
    pub(super) fn add_suns(&mut self, suns: &[Sun], eph: &Ephemeris, jd: f64) -> String {
        let shown = self.shown(eph.position(self.target, jd));
        let (mut lit, mut said, mut left) = (Vec::new(), Vec::new(), Vec::new());
        for s in suns.iter().filter(|s| s.star != self.target) {
            if s.gone {
                left.push(format!("{} (gone: it lights it once it is back)", s.name));
                lit.push(Lit { star: s.star, id: None, name: s.name.clone(), light: s.light, catalog: s.catalog, mass_kg: s.mass_kg, radius_m: s.radius_m });
                continue;
            }
            let at = shown.to_world(eph.position(s.star, jd));
            let (luminosity_w, temperature_k) = s.light;
            let made = usim::light_only_sun(s.mass_kg, s.radius_m, luminosity_w, temperature_k, at);
            match made.and_then(|b| self.world.add_body(b)) {
                Ok(id) => {
                    let au = at.length() / se_core::units::METERS_PER_AU;
                    said.push(format!("{} ({luminosity_w:.4e} W, {temperature_k:.0} K, {au:.4} AU)", s.name));
                    lit.push(Lit { star: s.star, id: Some(id), name: s.name.clone(), light: s.light, catalog: s.catalog, mass_kg: s.mass_kg, radius_m: s.radius_m });
                }
                Err(e) => left.push(format!("{} ({e})", s.name)),
            }
        }
        let n = lit.iter().filter(|l| l.id.is_some()).count();
        self.suns = Some(lit);
        let said = if said.is_empty() { String::new() } else { format!(": {}", said.join(", ")) };
        let left = if left.is_empty() { String::new() } else { format!("; left out: {}", left.join(", ")) };
        format!("throw: {}'s collision is lit by {n} sun{}{said}{left}", self.name, plural(n))
    }

    /// After a frame, each sun's place and light. Its place: its star's place at the game's date `jd` (the frame's end)
    /// in the world's metres, through the frame the collision is shown in (`frames::Shown`, the anchor being the target's
    /// catalog place at `jd`), so each sun is as far from the main body as it is drawn. Its light: its star's
    /// `BodyOverride.star` while one is set (a star changed by its own collision), else the catalog's, written only when
    /// it changes. A sun whose star is gone is taken out of the world (it shines no more here) and made again, at its
    /// star's place and light, once the star is back (the star's collision reset, as the game draws it lit again). One
    /// whose place or light the world refuses, or that cannot be made again, is taken out for good.
    pub(in crate::throw) fn place_suns(&mut self, eph: &Ephemeris, jd: f64, overrides: &BodyOverrides) {
        if self.suns.as_ref().is_none_or(Vec::is_empty) {
            return;
        }
        let shown = self.shown(eph.position(self.target, jd));
        let Collision { world, suns: Some(suns), name, .. } = self else { return };
        suns.retain_mut(|s| {
            let set = overrides.get(s.star);
            let gone = set.is_some_and(|o| o.gone);
            let light = set.and_then(|o| o.star).map_or(s.catalog, |l| (l.luminosity_w, l.temperature_k));
            let at = shown.to_world(eph.position(s.star, jd));
            let Some(id) = s.id else {
                if gone {
                    return true;
                }
                let made = usim::light_only_sun(s.mass_kg, s.radius_m, light.0, light.1, at).and_then(|b| world.add_body(b));
                return match made {
                    Ok(id) => {
                        (s.id, s.light) = (Some(id), light);
                        info!("throw: {name}'s collision: the star {} is back: it lights it again", s.name);
                        true
                    }
                    Err(e) => {
                        warn!("throw: {name}'s collision: the sun {} cannot be made again ({e}): it no longer lights it", s.name);
                        false
                    }
                };
            };
            if gone {
                let _ = world.remove_body(id, KillReason::Deletion);
                s.id = None;
                info!("throw: {name}'s collision: the star {} is gone: it lights it no more", s.name);
                return true;
            }
            let place = world.edit(id, BodyEdit::LightOnlySunPosition(at));
            let lit = if light == s.light {
                Ok(())
            } else {
                world.edit(id, BodyEdit::LightOnlySunLight { luminosity_w: light.0, temperature_k: light.1 })
            };
            match place.and(lit) {
                Ok(()) => {
                    s.light = light;
                    true
                }
                Err(e) => {
                    let _ = world.remove_body(id, KillReason::Deletion);
                    warn!("throw: {name}'s collision: the sun {} cannot be placed or lit ({e}): it is taken out", s.name);
                    false
                }
            }
        });
    }

    /// Whether its suns are added yet (they are before its world's first frame).
    fn lit(&self) -> bool {
        self.suns.is_some()
    }

    /// The star `id` stands for, by name; `None` for a body that is no sun.
    pub(super) fn sun_name(&self, id: BodyId) -> Option<&str> {
        self.suns.iter().flatten().find(|s| s.id == Some(id)).map(|s| s.name.as_str())
    }

    /// `throw state`'s line of its suns: how many light it (not those whose star is gone) and with what light, and its
    /// main body's surface temperature.
    pub fn sun_line(&mut self) -> String {
        let names: Vec<String> = self.suns.iter().flatten().filter(|s| s.id.is_some()).map(|s| format!("{} {:.4e} W {:.0} K", s.name, s.light.0, s.light.1)).collect();
        let lit = if names.is_empty() { String::new() } else { format!(" ({})", names.join(", ")) };
        let n = names.len();
        let (name, alive) = (self.name.clone(), self.target_alive());
        let t = self.main_body().and_then(|b| b.temperature).map_or(f32::NAN, |t| t.surface);
        let what = if alive { name } else { format!("{name}'s main body") };
        format!("{what}: lit by {n} sun{}{lit}, surface {t:.3} K", plural(n))
    }
}

impl ThrowWorlds {
    /// Lights every collision that has no suns yet (one just started, before its world's first frame) with the stars of
    /// its system ([`system_suns`]), placed for the game's date `jd`; one log line each. After `throw suns off` they get
    /// none (to see what the suns do).
    pub fn light(&mut self, cat: &Catalog, eph: &Ephemeris, overrides: &BodyOverrides, jd: f64) {
        let with_suns = self.suns;
        for c in self.collisions.iter_mut().filter(|c| !c.lit()) {
            let suns = if with_suns { system_suns(cat, c.target, overrides) } else { Vec::new() };
            let line = c.add_suns(&suns, eph, jd);
            info!("{line}{}", if with_suns { "" } else { " (`throw suns off`)" });
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
