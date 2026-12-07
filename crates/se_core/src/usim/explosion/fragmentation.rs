//! `ExplosionFragmentationSystem` (expl §5.7, `DOTS/ExplosionFragmentationSystem.cs`): bodies in a dense shell shed
//! small fragments.

use glam::DVec3;

use super::{ExplosionFragmentation, ExplosionShell, ShellId};
use crate::usim::body::{BudgetContext, Tags};
use crate::usim::collide::equations::{normalize, surface_point_world_velocity_at, velocity_to_reach_altitude, FLOAT_PI};
use crate::usim::config::FragmentationFlags;
use crate::usim::fragment::{fragment_body, BodyOrigin, NewFragment};
use crate::usim::ids::BodyId;
use crate::usim::materials::sphere_radius;
use crate::usim::report::ReportEvent;
use crate::usim::rng::{job_rng, random_on_unit_sphere, random_spin_rate, Random};
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// kg/m³: `ObserveExplosionJob` starts shedding only in a shell at least this dense (`:150`).
const OBSERVE_DENSITY: f64 = 0.03;
/// `FragmentSpawnFactor`.
const FRAGMENT_SPAWN_FACTOR: f64 = 1.0;
/// `NBodyOptions.frictionFragmentationSweeping`.
const SWEEPING_FACTOR: f64 = 0.02;
/// `GasFragmentDensityFactor` (`NBodyOptions.cs:92`).
const GAS_FRAGMENT_DENSITY_FACTOR: f64 = 0.05;
/// `Tweakables.MinimalFragmentsPerImpact` (the level1 asset's 50).
const MINIMAL_FRAGMENTS_PER_IMPACT: i32 = 50;
/// K: a shed fragment's surface and gas temperature.
const SHED_FRAGMENT_TEMPERATURE: f64 = 3000.0;

/// expl §5.7: `ExplosionFragmentationSystem.OnUpdate` (`:894-938`; `AdvanceTime > 0`, `EnableFragmentation` and the
/// `Explosion` flag): `ObserveExplosionJob` gives a body that can fragment, in a shell at least 0.03 kg/m³ dense, an
/// `ExplosionFragmentation` (several shells: the last command wins), and `ExplosionFragmentationJob` sheds from the
/// bodies that have one. Both record into the `FragmentationCommandBufferSystem`, so a body sheds from the frame after.
pub(crate) fn explosion_fragmentation_system(w: &mut UsWorld) {
    let c = &w.config;
    if !(w.state.advance_time > 0.0 && c.enable_fragmentation && c.fragmentation_flags.contains(FragmentationFlags::EXPLOSION)) {
        return;
    }
    // `MaxFragments = max((int)(0.1 · MaxNonAttracting · (1f − BudgetNonAttracting)), MinimalFragmentsPerImpact)`.
    let fill = 1.0f32 - w.budget.budget_non_attracting();
    let max_fragments = ((0.1 * w.settings.max_non_attracting as f64 * fill as f64) as i32).max(MINIMAL_FRAGMENTS_PER_IMPACT) as u32;
    let shells: Vec<(ShellId, ExplosionShell)> = w.explosions.shells.iter().map(|(id, s)| (id, *s)).collect();
    observe_explosion(w, &shells);
    let job = Shed {
        delta: w.state.advance_time,
        g: w.config.g,
        ticks: w.state.elapsed_step_count as i32,
        max_fragments,
        t1_8: w.quirks.t1_8_rng_seed_zero,
    };
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let Some(frag) = b.explosion_fragmentation else { continue };
        let Some(shell) = w.explosions.shells.get(frag.explosion_id).copied() else {
            remove_component(w, id);
            continue;
        };
        let Some((frag, fragments)) = explosion_fragmentation_job(&job, b, id, frag, &shell) else {
            remove_component(w, id);
            continue;
        };
        if let Some(b) = w.body_mut(id) {
            b.explosion_fragmentation = Some(frag);
        }
        queue(w, id, &fragments);
    }
}

/// expl §5.7: `ObserveExplosionJob.Execute` (`:154-176`): bodies with `CanFragment` and no `ExplosionFragmentation`.
fn observe_explosion(w: &mut UsWorld, shells: &[(ShellId, ExplosionShell)]) {
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if !b.tags.contains(Tags::CAN_FRAGMENT) || b.explosion_fragmentation.is_some() {
            continue;
        }
        let (pos, r) = (b.position.value, b.radius.value);
        for &(shell, s) in shells {
            if s.force.affects(s.position, pos, r) && !(s.force.density() < OBSERVE_DENSITY) {
                let start = ExplosionFragmentation { available_mass: 0.0, next_fragment_mass: 0.0, explosion_id: shell };
                w.queue(
                    CommandBuffer::Fragmentation,
                    Command::EditBody(id, Box::new(move |b| b.explosion_fragmentation = Some(start))),
                );
            }
        }
    }
}

fn remove_component(w: &mut UsWorld, id: BodyId) {
    w.queue(CommandBuffer::Fragmentation, Command::EditBody(id, Box::new(|b| b.explosion_fragmentation = None)));
}

/// What `ExplosionFragmentationJob` reads besides the body.
struct Shed {
    delta: f64,
    g: f64,
    ticks: i32,
    max_fragments: u32,
    t1_8: bool,
}

