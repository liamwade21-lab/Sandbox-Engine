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
| `usim::materials` | the table, buckets, phases, the hydrostatic radius, easing (step 6), and US's `CompositionSystem`, which runs two jobs that live in `usim::atmosphere` | `ids`, glam, `world`; `atmosphere`'s two jobs |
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
- **A quirk the port itself finds** (US really does it, and FR never looked at it) gets a switch only with the
  orchestrator's yes. It is named `p<N>_<what it is>`, the comment at its place names the spec section or the
  decompiled function that proves US does it, both branches get a test, and its row goes into the spec's "Bugs"
  table. A slip of the port's own is not a quirk: it is simply repaired.
- **Tests.** Each worked example of port guide §4 is a unit test beside the code it checks, with the digits the guide
  or its oracle file prints (relative 1e-6 on printed digits; bit for bit where the oracle gives all 17). A test that
  takes over about 10 s in a debug build is `#[ignore]`d with the reason and run with
  `cargo test -p se_core --release usim -- --include-ignored`.
- **No panics on bad numbers** inside a step: a NaN is either US's kept behaviour or its switch's fix. Bad input at
  the public edge is an `Err`. No `unsafe`.
- **A step always returns.** Where US itself would never return (a spawning loop fed a negative or NaN mass spins
  for ever), the port leaves the loop at the first pass that cannot make progress, with a comment naming US's
  file and line. This is the one kind of US behaviour repaired without a switch: nobody can want the hang.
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
- **B5 The surface map (P5): US's surface grid, CPU side in the core, kernels in the game.**
  - **What it is.** In US every body that is not a star, a black hole or a fragment has a tile in a shared atlas
    of float textures (an equirectangular map: sea-level temperature, elevation, displacement, a crater mark; four
    material maps; flows; SI §3). About 35 compute kernels heat it, dig craters, move and melt material; reductions
    are read back and give the body its surface temperature, sea level and material sums. It runs once a frame at
    the end of the frame (SI §4, STF §4), the kernels in the order the CPU systems ran.
  - **Split.** `se_core::usim::surface` is everything US does on the CPU, 1:1: the `Surface` component,
    eligibility, the atlas layout and index pool, every system of the four surface groups in US's order, the GPU
    records byte for byte (`GPUImpact` 68 B, `GPUHeat` 32 B, `GPUMaterialTransfer` 144 B, `GPUVolumeChange` 24 B,
    `PerObjectData` 212 B, `MaterialParams` 88 B, `GPURamPressure` 40 B), and what US does with each readback.
    It never touches a GPU. `se_engine::throw::surface` owns the textures, the kernels and the readbacks.
  - **The contract between them.** Each frame, inside `step_frame`, the core's surface systems append to a list of
    GPU jobs (`SurfaceFrame`: for each job the kernel, its constants, its record bytes, the tiles it covers, and
    readback requests with an id), in US's playback order. After the step the game takes the list
    (`UsWorld::take_surface_frame`) and runs it on that collision's atlas; when a readback's data arrives (a frame
    or more later) the game hands it back (`UsWorld::give_surface_readback(id, data)`) before a later step, and the
    core resolves it with the factors it noted at request time, as US does (one request of each kind in flight; a
    stale one dropped by epoch). Until its first readback a body keeps its seeded temperature. A world whose jobs
    nobody runs (the core's own tests, or a machine that cannot make the atlas) behaves as US does for a gridless
    body: the single-point temperature path.
  - **One atlas a collision, not one for all.** Each `UsWorld` is a US scene with its own atlas (its own grid
    size, index pool and re-layout, exactly as US), so the kernels and the tile maths stay 1:1. The game makes a
    collision's textures when the collision starts and keeps them in a pool of four sets that are reused, never
    freed: about a dozen textures a set, a fixed handful of GPU objects. Size: US's own rule by video memory for
    the first set (2048 x 4096 on a big card: about 1.3 GB), one step smaller for the others; if a set cannot be
    made, that collision runs without a surface and the panel says so. One set of kernel pipelines serves all.
  - **The kernels** are WESL files in `assets/shaders/usim/`, ported from the decompile's naga translations
    (`shaders/compute/<Shader>/<kernel>__v0.wgsl`; `HeatArea` and `Laser` from their `.asm`), with the binding
    layouts named from each `meta.json` and fxc's `atan` / `acos` polynomials kept. The fixes that live in kernels
    (T2.2, T2.3, T2.7a, T2.7b, T2.9) are bits of one `quirks` word in the kernels' shared constants, `0` being US.
    Where D3D saturates a NaN and Vulkan does not, the guard is written out and marked. Read-write float storage
    is checked on the adapter first; where it is missing the kernel ping-pongs through `tempSurface`.
  - **Tests.** The core's side: unit tests of every record's bytes and of the CPU systems against SI §8 and STF §8.
    The kernels: `#[ignore]`d tests in `se_engine` that make a real GPU device (as the Sidewinder's
    `ui_shipped_movies_load` does), run a kernel on a tiny atlas and compare with the worked values and the
    decompile's f32 emulations (`tools/v10_impactarea.py`, `tools/v11_*.py`); the same checks behind the dev command
    `throw selftest`. Each Rust record and its WESL twin get the two-file test.
  - **Corrections after P5b's review (2026-12-06), which replace what is said above where they differ:**
    - *On by default once P5c is done;* `SE_THROW_SURFACE=0` switches it off. The adapter is asked first whether
      it can read and write `rgba32float` storage textures; only then are the kernels' layouts and pipelines made
      (when the game starts, so the first throw has no hitch). Switched off, or on an adapter that cannot:
      nothing of the surface module is made at all, every collision runs without a grid, and the panel says why.
      The `tempSurface` ping-pong fallback is dropped (it cannot serve the four-map kernels).
    - *A set of textures is made before its world.* NOT inside a wgpu error scope (tried, removed 2026-12-06:
      wgpu keeps one scope stack per thread for a device, Bevy's pipeline cache pushes its own scopes while it
      compiles in the background, the two interleaved and the game panicked in 3 of 12 runs). What guards a set
      is the adapter check and a size taken from the card's real video memory by US's own rule. If the map is off
      or the adapter cannot do it, the world is made with `surface_grid` off and the panel says so. The game never
      leaves a world with the grid on whose jobs nobody runs (as built, such a world's surface temperatures stay
      frozen at their seed; it does NOT fall back by itself).
    - *The size* is ours (wgpu cannot tell the video memory): US's size for an 8 GB card on a discrete adapter,
      US's smallest on anything else, and a setting to choose (`tune.rs` holds the rule).
    - *A job that cannot run* (a missing binding: a programming error) ends that collision as the NaN safety net
      does: target restored, one line in the log. Textures are swapped only after the job that wrote them ran.
  - **As built by P5c (ab329c1, ee3521e; reviewed):** all 35 kernels; the map on by default (`SE_THROW_SURFACE=0`
    or the key `ThrowSurfaceGrid` in `settings.cfg` switch it off; `SE_THROW_SURFACE_RES` sets a size); the first
    set's size is US's own rule on the card's real video memory (`graphics::video_memory_mb()` into the core's
    `determine_best_atlas_size`); `SurfaceAtlases::maps(target)` hands out the textures and
    `SurfaceGpu::draw_surface_maps(true)` switches the render-only kernels on. Open, for P10's speed pass: the
    map's GPU time is 2 to 4 ms before contact, 9 ms around an impact, 3.3 ms after (no saving keeps every result;
    one atlas size smaller is about 4 times cheaper at half US's resolution), and the frame in which the seed
    lands takes about 20 ms more (6.5 ms of it in the core's `seed_surface`: being cut). Decided: a seeded Earth's
    water is what SE's relief holds (6.8 % under the composition's; US's rule, left alone); its 2 K cool start and
    25 m low sea are US's own behaviour and get the port's switches P2 and P3; a body without SE's relief (a
    thrown rock, a target whose ground is not loaded) is seeded from US's own height maps, which the core gives a
    made body (`Body::height_maps`, filled by `create::initialize_appearance` from the collision's one creation
    random stream) and the game binds from the 16 shipped maps. The 13 named maps of US's Solar System bodies
    (`earth_height` and the rest) are not shipped: such a body thrown at from afar binds grey and keeps a flat
    tile, with a line in the log (decided 2026-12-06; shipping them is a possible later step).
  - **Tasks.** P5a: the core's side. P5b: the game's atlas, the executor, the readbacks and the kernels a crater
    needs (clear, elevation seeding, starting and surface temperature, impact area and influence, ejecta heat, the
    reductions), with the tile seeded from SE's own terrain and sea level so that starting a collision changes
    nothing visible. P5c: the rest (material transfer and tracking, flows, phases, sea level, ram pressure).
