//! The switches for the bug fixes FR reviewed (fix-review §3's two tables). `false` everywhere is US's behaviour.
//!
//! One field per row of FR §3; a row FR splits into parts has one field per part; a quirk the port itself found
//! (US does it, FR never looked) is `p<N>_...`. Never built (architecture-throw.md,
//! "Quirks"): T1.7 (the parent's recoil) and T1.5's hard cap. Each system's task writes its switches' branches beside
//! the original, each with a test showing the fix does what FR says.

/// One `bool` per reviewed fix; `false` = US's behaviour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Quirks {
    /// T1.1 (grav §5.4, §7): `CalculateEffectiveRange` returns 0 instead of NaN for a zero-length softened pair.
    pub t1_1_zero_radius_nan: bool,
    /// T1.2 (grav §5.11): the torque kick fires when `any` torque component is non-zero, not only `all`.
    pub t1_2_torque_kick_any: bool,
    /// T1.3, mass part (arch §5.7): the `PhysicsMass` setter takes `abs` and floors `0 < m < m_e` at the electron mass.
    pub t1_3_mass_setter_floor: bool,
    /// T1.3, radius/density part (arch §5.7): the ECS writers of `Radius`/`Density`/`Mass` keep the last finite value.
    pub t1_3_radius_density_guard: bool,
    /// T1.4 (coll §5.1): collision pairs keyed by the ordered pair with Version, not the overflowing Int32 `CantorHash`.
    pub t1_4_cantor_hash_pair_key: bool,
    /// T1.5, guard only (frag §5.1, §7): `MaxFragmentCount` is raised to at least 10, so 0 gives no NaN volume.
    pub t1_5_max_fragment_count_guard: bool,
    /// T1.6, mass sum only (frag §5.5): total-fragmentation masses are normalised to add up to M (ends the truncation).
    pub t1_6_total_fragmentation_mass_sum: bool,
    /// T1.8 (frag §7): the seed helper never hands Unity's `Random` a zero state (no infinite speeds).
    pub t1_8_rng_seed_zero: bool,
    /// T1.9 (therm §7): T⁴ is taken in f64 when the f32 value overflows (above about 4.29e9 K).
    pub t1_9_t4_overflow: bool,
    /// T1.10 (expl §5.10): `!(E > 0)` in the decay branch, so a particle with `StartEnergy = 0` dies.
    pub t1_10_start_energy_zero: bool,
    /// T2.1 (frag §5.4): `SurfaceFragmentation` is passed by reference, so the shedding budget carries across frames;
    /// a frame's shedding that would take the whole body breaks it up as its shape clamp would (`shedding.rs`).
    pub t2_1_surface_fragmentation_by_ref: bool,
    /// T2.2 (SI §7, §8): the crater centre texel gets `atan2(0,0) = 0` and keeps its crater.
    pub t2_2_crater_centre_atan2: bool,
    /// T2.3 (SI §5.5, §7; STF §5): records with atlas index −1 (or past the pool) are skipped, not written to tile 0.
    pub t2_3_atlas_index_negative: bool,
    /// T2.4 (SI §5.1): eligibility-granted surfaces get their elevation ratio, so `ElevationRange` is not stuck at 1 m.
    pub t2_4_granted_elevation_range: bool,
    /// T2.5 (SI §7): craters stop deepening at `MaxDuration`.
    pub t2_5_crater_max_duration: bool,
    /// T2.6 (SI §5.8): Update-from-zero drops the three minus signs and clamps the heights at 0.
    pub t2_6_update_from_zero_heights: bool,
    /// T2.7, phase-cap part (STF §5.5.1, §7): a joint phase cap, so the overdraw creates no liquid mass.
    pub t2_7_phase_cap_overdraw: bool,
    /// T2.7, boiling-point part (STF §1, §5.5.1): the CPU boiling-point formula with the Tc clamp.
    pub t2_7_boiling_point_tc_clamp: bool,
    /// T2.8 (SI §4): impact events do not re-apply while paused (three systems gated on `AdvanceTime <= 0`).
    pub t2_8_impact_events_paused: bool,
    /// T2.9, liquid part (STF §5.4.2): the liquid flow limiter divides by `max(dt, 1)`, so `dt < 1` s creates no mass.
    pub t2_9_flow_limiter_liquid: bool,
    /// T2.9, gas part (STF §5.4.2): the gas flow limiter also takes InFlow's wind fraction `(1 − f)`.
    pub t2_9_flow_limiter_gas: bool,
    /// T3.1 (therm §5.2): radiation pressure divides by `4πd²`, not `4d²`.
    pub t3_1_radiation_pressure_pi: bool,
    /// T3.2 (therm §5.9): `NovaFlux` is reset each frame and not counted again in `StellarFlux`.
    pub t3_2_nova_flux_reset: bool,
    /// T3.3 (frag §5.10): volatilization fragments carry the escaped gases (not the bulk mix) and recoil the parent.
    pub t3_3_volatile_fragment_materials: bool,
    /// T3.4 (therm §7): no radiation force while paused; `StellarFlux` falls to 0 with no emitter.
    pub t3_4_radiation_paused: bool,
    /// T3.5 (a) (stars §7): the neutron-star luminosity applies `10^` once.
    pub t3_5_neutron_star_luminosity: bool,
    /// T3.5 (b) (stars §5.6): a Type Ia nova's `ProgenitorLuminosity` floor is `max(l_before, 1)`.
    pub t3_5_nova_luminosity_floor: bool,
    /// T3.6 (stars §5.7, coll §5.6): black-hole mass gain moves buckets, so the bucket rebuild keeps it.
    pub t3_6_black_hole_mass_gain: bool,
    /// T3.7 (stars §7, §5.3): `AffectedByCollision` is reset every running frame; `StarSystem` uses `>=`.
    pub t3_7_affected_by_collision: bool,
    /// N1 with N1b (coll §5.1 `DeterminePrimary`, frag §5.3): the primary is the larger mass, and the secondary's
    /// fragments use its own density and temperature.
    pub n1_primary_by_mass: bool,
    /// N2 (coll §5.4): the merged spin is divided by the post-merge moment of inertia.
    pub n2_merge_spin_inertia: bool,
    /// N4 (coll §5.2, frag §5.5): a black hole inside a planet sets `BudgetFactor`, so it breaks into more than 10.
    pub n4_black_hole_budget_factor: bool,
    /// P1, the port's own find (STF §5.3, `ResolveTemperatureReadbackJob`): a sea-level temperature answer does not
    /// set `ReadbackReceived`, so a body that joins a running grid keeps its seeded temperature until its first
    /// surface-temperature answer instead of reading the unset 0 K.
    pub p1_sea_level_readback_zero_kelvin: bool,
    /// P2, the port's own find (STF §5.2.1, `SurfaceInitTemperatureSystem.cs:142, :439`; `ReduceTemperatureSelectChannel`'s
    /// lapse): US seeds a tile's SEA-LEVEL temperature with `Temperature.Surface`, so the first lapse-corrected answer
    /// reads the body colder by the mean lapse over its land (a freshly seeded Earth 289.14 → 286.95 K). On: the seed's
    /// profile is built from `t + L`, `L` the area-weighted mean of `lapse · max(y·ER − seaLevel, 0)` over the seed, so
    /// the body reads back its own starting value (exact while no texel's lapsed value is clamped at 0 K).
    pub p2_seed_temperature_lapse: bool,
    /// P3, the port's own find (SI §5.9, `ResolveElevationReadbackJob.cs:158-191`): the first elevation answer replaces a
    /// seeded sea level with the 4-point volume curve's inverse (a freshly seeded Earth 25 m low). On: a sea level given
    /// to `UsWorld::seed_surface` is kept until the tracked liquid volume changes (relative 1e-6 from its first
    /// non-zero value).
    pub p3_seeded_sea_level_kept: bool,
}

