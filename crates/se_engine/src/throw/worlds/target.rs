//! A catalog body as a collision's target (the spec's "Making bodies": "A target from the catalog", "A star as a
//! target"): what the catalog says of it at the throw's instant ([`TargetSpec`]) and its world body, made by the core's
//! own functions (`usim::from_mass_and_radius` for a planet, `database_to_star` for a star, `database_to_black_hole` for
//! a black hole).

use bevy::math::{DQuat, DVec3};
use se_core::catalog::{Catalog, ObjectRef};
use se_core::ephemeris::Ephemeris;
use se_core::usim::{self, Body, CreationRandom, StarKind};

use crate::data::SeData;
use crate::system::{BodyLighting, SystemBody};
use crate::throw::{RecordId, frames, tune};

use super::QuirkSet;

/// A catalog body as a collision's target is made from.
#[derive(Clone, Debug)]
pub struct TargetSpec {
    pub obj: ObjectRef,
    /// The catalog record's first name (US's own database knows the Solar System's by it).
    pub name: String,
    pub mass_kg: f64,
    pub radius_m: f64,
    /// SE's ellipsoid (`SystemBody::shape`); the world's body is a sphere, its override keeps this shape.
    pub shape: DVec3,
    pub orient: DQuat,
    /// SE's spin in its body frame (rad/s).
    pub spin: DVec3,
    pub surface_temperature_k: f32,
    /// Its record when the collision started: the collision ends if an in-place edit makes it another body.
    pub record: RecordId,
    /// The game's date its turn and spin are for: the collision's clock starts there.
    pub jd: f64,
    /// A star's light and age, for a star of the catalog; `None` for a planet, moon or minor body.
    pub star: Option<StarSpec>,
}

/// What the catalog says of a star thrown at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StarSpec {
    /// A star, a white dwarf, a neutron star or a black hole, by SE's class ([`star_spec`]).
    pub kind: StarKind,
    /// `lum_bol` times SE's solar luminosity (W), as its sun in other collisions is made.
    pub luminosity_w: f64,
    pub temperature_k: f64,
    /// The catalog's `Age` (s), if it has one (the core fits one from the light otherwise: a star as US's `DatabaseToStar`
    /// does, a white dwarf or neutron star by `usim::fit_compact_star_age`).
    pub age_s: Option<f64>,
}

impl TargetSpec {
    /// The target `body` of the active system as the catalog has it at `jd`: its mass as the game's gravity takes it
    /// (`ship::body_mass`), its catalog radius, its turn and spin at that instant, and its starting surface temperature:
    /// SE's own (the info panel's average) when it has one, a star's own, else the equilibrium under its star (`tune`).
    pub fn from_catalog(data: &SeData, jd: f64, body: &SystemBody, lighting: Option<&BodyLighting>) -> Result<TargetSpec, String> {
        let cat = &data.catalog;
        let obj = body.obj;
        let record = RecordId::of(cat, obj).ok_or_else(|| "the target is not a body or a star".to_string())?;
        let name = record.name.clone();
        let radius_m = body.catalog_radius_m;
        if !(radius_m > 0.0) {
            return Err(format!("{name} has no radius"));
        }
        let mass_kg = crate::ship::body_mass(data, obj, radius_m);
        if !(mass_kg > 0.0) {
            return Err(format!("{name} has no mass"));
        }
        let eph = Ephemeris::new(cat);
        let star = star_spec(cat, obj);
        let surface_temperature_k = match star {
            Some(s) => s.temperature_k as f32,
            None => catalog_temperature(&eph, cat, obj, jd).unwrap_or_else(|| tune::equilibrium_temperature(lighting.map_or(0.0, |l| l.heat as f64))),
        };
        Ok(TargetSpec {
            obj,
            name,
            mass_kg,
            radius_m,
            shape: body.catalog_shape,
            orient: eph.orientation(obj, jd),
            spin: frames::body_spin(|t| eph.orientation(obj, t), jd),
            surface_temperature_k,
            record,
            jd,
            star,
        })
    }

