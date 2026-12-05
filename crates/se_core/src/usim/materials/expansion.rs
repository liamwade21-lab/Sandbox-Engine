//! mat §5.10, expl §5 "Expansion": `ExpansionSystem` (`PostIntegratorGroup`, after `DOTS.AgeSystem`, before
//! `MassRadiusDensityTargetSystem`): gas bodies (fragments, debris) grow at the speed of their gas's molecules and keep
//! their surface spin speed.

use super::{guard_density, guard_radius, material, HYDROGEN};
use crate::usim::body::Tags;
use crate::usim::collide::equations::{smoothstep, sphere_volume};
use crate::usim::config::math_min;
use crate::usim::world::UsWorld;

/// `universalGasConst` (`ExpansionSystem.cs:414`).
const UNIVERSAL_GAS_CONST: f64 = 8.3144621;
/// `minDensity` (`ExpansionSystem.cs:416`), kg/m³: below it a body grows at full speed.
const MIN_DENSITY: f64 = 1800.0;
/// `maxDensity` (`ExpansionSystem.cs:415`), kg/m³: from it on a body does not grow.
const MAX_DENSITY: f64 = 2000.0;

/// mat §5.10: `ExpansionSystem.OnUpdate` (`ExpansionSystem.cs:404-420`) and `ExpansionJob.Execute` (`:168-195`). Runs
/// when the frame advanced time and `EnableGasExpansion` is on (`Sandbox.Paused` and `SystemPause` are the port's speed
/// 0, which advances nothing), on every body with `Expansivity`, `Temperature` and `NBodyMember` and without
/// `LockDensity`. No body reads another's written values, so the order is free (US runs it as a parallel job).
pub(crate) fn expansion_system(w: &mut UsWorld) {
    if w.state.advance_time == 0.0 || !w.config.enable_gas_expansion {
        return;
    }
    // quirk kept (mat §5.10): Hydrogen's molar heat capacity (J/(mol K), the f32 widened) stands where a molar mass
    // (kg/mol) would be expected.
    let heat_capacity = material(HYDROGEN).map_or(0.0, |m| m.params.heat_capacity as f64);
    let advanced_time = w.state.step_context.advanced_time;
    let quirks = w.quirks;
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if b.n_body_member.is_none() || b.tags.contains(Tags::LOCK_DENSITY) {
            continue;
        }
        let (Some(expansivity), Some(temperature)) = (b.expansivity, b.temperature) else { continue };
        if b.density.value >= MAX_DENSITY {
            continue;
        }
        // `PositionLookup.TryGetComponent(Origin)`: an origin that is gone does not hold the body back.
        if let Some(origin) = expansivity.origin.and_then(|o| w.live_body(o)) {
            // quirk kept (mat §5.10): the test uses the expanding body's OWN radius (the origin's is read and dropped),
            // so a cloud already larger than its distance to the origin never grows.
            let d = b.position.value - origin.position.value;
            if d.length_squared() < b.radius.value * b.radius.value {
                continue;
            }
        }
        let Some(b) = w.body_mut(id) else { continue };
        let surface_speed = (b.angular_velocity.value * b.radius.value).length();
        let gas_temperature =
            if expansivity.gas_temperature > 0.0 { expansivity.gas_temperature } else { temperature.surface } as f64;
        let speed = math_min(
            (3.0 * UNIVERSAL_GAS_CONST * gas_temperature / (heat_capacity * 0.001)).sqrt(),
            expansivity.max_speed as f64,
        );
        let density_factor = 1.0 - smoothstep(MIN_DENSITY, MAX_DENSITY, b.density.value);
        let growth = speed * density_factor * expansivity.value as f64 * advanced_time;
        let radius = guard_radius(b.radius.value + growth, b.radius.value, &quirks);
        b.radius.value = radius;
        // `Equations.Sphere.Density(mass, radius)`.
        b.density.value = guard_density(b.mass.value / sphere_volume(radius), b.density.value, &quirks);
        // The spin keeps its surface speed: `select(1, (|ω r₀| / r) / |ω|, |ω|² > 0)`.
        let spin_squared = b.angular_velocity.value.length_squared();
        if spin_squared > 0.0 {
            b.angular_velocity.value *= surface_speed / radius / spin_squared.sqrt();
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;
    use crate::usim::body::{Body, BodyKind};
    use crate::usim::config::Settings;
    use crate::usim::ids::BodyId;
    use crate::usim::particles::Expansivity;
    use crate::usim::quirks::Quirks;
    use crate::usim::report::ReportEvent;
    use crate::usim::thermal::Temperature;
    use crate::usim::world::{Command, CommandBuffer};

    /// A frame that advanced 10 s with gas expansion on (`ConfigurationSystem` copies it from the settings).
    fn world() -> UsWorld {
        let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 600.0);
        w.config.enable_gas_expansion = true;
        w.state.advance_time = 10.0;
        w.state.step_context.advanced_time = 10.0;
        w
    }

    /// A live fragment (it has `Expansivity`, `Temperature` and `NBodyMember`) of radius 6 km at the origin.
    fn add_gas(w: &mut UsWorld, mass: f64, gas_temperature: f32, origin: Option<BodyId>) -> BodyId {
        let mut b = Body::new(BodyKind::Fragment);
        b.mass.value = mass;
        b.radius.value = 6.0e3;
        b.density.value = mass / sphere_volume(6.0e3);
        b.angular_velocity.value = DVec3::new(0.0, 0.0, 1.0e-3);
        b.expansivity = Some(Expansivity { value: 1.0, max_speed: f32::MAX, origin, gas_temperature });
        b.temperature = Some(Temperature { surface: 300.0, ..Default::default() });
        // A fragment joins through a command buffer, as its creators make it.
        w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(b)));
        w.report.clear();
        w.play_command_buffer(CommandBuffer::Fragmentation);
        match w.report.events[..] {
            [ReportEvent::BodyAdded { id }] => id,
            _ => unreachable!("one body added"),
        }
    }

    #[test]
    fn gas_speed_matches_the_oracle() {
        // expl §5 / mat §5.10, `data/t05/worked_example.txt` (all 17 digits): sqrt(3 R T / (Cp_H 0.001)) is
        // 1610.9083103633104 m/s at 3000 K and 509.4139362441487 at 300 K; 1315.3 at 2000 K (mat §5.10's ≈ 1,315).
        let cp = material(HYDROGEN).unwrap().params.heat_capacity as f64;
        assert_eq!(cp, 28.836000442504883);
        let v = |t: f64| (3.0 * UNIVERSAL_GAS_CONST * t / (cp * 0.001)).sqrt();
        assert_eq!(v(3000.0), 1610.9083103633104);
        assert_eq!(v(300.0), 509.4139362441487);
        assert_eq!(v(2000.0), 1315.3011275997032);
    }

    #[test]
    fn a_gas_fragment_grows_and_keeps_its_surface_spin() {
        // mat §5.10 worked through (the values from the same formulas in Python's f64): 1e15 kg at r 6 km (ρ 1105, under
        // 1800: full speed), gas at 2000 K, 10 s: r = 6000 + 1315.3011275997032 × 10, ρ = M / Sphere.Volume(r), ω scaled
        // by r₀ / r.
        let mut w = world();
        let id = add_gas(&mut w, 1.0e15, 2000.0, None);
        expansion_system(&mut w);
        let b = w.body(id).unwrap();
        assert_eq!(b.radius.value, 19153.011275997032);
        assert_eq!(b.density.value, 33.97818664996666);
        assert_eq!(b.angular_velocity.value, DVec3::new(0.0, 0.0, 0.0003132666667157101));
    }

    #[test]
    fn density_eases_the_growth_and_surface_temperature_stands_in() {
        // ρ 1900: 1 − smoothstep(1800, 2000, 1900) = 0.5. `GasTemperature` 0 takes the surface's 300 K (509.41 m/s):
        // r = 6000 + 509.4139362441487 × 0.5 × 10.
        let mut w = world();
        let id = add_gas(&mut w, 1900.0 * sphere_volume(6.0e3), 0.0, None);
        expansion_system(&mut w);
        let b = w.body(id).unwrap();
        assert_eq!(b.radius.value, 8547.069681220742);
        assert_eq!(b.density.value, 657.2878709446792);
    }

    #[test]
    fn who_does_not_grow() {
        // From 2000 kg/m³ on; inside its own radius of its origin (the quirk: the origin's radius is not used); with
        // `LockDensity`; without `NBodyMember`; when the frame advanced nothing; with gas expansion off.
        let r0 = 6.0e3;
        let mut w = world();
        let solid = add_gas(&mut w, 2000.0 * sphere_volume(r0), 2000.0, None);
        let origin = add_gas(&mut w, 1.0e15, 2000.0, None);
        w.body_mut(origin).unwrap().radius.value = 1.0;
        let inside = add_gas(&mut w, 1.0e15, 2000.0, Some(origin));
        w.body_mut(inside).unwrap().position.value = DVec3::new(0.5 * r0, 0.0, 0.0);
        let outside = add_gas(&mut w, 1.0e15, 2000.0, Some(origin));
        w.body_mut(outside).unwrap().position.value = DVec3::new(2.0 * r0, 0.0, 0.0);
        let gone = add_gas(&mut w, 1.0e15, 2000.0, Some(BodyId { index: 99, version: 1 }));
        let locked = add_gas(&mut w, 1.0e15, 2000.0, None);
        w.body_mut(locked).unwrap().tags.insert(Tags::LOCK_DENSITY);
        let suspended = add_gas(&mut w, 1.0e15, 2000.0, None);
        w.body_mut(suspended).unwrap().n_body_member = None;
        expansion_system(&mut w);
        let r = |id| w.body(id).unwrap().radius.value;
        assert_eq!([r(solid), r(inside), r(locked), r(suspended)], [r0; 4]);
        assert_eq!([r(outside), r(gone)], [19153.011275997032; 2]);

        for (advance, enabled) in [(0.0, true), (10.0, false)] {
            let mut w = world();
            w.state.advance_time = advance;
            w.config.enable_gas_expansion = enabled;
            let id = add_gas(&mut w, 1.0e15, 2000.0, None);
            expansion_system(&mut w);
            assert_eq!(w.body(id).unwrap().radius.value, r0, "advance {advance}, enabled {enabled}");
        }
    }

    #[test]
    fn t1_3_guard_on_the_writes() {
        // FR T1.3 (as the other ECS writers): a NaN growth (a NaN `Expansivity.Value`) keeps the last radius and density
        // with the switch on; US writes the NaN.
        for (fix, kept) in [(false, false), (true, true)] {
            let mut w = world();
            w.quirks.t1_3_radius_density_guard = fix;
            let id = add_gas(&mut w, 1.0e15, 2000.0, None);
            w.body_mut(id).unwrap().expansivity.as_mut().unwrap().value = f32::NAN;
            let rho0 = w.body(id).unwrap().density.value;
            expansion_system(&mut w);
            let b = w.body(id).unwrap();
            assert_eq!(b.radius.value == 6.0e3 && b.density.value == rho0, kept, "fix {fix}");
            assert_eq!(b.radius.value.is_nan(), !kept);
        }
    }
}
