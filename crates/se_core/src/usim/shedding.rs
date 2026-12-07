//! Surface shedding, the spin and Roche break-up of a body's surface (port guide §4 step 13; frag §5.4,
//! `DOTS/SurfaceFragmentationSystem.cs`): a body whose tidal and centrifugal pull at the surface beats its
//! self-gravity by 5 % (`MaxEjectionFactor > 1.05`) starts shedding (`ObserveDeformation`), and from the next frame
//! sheds fragments from where the pull wins, at a rate of `(f - 1)` of its mass an hour, with the angular momentum they
//! carry taken from its spin (`CreateFragments`). The total break-up when the shape itself fails is `tides`'
//! eigenvalue clamp.

use glam::{DMat3, DVec3, Quat};

use crate::usim::body::{BudgetContext, Tags};
use crate::usim::collide::equations::{normalize, sqr, surface_point_world_velocity_at, velocity_to_reach_altitude};
use crate::usim::config::{cs_double_to_int, math_min, FragmentationFlags};
use crate::usim::fragment::{break_up, fragment_body, BodyOrigin, NewFragment, TotalFragmentation};
use crate::usim::ids::BodyId;
use crate::usim::maths::{
    arg_max, cross_product_matrix, float3x3_from_quat, frobenius_norm, max_norm, mul, mul_vec, row,
    singular_value_decomposition, sphere_volume, transpose, widen,
};
use crate::usim::materials::radius_from_volume;
use crate::usim::report::ReportEvent;
use crate::usim::rng::{job_rng, random_orthogonal, random_spin_rate, Random};
use crate::usim::spin::{math_s_rotate, quat_inverse, rotate_f32};
use crate::usim::tides::{cohesion_threshold, free_fall_time};
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// `SurfaceFragmentation` (frag §3, §5.4): the shedding budget. Never saved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceFragmentation {
    /// kg; 0 = draw one.
    pub next_fragment_mass: f64,
    /// kg.
    pub available_mass: f64,
}

// ---- Constants (frag §5.4, §6; `SurfaceFragmentationSystem.cs:1413-1417, 1500-1507`) --------------------------------

/// `gasSolidTransitionDensity` (`2000f`).
const GAS_SOLID_TRANSITION_DENSITY: f64 = 2000.0;
/// `spinFragmentationSpawnRate` (1/3600: `(f - 1)` of the mass an hour).
const SPIN_FRAGMENTATION_SPAWN_RATE: f64 = 0.0002777777777777778;
const RANDOM_VELOCITY_FACTOR: f64 = 0.1;
const SPIN_RATE_FACTOR: f64 = 1.0;
const MIN_EJECTION_FACTOR_FOR_EJECTION: f64 = 1.05;
const FRAGMENT_BASE_MASS: f64 = 5E-05;
const CENTRIFUGAL_FACTOR: f64 = 1.6;
const TIDAL_FACTOR: f64 = 8.0;

// ---- The forces at the surface (frag §5.4) ---------------------------------------------------------------------------

/// What the ejection factor reads of a body (its `DeformationState`, `TidalEffects`, state, mass, radius, density and
/// `Constitution`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Surface {
    pub deformation: DMat3,
    /// `TidalEffects.Stress`, world frame.
    pub stress: DMat3,
    pub rotation: Quat,
    /// rad/s, body frame.
    pub spin: DVec3,
    pub mass: f64,
    pub radius: f64,
    pub density: f64,
    pub cohesion: f64,
}

/// frag §5.4: `TidalFactor(D)` = `min(exp(20 ‖D - I‖_F), 8)`.
fn tidal_factor(deformation: &DMat3) -> f64 {
    math_min((20.0 * frobenius_norm(&(*deformation - DMat3::IDENTITY))).exp(), TIDAL_FACTOR)
}

/// frag §5.4: `InwardForce(D, ρ, G)` = `-1.3333333333333333 (π_f ρ G) D` (body frame).
fn inward_force(deformation: &DMat3, density: f64, g: f64) -> DMat3 {
    *deformation * (-1.3333333333333333 * (3.1415927410125732 * density * g))
}

