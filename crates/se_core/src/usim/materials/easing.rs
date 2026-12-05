//! Easing toward the mass, radius, density and atmosphere targets (mat §5.6: `ApplyMassRadiusDensityTargetJob`).

use super::guard::{guard_density, guard_radius};
use super::phases::surface_mass_cap;
use super::NITROGEN;
use super::{
    bucket_mass_sum, material, math_lerp, math_saturate_f32, MassRadiusDensityTarget, MaterialBucket, PhaseType,
};
use crate::usim::config::{math_max, math_min};
use crate::usim::quirks::Quirks;
use glam::Vec4;

/// `max(0.1f, Settings.Global.UserInterpolationSpeedInSeconds)` with the setting's default `0.85f`
/// (`GlobalSettings.cs:58`, `MassRadiusDensityTargetSystem.cs:556`): the easing time, real seconds.
pub(crate) const EASE_SPEED: f32 = 0.85;

/// mat §5.6: `EaseOutQuintic(t) = 1 - (1 - saturate(t))^5`, f32 (`math.pow(float, float)` goes through f64).
fn ease_out_quintic(t: f32) -> f32 {
    1.0 - ((1.0 - math_saturate_f32(t)) as f64).powf(5.0) as f32
}

/// mat §5.6: `SetMass(buckets, newMass)`: ≤ 0 empties every bucket; an empty total splits it evenly; otherwise every
/// bucket scales by `newMass / sum` (phases unchanged).
pub(crate) fn set_bucket_mass(buckets: &mut [MaterialBucket], new_mass: f64) {
    if new_mass <= 0.0 {
        for b in buckets.iter_mut() {
            b.mass = 0.0;
        }
        return;
    }
    let sum = bucket_mass_sum(buckets);
    if sum <= 0.0 {
        let each = new_mass / buckets.len().max(1) as f64;
        for b in buckets.iter_mut() {
            b.mass = each;
        }
    } else {
        let scale = new_mass / sum;
        for b in buckets.iter_mut() {
            b.mass *= scale;
        }
    }
}

/// mat §5.6: `IsAtmosphereCapable`: a surface-simulated material.
fn atmosphere_capable(id: i32) -> bool {
    material(id).is_some_and(|m| m.surface_simulated)
}

/// mat §5.6: `ApplyAtmosphereGoal(goal, buckets, M)` (the UI's atmosphere mass).
pub(crate) fn apply_atmosphere_goal(goal: f64, buckets: &mut Vec<MaterialBucket>, body_mass: f64) {
    let cap = surface_mass_cap(body_mass);
    let mut gas_sum = 0.0;
    let mut capable_mass = 0.0;
    for b in buckets.iter() {
        if !(b.mass <= 0.0) && atmosphere_capable(b.material_id) {
            capable_mass += b.mass;
            gas_sum += b.phases.z as f64 * math_min(b.mass, cap);
        }
    }
    if gas_sum > 0.0 {
        let ratio = goal / gas_sum;
        for b in buckets.iter_mut() {
            if b.mass <= 0.0 || !atmosphere_capable(b.material_id) {
                continue;
            }
            let gas = b.get_mass(PhaseType::Gas);
            if gas <= 0.0 {
                continue;
            }
            let non_gas = b.mass - gas;
            let new_gas = ratio * gas / b.mass * math_min(b.mass, cap);
            let mut new_mass = new_gas;
            if non_gas + new_gas > cap && new_gas < cap {
                new_mass = new_gas * non_gas / (cap - new_gas);
            }
            b.set_mass(PhaseType::Gas, new_mass);
        }
    } else {
        if !(goal > 0.0) {
            return;
        }
        if capable_mass > 0.0 {
            for b in buckets.iter_mut() {
                if atmosphere_capable(b.material_id) && !(b.mass <= 0.0) {
                    let m = goal * b.mass / capable_mass;
                    b.set_mass(PhaseType::Gas, m);
                }
            }
        } else if !buckets.is_empty() {
            buckets.push(MaterialBucket {
                material_id: NITROGEN,
                mass: goal,
                phases: Vec4::new(0.0, 0.0, 1.0, 0.0),
                ..Default::default()
            });
        }
    }
}

