//! frag §5.9, §5.10: `VolatilizationSystem` (second in the fragmentation group): the mass `MassLossSystem` took from
//! a body this frame is shown as 2 to 8 gas fragments launched from its surface.
//!
//! **Not reproducible, in US either** (port guide §5.3): each body's rotations, opacities and temperatures come from a
//! Unity `Random` seeded with the frame's `Environment.TickCount` (`FrameInput::tick_count`; every body handled in
//! the same millisecond shares the sequence), and the launch points from `Vector3D`'s static .NET `System.Random`
//! (`Budget::vector3d_random`). Both generators are ported and seeded as US seeds them, but the tick count of a
//! recorded frame is not in the recordings, so only the count, masses, sizes, speeds and temperature range of the
//! fragments can be compared with them frame by frame.

use glam::{DVec3, Vec3};

use super::{fragment_body, queue_bodies, BodyOrigin, NewFragment};
use crate::usim::body::{Body, BudgetContext, Tags};
use crate::usim::materials::{material, sphere_radius, MaterialBucket, SILICATE};
use crate::usim::maths::{clamp01, maths_smooth_step};
use crate::usim::rng::Random;
use crate::usim::surface::untiled_surface_temperature_untrusted;
use crate::usim::tides::free_fall_time;
use crate::usim::world::{utilities_density, UsWorld};

/// `NBodyOptions.MaxVolatileLossParameter` (frag §6).
const MAX_VOLATILE_LOSS_PARAMETER: f64 = 43.0;
/// `NBodyOptions.MaxVolatileFragments` (frag §6).
const MAX_VOLATILE_FRAGMENTS: i32 = 8;
/// `Tweakables.VolatileDensityFactor`, `VolatileMinDensity`, `VolatileMaxDensity` (frag §6).
const VOLATILE_DENSITY_FACTOR: f64 = 0.0001;
const VOLATILE_MIN_DENSITY: f64 = 0.05;
const VOLATILE_MAX_DENSITY: f64 = 0.5;
/// `Tweakables.TemperatureRandomization` (frag §6).
const TEMPERATURE_RANDOMIZATION: f64 = 0.5;
/// Earth's mass, the loss parameter's scale (frag §5.9).
const EARTH_MASS: f64 = 5.97219E+24;
/// FR T1.7 item 2's guard (fix-review.md T1.7: the recoil only `if m_after > 0.01 * mass[src]`), used by the T3.3
/// recoil: a parent left with no more than this share of its mass gets none.
const RECOIL_FLOOR: f64 = 0.01;

/// The deterministic part of one body's volatile fragments (frag §5.9): how many, and each one's mass, radius,
/// density and launch speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VolatileSpawn {
    pub count: i32,
    pub mass: f64,
    pub radius: f64,
    pub density: f64,
    pub speed: f64,
}

/// frag §5.9: what `CreateVolatileFragmentsJob.Execute` (`VolatilizationSystem.cs:205-250`) decides before its first
/// random draw, for a body losing `rate` kg/s (`lost` kg this frame) whose lightest escaping gas weighs
/// `min_molecular_weight` g/mol (`f64::MAX` if none). `collision_count`, `max_non_attracting` and `volatile_max` are
/// the budget's (`Budget.GetCount(CollisionFragmentation)`, `MaxNonAttracting`, `GetMax(VolatileFragmentation)`).
/// `None`: no fragment this frame.
#[allow(clippy::too_many_arguments)]
pub(crate) fn volatile_spawn(
    rate: f64,
    lost: f64,
    min_molecular_weight: f64,
    body: (f64, f64, f64, f64),
    g: f64,
    collision_count: i32,
    max_non_attracting: f64,
    volatile_max: f32,
) -> Option<VolatileSpawn> {
    let (mass, radius, density, temperature) = body;
    if rate <= 0.0 {
        return None;
    }
    let tff = free_fall_time(density, g);
    let loss_parameter = (EARTH_MASS / (rate * tff)).ln();
    if maths_smooth_step(MAX_VOLATILE_LOSS_PARAMETER, MAX_VOLATILE_LOSS_PARAMETER - 6.0, loss_parameter) <= 0.0 {
        return None;
    }
    let mut x = unity_min(MAX_VOLATILE_LOSS_PARAMETER - loss_parameter + 1.0, MAX_VOLATILE_FRAGMENTS as f64);
    let crowding = clamp01(collision_count as f64 / max_non_attracting);
    x = unity_min(x, volatile_max as f64) * (1.0 - crowding);
    if x < 1.0 {
        return None;
    }
    let count = x.ceil() as i32;
    let m = lost / count as f64;
    let mut rho = 3.03E-111 + m * 101325.0 * 1000.0 / (287.058 * temperature * 6.02214086E+23 + 0.001);
    rho *= VOLATILE_DENSITY_FACTOR;
    rho = crate::usim::materials::math_clamp(rho, VOLATILE_MIN_DENSITY, VOLATILE_MAX_DENSITY);
    let r = unity_min(sphere_radius(m, rho), 0.5 * radius);
    let rho = utilities_density(m, r);
    let silicate = material(SILICATE).map_or(f64::NAN, |s| s.extended.molecular_weight);
    let mw = if min_molecular_weight < f64::MAX { min_molecular_weight } else { silicate };
    let v_thermal = unity_min((2.7612976E-23 * temperature / (mw * 1.66053886E-27)).sqrt(), 299792458.0);
    let v_escape = (2.0 * g * mass / radius).sqrt();
    let speed = 1.1 * unity_max(v_escape, v_thermal);
    Some(VolatileSpawn { count, mass: m, radius: r, density: rho, speed })
}

