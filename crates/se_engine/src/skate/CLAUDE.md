# Notes: the Skate 3 physics mod

Part of the project's notes: the top `CLAUDE.md` holds what every session needs, and this file was split
out of it on 2026-11-29, word for word. Read it before working in this area; keep it current when the area changes.

## What it is

**The Skate 3 physics mod (the user's of 2026-11-13):** the second mod in the Mods menu: Skate 3's default skater on his board,
on the sandbox's ground (`crates/se_engine/src/skate/`, `mod.rs` says what each file is). Since 2026-11-13 (the user, after
playing the first version: "the physics need to be byte for byte ported") it runs the Skate 3 Rust Engine's OWN simulation
(SK8-ENGINE/skate-3-rust-engine, GPL-3.0; its source is cloned in `re/skate3/src` at 2e16697, out of git, with the tools made
for the mod in `re/skate3/tools`): `crates/skate-sim` is upstream `skate-game`'s per-tick simulation (physics, graph host,
gestures, scoring, camera, grind world, difficulty) copied verbatim with stand-ins for what it calls outside and a facade
(`sim.rs`, `Sim`); its engine-free crates `skate-core`, `skate-data`, `skate-dynamics`, `skate-net` and a trimmed `skate-mods`
are copied UNCHANGED (each crate's `UPSTREAM.md` gives the commit, what was edited after copying and the `diff` commands that
re-check it; never edit the copied files, take a newer copy whole). Parity is proven by `oracle_trace`
(`crates/skate-sim/src/tests/oracle_trace.rs`): one scripted controller run on flat ground, every body's rates hashed by their
bits each tick; the same file in `re/skate3/oracle` (a git worktree of upstream with SDL3 cut out: no cmake here) gives the
reference trace, and the two must be identical (they were, 1000 ticks, 2026-11-13). The user's own exe is upstream 60efdef (an
older build: 73 simulation files differ). Because the
user chose to copy its code, **Sandbox Engine is GPL-3.0 since 2026-11-13** (`LICENSE`; the user's decision): keep the
licence and the credit (README, the site). The user's Skate 3 is set up by that engine's own release
(`C:\Users\liamw\Downloads\skate3rust-windows-x64`, its converted data in `data\installations\...\assets`) and the
extracted disc (`C:\Users\liamw\Downloads\Skate 3 (USA, Europe) (En,Fr,De,Es,It,Nl)`); the mod's files are made from them
once and shipped (the user's: "Ship them with the game", credited to EA).

## Rules from the user

- Skate 3's files (the user, 2026-11-13: "using the code and files from the skate 3 rust port", "just have the default
  skater and skateboard", ship them with the game): the mod's folder `crates/se_engine/assets/mods/skate3` (36 MB) holds the
  default skater and board as the sandbox draws them (`skater.s3m`, `tex/*.png`, from the engine's `skater.glb`; its bones are
  checked to be the simulation's, in order), the retail files the simulation reads, as they are, under `private/` (`RETAIL` in
  `convert.rs`: collections, `OnBoard`/`OffBoard.abin`, the action, motion and camera graphs, the `.pat` gesture files, the
  camera shakes, `physics-skeletons.json`, `game.json`, `skater.glb`, `trickdisplay.json` for the trick names) and its sounds
  (`sfx/`). They are written only by `cargo test -p se_engine --release copy_skate3 -- --ignored --nocapture`
  (`skate/convert.rs`: `SKATE3_ASSETS` names the engine's assets folder; it also writes `mod.cfg` with a `Need` for every
  file, the sounds included, and loads the simulation from the copy) and the sounds by `python -I
  re/skate3/tools/make_sounds.py` (run it first, then copy_skate3). If the simulation is made to read another file, add it to
  `RETAIL` and re-run. Never edit the files by hand. The model's format is `se_core/src/skate3.rs`.

## Gotchas

- `snow.rs` reads the completed tick. The wheel line can miss a real contact, keep an old distance
  or reach snow under a lifted truck. Use the four physical wheel reports and check for other
  solids above the terrain. A shoe comes from the ankle and toe in the same pose. The footstep
  curve alone can stay high while standing still. Require movement as well. Keep the upstream
  simulation and replay inputs unchanged.

- The Skate 3 mod (`skate/`). It plays INSIDE the sandbox's `Mode::Walk`: `Sandbox::skate` (a `skate::Skater`, which owns a
  `skate_sim::Sim`) is set by `skate::sync` once `ModControl::skate` is on, the sandbox stands on ground and `SkateAssets` are
  read (`mods.rs` `apply_request`, code `skate3`; the simulation's files are read from the folder holding `private/game.json`).
  In `step_world`, before the sandbox's ticks, `Skater::frame` gives it the controller once a frame (`Sim::sample`, as
  upstream's PreUpdate poll; a key's flick adds a sample a tick) and runs its own ticks (`Sim::tick`) at its own period
  (`Sim::period`: 60 Hz, slower when its camera asks for slow motion) from its own accumulator; the walker's origin and box
  follow `Skater::rider` (his pose's root), so the ground field, solids, light and props follow him; Skate 3's camera
  (`Skater::camera`, the pose's blended camera) replaces the eye camera. The simulation keeps its OWN ground
  (`Skater::origin`, fixed where he got on: native axes x east, y up, z south; `native`/`from_native`) and is never shifted by
  the sandbox's 24 m rebase (it holds world-space state everywhere). Its collision is `SandboxWorld::static_triangles` (the
  ground field and the solid pieces as triangles, counter-clockwise seen from outside: the simulation's triangles are
  one-sided), remade off this thread (`skate_sim::prepare_world`, `Sim::install_world`) whenever `SandboxWorld::statics_rev`
  changes. Not there yet: props (upstream's `ExternalQueries` would be the way), re-anchoring the origin after kilometres
  (f32 and a fixed gravity direction are fine for a few km), grinds (no rails). Controls: `skate::read_pad` (PreUpdate,
  BEFORE `sandbox::read_input`) makes one `RawPad` (an Xbox 360 controller's state, as upstream's XInput backend gives it) from
  a gamepad (`bevy_gilrs`) or the keyboard and mouse (the mouse a self-centring right stick, `input::MouseStick`); keys play
  whole flicks tick by tick (`input::Flick`, its paths found by running them through the simulation: Skate 3's recognisers
  read nothing from a path that jumps across sectors; `every_flick_key_gives_its_trick` checks them). Drawing
  (`draw.rs` `place`): palette = render place x the turn from native axes x the root's rotation x the pose's bone matrix
  (animation space) x the joint's `bind`. Sounds and the score (`take_events`, `draw_hud`) come from `Sim::events` and
  `Sim::hud`. Test commands: `skate state`, `skate log on` (state changes), `skate pad a+left 2` (a, b, x, y, lb, rb, lt, rt,
  left/right/up/down, rup/rdown/rleft/rright, held for the seconds given), `skate flick kickflip` (a flick key's path); turn it
  on with `mods on skate3`. Test in daylight (`date 2026-11-12 01:00:00` is afternoon at `SE_SANDBOX_SPOT=7`); log times are
  real time, faster than game time under `timing frame`. A run's `--frames` must be the script's end, not a big number: the
  run only ends with its final screenshot.
- A planet changed under him (`throw::BodyOverrides`, P6c): a change of the body's size or shape leaves the collision's
  ground as it is in its own axes, so nothing waits for a remake: `Skater::frame` carries `origin` with the ground as the
  sandbox's frame went (`anchor * r`; a tidal stretch moved it tens of km sideways) and keeps the board's height over the
  sandbox's field as last frame left it (measured only while `sync` says a body is changed, `Skater::watch`), moving
  `lift`, `next_lift` (the sandbox's own `ground_moved` number for the change is inside that measure) and a collision
  being made meanwhile (`shift`) by the difference. Chaining per-frame rises along `origin`'s up instead let him fall
  through within seconds under a black hole's tide. A dent is new terrain (`ground_moved`, a remake as always). Measured:
  0.08-0.10 m over the field through a merge, a black hole's stretch (up to 2.5 km a frame) and a reset (151.6 km in
  one frame). His planet gone: `sync` ends the session (the board taken away, the mod off, one log line) and the sandbox
  puts the walker in free flight. `skate state` logs the board's height over the sandbox's field.