    /// Its world body, at the origin, at rest, turned and spinning as the catalog has it; a planet's draws from
    /// `random` (the collision's creation stream). A star by `database_to_star` from the catalog's mass, radius, age,
    /// light and temperature; a white dwarf and a neutron star by the core's function for their kind from the catalog's
    /// mass at the catalog's age, so the body shows the catalog's light (Sirius B's 0.23 Gyr: 0.0117 suns where the
    /// catalog has 0.0115), or, with no catalog age (or one the core's table refuses), the age US's fit gives for the
    /// catalog's light, or, with none, the age a thrown one gets (`tune.rs`; [`StarSpec::made_at_age`]); a black hole by
    /// `database_to_black_hole`. A neutron star's day is the catalog's rotation, or, with none (a spin under
    /// [`tune::LEAST_SPIN_RAD_S`]), drawn as a thrown one's (1 to 499 h, a spin about its pole) but from `random`'s
    /// `MathS` stream, so the thread stream stays the throws' alone (a thrown star is known before its collision
    /// starts). Their radius is their table's, not the catalog's.
    pub(super) fn make(&self, random: &mut CreationRandom) -> Result<Body, String> {
        let mut spin = self.spin;
        let made = match self.star {
            Some(s) => match s.kind {
                StarKind::BlackHole => usim::database_to_black_hole(self.mass_kg),
                StarKind::WhiteDwarf => {
                    s.made_at_age(self.mass_kg, tune::WHITE_DWARF_AGE_S, |age| usim::create_white_dwarf(self.mass_kg, age))
                }
                StarKind::NeutronStar => {
                    let rad_s = spin.length();
                    let day_h = if rad_s > tune::LEAST_SPIN_RAD_S {
                        std::f64::consts::TAU / rad_s / 3600.0
                    } else {
                        let (lo, hi) = tune::NEUTRON_STAR_DAY_HOURS;
                        let day_h = random.maths.next_in(lo, hi) as f64;
                        // (US's positive period spins about the body's -Y: `frames::us_spin`.)
                        spin = DVec3::NEG_Y * std::f64::consts::TAU / (day_h * 3600.0);
                        day_h
                    };
                    s.made_at_age(self.mass_kg, tune::NEUTRON_STAR_AGE_S, |age| usim::create_neutron_star(self.mass_kg, age, day_h))
                }
                StarKind::Star => {
                    let us = Some(frames::us_spin(self.orient, spin));
                    usim::database_to_star(&self.name, self.mass_kg, self.radius_m, s.age_s, Some(s.luminosity_w), Some(s.temperature_k), us)
                }
            },
            None => usim::from_mass_and_radius(&self.name, self.mass_kg, self.radius_m, Some(frames::us_spin(self.orient, spin)), Some(self.surface_temperature_k), random),
        };
        let mut body = made.map_err(|e| format!("{} cannot be simulated: {e}", self.name))?;
        body.rotation.value = frames::to_world_turn(self.orient);
        body.angular_velocity.value = frames::to_world_spin(spin);
        Ok(body)
    }
}

impl StarSpec {
    /// A white dwarf or a neutron star of `mass_kg` made by `made` at the catalog's age, else at the age at which it
    /// shines the catalog's light (`usim::fit_compact_star_age`, US's own fit), else at `default_s`: each age the core's
    /// table refuses falls through to the next. The fit reads the table of the game's fix set: under US's own set a
    /// neutron star's light column is the slip T3.5 fixes (every age near 1 Sun light), which no catalog light matches.
    fn made_at_age(&self, mass_kg: f64, default_s: f64, made: impl Fn(f64) -> Result<Body, usim::UsimError>) -> Result<Body, usim::UsimError> {
        let fitted = || usim::fit_compact_star_age(self.kind, mass_kg, self.luminosity_w, &QuirkSet::default().quirks()).ok();
        self.age_s.and_then(|age| made(age).ok()).or_else(|| fitted().and_then(|age| made(age).ok())).map_or_else(|| made(default_s), Ok)
    }
}

/// A catalog star's kind, light and age (`None` for anything that is not a star of the catalog). The kind is SE's class:
/// a white dwarf (`D…`), a neutron star (`Q`), a black hole (`X`); every other class the game cannot tell apart is a star.
pub(super) fn star_spec(cat: &Catalog, obj: ObjectRef) -> Option<StarSpec> {
    use se_core::star::StarKind as Se;
    let ObjectRef::Star(i) = obj else { return None };
    let s = cat.stars.get(i as usize)?;
    let kind = match s.class.kind {
        Se::BlackHole => StarKind::BlackHole,
        Se::WhiteDwarf => StarKind::WhiteDwarf,
        Se::NeutronStar => StarKind::NeutronStar,
        _ => StarKind::Star,
    };
    // SE's `Age` is in Gyr; US's year (`AgeLogYearstoSeconds`).
    let age_s = s.block.f64("Age").filter(|a| *a > 0.0).map(|gyr| gyr * 1.0e9 * 31_557_600.0);
    Some(StarSpec { kind, luminosity_w: s.lum_bol() * se_core::units::SOLAR_LUMINOSITY_W, temperature_k: s.teff, age_s })
}

/// SE's average surface temperature of a planet or moon at `jd`, as its info panel shows it (`hud.rs`): the climate
/// model under the system's stars, with SE's completion of its atmosphere. `None` for anything else.
fn catalog_temperature(eph: &Ephemeris, cat: &Catalog, obj: ObjectRef, jd: f64) -> Option<f32> {
    use se_core::climate::{self, display};
    let ObjectRef::Body(i) = obj else { return None };
    let i = i as usize;
    let walk = climate::system_walk(cat, cat.system_root(obj)?);
    let model = crate::hud::climate_model(eph, cat, i, jd, &climate::system_stars_in(cat, &walk));
    let t = model.panel(&display::catalog_view_from(eph, cat, i, jd, &display::view_stars(cat, walk))).average;
    (t.is_finite() && t > 0.0).then_some(t)
}