/// frag §5.4: `OutwardForce(D, S, ω, q)` = `Rinv S Rinvᵀ TidalFactor(D) - 1.6 [ω]×²`, `Rinv` built in f32.
fn outward_force(deformation: &DMat3, stress: &DMat3, spin: DVec3, rotation: Quat) -> DMat3 {
    let rinv = widen(&float3x3_from_quat(quat_inverse(rotation)));
    let tidal = mul(&mul(&rinv, stress), &transpose(&rinv)) * tidal_factor(deformation);
    let w = cross_product_matrix(spin);
    tidal + -mul(&w, &w) * CENTRIFUGAL_FACTOR
}

/// frag §5.4: the forces, or `None` when cohesion holds the surface (`CohesionThreshold > MaxNorm(outward)`).
fn forces(s: &Surface, g: f64) -> Option<(DMat3, DMat3)> {
    let inward = inward_force(&s.deformation, s.density, g);
    let outward = outward_force(&s.deformation, &s.stress, s.spin, s.rotation);
    if cohesion_threshold(s.cohesion, s.mass, s.radius) > max_norm(&outward) {
        return None;
    }
    Some((inward, outward))
}

/// `(dirᵀ outward dir) / -(dirᵀ inward dir)`.
fn factor_along(inward: &DMat3, outward: &DMat3, dir: DVec3) -> f64 {
    let num = mul_vec(outward, dir).dot(dir);
    let den = 0.0 - mul_vec(inward, dir).dot(dir);
    num / den
}

/// frag §5.4: `EjectionFactor(dir, ...)` (`SurfaceFragmentationSystem.cs:1445-1456`): outward over inward pull along a
/// body-frame direction; 0 when cohesion holds.
pub(crate) fn ejection_factor(dir: DVec3, s: &Surface, g: f64) -> f64 {
    match forces(s, g) {
        Some((inward, outward)) => factor_along(&inward, &outward, dir),
        None => 0.0,
    }
}

/// frag §5.4: `MaxEjectionFactor` (`:1458-1478`): the factor along the dominant singular direction of the outward
/// tensor (`dsvd` of `outward / ‖outward‖_F`, the first largest value's `U` row); 0 when cohesion holds or the
/// outward tensor is zero or not finite.
pub(crate) fn max_ejection_factor(s: &Surface, g: f64) -> f64 {
    let Some((inward, outward)) = forces(s, g) else { return 0.0 };
    let f = frobenius_norm(&outward);
    if !f.is_finite() || f <= 0.0 {
        return 0.0;
    }
    let (u, sv, _) = singular_value_decomposition(&(outward * (1.0 / f)));
    factor_along(&inward, &outward, row(&u, arg_max(sv)))
}

// ---- CreateFragments (frag §5.4) -------------------------------------------------------------------------------------

/// `CreateFragments`' constants, as `OnUpdate` fills them (`:1519-1534`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShedJob {
    pub g: f64,
    /// `SimulationState.AdvanceTime`.
    pub delta: f64,
    /// `(int)SimulationState.ElapsedStepCount`.
    pub ticks: i32,
    /// `(int)(0.75 Settings.Global.MaxNonAttracting)`.
    pub max_fragment_count: i32,
    /// `max(10 / max(N, 1), 1)`, N the bodies with `SurfaceFragmentation`.
    pub max_spawned_fragments: i32,
    /// `SimulationConfig.GasFragmentsDensityFactor`.
    pub gas_fragment_density_factor: f64,
    /// FR T2.1's fix (`Quirks::t2_1_surface_fragmentation_by_ref`): the budget is kept and capped.
    pub by_ref: bool,
    /// `Quirks::t1_8_rng_seed_zero`.
    pub t1_8: bool,
}

/// What `CreateFragments` reads of the shedding body besides `Surface`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shedder {
    pub id: BodyId,
    pub surface: Surface,
    pub position: DVec3,
    pub velocity: DVec3,
    /// `Mass.transferredMass`.
    pub transferred_mass: f64,
    pub surface_temperature: f32,
    pub core_temperature: f32,
}

/// One frame's shedding of one body.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shed {
    /// In creation order.
    pub fragments: Vec<NewFragment>,
    /// The parent's spin after the angular momentum the fragments carry (body frame).
    pub spin: DVec3,
    /// The job's copy of `SurfaceFragmentation` at its end. US drops it (passed by value, FR T2.1); the fix keeps it.
    pub budget: SurfaceFragmentation,
}