impl Quirks {
    /// Every switch off: Universe Sandbox's behaviour. Every test of the port runs this way.
    pub fn universe_sandbox() -> Self {
        Quirks::default()
    }

    /// The game's set: the spec's "Bugs: kept and fixed" table (spec-throw.md, D14). Every row it marks as fixed is
    /// on; only T2.7's boiling-point part stays off (built but off by default: needs FR's Tc clamp and US is tuned
    /// around the bug). Every field is listed, so a new switch must be placed here deliberately.
    pub fn game() -> Self {
        Quirks {
            t1_1_zero_radius_nan: true,
            t1_2_torque_kick_any: true,
            t1_3_mass_setter_floor: true,
            t1_3_radius_density_guard: true,
            t1_4_cantor_hash_pair_key: true,
            t1_5_max_fragment_count_guard: true,
            t1_6_total_fragmentation_mass_sum: true,
            t1_8_rng_seed_zero: true,
            t1_9_t4_overflow: true,
            t1_10_start_energy_zero: true,
            t2_1_surface_fragmentation_by_ref: true,
            t2_2_crater_centre_atan2: true,
            t2_3_atlas_index_negative: true,
            t2_4_granted_elevation_range: true,
            t2_5_crater_max_duration: true,
            t2_6_update_from_zero_heights: true,
            t2_7_phase_cap_overdraw: true,
            t2_7_boiling_point_tc_clamp: false,
            t2_8_impact_events_paused: true,
            t2_9_flow_limiter_liquid: true,
            t2_9_flow_limiter_gas: true,
            t3_1_radiation_pressure_pi: true,
            t3_2_nova_flux_reset: true,
            t3_3_volatile_fragment_materials: true,
            t3_4_radiation_paused: true,
            t3_5_neutron_star_luminosity: true,
            t3_5_nova_luminosity_floor: true,
            t3_6_black_hole_mass_gain: true,
            t3_7_affected_by_collision: true,
            n1_primary_by_mass: true,
            n2_merge_spin_inertia: true,
            n4_black_hole_budget_factor: true,
            p1_sea_level_readback_zero_kelvin: true,
            p2_seed_temperature_lapse: true,
            p3_seeded_sea_level_kept: true,
        }
    }
}

