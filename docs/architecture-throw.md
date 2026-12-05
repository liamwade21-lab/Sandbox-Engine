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
| `crates/se_core/tests/usim_*.rs` | yes | acceptance tests that run whole scenes |
| `crates/se_engine/src/throw/`, `assets/shaders/usim/`, `assets/usim/` | yes | the game side (P2 on) |

## Modules (the core)

| Module | Its one job | May depend on |
|---|---|---|
| `usim::ids` | `BodyId` and the generational arena | std |
| `usim::quirks` | the switches | nothing |
| `usim::config` | US's globals: `SimulationConfig`, `SimulationState`, `HermiteIntegration`, `StepContext`, `TimeStepPerformance` | std |
| `usim::body` | the `Body` record, its tags, the body kinds and each kind's default tags (arch §3.6) | `ids`, `materials` (types), glam |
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
- Reports give every number's source (spec section or oracle file).

## Technical designs

- **B1 The core's shape (P1, tasks T1 to T8):** everything above. Build order inside the core is port guide §4's;
  the tasks and who owns which files are in `PROGRESS.md`.
- **B2 The game side (P2):** the spec's "Architecture" section is the starting design (`ThrowWorlds`, `BodyOverride`,
  the anchor, the handedness flip at the boundary, time). It is settled here, against a fresh map of the engine's
  code, before P2 starts.
