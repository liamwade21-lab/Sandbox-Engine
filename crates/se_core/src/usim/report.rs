//! What happened this frame, for the game to show and sound (architecture-throw.md, "Interfaces"). Cleared at the
//! start of each frame; each system appends what it did.

use crate::usim::explosion::ShellId;
use crate::usim::ids::{BodyId, KillReason};

/// One thing that happened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReportEvent {
    /// A body became part of the simulation (an added body at `Simulation.Update`, or an entity a command buffer made).
    BodyAdded { id: BodyId },
    /// A body left the simulation, with US's reason (`KillReason::None` for a plain command-buffer destroy).
    BodyRemoved { id: BodyId, reason: KillReason },
    /// Two bodies started touching: their pair is intersecting (or set to combine) for the first time (coll §5.2).
    ContactStarted { primary: BodyId, secondary: BodyId },
    /// Mass moved from one body to another this frame (kg; `TransferMassSystem`'s `dm`, coll §5.4).
    MassMoved { from: BodyId, to: BodyId, mass: f64 },
    /// The primary swallowed the rest of the secondary ("Combine", or its buckets ran dry, coll §5.4, mat §5.8): the
    /// secondary is removed at the start of the next frame (`BodyRemoved` then follows with the same reason).
    Absorbed { primary: BodyId, secondary: BodyId, reason: KillReason },
    /// A pair's first transfer made an impact event (coll §5.5): J, m/s, 0..1, m.
    ImpactStarted {
        primary: BodyId,
        secondary: BodyId,
        estimated_total_energy: f64,
        average_speed: f64,
        hardness: f64,
        max_crater_radius: f64,
    },
    /// Fragments were queued from a body this frame (impact, total or surface fragmentation, frag §5.3-§5.5): their
    /// count and requested mass (kg). Each one's entity follows as `BodyAdded` when the `Fragmentation` buffer plays; what the
    /// source really gives is capped by its buckets (frag §5.6).
    FragmentsBorn { source: BodyId, count: u32, mass: f64 },
    /// A body broke up totally (frag §5.5): it is removed with `KillReason::Explosion` at the start of the next frame.
    BreakUp { id: BodyId },
    /// One fragment was shed from a body's surface this frame (spin or Roche shedding, frag §5.4): its source and mass
    /// (kg). Its entity follows as `BodyAdded` when the `Fragmentation` buffer plays.
    SurfaceShed { source: BodyId, mass: f64 },
    /// A body's shape passed the eigenvalue clamp (tidal §5.5): an eigenvalue of its deformation above 1.499
    /// (`stretched`) or below 0.501 (`squashed`). With total fragmentation on it breaks up in the next frame (`BreakUp`).
    DeformationClamped { id: BodyId, stretched: bool, squashed: bool },
    /// `ParticleLifetimeSystem` ended a particle (expl §5.10, frag §5.7): it is removed with `KillReason::Timeout` in
    /// this frame's `DestroyEntitySystem`. A fragment merged back into a major body is `Absorbed` instead.
    ParticleDied { id: BodyId, cause: ParticleDeath },
    /// An impact began cratering a body's surface tile (SI §5.5, `SurfaceImpactHeatSystem`, on the impact event's first
    /// frame; only with `Settings::surface_grid`): where (the tile's (u, v), SI §3.1) and the final crater radius as
    /// a fraction of the body's radius (radians).
    CraterStarted { body: BodyId, position: [f32; 2], max_crater_radius: f32 },
    /// `TimedExplosionSystem` blew a body up (expl §5.2): it is ghosted and heated by `shock_heating` K at once; with an
    /// ECS entity it also has `TotalFragmentation` (its fragments and `BreakUp` follow this frame) and `shell`, the
    /// shell carrying its mass outward at `explosion_velocity` m/s (`UsWorld::explosion_shells`).
    Exploded { id: BodyId, shell: Option<ShellId>, explosion_velocity: f64, shock_heating: f64 },
    /// A shell thinned below its dissipation limit (expl §5.5): it is destroyed at the end of this frame's
    /// `CollisionGroup`.
    ShellDissipated { shell: ShellId },
    /// A star went supernova.
    Supernova { id: BodyId },
    /// A body turned into a black hole.
    BecameBlackHole { id: BodyId },
}

/// Why `ParticleLifetimeSystem` ended a particle (expl §5.10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleDeath {
    /// Its managed `Mass` was not above 0.
    NoMass,
    /// An untyped particle with no material (a fragment whose source had nothing left to give, frag §5.7).
    NoMaterial,
    /// Its lifetime energy ran out.
    Decayed,
}

/// This frame's events, in the order the systems made them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameReport {
    pub events: Vec<ReportEvent>,
}

impl FrameReport {
    pub fn clear(&mut self) {
        self.events.clear();
    }

    pub fn push(&mut self, event: ReportEvent) {
        self.events.push(event);
    }
}