#[cfg(test)]
mod scenes;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn universe_sandbox_is_all_false() {
        let q = Quirks::universe_sandbox();
        // Destructure without `..` so a new field must be added here too.
        let Quirks {
            t1_1_zero_radius_nan,
            t1_2_torque_kick_any,
            t1_3_mass_setter_floor,
            t1_3_radius_density_guard,
            t1_4_cantor_hash_pair_key,
            t1_5_max_fragment_count_guard,
            t1_6_total_fragmentation_mass_sum,
            t1_8_rng_seed_zero,
            t1_9_t4_overflow,
            t1_10_start_energy_zero,
            t2_1_surface_fragmentation_by_ref,
            t2_2_crater_centre_atan2,
            t2_3_atlas_index_negative,
            t2_4_granted_elevation_range,
            t2_5_crater_max_duration,
            t2_6_update_from_zero_heights,
            t2_7_phase_cap_overdraw,
            t2_7_boiling_point_tc_clamp,
            t2_8_impact_events_paused,
            t2_9_flow_limiter_liquid,
            t2_9_flow_limiter_gas,
            t3_1_radiation_pressure_pi,
            t3_2_nova_flux_reset,
            t3_3_volatile_fragment_materials,
            t3_4_radiation_paused,
            t3_5_neutron_star_luminosity,
            t3_5_nova_luminosity_floor,
            t3_6_black_hole_mass_gain,
            t3_7_affected_by_collision,
            n1_primary_by_mass,
            n2_merge_spin_inertia,
            n4_black_hole_budget_factor,
            p1_sea_level_readback_zero_kelvin,
            p2_seed_temperature_lapse,
            p3_seeded_sea_level_kept,
        } = q;
        let all = [
            t1_1_zero_radius_nan,
            t1_2_torque_kick_any,
            t1_3_mass_setter_floor,
            t1_3_radius_density_guard,
            t1_4_cantor_hash_pair_key,
            t1_5_max_fragment_count_guard,
            t1_6_total_fragmentation_mass_sum,
            t1_8_rng_seed_zero,
            t1_9_t4_overflow,
            t1_10_start_energy_zero,
            t2_1_surface_fragmentation_by_ref,
            t2_2_crater_centre_atan2,
            t2_3_atlas_index_negative,
            t2_4_granted_elevation_range,
            t2_5_crater_max_duration,
            t2_6_update_from_zero_heights,
            t2_7_phase_cap_overdraw,
            t2_7_boiling_point_tc_clamp,
            t2_8_impact_events_paused,
            t2_9_flow_limiter_liquid,
            t2_9_flow_limiter_gas,
            t3_1_radiation_pressure_pi,
            t3_2_nova_flux_reset,
            t3_3_volatile_fragment_materials,
            t3_4_radiation_paused,
            t3_5_neutron_star_luminosity,
            t3_5_nova_luminosity_floor,
            t3_6_black_hole_mass_gain,
            t3_7_affected_by_collision,
            n1_primary_by_mass,
            n2_merge_spin_inertia,
            n4_black_hole_budget_factor,
            p1_sea_level_readback_zero_kelvin,
            p2_seed_temperature_lapse,
            p3_seeded_sea_level_kept,
        ];
        assert!(all.iter().all(|&on| !on));
    }

    #[test]
    fn game_is_the_specs_bugs_table() {
        // spec-throw.md "Bugs: kept and fixed", switch by switch: (switch, on). A change here is a change of the table.
        let Quirks {
            t1_1_zero_radius_nan,
            t1_2_torque_kick_any,
            t1_3_mass_setter_floor,
            t1_3_radius_density_guard,
            t1_4_cantor_hash_pair_key,
            t1_5_max_fragment_count_guard,
            t1_6_total_fragmentation_mass_sum,
            t1_8_rng_seed_zero,
            t1_9_t4_overflow,
            t1_10_start_energy_zero,
            t2_1_surface_fragmentation_by_ref,
            t2_2_crater_centre_atan2,
            t2_3_atlas_index_negative,
            t2_4_granted_elevation_range,
            t2_5_crater_max_duration,
            t2_6_update_from_zero_heights,
            t2_7_phase_cap_overdraw,
            t2_7_boiling_point_tc_clamp,
            t2_8_impact_events_paused,
            t2_9_flow_limiter_liquid,
            t2_9_flow_limiter_gas,
            t3_1_radiation_pressure_pi,
            t3_2_nova_flux_reset,
            t3_3_volatile_fragment_materials,
            t3_4_radiation_paused,
            t3_5_neutron_star_luminosity,
            t3_5_nova_luminosity_floor,
            t3_6_black_hole_mass_gain,
            t3_7_affected_by_collision,
            n1_primary_by_mass,
            n2_merge_spin_inertia,
            n4_black_hole_budget_factor,
            p1_sea_level_readback_zero_kelvin,
            p2_seed_temperature_lapse,
            p3_seeded_sea_level_kept,
        } = Quirks::game();
        let set = [
            ("T1.1", t1_1_zero_radius_nan, true),
            ("T1.2", t1_2_torque_kick_any, true),
            ("T1.3 mass", t1_3_mass_setter_floor, true),
            ("T1.3 radius/density", t1_3_radius_density_guard, true),
            ("T1.4", t1_4_cantor_hash_pair_key, true),
            ("T1.5 guard", t1_5_max_fragment_count_guard, true),
            ("T1.6 mass sum", t1_6_total_fragmentation_mass_sum, true),
            ("T1.8", t1_8_rng_seed_zero, true),
            ("T1.9", t1_9_t4_overflow, true),
            ("T1.10", t1_10_start_energy_zero, true),
            ("T2.1", t2_1_surface_fragmentation_by_ref, true),
            ("T2.2", t2_2_crater_centre_atan2, true),
            ("T2.3", t2_3_atlas_index_negative, true),
            ("T2.4", t2_4_granted_elevation_range, true),
            ("T2.5", t2_5_crater_max_duration, true),
            ("T2.6", t2_6_update_from_zero_heights, true),
            ("T2.7a phase cap", t2_7_phase_cap_overdraw, true),
            ("T2.7b boiling point (off by default)", t2_7_boiling_point_tc_clamp, false),
            ("T2.8", t2_8_impact_events_paused, true),
            ("T2.9 liquid", t2_9_flow_limiter_liquid, true),
            ("T2.9 gas", t2_9_flow_limiter_gas, true),
            ("T3.1", t3_1_radiation_pressure_pi, true),
            ("T3.2", t3_2_nova_flux_reset, true),
            ("T3.3", t3_3_volatile_fragment_materials, true),
            ("T3.4", t3_4_radiation_paused, true),
            ("T3.5 (a) neutron-star light", t3_5_neutron_star_luminosity, true),
            ("T3.5 (b) Type Ia floor", t3_5_nova_luminosity_floor, true),
            ("T3.6", t3_6_black_hole_mass_gain, true),
            ("T3.7", t3_7_affected_by_collision, true),
            ("N1 with N1b", n1_primary_by_mass, true),
            ("N2", n2_merge_spin_inertia, true),
            ("N4", n4_black_hole_budget_factor, true),
            ("P1", p1_sea_level_readback_zero_kelvin, true),
            ("P2", p2_seed_temperature_lapse, true),
            ("P3", p3_seeded_sea_level_kept, true),
        ];
        for (row, got, want) in set {
            assert_eq!(got, want, "{row}");
        }
        assert_ne!(Quirks::game(), Quirks::universe_sandbox());
    }
}