/// mat §5.6: `ApplyMassRadiusDensityTargetJob.Execute` for one enabled target. `delta` is real seconds (f32); radius
/// and density are written through FR T1.3's guard.
// quirk kept (port guide §6.1): the mass jumps at once; radius and density ease over 0.85 real seconds.
pub(crate) fn apply_mass_radius_density_target(
    target: &mut MassRadiusDensityTarget,
    radius: &mut f64,
    density: &mut f64,
    buckets: &mut Vec<MaterialBucket>,
    delta: f32,
    speed: f32,
    quirks: &Quirks,
) {
    let mut mass;
    if target.mass_active {
        set_bucket_mass(buckets, target.mass_goal);
        mass = target.mass_goal;
        target.mass_active = false;
        if target.density_active {
            *density = guard_density(target.density_goal, *density, quirks);
            target.density_active = false;
        }
    } else {
        mass = bucket_mass_sum(buckets);
    }
    if target.atmosphere_active {
        apply_atmosphere_goal(math_max(0.0, target.atmosphere_mass_goal), buckets, mass);
        target.atmosphere_active = false;
        mass = bucket_mass_sum(buckets);
    }
    // `M` has no reader after the atmosphere goal (the C# keeps it too).
    let _ = mass;
    if target.radius_active {
        target.radius_time += delta;
        let s = ease_out_quintic(target.radius_time / speed);
        *radius = guard_radius(math_lerp(target.radius_start, target.radius_goal, s as f64), *radius, quirks);
        if target.radius_time >= speed {
            *radius = guard_radius(target.radius_goal, *radius, quirks);
            target.radius_active = false;
        }
    }
    if target.density_active {
        target.density_time += delta;
        let s = ease_out_quintic(target.density_time / speed);
        *density = guard_density(math_lerp(target.density_start, target.density_goal, s as f64), *density, quirks);
        if target.density_time >= speed {
            *density = guard_density(target.density_goal, *density, quirks);
            target.density_active = false;
        }
    }
    if !target.mass_active && !target.radius_active && !target.density_active && !target.atmosphere_active {
        target.enabled = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::materials::{IRON, SILICATE, WATER};

    const DT: f32 = 1.0 / 60.0;

    fn run(target: &mut MassRadiusDensityTarget, radius: &mut f64, frames: usize) -> Vec<f64> {
        let mut density = 1.0;
        let mut buckets = Vec::new();
        (0..frames)
            .map(|_| {
                apply_mass_radius_density_target(
                    target,
                    radius,
                    &mut density,
                    &mut buckets,
                    DT,
                    EASE_SPEED,
                    &Quirks::universe_sandbox(),
                );
                *radius
            })
            .collect()
    }

    #[test]
    fn radius_eases_over_real_time_with_f32_timers() {
        // mat §5.6, §8: the radius follows lerp(start, goal, 1 - (1 - t/0.85)^5) with t summed in f32 from
        // smoothDeltaTime (1/60 here). Expected values from an independent f32 recomputation of the C#: after
        // 51 frames RadiusTime = 0.84999985f (< 0.85f), so the goal is reached on frame 52, when it is 0.8666665f.
        let mut t = MassRadiusDensityTarget::default();
        t.set_radius(6000.0, 7000.0);
        t.enabled = true;
        let mut r = 6000.0;
        let path = run(&mut t, &mut r, 51);
        assert_eq!(t.radius_time, 0.84999985f32);
        assert!(t.radius_active && t.enabled);
        // Frame 1: s = 1 - (1 - (1/60)/0.85)^5 in f32.
        let s1 = 1.0 - ((1.0 - DT / 0.85) as f64).powf(5.0) as f32;
        assert_eq!(path[0], 6000.0 + s1 as f64 * 1000.0);
        // Near the end the f32 ease rounds to 1 from frame 50, before the timer reaches 0.85f: the goal is shown,
        // still active.
        assert!(path.windows(2).all(|w| w[1] >= w[0]) && path[48] < 7000.0 && path[49] == 7000.0);
        run(&mut t, &mut r, 1);
        assert_eq!((r, t.radius_time, t.radius_active, t.enabled), (7000.0, 0.8666665f32, false, false));
    }

    #[test]
    fn mass_jumps_at_once_and_density_goal_follows_it() {
        // mat §5.6: the mass goal scales every bucket proportionally in one frame; a pending density goal is set with it.
        let mut buckets = vec![
            MaterialBucket { material_id: IRON, mass: 1.0e24, ..Default::default() },
            MaterialBucket { material_id: SILICATE, mass: 3.0e24, ..Default::default() },
        ];
        let mut t = MassRadiusDensityTarget { enabled: true, ..Default::default() };
        t.set_mass(4.0e24, 2.0e24);
        t.set_density(5000.0, 4000.0);
        let (mut r, mut d) = (6.0e6, 5000.0);
        let q = Quirks::universe_sandbox();
        apply_mass_radius_density_target(&mut t, &mut r, &mut d, &mut buckets, DT, EASE_SPEED, &q);
        assert_eq!((buckets[0].mass, buckets[1].mass), (1.0e24 * 0.5, 3.0e24 * 0.5));
        assert_eq!(d, 4000.0);
        assert!(!t.mass_active && !t.density_active && !t.enabled);
        // An empty total splits evenly; ≤ 0 empties.
        set_bucket_mass(&mut buckets, 0.0);
        assert_eq!(bucket_mass_sum(&buckets), 0.0);
        set_bucket_mass(&mut buckets, 8.0);
        assert_eq!((buckets[0].mass, buckets[1].mass), (4.0, 4.0));
    }

    #[test]
    fn radius_guard_t1_3() {
        // FR T1.3: a NaN radius goal (e.g. ρ = 0 in RadiusFromDensity) is written by US; the guard keeps the radius.
        let mut t = MassRadiusDensityTarget { enabled: true, ..Default::default() };
        t.set_radius(6000.0, f64::NAN);
        let (mut r, mut d) = (6000.0, 1.0);
        let fix = Quirks { t1_3_radius_density_guard: true, ..Quirks::universe_sandbox() };
        apply_mass_radius_density_target(&mut t, &mut r, &mut d, &mut Vec::new(), DT, EASE_SPEED, &fix);
        assert_eq!(r, 6000.0);
        apply_mass_radius_density_target(
            &mut t,
            &mut r,
            &mut d,
            &mut Vec::new(),
            DT,
            EASE_SPEED,
            &Quirks::universe_sandbox(),
        );
        assert!(r.is_nan());
    }

    #[test]
    fn atmosphere_goal() {
        // mat §5.6 `ApplyAtmosphereGoal`: no gas yet → the goal is spread over the capable buckets by mass; no capable
        // bucket → a Nitrogen bucket of the goal, all gas.
        let m = 6e24;
        let mut buckets = vec![
            MaterialBucket { material_id: SILICATE, mass: 5e24, ..Default::default() },
            MaterialBucket {
                material_id: WATER,
                mass: 1e21,
                phases: Vec4::new(0.0, 1.0, 0.0, 0.0),
                ..Default::default()
            },
        ];
        apply_atmosphere_goal(5e18, &mut buckets, m);
        assert_eq!(buckets[0].mass, 5e24, "silicate is not surface-simulated");
        let total = 1e21 + 5e18;
        assert_eq!(buckets[1].mass, total);
        assert_eq!(buckets[1].phases.z, (5e18 / total) as f32);
        assert_eq!(buckets[1].phases.y, (1e21 / total) as f32);
        let mut rock = vec![MaterialBucket { material_id: IRON, mass: 5e24, ..Default::default() }];
        apply_atmosphere_goal(5e18, &mut rock, m);
        assert_eq!(rock.len(), 2);
        assert_eq!(
            (rock[1].material_id, rock[1].mass, rock[1].phases),
            (NITROGEN, 5e18, Vec4::new(0.0, 0.0, 1.0, 0.0))
        );
    }
}
