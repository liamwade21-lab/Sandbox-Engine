//! frag §5.3: `ImpactEventFragmentationSystem`: each impact event with a fragmentation budget spends it on fragments
//! drawn on the crater ring (the primary's, and the secondary's when it is large) or on the intersection ring, with
//! Maxwell-Boltzmann speeds around the event's ejection velocity. The trigger (frag §5.1) and the budget's growth
//! (§5.2) are the collision group's (`collide::events`, `collide::impact`).

use glam::{DVec3, Quat, Vec3};

use super::{
    queue_fragments, BodyOrigin, ImpactFragmentationEvent, NewFragment, DENSITY_GROUP_1, DENSITY_GROUP_2,
    DENSITY_GROUP_DIVIDER, SPIN_RATE_FACTOR, TEMPERATURE_RANDOMIZATION,
};
use crate::usim::body::BudgetContext;
use crate::usim::collide::equations::{lerp_clamped, normalize, project, sqr, utilities_mass, FLOAT_PI};
use crate::usim::collide::{ImpactEvent, ImpactState};
use crate::usim::config::{math_max, math_min, FragmentationFlags};
use crate::usim::ids::{BodyId, PairId};
use crate::usim::materials::{math_clamp, sphere_radius};
use crate::usim::maths::sphere_volume;
use crate::usim::quirks::Quirks;
use crate::usim::rng::{job_rng, maxwell_boltzmann_distribution, random_orthogonal, random_spin_rate, Random};
use crate::usim::spin::{math_s_rotate, rotate_f32};
use crate::usim::world::UsWorld;

/// `Unity.Mathematics.math.FLT_MIN_NORMAL` as `normalizesafe(double3)` compares with it.
const FLT_MIN_NORMAL: f64 = 1.1754943508222875E-38;

/// `math.normalizesafe(double3)`: `x · rsqrt(dot(x, x))` when `dot > FLT_MIN_NORMAL`, else 0.
fn normalize_safe(v: DVec3) -> DVec3 {
    let len = v.dot(v);
    if len > FLT_MIN_NORMAL {
        v * (1.0 / len.sqrt())
    } else {
        DVec3::ZERO
    }
}

/// `Utilities.Volume(r)` = `4.1887902047863905 · r³`.
fn utilities_volume(radius: f64) -> f64 {
    utilities_mass(radius, 1.0)
}

/// frag §5.3: `Equations.Physics.Impact.FragmentTemperature(specific KE, ρ)` = `min(e·0.05 / 500 · ρ / 3500, 2400)`.
fn fragment_temperature(specific_kinetic_energy: f64, primary_density: f64) -> f64 {
    let heat = specific_kinetic_energy * 0.05;
    let scale = primary_density / 3500.0;
    math_min(heat / 500.0 * scale, 2400.0)
}

/// What the job reads of one body through its component lookups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Source {
    pub id: BodyId,
    pub position: DVec3,
    pub velocity: DVec3,
    pub rotation: Quat,
    pub angular_velocity: DVec3,
    pub mass: f64,
    pub transferred_mass: f64,
    pub radius: f64,
    pub density: f64,
    /// `Temperature.Surface` (0 without the component).
    pub surface_temperature: f32,
}

/// frag §5.3: `ImpactEventFragmentationSystem.EjectionContext` (`:544-592`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct EjectionContext {
    angle: f64,
    ring_normal: DVec3,
    ring_center: DVec3,
    ring_radius: f64,
    magnitude: f64,
    source_radius: f64,
    tangential_velocity: DVec3,
}

impl EjectionContext {
    /// frag §5.3: `EjectionContext.ShockwaveEjection(R, n, open, ringR, mag)`.
    fn shockwave_ejection(radius: f64, normal: DVec3, opening: f64, ring_radius: f64, magnitude: f64) -> Self {
        EjectionContext {
            source_radius: radius,
            ring_normal: normal,
            ring_center: normal * opening.cos() * radius,
            // `math.select(sin(open)·R, ringR, open < 0.001)`.
            ring_radius: if opening < 0.001 { ring_radius } else { opening.sin() * radius },
            angle: opening - 0.7853981852531433,
            magnitude,
            tangential_velocity: DVec3::ZERO,
        }
    }

    /// frag §5.3: `EjectionContext.Generate`: a point on the ring (moved out by the shock this frame), projected onto
    /// the source sphere, and a velocity tilted ±10° about the cone angle. Relative to the source's centre.
    fn generate(&self, rnd: &mut Random, ejection: f64, shockwave: f64, dt: f64, t1_8: bool) -> (DVec3, DVec3) {
        let ring = self.ring_radius + rnd.next_double_range(0.0, 1.0) * dt * shockwave;
        let p = self.ring_center + normalize(self.tangential_velocity + random_orthogonal(rnd, self.ring_normal)) * ring;
        let p = normalize(p) * self.source_radius;
        let angle = self.angle + 0.01745329238474369 * rnd.next_double_range(-10.0, 10.0);
        let outward = normalize(p - self.ring_center);
        let tilt = -self.ring_normal * math_min(angle, 1.5697963705062867).tan();
        // quirk kept (port guide §6.1): the unclamped ejection lerp can make `ejection` negative; it is squared here.
        let speed = maxwell_boltzmann_distribution(rnd, ejection, t1_8);
        (p, normalize(outward + tilt) * speed)
    }
}

