# How to add a mod to Sandbox Engine

This folder holds the game's mods, one folder each (`sidewinder`, `skate3`, `viltrumite`). This file is for anyone adding
another: a person, or an AI coding session. It says what a mod is here, which existing files to copy from, and the rules
that keep a new mod from breaking the game. It is written by hand and kept current with the code; it ships with the game.

Paths that start with `crates/`, `docs/`, `.audit/` or `.optimize/` are in the game's source folder (the project), which
a player's copy of the game does not have.

## What a mod is here

A mod has two halves and needs both.

1. **Its files**: a folder in here, `assets/mods/NAME/`, holding a `mod.cfg` and everything the mod loads (models,
   textures, sounds, data). They stay outside the exe and are read from disk the first time the mod is turned on.
2. **Its code**: a module in the game's source, `crates/se_engine/src/NAME/`, which the game is built with.

So there are no plug-ins. A folder dropped in here gets a row in the Mods menu, but the row is grey ("Needs a newer
build") until the game is built with code that knows the folder's `Code`. Adding a mod always means changing the source
and building the game (`cargo build --release`, always release).

Three facts shape everything else:

- **One mod is on at a time.** The mod that is on owns the camera and the keys; turning one on turns the other off.
  A mod may instead put a thing in the world that stays there: the Sidewinder is a parked ship, and only sitting in its
  seat makes it "the mod that is on".
- **A mod that is off costs nothing.** With every mod off, the game draws the same picture, pixel for pixel, as it did
  before the mod existed, and none of the mod's code runs each frame but the checks that say "not on".
- **Nothing of a mod is built into the exe.** No `include_bytes!`, no build script that embeds a file. The exe holds only
  the game's support for the mod; every file the mod uses is in its folder.

## The three mods, as examples to copy from

| Mod | What kind it is | Copy from it when your mod... |
|---|---|---|
| `skate3` (`crates/se_engine/src/skate/`, 5 files) | Changes how the sandbox's first-person player moves: he skates. The smallest. | ...changes the player on foot, or reuses the sandbox's ground, props, camera and light. |
| `viltrumite` (`crates/se_engine/src/viltrumite/`) | A character of his own, with his own camera, keys, effects and sounds. | ...takes over the camera and the controls completely. |
| `sidewinder` (`crates/se_engine/src/sidewinder/`) | A vehicle spawned into the world and boarded with E. The largest. | ...adds a thing to the world, or carries another game's rules and files. |

Each has its own notes, which hold what went wrong while it was built: `CLAUDE.md` in each of those three source
folders. The two big ones have a plan each: `docs/spec-mods-viltrumite-powers.md` (its flows F1 to F3 are the Mods menu
itself) and `docs/spec-mods-sidewinder.md`. Read the notes of the mod you copy from before you start.

## Step 1: the folder and its `mod.cfg`

```
// A comment. The Mods menu reads this file when the game starts.
Name "My mod"
Description "One line the Mods menu shows under the name."
Code "mymod"
Need "model.bin"
Need "tex/skin.dds"
Need "sfx/hit.ogg"
```

- The **folder's name** is the mod's id: what the code looks its files up by and what a test's `mods on NAME` takes.
- `Name` and `Code` must be there, or the row is grey ("Bad mod.cfg"). `Code` is the word this build knows the mod by:
  it must equal the `CODE` constant in the mod's module (step 2).
- `Need` lists **every** file the mod loads, as a path inside the folder with forward slashes. List only files that
  exist: a missing one greys the row ("Missing PATH"), and so does an empty file or a path that leaves the folder
  ("Bad PATH").
- When the game starts only each file's presence and size are checked (`mods.rs` `read_mod`, `check_need`). The first
  time the mod is turned on every `Need` is opened and checked by its kind (`check_files`, `check_inside`: `.dds`,
  `.png`, `.ogg`, `.wav`, `.json` and the mods' own formats). A damaged file greys the row and names the file; it must
  never crash the game. A new kind of file gets its check in `check_inside`.
- Files are looked for beside the exe first (`assets/mods`), then in the source tree for an exe inside the project
  (`mods::mod_file`, `config::asset_roots`). Never read `CARGO_MANIFEST_DIR` at run time: a player has no source tree.
- Keep every file under 90 MB (a push to git fails with one over 100 MB). A mod with very many or very large files may
  keep them in one pack of its own, read from disk as `assets/gmod`'s packs are.
- **The folder is written by a tool, never by hand**, so it can be made again exactly. The tool writes the files and the
  `mod.cfg` with a `Need` line for each, then reads everything back. Examples: `copy_skate3`
  (`crates/se_engine/src/skate/convert.rs`) and `copy_sidewinder` (`crates/se_engine/src/sidewinder/convert/`), both
  tests that only run when asked: `cargo test -p se_engine --release copy_NAME -- --ignored --nocapture`.
- **Another game's files.** While it runs the game reads only SpaceEngine's install and its own `assets` folder, never
  another game's install. A mod that uses another game's files has them converted once, by its tool, into its folder.
  Whether such files may be copied and shipped at all is the project owner's decision, made mod by mod: ask before
  copying anything, and say where each file came from (the Sidewinder's `SOURCES.txt`).

## Step 2: the code

| Where | What to add |
|---|---|
| `crates/se_engine/src/NAME/mod.rs` (new) | `pub const CODE: &str = "mymod";`, a Bevy `Plugin`, a `load` function that turns the files' bytes into one resource, and a `dev_command` for test runs. `skate/mod.rs` is the smallest to copy. |
| `crates/se_engine/src/main.rs` | `mod NAME;` and `.add_plugins(NAME::NAMEPlugin)`, beside the other mods'. |
| `crates/se_engine/src/mods.rs` `KNOWN_CODES` | `crate::NAME::CODE`. Without it the row says "Needs a newer build". |
| `mods.rs` `ModControl` | A flag for "this mod is on" (as `hero`, `skate`, `pilot`), cleared in `ModControl::off`. Every way off goes through `off`: never clear `active` anywhere else. |
| `mods.rs` `apply_request` | The first enable: `check_files`, then your `load`. On `Ok` insert the resource; on `Err` call `refuse` (the row goes grey with the file's name). Then set your flag where `control.hero` and `control.skate` are set. |
| `mods.rs` `check_inside` | A check for any new kind of file. |
| `crates/se_engine/src/camera.rs` (the test commands, beside `"hero"`, `"skate"`, `"sw"`) | A word that calls your `dev_command`, so a test run can drive the mod with no keyboard. |

Nothing is needed for the menus: the Mods window (`mods.rs` `draw_mods_window`) and the list in the Q menu
(`crates/se_engine/src/sandbox/menu.rs`) show every folder they find. A row that does something other than on and off
(the Sidewinder's "Spawn" and "Refuel, repair, restock") is written in `sandbox/menu.rs`.

Rules of the game, such as a file format or a simulation, go where they can be tested without the game: in `se_core`
(`crates/se_core/src/hero_asset.rs`, `skate3.rs`, `elite_*.rs`) or a crate of their own with no Bevy in it
(`crates/elite-sim`, `crates/skate-sim`). A crate copied from someone else's project is never edited by hand
(`crates/skate-sim/UPSTREAM.md` says how that one is kept).

## Step 3: rules the code must keep

Each of these was learned from a bug. The notes named in brackets have the story.

- **Nothing runs while the mod is off.** Every system the mod adds has a run condition: `run_if(resource_exists::<YourAssets>)`
  or a function that reads your `ModControl` flag (see the plugins' `build` in `viltrumite/mod.rs` and
  `sidewinder/mod.rs`). A mod never turned on has loaded no file and made no GPU object. Prove it with the bit-exact
  pixel check, mods off, before and after your change (`.optimize/bench/pixel_scenes.sh`; `docs/notes/testing.md`).
- **Load once, at the first enable, and keep it until the game quits.** Many files: check and read them on a worker
  thread, as the Sidewinder does (`mods.rs` `load_sidewinder`).
- **A bad file is an error with the file's name, never a panic.** Sounds above all: the game's audio library panics on a
  damaged file, so every sound goes through `mods::check_sound` or `check_wav` before anything plays it.
- **Be ready to be turned off on any frame.** Starting to pilot a ship or a script turns the mod off first
  (`mods.rs` `off_for_pilot_or_script`), and so does closing the game. Give the camera back where it stands
  (`viltrumite/mod.rs` `hand_back`).
- **Keys, mouse and cursor.** The free camera stands back through `ModControl`'s flags (`panels_hidden`, `menus_open`,
  and the gates in `camera.rs` `input_controls` and `travel_and_move`: add your flag where `walker` and `pilot` are).
  Lock the cursor only through `mods::grab_cursor`. Three ways to read the keys exist already: the hero's snapshot
  (`mods::snapshot_input`, `ModInput`), the Sidewinder's seat (`sidewinder/seat.rs` `take_keys`) and the skater, who
  reads the sandbox's own input (`skate/input.rs`). Leave V (free flight on and off), B (photo mode), Q held (the spawn
  menu), Esc and F11 alone.
- **Shaders** go in `crates/se_engine/assets/shaders` as `NAME_*.wesl`; they are loaded at run time, so trying a change
  needs no build. Light your objects with the game's own functions so they match the ground in every weather and at
  night: `ground_light.wesl` `point_light_at`, `sandbox_light.wesl` `sandbox_lit`, and the once-a-frame light pass in
  `viltrumite/light.rs`, which the sandbox, the skater and the Sidewinder all use.
- **Values that change every frame go in a buffer written in place, never into a material**: changing a material every
  frame makes Bevy prepare every object that uses it again (the top `CLAUDE.md`, Gotchas).
- **A record shared by Rust and a shader gets a test that reads both files** (`shader_text::assert_same_record`, or
  `assert_same_bytes` for a plain-bytes record; `docs/notes/rendering.md`). One side changed alone draws rubbish.
- **Keep the number of GPU buffers and textures down.** Pool them and cap every cache: the game slows for good by the
  most that were ever alive at once (`docs/notes/rendering.md`, "Slowdowns over a session").
- **Keep each file's line endings** when you edit existing source (the project is a mix of both kinds).

### Snow physics for ground contact (recommended)

We recommend integrating your mod with snow physics if it adds a character, prop, vehicle or ground impact.
This is optional. Mods that never touch the ground can skip it.

1. Use the contact from the physics tick or the planted foot in the final pose. Check what it hit first.
   A roof, a ledge, a prop or a wheel in the air should leave the snow below it alone.
2. Use the current body's `terrain::snow::SnowSurface` and call `at` with the contact point in body coordinates.
   If it returns `None`, keep the normal ground response. This works on generated worlds too.
3. If `sb` is your mutable `Sandbox` resource, keep marks in `sb.tracks`. Use `Tracks::press` for a boot,
   `SnowSurface::pad` for a support and a separate `Trail` for each wheel or skid. Call `Trail::drag` while
   it moves and `Trail::end` when it lifts. A parked object should leave one impression per support.
   The terrain handles the level of detail and fills marks as fresh snow falls.
4. Match the depth and sound to the load, speed and snow cover. Use `sb.crunch(...)` for a step or impact
   and space out repeated sounds. For a hard landing or a slide, use `sb.spray.kick(...)` to throw up
   powder with local gravity. Apply resistance only when your mod owns the motion.

See `sandbox/world/powder.rs` for props, `viltrumite/ground/snow.rs` for feet, `skate/snow.rs` for wheels
and shoes, and `sidewinder/pilot.rs` for landing gear. Try the same action on snow, bare ground and a solid
above snow. Lift off and land again to check for a clean gap in the tracks. In a source checkout,
`bash .optimize/bench/snow_mods.sh` exercises the included mods. The platform check is in the
`sandbox::world::powder` unit tests.

### Liquid contact

The local ocean serves native mods, the walker, props and the renderer.
Mod folders and existing `mod.cfg` files need no changes. Use these calls from
a native controller that owns its movement.

1. Update after `crate::ocean::OceanAdvance` in the camera set. Use the current
   `SystemBody` and its loaded `Terrain`. Pass a point in the rotating body's
   frame in drawn metres. For a local sandbox position use
   `world.frame.to_body(pos.as_dvec3())`. A render transform loses precision
   over astronomical distances.
2. `crate::ocean::sample(body, terrain, point)` returns the signed depth below the
   moving interface, water column to the bed, normal, fluid velocity, absolute
   pressure in Pa, foam and the local liquid. Positive depth means submerged.
   A dry point or missing data gives `None`. Keep your dry contact path.
   Subtract the fluid velocity for drag. Use the local density in kg/m³ for
   buoyancy. Check ice support before applying a liquid response.
3. For fast movement, fill `crate::ocean::vehicles::Pass` with the previous and
   new lowest points, body relative velocity in m/s, mass in kg and radius in m.
   Call `pass.sweep(body, terrain, stopped, &mut sb.water_events)` once for
   each continuous step. Set `stopped` on a water landing. Preserve incoming
   velocity before stopping the controller. Reset the old point on a warp,
   a body change or a switch into another controller.
4. For a discrete event, use `crate::ocean::emit(&mut sb.water_events, hit)`.
   Set `Impact` fields `kind`, `body`, `point`, `velocity` relative to the fluid,
   `mass_kg` and `radius_m`. The ocean consumes accepted events after camera and
   weapon updates. One event drives displacement, spray, foam and sound.
   Sending the same hit from two systems doubles the impulse.

See `sandbox/water.rs` for strokes and shots, `sandbox/world/fluid.rs` for
floating props and `sidewinder/pilot.rs` for a flight controller. In a source
checkout run `bash .audit/tools/proof/oceans.sh NEW_FOLDER walk ship cone`
in Git Bash. Use a new output directory. The logs include contact speeds and
the recording and images let you check timing.

## Step 4: testing

- `cargo test -p se_core` and `cargo test -p se_engine --release`. Parsers get tests on small made-up bytes that run
  without any game installed; a test that needs another game's install is `#[ignore]`.
- A test that opens the mod's shipped files does it through one helper of the mod's (the Sidewinder's
  `assets::test_read`), never with a path of its own.
- In the game, one short run at a time: `bash .audit/tools/runport.sh OUT.png FRAMES "mods on NAME; wait 1500; ..."`.
  `mods list`, `mods on NAME`, `mods off` and `mods window` work in every run; your own word drives the rest. Pictures'
  paths must be Windows paths (`C:/...`). The top `CLAUDE.md` lists the other commands and how to judge a picture.
- A grey row is worth one test: take a `Need` file away and see the row say so
  (`docs/notes/assets-and-mods.md`, "Mods menu").
- Before a release, test it the way a player gets it: `.audit/tools/package_release.sh` zips the exe with the whole
  `assets` folder, this one included; unzip it outside the project and run it there.

## Step 5: write it down

- `crates/se_engine/src/NAME/CLAUDE.md`: the mod's rules and what went wrong, and a row for it in the table "Where the
  notes are" in the top `CLAUDE.md`.
- `docs/manual.md`, "Mods": what the player gets and the controls, and one row in the short `README.md`'s table of
  mods. `PROGRESS.md`: where the work stands.
- A large mod gets a plan first, `docs/spec-mods-NAME.md`, as the two existing ones.
- If you change how mods work for all of them, change this file in the same commit.

## Done when

- [ ] The folder has a `mod.cfg` whose `Need` lines are exactly the files in it, written by the mod's tool.
- [ ] The row is in the Mods window and in the Q menu, turns on and off, and goes grey with a clear reason when a file
      is taken away.
- [ ] Turning it off on any frame leaves the game as it was: camera, keys, cursor, panels.
- [ ] With every mod off the pictures are bit for bit the ones from before the mod.
- [ ] Both test suites pass, and a short scripted run shows the mod working.
- [ ] The release zip, unpacked outside the project, runs the mod.
- [ ] The notes, `docs/manual.md`, `README.md` and `PROGRESS.md` say what was added.