/// frag §5.4: `FragmentMassRange(tidalStrength)`: `(m, 10 m)` with `m = 5e-5 (1 + 50 tidalStrength)`, fractions of M.
fn fragment_mass_range(tidal_strength: f64) -> (f64, f64) {
    let lo = FRAGMENT_BASE_MASS * (1.0 + 50.0 * tidal_strength);
    (lo, 10.0 * lo)
}

/// frag §5.4: `CreateFragments.Execute` (`SurfaceFragmentationSystem.cs:641-746`) on a copy of the body's
/// `SurfaceFragmentation`. `None`: the body no longer sheds (`MaxEjectionFactor <= 1.05`), its component is removed.
// quirk kept (port guide §6.2): the spin-down uses the next fragment's mass, not the spawned one's.
pub(crate) fn create_fragments(job: &ShedJob, b: &Shedder, mut budget: SurfaceFragmentation) -> Option<Shed> {
    let s = &b.surface;
    let (mass, radius) = (s.mass, s.radius);
    let f = max_ejection_factor(s, job.g);
    if !(f > MIN_EJECTION_FACTOR_FOR_EJECTION) {
        return None;
    }
    let mut available = SPIN_FRAGMENTATION_SPAWN_RATE * mass * (f - 1.0) * job.delta;
    // The pre-merge density: `transferredMass` is the mass lost to merges.
    let rho_b = (mass + b.transferred_mass) / sphere_volume(radius);
    let tidal_strength = frobenius_norm(&s.stress) * sqr(free_fall_time(s.density, job.g));
    let (lo, hi) = fragment_mass_range(tidal_strength);
    let average = 0.5 * (lo + hi) * mass;
    available = math_min(available, job.max_fragment_count as f64 * average);
    budget.available_mass += available;
    if job.by_ref {
        // FR T2.1 fix, with its recommended cap: the backlog is at most what one frame can spawn.
        budget.available_mass = math_min(budget.available_mass, job.max_spawned_fragments as f64 * hi * mass);
    }
    let mut rnd: Random = job_rng(b.id.index, b.id.version, job.ticks, job.t1_8);
    if budget.next_fragment_mass == 0.0 {
        budget.next_fragment_mass = mass * rnd.next_double_range(lo, hi);
    }
    let mut momentum = DVec3::ZERO;
    let (mut rejects, mut spawned) = (0, 0);
    let mut fragments = Vec::new();
    while budget.available_mass > budget.next_fragment_mass && rejects < 100 && spawned < job.max_spawned_fragments {
        // The draw comes first, every time.
        let gas = rnd.next_double() < 0.333 || rho_b < GAS_SOLID_TRANSITION_DENSITY;
        let density = if gas { rho_b * job.gas_fragment_density_factor } else { rho_b };
        let r = radius_from_volume(budget.next_fragment_mass / density);
        let offset = rnd.next_double3_direction() * (radius - r);
        if ejection_factor(normalize(offset), s, job.g) < MIN_EJECTION_FACTOR_FOR_EJECTION {
            rejects += 1;
            continue;
        }
        rejects = 0;
        budget.available_mass -= budget.next_fragment_mass;
        let position = b.position + rotate_f32(s.rotation, offset.as_vec3()).as_dvec3();
        let mut velocity = surface_point_world_velocity_at(position - b.position, s.spin, radius, s.rotation, b.velocity);
        let spin_rate = s.spin.length();
        let rel = position - b.position;
        velocity += normalize(rel) * velocity_to_reach_altitude(mass, rel.length(), radius + r, job.g);
        velocity += random_orthogonal(&mut rnd, b.position - position) * RANDOM_VELOCITY_FACTOR * spin_rate * radius;
        // Drawn even for a gas fragment.
        let spin = random_spin_rate(&mut rnd, SPIN_RATE_FACTOR);
        let spin = if gas { DVec3::ZERO } else { spin };
        let depth = radius - rel.length();
        // `math.remap(0, R - r, Tsurf, Tcore, depth - r)` = `lerp(Tsurf, Tcore, (x - 0) / (R - r - 0))`.
        let (ts, tc) = (b.surface_temperature as f64, b.core_temperature as f64);
        let temperature = ts + ((depth - r) - 0.0) / ((radius - r) - 0.0) * (tc - ts);
        let rotation = rnd.next_quaternion_rotation();
        fragments.push(NewFragment {
            position,
            velocity,
            rotation,
            angular_velocity: spin,
            mass: budget.next_fragment_mass,
            radius: r,
            density,
            origin: b.id,
            origin_kind: BodyOrigin::SurfaceFragmentation,
            softness: 1.0,
            temperature,
            max_speed: (velocity - b.velocity).length() as f32,
            budget: BudgetContext::RocheFragmentation,
            mask: [Some(b.id), None],
        });
        budget.next_fragment_mass = mass * rnd.next_double_range(lo, hi);
        // `AngularOrbitMomentumWorld(next, v - V, x - X)` = `cross(x - X, v - V) next`.
        momentum += rel.cross(velocity - b.velocity) * budget.next_fragment_mass;
        spawned += 1;
    }
    let mut spin = s.spin;
    if mass > 0.0 {
        // `Sphere.MomentOfInertia(R, M)`.
        let inertia = 0.4 * mass * radius * radius;
        spin = (spin * inertia - math_s_rotate(quat_inverse(s.rotation), momentum)) / inertia;
    }
    Some(Shed { fragments, spin, budget })
}

