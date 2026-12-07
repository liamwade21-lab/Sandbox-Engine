//! `usim`: a 1:1 Rust port of Universe Sandbox's physics (docs/spec-throw.md, docs/architecture-throw.md).
//!
//! Plain Rust: no Bevy, no GPU, no files, no clock, no threads, no global state. One `UsWorld` is one independent
//! simulation, run a frame at a time with `UsWorld::step_frame`. The formulas are the decompile's specs
//! (`docs/systems/*.md` there, entry point `docs/sandbox-engine-port.md`, "the port guide"); every ported function
//! names its spec section. With `Quirks::universe_sandbox()` the port does what US does, slips included.
//!
//! `frame` is the only caller of the systems and its header lists every live system in order. Each area's module
//! holds that area's data types and systems: `gravity`, `orbit`, `hermite`, `spin` (the integrator); `materials`;
//! `collide`; `thermal`; `fragment` and `particles`; `tides` and `shedding`; `explosion` (armed through
//! `UsWorld::edit` with `BodyEdit::SetBodyToExplode`, as US's tool arms one); `surface` (the surface grid's CPU side;
//! the game runs its GPU jobs); `radiation` (star light, its heat and pressure) and `atmosphere` (atmospheres from
//! the composition, drag, ablation, mass loss; the escaping gas becomes fragments in `fragment`'s volatilization);
//! `stars` (the isochrone tables, evolution, stellar collisions, death and the supernova, whose shell is
//! `explosion`'s) and `blackhole` (detection, the radius pinned to the Schwarzschild radius, evaporation).
//! `create` makes bodies: planets and rocks, stars, white dwarfs, neutron stars and black holes (`create_star`,
//! `database_to_star`, `create_white_dwarf`, `create_neutron_star`, `database_to_black_hole`), and the suns that only
//! shine (`create::light_only_sun`, moved and relit with `BodyEdit::LightOnlySunPosition` and `LightOnlySunLight`, and
//! no other edit); `world` holds them; `report` says what a frame did (a star's kind: `StarKind::of`). Without the
//! surface grid, `Settings::trust_untiled_surface_temperature` (off) keeps a body that should have a tile out of mass
//! loss and volatilization.

#[cfg(test)]
mod acceptance;
pub mod atmosphere;
pub mod blackhole;
pub mod body;
pub mod collide;
pub mod config;
pub mod create;
pub mod explosion;
pub mod fragment;
pub mod frame;
pub mod gravity;
pub mod hermite;
pub mod ids;
pub mod materials;
pub(crate) mod maths;
pub mod orbit;
pub mod particles;
pub mod quirks;
pub mod radiation;
pub mod report;
pub mod rng;
pub mod shedding;
pub mod spin;
pub mod stars;
pub mod surface;
pub mod thermal;
pub mod tides;
pub mod world;

pub use body::{Body, BodyKind, Tags};
pub use config::Settings;
pub use create::{
    create_neutron_star, create_star, create_white_dwarf, database_to_black_hole, database_to_star, fit_compact_star_age,
    from_known_composition, from_mass_and_mix, from_mass_and_radius, initialize_appearance, launch, light_only_sun, rock, CreationRandom, MassMix,
    RockMix, Spin,
};
pub use frame::{FiniteFault, FrameInput, FrameOutput, SubstepBudget};
pub use ids::{BodyId, KillReason, PairId};
pub use quirks::Quirks;
pub use report::{FrameReport, ReportEvent};
pub use stars::{StarKind, SupernovaType};
pub use surface::{
    AtlasInfo, GpuJob, HeightMap, HeightMaps, Kernel, Map, ReadbackId, ReadbackKind, ReadbackRequest, SurfaceFrame,
    SurfaceSeed,
};
pub use world::{BodyEdit, UsWorld, UsimError};
