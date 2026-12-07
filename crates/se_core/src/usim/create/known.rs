//! US's own Solar System bodies with a composition of their own (BC §6.2; the table is `known_bodies.rs`, written by
//! the tool test `gen_usim_known_bodies`), how each table's composition reaches the depots, and their spin.

use glam::DVec3;

use super::estimate::estimate_rotation_period;
use super::known_bodies::KNOWN_BODIES;
use super::managed::Managed;
use super::orientation::{angular_frequency_to_rotation_period, initial_world_space_rotation_axis};
use crate::usim::materials::materials;
use crate::usim::rng::DotNetRandom;

/// Which table of `ubox.db` the body comes from, which decides how its row becomes a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnownKind {
    /// `Planets` (`DatabaseToPlanet`, BC §5.1).
    Planet,
    /// `Moons` (`DatabaseToMoon`, BC §5.1).
    Moon,
    /// `SolarSystemObjects` (`DatabaseToSolarSystemObject`, BC §5.4).
    SolarSystemObject,
}

/// One row of US's database, as the creation path reads it (BC §6.2's column table; the appearance columns are left
/// to their phase). `-99` is the SSO table's "unknown", 0 the others'.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnownBody {
    /// `Name`, then `FullName` where the table has one and it differs.
    pub names: &'static [&'static str],
    pub kind: KnownKind,
    /// kg.
    pub mass: f64,
    /// m.
    pub radius: f64,
    /// The composition in the row's order: `CompositionString`'s parts (planets, moons) or the SSO table's
    /// `IronFraction`, `RockFraction`, `WaterFraction`, `HydrogenFraction` that are above 0, as (material id, fraction).
    pub composition: &'static [(i32, f64)],
    pub albedo: f64,
    /// K: the planets' `Temperature` (0 for the other tables, which have none).
    pub temperature: f64,
    /// s.
    pub age: f64,
    /// s, negative = retrograde.
    pub rotation_period: f64,
    /// Degrees: `RARotationAxis` / `RightAscensionRotationAxis`.
    pub ra_rotation_axis: f64,
    /// Degrees: `DeclinationRotationAxis` / `DecRotationAxis`.
    pub dec_rotation_axis: f64,
    /// Degrees per day (moons and SSOs; 0 for planets).
    pub angular_frequency: f64,
    /// f32, 0 = unknown.
    pub elevation_to_radius_ratio: f32,
    pub j2: f64,
    /// g/mol: `MeanMolecularWeightDryAir` (planets and moons; 0 = unknown, which `DatabaseToBody.cs:553-561` makes
    /// 43.5, the `Celestial` default the other tables keep).
    pub mean_molecular_weight_dry_air: f64,
    /// `DegreesOfFreedom` (0 = unknown: 7).
    pub degrees_of_freedom: f64,
    /// Gauss: `MagneticField` (planets only; `DatabaseToBody.cs:569`); 0 elsewhere, the `Celestial` default.
    pub magnetic_field: f64,
}

/// BC §6.2: the row of US's database with this name (`Name` or `FullName`), case-insensitively.
pub fn known_body(name: &str) -> Option<&'static KnownBody> {
    let name = name.to_lowercase();
    KNOWN_BODIES.iter().find(|k| k.names.iter().any(|n| n.to_lowercase() == name))
}

impl KnownBody {
    /// BC §5.1, §5.4: the row's composition into the depots: planets through `SetKnownComposition(fractions, true)`
    /// and SSOs through `AddMassFromCompositionFractions` (both by `MaterialsByDensityDescending` index, a repeated
    /// name overwriting), moons by `AddMass(name, f × Mass)` in the string's order.
    pub(super) fn add_composition(&self, m: &mut Managed) {
        match self.kind {
            KnownKind::Planet | KnownKind::SolarSystemObject => {
                let all = materials();
                let mut fractions = vec![0.0; all.len()];
                for &(id, f) in self.composition {
                    if let Some(i) = all.iter().position(|mat| mat.id == id) {
                        fractions[i] = f;
                    }
                }
                m.add_mass_from_fractions(&fractions, m.mass);
            }
            KnownKind::Moon => {
                for &(id, f) in self.composition {
                    m.add_mass(id, f * m.mass);
                }
            }
        }
    }

    /// BC §5.1, §5.4: the row's spin. Planets: the period (or `PropertyEstimate.RotationPeriod(ρ)` when 0) about the
    /// RA/Dec axis (`Up` when both are 0). Moons and SSOs: the period if it is known and RA is 0 (the orientation
    /// stays identity), else with RA the `AngularFrequency` period about the RA/Dec axis, else the estimate.
    /// `None` = no orientation set.
    pub(super) fn spin(&self, density: f64, estimates: &mut DotNetRandom) -> (Option<DVec3>, f64) {
        let axis = || {
            if self.ra_rotation_axis == 0.0 && self.dec_rotation_axis == 0.0 {
                DVec3::Y
            } else {
                initial_world_space_rotation_axis(self.ra_rotation_axis, self.dec_rotation_axis)
            }
        };
        match self.kind {
            KnownKind::Planet => {
                let period = if self.rotation_period == 0.0 {
                    estimate_rotation_period(density, estimates)
                } else {
                    self.rotation_period
                };
                (Some(axis()), period)
            }
            KnownKind::Moon | KnownKind::SolarSystemObject => {
                // `Constants.NULL_FLOAT` (-99f) is "unknown".
                if self.rotation_period != 0.0 && self.rotation_period != -99.0 && self.ra_rotation_axis == 0.0 {
                    (None, self.rotation_period)
                } else if self.ra_rotation_axis != 0.0 {
                    (Some(axis()), angular_frequency_to_rotation_period(self.angular_frequency))
                } else {
                    (None, estimate_rotation_period(density, estimates))
                }
            }
        }
    }
}