// ---- The system -------------------------------------------------------------------------------------------------------

/// The body's `Surface`, when it has every component the jobs read.
fn surface_of(b: &crate::usim::body::Body) -> Option<Surface> {
    let def = b.deformation_state.as_deref()?;
    Some(Surface {
        deformation: def.deformation,
        stress: b.tidal_effects?.stress,
        rotation: b.rotation.value,
        spin: b.angular_velocity.value,
        mass: b.mass.value,
        radius: b.radius.value,
        density: b.density.value,
        cohesion: b.constitution?.cohesion,
    })
}

/// frag §5.4: `SurfaceFragmentationSystem.OnUpdate` (`:1489-1546`), with fragmentation on, Spin or Roche set, time
/// advanced and `G > 0`. Its three jobs record into the fragmentation buffer, which plays after the whole
/// `FragmentationGroup` (shed fragments are made after total and impact ones, frag §4): `ObserveDeformation` adds
/// `SurfaceFragmentation` to a body whose surface gives way (it sheds from the next frame), `CreateFragments` sheds,
/// spins the body down at once and drops the component when the surface holds again, `RemoveSurfaceFragments` drops a
/// fragment's `SurfaceFragment` once it is clear of its source.
// quirk kept (port guide §6.2): Spin or Roche alone runs the whole system (they are not told apart).
pub(crate) fn surface_fragmentation_system(w: &mut UsWorld) {
    let flags = w.config.fragmentation_flags;
    if !(w.config.enable_fragmentation && (flags.contains(FragmentationFlags::SPIN) || flags.contains(FragmentationFlags::ROCHE))) {
        return;
    }
    let (delta, g) = (w.state.advance_time, w.config.g);
    if delta <= 0.0 || g <= 0.0 {
        return;
    }
    let shedding = w.live_ids().into_iter().filter(|&id| w.live_body(id).is_some_and(|b| b.surface_fragmentation.is_some())).count();
    let job = ShedJob {
        g,
        delta,
        ticks: w.state.elapsed_step_count as i32,
        max_fragment_count: cs_double_to_int(0.75 * w.settings.max_non_attracting as f64),
        max_spawned_fragments: (10 / shedding.max(1) as i32).max(1),
        gas_fragment_density_factor: w.config.gas_fragments_density_factor,
        by_ref: w.quirks.t2_1_surface_fragmentation_by_ref,
        t1_8: w.quirks.t1_8_rng_seed_zero,
    };
    let quirks = w.quirks;
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let excluded = b.n_body_member.is_none()
            || b.major_collider.is_none()
            || b.total_fragmentation.is_some()
            || b.tags.contains(Tags::BLACK_HOLE);
        let Some(surface) = surface_of(b).filter(|_| !excluded) else { continue };
        match b.surface_fragmentation {
            // `ObserveDeformation`: `CanFragment`, without `SurfaceFragmentation`.
            None if b.tags.contains(Tags::CAN_FRAGMENT) => {
                if max_ejection_factor(&surface, g) > MIN_EJECTION_FACTOR_FOR_EJECTION {
                    let start = SurfaceFragmentation::default();
                    w.queue(CommandBuffer::Fragmentation, Command::EditBody(id, Box::new(move |b| b.surface_fragmentation = Some(start))));
                }
            }
            None => {}
            // `CreateFragments`: `Attractor` (not `CanFragment`) and `Temperature`.
            Some(budget) => {
                let (Some(t), Some(_)) = (b.temperature, b.attractor) else { continue };
                let shedder = Shedder {
                    id,
                    surface,
                    position: b.position.value,
                    velocity: b.velocity.value,
                    transferred_mass: b.mass.transferred_mass,
                    surface_temperature: t.surface,
                    core_temperature: t.core,
                };
                let Some(shed) = create_fragments(&job, &shedder, budget) else {
                    w.queue(CommandBuffer::Fragmentation, Command::EditBody(id, Box::new(|b| b.surface_fragmentation = None)));
                    continue;
                };
                // FR T2.1 fix, the whole body (decided 2026-12-07): when one frame's shedding would take all the body has
                // (`FragmentMassRange` has no bound by the body: beside a black hole its first piece asks for some 30
                // Earths and `InstantiateFragmentSystem` gives it every bucket), the body breaks up as its shape clamp
                // breaks it (`DeformationSystem.cs` `EigenvectorsJob`'s order, budget factor 1; `tides/deformation.rs`),
                // in this frame. Below that, the fix's shedding as before; with the switch off, US's one giant piece.
                let shed_mass: f64 = shed.fragments.iter().map(|f| f.mass).sum();
                if job.by_ref && shed_mass >= surface.mass {
                    let order = TotalFragmentation { expected_core_fraction: 0.0, explosion_speed: 0.0, budget_factor: 1.0 };
                    if break_up(w, id, order) {
                        continue;
                    }
                }
                if let Some(b) = w.body_mut(id) {
                    b.angular_velocity.value = shed.spin;
                    if job.by_ref {
                        // FR T2.1 fix: the job's budget is the component's.
                        b.surface_fragmentation = Some(shed.budget);
                    }
                    // US: `SurfaceFragmentation` is passed by value; the budget is dropped and every frame starts
                    // from what `ObserveDeformation` wrote, {0, 0}.
                }
                for f in &shed.fragments {
                    let mut body = fragment_body(f, &quirks);
                    body.surface_fragment = Some(id);
                    w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(body)));
                    w.report.push(ReportEvent::SurfaceShed { source: id, mass: f.mass });
                }
                if !shed.fragments.is_empty() {
                    w.report.push(ReportEvent::FragmentsBorn { source: id, count: shed.fragments.len() as u32, mass: shed_mass });
                }
            }
        }
    }
    remove_surface_fragments(w);
}

