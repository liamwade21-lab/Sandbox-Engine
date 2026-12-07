//! The shells (expl §5.5, §5.6) and the universal drag (expl §5.12), all in `PostIntegratorGroup`: `ExplosionDragSystem`
//! and `GlobalDragSystem` see the shell before this frame's growth, `ExpandExplosionSystem` grows it.

use glam::DVec3;

use super::ShellId;
use crate::usim::collide::equations::{normalize, FLOAT_PI};
use crate::usim::report::ReportEvent;
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// expl §5.5: `ExpandExplosionSystem` (`RequireForUpdate<ExplosionForce>`, `AdvanceTime > 0`): each shell's centre
/// drifts with its velocity and its edges grow; a shell thinner than its `DissipationLimit` is destroyed through the
/// `PostCollisionEventsCommandBufferSystem` (so it is still there for this frame's `CollisionGroup`).
pub(crate) fn expand_explosion_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if w.explosions.shells.is_empty() || delta <= 0.0 {
        return;
    }
    let mut gone = Vec::new();
    for id in w.explosions.shells.ids() {
        let Some(s) = w.explosions.shells.get_mut(id) else { continue };
        // quirk kept (port guide §6.2): the centre drifts with the exploded body's velocity forever (no gravity).
        s.position += s.velocity * delta;
        let ex = &mut s.force;
        ex.outer_radius += ex.expansion_speed * delta;
        ex.inner_radius += ex.wave_front_ratio * ex.expansion_speed * delta;
        // P7b (stars §5.6, expl §5.5): a supernova shell (`ProgenitorLuminosity > 0` and a `Luminosity`) sets its
        // luminosity from the light curve here. No shell has a `Luminosity` before P7b.
        if ex.density() < ex.dissipation_limit {
            gone.push(id);
        }
    }
    for id in gone {
        w.queue(CommandBuffer::PostCollisionEvents, Command::DestroyShell(id));
        w.report.push(ReportEvent::ShellDissipated { shell: id });
    }
}

/// expl §5.6: `ExplosionDragSystem` (`DesiredDelta != 0`; the port never sets `Sandbox.Paused` or `SystemPause`): every
/// body with `Composition`, mass, radius, density, `Force` and `Temperature` in a shell feels `ρ u|u| A` toward the
/// flow (`A` = `Opacity·m` when the opacity is above 0, else `πr²` with the f32 π), clamped so one frame cannot carry it
/// past the flow; `ForceIntegrationSystem` applies it next frame. Shells in rising index order.
pub(crate) fn explosion_drag_system(w: &mut UsWorld) {
    if w.explosions.shells.is_empty() || w.config.desired_delta == 0.0 {
        return;
    }
    let dt = w.state.step_context.advanced_time;
    let shells: Vec<(ShellId, super::ExplosionShell)> = w.explosions.shells.iter().map(|(id, s)| (id, *s)).collect();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        if b.temperature.is_none() {
            continue;
        }
        let (m, r) = (b.mass.value, b.radius.value);
        if m <= 0.0 {
            continue;
        }
        let (pos, vel) = (b.position.value, b.velocity.value);
        for (_, s) in &shells {
            if !s.force.affects(s.position, pos, r) {
                continue;
            }
            let rho = s.force.density();
            if rho <= 0.0 {
                continue;
            }
            let area = if b.composition.opacity > 0.0 { b.composition.opacity * m } else { FLOAT_PI * r * r };
            let u = s.force.flow_velocity(s.position, s.velocity, pos, vel);
            let un = u.length();
            // quirk kept (port guide §6.2): no ½ and no drag coefficient.
            let mut f = rho * u * un * area;
            let mut dv = f / m * dt;
            if dv.length_squared() > u.length_squared() {
                dv = un * normalize(dv);
                f = dv / dt * m;
            }
            b.force.value += f;
        }
        // P7 (therm §5.9, `Temperature.NovaFlux`): a supernova shell (one with `Luminosity`) adds
        // `(f32)(L / (4π d² + 1e-6))` to every body outside its radius, overlap or not (quirk kept, port guide §6.2:
        // every body, every frame). None before P7b.
    }
}

/// expl §5.12 settings (`SimulationSettings.cs:929-931, 974-986`): `ApplyUniversalDrag` (off), `DensityOfSpace` (0.1
/// kg/m³), `DragCoefficient` (0.47). `DragReferenceFrame` is US's default, `FixedGrid`: the other two read
/// `SimulationProperties`' most massive body and barycentre velocity, whose sums the port does not keep (arch §5.6).
/// expl §5.12: `GlobalDragSystem` (`ApplyUniversalDrag`, `DragCoefficient > 0`, `AdvanceTime > 0`): every body with
/// `NBodyMember` and `Force` gets the scalar `−0.5 Cd ρ |v|² πr²` added to each of x, y and z.
// quirk kept (port guide §6.2): the drag is a scalar added to all three axes, not a force along −v, and unclamped.
pub(crate) fn global_drag_system(w: &mut UsWorld) {
    let s = &w.settings;
    if !s.apply_universal_drag || s.drag_coefficient <= 0.0 || w.state.advance_time <= 0.0 {
        return;
    }
    let factor = s.drag_coefficient * s.density_of_space;
    // `FixedGrid`.
    let reference = DVec3::ZERO;
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        // `Velocity, Radius, Force`: not a sun that only shines.
        if b.n_body_member.is_none() || b.is_light_only_sun() {
            continue;
        }
        let r = b.radius.value;
        let drag = -0.5 * factor * (b.velocity.value - reference).length_squared() * (FLOAT_PI * r * r);
        b.force.value += DVec3::splat(drag);
    }
}