/// expl §5.7: `ExplosionFragmentationJob.Execute` (`:532-612`) for one body: its updated component and the fragments it
/// made with each one's `Composition.Opacity`, or `None` when the component goes (its shell is gone or no longer overlaps it).
fn explosion_fragmentation_job(
    job: &Shed,
    b: &crate::usim::body::Body,
    id: BodyId,
    mut frag: ExplosionFragmentation,
    shell: &ExplosionShell,
) -> Option<(ExplosionFragmentation, Vec<(NewFragment, f64)>)> {
    let (pos, vel) = (b.position.value, b.velocity.value);
    let (mass, radius, density) = (b.mass.value, b.radius.value, b.density.value);
    if !shell.force.affects(shell.position, pos, radius) {
        return None;
    }
    let rho_s = shell.force.density();
    let u = shell.force.flow_velocity(shell.position, shell.velocity, pos, vel);
    frag.available_mass += available_mass_growth(radius, rho_s, u.length(), job.delta);
    let mut rnd: Random = job_rng(id.index, id.version, job.ticks, job.t1_8);
    if frag.next_fragment_mass == 0.0 {
        frag.next_fragment_mass = generate_fragment_mass(&mut rnd, mass);
    }
    let mut fragments = Vec::new();
    let mut made = 0u32;
    while frag.next_fragment_mass < frag.available_mass && made < job.max_fragments {
        // A drawn mass that is not finite or not above 0 (a body whose mass US's setter turned negative) or an infinite
        // available mass never ends the loop when no fragment can be made.
        // US never returns here (ExplosionFragmentationSystem.cs:559); the port leaves the loop: a hang cannot be kept.
        if !(frag.next_fragment_mass.is_finite() && frag.next_fragment_mass > 0.0) || !frag.available_mass.is_finite() {
            break;
        }
        let rel = random_on_unit_sphere(&mut rnd) * radius;
        let mut v = surface_point_world_velocity_at(rel, b.angular_velocity.value, radius, b.rotation.value, vel);
        v += velocity_to_reach_altitude(mass, radius, radius * 2.0, job.g) * normalize(rel);
        v += SWEEPING_FACTOR * sweep_velocity(u, rel);
        let mf = frag.next_fragment_mass;
        let mut rho_f = density;
        let mut opacity = 0.0;
        let gas = rnd.next_double() < 0.333;
        if gas {
            let r_solid = sphere_radius(mf, rho_f);
            rho_f *= GAS_FRAGMENT_DENSITY_FACTOR;
            opacity = FLOAT_PI * r_solid * r_solid / mf;
        }
        let r_f = sphere_radius(mf, rho_f);
        let p = pos + rel - r_f * normalize(rel);
        // `math.select` evaluates both: the spin is drawn for a gas fragment too.
        let spin = random_spin_rate(&mut rnd, 1.0);
        let spin = if gas { DVec3::ZERO } else { spin };
        // quirk kept (port guide §6.2): the mass is taken off even when the fragment is not made.
        frag.available_mass -= mf;
        frag.next_fragment_mass = generate_fragment_mass(&mut rnd, mass);
        if shell.force.affects(shell.position, p, r_f) {
            let rotation = rnd.next_quaternion_rotation();
            fragments.push((
                NewFragment {
                    position: p,
                    velocity: v,
                    rotation,
                    angular_velocity: spin,
                    mass: mf,
                    radius: r_f,
                    density: rho_f,
                    origin: id,
                    origin_kind: BodyOrigin::SelfFragmentation,
                    softness: 1.0,
                    temperature: SHED_FRAGMENT_TEMPERATURE,
                    max_speed: (v - vel).length() as f32,
                    budget: BudgetContext::FrictionFragmentation,
                    mask: [Some(id), None],
                },
                opacity,
            ));
            made += 1;
        }
    }
    Some((frag, fragments))
}

/// expl §5.7: what a frame in the shell adds to `AvailableMass`, `FragmentSpawnFactor · Sphere.Area(R) · ρ_shell
/// · |u| · Δ` (`Equations.Sphere.Area(R)` = `π 4 R²`).
pub(super) fn available_mass_growth(radius: f64, shell_density: f64, flow_speed: f64, delta: f64) -> f64 {
    FRAGMENT_SPAWN_FACTOR * (std::f64::consts::PI * 4.0 * radius * radius) * shell_density * flow_speed * delta
}

/// expl §5.7: `GenerateFragmentMass` (`:615`): `U(0.0005, 0.001) · M`.
fn generate_fragment_mass(rnd: &mut Random, origin_mass: f64) -> f64 {
    rnd.next_double_range(0.0005, 0.001) * origin_mass
}

/// expl §5.7: `SweepVelocity` (`:620`).
fn sweep_velocity(flow: DVec3, rel: DVec3) -> DVec3 {
    if flow.dot(rel) < 0.0 { flow.length() * normalize(rel.cross(flow).cross(rel)) } else { flow }
}

/// The fragments of one body on the `Fragmentation` buffer, in order: the fragment archetype with the job's
/// `Expansivity`, `Temperature { Surface = 3000 }`, `InstantiateFragment` and `CollisionMask` (`fragment_body`), and its
/// `Composition { Softness = 1, Opacity }`.
fn queue(w: &mut UsWorld, id: BodyId, fragments: &[(NewFragment, f64)]) {
    if fragments.is_empty() {
        return;
    }
    let quirks = w.quirks;
    let mut mass = 0.0;
    for (f, opacity) in fragments {
        let mut body = fragment_body(f, &quirks);
        body.composition.opacity = *opacity;
        w.queue(CommandBuffer::Fragmentation, Command::CreateBody(Box::new(body)));
        mass += f.mass;
    }
    w.report.push(ReportEvent::FragmentsBorn { source: id, count: fragments.len() as u32, mass });
}
