# Sandbox Engine — Architecture: Throw (Universe Sandbox's physics)

**Updated:** 2026-12-05 (B1: the core's shape). Executors follow this exactly; only the orchestrator changes it.

**Scope of this file:** how the code of the Throw feature is organised. What the feature does is in
`docs/spec-throw.md` (its "Decisions" table is the user's). How Universe Sandbox ("US") does it is in the decompile,
`C:\Users\liamw\Desktop\us decomp` ("the decompile": start at its `docs/sandbox-engine-port.md`, "the port guide"; the
formulas are in `docs/systems/*.md`; the review of the bug fixes is `docs/systems/fix-review.md`, "FR"). The project's
`CLAUDE.md` applies in full. The Sidewinder mod's architecture is the top `ARCHITECTURE.md` and has nothing to do with
this work.

## Overview

Two parts, and the second only ever calls the first:

```
crates/se_core/src/usim/        the core: a Rust port of US's physics. Plain Rust: no Bevy, no GPU, no files,
                                no clock, no threads, no global state. One `UsWorld` = one independent simulation.
crates/se_engine/src/throw/     the game: owns up to four `UsWorld`s, feeds them time, turns their bodies into
                                things SE draws, the panel, the look, the sound. (Designed when P2 starts: B2.)
```

## Requirements and constraints

- **1:1 first.** With `Quirks::universe_sandbox()` the core does what US does, slips included. Every test of the port
  runs that way. A fix exists only as a `Quirks` switch (below).
- **US's types and order.** f64 unless the spec says f32 (port guide §3.2, §5.1); f32 maths is done in f32, with a cast
  exactly where C# widens. Sums and loops run in the order the spec writes. No `mul_add`, no reordering "for speed".
- **Deterministic.** The only randomness is US's own generator, seeded as US seeds it. Anything US reads from the
  machine (the wall clock's ticks, the frame rate, real time for the substep budget) is an input the caller passes in.
- **The decompile folder is read only for us.** Nothing is written, moved or deleted there. The Universe Sandbox
  install is never read by anything in this work but the copy tool of P8.
- **A clean clone passes.** `cargo test -p se_core` never needs the decompile folder: every number a test compares
  with is typed into the test or sits in `crates/se_core/tests/usim_data/` (tool-written). Only `#[ignore]`d tool
  tests read the decompile (its path: the `US_DECOMP` variable, default `C:/Users/liamw/Desktop/us decomp`).
- **What must not break:** `cargo test -p se_core`, `cargo test -p se_engine --release`, and the game with no
  collision running (same pictures, no cost each frame).

## Repository layout

| Path | In git | What lives there |
|---|---|---|
| `crates/se_core/src/usim/` | yes | the core (modules below) |
| `crates/se_core/src/usim/materials/table.rs` | yes | US's 13 materials as Rust constants, written by the tool test `gen_usim_materials`, never by hand |
| `crates/se_core/tests/usim_data/` | yes | trimmed golden traces and self-test values, written by the tool test `trim_usim_traces`, never by hand; a few MB at most |
| `crates/se_core/src/usim/acceptance/` | yes | `#[cfg(test)]`: the harness that rebuilds a recorded scene and replays it, the acceptance tests against the recordings and the game's own self-tests, the trimming tool. Inside the crate so it can prime the integrator; its module doc holds the table of every tolerance not met yet and why |
| `crates/se_engine/src/throw/`, `assets/shaders/usim/`, `assets/usim/` | yes | the game side (P2 on) |

## Modules (the core)

| Module | Its one job | May depend on |
|---|---|---|
| `usim::ids` | `BodyId` and the generational arena | std |
| `usim::quirks` | the switches | nothing |
| `usim::config` | US's globals: `SimulationConfig`, `SimulationState`, `HermiteIntegration`, `StepContext`, `TimeStepPerformance` | std |
| `usim::body` | the `Body` record, its tags, the body kinds and each kind's default tags (arch §3.6) | `ids`, glam, and the area modules' DATA TYPES only (each area's components are declared in its own module) |
| `usim::world` | `UsWorld`: the stores, the command buffers, adding, removing and editing bodies (arch §5.7, §5.8) | the four above |
| `usim::report` | what happened this frame, for the game to show and sound | `ids` |
| `usim::frame` | one frame and one substep in US's order; the clock rules. The only caller of the systems | everything |
| `usim::gravity`, `orbit`, `hermite`, `spin` | port guide §4 steps 2 to 5 | `world` |
| `usim::materials` | the table, buckets, phases, the hydrostatic radius, easing (step 6) | `ids`, glam |
| `usim::rng` | Unity's `Random` and the game's helpers on it (frag §5.0) | nothing |
| `usim::collide` | step 7 | `world`, `materials` |
| `usim::thermal` | step 8 | `world`, `materials` |
| `usim::fragment`, `particles` | steps 9 and 10; particle decay (expl §5.10) | `world`, `materials`, `rng` |
| `usim::create` | making a body from a kind and a size or mass (the decompile's `body-creation.md`) | `world`, `materials` |
| later | `tides`, `shedding`, `explosion`, `surface` (its CPU side), `radiation`, `atmosphere`, `stars`, `blackhole` | the same rule |

Direction rules: a system module never calls another system; shared maths lives in the module it belongs to and is
called from there. Only `frame` knows the order. `se_engine` depends on `se_core`, never the other way. No new crate
is added to `se_core` without the orchestrator's yes (it has glam, libm, serde, serde_json, thiserror, log).

## Interfaces

- **`BodyId { index: i32, version: i32 }`**: US's entity Index and Version, with US's types, because its random
  numbers are seeded from them. The arena hands out the lowest free index and bumps the version on reuse (our rule:
  Unity's own is unknown, frag §9.1). **Everything iterates bodies in rising index order** unless the spec gives
  another order.
- **`Body`** is one struct. What every body has is a plain field, named as port guide §3.2 names it, in Rust case
  (`mass.value`, `mass.transferred_mass`, `n_body_member.safe_timestep`). What only some kinds have is an
  `Option<..>` field (boxed when big). Tags are one small bit set (`Tags`, consts, no new crate).
- **One function per live US system**, named after the system in Rust case (`collision_detection_system`), in its
  area's module, `pub(crate) fn NAME(w: &mut UsWorld)` (a substep system also takes what the substep hands it).
  `frame.rs` calls them in the order of the decompile's `data/t01/order.txt` and port guide §1.1 and §1.2, and its
  header holds the table of every live system: module, tier, built or stub. A system not built yet is an empty
  function with its spec section in a comment, so each later task edits only its own module.
- **Command buffers.** US changes the set of bodies only when a command-buffer system runs. Systems queue commands
  on the world; `frame` plays each buffer at the place its US buffer system has in the order. Fragment creation
  order, and so the ids, follow from it.
- **`UsWorld::step_frame(&mut self, input: FrameInput) -> FrameOutput`** runs one frame. `FrameInput` carries Unity's
  frame time (f32), the speed (US's `TargetTimeStepPerRealSec`, f64), the substep budget (unbudgeted, a fixed cap, or
  real-time with a clock the caller supplies), the frame rate the fragment budget reads, and the tick count US's
  seeds read. `FrameOutput` says how much time was really covered.
- **`UsWorld::add_body`, `remove_body`, `edit`** are US's own add, remove and edit paths (arch §5.7, §5.8), with their
  first-frame rules. Nothing outside the core writes a body's fields directly while a world is running.
- **`w.report`** is cleared at the start of a frame; each system appends what it did (body added or gone with US's
  reason, contact started, mass moved, fragments born, a break-up, a supernova, a body turned black hole).
- **As built** signatures are written here after each task's review; a later task that needs one changed reports it.
- **As built by T1 (2026-12-05):**
  ```rust
  UsWorld::new(settings: Settings, quirks: Quirks, speed: f64) -> UsWorld
  add_body(&mut self, body: Body) -> Result<BodyId, UsimError>     // waits for US's `TryInitBodies`
  remove_body(&mut self, id: BodyId, reason: KillReason) -> Result<(), UsimError>
  edit(&mut self, id: BodyId, edit: BodyEdit) -> Result<(), UsimError>   // applied at `write_ecs_data_system`
  step_frame(&mut self, input: FrameInput<'_>) -> FrameOutput
  body(id), bodies(), pairs(), settings(), settings_mut(), quirks(), config(), state(), simulation(), report()
  FrameInput { delta_time: f32, smooth_delta_time: f32, speed: f64, budget: SubstepBudget, fps: f32, tick_count: i32 }
      // smooth_delta_time: Unity's `Time.smoothDeltaTime` (US eases radius and density with it); a caller with a
      // fixed frame time passes the same value as delta_time
  SubstepBudget::{ Unbudgeted, Fixed(i32), RealTime(&mut dyn FnMut() -> f64) }   // the caller's clock, in seconds
  FrameOutput { advance_time: f64, step_count: i32 }
  ```
  - The speed given to a frame takes effect on the next one (US's rule); speed 0 is a pause.
  - There is no copy of the bodies on a "managed" side. What US's managed side decides is kept as rules: edits wait
    for `write_ecs_data_system`, new bodies for `TryInitBodies`, and `Body::managed` holds the managed-only state.
  - Body versions start at 1. Bodies and collision pairs draw their indices from ONE allocator, as Unity's entities
    do (US seeds some random streams from a pair's id and some from a body's: two spaces would let them collide).
    The numbers are still our own, so the port is a "port with its own IDs" in the sense of the golden traces'
    tolerances.
  - The real-time substep budget only learns on frames run with `SubstepBudget::RealTime`: the game passes it on
    every frame; tests use `Unbudgeted` or `Fixed`.
  - The table of every live system, in order, with its module and whether it is built, is the header of
    `frame/mod.rs`.
  - **A body's first frame.** US starts a new body's Hermite intermediates at zero, which moves it by millimetres
    compared with a body that has been running. A scene rebuilt from a recording's frame 0 must prime them as US's
    state after its own frame 0 has them (T2's replay test shows how), or it will not match the recording.
  - Mathematical points (barycentres, Lagrange points) are not built: this feature never creates one.
  - **Rebuilding a recorded scene** (found by T4's review): each starting body needs its recorded material buckets
    (the `comp` column), its core and surface temperature, the composition's tuning-factor signal and the
    `SIMULATE_RADIUS` tag US gives every body with a composition. Without buckets nothing resizes a body, and a
    merge runs wrong after its first frames. In US a radius follows its mass two frames late, then eases.
  - Collision pairs that US has stripped of their `CollisionPair` component stay in the store with `removed` set
    (their `ImpactEvent` lives on); everything that wants live pairs goes through `live_pairs`.
- **As built by T8, making bodies (`usim::create`, re-exported from `usim`):**
  ```rust
  rock(radius_m: f64, mix: RockMix, keep_radius: bool, surface_temperature: Option<f32>) -> Result<Body, UsimError>
  from_mass_and_radius(name: &str, mass_kg: f64, radius_m: f64, spin: Option<Spin>,
                       surface_temperature: Option<f32>, random: &mut CreationRandom) -> Result<Body, UsimError>
  from_known_composition(mass_kg, radius_m, buckets: &[(i32, f64)], spin, surface_temperature) -> Result<Body, UsimError>
  from_mass_and_mix(name, mass_kg, mix: MassMix, surface_temperature) -> Result<Body, UsimError>
  RockMix::{Rock, Iron, Ice}; Spin { axis: DVec3, rotation_period_s: f64 }; CreationRandom::new(seed: i32)
  known_body(name) -> Option<&'static KnownBody>   // US's own 23 Solar System bodies, by name
  create::launch::{distance_and_initial_velocity, auto_launch_velocity, spawn_position, launch_velocity, ..}
  ```
  - The caller sets the place and the velocity on the returned `Body`, then `UsWorld::add_body`.
  - `surface_temperature: Some(t)` starts the body at that temperature; `None` is US's freshly added body, which
    snaps to its equilibrium temperature on its first frame (2.7 K while no sun shines on it: before P7 the game
    always passes `Some`).
  - `from_mass_and_radius` keeps the given radius (it sets the radius-keeping flag before the first radius update,
    as US's moon path does); `rock(.., keep_radius: true, ..)` likewise.
  - US's body creation draws from .NET's `System.Random`, not Unity's generator: `rng::DotNetRandom`.

## Standards

- **Names are US's**, in Rust case, so the code can be found from the spec and back. Every function that ports a US
  function has a one-line comment with its spec section (`// grav §5.4`). No C# pasted in comments.
- **Quirks.** A switch exists only for a fix that FR reviewed and gives exact code for: one `bool` field per row of
  FR §3 (named after its id and what it is: `t1_1_zero_radius_nan`, `n2_merge_spin_inertia`; a row FR splits gets one
  field per part), `false` meaning US's behaviour. Both branches sit side by side at the place of the quirk, each
  with its spec section. The writer of a system writes its switches' branches and, for each, one test showing the fix
  does what FR says. `Quirks::game()` is the set the spec's "Bugs" table lists as on. Never built: T1.7 (FR: recoil
  alone makes momentum worse) and T1.5's hard cap. **Every other quirk of port guide §6 is simply ported as it is**,
  with a `// quirk kept (port guide §6.x): ...` comment so nobody "repairs" it later.
- **Tests.** Each worked example of port guide §4 is a unit test beside the code it checks, with the digits the guide
  or its oracle file prints (relative 1e-6 on printed digits; bit for bit where the oracle gives all 17). A test that
  takes over about 10 s in a debug build is `#[ignore]`d with the reason and run with
  `cargo test -p se_core --release usim -- --include-ignored`.
- **No panics on bad numbers** inside a step: a NaN is either US's kept behaviour or its switch's fix. Bad input at
  the public edge is an `Err`. No `unsafe`.
- **Size.** A file over about 800 lines is split by the spec's sub-steps into a folder of the same name.
- New files are LF. Tool-written files say so in their first line.

## Working rules (every writer and checker)

- A brief lists the files its writer owns; nobody edits outside it. A needed change elsewhere is reported.
- Build and test the core with `cargo test -p se_core usim` (and `cargo build -p se_core`). The game itself is built
  with `cargo build --profile agent` while iterating (about 9 minutes for release: once, at the end of a phase), and
  run only through `.audit/tools/runport.sh`.
- If a build fails in a file you do not own, another writer is mid-edit: wait a minute and retry, never fix it. Save
  files in states that compile.
- The orchestrator commits after review. Writers do not commit, push or change branches.
- **The release exe is built only in the project folder itself**, at a moment when no writer is mid-edit (between
  waves, everything committed). Never from a git worktree or a copy: `config::source_assets` bakes the building
  folder in (`CARGO_MANIFEST_DIR`), so an exe built elsewhere cannot find the game's files (done wrong once,
  2026-12-05; the 1.4.1 exe was put back from its zip).
- Reports give every number's source (spec section or oracle file).

## Technical designs

- **B1 The core's shape (P1, tasks T1 to T8):** everything above. Build order inside the core is port guide §4's;
  the tasks and who owns which files are in `PROGRESS.md`.
- **B2 The game side's first part: `BodyOverrides` (P2a; needs nothing of the core, so it is built beside it).**
  - `crates/se_engine/src/throw/` is a core plugin (`ThrowPlugin`, in `main.rs`'s list), not a mod.
    `throw/body_override.rs` holds the one resource through which anything changes a catalog body for a while:
    ```rust
    #[derive(Resource, Default)] pub struct BodyOverrides { /* ObjectRef -> BodyOverride */ }
    pub struct BodyOverride { pub pos: UPos, pub orient: DQuat, pub radius_m: f64, pub shape: DVec3,
                              pub mass_kg: f64, pub gone: bool, pub star: Option<StarLight> }
    pub struct StarLight { pub luminosity_w: f64, pub temperature_k: f64 }
    // get, set, remove, clear, is_empty
    ```
    Whoever runs a simulation writes it each frame before `update_bodies` (later the bridge; in P2a the dev command).
  - **`SystemBody` is the one carrier.** `update_bodies` applies an override after the orbit solve: `pos`, `orient`,
    `radius_m`, `shape`, and two new fields: `gone: bool`, and the catalog's own radius and shape (kept so that taking
    the override away restores the body, and so `scale() = radius_m / the catalog radius`). A body's moons keep
    following its orbit, not its override (the spec's D2).
  - **Readers.** Everything that draws or lights a body goes on reading `SystemBody`, plus two things: `gone` (draw
    nothing, cast no light and no shadow, no marker, no label) and, for what was built once from the catalog radius
    (the ground, the sea, the clouds, the sky shell, cities and trees), `scale()`: the planet scales as a whole about
    its centre, mountains included, with true depth against everything else in the scene. A gone star stops lighting
    its system; a star's `StarLight` replaces its catalog luminosity and temperature in the lighting and in its
    sprite and sphere. Rings do not scale; they go with a gone planet.
  - **Gravity** on ships, the hero and the player on foot takes mass and position from the override. If the body the
    player stands on goes, they are put in free flight where they were (`Sandbox::free_flight`).
  - **With the resource empty nothing changes:** the same pictures bit for bit (`.optimize/bench/pixel_scenes.sh`),
    one `is_empty` test a system, no per-body lookups, no material written.
  - **When overrides end by themselves:** when the active star system changes to another one, and when the
    catalog's `edits()` count changes (a record changed in place). NOT on `revision()`: that changes at start-up and
    whenever stars stream in as the camera moves, and a record's index never moves, so an override still names the
    same body (found by the fix task, 2026-12-05). Collisions (B3) end by the same rule.
  - **The player on foot** is carried when the body under him changes size or place: each frame the sandbox compares
    the planet's drawn size and shape with the one its world stands on and, when they differ, moves the frame's
    anchor to its own place on the resized planet and scales the player, the props and the ground field about it,
    each keeping its height over the ground (`sandbox/world.rs`).
  - **Not following an override yet** (listed in `throw/CLAUDE.md`; picked up in P6): the hero walking on a planet
    that changes size, the Skate 3 mod during a change, the Sidewinder (gone stars, catalog masses), waypoints.
  - **The test hook, which stays:** the `throw` dev command. `camera.rs` hands the rest of the line to
    `throw::dev_command(world, arg)` as it does for `hero`; `throw/dev.rs` holds the arms. P2a's arms:
    `throw override NAME scale S`, `throw override NAME offset X Y Z` (km, added to the orbit's place each frame),
    `throw override NAME gone`, `throw override NAME star LUM_SUNS TEMP_K`, `throw override off`.
- **B3 The bridge (P2b): collisions that run and ride their target.**
  - **Files, one job each** (`crates/se_engine/src/throw/`): `worlds.rs` (the resource `ThrowWorlds`: up to four
    `Collision`s, starting one, adding a thrown body, ending one), `bridge.rs` (the system that steps every world
    each frame and writes what the rest of the game reads), `frames.rs` (the pure conversions between a world's
    numbers and SE's: places, turns, spins; tested without Bevy), `draw.rs` (the stand-in drawing), `dev.rs` (the
    `throw` command's arms), `tune.rs` (every number that is ours and not US's, each with its reason).
  - **`Collision`** = the target's `ObjectRef`, its `UsWorld`, which world body stands for which catalog body
    (the target; later the suns), the list of what was thrown (id and kind), the `Quirks` it was started with, and
    how far its clock lags the game's.
  - **The anchor.** A world's coordinates are f64 metres from its target's place on its catalog orbit this frame,
    `Ephemeris::position(target, jd)` (the bridge runs before `update_bodies`, so it asks the ephemeris itself). The
    target starts at (0, 0, 0) with zero velocity; a thrown body's velocity is relative to the target. The anchor is
    a freely falling frame, so leaving the star out is right to first order.
  - **No mirror flip.** The core's numbers are used as right-handed, in SE's universe axes: `SE = anchor + world`.
    US's maths (cross products, quaternion products) is the same arithmetic in either handedness, so a world fed
    SE's vectors is self-consistent; Unity's left-handedness only matters for US's meshes and textures, which is
    the look's business (P8). (This replaces the spec's assumed flip.) What must be checked instead: US takes a
    body's pole to be its own +Y. If SE's body frame differs, `frames.rs` holds the one fixed turn between them,
    proved by a test with a spinning, tilted body: after N frames the world's orientation equals the catalog's for
    the same instant.
  - **A frame.** In `PostUpdate`, `UniverseSet::Simulate`, after `SystemSteps::Select` and before
    `SystemSteps::Bodies`: for each collision, `step_frame` with Bevy's frame time (f32), the same as smooth time,
    `SimTime.rate` as the speed (0 when paused or when time runs backwards: the worlds freeze), the real-time
    substep budget with a clock that runs N times fast for N running worlds (each takes its share), the frame rate,
    the tick count. In a test run's fixed-frame timing the budget is `Unbudgeted`, so runs repeat. Then: each world
    body that stands for a catalog body writes its `BodyOverride` (place = anchor + metres, turn, radius, mass,
    `gone` when it died); every other body goes into the list `ThrownBodies` (place as `UPos`, radius, turn,
    temperature, kind, the collision it belongs to), rebuilt each frame, which is all the drawing reads. The core's
    `report` of the frame is kept on the collision for the sound and the effects of later phases.
  - **Corrections after the bridge's review (2026-12-05), which replace what is said above where they differ:**
    - *A world follows the game clock.* The bridge keeps, per collision, the game time that has passed since it
      started and the world's own `ElapsedTime`, and each frame asks the world for the difference (through the
      speed it passes), so frames a world loses (US's two tiny first frames, the frame a new speed arrives late, a
      throw made while paused, a long frame) are made up at once and never pile up. A world lags only while its
      substep budget cannot cover what is asked; that lag, the true one, is what `throw state` and the panel show.
      Without this the target's turn drifts out of step with the catalog (seen: 20° after one throw at 100,000x,
      42° after three pauses).
    - *The main body stays on its orbit.* What is drawn is `anchor + (a body's world place − the main body's world
      place)`: the collision is shown in the frame that moves with its main body (the target; after a takeover,
      whatever swallowed it, continuing from where it was drawn so nothing jumps). The world itself stays inertial.
      So a hit planet never wanders from its orbit, its moons and its orbit line (the spec's D2), however long the
      collision runs.
    - *What is removed* (ours, in `tune.rs`): a thrown body or a fragment that is unbound from the main body,
      MOVING AWAY from it, and more than 1,000 of its radii away. A collision with nothing thrown left, no fragments
      and a target nothing ever touched ends by itself and frees its slot.
    - *Refusals.* A throw whose start (3 of its radii ahead of the camera) would touch the target, lie inside it or
      beyond it is refused with how far to back away. `throw place` and every speed are range-checked (finite; a
      speed at most that of light; a place within 1e13 m).
    - *A safety net.* If any body of a world turns non-finite, that collision is ended and its target restored,
      with one line in the log saying so and the command sequence's last throw; the game never draws NaN.
    - *Gas stand-ins* are dots of at most 4 px until P8 draws real puffs (as opaque spheres at their true size they
      cover the screen).
    - A collision's override wins over a dev override on the same body.
  - **Starting a collision**: the target is made with `usim::create::from_mass_and_radius` from the catalog's mass,
    radius, name, spin and turn at that instant; a thrown rock with `create::rock(.., keep_radius: true)`. A thrown
    body joins through `add_body` (US's own first frames). A thrown body that is unbound and more than 1,000 target
    radii away is removed. Everything ends when the active system changes to another one or the catalog's `edits()`
    count changes (the rule of B2).
  - **Stand-in drawing** (replaced in P8): one sphere mesh and two materials for everything (lit grey for thrown
    bodies, unlit orange for fragments), drawn from a fixed pool of entities made once; nothing is made per body.
  - **Dev commands** (the spec's table): `throw rock|iron|ice DIAM_KM SPEED_KMS [TARGET [LAT LON]]`, `throw place
    KIND SIZE X Y Z VX VY VZ [TARGET]`, `throw reset [TARGET]`, `throw state`, `throw trace FILE`, `throw quirks
    us|game`. The camera is the launch point for `throw rock`: 3 radii of the thrown body ahead of it, on the line
    to the target.