/// `math.min(double, double)`.
fn unity_min(x: f64, y: f64) -> f64 {
    crate::usim::config::math_min(x, y)
}

/// `math.max(double, double)` (frag §5.9: `max(vesc, NaN)` is `vesc`).
fn unity_max(x: f64, y: f64) -> f64 {
    crate::usim::config::math_max(x, y)
}

/// `Vector3D.RandomOnUnitSphere()` (`Vector3D.cs:277-283`): the angle first, then z, from the static .NET generator.
fn random_on_unit_sphere(r: &mut crate::usim::rng::DotNetRandom) -> DVec3 {
    let angle = r.next_double() * (std::f64::consts::PI * 2.0);
    let z = r.next_double() * 2.0 - 1.0;
    let s = (1.0 - z * z).sqrt();
    DVec3::new(s * angle.cos(), s * angle.sin(), z)
}

/// `Vector3D.UnitDirection`: `v · (1 / sqrt(|v|²))`, zero stays zero.
fn unit_direction(v: DVec3) -> DVec3 {
    let l2 = v.x * v.x + v.y * v.y + v.z * v.z;
    if l2 == 0.0 {
        return DVec3::ZERO;
    }
    v * (1.0 / l2.sqrt())
}

/// frag §5.9: `VolatilizationSystem.OnUpdate` (`VolatilizationSystem.cs:523-559`) and `CreateVolatileFragmentsJob`:
/// only while time runs and with `EnableFragments && EnableVolatiles`; every body with `CanFragment`, `Temperature`
/// and buckets, in rising index order (the job runs on the main thread, in chunk order).
pub(crate) fn volatilization_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 || !w.config.enable_volatiles {
        return;
    }
    let g = w.config.g;
    let quirks = w.quirks;
    let speed_multiplier = w.settings.volatile_speed_multiplier;
    let collision_count = w.budget.counts[BudgetContext::CollisionFragmentation as usize];
    let max_non_attracting = w.budget.max_non_attracting;
    let volatile_max = w.budget.max(BudgetContext::VolatileFragmentation);
    let tick_seed = w.frame.tick_count as u32;
    let random_seed = w.settings.random_seed;
    let trust = w.settings.trust_untiled_surface_temperature;
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if b.n_body_member.is_none() || !b.tags.contains(Tags::CAN_FRAGMENT) || b.material_buckets.is_empty() {
            continue;
        }
        // The port's rule (`Settings::trust_untiled_surface_temperature`, B8): a body US would give a surface tile but
        // that has none makes no volatile fragments (its surface temperature is not trusted).
        if untiled_surface_temperature_untrusted(b, trust, g) {
            continue;
        }
        let Some(temperature) = b.temperature else { continue };
        let (mut rate, mut lost, mut min_weight) = (0.0, 0.0, f64::MAX);
        for bucket in b.material_buckets.iter().filter(|k| k.mass_loss_rate > 0.0) {
            rate += bucket.mass_loss_rate;
            lost += bucket.mass_loss_rate * delta;
            if let Some(m) = material(bucket.material_id) {
                let mw = m.extended.molecular_weight;
                if mw < min_weight && mw > 0.0 {
                    min_weight = mw;
                }
            }
        }
        let t = temperature.surface as f64;
        let body = (b.mass.value, b.radius.value, b.density.value, t);
        let Some(spawn) =
            volatile_spawn(rate, lost, min_weight, body, g, collision_count, max_non_attracting, volatile_max)
        else {
            continue;
        };
        let mut rnd = Random::new(tick_seed);
        let finite = t.is_finite();
        let tf = if finite { t as f32 } else { 0.0 };
        let mut range = (
            tf * (1.0 - TEMPERATURE_RANDOMIZATION) as f32,
            tf * (1.0 + TEMPERATURE_RANDOMIZATION) as f32,
        );
        if b.composition.ablation_mass_loss == 0.0
            && let Some(s) = b.surface.filter(|s| s.readback_received)
        {
            range = (s.temperature_surface.y, s.temperature_surface.x);
        }
        // FR T3.3 fix: each fragment carries `e_i / n` of every escaping bucket (`e_i` what `ApplyMassLossJob` took).
        let escaped: Vec<MaterialBucket> = if quirks.t3_3_volatile_fragment_materials {
            b.material_buckets
                .iter()
                .filter(|k| k.mass_loss_rate > 0.0)
                .map(|k| MaterialBucket {
                    material_id: k.material_id,
                    mass: k.mass_loss_rate * delta / spawn.count as f64,
                    ..Default::default()
                })
                .collect()
        } else {
            Vec::new()
        };
        let (position, velocity, radius, parent_mass) = (b.position.value, b.velocity.value, b.radius.value, b.mass.value);
        let mut bodies: Vec<Body> = Vec::new();
        let mut momentum = DVec3::ZERO;
        for _ in 0..spawn.count {
            let offset = random_on_unit_sphere(w.budget.vector3d_random(random_seed)) * radius;
            let dv = unit_direction(offset) * spawn.speed * speed_multiplier;
            let rotation = rnd.next_quaternion_rotation();
            let f = NewFragment {
                position: position + offset,
                velocity: velocity + dv,
                rotation,
                angular_velocity: DVec3::ZERO,
                mass: spawn.mass,
                radius: spawn.radius,
                density: spawn.density,
                origin: id,
                origin_kind: BodyOrigin::Volatilization,
                softness: 1.0,
                temperature: t,
                // `math.length((float3)dv)`: the `float3` overload wins.
                max_speed: Vec3::new(dv.x as f32, dv.y as f32, dv.z as f32).length(),
                budget: BudgetContext::VolatileFragmentation,
                mask: [Some(id), None],
            };
            let mut fragment = fragment_body(&f, &quirks);
            fragment.composition.opacity =
                if rnd.next_bool() { rnd.next_double_range(500.0, 600.0) } else { rnd.next_double_range(2000.0, 2400.0) };
            if let Some(ft) = fragment.temperature.as_mut() {
                ft.surface = if finite { rnd.next_float_range(range.0, range.1) } else { 0.0 };
            }
            if quirks.t3_3_volatile_fragment_materials {
                // FR T3.3 fix: the fragment's own buckets (the escaped gases).
                fragment.material_buckets = escaped.clone();
                momentum += spawn.mass * dv;
            }
            bodies.push(fragment);
        }
        // FR T3.3 fix: the parent's recoil, `ΔV = −Σ m dv / M` with `M` already less the lost mass. Only while `M` is
        // over FR T1.7 item 2's floor ([`RECOIL_FLOOR`]) of its mass before shedding: a parent that `TransferMassSystem`
        // emptied or nearly emptied earlier this frame (`M` 0 or a sliver: `collide/transfer.rs`) would get an infinite,
        // or a finite far-beyond-light, speed (found in the game, 2026-12-07: 2.8e19 kg shed against 16,384 kg left).
        // Below the floor no recoil, as in US: that momentum is paid by nobody, which is what US does.
        let shed = spawn.mass * spawn.count as f64;
        if quirks.t3_3_volatile_fragment_materials
            && parent_mass > RECOIL_FLOOR * (parent_mass + shed)
            && let Some(b) = w.body_mut(id)
        {
            b.velocity.value -= momentum / parent_mass;
        }
        // quirk kept (port guide §6.3): without the fix the fragments copy the parent's whole mix at instantiation and
        // the parent gets no recoil (frag §5.10).
        queue_bodies(w, bodies);
    }
}

#[cfg(test)]
mod tests;