- **B6 Explosions (P4b; port guide step 17).** `usim::explosion` (a folder once it passes 800 lines): expl §5.1 to
  §5.9, §5.11 and §5.12, one function for each live US system, called from `frame` at its place in
  `data/t01/order.txt`. Its components are declared in the module. An explosion is started the way US's own tool
  starts one (the same component or command, through `UsWorld::edit` with a `BodyEdit` arm named after US's),
  because P7b's supernovae come in through the same door; the game gets no button for it (the spec's non-goals).
  What a frame's explosions did goes into `report`. The tier-3 parts (drag heating therm §5.4, nova flux therm
  §5.9) wait for P7 behind a marked hook.
  - As built (c8bcfe8): `BodyEdit::SetBodyToExplode { explode_after_seconds: f64, explosion_velocity: f64 }` (US's
    `BodyTools.SetBodyToExplode`; a velocity of −1 is US's default, `explosion::explode_tool_velocity`). Also from
    the same task: `surface::determine_best_atlas_size(video_memory_bytes: u64) -> i32`,
    `surface::ATLAS_RESOLUTIONS`, `UsWorld::set_surface_resolution(resolution: i32) -> Result<(), UsimError>`
    (any power of two from 16 to 2048 once P7a's first repair is in), and the port's first own switch,
    `Quirks::p1_sea_level_readback_zero_kelvin`. `world.rs` is now `world/mod.rs` and `world/edit.rs`.
- **B7 The look, second part (P8c): thrown rocks, and the fragment look's review.**
  - *Thrown bodies* that are not stars or black holes are drawn as US draws a rock (port guide §9.2 row 8;
    `rendering-surface.md`): US's lumpy mesh when small and a sphere when big, by US's own size rule, coloured by the
    outer solid material over two of US's 16 height maps. `throw/draw.rs` stops being a stand-in and becomes this
    (a folder `draw/` with `gpu.rs` if it grows, as `fragments/` is); the shader is `assets/shaders/usim/rock.wesl`.
    One instanced draw from one pooled buffer, true depth against the scene, lit by the system's stars as fragments
    are. Heat glow from a body's own surface tile is P6's (the atlas is not drawn from yet): leave one marked hook.
  - *Gas is drawn at half resolution* into one pooled target (made once, remade only when the window's size
    changes), then laid over the scene with `LoadOp::Load`, depth-tested against the scene's depth. This is ours
    (US draws it at full size): US's puffs cover the whole screen from inside the cloud, and at 3440x1440 that
    cost 9 ms. The look from outside the cloud must not change.
  - *Glow.* The emission scale that stood in for US's bloom threshold goes: gas uses US's emission as it is
    (factor 1); solids add extra light only above US's bloom threshold (linear 0.6038, port guide §9.4), so a cool
    rock does not glow and a hot one keeps its hotter-cracks detail up close. The numbers live in `tune.rs`.
  - Nothing is made per frame: the gas pass's bind groups and views are kept. The pipelines are queued when the
    game starts, which is what keeps the first throw free of a compile hitch; `WARM_ORDER` holds only the ground's
    material variants and stays as it is (decided 2026-12-06).
  - As built: a small body is lumpy whether or not it has a surface tile (US: only with one). Puffs behind the
    volumetric clouds show through them, because those clouds write no depth.
- **B8 Tier 3 (P7): light, air, stars and black holes.**
  - *Core modules, one job each:* `usim::radiation` (star light, radiation pressure, stellar flux: therm §5.2, §5.8,
    stars §5.8), `usim::atmosphere` (an atmosphere from the composition, drag, ablation, mass loss: therm §5.10 to
    §5.13), `usim::stars` (the lookup tables, evolution, stellar collisions, death, the supernova: stars §5.1 to
    §5.6), `usim::blackhole` (stars §5.7). Volatilization (frag §5.9, §5.10) goes where fragments are spawned,
    `usim::fragment`; explosion drag heating (therm §5.4) and nova flux (therm §5.9) go into `usim::thermal` at the
    hooks P4b left. The same rules as every system module: components declared in the module, one function a live
    US system, called only from `frame` in `order.txt`'s order.
  - *The star tables* (`data/t12/*.csv`) become a tool-written Rust file, `stars/table.rs`, by an ignored tool test
    `gen_usim_stars` that copies numbers as text (as `materials/table.rs` is made). The core reads no file.
  - *Light-only suns.* `usim::create::light_only_sun(mass_kg, radius_m, luminosity_w, temperature_k, position)`
    makes a body with exactly the set the spec's "Suns that only shine" lists, and `BodyEdit` gets an arm that
    writes such a body's place. The bridge adds one for each star of the active system when a collision starts and
    after every reset, and writes its place (relative to the anchor) after each step, at the frame's end time. A
    star that is a collision's own target is a full body in its own world, and other worlds take its light from
    its `BodyOverride.star`.
  - *Two tasks in the core.* P7a: radiation, atmospheres with their mass loss, volatilization (it feeds on that
    mass loss), `Albedo` on made bodies, the light-only sun; the recorded scenes R3d, R4c and R6b are replayed
    again. P7b: stars, black holes, the supernova, drag heating, nova flux; the recorded scene R8 and the
    self-tests they unlock join the acceptance.
  - As built by P7a (13caf05): `create::light_only_sun(mass_kg: f64, radius_m: f64, luminosity_w: f64,
    temperature_k: f64, position: DVec3) -> Result<Body, UsimError>` (the mass must be above
    `create::STAR_MASS_LINE`) and `BodyEdit::LightOnlySunPosition(DVec3)` (applied at once; an `Err` on any other
    body). Every made body gets an atmosphere and a magnetic field; albedo, air and field come from US's own table
    by name in `from_mass_and_radius`, else from US's creation path. `_MaterialColors` is filled.
  - *A world without the surface map* (decided 2026-12-06): without a tile a hit planet reads about 100,000 K,
    and US's atmospheric mass loss would then blow it away. `Settings::trust_untiled_surface_temperature`
    (default `false`) keeps a body that should have a tile but has none out of atmospheric mass loss and
    volatilization. Only the acceptance's "fed" replays set it. It is the port's own rule, not a quirk: US has
    no such body.
  - As built by P7b (6bf82e7), in `usim::create`: `create_star(mass_kg: f64, age_draw: f64)`,
    `database_to_star(name: &str, mass_kg: f64, radius_m: f64, age_s: Option<f64>, luminosity_w: Option<f64>,
    temperature_k: Option<f64>, spin: Option<Spin>)` (a star with no age is fitted from its temperature, then its
    radius, then its light, as US does: Sirius A comes out at 20.4 Sun lights and Vega at 24.5, which is what US
    itself gives), `create_white_dwarf(mass_kg: f64, age_s: f64)`, `create_neutron_star(mass_kg: f64,
    age_s: f64, day_length_hours: f64)`, `database_to_black_hole(mass_kg: f64)`, each
    `-> Result<Body, UsimError>`. `StarKind::of(&Body) -> Option<StarKind>`; a star's light is
    `body.luminosity`, its temperature `body.temperature.surface`. The frame's report:
    `ReportEvent::Supernova { id, kind, shell, position, velocity, progenitor_radius, total_cloud_mass }`,
    `ReportEvent::SupernovaLight { shell, luminosity }` each frame, `ShellDissipated { shell }` at its end.
    `BodyEdit::LightOnlySunLight { luminosity_w, temperature_k }`. US's 20 to 60 nova blobs are visual particles
    of US's own, not bodies: the core does not spawn them (the game draws them from the report). `create_star` accepts 0.08 up to,
    not including, 11 solar masses and is an `Err` beyond (US's own path turns a heavier star into one of about
    11.4 that dies at once; the spec's "Making bodies"). The switches `p2_seed_temperature_lapse` and
    `p3_seeded_sea_level_kept` exist. Core leftovers for the last core task (from P7c's review, de3e702): the R8
    scene has no contact at all, so its rows should be held to the before-contact limits (1e-6 m), and its N4
    test proves nothing (N4 is never reached there); the age-fit test can pin US's digits.
  - As built by P10-core (cbcd542): `Quirks::game()` is the spec's bug table: every switch on but the
    boiling-point half of T2.7 (T3.6 on too, corrected after that commit); a test spells it out. The surface
    contract's `quirks` word carries its bits from the world's `Quirks`. `acceptance/game.rs` and
    `quirks/scenes.rs` hold the scenes run under the game's set; `acceptance/cost.rs` is the ignored test that
    prints a step's cost (R3b: 1.87 ms mean, 68 % of it Earth's 100-layer radius model rebuilt each frame). From
    US's own code: two stars that overlap enough are both triggered (`StellarCollisionSystem.cs:441-483`) and,
    under 8 solar masses, deleted as Type Ia (`StellarDeathSystem.cs:345-349`); a star's surface temperature
    follows an impact's heat (`TemperatureSystem.cs:501-517`, `:1587-1593`) until the star rule pulls it back
    (`:1594-1598`). Both kept.
  - *Found by P7a-game's review (2026-12-06), for P7b-game:* a planet that US's table of known bodies does not
    hold gets no magnetic field, and US's stellar-wind loss then makes it shed tiny gas puffs for ever (2 a frame
    for Kepler-16 b, 500 a second for a hot Jupiter): US's own behaviour, kept. But the game's rule that ends an
    untouched collision must not count those puffs (the core has to mark them), and they must not use up the
    fragment budget a real impact needs. `system_suns` must leave out black holes and rogue planets' centres as
    the game's own lighting does (`climate.rs:2105`). A sun's light must follow its star's `BodyOverride.star`
    each frame through `BodyEdit::LightOnlySunLight`. `worlds.rs` is over 800 lines.
  - *The game's side, after each:* P7a-game: the suns in the bridge (`worlds.rs`, `bridge.rs`), catalog albedo and
    atmosphere into the made target. P7b-game: the panel's star row and making thrown stars (`panel.rs`,
    `launch.rs`), a star target's `StarLight` written each frame, thrown stars drawn with SE's own star sphere,
    sprite and light (`throw/stars.rs`). The rest of their look (the lens, nova blobs, the ring, glow marks) is P8d.
  - **P8d-A, the stars' look: two tasks side by side (designed 2026-12-07).**
    - *How SE lights things (mapped 2026-12-07).* One builder, `system.rs` `update_lighting` (`:1520`), fills a
      `BodyLighting` on every body each frame from the system's star BODIES that are not `gone` (`:1532`): the
      `MAX_LIGHTS` (4) brightest by flux at the body (`star_lights`, `:1547`), then planet shine (`:1632`). The
      ground, sky, clouds, rings, ships, stations, far planet spheres and eclipses read `BodyLighting`. A second
      copy of the star list is `viltrumite/light.rs` `free_light` (`:223`: the hero, the sandbox's props, the free
      camera). `star_light` (`system.rs:1512`) already honours `BodyOverride.star`. A light's strength on screen
      is relative to the brightest (`(F/max)^0.35`, `:356`).
    - *The interface: `LooseLights`* (in `throw/body_override.rs`, beside the overrides; SE's lighting reads it
      as it reads `BodyOverrides`). A light that is not one of the system's bodies:
      ```rust
      pub struct LooseLight {
          pub pos: UPos,              // where it is, as BodyOverride::pos
          pub radius_m: f64,
          pub light: StarLight,       // luminosity_w, temperature_k: what `star_light` gives for a star
          pub full: bool,             // true: a sun like any other (a thrown star, a supernova)
          pub on: Option<ObjectRef>,  // the system body it sits on, which it does not light
      }
      pub enum LooseSource { ThrownStars, HotBodies, Novas }
      impl LooseLights {            // a Resource; each writer replaces its own list every frame
          pub fn set(&mut self, who: LooseSource, lights: impl IntoIterator<Item = LooseLight>);
          pub fn iter(&self) -> impl Iterator<Item = &LooseLight>;
      }
      ```
      `update_lighting` and `free_light` take their suns from ONE shared function (the system's star bodies plus
      the loose lights), so the two copies cannot drift. With no loose light every `BodyLighting` is what it was,
      bit for bit. A `full` light is a sun like any other: it can be the main light and the reference. A light
      that is not `full` (a hot body) is never the reference and never brighter on screen than the main sun, so a
      glowing rock cannot dim the daylight. A loose light casts no eclipse shadow unless `eclipse.rs` can take a
      place and a radius in a few lines (the builder says which).
    - *Who is a light.* Thrown stars (`ThrownStars` with their `ThrownBodies` entry): `full`. A supernova's light
      (`ReportEvent::SupernovaLight`, until `ShellDissipated`): `full`. Hot bodies (the spec's row 10): US's own
      rule says WHO (hotter than about 676 K) and gives the COLOUR; the STRENGTH is the body's real output on
      SE's scale, `(R / R_sun)^2 x` the same visible Planck ratio against the Sun that the ground's glow uses,
      because SE's lighting works in real flux and US's light strengths are Unity units with no meaning here. A
      hot thrown rock is a loose light; a hot target is one with `on` set to itself, so it lights its moons and
      not itself. At most the 8 strongest hot bodies a frame are published.
    - *P8d-A1, lights and the stars review's repairs.* Owns the lighting part of `system.rs`,
      `viltrumite/light.rs`, `eclipse.rs`, `throw/body_override.rs`, `throw/stars.rs`, `throw/worlds/*`,
      `throw/panel.rs`, `launch.rs`, `click.rs`. Builds `LooseLights`, the shared sun function, thrown stars and
      hot bodies as lights; the repairs of `.optimize/scratch/throw_briefs/review_p7bg_stars.txt` items 1 to 4 and
      6; and the first throw's 48 ms frame (the target's body made ahead, on a task, when a body becomes the hover
      target).
    - *P8d-A2, the drawn things.* Owns `throw/draw.rs`, `throw/draw/*`, `throw/fragments.rs`, the `usim/*.wesl`
      shaders but the surface's, and new files `throw/nova.rs`, `throw/marks.rs`, `throw/lens.rs`. Builds the
      supernova (20 to 60 glowing blobs flying out, from `ReportEvent::Supernova`; its light published through
      `LooseLights::set(LooseSource::Novas, ..)` and ended with the nova: T-fix, US leaves it on), the shockwave
      ring on a hit star, white dwarf or neutron star, US's black-hole lens in place of the black ball (SE has
      `blackhole_lens.wesl`), the glow marks, and fragments at 3,000 K no longer a flat cream. Every new thing is
      pooled: one buffer a kind, made once; no pipeline compiled at a throw.
    - A2 ran first, so A2 added `LooseLights` (the signature above, with its test); until A1's readers exist
      a published light has no effect.
    - *As built by P8d-A2 (706c3b3; not reviewed yet):* `throw/nova.rs` (60 blobs a nova, US's High, moved in
      closed form, drawn with US's `Cube` and nova-particle maths; the light published `full` at the star's place
      and ended at `ShellDissipated`: `tune::NOVA_LIGHT_ENDS`), `throw/marks.rs` (the rings and the glow marks),
      `throw/lens.rs` with `usim/lens.wesl` (US's screen-space lens after the upscale and SE's own lens, before
      bloom, through the post-process copy; holes farthest first, at least 2 px), all three drawn or fed by
      `throw/draw/effects.rs` with `usim/effects.wesl`: ONE pass after the clouds, before the upscale and bloom,
      depth tested in the shader, one pooled buffer a kind (`tune::RING_POOL`, `MARK_POOL`, `NOVA_POOL` x 60),
      pipelines queued at start. Hot fragments were a flat cream because the tone mapper clipped them: they go
      through `knee_glow` (`usim/blackbody.wesl`), the same knee as the ground's glow. Dev: `throw effects`.
      Cost at 3440x1440: 0.77 ms inside a nova's cloud, the lens 0.05 ms. Two Suns meeting give two novas whose
      shells go after 27 and 29 days. The ring was seen only on the Sun (faint against SE's bright disc); white
      dwarfs and neutron stars by unit test.
    - *The lens's three slips (decided 2026-12-07, each a `tune.rs` switch, on in the game as the gas's sorting
      is):* US's lens shows nothing of the hole once the camera is within 4 radii, ignores depth (a planet in
      front of the hole is bent and blacked too), and pulls the picture toward the screen's centre, not the
      hole. Fixed here: the hole stays black inside its radius however near the camera is, the scene nearer
      than the hole is left alone, and the pull is toward the hole. With a switch off, US's own behaviour.
    - *As built by P8d-A1 (f850c7a; not reviewed yet):* `system/suns.rs` is the ONE sun list (the system's star
      bodies that are not gone, plus `LooseLights`), read by `update_lighting` (a new `SystemSteps::Lighting`)
      and by `viltrumite/light.rs` `free_light`; a loose main light casts eclipses (`eclipse.rs`, two lines).
      `throw/lights.rs` publishes thrown stars (`full`) and hot bodies (US's `LightSystem.EmitsLight` line,
      `tune::HOT_LIGHT_K` 675.7 K; at most `HOT_LIGHTS` 8; a hot target with `on` set to itself). A hot body's
      colour is SE's blackbody at its temperature, because the interface carries a temperature; the visible
      Planck ratio existed only in the shader, so `lights.rs` has a CPU copy with a test that it uses the
      shader's constants. US lights nothing from fragments (developer-only there), so neither does this.
      Measured: a Sun-like star past Earth's night side lights the ground, sky, clouds and the hero; a red dwarf
      lights it orange at 0.64; under a 3,000 K rock the ground turns orange and the sunlit side keeps 0.9993
      of its brightness; Earth at 7,704 K after a big hit makes the Moon's facing side 6.5 times brighter; the
      novas light Earth for 27.6 and 29.3 days. Repairs of the stars review: catalog age for white dwarfs and
      neutron stars (`worlds/target.rs`), every collision gets its sun back after the Sun's reset, a spin below
      `tune::LEAST_SPIN_RAD_S` counts as none, a refused sun is removed, a preset switch resets the number.
      Dev: `throw rocktemp K|off`.
    - *Decided after P8d-A1 (2026-12-07).* Sirius B made at its catalog age reads 0.0114 Sun lights (catalog
      0.0115) but 20,759 K and 5,740 km against the catalog's 25,200 K and 3,929 km: US's white-dwarf table
      cannot give the catalog's pair. Kept as US's model gives it (what is drawn is what collides); the spec says
      so. A catalog white dwarf or neutron star with NO age still gets the thrown default, because the core's
      age fit is `pub(crate)`: opening it is on the last core task's list. The "Sirius B drawn black" a reviewer
      saw is SE's own star sphere being black for the first 300 frames of any run. Step 6 (the target's body
      made ahead) is dropped: making the body takes 0.06 ms and the whole throw 3.1 ms of a 24 ms first frame,
      so there is nothing to save there; the final speed pass looks at that frame again.
    - *P8d-A1's review, with the lens's switches (2026-12-07): passes with notes.* With no collision the lighting
      is unchanged (the same stars, order, tie-breaks and cut in both readers), nothing lags a frame, 675.7 K is
      `LightSystem.cs:460`. To repair, decided: (1) SE's own ships still build their star list from the catalog
      (`ship.rs:2231`): they read the shared list like everyone else. (2) A hot body with NO full sun: the rule
      is one, in `system/suns.rs`, for both readers: it lights (the spec says neighbours are lit), measured
      against the reference's floor, and never shows brighter than a main sun would (its intensity capped at
      1); today `update_lighting` lights nothing there and `free_light` shows it 51 times too bright. (3) The
      lens from within 4 radii leaves a straight seam when looking sideways (rays heading away are left alone,
      the rest pulled): the pull becomes a smooth function of the angle between the ray and the hole, zero by
      90 degrees, the same at 4 radii as what the lens draws from just outside (no pop on crossing), and with
      the camera inside the hole's radius the whole view is black. Low: a stale eclipse caster after the main
      star is lost; a non-finite luminosity let through (`suns.rs:65`); a stale line in `viltrumite/CLAUDE.md`.
      *All repaired (4ef6300, 72ac0d9):* `update_ship_visuals` reads the shared list; with no full sun the
      brightest hot body leads, measured against the scale's floor and capped at 1, by one rule in
      `system/suns.rs` that `update_lighting`, `free_light` and the ships use (rings take only full suns); a
      loose light with a non-finite or negative luminosity, temperature or radius is dropped. `update_lighting`
      costs 0.39 ms a frame against 0.37 before the task (0.67 with 3 loose lights). A thrown white dwarf on the
      Earth-Moon line casts the Moon's shadow on Earth. The lens from within: the pull's measure is
      `sin(theta)` of the angle between the ray and the hole (US's impact parameter over 4R, equal at exactly
      4R), its weight `cos^16(theta)` (`lens.wesl` `angle_pull`); with `LENS_FROM_WITHIN` on, the outside
      measure is the true `(D/4R) sin(theta)` over the whole screen too (US's is shorter off the view axis,
      which left a seam at the lens's edge for a hole off to the side): accepted.
    - *P8d-A2's review (2026-12-07): passes with notes.* Every number checked against US; all three lens slips
      are US's own (compact-objects §5.1, lines 266-277). To repair (sent to the builder with the three
      switches): a small hole is not black (SE's bloom has no threshold and fills a 34 px disc: the lens goes
      after the bloom, or the disc is blacked again after it); the marks' gate on the struck body's
      `Heat.EmitsLight`. Accepted limits, in the notes: glow marks under a cloud deck are added over the clouds
      (the clouds write no depth, as for the gas puffs); one far-space factor a nova; the blobs drawn after the
      rings and marks whatever their depth. The object creep inside Jupiter's deck happens with no collision at
      all, so it is not Throw's. Not seen in the game: the ring on a white dwarf or neutron star (a rock into
      Sirius B leaves by MassLoss before any impact).
  - **P10, the final pass (f7f211a, 2026-12-07).** `package_release.sh` had left out `assets/usim`; it carries
    it now (the zip 827 to 918 MB; `PACKAGE_EXE=` packages another build for testing), and the unzipped package
    ran a throw with nothing read from outside it. The manual has its Throw section, the README one line.
    Measured on the release exe at 3440x1440 with Ultra clouds (`docs/notes/testing.md`;
    `.optimize/bench/throw_scenes.sh`): 5.8 ms a frame with no collision (Throw's 48 systems 1 to 3 µs each, no
    pass); 6.7 ms around a Moon-sized contact (the surface map 2.9 ms of GPU, 4.3 at its peak, not the 9 ms once
    feared: the atlas size stays US's rule); 12.2 ms an hour after (12.8 inside the gas); 12.5 ms with four
    collisions; the first throw one 29 ms frame (the sounds' decode 5.7, the texture set 5, the seed 4.3; no
    pipeline built). Every scene holds 60 fps; GPU objects flat from round 2. NOT met: the spec's "no more than
    3 ms added" (about 6.4 ms an hour after a hit, all main thread: the physics step up to 6.2 ms, `marks.rs`
    0.6 ms). Task speed-2 (`.optimize/scratch/throw_briefs/brief_speed2.txt`) cuts what can be cut bit for bit:
    the step's redone work, the worlds of several collisions stepped in parallel, the marks' scan, the sounds
    decoded at start-up. The texture set is NOT made early (1.6 GB of video memory).
  - **The final review, part 1: the physics, the bridge, the organisation (2026-12-07): passes with notes; one
    HIGH.** Every way a collision ends (by itself, Reset, the net, leaving the system, a takeover) leaves "no
    collision" and no loose light; bad input is refused cleanly; `throw selftest` 46 checks, 0 failed.
    - *HIGH: with the surface map on, a hit Earth ends hotter than US's.* R3b's recording: 1,595 births, the
      surface 1,727 to 1,833 K from 3,010 s on, no volatile births. The game: the births match at 4,030 s
      (1,578) and then climb for ever (3,194 at 7,050 s; 1,810 gas fragments alive) with the surface at 2,440 to
      2,500 K; the same under US's set; 1,436 births with no grid. The core's acceptance never held the real
      kernels' temperatures against a recording (it is fed the recorded readbacks, or runs with no grid). Task
      surface-heat (`.optimize/scratch/throw_briefs/brief_surface_heat.txt`). This is also most of the frame
      cost "an hour after" in P10's table.
    - *Decided, for the last repairs task (after speed-2):* (a) Verification 4: all six golden collisions are
      replayed under `Quirks::game()` against the Bugs table's bands, not only R3b. (b) Verification 5: a
      conservation test with fragments and gravity on, under both sets, asserting the honest bound (US gives no
      recoil at all and the T3.3 fix pays none below its floor, so the spec's 1e-6 is checked for what it can
      hold and corrected in the spec where it cannot). (c) The info panel shows the override's temperature and
      light for a body in a collision (`hud.rs:892`, `:930`), as the spec says. (d) A DATE JUMP IS NOT OWED: when
      the game's date is set or jumps (not the clock running at a rate), the collision's clock is re-based: the
      world does not simulate the jump, the lag is dropped, and the target's turn is re-anchored so it stays in
      step with the catalog at the new date (today 7 days jumped left it 604,314 s behind at 5 s a frame, the
      target drawn 5 to 8 degrees off). (e) The heaviest piece that takes over as main body after a target is
      destroyed can be aimed at, whatever its kind (`worlds/collision.rs:202`, `click.rs:182`). (f) Stale notes
      and dead code the review lists. Accepted: seeding the grid moves Earth's mass by 1.6e-5 before anything
      touches it (invisible at the panel's four digits); steps 14 to 16 of Verification 1 are checked only by
      `throw selftest`; 13 of US's 28 self-tests cannot run without parts that are not ported.
  - **What the two HIGHs turned out to be (task surface-heat, 329b46a; decided 2026-12-07).**
    - *Part 1's hot Earth was a faster hit, not a fault.* `throw rock 3244 10 Earth` starts at 10 km/s from
      21,510 km and so hits at 12.8 km/s: 1.63 times R3b's energy. An Earth at 2,450 K that sheds gas for ever
      is US's own: in its R3c recording Earth sits at 2,000 to 3,670 K and sheds 5 gas fragments a frame to the
      end (the shedding line is about 2,400 K and a hot Earth cools about 5 K an hour). From R3b's OWN start the
      game matches the recording: 1,726 / 1,776 / 1,811 K against 1,730 / 1,789 / 1,825 K at 3,000 / 4,000 /
      5,000 s, 1,506 births against 1,595 (1,602 under US's set). The real kernels are now held against the
      recording (`r3b_replay_with_the_grid_holds_the_surface_temperature`, `surface/selftest/us_tests.rs`:
      within 10% while heating, 3.6% on the plateau, US's own spread between its two recordings times 1.5).
      Neither the SE-terrain seed nor a kernel is at fault. `throw state` logs each target's heat inputs.
    - *The gas piling up at slow time speeds is US's own too:* its puffs are born a FRAME and die by simulated
      time and by how full the budget is (`fragment/volatilization.rs`, `particles.rs`, both US's rules), so at
      1x a molten planet gathers thousands (5,700 seen, a 20.8 ms frame). Kept; the manual says so (raise the
      time speed, or Reset).
    - *Part 2's Roche pair is a real difference at long frames: switch P4 (decided).* At 300 s frames a fragment
      that skims Earth for several frames has US's impact heat put 20,000 to 34,000 K a frame over a hemisphere
      (US's own code from those inputs; in US's recording no fragment happened to skim). A first decision, a
      switch `p4_impact_heat_bounded` (one impact gives the surface at most the energy it brings), was NOT
      built: the bound would never trigger. The worst skimmer brings 2.0e28 J and US's heat term sums to 86% of
      that over its 5 frames; lifting Earth's whole surface layer from 196 K to 5,044 K stores only 7e26 J
      (2.9e8 J/(m2 K) over the sphere), a thirtieth of one skimmer's energy. US's rule (`ImpactEventSystem.cs:
      162-165`, `:542`; `SurfaceImpactHeatSystem.cs:178`, `:192-206`): the heating power is the impact's running
      energy over min(age + frame, 2 r_s / v_avg) (about 40 s here); while a contact lasts the shock cap grows
      by shockwave speed x the frame's length each frame (2,360 km at 300 s) and the whole temperature step is
      added again each frame over that cap. So the excess is the CONTACTS: in the recording each fragment that
      hits is swallowed in one frame (its cap stays small; +5 K on Earth's mean) and fragment 168 passes up to
      1,021 km inside Earth with no contact; in the port, under its own ids, some stay in contact for 5 frames.
      OPEN, task V-core item 7: replay R4a at the RECORDED ids and compare the contacts fragment by fragment
      (a slip of the port, or chance?), then decide between leaving it and a rule for the cap.
    - *Speed-2 as built (601073e):* `UsWorld` is `Send` and the worlds of several collisions step side by side on
      Bevy's compute pool (four collisions' physics 5.3 ms to 1.8-2.9; a test steps two collisions both ways and
      compares every body every frame); the surface hook's `before_step` now runs for every world before any
      steps and `after_step` in order (to be looked at by the last check); each world still gets 1/N of the
      frame's real-time budget. The finite watch tests a body once and skips two groups that write nothing it
      reads (0.19 to 0.09 ms). `marks.rs` looks a host up once a frame, not once a mark. The sounds are decoded
      on their own thread from the first frame. Nothing else in the step can be cut bit for bit: the radius
      model (0.6 ms) is rebuilt each frame because Earth's mass changes each frame. The cost test prints every
      system's share (`acceptance/cost.rs`).
  - **The physics' open questions answered (V-core, 130ea5b; decided 2026-12-07). No slip of the port found.**
    - *The skimming fragments are chance, and US's own.* R4a replayed at the RECORDED ids under US's set meets
      Earth as the recording does (Earth's gain within 0.78% a frame; each rock fragment swallowed whole in one
      frame, at the recording's frames). The first mismatch was the test harness's (the Moon ran at 797 K on
      frames R4a does not record it; `SurfaceSource::RecordedHeld` holds its last recorded temperature). Over
      80 shedding streams a rock stayed in contact 3 frames or more in 29 runs under US's set and 26 under the
      game's (`acceptance/skim.rs`). DECIDED: kept as US's own; no rule for the cap; the spec's Verification 8
      and the manual say the scene can end with a molten Earth.
    - *The Roche break-up's start depends on the time rate by US's own rule,* the same under both sets: the
      shedding starts once the tidal bulge has built, and US caps how fast the bulge reacts at `0.5/h`
      (`DeformationSystem.cs:927`), which binds only at long frames: 1,200 s at 18,000x, 1,167 s at 10,000x,
      21,400 s at 1,000x (`acceptance/roche_rate.rs`). T2.1 does what FR promises, once the shedding has begun.
    - *A black hole thrown at Earth:* the hole's tides break Earth up long before it arrives, by whichever of
      US's rules fires first. The shape clamp gives 1,536 pieces; the shedding gives ONE "fragment" sized at
      about 30 Earths that takes every bucket, and Earth is removed for mass loss. At the game's frame lengths
      T2.1 alone makes the shedding win (`blackhole/throw.rs`). DECIDED, a repair inside T2.1 (no new switch, as
      the T3.3 recoil's floor): when one frame's shedding would take all the body has, the body goes through
      US's own total break-up instead of leaving as one fragment. Being built.
    - *A star into a star leaves a body of 7.5e27 kg:* a gas fragment of the contact before both go Type Ia;
      US leaves those too (220 under its set, 189 under the game's). Kept.
    - *All six golden collisions under the game's set* (`acceptance/game.rs`): five inside the 2% / 10% bands;
      R3c's births drop 23% by T2.1 alone, which the spec allows.
    - *Conservation* (`acceptance/conservation.rs`): mass to 1e-14; momentum changes by 25 to 43% of the starting
      momentum, by US's design (fragments are pulled but never pull back; most births give no recoil). The
      spec's Verification 5 is corrected.
    - *Self-tests:* SunMagnitude runs and passes (the test Sun had the wrong age); SupernovaTypeIa cannot (US's
      "dispenser particle" bodies, `BodyTools.cs:476-545`, are not ported).
  - **The last check, on the release exe of 896fd41 (2026-12-07): passes with notes; the feature is done.** All
    eight points pass in the game: R3b from its own start (1,506 births; 1,728 / 1,776 / 1,812 K against US's
    1,730 / 1,789 / 1,825 K); the Roche pair breaks up; a black hole breaks Earth into 1,536 pieces and grows
    (the whole-body repair inside T2.1, 146b92e: `fragment/total.rs` `break_up` called from `shedding.rs` when a
    frame's shed mass reaches the body's mass); four collisions stepping in parallel each keep their own
    crater, readbacks and sets (the surface hook is keyed by target, set and generation); the date jump, the
    info panel, the panel's lines and width, the log (39 Throw lines in a 20 s Roche run), the Sun's paced
    redraws; speed at the user's settings: 4.4 ms with no collision, 6.4 around contact, 7.0 to 8.9 an hour
    after R3b's own start, 10.5 with four collisions (12.5 before the parallel stepping). Tests: core 388, game
    909. Its notes, both about words and corrected (6984dbe): the close-orbit scene's times and odds in the
    spec and the manual were the real Moon's, not the panel's rock's (heavier and denser: the break-up starts
    after about 56,000 s at 1,000x, and Earth ended molten in 5 of 5 runs at 10,000x and 18,000x); and a
    `throw place` run in `timing frame` repeats bit for bit only with the surface grid OFF: with it on, the
    hook takes each GPU readback in whichever frame it arrives (`hook.rs` `before_step`, `inbox.take_for`), so
    two runs can part (US reads back asynchronously too; fixed frames could wait for each readback if exact
    repeats with the grid are ever needed: not built). The "far" distance with a small body as main body is
    1,000 times the first target's starting radius (896fd41). The close-orbit scene's molten Earth: the user
    decided on 2026-12-07 to leave it as it is ("Leave as is"): no switch on the impact heat's cap.
  - **The final review, part 2: the game as played (2026-12-07): FAIL on Verification 8.** Passing: the panel,
    Reset, four collisions, leaving the system, nothing visible changing at a collision's start, the package
    (only its own assets read), the manual (accurate but for its time-speed advice), Verification 6, 7, 10, 11.
    - *HIGH: the Roche pair (R4a).* The recording (18,000x): Earth stays at 281 to 284 K and gains 0.04% of its
      mass. The game: 17,000 to 30,000 K at 10,000x; 7,630 K and 3.4% of the mass LOST at 18,000x; a gold or pink
      haze where US shows brown dust round a blue Earth. The same family as part 1's HIGH (the surface with the
      grid on), and it differs with the time rate: passed to task surface-heat. Apart from it: at 1,000x the
      rock did not break up in 20,200 s, so the break-up depends on the time rate under the game's set
      (T2.1): task V-core.
    - *The speed table understated the cost:* left at 1x after one Moon-sized hit the gas puffs climb from 1,112
      to 5,700 and a frame reaches 20.8 ms (4.7 with no collision): the endless shedding again.
    - *Decided, for task V-game* (`.optimize/scratch/throw_briefs/brief_repairs_game.txt`, with part 1's (c) to
      (f)): the lag line and the surface-off line of the panel cannot be read (`.weak()`, 1.1:1): normal text;
      the log flood (every contact of every fragment: 5,934 lines in 20 s; a star's sprite "redrawn" 146 times
      in 2 s): a contact logged once a pair of real bodies, a star redrawn at most every `tune::STAR_REDRAW_S`;
      the panel keeps one width; wording (separators, "an iron ball", no programmer's words).
    - *For task V-core* (`brief_repairs_core.txt`, with part 1's (a) and (b)): the Roche break-up against the
      time rate; a black hole thrown straight at Earth swallowing it whole (1 birth) where the spec says total
      break-up; a star into a star leaving a body of 7.5e27 kg; US's self-tests SunMagnitude and SupernovaTypeIa.
    - *Kept as US's own:* a star that swallows a planet reads 87,000 to 416,000 K and is drawn blue for a
      moment (`TemperatureSystem.cs:501-517`). The supernova's pink and teal filaments are the Type Ia's; US's
      own picture SN1 is another type.
- **B9 The changed ground (P6): craters and heat drawn on the planet, and walked on.**
  - *What the surface module hands out* (as built by P5c): `SurfaceAtlases::maps(target)` gives a collision's
    `datamap` and `accumulated_phase` (RGBA32F), `normalmap` (RGBA8: xy the ground's normal, zw the water's) and
    `phase_colors` (RGBA8, three layers: solid, liquid, gas); the tile's place in them comes from
    `UsWorld::surface_atlas()`; rows start at the south pole and u = 0.5 is the body's +Z. Those textures swap
    roles from frame to frame, so nothing outside the module may bind them.
  - *The draw maps: the one thing the ground reads.* Each texture set of the pool gets, made with it and counted in
    it, a fixed group of "draw maps" that never swap: what the ground's shader needs of the tile now (displacement,
    temperature, the crater mark, the phase colours, the normals), and a copy of the same taken when seeding
    finished ("the start"). The surface module fills them after its frame's jobs, only for a target whose ground
    is being drawn; this is presentation, so it may lag the physics by a frame or two and may be skipped on frames
    when nothing changed. A resource of the module, `SurfaceDraw`, tells the ground for each target `ObjectRef`:
    the draw maps, the tile's rectangle, the elevation range in metres, and the body's turn that maps a tile's
    u, v to the planet's own longitude and latitude. The ground's material is written when a collision starts and
    when it ends, never per frame (the project's rule on Bevy material assets).
  - *The ground's shader* (`planet.wesl`, material in `terrain.rs`): the vertex stage moves a vertex along its
    normal by the tile's displacement in metres, smoothly filtered; the pixel stage takes its normal from the
    map's slope and lays US's look over SE's ground (port guide §9.2 row 5; `rendering-surface.md`): phase
    colours (lava, water, ice, snow), heat glow, crater shading, each weighted by how far the tile is from its
    start, so ground the collision has not touched is the same picture as before, bit for bit where the weight is
    zero. No `discard`. The same displacement goes into `terrain::node_vertices` and `scatter.wesl`'s
    `drawn_vertex` together (the top `CLAUDE.md`'s "things that change together"). No new pipeline may be compiled
    at the first throw: either the maps are always bound (1x1 dummies and a zero weight for every other planet) or
    the variant is warmed where the ground's are; the builder picks by measuring, and with no collision the frame
    costs the same as today.
  - *Gas giants:* heat is drawn on their cloud deck, displacement is not.
  - *Walking* (P6b): the surface module keeps a CPU copy of each target's displacement, temperature and mark (one
    readback in flight, stale ones dropped by generation, asked for only while the tile changes), and
    `Terrain::surface_height` adds the displacement, so the player, props, the hero and the sandbox's ground physics
    stand on the changed ground; the ground near the player is rebuilt when the copy changes under them. The
    scatter leaves out trees and buildings where US's own tests say they are gone (temperature, pressure, liquid:
    row 5), and city lights fade by the same tests. Read `scatter/CLAUDE.md` first.
  - *As built by P6a (c00ca97; not reviewed yet):* `throw/surface/draw.rs`, `draw_gpu.rs`, `mapping.rs` and
    `usim/surface/draw_maps.wesl`. Three draw maps a set (72 MB on the largest): `state` (half float: the dent in
    METRES, because a merge rescales the elevation range while the material is written only at start and end, and
    US's glow; one extra row holds each pole's mean so a pole's vertices agree), `look` (8-bit, three layers:
    liquid, the weight, ice and snow), `start` (full float, never bound by the ground). US's per-pixel maths is
    done per texel. Every other planet binds 1x1 stand-ins, so no pipeline is compiled at a throw. The pass costs
    0.05 to 0.08 ms. Dev: `throw surface glow off`. Left for P6b: trees and buildings on dented ground (the maps
    must be bound in `scatter.rs`), the camera and `surface_height` (they ignore the dent: marked `P6b:`); the
    CPU copy attaches at `DrawOrder`. Left open: gas giants' volumetric decks (the heat shows only through
    `planet.wesl`'s flat bands), a resized planet untested, and the glow's look (a flat pink disc from orbit that
    outshines sunlit ground for weeks: for P8d).
  - *As built by P6b (227b00c; not reviewed yet):* `throw/surface/walk.rs` is the CPU copy: a 64x64-texel
    window of the draw maps under the camera (not the whole tile), read after each fill or when the camera nears
    its edge; `usim/surface/dent.wesl` is the dent's shader code, shared by `planet.wesl` and `scatter.wesl`,
    and `walk.rs` is its CPU twin (they agree to 2 mm). `Terrain::ground_sample`, `surface_sample`,
    `surface_height` and `ground_height` add the dent, so everything that asks them stands on the dented ground
    (`ship::ground_on`: the sandbox, the hero, the Sidewinder, ships; the camera's floor; Land; the scatter);
    `Terrain::sea_at` says whether SE's sea is drawn at a point; `terrain::node_vertices` stays undented and the
    shaders add the dent. A target's nodes and skirts have culling boxes padded by the tile's largest dent.
    Where the ground changed, the tile's liquid decides whether SE's sea shows.
  - *Open after P6b, each with its home:* (P6c) `viltrumite/ground.rs:73` `footing` must ask `sea_at`.
    (P8d, the look) crater floors are lumpy because the crater channel itself is (later small hits wipe out most
    of a deep crater in `ImpactArea`'s blend: look again once the game's fix set is on, T2.6 may be it);
    vegetation and settlements read 0 wherever a collision touched, even back at 290 K (the tile's gas pressure
    fails US's 0.5 to 2 bar test), so trees never return; lava counts as water for showing SE's sea; from orbit
    the glow is a flat pink disc and after a big merge the whole planet glows. (P10, speed) the first throw's
    frame takes about 48 ms: 28 ms of it making the target's body between the click and the collision's start
    (make it ahead, on a task, when a body becomes the hover target), 5 ms making the texture set.
  - *P6c's interface change (decided 2026-12-07):* `BodyOverride` gains `shape_frame: DQuat`, the turn from the
    body's own frame to the principal axes of its ellipsoid (identity for the catalog's flattening about the
    spin axis), because a tidal stretch points at the other body, not along the body's axes. `SystemBody`
    carries it and `to_drawn` / `from_drawn` compose it. A thrown body's stretch goes through the
    `ThrownBodies` record into the rock's instance transform (`rock.wesl`), truly turned. For a collision's
    TARGET the frame stays at identity for now and the bridge writes the nearest diagonal shape (the turned
    ellipsoid's lengths along the body's own axes): a truly turned planet would need the scatter's body matrix,
    `ship::ground_on` and its 25 callers, the sandbox's carry, the camera's and the hero's `shape` maths and the
    cloud decks changed together (found by P6c's builder; listed in `throw/CLAUDE.md`). Not done.
  - *As built by P8d-B (2026-12-07; not reviewed yet):* the camera is put back where it was asked to be once a
    dent's copy arrives (`keep_camera_above_ground` remembers the asked place; it stands aside if the camera
    moved or the sandbox walker is on). The CPU copy's window goes all the way round at a pole and widens with
    latitude (up to 3.7 MB a copy near a pole). The twin test has absolute bounds: 3 mm two rows or more from a
    pole, 20 cm nearer one on a 2048 tile with a turned frame (the GPU's f32 maths). The glow is US's ramp
    colour at the brightness SE's own lava uses (Planck against the star); US's own brightness filter tops out
    at 866 K, which is why every hot floor drew equally bright before. For drawing only, touched ground's dent
    goes through a 5x5 median (the 95th-percentile step between neighbouring texels 1,169 m to 38 m); the
    lumps are US's own crater blend, also under the game's fix set. SE's sea follows the tile's WATER slot
    (lava no longer counts). Trees and towns do return on cooled ground (Earth's tile seeds at 0.99 bar and
    passes US's tests at 14 and 90 days; the old finding did not reproduce). Dev: `throw surface dump` also
    writes `acc` and `mat0` to `mat3`. Measured floor temperatures after an R3b-like hit: 5,300 K minutes
    after, 2,170 K at 3 days, 1,320 K at 14 days, 720 K at 90 days.
  - *The glow's brightness (decided 2026-12-07).* Planck's scale is right by day 14 (red, with structure) but
    turns the whole view white from 250 km while the floor is above about 2,000 K, for days. US never gets
    brighter above 866 K, so a limit is US's own idea; only its place moves. A soft knee, in the one function
    that turns a temperature into emitted light: below `GLOW_KNEE_K` the brightness is as built; above it each
    doubling of the physical brightness adds only `GLOW_STEP` of the knee's brightness, up to `GLOW_MAX` times
    the knee. The colour keeps following US's ramp. So hotter is still brighter and whiter, the structure
    stays, and the view never whites out. The three numbers live in `tune.rs` and are set by pictures (start:
    1,500 K, 0.25, 3). The cloud decks' glow uses the same function.
  - *Gas giants' heat (P8d-B, continuing):* the draw maps are bound where the volumetric decks are drawn
    (`volumetric_clouds.rs`, 1x1 stand-ins for every other planet, no pipeline compiled at a throw) and
    `deck_glow` reads the tile's temperature at the point instead of the planet's one temperature, wherever the
    weight says the tile differs from its start.
  - *Glow marks (US's row 11)* are separate marks, one per fragment landing, lasting 1,500 to 3,000 simulated
    seconds: not the tile's heat. They are drawn with the other drawn things of a collision (the fragments'
    passes), fed from the core's impact events through one pooled buffer: P8d-A2's.
  - *As built by P8d-B, second round (4fdde4c; in review):* the knee lives in `draw_maps.wesl` `glow_of`, its
    only copy; the three numbers reach it through a `knee` field of the pass's constants (the two-file test
    covers it). The stored glow is already multiplied by the texel's weight, so `planet.wesl` no longer
    multiplies. Gas giants: `volumetric_clouds.rs` binds the giant's draw map on the trace pass (binding 32,
    plus the map's size and turn in the clouds' per-frame uniform; a 1x1 stand-in on every other body) and
    `deck_tile_glow` reads the stored glow; where the tile changed the deck shows the hotter of the giant's own
    glow and the tile's. Measured: minutes after a big hit, from 250 km, 30.6% of the picture was near white
    before the knee and 0% after.
  - *The knee far from the star (decided 2026-12-07, to build after the review):* the knee was measured in the
    star's light at the body, so at Jupiter (sunlight 27 times dimmer) it sits 15 times above the sunlit deck
    and a fresh patch still whites out. The knee's brightness becomes the LOWER of the 1,500 K brightness and
    `GLOW_KNEE_LOCAL` times the local sunlit ground, with `GLOW_KNEE_LOCAL` set to Earth's own ratio (about
    0.56: measure it), so a fresh patch looks at Jupiter as it does at Earth and nothing changes at Earth. With
    no sun at all, the first rule alone. *Built (be5c28b):* Earth's ratio is 0.556 at 1 AU (0.575 at
    aphelion), so `GLOW_KNEE_LOCAL` is 0.6 and Earth keeps the 1,500 K rule all year (`surface/draw.rs`
    `knee_local_cap`: albedo 0.3 under the sun overhead); the rule lives once, `usim/blackbody.wesl`
    `knee_glow` (the cap in `knee.w`, which the fragments leave 0), and `glow_of` only calls it. At Jupiter the
    near-white pixels went from 15% (orbit) and 64% (inside the deck) to 0%. The same commit holds the review's
    repairs: `CloudView`'s two-file test, the camera hold (one body's; ends on a 5 cm drift from where it left
    the camera, with the walker, or with the body), a wide window near a pole copied at most every 10 frames
    (`walk::WIDE_EVERY`). GPU objects over five rounds inside Jupiter's deck: the surface's own are flat (288
    bind groups, 12 staging buffers); the totals creep by 2 bind groups and 2 buffers and one pipeline in round
    2, owner not found (the fragments, the effects pass or the lens: for their review).
  - *As built by P6c (4fdde4c; in review):* `TargetRest` (bridge) holds each target's resting shape, smoothed
    over 0.3 s and snapped back to the exact catalog shape within 1e-5 (at 100,000x the shape breathed 1.2%
    at 5 Hz without it); `frames::stretch` gives a sphere the identity frame. The hero stands on the dented
    ground (`footing` asks `sea_at`) and hovers where he was when his planet goes. Skate 3's ground follows the
    sandbox's ground exactly; a destroyed planet ends the session. The Sidewinder takes every mass from the
    overrides, ignores gone bodies, and a ship whose body is gone flies on in the nearest body's frame (a
    parked ship with nobody in it goes with its body). A waypoint rides its parent as drawn and vanishes with
    it; places are unchanged (a fixed spot and date). Left, accepted: a star's changed light cannot reach the
    Sidewinder's heat (`elite_sim::stars::heat_rate` takes distance and radius only; nothing in that mod is
    tuned by feel); a gone star gives no heat. Left for the final pass's small list: `scripting.rs` and
    `script_gui.rs` still wait for a waypoint at `Waypoints::place` (the orbit's place); a camera bound by
    `hud.rs`, `session.rs` or `scripting.rs` jumps for one frame by the override's offset.
  - *Found by P6c (2026-12-07): the net fires.* In 4 of 7 heavy runs a body "turned non-finite" and its
    collision ended (the target under a black hole, thrown rocks, a fragment), though the same throw ran clean
    another time. Task core-NF hunts it (`.optimize/scratch/throw_briefs/brief_core_nonfinite.txt`): the net
    names the field, the core reproduces it or a recorder in the game (`throw/worlds/record.rs`) replays it.
  - *Three tasks.* P6a: the draw maps and the ground's shader. P6b: walking and the scatter. P6c (other files,
    can run beside them): the tidal shape into `BodyOverride.shape` (from the core's deformation eigenvectors and
    eigenvalues), and the hero, the Skate 3 mod, the Sidewinder and waypoints following a changed or gone body
    (the list in `throw/CLAUDE.md`).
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
      speed at most that of light; a place within 1e14 m and a diameter up to 1e10 km, raised from 1e13 m when
      stars came: a black hole of 1e9 solar masses is 6e9 km across).
    - *A safety net.* If any body of a world turns non-finite, that collision is ended and its target restored,
      with one line in the log saying so and the command sequence's last throw; the game never draws NaN.
    - *Gas stand-ins* are dots of at most 4 px until P8 draws real puffs (as opaque spheres at their true size they
      cover the screen).
    - A collision's override wins over a dev override on the same body.
    - *The arrival guard* (ours, `tune.rs`; decided after P3 found a Moon-sized rock at 30 km/s passing through
      Earth at 100,000x): US checks for contact once a frame from the substeps' places, so at very high time speeds
      a fast body can step over its target (US does the same). While a thrown body is closing on the main body and
      would cover more than a quarter of their combined radii in the coming frame, the bridge asks that world for
      less time, so the contact is seen; the world lags for those few frames and then catches up. The guard
      looks only at bodies the player threw (never fragments, puffs or what is left of a former target) and is
      off while the main body is a black hole (decided 2026-12-06: with a hole 30 km across as the main body it
      froze the world while fragments fell in).
    - *The net fired: found and repaired (core-NF, dc78975).* The T3.3 fix divided a parent's recoil by its
      mass (`fragment/volatilization.rs:232`; FR's own fix text). A body that `TransferMassSystem` empties earlier
      in the same frame has mass 0 and still sheds volatiles, so its velocity became infinite. US has no recoil
      there and cannot fail this way. Repaired inside the fix: no recoil when the mass is 0 or less (confirmed by
      the orchestrator; the spec's T3.3 row says so). As built: `Body::first_non_finite`, and the watch
      `UsWorld::watch_finite`, `finite_fault`, `FiniteFault` (`frame/watch.rs`: the frame, the group of systems
      just run, the body, the field). The game turns the watch on for every collision (0.2 ms a frame at 1,000
      bodies since it looks at more fields: kept on, a fault caught the first time is worth it) and the net's message (`worlds/collision.rs`)
      gives what it found. US has no guard that deletes a non-finite body; the net is ours. No flight recorder
      was built (a `Body` cannot be serialised; a replay would need the making's random streams and a 32 MB seed).
    - *The catch-up is spread (decided 2026-12-07; replaces "made up at once" above).* Making up a lag in one
      frame handed the world a giant frame at the worst moment, when the arrival guard lets go (frames of 1.7e5
      to 1.8e6 s were seen), and US gives a fragment ONE prediction step for a whole frame
      (`ImpactEventFragmentationSystem.cs:313`), so fragments ran away at 1e9 m/s and more and one swallowed Earth
      from 4.8e20 km. Now a frame asks a world for at most `CATCH_UP` (2) times what the game's speed asks for
      one frame, and a frame's real length counts for at most `LONG_FRAME_S` (0.1 s) of that; the rest of the lag
      is made up over the following frames, so the target's turn still ends in step with the catalog. Both
      numbers are ours, in `tune.rs`. What US's single fragment step does at very long ORDINARY frames (very
      high time speeds) is US's own and is measured before anything is decided about it.
      *Built (65c623b; the review of dc78975 passed with notes, its two items are in this commit):* the longest
      frame a world is handed is now exactly twice the normal one (at 1e7x: 3.3e5 s, was 1.8e6 s). The T3.3
      recoil has FR T1.7 item 2's floor (only while the mass after shedding is over 0.01 of the mass before; a
      sliver of 16,384 kg had reached 2.8e6 m/s). The watch also checks acceleration, jerk, force, torque and
      density, with a checkpoint each for stellar collisions and volatilization: 0.19 ms a frame at 1,064 bodies.
      `throw state` shows the last and the longest frame handed and the fastest body; the log says why a target
      left (MassLoss, Explosion). Measured after it (US's own behaviour, the same under both sets): fragments
      pass the speed of light only from about 1e7x; at 100,000x and above the head-on merge ends with Earth
      gone by MassLoss where at 1,000x it survives; "swallowed from far away" was really Earth breaking up and
      the heaviest piece left taking over as the main body. OPEN, for the whole-feature review to judge: with a
      5-solar-mass black hole at only 20x (frames of 1.67 s) the fastest body reached 7.2e11 m/s, a fragment
      taking its one prediction step right beside the hole (US's own single fragment step). The endings in logs
      of 2026-12-05 (before the T3.3 fix existed) stay unexplained and do not reproduce.
    - *The last core task (core-L, dd16f09; decided with it).* (1) `usim::fit_compact_star_age(kind, mass,
      luminosity, quirks) -> Result<f64, UsimError>` (`create/stellar.rs`; US's own fit,
      `StellarFundamentalProperties.cs:918-920`) is public and `worlds/target.rs` uses the catalog age, else the
      fitted age, else the default; a white dwarf of 1.3 solar masses or more cannot be fitted and keeps the
      default; the neutron-star fit always reads the game's fix set. (2) Fragments beside a black hole: the
      integrator gives a fragment the pull at the END of its one step for the whole frame, so 193 of 1,536 pass
      the speed of light under the game's set and 175 under US's (`blackhole/scenes.rs`, an ignored test); a
      flung one flies straight off until its lifetime ends it. Bounding a fragment's step as a body's hits the
      500-substep cap and costs 48 ms a frame against 1.2: NO switch; kept as US's own, and said in the manual.
      (3) R4c parts from the recording by the Moon's spin after frame 1's substeps (US's Moon was spinning at
      -5.1e-6 rad/s when it shed, the port's at -2.05e-6): the tidal torque of a shape the recording's frame 0
      does not hold, so the recording cannot pin it and the bounds stay
      (`roche::r4c_parts_by_the_moons_spin_in_frame_1`). (4) The five bounds at 1 are honest and now must measure
      exactly 1. (5) R8's rows were already at the before-contact limits and the age fit already pinned to the
      bit. (6) A Sun thrown into the Sun dims only AFTER contact: `StellarEvolutionSystem` reads its light off
      the table at the falling mass, under both sets (US's own rule); under the game's set it starts at first
      contact because fix N1 makes the thrown star the primary. A test-only checkpoint hook lives in
      `frame/watch.rs`.
    - *Aiming beside a body* (P3's addition, kept): a cursor ray that passes within 2 radii of a body aims at the
      nearest point beside it, so a miss or a capture can be thrown on purpose.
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
- **B10 Thrown rocks are bodies of the system (2026-12-07; the user: "i can't land on the planets i throw, there is
  no collision at all ... just reuse space engine terrain for the planets that are thrown").**
  - **The decision.** A rock the player throws (`Make::Rock`, any mix, any size) is, while it lives, a real body of
    the active star system: a runtime catalog record and a `SystemBody`, placed every frame by a `BodyOverride`
    (place, turn, radius, shape, mass, `gone`) that the bridge writes, exactly as a collision's target is. Nothing new
    draws its ground or answers its heights: SE's ground, the camera's floor, Land and Go To, the walker, the hero,
    ships, light, eclipses, labels, picking and the info panel serve it through what already honours overrides (the
    notes' "Who honours it"). Thrown stars, dead stars and black holes, and every fragment, stay as they are.
  - **One owner.** `throw/thrown_planets.rs` (a folder once it passes 800 lines) owns the life of these records and
    nothing else does: making the record for a throw, asking the system to spawn it, the table from a collision's
    `BodyId` to its `ObjectRef`, and dropping it. The bridge asks it for a thrown body's `ObjectRef` and writes that
    body's override; `ThrownBody` gains `planet: Option<ObjectRef>`, set once its `SystemBody` exists. `draw.rs` draws
    no rock for a body whose `planet` is set and draws it as before until then: never a frame with neither, never
    both. The cursor (`click.rs`) offers such a body once. `system.rs` gets one public way to spawn one more member
    of the active system; nobody else touches `SystemLoad`.
  - **The record.** Made through ONE new catalog method (`Catalog::add_runtime_body`, in `se_core`) and taken out by
    its twin (`drop_runtime_body`: its names and its parent's child link go and the record is left a hidden,
    positionless placeholder, so no index moves; what `unload_generated` does for a whole system). Its parent is the
    active system's root. Its class follows the mix, as SE's own generator names such a world (rock: Selena; iron:
    Ferria; ice: IceWorld; SE's asteroid class under SE's size limit for it, if the port's ground draws that class).
    Radius and mass are the thrown body's at birth. No air, sea, life, clouds, rings or moons. Its surface is SE's
    generator's, seeded by its name. Names: "Rock 1", "Iron ball 2", "Ice ball 3", counted over the run, never
    reused. Its catalog orbit is never shown: on a frame without its override it is hidden (size 0 on screen), and
    it has no orbit line ever.
  - **Its life.** Made in the frame of the throw. When its world body is gone for good (merged, swallowed, broken
    up, or removed far away) its override says `gone` for `tune::PLANET_DROP_FRAMES` frames, so every "gone" rule
    runs first (the walker and the hero let go, the camera's follow ends); then its entity is despawned the way a
    change of system despawns a member, and the record dropped. Reset, a collision's end and a change of system drop
    all of a collision's at once. After a takeover the thrown planet is the collision's main body and lives on as
    its own `SystemBody`; the old target stays gone.
  - **Never a target of its own.** A thrown planet belongs to the collision it was thrown into. A throw aimed at it
    (the cursor, the panel, the dev commands, by its name too) joins that collision, as a throw at a thrown rock did
    before; no second world is ever started on it, and no dev `override` is taken for it.
  - **What must hold.** A throw never respawns or rebuilds another body (Earth's ground is not made again). With no
    collision: no cost per frame, the same pictures. The catalog changes only through its methods. Dropping a record
    ends no other collision or override (`end_edited` compares `RecordId`s; the dropped body's own entries are
    removed first). The GPU's object count comes back to what it was once a thrown planet is dropped (pools; no
    objects made per throw that stay).
  - **Not in this step:** heat and craters on the thrown planet's own ground (it is drawn cold; as a rock it glowed
    by its temperature). Decided once the first step is seen.
  - **Changed after the first review (2026-12-07); these replace what is written above where they differ.**
    - *Its place is given, not computed.* A runtime record has NO orbit. `se_core`'s `Ephemeris` answers a runtime
      body's place, velocity and turn from `RuntimePlaces`, a small shared table inside the catalog that the body's
      owner writes every frame (interior, so no `catalog_mut`: `revision()` and `edits()` do not move, and the
      catalog is not copied while a search holds it). `position(obj, jd)` is the stored place carried by the stored
      velocity to `jd`, so a reader's finite difference gives its true velocity. So EVERY reader of the ephemeris
      (145 of them: the hero's hand-back and lock, the sandbox's `place_on`, scripts, ships, the Sidewinder) is
      right, not only those that take the `SystemBody`. The first design gave the record a round orbit: the hero
      turned off near a thrown planet put the camera 29 million km away. The info panel shows no orbit rows for it.
    - *Far away it is the rock.* `ThrownBody::planet` is set only while the body is resolved (over 0.5 px) and its
      ground can draw whole; otherwise the rock is drawn and offered to the cursor exactly as before B10. A runtime
      body has no point sprite of its own (SE gives an asteroid under 20 km none, and two points would add up).
    - *Few hold ground.* At most `tune::PLANET_GROUNDS` (8) thrown planets hold ground at once, the largest on
      screen first; one that is not resolved, or loses its place, frees its ground's nodes after
      `tune::PLANET_GROUND_IDLE_FRAMES` and is the rock again. A thrown planet holding no ground owns no GPU object
      (the peak of live buffers and textures never comes down: `docs/notes/rendering.md`).
    - *Its own light does not light it:* a hot thrown planet's light is `on: Some(its body)`.
    - *Who lets go:* in the `gone` frames the hero's lock and the Sidewinder's destination let go as for any gone
      body; a saved session never names a runtime body; `ThrowWorlds`' one entry for a throw maps a thrown planet
      to its collision itself (callers need not); a throw at one in its `gone` frames aims at the survivor; the
      order of the members' spawn and the bridge is fixed, so a drop never misses an entity spawned that frame.
    - *Its heat shows (was "not in this step").* A thrown planet's `BodyOverride` carries its surface temperature;
      the ground's own thermal emission (planet.wesl `thermal_emission`) reads the temperature now for such a body
      from a per-body record written in place every frame (never a material rewritten every frame, never a new
      pipeline), under the one glow rule (`blackbody.wesl` `knee_glow`); the info panel reads it too. Craters on a
      thrown planet's own ground stay out.
    - *Accepted as built:* ice is class Glacia (the port reads "IceWorld" as Terra); under 200 km radius the class is
      SE's Asteroid; Reset and a collision's end go through the `gone` frames too, a change of system drops at once;
      `system::despawn_member` beside `spawn_member`; the thrown planet carries its tidal shape as a target does.
  - **Decided after the second review (2026-12-07; both reviewers and the tester passed it).**
    - *The heat's record:* the ground's light record carries it (`PatchLight::heat`, 16 bytes more: 752 to 768);
      every shader twin and every record that embeds it follows by derivation, never by a hand-written size.
    - *The glow's rule:* the solid fragments' knee (no cap for the distance to the star), so the planet glows as
      the rock that stands in for it; the temperature varies with the height as SE's own hot worlds' does
      (`(1 - 0.2 h)`), so the relief shows up to about 2,200 K (above it every temperature is at the knee's cap,
      one flat glow, as the hit ground's is); it is rounded to whole kelvin, so the records are rewritten only
      when it changes.
    - *The switch is the owner's alone,* at the rock's smallest drawn size (2 px of radius, the rock's own
      constant): one size on screen across it, never a frame with neither. The terrain's own 0.5 px test never
      decides for a thrown planet.
    - *The rock keeps Universe Sandbox's colour (tried, measured, not built):* drawing the stand-in rock in SE's
      generator's far colour was built and taken out again: that tint is not what the ground looks like (its look
      comes from its textures), and US's material colour was nearer to the drawn planet for rock, iron and ice. So
      the colour steps a little where the rock becomes the planet (a frame or two after a throw from close by). A
      real match would need the drawn ground's mean colour.
    - *Letting go:* the hero's lock and the Sidewinder's destination let go of ANY gone body and of a placeholder
      (a destroyed catalog planet too).
    - *A suspended ground* is skipped by planet-shine and by the ground's eclipses (per-resolved-body costs).
    - *Accepted limits:* a throw's frame costs about 4 ms more (the record, the catalog's index, the body's
      spawn); the peak of GPU objects rises by the held grounds (8 and those in their idle frames) and the live
      counts are back to the old game's after a reset; the ephemeris gives a thrown planet a fixed turn within a
      frame (a reader differencing turns over time reads no spin); the written velocity while paused is the
      rock's last one; craters on a thrown planet's own ground stay out.