/// frag §5.4: `RemoveSurfaceFragments.Execute` (`:1149-1158`): a simulated fragment loses `SurfaceFragment` once its
/// source is gone (no `NBodyMember`) or it is no longer inside `r + R_source` of the source's centre.
fn remove_surface_fragments(w: &mut UsWorld) {
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let Some(source) = b.surface_fragment.filter(|_| b.n_body_member.is_some()) else { continue };
        let inside = w
            .live_body(source)
            .filter(|s| s.n_body_member.is_some())
            // `Sphere.PointInside(c, R, p)` = `|c - p|² < R²`.
            .is_some_and(|s| (s.position.value - b.position.value).length_squared() < sqr(b.radius.value + s.radius.value));
        if !inside {
            w.queue(CommandBuffer::Fragmentation, Command::EditBody(id, Box::new(|b| b.surface_fragment = None)));
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::config::G_LITERAL;
    use crate::usim::gravity::AttractorState;
    use crate::usim::maths::diagonal_matrix;
    use crate::usim::tides::tidal_tensor;

    // FR T2.1's worked example (`tools/t22_shed.py`, `data/t22/shed.txt`): the Moon at 15,000 km from the Earth.
    const G: f64 = G_LITERAL;
    const EARTH: f64 = 5.9722751292319486E+24;
    const MOON: f64 = 7.346029e22;
    const RHO: f64 = 3344.0;
    const R: f64 = 1737500.0;

    /// The Earth's tidal tensor on a body at the origin, the Earth on +x at `d`.
    fn earth_stress(d: f64) -> DMat3 {
        let earth = AttractorState {
            id: BodyId { index: 9, version: 1 },
            position: DVec3::new(d, 0.0, 0.0),
            velocity: DVec3::ZERO,
            acceleration_intermediate: DVec3::ZERO,
            jerk_intermediate: DVec3::ZERO,
            mass: EARTH,
            radius: 6371000.0,
            rotation: Quat::IDENTITY,
            angular_velocity: DVec3::ZERO,
            j2value: 0.0,
            sign: 1.0,
        };
        tidal_tensor(None, DVec3::ZERO, R, &[earth], G)
    }

    /// A tidally locked Moon at `d` (spin about z at the orbital rate), its shape `D`.
    fn moon(d: f64, deformation: DMat3) -> Surface {
        Surface {
            deformation,
            stress: earth_stress(d),
            rotation: Quat::IDENTITY,
            spin: DVec3::new(0.0, 0.0, (G * (EARTH + MOON) / (d * d * d)).sqrt()),
            mass: MOON,
            radius: R,
            density: RHO,
            cohesion: 0.0,
        }
    }

    #[test]
    fn ejection_factor_bounds_of_t22() {
        // `data/t22/shed.txt`: with D = I (TidalFactor 1) f is 0.457 at 15,000 km and 0.193 at 20,000 km; neither
        // sheds (f > 1.05). The dominant direction is the line of centres.
        for (d, printed) in [(1.5e7, 0.457), (2.0e7, 0.193)] {
            let f = max_ejection_factor(&moon(d, DMat3::IDENTITY), G);
            assert!((f - printed).abs() < 5e-4, "{d}: {f}");
            assert_eq!(f, ejection_factor(DVec3::X, &moon(d, DMat3::IDENTITY), G));
        }
        // Cohesion that beats the outward pull holds the surface: 0.
        assert_eq!(max_ejection_factor(&Surface { cohesion: 1e12, ..moon(1.5e7, DMat3::IDENTITY) }, G), 0.0);
    }

    #[test]
    fn fragment_masses_of_t22() {
        // `data/t22/shed.txt`: tidalStrength 0.3818, fragment masses U(1.0044e-3, 1.0044e-2) M.
        let ts = frobenius_norm(&earth_stress(1.5e7)) * sqr(free_fall_time(RHO, G));
        assert!((ts - 0.3818).abs() < 5e-5, "{ts}");
        let (lo, hi) = fragment_mass_range(ts);
        assert!(((lo - 1.0044e-3) / 1.0044e-3).abs() < 1e-4 && ((hi - 1.0044e-2) / 1.0044e-2).abs() < 1e-4, "{lo} {hi}");
    }

    /// A Moon shape at 15,000 km whose `MaxEjectionFactor` is `f`: `D = diag(1 + e, 1 - e/2, 1 - e/2)` along the line
    /// of centres, `e` found by bisection (the tidal factor grows with ‖D - I‖).
    fn moon_with_factor(f: f64) -> Surface {
        let shape = |e: f64| diagonal_matrix(DVec3::new(1.0 + e, 1.0 - 0.5 * e, 1.0 - 0.5 * e));
        let (mut lo, mut hi) = (0.0, 0.2);
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if max_ejection_factor(&moon(1.5e7, shape(mid)), G) < f {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let s = moon(1.5e7, shape(hi));
        assert!((max_ejection_factor(&s, G) - f).abs() < 1e-9);
        s
    }

    /// t22's run: `frames` frames of `delta` seconds, the budget dropped every frame (US) or kept (the fix); the mass
    /// shed leaves the Moon at the frame's end. Returns (M / M0, fragments, the largest backlog over one frame's cap).
    fn run(f: f64, delta: f64, frames: i32, by_ref: bool) -> (f64, usize, f64) {
        let mut shedder = Shedder {
            id: BodyId { index: 152, version: 5 },
            surface: moon_with_factor(f),
            position: DVec3::ZERO,
            velocity: DVec3::ZERO,
            transferred_mass: 0.0,
            surface_temperature: 287.0,
            core_temperature: 1500.0,
        };
        let mut budget = SurfaceFragmentation::default();
        let (mut n, mut worst) = (0, 0.0f64);
        let (_, hi) = fragment_mass_range(frobenius_norm(&shedder.surface.stress) * sqr(free_fall_time(RHO, G)));
        for tick in 0..frames {
            let job = ShedJob {
                g: G,
                delta,
                ticks: tick,
                max_fragment_count: 1536,
                max_spawned_fragments: 10,
                gas_fragment_density_factor: 0.05,
                by_ref,
                t1_8: false,
            };
            let shed = create_fragments(&job, &shedder, budget).expect("sheds");
            worst = worst.max(shed.budget.available_mass / (10.0 * hi * shedder.surface.mass));
            n += shed.fragments.len();
            shedder.surface.mass -= shed.fragments.iter().map(|f| f.mass).sum::<f64>();
            // US: passed by value, every frame starts from {0, 0}; the fix keeps the job's copy.
            budget = if by_ref { shed.budget } else { SurfaceFragmentation::default() };
        }
        (shedder.surface.mass / MOON, n, worst)
    }

    #[test]
    fn t2_1_the_budget_resets_every_frame_or_carries_over() {
        // FR T2.1 (`data/t22/shed.txt`), f = 1.2 at 1x real time for 600 s: US sheds nothing (one frame's
        // `(f - 1) M Δ / 3600` is far below a fragment); with the fix the budget builds up and the Moon sheds
        // `(f - 1) 600 / 3600` = 3.3 % of its mass less the backlog (t22's own draws: M/M0 0.96777, 6 fragments).
        let (m, n, _) = run(1.2, 1.0 / 60.0, 36000, false);
        assert_eq!((m, n), (1.0, 0));
        let (m, n, worst) = run(1.2, 1.0 / 60.0, 36000, true);
        assert!(m > 0.962 && m < 0.975 && (3..=12).contains(&n), "fix: M/M0 {m}, {n} fragments");
        assert!(worst <= 1.0 + 1e-12);
        // f = 1.7 at 18000 s/s (300 s frames), 120 frames: the 10-a-frame cap binds either way (US 0.00171, fix 0.00117
        // with t22's draws), and with the fix the backlog is capped to one frame's spawn (t22's uncapped fix leaves
        // 0.092 M0 waiting, many times what is left).
        let (bug, nb, _) = run(1.7, 300.0, 120, false);
        let (fix, nf, worst) = run(1.7, 300.0, 120, true);
        assert!(bug < 0.05 && fix < 0.05 && nb > 900 && nf > 900, "bug {bug} ({nb}), fix {fix} ({nf})");
        assert!(worst <= 1.0 + 1e-12, "the backlog cap: {worst}");
    }

    #[test]
    fn shed_fragments_leave_from_the_surface() {
        // frag §5.4: each fragment starts `R - r` from the centre where the pull wins, gas ones (a third, and every one
        // of a body under 2000 kg/m³) at 0.05 of the pre-merge density; the next mass is drawn after each one; the
        // parent's spin loses the angular momentum they carry.
        let surface = moon_with_factor(1.7);
        let b = Shedder {
            id: BodyId { index: 152, version: 5 },
            surface,
            position: DVec3::new(1e9, 0.0, 0.0),
            velocity: DVec3::new(0.0, 1000.0, 0.0),
            transferred_mass: 0.0,
            surface_temperature: 287.0,
            core_temperature: 1500.0,
        };
        let job = ShedJob {
            g: G,
            delta: 300.0,
            ticks: 7,
            max_fragment_count: 1536,
            max_spawned_fragments: 10,
            gas_fragment_density_factor: 0.05,
            by_ref: false,
            t1_8: false,
        };
        let shed = create_fragments(&job, &b, SurfaceFragmentation::default()).unwrap();
        assert!(!shed.fragments.is_empty());
        let rho_b = MOON / sphere_volume(R);
        for f in &shed.fragments {
            let d = (f.position - b.position).length();
            assert!((d - (R - f.radius)).abs() < 1.0, "{d} vs {}", R - f.radius);
            assert!(f.density == rho_b || f.density == rho_b * 0.05);
            assert!(ejection_factor(rotate_f32(quat_inverse(b.surface.rotation), (f.position - b.position).as_vec3()).as_dvec3().normalize(), &surface, G) >= 1.0);
            assert_eq!((f.origin, f.origin_kind, f.budget, f.mask), (b.id, BodyOrigin::SurfaceFragmentation, BudgetContext::RocheFragmentation, [Some(b.id), None]));
            assert!((f.temperature - 287.0).abs() < 1e-6 * 287.0, "born at the surface temperature: {}", f.temperature);
        }
        assert!(shed.spin != surface.spin, "the parent spins down");
        // Not past 1.05: no shedding, the component goes.
        assert!(create_fragments(&job, &Shedder { surface: moon(2.0e7, DMat3::IDENTITY), ..b }, SurfaceFragmentation::default()).is_none());
    }
}
