# Throw: Universe Sandbox's physics in free flight

Status: spec, written 2026-12-05 from an interview with the user; revised the same day with the decompile session's
second pass (the look, the sound, the files, body creation, the review of the fixes: section "What the decompile
answered"). Being built by a `/project-coordinator` run: how the code is organised is `docs/architecture-throw.md`,
where the build stands is `PROGRESS.md`.

Sources this spec leans on and never restates:
- The decompile of Universe Sandbox ("US"): `C:\Users\liamw\Desktop\us decomp`. Start at its
  `docs/sandbox-engine-port.md` ("the port guide"); the formulas are in `docs/systems/*.md` ("arch §5.4" and the like
  mean a section of the spec the port guide's table names); the recordings of the real game are `docs/golden-traces.md`
  and `runtime/captures/`. Where a US spec and this file disagree on physics, the US spec wins.
- Sandbox Engine ("SE") line numbers are as of commit 30f0ae3 and came from a survey, so check each before relying on it.

## Summary

In free flight a new **Throw** button opens a narrow panel on the right edge of the screen. The player picks a rock
(by size, as rock, iron or ice) or a star or dead star, sets its size and speed, and points the cursor at any body they
can see. A line shows the path it will take and where it will land. A click throws it: the body appears just ahead of
the camera and flies at that spot.

From that click on, the target and the thrown body are moved by a Rust port of US's physics: gravity, gradual merging,
fragments, materials and heat, tides and break-up, the surface map with craters, melt, oceans and phases, stars,
supernovae, black holes and atmospheres. Up to four separate collisions can run at once. The hit planet keeps
Sandbox Engine's own terrain with US's craters and glowing melt on it, and the ground a player walks on really changes.
It looks and sounds like US. Everything goes back to normal with Reset, on leaving the star system, or on restart.

## What the user must do

1. ~~Paste the prompt into the decompile session.~~ Done 2026-12-05; its answer is in.
2. Keep Universe Sandbox installed until the copy tool has run once (it reads the install).
3. Try the game at the try-points in "Implementation order".

## Decisions (the interview, 2026-12-05)

| # | Question | The user's answer | What it means here |
|---|---|---|---|
| D1 | How much physics before it counts as playable | "Everything at once" | Tiers 1, 2 and 3 of the port guide §2 are all in the first release. The phases below are build order, not releases. |
| D2 | What reacts to a throw | "Only target and thrown body" | A collision simulates the target, what was thrown at it, and their fragments. Moons, the parent planet and the other planets stay on their fixed orbits and are not touched, even if their planet is destroyed. |
| D3 | Time | "Leave time alone" | A throw never changes the time speed. The panel shows the arrival time; the player uses the existing keys (L, K, Space). |
| D4 | How long the damage lasts | "Until Reset or leaving" | In memory only. Reset, leaving the star system, or restarting restores the system. Nothing goes into the saved session. |
| D5 | Where the tab lives | "New button, side panel" | A Throw button in the main toolbar column, free flight only; a panel docked right. |
| D6 | What launches | "Click the body" | With the panel open a short left click on a hovered body throws. |
| D7 | Where the body starts | "In front of the camera" | It appears ahead of the view on the cursor's ray. |
| D8 | The look | "Another session was the one to decompile that, make a prompt..." | US's own look, rebuilt after a further decompile (`docs/prompt-us-decompile-look.md`). |
| D9 | On the ground | "The ground really changes" | Walkable ground follows the craters; cities and trees go inside craters and melted areas. Nothing harms the player. |
| D10 | More than one target | "Several collisions at once" | Up to 4 independent collisions; more throws at the same target join its collision. |
| D11 | What can be thrown | "Rocks by size", "Stars and dead stars" | Not chosen, so out: a copy of a catalog body, a custom body. |
| D12 | Extras | "Path preview", "Sound and shake" | Not chosen, so out: the impact readout, camera helpers. |
| D13 | US's files | "Copy the needed ones and ship them" | A tool copies only the textures and sounds used into `assets/usim`; they ship with the game. |
| D14 | US's bugs | "Fix the obvious ones now" | The game runs with a set of fixes on (section "Bugs: kept and fixed"). Every quirk is a switch, so tests still prove the port 1:1 with the fixes off. |
| D15 | The decompile's code | "do NOT have any restrictions on what i can do with the decomps code" | The C#, shaders and tables there may be translated, copied and shipped freely. |

Decisions made while writing (the user can overrule any of them):
- **The suns only shine.** With D2, a collision would have no star, and US's heat physics would cool every planet
  towards 2.7 K. Each star of the system joins every collision as a light-only body (see "Frames").
- **A collision rides its target's fixed orbit.** Its coordinates are measured from where the target's orbit says it
  is, so the target keeps going round its star without the star being simulated.
- **A slow simulation falls behind; the game clock is not slowed.** US advances less time than asked when it runs out
  of substeps. Here that makes one collision lag, and the panel says so.
- **A click throws and also selects the target**, so the info panel and Go To (G) work on it.
- **The aim is straight at the spot under the cursor.** Gravity bends the path, so the preview marker, not the cursor,
  shows where it lands.

Decisions made from the decompile's answer (2026-12-05; the user can overrule any of them):
- **SE's own sky and clouds stay.** US's atmosphere shell and cloud pictures (214 MB) are not copied; SE's sky and
  clouds fade with the simulated atmosphere's mass the way US's do.
- **SE's own bloom, exposure and tone mapping stay.** One frame can have only one such chain. US's glow maths is
  ported exactly and one strength number is set against US's own pictures.
- **Only what US sounds.** US has one physics sound, the collision. Launching, a break-up and a supernova are silent
  there, so they are silent here. US's music is not copied.
- **The shake is SE's own** (US has none), as this spec already had it.
- **Craters you can walk in are SE's own.** US never moves the ground's shape for a crater; it only shades and heats
  it. D9 asked for ground that really changes, so SE moves it from US's own crater map.
- **A switch only for a reviewed fix.** The decompile reviewed 26 fixes and found 4 more worth one. Only those are
  switches; every other oddity of US is ported as it is.

## Goals

- G1. One click throws a chosen body at a body the player can see, from the camera, at a set size and speed.
- G2. The outcome is US's: with the fixes off, the core matches US's recordings inside the tolerances of
  `golden-traces.md` §4 and passes the 28 self-tests the real game passes.
- G3. It looks and sounds like US, on SE's own planets.
- G4. The target's ground, seen from space and walked on, shows the craters and the melt.
- G5. With no collision running the feature costs nothing each frame.

## Non-goals

- Other bodies reacting (D2). A thrown body or a fragment passes through every body that is not in its collision.
- Throwing a copy of a catalog body, or a hand-made body (D11). Both are natural later additions.
- An impact readout and camera helpers (D12). Thrown bodies can't be selected or followed.
- Saving a wrecked system (D4).
- Harm to the player, props or buildings from the blast or the heat (D9).
- US's explosion and laser tools. Their physics is ported where stars need it; there is no button for them.
- US's dead code (port guide §1.3): the old N-body layer, SPH, the tree, every integrator but Hermite.
- Fragments hitting each other. US does not do it, and it is not a simple fix (see "Bugs").
- Relativity. A speed near light speed is still plain Newtonian motion, as in US.
- VR, and SE's editors.

## Rules

- **The decompile is free to use** (D15). Translate the C# line for line where that is the surest way to match it.
- **US's files** (D13) are written only by the copy tool, never by hand:
  `cargo test -p se_engine --release copy_universe_sandbox -- --ignored --nocapture`, written from the decompile's
  `asset-list.md` (its extractor `tools/extract_usim_assets.py` is the reference, with a sha256 list). They go in
  `crates/se_engine/assets/usim/` and ship. Only what the look and the sound here use is copied: of the list's 92
  required files (118.9 MB), not the atmosphere and cloud pictures (SE's own sky stays) and not the music. No file
  over 100 MB. Credit Giant Army in the manual.
- **US's number tables** come from the decompile's `data/`, written by a tool, never by hand: the 13 materials
  (`data/t08/materials.json`) as a generated Rust file in `se_core`; the star, white dwarf, neutron star and brown dwarf
  grids (`data/t12/*.csv`, 1.5 MB) as files in `assets/usim/tables/`, found through `config::asset_file`.
- The game never reads the Universe Sandbox install while it runs.
- This is core, not a mod: it has no `mod.cfg` and no entry in `KNOWN_CODES`.
- Everything in the top `CLAUDE.md` holds: release builds, Vulkan only, the GPU object limit, a Rust GPU record and its
  shader twin tested together, no material asset changed every frame, short test runs.

## Architecture

Two parts, as the port guide §3.1 proposes.

### The core: `crates/se_core/src/usim/`

Plain Rust, no Bevy, so `cargo test -p se_core` runs every check.

- `UsWorld` is one independent US simulation: the body store, the per-pair and per-event stores (`CollisionPair`,
  `ImpactEvent`, `ImpactFragmentationEvent`), and US's globals (`SimulationConfig`, `SimulationState`,
  `HermiteIntegration`, `StepContext`, `TimeStepPerformance`).
- Bodies live in an arena with generational ids (index and version): US seeds its random numbers from them (frag §5.0).
  Iteration order is fixed and documented, because it changes the last bits of sums (port guide §5.5).
- `UsWorld::step_frame(real_dt: f32, speed: f64, budget)` runs one frame of port guide §1.1 in US's order
  (`data/t01/order.txt`), with the substep chain of §1.2. Every body field of port guide §3.2 exists with US's type
  (f64, with the f32 exceptions of §5.1). All numbers stay in US's own frame and units inside the core.
- `Quirks` holds one switch per reviewed fix ("Bugs: kept and fixed"). `Quirks::universe_sandbox()` has them all
  off; `Quirks::game()` turns the default fixes on.
- The core reports what happened each frame for the engine to show and sound: a body added or gone (with US's kill
  reason), contact started, mass moved, fragments born, a break-up, a supernova, a body turned black hole.
- The surface grid's CPU side lives here too (tile bookkeeping, the event records, the readback consumers). The
  kernels are GPU code and live in the engine.

### The engine: `crates/se_engine/src/throw/`

A core plugin in `main.rs`'s list, with its own notes file `throw/CLAUDE.md` (and a row in the top `CLAUDE.md` table).

| Piece | What it holds |
|---|---|
| `ThrowWorlds` (resource) | up to 4 `Collision`s: the target's `ObjectRef`, its `UsWorld`, the frame anchor, and which sim body is which entity |
| `BodyOverride` (resource) | per `ObjectRef`: position, orientation, radius, shape, mass, destroyed, and for a star its luminosity and temperature |
| `ThrowUi` (resource) | the panel's choices, the hover result, the path preview |
| the surface atlas | US's shared textures and compute kernels (`assets/shaders/usim/`), made on the first throw |
| drawing | thrown bodies, fragments, effects (see "Look") |

Systems run in `PostUpdate`, `UniverseSet::Simulate`, after `universe::advance_time` and before `update_bodies`
(`system.rs:385-391`), so the bodies SE draws this frame are this frame's.

### Frames

- **The anchor.** Each collision has an anchor: its target's position on its fixed orbit,
  `Ephemeris::position(target, jd)`, re-read every frame. The sim's f64 metres are measured from the anchor. At the
  start the target is at (0, 0, 0) with zero velocity. A thrown body's velocity is its speed relative to the target.
  This is a frame falling freely round the star: the star's pull is the same on everything inside it, so leaving the
  star out is right to first order. What is lost is the star's tide across the collision, which D2 accepts.
- **Handedness.** US is taken to be Unity's left-handed, Y-up frame [assumed, port guide §3.1]; SE is right-handed.
  The core keeps US's numbers; the engine converts at the boundary, flipping pseudovectors (spin, torque) and the
  quaternion's vector part. One test with a spinning body proves the mapping.
- **Suns that only shine.** Every star of the active system is added to every collision as a light-only body, with
  exactly the set the decompile settled (its `light-only-suns.md` §3.1; port guide §9.6): `Position`, `Luminosity`,
  `RadiationSource`, `NBodyMember` with `safeTimestep` = `f64::MAX`, `Mass` above `1.4898358999999998E+29` kg, and
  `Radius` above 0. Without `Attractor`, `Attracted`, `CanCollide` and `StellarState`. Its position is written after
  the integrator, at the frame's end time, and the suns are added again after every reset. The bodies they heat need
  `Albedo`. A primary below the star mass line (a brown dwarf) is left out. These bodies only heat the simulation:
  on screen the suns keep SE's own light, so untouched planets look as before.
  A star that is itself a collision's target is a full body there, and the other collisions read its changed
  luminosity from `BodyOverride`.
- **Back to SE.** After a world's frame, each sim body that stands for a catalog body writes its `BodyOverride`:
  `UPos = anchor + metres`, orientation, radius, the ellipsoid from the deformation tensor, mass. `update_bodies`
  (`system.rs:1280-1301`) skips the orbit solve for an overridden body and writes the override into `SystemBody` and
  `UPosition`. Its moons still follow the orbit, not the override (D2).

### What reads `BodyOverride`

- Drawing: the terrain, sprites, markers, atmosphere, clouds, rings and scatter take the radius and shape from it. The
  planet scales as a whole by `radius now / catalog radius` (its mountains scale with it).
- A destroyed body draws nothing: `update_sprites` and `update_terrain` rewrite visibility every frame
  (`system.rs:1650`, `terrain.rs:2570`), so the check goes there, and in the markers, the atmosphere, the clouds, the
  scatter and the lighting.
- Gravity for ships and for the player on foot uses the override's mass and position (`ship.rs:1409-1430`).
- The info panel shows the override's mass, radius and temperature.
- A star: its surface, sprite and the light it casts follow the override's radius, temperature and luminosity. A star
  that has died stops lighting the system.

### Time

- Each world gets US's `DesiredDelta = speed × (f64)dt`, with Bevy's **f32** frame time widened and capped at US's
  `0.10000000149011612` s (port guide §5.4). `speed` is `SimTime.rate`.
- Paused, or time running backwards (J): the worlds are frozen, and the panel says "physics is frozen". US's physics
  can't run backwards.
- Substeps: US's real-time budget (arch §5.5) with our own timings, shared between the running worlds, capped at
  US's 500. When a world can't cover the time asked, it advances less (arch §5.4) and lags the game clock; the panel
  shows the speed it is really running at. Because a world rides its anchor, a lag moves nothing in the sky.
- Test runs use `FrameClock` (`timing frame`) and a fixed substep cap, so they repeat exactly.

### Making bodies

All through US's own creation path (the decompile's `body-creation.md`, "BC", with `body-creation/launching.md` and
`seeding.md`; port guide §9.5).

- **A target from the catalog.** Mass and radius are known, so: US's type hint by mass, radius and density, the
  prototype mix with US's name-seeded random factors (`SeedFromName` on SE's name), then
  `EstimateCompositionFromMassAndRadius`. Solar System bodies that US's own database has take its composition
  instead. The tuning factor makes the model radius equal the catalog radius, so nothing jumps at the start. Spin and
  orientation come from the catalog's rotation at that moment; from then on the sim owns them.