/// frag §5.3: `ImpactFragmentationJob.Execute` (`:177-350`) for one event, its random stream already made. `primary`
/// is `None` when it has no `Mass`; `secondary` is `None` when it has no `NBodyMember`. Updates the event's budget and
/// returns the fragments in creation order.
pub(super) fn impact_fragmentation_job(
    impact: &ImpactEvent,
    f: &mut ImpactFragmentationEvent,
    primary: Option<&Source>,
    secondary: Option<&Source>,
    delta: f64,
    rnd: &mut Random,
    quirks: &Quirks,
) -> Vec<NewFragment> {
    let mut out = Vec::new();
    if f.available_fragment_volume < f.next_fragment_volume {
        return out;
    }
    let Some(p) = primary else { return out };
    if p.mass == 0.0 {
        return out;
    }
    let (r1, rho1) = (p.radius, p.density);
    // `(0, 0, 0, 0, 0, identity)` for a secondary without `NBodyMember`.
    let s = secondary.copied().unwrap_or(Source {
        id: p.id,
        position: DVec3::ZERO,
        velocity: DVec3::ZERO,
        rotation: Quat::IDENTITY,
        angular_velocity: DVec3::ZERO,
        mass: 0.0,
        transferred_mass: 0.0,
        radius: 0.0,
        density: 0.0,
        surface_temperature: 0.0,
    });
    let has_secondary = secondary.is_some();
    // The current masses, not the pre-impact ones.
    let vcom = (p.velocity * p.mass + s.velocity * s.mass) / (p.mass + s.mass);
    // The world normal at the original impact site, in float maths.
    let n: Vec3 = rotate_f32(p.rotation, impact.body_normal_initial);
    let intersecting = impact.state == ImpactState::Intersecting;
    let a0 = (impact.intersection_ring_radius / r1).asin();
    let mut c1 = EjectionContext::default();
    let mut c2 = EjectionContext::default();
    let mut total = 0.0;
    if !intersecting || impact.opening_angle > math_max(a0, 0.5235987901687622) {
        // The crater shockwave on the primary.
        c1 = EjectionContext::shockwave_ejection(r1, n.as_dvec3(), impact.opening_angle, impact.intersection_ring_radius, 1.0);
        total += 1.0;
        if has_secondary && s.radius > r1 / 4.0 {
            let a2 = impact.opening_angle * r1 / s.radius;
            if a2 < FLOAT_PI {
                let m = utilities_volume(s.radius) / utilities_volume(r1);
                c2 = EjectionContext::shockwave_ejection(s.radius, (-n).as_dvec3(), a2, impact.intersection_ring_radius, m);
                total += m;
            }
        }
    }
    let mut c3 = EjectionContext::default();
    if impact.state == ImpactState::Intersecting {
        // The jet from the contact ring.
        let ring_center = impact.intersection_ring_center;
        let pa = math_clamp((ring_center - p.position).length() / r1, 0.0, 1.0).asin() - 1.5707963705062866;
        // quirk kept (frag §7): with no secondary `|..| / 0` is inf, clamped to 1.
        let sa = math_clamp((ring_center - s.position).length() / s.radius, 0.0, 1.0).asin() - 1.5707963705062866;
        let d = normalize_safe(s.velocity - p.velocity);
        c3 = EjectionContext {
            source_radius: r1,
            ring_normal: n.as_dvec3(),
            angle: 0.5 * (sa - pa),
            ring_center: ring_center - p.position,
            ring_radius: impact.intersection_ring_radius,
            magnitude: 3.0,
            tangential_velocity: 4.0 * (d - project(d, n.as_dvec3())),
        };
        total += c3.magnitude;
    }
    if total == 0.0 {
        return out;
    }
    c1.magnitude /= total;
    c2.magnitude /= total;
    c3.magnitude /= total;
    if f.next_fragment_volume == 0.0 {
        f.next_fragment_volume = f.fragment_volume_range.generate(rnd.next_double());
    }
    let t1_8 = quirks.t1_8_rng_seed_zero;
    let tr = TEMPERATURE_RANDOMIZATION;
    while f.available_fragment_volume >= f.next_fragment_volume {
        // US would spin here for ever (a frozen game) on a volume that is not above 0: `MaxNonAttracting` set below 0,
        // or a zero range. The port stops instead.
        if !(f.next_fragment_volume > 0.0) {
            break;
        }
        let mut u = rnd.next_double();
        let (ctx, src, from_secondary) = if u < c1.magnitude {
            (&c1, p, false)
        } else {
            u -= c1.magnitude;
            if has_secondary && u < c2.magnitude {
                (&c2, &s, true)
            } else {
                (&c3, p, false)
            }
        };
        let (mut position, mut velocity) =
            ctx.generate(rnd, impact.ejection_velocity, impact.shockwave_speed, delta, t1_8);
        // US: always the primary's density and surface temperature, for the secondary's fragments too.
        // quirk kept (port guide §6.1) with the switch off: fragments from the secondary use the primary's density.
        let (rho, surface) = if quirks.n1_primary_by_mass && from_secondary {
            // FR §7 N1b: TransferMass's density of the secondary (its original mass over its volume) for the mass,
            // density and radius, and its own surface temperature.
            ((s.mass + s.transferred_mass) / sphere_volume(s.radius), s.surface_temperature)
        } else {
            (rho1, p.surface_temperature)
        };
        // `FragmentTemperature(½v², value4)` (`ImpactEventFragmentationSystem.cs:299`): the primary's density in both
        // branches (FR's fix leaves it).
        let mut t = fragment_temperature(0.5 * velocity.length_squared(), rho1);
        t *= lerp_clamped(1.0 - tr, 1.0 + 2.0 * tr, sqr(rnd.next_double()));
        t += surface as f64 * lerp_clamped(1.0 - 0.5 * tr, 1.0 + 0.5 * tr, rnd.next_double());
        position += src.position;
        velocity += vcom;
        // The source's surface spin velocity.
        velocity += math_s_rotate(src.rotation, src.angular_velocity).cross(position - src.position);
        let mut spin = random_spin_rate(rnd, SPIN_RATE_FACTOR);
        let mass = f.next_fragment_volume * rho;
        let mut density = rho;
        let rotation = rnd.next_quaternion_rotation();
        // `RandomizeDensity` (`:352-362`).
        let factor = if !(rnd.next_double() < DENSITY_GROUP_DIVIDER) {
            rnd.next_double_range(DENSITY_GROUP_2.0, DENSITY_GROUP_2.1)
        } else {
            rnd.next_double_range(DENSITY_GROUP_1.0, DENSITY_GROUP_1.1)
        };
        density *= factor;
        let radius = sphere_radius(mass, density);
        if density < 2000.0 {
            spin *= 0.0;
        }
        // quirk kept (port guide §6.1): pushed 1.5 radii INTO the source body.
        position -= normalize(position - src.position) * radius * 1.5;
        out.push(NewFragment {
            position,
            velocity,
            rotation,
            angular_velocity: spin,
            mass,
            radius,
            density,
            origin: src.id,
            origin_kind: BodyOrigin::ImpactFragmentation,
            softness: 1.0,
            temperature: t,
            max_speed: (velocity - vcom).length() as f32,
            budget: BudgetContext::CollisionFragmentation,
            mask: [impact.primary, impact.secondary],
        });
        f.available_fragment_volume -= f.next_fragment_volume;
        f.next_fragment_volume = f.fragment_volume_range.generate(rnd.next_double());
    }
    out
}