- **A star as a target.** A body at or above `1.4898e29` kg is a star (stars §1), `Realistic`, with the catalog's age
  if it has one, else US's default. A catalog white dwarf or neutron star is made at its catalog age too; its light
  then matches the catalog's (Sirius B: 0.0114 against 0.0115 Sun lights), but its temperature and size are US's own
  for a white dwarf of that mass and age, which can differ from what SE's catalog draws (Sirius B: 20,759 K against
  25,200 K, 5,740 km against 3,929 km, so its disc grows by half the moment a collision starts at it; a known limit:
  what is drawn is what collides).
- **A rock.** The panel's size is a diameter. Rock is US's Terrestrial mix with US's own random factors drawn once
  from a fixed seed (the name "Rock"), so it is always the same mix: 66 % silicate, 34 % iron. (The plain 0.75 /
  0.25 puts the iron core's edge exactly on a boundary of US's 100-layer model, where rounding alone moves the mass
  by 1 %; US's own planets are always randomised and never sit there.) Iron is pure iron, Ice is pure water. US's own Add list has no rocks by size, so the mass is the
  "consistent mass" for that radius (BC §8.1 column C: the `EstimateCompositionAndMassFromRadius` loop). US replaces
  a small body's radius by its "uncompressed" radius and then eases it to the model's (BC §5.6); a tuning factor is
  set so the rock keeps the diameter the panel shows.
- **A star or a dead star.** The panel's size is a mass. Presets: red dwarf 0.2, Sun-like 1, giant star 5, white
  dwarf 0.6, neutron star 1.4, black hole 5 solar masses. What is safe (BC §5.7): a `Realistic` star only below
  11.0 solar masses, with an age inside its row of US's table (log age 6.6 to 6.65 works for every such mass).
  **No star of 11 solar masses or more can be thrown** (found when the stars were built, 2026-12-06): US's own
  creation path turns a 12, 20 or 50 solar mass star into one of about 11.4 that dies as a supernova on its first
  frame, and between 11 and 12 its table lookup breaks. White dwarfs at most 1.39, neutron stars below 1.977. A
  black hole's radius is its Schwarzschild radius × 0.99999.
- **The target's surface tile** is seeded from SE (BC §5.9, `seeding.md`): elevation from SE's own height generator
  at each texel, written as `y = (h − base) / ElevationRange`, and water as `max(L − y, 0)` with L chosen so that US's
  sea level equals SE's, under the conditions `seeding.md` gives for nothing to move on the first frame.
  **Starting a collision must not visibly change the planet.**

## The panel and the throw

### The button and the panel

- A `Throw` button is added to `toolbar_main` (`hud.rs:603-640`), after Mods, shown only when
  `sandbox.mode == Mode::Fly`. It toggles `HudState.show_throw`. The panel hides with the other panels
  (`ModControl::panels_hidden()`); running collisions carry on in every mode.
- The panel is docked to the right edge, about 260 px wide, drawn in `UiSet::Draw`:

```
THROW
 Rock     [10 km][100 km][Dwarf planet][Moon][Mars][Earth]
          (o) Rock  ( ) Iron  ( ) Ice
 Stars    [Red dwarf][Sun][Giant][White dwarf][Neutron][Black hole]
 Size     [=======o-----]  3,474 km
 Speed    [===o---------]  10 km/s        [ type a value ]
 ----------------------------------------------------------
 Target   Earth, 61,200 km away
          arrives in 1 h 38 min (at this time speed: 1 h 38 min)
 ----------------------------------------------------------
 Collisions (2 of 4)
   Earth   2 thrown, merging               [Reset]
   Mars    1 thrown, on its way            [Reset]
                                       [Reset all]
```

- Size: a logarithmic slider. Rocks: diameter 1 km to 40,000 km. Stars: 0.08 to just under 11 solar masses (see "Making bodies"); white dwarf 0.2 to
  1.35; neutron star 1.1 to 1.95 (US has none from 1.977 up); black hole 3 to 1e9. The preset buttons set the slider.
- Speed: a logarithmic slider, 0.1 to 1,000 km/s, and a typed value up to 299,792 km/s. Default 10 km/s, US's own
  launch default (`AddBodyTool.cs:63`). It is the speed at launch, relative to the target.
- The panel's choices are remembered for the play session only.

### Aiming

While the panel is open and the cursor is not over the UI (`hud.rs:546`):
- The cursor is a crosshair.
- Each frame a ray from the camera through the cursor is tested, nearest hit first, a nearer body hiding a farther one:
  1. bodies drawn at 3 px radius or more: a ray against the body's ellipsoid, which gives the spot on its surface;
  2. smaller bodies: the screen markers within 14 px (`overlay.rs:392-405`), aiming at the centre;
  3. thrown bodies already flying or merged (a ray against their spheres), so more can be thrown at them.
- Anything with a mass and a radius can be a target: planets, moons, dwarf planets, asteroids, comets, stars.
  Barycentres, ships and stations can't.
- Aiming beside a body (added while building the panel): a cursor ray that passes within 2 radii of a body aims at
  the nearest point beside it, so a near miss or a capture into orbit can be thrown on purpose.
- The hover line shows the target's name, its distance and the arrival time.

### The path preview (D12)

- From the spawn point, the thrown body's path is worked out under the target's gravity alone (a two-body path in the
  target's frame) and drawn as a line with the overlay's line drawing, with a ring where it meets the surface and the
  arrival time beside it, in game time and at the current time speed.
- If the path misses, the line runs past, the closest approach is marked, and the label says "misses".
- It is a guide: the real flight is US's integrator, which also has tides and, for a big thrown body, the target moving.

### The click (D6, D7)

- A short left click (under 4 px of movement, the rule `pick_on_click` uses, `overlay.rs:1555-1570`) on a hovered
  body throws. Dragging still looks around. A click on empty sky does what it does today.
- **Spawn point:** on the cursor's ray, `3 × the thrown body's radius` ahead of the camera.
- **Too close:** if the body would start touching the target (or behind it), nothing is thrown, the crosshair turns
  red and the hover line says how far to back away. A star-sized body needs millions of kilometres.
- **Velocity:** from the spawn point straight at the aimed spot, at the set speed, added to the target's velocity.
- If the target is not in a collision yet, one is made: the target becomes a sim body (and its `BodyOverride`
  starts), the suns are added, its surface tile is seeded. Then the thrown body is added through US's add path
  (arch §5.8), which gives it US's first frames.
- A fifth target: nothing is thrown, and a message says "Four collisions are running. Reset one first."

### Reset, and the end of a collision

- Reset on a row removes that collision: its world, its thrown bodies and fragments, its tile, its overrides. The
  target is back on its orbit as the catalog has it. Reset all does every row.
- All collisions end when the active star system changes to another one (`select_active_system`), when a catalog
  record is changed in place (`Catalog::edits()`; not `revision()`, which also changes as stars stream in), and with
  the game.
- A collision never ends by itself: the changed target is the collision. A thrown body that has missed, is unbound and
  is more than 1,000 target radii away is removed from it.

### Dev commands (for test runs)

A `throw` arm in `run_commands` (`camera.rs:1298`), copied from the `hero` arm (`camera.rs:1772`):

| Command | What it does |
|---|---|
| `throw KIND DIAM_KM SPEED_KMS [TARGET [LAT LON]]` | KIND is `rock`, `iron` or `ice`: throws from the camera at the target (default: the selection), at its centre or at a spot |
| `throw KIND MASS_SUNS SPEED_KMS [TARGET]` | KIND is `star`, `wd`, `ns` or `bh`: the same for stars and dead stars |
| `throw place KIND SIZE X Y Z VX VY VZ [TARGET]` | puts a body at an exact place and velocity in the target's frame (metres, m/s), to rebuild a golden scene or an orbit inside the Roche limit |
| `throw reset [TARGET]` | resets one collision or all |
| `throw state` | logs every collision: bodies, masses, radii, temperatures, fragment count, the speed it runs at |
| `throw trace FILE` | writes rows like the golden traces' `frames.csv`, to compare with them |
| `throw quirks us` / `throw quirks game` | switches the fixes off or on for collisions started afterwards |
| `throw panel on` / `throw panel off` | opens or closes the panel |
| `throw selftest` | runs the surface kernels on a small atlas against the decompile's worked values and logs each result |

## The ground really changes (D9)

- **What US gives.** Each simulated body that is not a star or a black hole has a tile in US's atlas: an
  equirectangular map with temperature, elevation, displacement and a 0-to-1 mark, plus the material layers
  (SI §1, §3). Each collision has an atlas of its own, as a US scene has (`docs/architecture-throw.md` B5). Its size
  follows US's rule by video memory (SI §3.1): 2048×4096 on the user's card for the first collision (about 1.3 GB of
  video memory while it runs), one step smaller for further ones; a tile is 2048×1024 while a collision has up to
  four bodies with a surface and 1024×512 beyond. On an Earth-sized planet that is about 20 to 40 km
  a texel: **craters are broad smooth bowls, with no fine rim detail underfoot.**
- **Drawing.** `planet.wesl` binds the atlas for a body that has a tile (bindings `:121-149`, material
  `terrain.rs:511-580`). The vertex stage moves each vertex along its normal by the tile's displacement in metres
  (normalized displacement × `ElevationRange`, smoothly filtered); the pixel stage takes the normal from the map's
  slope and adds US's colours and glow (see "Look"). Nothing is regenerated: SE's heights stay, the displacement is
  added on top. The vertex change goes into `terrain::node_vertices` and `scatter.wesl` `drawn_vertex` together (the
  top `CLAUDE.md`'s "things that change together"), and never uses `discard` in the ground's fragment stage.
- **Walking.** A CPU copy of each target's tile (displacement, temperature, mark) is read back while it changes, one
  request in flight, stale results dropped. `Terrain::surface_height` (`terrain.rs:1284`) adds the displacement, so the
  player, props, the hero and the sandbox's ground physics stand on the changed ground. The ground near the player is
  rebuilt when the copy changes under them.
- **Cities and trees.** The scatter leaves out anything standing where the mark says a crater is, or where the tile's
  temperature is above what it survives. The thresholds come from US's own look if it has such a rule, else from a
  tuning file. Read `crates/se_engine/src/scatter/CLAUDE.md` before touching it.
- **Gas giants** have a tile too. Their displacement is not drawn (no ground); their heat is.
- **Nothing harms the player.** If the body they stand on is destroyed, they are put into free flight
  (`Sandbox::free_flight()`, `sandbox/mod.rs:501`) where they were, and the props go.

## Look (D8)

US's look turned out simpler than its code suggests. What it really draws, and so what is built (the build table is
port guide §9.2, rows 1 to 16; its values are the SpaceGoggles view of §9.4, which US starts in):

| Thing | US's look, as built here | Port guide §9.2 |
|---|---|---|
| A thrown rock | a lumpy (small) or round (big) ball coloured by its outer solid material over two of US's 16 height maps | row 8 |
| A thrown star, white dwarf or neutron star | SE's own star sphere and sprite and the light it casts, fed from the simulation. US has no corona or flare; SE's stay | rows 9, 10 |
| A black hole | US's screen-space lens: black inside its radius, the picture pulled in out to 4 radii; no disc, no glow. Three slips of US's lens are fixed: the hole no longer vanishes when the camera comes within 4 radii, a planet in front of the hole is not bent or blacked, and the pull is toward the hole, not the middle of the screen | row 15 |
| Fragments | US's rock meshes in dull browns and greys, glowing by temperature through a blackbody ramp and bloom. They do not fade: they vanish when they die. No trails | row 1 |
| Gas | soft puffs that fade as they lose energy, drawn back to front (US forgets to sort them: fixed) | row 2 |
| The hit planet | SE's own ground, with US's phase colours (lava, water, ice, snow), heat glow and crater shading laid over it wherever the tile differs from its start, so untouched ground is unchanged; trees and city lights fade by US's own temperature, pressure and liquid tests | row 5 |
| Two bodies merging | nothing special in US: two balls cut into each other, and the contact glows on both | row 6 |
| An impact | no flash, fireball or plume exists in US. What shows is the heat glow, the fragments, and small glow marks where fragments land. A shockwave ring shows only on a star, white dwarf or neutron star that is hit | rows 11, 12 |
| A break-up | nothing of its own: the body goes and its hot fragments show | row 13 |
| A supernova | 20 to 60 glowing blobs flying out, and one light that follows the light curve and ends with the nova (US leaves it on: fixed) | row 14 |
| Hot bodies | anything hotter than about 676 K lights its neighbours, coloured as a glowing body of its temperature (SE's own colour for that temperature). How strong is the body's real light for its size and heat, on SE's own scale (US's strengths are in its engine's own units, which mean nothing here); a glowing rock never dims the daylight | row 10 |
| Clouds and atmosphere | SE's own, fading with the simulated atmosphere's mass as US's do; US's clouds never react to an impact | row 7 |

Not built, because US does not have them and the user asked for US's look: an impact flash or fireball, fragment
trails, fragment colours by material, glow sprites, an accretion disc on a thrown black hole (port guide §9.3).

Until P8, **stand-ins** are used so the physics can be built and tried: lit spheres for thrown bodies, glowing dots
for fragments, a plain temperature-to-colour glow on the ground. They are replaced in P8, not kept.

How it is drawn, whatever the look:
- Thrown bodies and fragments are the engine's own lightweight entities, never catalog records.
- **All fragments are one instanced draw from one pooled buffer**, sized once for the fragment budget. Effects use
  small fixed pools. The atlas is a handful of large textures made on the first throw and kept. This is the GPU object
  rule (`docs/notes/rendering.md`, "Slowdowns over a session"): no buffer or texture per body or per fragment.
- Each GPU record gets its two-file test (`shader_text::assert_same_record` or `assert_same_bytes`), and so do the US
  records the kernels read: `GPUImpact` 68 B, `GPUHeat` 32 B, `GPUMaterialTransfer` 144 B, `GPUVolumeChange` 24 B,
  `PerObjectData` 212 B, `MaterialParams` 88 B, `GPURamPressure` 40 B (port guide §7).
- New pipelines are built ahead where the ground's are (`pipeline_watch.rs`, `WARM_ORDER`), so the first throw does not
  make the planet vanish for seconds.

## Sound and shake (D12)

- US has **one** physics sound: the collision (the decompile's `audio.md`; port guide §9.2 row 17). Three clips
  (large, medium, small), chosen by the crater's opening angle; only for two major bodies with an impactor denser
  than 2,000 kg/m³; volume `Scale × (1 − d / (100 R))²`, pitch random in 0.8 to 1.2, placed in 3D; at most 15 a frame
  and 256 alive. It is played through `pitched_audio.rs` (two clips are at 6,210 Hz, a rate the audio library's own
  converter is not safe at) at SE's "Sound effects" volume (US's own default is 0: a fresh US is silent).
- Launching, a break-up and a supernova have no sound in US, so none here. Two of US's sound bugs are fixed: no new
  sounds while the physics is frozen, and a sound whose body is gone is dropped.
- Camera shake is SE's own (US has none): only when the
  camera is on the target's ground or within 5 target radii of a contact, its strength from the impact's power,
  tunable in `throw/tune.rs`, and off in photo mode.
- Nothing here can listen: sound is checked by the log (decoded, playing, finished) and by the user.

## Bugs: kept and fixed (D14)

- A switch in `Quirks` exists for each fix the decompile reviewed (its `fix-review.md`, "FR", which gives the exact
  corrected code, a worked example and the risk for each). Off means US's behaviour, bit for bit as far as the port
  goes. Every other oddity of US (port guide §6 lists about a hundred) is ported as it is.
- **Tests of the port run with every fix off**, against the worked examples, the golden traces and the self-tests.
  That is what proves the physics is US's.
- **The game runs with the fixes below on.** A fix is chosen when the bug breaks a conservation law, makes nonsense
  (NaN, bodies that never die), or shows plainly to a player, and when FR found the fix contained.
- Each fix has its own test (the conserved amount now holds, the nonsense is gone), and the six golden collisions,
  run with the fixes on, must still end close to US's: the starting bodies' final masses within 2 %, the fragment
  count within 10 %, unless the fix is aimed at exactly that.

| FR id | Fixed by default | Why, and what FR said |
|---|---|---|
| T1.1 | Two zero-radius bodies give NaN (grav §5.4) | nonsense; one line |
| T1.2 | The torque kick needs all three components non-zero (grav §5.11) | plainly a slip; one word |
| T1.3 | Tiny masses turn negative; no finite guard on radius or density (arch §5.7) | nonsense; one clean-up pass after the writers |
| T1.4 | The pair hash overflows and ignores the version (coll §5.1) | two pairs can share a key; the ordered pair becomes the key |
| T1.5 | A fragment count of 0 gives a NaN volume (frag §5.1) | nonsense; the guard only |
| T1.6 | Total break-up makes M(1.005 + 0.995/n) of mass (frag §5.5) | mass is created; the mass sum only |
| T1.8 | RNG seed 0 gives infinite speeds (frag §7) | nonsense |
| T1.9 | T⁴ overflows above about 4.3e9 K (therm §7) | nonsense |
| T1.10 | Particles with a start energy of 0 never die (expl §5.10) | fragments that stay forever |
| T2.1 | The shedding budget resets every frame, so spin and Roche shedding need a high time speed (frag §5.4) | at 1x nothing sheds; with the backlog capped to one frame's worth. A frame's shedding that would take the whole body (US's fragment sizes have no bound by the body: beside a black hole the first piece asks for some 30 Earths) breaks the body up as its shape clamp would, in that frame; below that the fix's shedding is unchanged (found and repaired 2026-12-07) |
| T2.2 | The crater's centre texel gets no crater (SI §7) | a pillar tens of km wide in the middle of a walkable crater |
| T2.3 | Records with atlas index −1 write into tile 0 (SI §5.5) | heat and craters on the wrong body; a guard in each of 8 kernels |
| T2.4 | Eligibility-granted surfaces keep a 1 m elevation range (SI §5.1) | craters 1 m deep |
| T2.5 | Craters keep deepening past their duration (SI §7) | craters that never stop |
| T2.6 | Negative layer heights (SI §5.8) | nonsense |
| T2.7a | The phase cap creates liquid (STF §5.5.1) | mass is created; the joint cap only |
| T2.8 | Impact events are re-applied on every paused frame (SI §4) | pausing piles material on the planet; three systems gated |
| T2.9 | The flow limiter creates mass when a step is under 1 s (STF §5.4.2) | at 1x a frame is 1/60 s: oceans would grow; liquid and gas |
| T3.1 | Radiation pressure divides by 4d², not 4πd² (therm §5.2) | plainly a slip |
| T3.2 | Supernova flux only grows and is counted twice (therm §5.9) | a planet stays cooked for ever |
| T3.3 | Gas fragments copy the parent's whole mix and give no recoil (frag §5.10) | rock leaves as "gas"; momentum is lost. The fix's recoil is skipped for a body already emptied of its mass in the same frame (dividing by a mass of 0 made its speed infinite and ended the collision: found and repaired 2026-12-07) |
| T3.4 | Radiation force piles up while paused; star flux stays with no star (therm §7) | pausing pushes bodies; a dead star still heats |
| T3.5 | Neutron-star luminosity is raised to the power twice; the Type Ia progenitor shines 1 W (stars §7) | a thrown neutron star would cook everything |
| T3.6 | A black hole's mass gain is undone next frame (stars §5.7, coll §5.4) | black holes never grow. FR: medium risk, and it departs from the recording R8 on purpose; checked again in P10 |
| T3.7 | `AffectedByCollision` is sticky; two star tests disagree at the line (stars §7) | plainly slips |
| N1 | The body that survives a collision is the one with the larger radius, not the larger mass (FR §7) | a thrown neutron star is swallowed by Earth, and a big ice ball swallows Earth. FR: high risk, one switch with its companion N1b (fragments of the smaller body use the right density), with new test scenes; checked again in P10 |
| N2 | The merged spin is divided by the moment of inertia from before the merge (FR §7) | a slip; one argument |
| N4 | A black hole inside a planet breaks it into only 10 pieces (FR §7) | a slip; one field |
| P1 | A body that joins a running collision can read 0 K for 3 to 5 frames: a sea-level answer that arrives in the frame its surface tile is handed out marks its temperature as "received" before any temperature came (found by the port, 2026-12-06; `ResolveTemperatureReadbackJob.cs:132`, `TemperatureSystem.cs:1893`) | a slip: fragments made in that window would be at 0 K. The fix keeps the body's starting temperature until a real one arrives |
| P2 | A body whose surface map has just been made reads cooler than it started (Earth: 286.95 K against 289.14 K; US's own Earth drops from 287 K to 281 K): the starting temperature is stored as the sea-level temperature, and the first answer subtracts the cooling with height over the land (found by the port, 2026-12-06; `SurfaceInitTemperatureSystem.cs:142`, `ResolveTemperatureReadbackJob.cs:118`) | a slip: starting a collision must not change the planet. The fix stores the sea-level temperature that reads back as the starting one |
| P3 | The same body's sea level reads a little off what it was given (Earth: 25 m low): the first answer replaces it through a four-point curve (found by the port, 2026-12-06; `ResolveElevationReadbackJob.cs:158-191`) | a slip, for the same reason. The fix keeps the given sea level until the amount of liquid changes |

Built as switches but off by default: T2.7b, the boiling point (FR: needs a clamp at the critical temperature and US's
behaviour is partly tuned around the bug; tried in P10).

Dropped after the review:
- The parent's recoil when fragments fly off (T1.7). Fragments feel gravity but never pull back, so recoil alone
  about doubles the momentum error in five of the six recorded collisions. Not built.
- A hard cap on the fragments of one event (part of T1.5): ten recorded scenes make more than 1,023.

Kept on purpose, though they look like bugs (the ones a player may notice):
- The merge never moves the survivor toward the mass it swallows (N3): the whole merge's timing follows from it.
- Fragments pass through each other and through thrown bodies' fragments; they only merge back into big bodies
  (coll §5.1). Colliding 2,048 fragments with each other is not a simple fix.
- The softening laws, the time-step formula, the collision sweep, friction's rules, the merge leaving the primary where
  it is, fragments spawning inside their source, the impact ring's 4,000 K floor, iron and rock using water's heat
  numbers, the stale density (port guide §6.1, §6.2). The game's behaviour is tuned around these; changing one changes
  every collision in ways nothing here can check.
- Realistic stars from 11 solar masses up die on their first frame (stars §7): such a star is made with
  `Realistic = false` ("Making bodies").
- A black hole's victim vanishes; only its momentum is kept (settled by the second recording). With T3.6 on, its mass
  is kept too.

## Edge cases

| Case | What happens |
|---|---|
| The thrown body is bigger than the target | US makes the bigger one the primary: the target is absorbed and destroyed, the thrown body lives on as the collision's main body and can be aimed at |
| A throw at a moon | its collision rides the moon's orbit; fragments and misses pass through its planet (D2) |
| The target is destroyed | it draws nothing, and its rings, clouds and cities go with it; its moons keep orbiting the empty point (D2) |
| A star is destroyed | it stops lighting the system; its planets keep their orbits, dark |
| A throw that misses below escape speed | it orbits the target, as a new moon, for as long as the collision lasts |
| The time speed is very high | the collision lags and says so; nothing breaks. US looks for contact once a frame, so at extreme time speeds a fast body can step right over a planet (US does the same). Here a collision's clock is held back for the last frames before a contact so it is seen, then catches up |
| Paused or reversed time | frozen; no heat piles up (fixed) |
| The frame rate is low | US shrinks its fragment budget by `FPS / 60` (frag §5.11); kept, per collision |
| A second throw at a target mid-merge | it joins that collision and everything in it interacts |
| The player is on a mod (Viltrumite, Skate 3, Sidewinder) | the panel is hidden; collisions keep running; ships and the hero don't collide with fragments. The hero's crater decals (`viltrumite/impact.rs`) stay a separate system |
| Photo mode, hidden HUD | the panel and the crosshair are hidden; no throw on click |
| A test run without the panel | `throw` dev commands work in any mode |
| The first throw of a session | the atlas, the pools and the pipelines are made then, behind a short "preparing" note in the panel if it takes more than a frame |
| No video memory for the atlas | US's rule picks a smaller atlas (SI §3.1); if even 256×512 can't be made, the throw still works without the surface (tier 1 heat) and the panel says so |

## Performance

- With no collision: every system returns at once, nothing is allocated.
- Target with one collision and a full fragment budget (2,048) at the user's settings (3440×1440, Custom, `vclouds 2`):
  no more than 3 ms added to a frame, measured with `SE_PERF`, alternating runs back to back.
- The gravity sum is over attractors only (the target and thrown bodies), so fragments cost attractors × fragments.
- `wgpu_peak` must not grow with the number of throws or fragments: the pools and the atlas are made once.
- US's fragment budget default (2,048, port guide §5.4) is used per collision; four full collisions are the worst case
  and must stay playable (30 fps on the user's machine).

## Verification

The port (fixes off), in `cargo test -p se_core`:
1. Every worked example of port guide §4, steps 1 to 18, with the numbers given there.
2. The golden traces R3a to R3f, R5, R4a to R4c and R8, started from each trace's own frame 0 and stepped with its
   `AdvanceTime`, inside the bold tolerances of `golden-traces.md` §4 (a port with its own IDs). Trimmed copies
   (the starting bodies' rows, the summary, fragment births per frame; a few MB) are made by a tool into
   `crates/se_core/tests/usim_traces/`.
3. The 28 self-tests the real game passes (`runtime/captures/R7/selftests.csv`), with their thresholds. As built:
   13 run in the core and 3 in the game (`throw selftest`); the others need parts of US that are not ported, each
   named in `acceptance/selftests.rs` (SupernovaTypeIa needs US's "dispenser particle" bodies).

The fixes (on):
4. One test per fix, and the golden collisions' end states inside the bands of "Bugs".
5. Mass is conserved through a collision with fragments (measured: to 1e-14 relative). Momentum is NOT, by US's
   own design, and the fixes do not change that: fragments are pulled by the bodies but never pull back, and most
   are born with no recoil on their parent, so 25 to 43 % of the starting momentum goes that way in the golden
   collisions (all but about 1 % of the change is accounted for by those two). A test pins both
   (`acceptance/conservation.rs`). (This item first asked for 1e-6 on momentum too; that cannot hold.)

In the game (`runport.sh`, short runs, each picture taken twice):
6. A Moon-sized rock at Earth at 10 km/s: contact, merging, about 1,600 fragments, Earth ends near 6.02e24 kg (R3b).
7. The crater and the glow from orbit, and on foot: the player stands lower in the crater than before the hit, trees
   and a city inside it are gone.
8. A Moon-sized rock placed in orbit 15,000 km from Earth's centre breaks up without touching; at 20,000 km it does
   not (US's own Roche rule, traces R4a and R4b; set up with `throw place`). As measured: when the break-up starts
   depends on the time speed, by US's own cap on how fast the tidal bulge builds (`DeformationSystem.cs:927`):
   about 1,200 s at 10,000x and 18,000x, about 21,400 s at 1,000x, the same with the fixes on or off. Those times
   are for the recording's body, the real Moon (7.35e22 kg). The panel's own Moon-sized rock is heavier and denser
   (1.02e23 kg, 4,643 kg/m3) and holds together longer: in the game it starts to break up within 1,000 s at
   10,000x and 1,800 s at 18,000x, but only after about 56,000 s (15.5 hours of its own time) at 1,000x.
   Afterwards a fragment that stays touching Earth for several long frames heats a whole side of it, by US's own
   impact heat. With the real Moon that happens by chance in about one run in three (in US's own recording none
   did, and Earth stayed at 283 K; replayed with the recording's own fragments, the port meets Earth as the
   recording does). With the panel's rock many more pieces reach Earth (23 to 43 touch it, 11 to 18 for three
   frames or more), and Earth ended molten in a haze of gas in all five test runs at 10,000x and 18,000x. No
   recording of US shows that body, so how US itself would end that scene is not known; the heat rule is US's.
9. A Sun-like star thrown at a planet; a planet thrown into a star; a star into a star (the supernova that leaves
   nothing, under 8 solar masses); a black hole through a planet (total break-up; the black hole grows).
10. Four collisions at once; Reset of one; leaving the system and coming back restores everything.
11. Starting a collision changes nothing visible on the target (a picture before and after, compared).
12. The surface kernels against the decompile's worked values (`throw selftest`).
13. The look, side by side with US's own pictures of the same scenes (the decompile's `runtime/captures2/`, one
    picture every 30th frame; contact sheets in its `data/t25/sheets/`), and the sound against its `sound.csv`.

## Implementation order

Build order, each phase committed when it builds, passes its tests and is checked. The feature is released when all
are done (D1). **Try-points** are where the user can play it in a build.

| Phase | What | Checks |
|---|---|---|
| P1 | The core, tier 1: port guide steps 1 to 10, `Quirks`, the trace tool | Verification 1 (steps 1-10), 2, 3 |
| P2 | The engine bridge: the plugin, anchors, `BodyOverride` and everything that reads it, stand-in drawing, the dev commands | **Try-point A**: `throw` from a script; Verification 6 with stand-ins |
| P3 | The panel: button, panel, aiming, path preview, click, collisions list, Reset, four collisions | **Try-point B**: playable by hand; Verification 10 |
| P4 | The core, tier 2 without the GPU: tides, deformation, locking, shedding, explosions (steps 11-13, 17) | Verification 1 (those steps), 8, the R4 traces |
| P5 | The surface on the GPU: atlas, kernels, readbacks (steps 14-16), seeded from SE's terrain and sea | Verification 11, 12 |
| P6 | The ground really changes: displacement, the CPU copy, walking, cities and trees | **Try-point C**; Verification 7 |
| P7 | The core, tier 3: radiation, atmospheres, stars, black holes (step 18); the suns; the star list in the panel | Verification 1 (step 18), 9 |
| P8 | The look (port guide §9.2, rows 1 to 16); the copy tool | Verification 13 |
| P9 | The collision sound (row 17) and the shake | the log, US's `sound.csv`, and the user's ears |
| P10 | The fixes on by default, checked; performance; `docs/manual.md`, one line in `README.md`, `throw/CLAUDE.md` | Verification 4, 5; "Performance" |

The tasks inside each phase, and where the build stands, are in `PROGRESS.md`.

## Codebase impact

| File | Change |
|---|---|
| `crates/se_core/src/usim/` (new) | the whole core |
| `crates/se_engine/src/throw/` (new) | plugin, panel, aiming, bridge, atlas, drawing, sound, `tune.rs`, `CLAUDE.md` |
| `crates/se_engine/assets/shaders/usim/` (new) | the surface kernels (from the decompile's WGSL; `HeatArea` and `Laser` from the `.asm`), fragment and effect shaders |
| `crates/se_engine/assets/usim/` (new, tool-written) | US's textures, sounds and star tables |
| `main.rs` | the plugin in the core list |
| `hud.rs` | the Throw button, `HudState.show_throw` |
| `system.rs` | `update_bodies` and `update_sprites` honour `BodyOverride`; destroyed bodies |
| `terrain.rs`, `planet.wesl`, `scatter*.wesl`, `scatter.rs` | radius scale, the atlas bindings, displacement, the overlay, culling in craters and melt |
| `overlay.rs` | the hover test, the crosshair, the path line; markers honour `BodyOverride` |
| `camera.rs` | the `throw` dev commands; shake |
| `ship.rs`, the sandbox's gravity | mass and position from `BodyOverride` |
| star drawing and lighting | radius, temperature and luminosity from `BodyOverride`; thrown stars as lights |
| `CLAUDE.md`, `docs/manual.md`, `README.md` | the rule (D13, D15), the notes row, the feature |

## Open questions

Left open by the decompile (its port guide §8 and `REPORT.md`): whether US's phase-colour texture is decoded from
sRGB twice; the fragments' sampler states; why a hot body's light lags; the impact job's random seeds; and how
Vulkan's NaN behaviour differs from D3D's in the kernels.

For whoever builds it:
- Can `se_engine`'s tests make a GPU device? If so the kernel checks become real tests; if not they stay behind
  `throw selftest`.
- Read-write storage textures: US's kernels read and write RGBA32F in place. Check what the adapter allows before
  designing the bindings, or ping-pong (port guide §7).
- Vulkan against D3D NaN behaviour in the kernels (port guide §8.2 #6): US was recorded on D3D12, SE is Vulkan only.
- How the terrain takes a radius that changes while it is drawn, and what the atmosphere and cloud shaders need for it.
- Whether SE's lighting can take thrown stars as extra lights the way it takes a binary's two stars.
- US's frame-rate averaging window behind the fragment budget (frag §9.7).

## What the decompile answered (second pass, 2026-12-05)

Everything asked in `docs/prompt-us-decompile-look.md` came back; its `docs/REPORT.md` has the overview.

| Request | Where the answer is (in the decompile's `docs/`) | Used by |
|---|---|---|
| A. The look | `systems/rendering-fragments.md`, `rendering-surface.md`, `rendering-impacts.md`, `rendering-stars.md` and their sub-folders; the 404 render shaders in `shaders/render/`; the mapping onto SE in `sandbox-engine-port.md` §9 | P8 |
| B. Sound | `systems/audio.md`; the clips decoded in `data/t20/audio/` | P9 |
| C. The files to copy | `systems/asset-list.md`, `tools/extract_usim_assets.py` | the copy tool, P8 |
| D. Body creation | `systems/body-creation.md` and `body-creation/` (launching, seeding); `data/t21/` | P1 (T8), P2, P5, P7 |
| E. The fix list reviewed | `systems/fix-review.md` | "Bugs", every phase |
| F. The light-only suns | `systems/light-only-suns.md` | P7 |
| G. Pictures and the two open physics items | `runtime-findings-2.md`, `runtime/captures2/` | Verification 13 |