/// The job's view of one body (`Masses`, `Radii`, ... lookups).
fn source(w: &UsWorld, id: Option<BodyId>) -> Option<Source> {
    let id = id?;
    let b = w.live_body(id)?;
    Some(Source {
        id,
        position: b.position.value,
        velocity: b.velocity.value,
        rotation: b.rotation.value,
        angular_velocity: b.angular_velocity.value,
        mass: b.mass.value,
        transferred_mass: b.mass.transferred_mass,
        radius: b.radius.value,
        density: b.density.value,
        surface_temperature: b.temperature.map_or(0.0, |t| t.surface),
    })
}

/// frag §5.3: `ImpactEventFragmentationSystem.OnUpdate` (`:660-697`): every pair entity with an `ImpactEvent` and an
/// `ImpactFragmentationEvent` (its `CollisionPair` may be gone), in rising index order, seeded from the pair entity.
pub(crate) fn impact_event_fragmentation_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 {
        return;
    }
    if !(w.config.enable_fragmentation && w.config.fragmentation_flags.contains(FragmentationFlags::IMPACT)) {
        return;
    }
    let quirks = w.quirks;
    let ticks = w.state.elapsed_step_count as i32;
    let ids: Vec<PairId> = w
        .pairs
        .iter()
        .filter(|(_, pe)| pe.impact_event.is_some() && pe.impact_fragmentation_event.is_some())
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        let Some(pe) = w.pairs.get(id) else { continue };
        let (Some(impact), Some(mut f)) = (pe.impact_event, pe.impact_fragmentation_event) else { continue };
        // `Masses.TryGetComponent(primary)`: any body; `NBody.HasComponent(secondary)`: a simulated one.
        let primary = source(w, impact.primary);
        let simulated = impact.secondary.filter(|&s| w.live_body(s).is_some_and(|b| b.n_body_member.is_some()));
        let secondary = source(w, simulated);
        let mut rnd = job_rng(id.index, id.version, ticks, quirks.t1_8_rng_seed_zero);
        let fragments =
            impact_fragmentation_job(&impact, &mut f, primary.as_ref(), secondary.as_ref(), delta, &mut rnd, &quirks);
        if let Some(pe) = w.pairs.get_mut(id) {
            pe.impact_fragmentation_event = Some(f);
        }
        queue_fragments(w, &fragments);
    }
}
