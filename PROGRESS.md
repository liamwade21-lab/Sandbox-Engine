# Progress

## Sandbox Engine 1.10.0 (2026-12-25)

* Open Mods and choose Viltrumite powers. See the [controls](docs/manual.md#mods)
  and [overhaul log](docs/viltrumite-overhaul.md).
* The locked release build and all 2,376 enabled tests passed. Checked all 2,312
  Windows ZIP entries. Four flights and ground tests ran from the extracted ZIP.
  Saw a boom at Mach 1.002, trails, reentry, braking into hover, a thunderclap
  over coastal water and a ground strike that left a 1.8 m deep crater.
* The separate 48 second sound test passed with no clipping. Reviewed samples
  of the boom, punch and smash. No known release blocker. Gas giant impacts,
  a clap on dry sand and time at 1,000 times normal speed remain unverified.

## Development notes before packaging (2026-12-25)

* New for Omni-Man: raymarched vapour, shock waves that bend the view, trails, fire at re-entry, craters that are real holes with flying
  rock, dust in each ground's own colour, bending trees, parted clouds, broken windows, a camera with weight, and sound made live.
* The user played it and asked for four changes, all done and filmed: no more little rocks trickling down after a slam, a calm camera when
  the mouse hardly moves, the camera further out while he's in fire, and a slight warp past light speed (about 1 ms a frame while it shows).
* Then: the water was loud over an ocean and didn't fade. Fixed: it comes in smoothly with height and speed (checked by recording it).
* Then: the slow-down pose is gone. Holding S he stays in his flying pose until he comes to a hover.
* What each of the seventeen passes changed is in `docs/viltrumite-overhaul.md`. The rules for working on it are in the mod's `CLAUDE.md`.
* State: 2,376 tests pass, the release exe is built, and a separate review's findings are fixed. At 3440 x 1440 the effects add up to about
  2 ms of graphics time a frame while they show, and nothing in a hover.
* Not tried in the game yet: blows on gas giants (only the fire, over Saturn), time x1000, a clap on a beach. The sound was measured, never heard.

## Earlier Sandbox Engine 1.9.0

* In free flight press I and open Ocean. Use V by the shore, Ctrl to dive and
  Space to rise. See the [guide](docs/ocean-rendering.md) and [tests](docs/ocean-development.md).
* Clouds stay visible on the way to orbit. Breakers keep their foam up close.
  The A3 shoreline follows the tide. Lava uses the original terrain colour,
  Io's lake map and actual impact melt. The extra lakes and vents are gone.
* All 2,352 enabled Rust tests passed. The Windows ZIP passed both surf tests,
  the cloud flight and the Io and Jupiter checks. All 13 lava comparisons
  matched the original. No known blocker for these fixes.
* Next check city lighting and repeat the longer ocean and performance runs.
  The earlier local flybys slowed to 32 to 34 fps near two wakes at 3440 × 1440.
  The full suite was not repeated on the packaged build.

## Earlier (2026-12-23) Sandbox Engine 1.8.1

* Settled snow stays on the terrain through climbs, descents and changes in terrain detail.
  Only nearby patches build banks and footprints. Distant ground uses the same snow line.
  Mapped ice keeps its markings. Temperate lowlands can thaw while peaks stay snowy.
* Run `bash .optimize/bench/snow_distance.sh` after changes to either snow calculation.
  It reproduces the storm on RS 8514-1792-4-961-139 3 and also checks Earth and Ganymede.
* The Windows ZIP passed all 23 views, all five startup checks and the snow and mod runs.
  The first Mars walk ended short. The rerun and three more walks each made six prints and sounds.
  2,152 release tests passed and 199 were skipped. No known blocker.

## Earlier (2026-12-23) Sandbox Engine 1.8.0

* A prop presses the snow at its supports. Loose props slow down. Lifting one with the
  physics gun breaks the trail and releasing it wakes it up. Ground hits throw up powder.
* Viltrumite steps, landings and strikes, Skate 3 wheels and shoes, and Sidewinder pads
  and hull share the same tracks and sounds. The fine marks stay visual. Flight and board
  controls are unchanged. The Skate 3 replay matched all 1,000 reference ticks.
* Snow contact is recommended in `assets/mods/README.md`. Run `bash .optimize/bench/snow_mods.sh`
  for a new ground interaction. It checks props and the three bundled mods on snow and dry ground.

## Earlier (2026-12-23) Snow and boot prints

* Cold ground on catalog and generated worlds has snowbanks. The game adds triangles close
  to your boots. Walk, run, crouch or jump in first person to hear and see each contact.
  The pack affects ground height. The finer grooves and the rim are visual.
* The current session keeps 192 impressions, with up to 48 per terrain tile. They stay in place
  when you fly away and come back. Local snowfall gradually fills them while time runs.
* Fixed unwanted hops when sprinting over terrain seams. If the check under a boot misses
  both faces of a seam, it samples just inside the next face and keeps the print centred.
* 2,137 release tests passed and 199 were skipped. All five startup checks and nine snow
  scenes passed. A 462 m sprint left 239 alternating prints with 239 crunches. All six
  test prints filled in during a snowstorm. Pausing or turning off precipitation stopped it.
* At maximum Landscape LOD both builds can leave out trees when the 2,048 vegetation pages
  fill up. Changing Landscape LOD kept the same prints from the lowest setting to the highest.
* At 3440 x 1440 the four final walks averaged 80 to 148 FPS. Other builds were running
  at different CPU loads. These runs cannot isolate the cost of snow.
* Run `bash .optimize/bench/snow.sh` for the trail, the sprint, the return trip, cold and dry
  ground and the generated planet. Included in 1.8.0.

## Earlier (2026-12-22) Local weather sound

* Wind follows the air around the camera. High and Ultra add rain on land and water, snow, dust
  and thunder from the visible lightning. Settings > Sound has separate weather and thunder levels.
* Sound travels through each planet's air. The listener samples terrain and uses nearby buildings
  on foot. Free flight estimates walls from city density. Leaving the air clears any pending thunder.
* The Kenya test put the nearest part of a bolt 811 m away. Its thunder arrived about 2.43 s later.
  Release tests had 2,119 passes and 199 skips. All 11 visual, 12 live sound and 5 startup
  checks passed. At 3440 × 1440 on High, the median FPS change across six paired storm flights
  was a drop of 0.7%. Background builds affected four pairs. The final two averaged 110 FPS
  in 1.7.1 and 113 FPS with sound. In 12 pairs in one session, the median change in frame time
  with sound enabled was under 0.01 ms. Treat small differences here as noise.
* Included in 1.8.0.

## Earlier (2026-12-22) Sandbox Engine 1.7.1

* Moonlight no longer switches off Earth's cities. All civilizations and colonies fade through
  dawn and dusk. Towns leave clear ground between lava and the nearest roads and buildings.
* Local trees now load in batches. The GPU reuses buffers and sizes lighting work to each model's capacity.
  On High at 3440 × 1440, the median worst frame on the first approach to a level 4 city
  dropped from 75.30 ms to 15.68 ms across five runs per version. Average FPS over the approach
  was 81.4 in 1.7.0 and 82.8 in 1.7.1. The same view still draws 61,538 buildings. Another project
  was compiling during some runs. Results after loading varied. See the city flight in AGENTS.md.
* The Windows release passed 2,105 tests (199 ignored), five startup checks, the city, lava,
  cloud and weather checks, and flights between two large cities on a level 4 world.
* Checked 2,279 files in the Windows ZIP, 961,321,950 bytes.
  SHA256 `07186d10d734c2cda7fbfae2d8dc4ad2cc5dde51291bdae7b7de27e5027581c2`.
* No known blocker. Next, repeat the approach on physical 2 and 4 GB cards. The local memory
  checks used limits on an RTX 5080.

## Earlier (2026-12-22) Sandbox Engine 1.7.0

* G and Shift+G keep orbital motion but stop turning the camera outside eight body radii.
  Turning resumes inside six. Explicit bindings and older saves keep their chosen mode.
* Ground and flat clouds share GPU buffers. Nearby terrain reuses noise samples. Cities hide
  the ground behind them. Hot craters no longer show a water grid.
* Large nebulae and disks honor Volumetric quality. Use 1 for full gas detail. The black hole
  shadow stays at scene resolution. Sky updates skip faces that are still current.
* The local Windows release passed 2,096 tests (199 ignored), 39 visual checks, five startup
  checks, ten scene checks and seven star flight segments. Against 1.6.1 on High at 3440 × 1440
  with Volumetric quality at 0.5, FPS rose from 77 to 126 over New York, 54 to 195 in Tarantula
  and 20 to 65 orbiting Sagittarius A*. At full gas detail those space routes ran at 54 and 31 FPS.
* The Windows ZIP has 2,279 checked files and 961,315,326 bytes. Its executable matches the tested build.
  SHA256 `04b354cf3693cfb129a6fef379ce4ac57bf8b7e3f46a6147af4634e49ce79495`.
* The extracted copy passed all five startup checks and a flight from Earth to the Tarantula
  Nebula and Sagittarius A*. The distant view stayed steady across six hours of Earth rotation.
* Next, test a physical low memory card. The 1 and 2 GiB checks used budget limits on a 5080.
  For the next release follow `docs/notes/assets-and-mods.md`.

## Earlier (2026-12-22) Sandbox Engine 1.6.1

* Lava lakes now work on catalog and generated planets and moons. Io keeps its mapped pits.
  Impact melt cools with the ground. See `docs/notes/rendering.md` for the terrain and shader details.
* The release build passed 2,074 tests (199 ignored), 17 lava checks, 11 cloud and Io checks,
  11 weather checks and five Windows startup checks. The lava checks used the extracted ZIP
  with a 2 GB graphics budget. A physical low memory card still needs testing.
* `Sandbox-Engine-1.6.1-windows.zip` has 2,278 checked entries and 961,232,548 bytes.
  SHA256 `eff83fa7bc0e6eee7f2828cf9420031355c408013068999befb49dc8a50c6f46`.
* No known release blocker. For the next release follow `docs/notes/assets-and-mods.md`.

## Earlier (2026-12-21) Sandbox Engine 1.6.0

* Published GitHub release `v1.6.0` from `3c4aea1` and updated Wadeball's Mod Collection
  in `adde450`. GitHub Pages deployed successfully. The public game page and both download
  buttons point to `Sandbox-Engine-1.6.0-windows.zip` (961,214,533 bytes).
* Checked all 2,278 ZIP entries and verified the public download and GitHub digest.
  SHA256 `999fc65e6cdd9946a7fca33cc2c68af1c200fe97b057a7f9a22e06062cbf3d84`.
* No known release blocker. Confirm the reported memory failures on the affected PCs
  when player logs are available. For future releases see `docs/notes/assets-and-mods.md`.

## Earlier (2026-12-21) Flight, clouds, Io and startup

* Gas giant clouds block the Sun and flares on entry. Earth keeps its cloud shapes on descent.
  Fog follows valleys on Mars. Io has level lava pools with moving crust, bubbles and spray.
* High and Ultra render at native resolution. Old stock caps migrate on larger GPUs. Other
  custom scales are preserved. The low memory presets still reduce resolution.
* The game reads the Vulkan memory budget, streams galaxy textures and shares star materials.
  During fast travel it waits to build passing systems. GPU memory errors trigger a safe restart.
* In two 3440 × 1440 runs on an RTX 5080, fast flight averaged 176 FPS, up from 59.
  Fresh launch peak dedicated memory fell from 6,138 to 3,761 MiB. A repeated trip with a
  2 GB budget peaked at 1,746 MiB. Native resolution costs more in some ground scenes.
* Rebuilt `target\release\spaceengine-rs.exe`. Release tests had 2,067 passes, 0 failures
  and 199 ignored. All 22 visual checks and eight extracted ZIP startup scenarios passed.
  All 10 benchmark scenes loaded the intended views. The local ZIP and comparisons are in
  `Documents\Work\Sandbox Engine`. Nothing published.
* Next, check the reported PCs with `se.log` and `se-crash.log`. Budget tests used the 5080.
  See `AGENTS.md` for checks and `docs/manual.md` for recovery with `--safe-gpu`.

## Earlier (2026-12-20) Clouds and weather

* Venus keeps its cloud colour on approach. Earth keeps its cloud bands on the way out.
  Scattered clouds are lower and wider. Strong storms can still grow tall.
* Rain and snow move with the wind. Drops splash on the ground and make rings on water.
  Branching lightning lights clouds and nearby ground. Fog follows the terrain and sea level.
* The ocean reflects the sky using the local cloud shadow map. This is an approximation.
  The detailed weather effects run on High and Ultra. The other presets keep flat clouds.
* Rebuilt `target\release\spaceengine-rs.exe`. Tests had 2,052 passes, 0 failures and 199 ignored.
  All 10 visual checks passed. The original game failed 8 of those checks.
* No known blocker in the tested scenes. Nothing was published. Run `bash .optimize/bench/weather.sh`
  again after changing the shaders. See `AGENTS.md` for setup.

## Earlier (2026-12-20) The local build and test scripts work after the move

* Installed Rust and Cargo 1.100.1, Microsoft C++ Build Tools, the Windows SDK and Git Bash.
  The image checks use an isolated Python environment in `.optimize/scratch/python`.
* Rebuilt `target\release\spaceengine-rs.exe`. The game and demo find the checkout from the executable.
  Scripts use their own location. Cargo launches the game by default. See `AGENTS.md` for commands.
* Verified the current checkout, a renamed copy, and the standalone folder. The game found Steam,
  4,963 props and all three mods. The core, game, demo and skate tests had 2,049 passes, 0 failures
  and 199 ignored tests. The remaining compiler warnings are in unchanged files.
* No open issue with either fix. The published 1.5.1 build and its zip are unchanged.

## Before (2026-12-07): you can land on the rocks you throw (they have the game's own ground); out as version 1.5.1

Your words: "i can't land on the planets i throw, there is no collision at all. fix this so there is collision and just
reuse space engine terrain for the planets that are thrown."

- **Why it was so:** a thrown rock was only a picture drawn by the Universe Sandbox part. The game's ground, the
  camera's floor and landing only know the star system's own bodies, so the camera flew straight through it.
- **How it works (design B10 in `docs/architecture-throw.md`):** a rock you throw becomes a real, temporary body of the
  star system ("Rock 1", "Iron ball 2", "Ice ball 3"), moved every frame by its collision, the way the planet you
  throw at already is. So the game's own ground, the camera's floor, Go To and Land, walking and Omni-Man all work on
  it with no second copy of any of them. When it merges or breaks up it leaves the system again. Thrown stars and
  black holes, and the fragments, stay as they were.
- **State:** done, and released as version 1.5.1 (the last point here). Committed and pushed, and `target\release\spaceengine-rs.exe` is rebuilt with it. It passed
  two rounds of review (the first failed it on four faults, all fixed: the camera thrown 29 million km away when
  Omni-Man was turned off near a rock, a hot thrown planet lighting its own night side, small rocks vanishing in
  flight, graphics memory kept for good). Tested in the game: landing on rock, iron and ice balls from 1 km to
  Earth's size; a floor the camera cannot pass; riding one into Earth; walking on one on foot and as Omni-Man; a hot
  one glows by its temperature and the info panel shows that temperature.
- **How to try it:** free flight (V), the Universe Sandbox button, throw a rock at a planet. Click the rock or search
  "Rock 1", press G to go to it and Shift+G to land.
- **Known limits:**
  - Far away (under 4 pixels across), and past the 8 largest on screen, a thrown planet is drawn as the old
    Universe Sandbox rock; it becomes a planet with ground when you come near. Its colour steps a little at that
    moment (also for a frame or two right after a throw from close by).
  - Above about 2,200 K a hot one is one flat glow; its relief shows again in the glow as it cools.
  - A rock under 400 km across gets one of SpaceEngine's lumpy asteroid grounds.
  - Craters from hits on a thrown planet are not drawn on its ground (the physics still runs them).
  - A throw's frame costs about 4 ms more than before; thirty rocks cost about 0.8 ms a frame more.
  - Not tried in play (code and unit tests only): starting the game from a session saved while following a rock
    (rocks are never saved, so it starts unbound), and the Sidewinder's destination set on a rock.
- **Released as 1.5.1** (your "Yes" to pushing it and releasing it on the Wadeball site): the players' zip is
  `release/Sandbox-Engine-1.5.1-windows.zip` (916.3 MiB), a GitHub Release (v1.5.1, the latest; its download link
  answers with the right size), and the Wadeball Mod Collection's entry points at it (version, download, and one new
  changelog line in the 1.5.0 line's style: "you can now land on the planets you throw (they have real ground)"; no
  line for the lock-on fix, as you said before; the live site was checked). The lock-on fix below is in this zip too,
  and GitHub's release notes name it. Tested as a player gets it (unzipped outside the project, empty settings
  folders): it found SpaceEngine through Steam, its files beside the exe and all three mods; a Moon-sized rock was
  thrown, gone to and stood on (the floor held the camera 1.5 m over its ground after a dive), no error in the log.
  All commits are pushed, in both projects.
- **Cleaned up (2026-12-18, your "it is over 100 gbs which is to much"):** the folder went from 75 GB to 25 GB. The
  build caches (all of `target` but `target/release/spaceengine-rs.exe`, 49 GB) and the test pictures and test exes
  (`.optimize/scratch/run`) went to the Recycle Bin: empty the bin to get the space back. The game still starts. The
  next code change needs a full rebuild (about 15 minutes) once. What is left: `re` (17 GB, the reverse-engineering
  work, kept by the project's rule), `release` (0.9 GB: the 1.5.1 zip; the six older ones, also on GitHub, went to the bin too, as you said), the
  git history (1.4 GB) and the game's own files (1.2 GB).
- **Next:** nothing is owed.

## Before (2026-12-07): the Omni-Man lock-on takes him straight to the most he can go

Your words: "the viltrumites lock on feature to fly to another planet is not right, all the stars are 5 minutes away but
when i start flying for a while to gain speed then its not anymore. i want the lock on feature to immediately speed up
the viltrumte to max speed that he can go so i dont have to wait that long to travel unless it is super far away".

- **What was wrong:** the lock had a top speed of its own (ten million times light's), reached by doubling, while plain
  fast flight has none (only its speed limit: 30 km/s in air, three times the distance to the nearest surface each
  second out of it). So most stars you could see were "over 5 minutes away". After flying a while you were going faster
  than that top, and the trip estimate took that speed as the trip's: stars read as close, but locking on braked you
  back down to the top, so the trip then took far longer than it said.
- **Now:** holding W while locked takes him straight to his speed limit (within a fifth of a second), all the way,
  easing in at the end as before. In air he climbs out at 55 degrees or steeper (a target low in the sky used to mean
  a long shallow crawl at 30 km/s). The time shown is worked out the same way, including the air and the stars he
  passes (between stars the nearest one holds him to about 6 light years a second, as in free flight), and how high
  the target is in his sky (low ones take longer to leave for). He can no longer come in so fast that he passes the
  target (that could happen before if you locked on while flying flat out).
- **Also fixed:** a star system picked by its own name (Sirius, Alpha Centauri) stopped him in the empty point between
  its stars, 10 AU from either; now he stops by its biggest star.
- **Measured** (from a hover over Kansas, locked on one second into fast flight): the Moon said 18 s, took 19 s;
  Sirius said 31 s, took 40 s (before: it said 53 s, took over a minute and stopped in the empty middle); Betelgeuse
  said 2 min 00 s, took 2 min 11 s (before: refused as too far). About 8 s of each is climbing out of the air at
  30 km/s (a boost stack shortens it). Things over 5 minutes are still refused: Deneb, or Andromeda from inside the
  Milky Way.
- **Known:** leaving the Solar System the time shown reads up to about 10 s short. Its outer small bodies hold his
  speed limit down for about 6 s (free flight too), and the estimate doesn't count them.
- **Checked:** 912 game tests pass (seven new or rewritten lock tests), and a checker reviewed it (its findings are
  the barycentre fix and the low-target estimate above). The bench is `.optimize/bench/hero_lock.sh`.
- **The site:** the Wadeball Mod Collection's 1.5.0 changelog now reads just "added universe sandbox physics + throw
  feature", as you asked; no changelog entry for this fix.

## Before (2026-12-07, later): version 1.5.0 is out, on GitHub and the Wadeball Mod Collection

Your words: "simply fix this bug where the tree LOD keeps switching when im not even moving, then i want you to change
the menu button from "throw" to "Universe Sandbox" then commit to github and upload to my wadeballs mod collection,
then clean up your workspace". All of it is done.

- **Released as 1.5.0:** it has Throw (the section below), the tree fix and the button's new name. The players' zip
  is `release\Sandbox-Engine-1.5.0-windows.zip` (916.3 MiB), a GitHub Release (v1.5.0, the latest; its download
  link answers with the right size), and the Wadeball Mod Collection's entry points at it (version, date, download,
  changelog; its credits and its unofficial note now name Giant Army for Universe Sandbox's physics and files;
  the live site was checked). Tested as a player gets it (unzipped outside the project, empty settings folders):
  it found SpaceEngine through Steam, its files beside the exe and all three mods, and a Moon-sized rock thrown at Earth
  merged with it, the three collision sounds decoded, no error in the log. All commits are pushed, in both projects.
  Not changed on the site: the pitch, the nine feature cards and the pictures, which don't mention the collisions.
- **The trees (your video):** in autumn, winter and spring the far broadleaf trees are part bare, their leaves drawn
  in patches. Which patches a tree shows was picked by a number read off the tree's direction as the drawing sees
  it, and that direction turns a little every frame as the planet turns. So every second or so a tree got a new set
  of patches, a few trees at a time and whole groups on a steady beat (3.2 s in your video), with the camera still.
  The number is now made from the tree's own place and stays with it. The fault was older than Throw (in since
  2026-11-05, so in 1.4.1 too); it shows only where trees are part bare, which is why it turned up now.
  - Checked by the builder and again by a tester at your spot (Tennessee, 2026-12-07, vegetation level 3, time
    running): the count of changed leaf blocks over 11 s fell from 485 to 172, and the same pictures with time
    paused (nothing but the wind's sway) give 161. Near trees are still bare and far ones part bare in winter, full
    leaves in June, the south's seasons the other way round; grass, towns and street objects as before. 910 game
    tests pass. Each tree now has one of 256 such numbers (65,536 before): no repeats were seen.
  - Not settled: with the view moving, the tester could not tell a fade from a jump by eye (the counts are lower
    than before there too). Seen and not looked into: Tasmania in December was nearly dark at every hour the tester
    tried, before the fix as well.
- **The button:** the free-flight toolbar's Throw button reads "Universe Sandbox" and the panel's heading UNIVERSE
  SANDBOX. The tools toolbar is now as wide as its longest name, so the name sits on one line. The manual's section
  is still headed "Throw", as are the code, the dev commands (`throw ...`) and the notes.
- **Cleaned up:** my test exes, test pictures, the unzipped test package and the spare copy of the 1.4.1 exe (it is
  inside `release\Sandbox-Engine-1.4.1-windows.zip`) went to the Recycle Bin (4.5 GB; empty the bin to get the space
  back). Kept: the builders' reports in `.optimize\scratch\throw_briefs`, and the build cache in `target` (46 GB:
  it saves a 15-minute rebuild, and may go whenever you want the space, all but `target\release\spaceengine-rs.exe`).
- **Next:** nothing is owed. If you want it: the site's pitch and feature cards could mention the collisions.

## Before (2026-12-07): Throw is built and reviewed (it went out in 1.5.0, above)

Your goal: a "throw a body at a planet" tab in free flight, run by Universe Sandbox's physics ("do not stop until
the feature is fully complete"). It is complete and went out in version 1.5.0. The run's detailed notes (every step,
review and decision) moved to `docs/progress-archive.md`, "Throw: the build's notes".

- **How to use it:** `docs/manual.md`, the "Throw" section. In free flight press Universe Sandbox (named Throw until 1.5.0), pick what to throw (rock,
  iron, ice by size; a star, white dwarf, neutron star or black hole by mass), aim at a body, click. Up to four
  collisions at once; Reset puts everything back, and so does leaving the star system.
- **What was built:** Universe Sandbox's physics ported one to one (`crates/se_core/src/usim`), with its known bugs
  fixed behind switches; the planet's ground really changing (craters you can walk into, heat glow, lava, trees and
  towns gone and coming back, hot patches on gas giants); fragments, gas, glow marks; thrown stars that light the
  scene, supernovae, the black-hole lens; the collision sound and camera shake; the hero, Skate 3, the Sidewinder
  and waypoints coping with a planet that moves, shrinks or is destroyed; the release package carrying its files.
- **How it was checked:** every piece had its own review; two final reviews of the whole feature; a last check on
  the release exe (all eight points pass). 388 physics tests and 909 game tests pass. Started exactly as Universe
  Sandbox's own recording of a Moon-sized hit starts, the game gives 1,506 fragments (its 1,595) and Earth's
  surface at 1,728 / 1,776 / 1,812 K (its 1,730 / 1,789 / 1,825 K).
- **Speed at your settings** (3440x1440, Ultra clouds, release exe): 4.4 ms a frame with no collision (Throw costs
  nothing then); 6.4 ms around a Moon-sized impact; 7.0 to 8.9 ms an hour after; 10.5 ms with four collisions; the
  very first throw takes one frame of about 25 ms. The goal of adding at most 3 ms a frame is not met after an
  impact (the physics runs on the main thread); every scene holds 60 fps.
- **Things to know** (each is in the manual and in `docs/spec-throw.md`; all are Universe Sandbox's own behaviour
  unless said):
  - Results change with the time speed. At 100,000x and more a collision is coarse; slower is finer.
  - A rock thrown from far speeds up as it falls: a Moon-sized rock thrown at 10 km/s from 21,000 km hits at
    12.8 km/s. A hard hit leaves a molten planet that sheds gas for a long time; at slow time speeds the puffs pile
    up by the thousand and the frame rate drops (raise the time speed, or Reset).
  - A Moon-sized rock placed in a close orbit breaks up, and in the game's test runs Earth then ended molten every
    time (pieces skimming it). The heat rule is Universe Sandbox's, but no recording of it shows that exact body,
    so how it would end there is not known. You decided on 2026-12-07 to leave it as it is (no switch).
  - A black hole tears a planet into some 1,500 pieces before it arrives; the pieces are flung away at thousands
    of km/s, so at 100x they are out of sight within seconds.
  - A star of 11 solar masses or more cannot be thrown. A white dwarf that is hit takes Universe Sandbox's own
    size (Sirius B's disc grows by half when a collision starts at it).
  - Ours, small: a stretched planet is drawn with its nearest plain shape; Solar System bodies thrown at from afar
    keep a flat simulated surface; glow marks show through clouds; the hero mod's own camera bindings and a
    script's Go To still aim at a body's catalog place; one recorded scene (R4c) parts from Universe Sandbox's
    recording 13 frames early.
- **The package:** `.audit/tools/package_release.sh` now includes Universe Sandbox's files (the zip grows from 827
  to 918 MB); an unzipped package ran a throw by itself.
- **Where things are:** what it does, `docs/spec-throw.md`; how the code is organised and every decision,
  `docs/architecture-throw.md`; the game side's notes, `crates/se_engine/src/throw/CLAUDE.md`; every builder's
  report and every review, `.optimize\scratch\throw_briefs`; the decompile, `C:\Users\liamw\Desktop\us decomp`.
- **Cleaned up:** the run's old test exes, test pictures, a spare source copy and a trace build went to the Recycle
  Bin (about 25 GB). Empty the bin to get the space back.

## Before (2026-12-04): flying up with the arm out points him the way he goes; the arm only past 31 km/s

- **Released as 1.4.1** (yours: "Yes, ship 1.4.1"): the players' zip is `release\Sandbox-Engine-1.4.1-windows.zip`
  (823.7 MiB), a GitHub Release (v1.4.1, the latest), and the Wadeball Mod Collection's entry points at it (version,
  date, changelog). Tested as a player gets it (unzipped outside the project, empty settings folders): it found
  SpaceEngine through Steam, its files beside the exe and all three mods, and a climb with a boost stack raised his
  arm at 40 km/s. All commits are pushed.

Your report (with a video): flying up in the arm-out pose he flew lying level instead of pointing where he went; and
the arm-out pose should only play above "31,000" (read as 31 km/s, 31,000 m/s: a little over the air's limit of
30 km/s, so in air it takes a boost stack; 31,000 km/s would be a tenth of light speed). Under it his arms stay back.

- **The bug:** climbing steeply in fast flight he plays the arm-up pose (an upright clip), and his body for it was
  built from the view: with the view along his way, which fast flight always steers to, that laid him level, his
  head to one side. Now it's the same frame as the other flying poses turned a quarter, so his head and fist lead
  the way he goes, and that turn goes with the pose's half-second blend (on its own clock his spine swung 27 degrees
  off his way for a moment; now 5 degrees, the clip's own).
- **31 km/s:** under it, his arms stay back at every speed and climb (your video, up to 18 km/s, now plays the
  arms-back pose throughout); from 31 km/s (back under 30.5) the arm comes out. The sounds still change at 1.5 km/s
  as before.
- Tried in the game (Earth, a climb at 55 degrees, a boost stack at 41 km/s): arms back to 30 km/s, then the arm
  up, his body on his way to 0.0 degrees, a side picture shows him head and fist first along his heat trail. Above
  about 60 km on Earth (8.7 km on the Moon) the view keeps no horizon, so a climb counts as level and it's the arm
  ahead instead (as before). 727 tests pass. Not tried: your planet from the video, your 3440x1440 screen.
- The checker found the turn could come back for a moment when a punch or a clap started after the arm-up (it shared
  the animations' fade clock): it has its own now, tested. Left as is: stopping straight out of the arm-up (Z, X, or
  S twice at speed) leans him back a little for a third of a second as he straightens into the hover.

## Earlier (2026-12-01, later): a faster run, a polished super run that breaks the sound barrier, the keys in a corner

- **Released as 1.4.0** (yours: "update my wadeball mod collection website with the game update and push to github"):
  it has this and the Garry's Mod walk and run below. The players' zip is `release\Sandbox-Engine-1.4.0-windows.zip`
  (823.7 MiB), a GitHub Release (v1.4.0, the latest), and the Wadeball Mod Collection's entry points at it (version,
  date, changelog, and its credits name Garry's Mod for the walk and run). Tested as a player gets it (unzipped outside
  the project, empty settings folders): it found its files beside the exe and all three mods, and a super run reached
  Mach 1.64 with the dust. All commits are pushed.

Your goal: a more polished super run (Shift held, W twice), a faster basic run (he has superpowers), the same sonic
boom as in flight and dust kicking up behind his feet when he runs past the speed of sound, the on-screen keys out of
the middle of the screen, and running and super running going smoothly into flight with Space.

- **Faster run:** the run is 9 m/s (was 5) and the sprint 15 m/s (was 11). The Garry's Mod clips play up to 2.5 times
  their own pace (was 2), so his planted foot still keeps pace (about 3.5 % slide in Kansas, as before).
- **Super run:** up to 550 m/s (Mach 1.6 at sea level) in about 3 s, from any speed. It used to be 80 m/s, reached in
  7 s, with a boom at its start (at 0 m/s) and a 40 s skate to a stop when let go. Now the mouse steers it in smooth
  turns, letting go stops him in under 2 s, he leans into the speed and banks into turns, his legs pump faster, and he
  runs over the sea while he's fast. Falling off a ledge at speed he lands running instead of cratering to a stop.
- **Past the speed of sound on foot:** the real boom of flight (sound, camera kick, the ring of air, which shows as an
  arch over him), a ring of dust round his feet, and from then on the roar, the buffet, speed lines and the wider view
  that fast flight has. Dust (spray over the sea) kicks up at every footfall from about 35 m/s, bigger with speed and
  past the barrier; it is carried along in his wake, so it streams back past the camera instead of vanishing behind it.
  On airless ground (the Moon) there is dust but no boom or roar: no air.
- **Into flight:** on a super run Space takes off the moment it's pressed, into fast flight at that speed, climbing for
  a moment; the roar and the rest go straight on. Off a plain run a tap of Space now rises to 3 m with W held too (it
  used to dip straight back to skim the ground with his legs dangling), and near the ground a slight downward look
  flies level instead of sinking (Ctrl or a steeper look still lands him).
- **The keys** are a short column in the bottom left corner (they were a line over his feet).
- **Checked** in the game in Kansas (`.optimize/bench/hero_superrun.sh`): 550 m/s about 3 s in, the boom at Mach 1.00,
  a stop from 550 m/s in 1.75 s, the dust from behind and from the side (none of it ahead of him, braking or not),
  both take-offs (off a super run he climbs to about 340 m and holds it; off a plain run 3 m); off the coast at 25 N
  120 E he ran onto the sea at 550 m/s on its surface with spray, and slowing under 60 m/s splashed into the hover. All
  724 engine tests pass, with new ones for the super run's steering. A review found five faults (dust overtaking him
  when he stopped, a hover floor too high, the take-off diving back, a steep slope's slide setting off the super run's
  sound and brake, a plain ledge fall counted as landing running), all fixed and checked again.
- **Not tried in the game:** a super run into buildings or up a steep mountainside, landing running off a ledge, the
  Moon (dust, no boom), your 3440x1440 screen, and any of the sounds (nothing here can listen).
- **Please try:** whether 550 m/s, 3 s to get there and the dust's size feel right (all in `viltrumite/tune.rs`).

## Earlier (2026-12-01): Omni-Man walks and runs with Garry's Mod's animations

Your goal: the Viltrumite mod's walk and run looked clunky; use Garry's Mod's walking and running animations so moving
feels natural, smooth and responsive, without foot sliding.

- **What made it clunky:** the walk, run and sprint were home-made stand-ins (keyed by formulas, waiting for Mixamo
  files that never came), one clip at a time with a hard switch between them, played at a rate clamped so the feet slid
  whenever his speed was off the clip's (and all the time while speeding up or slowing down).
- **Now:** his idle, walk, run and sprint are Garry's Mod's own player animations (`m_anm.mdl`: the walk, the run and the
  fast run, in all eight directions each), retargeted onto his skeleton. In the game they are one smooth blend, as in
  Garry's Mod: by his speed (standing to walking to running to sprinting, no switching) and by the way he moves against
  the way he faces (forward, sideways, backward and between: while he turns, his legs step the way he is really going).
  Each plays at the pace that keeps his planted foot still on the ground; slow, the stride shrinks instead.
- **How:** the Garry's Mod reader learned to read the `.ani` animation files and whole blend grids; a test exports the
  animations from your Garry's Mod install once (the game never reads the install: the result is baked into the mod's
  own `clips.sevc`); the Viltrumite converter retargets them and measures each clip's real stride from its feet
  (Garry's Mod's own numbers are up to a fifth off).
- **Fixed on the way** (Garry's Mod's skeleton differs from his): its animations face a quarter turn from its bind pose
  (he walked sideways); its up axis taken from the bind pose rolled every animation 2.9 degrees (one foot higher than
  the other); its Half-Life "nerd neck" (your word: 33 degrees forward) and its foot shape are no longer copied, only
  their motion; his legs are split otherwise than its, so leg IK now puts his ankles and soles where Garry's Mod's are
  (his planted foot used to rise 3 cm a stride); its scuffing swing foot is lifted clear instead of dipping under
  the ground; and where its walk skims the heel forward along the ground into each step, his foot stays 1.5 cm up
  until it has stopped, so it lands still.
- **Checked:** a new test poses the real model in every gait and direction and measures the planted foot: it keeps
  pace with the ground within 1-3 % up to 7.5 m/s every way, and at the sprint straight ahead. In the game on flat
  ground (`.optimize/bench/hero_walk.sh`, Kansas) the planted foot of a straight walk slides 0.04 m/s (most 0.1),
  the run's and sprint's about 4 % of the speed, standing nothing; side views show the neck upright.
- **Known and left:** setting off and stopping blend in and out of standing over about a tenth of a second (as Garry's
  Mod's own), and setting off sideways he turns on his planted feet (the controls: he faces where he goes). The turns
  on the spot are still the old stand-ins.
- **Controls are unchanged:** he still turns to face where he walks. Full strafing (he keeps facing where you look and
  walks sideways or backwards, as in Garry's Mod) would be a small change, if you want it.

## Earlier (2026-11-30): version 1.3.1 is out, on GitHub and the Wadeball Mod Collection

- **Released as 1.3.1** (your go: "commit the update to github and upload the game to my wadeball mod collection
  website"): the players' zip is `release\Sandbox-Engine-1.3.1-windows.zip` (823.7 MiB), a GitHub Release (v1.3.1, the
  latest), and the Wadeball Mod Collection's entry points at it (version, date, changelog; the live site was checked).
  Tested as a player gets it (unzipped outside the project, empty settings folders): it found its files beside the exe
  and all three mods, and the Sidewinder spawned, was boarded and flew at 160.7 m/s over Venus.
- **New for players since 1.3.0:** the Sidewinder's speed fix and the guide to adding a mod (the next two sections).
  The rest is the code tidy-up, which changes nothing in play.
- **GitHub has everything now:** 33 commits were pushed (it had stood at 1.3.0's).
- **The GitHub page is short** (yours: "it is just so much text on that github page"): `README.md` went from 79 KB to
  4 KB: what the game is, a picture, how to download and play, what's in it, the mods, the main keys, how to build,
  credits. Nothing was thrown away: the old page is `docs/manual.md`, which the short one links to. From now on a new
  feature gets a line in the README at most, and its detail goes in the manual.
- **The workspace was cleaned:** about 6.6 GB went to the Recycle Bin (emptying it is your step): build files no
  current build uses (2.75 GB, checked that nothing needs rebuilding afterwards), the debug build (2.3 GB, it comes back
  by itself the next time `cargo test -p se_core` runs), the refactor pass's before-and-after copies of the game, the
  release test's unzipped copy and the sessions' scratch files. Kept: the game you play, `re/`, `.audit/work`, and the
  three release zips in `release\` (2.3 GB; 1.2.0 and 1.3.0 are still on GitHub, so those two can go whenever you like).
- **Nothing is waiting.** Ideas for later, only if you ask: a scripted flight into a tree (the one part of the
  Sidewinder's flight no test run reaches); taking the ship's air resistance out altogether, as in real Elite.

## Earlier (2026-11-30): a guide to adding a mod, in the game's own files

The user's goal: help new sessions and people who want to add a mod, with pointers in the game's files on how to do it
properly.

- **The guide is `crates/se_engine/assets/mods/README.md`**, beside the three mods' folders (in a player's copy:
  `assets/mods/README.md`; it ships with the game). It says what a mod is here (a folder of files AND code the game is
  built with: there are no drop-in plug-ins), which of the three mods to copy from for which kind of mod, the `mod.cfg`
  format and its rules, every place in the code a new mod is wired in (a table), the rules the code must keep (each one
  learned from a bug), how to test, what to write down, and a "done when" checklist.
- **Where people and sessions are pointed to it:** the top `CLAUDE.md` (a row in "Where the notes are"), `README.md`
  ("Mods"), `docs/notes/assets-and-mods.md`, and the top of `mods.rs` itself.
- **It cannot quietly go stale:** a new test (`the_guide_to_adding_a_mod_points_at_what_exists`, in `mods.rs`) reads the
  guide and fails if a file it names is gone or a function it names was renamed, so whoever changes the code changes the
  guide in the same commit.

Nothing a player can notice changed (a comment and a test in `mods.rs`; the game was rebuilt all the same).

## Earlier (2026-11-30): the Sidewinder flies as fast on every planet as on Earth

The user's report: the ship flew much slower on other planets than on Earth, as if something limited it. The cause was the
air resistance the mod adds (ours, not Elite's): it grows with how thick a planet's air is, and the ship's own flight
computer can only push so hard against it. Over Earth that never mattered; in Venus-thick air full throttle stopped at 27 m/s
where Earth gives 161.

The fix (one rule, `crates/elite-sim/src/air.rs`): air resistance never counts air thicker than Earth's at sea level. So the
ship reaches the same speed on every planet that it reaches on Earth; planets with thin or no air, and Earth itself, fly as
before. The user's words are in the code and the Sidewinder notes, so a later session does not put the old slowdown back.

Checked: a new test flies a minute of full throttle through Venus's air and ends at the ship's full speed (160.8 m/s), the
same as in Earth's air; and one short flight in the real game (about a minute: `sw put Venus 2`, full throttle for 15 s)
reached 160.71 m/s in air of 61 kg/m3, where the old rule gave 26.8. The game the user plays is rebuilt. The mod's speeds
with the landing gear down are still half (that is Elite's own rule, the same on Earth).

Not done, and only if the user asks: taking air resistance out altogether (Elite itself has none; the ship would then be a
little faster on Earth too when boosting).

## Earlier (2026-11-29): the refactor pass's five "later" items, done (still nothing a player can notice)

The first pass (next section) ended with five things "worth a later pass". The user asked for them the same day; all five
are done, six commits (50be523 to 44cf236), none pushed. The game the user plays was rebuilt from the final code.

- **1. The sandbox's three shaders share their lighting.** The props, the weapon in hand and the skater each held the same
  nine lighting lines; they are one function in a new file (`sandbox_light.wesl`). Proof: the same game with the edited
  shaders gives the prop-and-weapon picture bit for bit; the skater's picture differs in 12 pixels by one brightness
  level, and they are the very pixels that differ between two runs of the unchanged shaders.
- **2. The old Shift-ramp flight code is gone.** Slow flight still carried the speed ramp that Shift once had, behind
  switches that were always off. It is removed; its nine tests now test the code that carries the ramp today (W in fast
  flight). Proof: the hero's scripted run is identical line for line; the run pressing every movement key matches in
  state, pose, speed and velocity in all 1,454 rows (his place within 3.4 cm, as two unchanged runs differ).
- **3. The Sidewinder tests open the mod's files in one place.** 33 places built the same path; they are three small
  helpers now. Test code only.
- **4a. The Sidewinder's flight loop is in pieces.** `fly`'s tick loop (365 lines) is seven functions called in order,
  reading the frame's values from one record; `fly` went from 810 lines to 515 and the loop itself to 50. Proof: the new
  scripted flight below gives the same 7,378 trace rows to the last digit and the same log line for every frame after
  boarding; the older scripted flight matches in every column but speed, within 0.003 m/s as before.
- **4b. The end of the hero's frame is in pieces.** Five stages of `hero_move` (his body's turn, the clips, the cape, the
  camera, the air and the readout) are functions; it went from 670 lines to 471. Proof: his scripted run identical line
  for line; the every-key run flown four times with each game. One frame's velocity printed a different last digit at
  first (-146.2200 against -146.2201); more runs showed the unchanged game alone gives three different last digits on
  that frame, so it is noise, and the testing notes now say so.
- **5. More tests that catch one side of a pair changing alone** (12 new): the ground's own records, the clouds' whole
  shadow record, the terrain generator's, and all of the scatter's (trees, buildings, the probe). The scatter's records
  needed a second kind of check, byte by byte, because they are laid out by a different rule. Each new test was seen to
  fail when its shader was changed alone (16 one-sided edits).
- **A new scripted Sidewinder flight** (`.audit/tools/proof/sw_cruise_proof.sh`) was written to prove 4a: it lands, lifts
  off, crashes, charges the drive, flies supercruise, glides at Earth and Jupiter and makes an emergency drop at the Sun.
  It repeats exactly from run to run (7,378 trace rows, about 17,000 log lines), which makes it the strictest flight test
  the project has. What it does not reach: flying into a building or a tree.
- **Checks:** se_engine 721 tests (+3), se_core 524, elite-sim 83, all passing; the release game rebuilt.
- **The independent check** (the checker read all six commits against the old code, block by block): passed, nothing
  found that changes what the game does. One small note, fixed: the new byte-by-byte test helper skipped any field whose
  name began with "pad"; it now skips only real padding names, with a test.
- **Not proven by a run, only by reading** (the moved text is identical): the ship hitting a building or a tree,
  supercruise's "closing too fast" stop (it cannot be flown at a planet: the speed cap prevents it), a gas giant's
  floor, and a jump to another star.
- **Worth doing next, if anything:** a scripted flight into a tree or a building, so `town_hits` has a run of its own;
  the weapons' small repeated helpers and the Sidewinder's hull areas, left out of both passes as too small to matter.

## Earlier (2026-11-29): a refactor pass (17 changes; nothing a player can notice)

- **What it was for:** making the code easier to build on, with no change to gameplay, pictures, sound, physics or
  saved files. Three analysts read the sandbox (with the Mods menu and the Skate 3 glue), the Sidewinder mod and the
  Viltrumite mod. All 22 of their findings held up; 17 changes were made from them, one commit each (b1a791e to c9ea67c,
  and e7b83a2 for the test tools), none pushed.
- **What changed:**
  - **New tests that catch one side of a pair changing alone** (11 tests): the records and numbers the shaders repeat from
    the Rust code (the Sidewinder's 142-bone palette, which is in two shaders, its 96 lights, its shadow, beam and scene
    records; the hero's frame, light and effects records), the hyperspace tunnel's copy of the tone curve, every sound
    name the sandbox plays against the list the pack tool ships, and the flying ship's solid boxes against the walker's.
  - **Written once where it was written several times:** the weapon count, the mods' code names, three sound numbers,
    the cursor-lock rule (hero, walker, pilot's seat), writing a value to the graphics card in place, small helpers of
    the hero's, the props', weapon's and skater's pipeline set-up and bone palette, and a building slice's corners.
  - **The light code that the sandbox, the skater and the Sidewinder borrow from the hero** is a file of its own
    (`viltrumite/light.rs`), and the hero uses the same light probe they do.
  - **Big pieces cut down:** the weapons' 538-line function is one function a weapon; the Sidewinder's `fly` went from
    1,000 lines to 810 and the hero's `hero_move` from 874 to 670; `sidewinder/mod.rs` from 1,220 to 768 and `voices.rs`
    from 4,416 to 2,092 (their test code moved to files of its own).
  - **Dead code out of the hero:** four values nothing read and one unused number.
- **How each was checked:** a release build and the tests after every change (se_engine 710 passed, se_core 524,
  elite-sim 83), and a comparison with a copy of the game from before the pass:
  - With the mods off, the bit-exact pictures are unchanged (the town by day and by night identical).
  - The sandbox's pictures of a prop, the pistol and the skater are identical pixel for pixel, and a run using every
    weapon logs the same 105 lines (every sound, the ammunition, three barrels' places to the centimetre).
  - The real cursor's locks and releases through the menu, walking, the hero and the seat: the same 22 lines.
  - The hero's scripted run gives the same motion log line for line.
- **Two checks are not exact, and can't be:** the Sidewinder's scripted flight matches in every column but speed, which
  differs by up to 0.004 m/s (flights by the unchanged game differ from each other by up to 0.005); the hero's run
  pressing every movement key matches in state, pose and speed in all 1,454 rows, with his place up to 3 cm off on a
  few rows (again less than two runs of the unchanged game differ).
- **Left out, and why:** the three sandbox shaders' identical lighting lines (no way to prove it then; there is now,
  see below); one "first enable" for all mods (they log different things); the lock-on's way worked out twice in
  `hero_move` (the two copies read different values under the same names, so merging could change what he does); the
  tick loop inside `fly`; the old Shift-ramp flight code no key reaches (nine tests run through it and some also cover
  live code). Nothing had to be undone.
- **The independent check** (the checker read all the commits): passed, with no change to what the game does found, and
  four small notes, all fixed in one more commit: a comment that named only one of a function's two callers, two shader
  comments that still named the light code's old file, the hero's record test now also compares the three ground records
  his record holds inside it (the atmosphere's, the light's, the eclipses'; each seen to fail when its shader is changed
  alone), and the sound-name test now reads files with either kind of line ending.
- **Worth a later pass** (all five done the same day: the section above)**:**
  1. The three sandbox shaders' lighting lines into one shared module: the new repeatable sandbox pictures can prove it.
  2. The old Shift-ramp flight code, once its tests are moved to the code that replaced it.
  3. The Sidewinder tests' file loader, written out about ten times.
  4. `fly`'s tick loop (365 lines) and the rest of `hero_move`: these need a design, not a move.
  5. The same shader-tie tests for the rest of the ground's records (the planet's own, the clouds' shadow) and the
     scatter's.
- **New for whoever works here next:** `.audit/tools/proof/` has the scripted runs used above, and
  `docs/notes/testing.md` ("Proving a change changed nothing") says what each one repeats to. A copy of the game from
  before the pass is in `.optimize/scratch/refactor/base` (scratch: it can go to the Recycle Bin).

## Earlier (2026-11-29): the project notes split up

- **CLAUDE.md is now short (130 KB to 15 KB)**, so every session starts with far less to read. Each area's rules and
  gotchas moved word for word into a notes file of its own: `CLAUDE.md` files in the sidewinder, skate, sandbox,
  viltrumite, scatter and volumetric_clouds code folders (these load by themselves when a session works there) and
  `docs/notes/` (rendering, testing, assets-and-mods). The top file's table says which to read for what. A script
  checked that every line of the old file is in exactly one place. No game code changed.

## Now (2026-11-26): version 1.3.0, with the Sidewinder mod and the sound fix

- **Released as 1.3.0** (your go: "clean workspace and carry on with uploading to website"): the players' zip is
  `release\Sandbox-Engine-1.3.0-windows.zip` (823.7 MiB), a GitHub Release on liamwade21-lab/Sandbox-Engine, and the
  Wadeball Mod Collection's entry points at it. Tested as a player gets it (unzipped outside the project, empty
  settings folders): the Sidewinder spawned, boarded and flew with Elite's cockpit screens.
- **A player's sound cut off for good while hitting things with the crowbar: fixed** (commit 8200513). The sound
  library (rodio) froze the sound for about ten seconds at a time on PCs whose Windows output is set to 176.4 or
  192 kHz, whenever a sound played at a random pitch; keep swinging and it never came back. The game now changes a
  sound's pitch itself (`pitched_audio.rs`) and never hands the library a speed: the sandbox's sounds, the Omni-Man
  mod's and the Skate 3 mod's. The worst case (the crowbar's own hit sound at 192 kHz) took about 10 s of work before
  and takes about 0.003 s now. Checked by an independent reviewer. Tests: the whole workspace in release: 2,526 passed, 1 failed (the known one in the untouched Skate 3 copy), 215 ignored.
  Nobody can listen in a test, and this PC's output is not 192 kHz: the proof drives the sound library directly at
  192 kHz. Players on an older version can set Windows' output device to 48000 Hz as a workaround.
- **Your question about a player stuck at 60 fps until they changed to 1440p: nothing changed, an answer only.** Most
  likely VSync following their screen (many 4K screens run 60 Hz at 4K and 120 Hz at 1440p; or a frame just over 8.3 ms
  at 4K halves 120 to 60 with VSync on), not the 60-a-second cap the game has while its window is NOT in focus (that
  cap does not care about resolution). What I would change if you say so: stop capping the game when its window is out
  of focus (Bevy's `WinitSettings`), and log the screen's refresh rate and the VSync mode at start so a report can be
  told apart. CLAUDE.md's note on 16.6 ms test segments now names that cap.
- **Known, not fixed:** the Skate 3 mod's rolling sound never starts in test runs (older than this change; not
  checked by ear); the Omni-Man mod's sounds now take 29 MB of memory and a 0.16 s pause the first time the mod is
  turned on; every sound loses up to its last 512 samples in the sound library (as before).
- The workspace was cleaned on 2026-11-26: 11 GB of test pictures and logs and the old test zips went to the Recycle
  Bin (emptying it is yours).

## The Sidewinder mod (2026-11-13 to 26): complete

Elite Dangerous's Sidewinder, spawned from the Q menu's Mods tab and boarded with E: Elite's own hull, cockpit, moving
parts, lights, pilot chair, sounds and cockpit screens, flying by Elite's rules (thrusters, flight assist, boost, pips,
heat, shields, supercruise, the glide, hyperspace). README's "Faulcon DeLacy Sidewinder" has the keys.
- The parked ship is a sandbox prop: Z undoes it, the physics gun moves it. B gets you out anywhere (landed or near
  the ground the ship stays; higher up or in space it goes and you are in free flight).
- The finished work's detailed notes are in `docs/progress-archive.md` ("The Sidewinder mod, finished sections"); the
  plan and every step's Build log entry are in `docs/spec-mods-sidewinder.md`; the designs in `ARCHITECTURE.md`.
- **Left as it is (you said the mod is complete):** the gunsight's and the planet HUD's own Elite screens are not
  drawn (the plain readouts stand in); the FSS screen scans nothing; the cargo hatch has no sounds or lights of its
  own; on sloping ground the parked ship sometimes creeps a few centimetres every ten seconds; a ship spawned seconds
  after the game starts can pop and tilt while the ground loads; the skater passes through the parked ship; a few of
  the flight's numbers are stand-ins (orbital cruise's zone numbers, the strict trace gate's last 10 rows of 18,344).
- **Yours, if you ever want them:** fly it with a pad and say how it feels against Elite; one hyperspace jump in
  Elite's Sidewinder gives the fuel line the mod's jump cost is checked against.

## Current state (2026-11-14)

- **The Sidewinder mod, where it stands** (`docs/spec-mods-sidewinder.md`, its Build log has each step's report):
  - Done: 0.1 (meshes read, G1 passed), 0.2 (textures and sounds read), 0.3 and 0.4's meshes (the in-game hull and cockpit
    are not in the open files; the ship is drawn with Elite's own simplified Sidewinder, matched to your top screenshot, and
    stand-in gear and cockpit), 0.10 (the flight rules found in the exe: `docs/elite-flight-model.md`).
  - Also done (first cut, committed bfd4fed): 1.1 (spawn from the Q menu's Mods row, the parked ship solid to walk round),
    1.2/1.3 (E to board, the seat, flight by Elite's rules, landing, B to get out), 0.11 (the second exe study: G2 passed).
  - Done since: the exe studies A20 (distributor, heat, fuel), A21 (shields, landing), A50 (frame shift drive), their rows in
    `docs/elite-flight-model.md`; measuring session 1 (step 0.8's shakedown: keys, pips, gear, flight assist and the mouse
    reach the game; the HUD's speed is readable: 161 m/s at full throttle, the mod gives 160.6).
  - Done since: the Phase 0-1 checker's findings fixed (a ship flying when the mod went off hung solid in the air: now it is
    lost, as the spec says; the port's keys no longer act while seated; the clock runs at real time while seated; Elite's
    touchdown rule with the gear's feet; a crash on a damaged file); the cockpit recreated in Blender from your three cockpit
    shots and now drawn in the game (its shape lines up with your pictures; its colours are a guess and look pale in Earth's
    daylight: step 4's materials). Checked in a test run: lost in flight, touchdown at 0.7 m/s, out beside the ship.
  - Measuring session 2 done (12 runs, nothing went wrong) and its speed runs fitted: the ship's acceleration (44.85 m/s^2 at
    4 pips, 43.42 at 0), braking (30.26), lateral (30.23), reverse and side speed shares (0.6, 0.8), flight assist's time constant and the jerk
    limit are now measured numbers (grade D), close to the community's; the throttle rate comes from the HUD's throttle
    marker. Every run replays at about 0.5 m/s rms, but the fast changes just after a key are up to 3.5 frames out, so the
    strict gate is not passed yet (the open item). Rotation at rest measured too (yaw 7.7 deg/s; pitch caps at 17.6); the
    FOV setting 56.249 is vertical. Step 2.1 (pips, capacitors, boost) is in the game (first cut).
  - Also in the game now (first cuts): heat, shields and hull (a hard crash breaks them; a hull at zero destroys the ship
    and sets you down), fuel (the burn at Elite's own idle rate, 0.42 t an hour; the restock fills it), and a flat HUD laid
    out from your screenshot (radar, heat, speed and throttle, shields and hull, pips, fuel, the indicators). The turn
    rule is now the exe's own (read off its code), and the turn rates at rest pass the gate.
  - Also in: the lasers (U hardpoints, left button fires; beams to the horizon), and supercruise (J charges 15 s, then the
    speed builds by the exe's gravity-well rule: from Earth's surface 78 c after 25 s, 215 c after 35 s; J drops out). Its
    numbers are stand-ins until a supercruise measuring session.
  - Sounds: none of the Sidewinder's sounds is among Elite's open sound files (an agent searched all 245,156); speaker
    recordings with Elite's music off are a fallback source (grade E).
  - Also in: the glide (6.2, first cut): diving at a planet in supercruise hands over into Elite's glide (the exe's rules,
    study A60; its numbers are stand-ins until a planetary approach is measured), ending in normal flight a few km up.
    Flown at Earth: a -35 degree dive glided from 20.6 km to 6.5 km; a -61 degree one ended at once, too steep.
  - Also in: hyperspace (5.3, first cut): T targets the star ahead within jump range, J charges (15 s) and counts down
    (5 s), the jump takes Elite's fuel, a tunnel of 13.5 s (measured from your journals) while the port loads the new
    system, and the ship arrives in supercruise facing the star. Flown Sol to Alpha Centauri (SpaceEngine calls it "ALF
    Cen"; T or `sw target Rigil Kentaurus`) and back. Stars (5.4): their heat grows inside two radii, an emergency drop
    at 1.05 radii, overheating damages the hull and can destroy the ship.
  - Also in (ours, not Elite, step 6.3): real air's drag in thruster flight (Venus's thick air holds the ship to 27 m/s),
    and gas giants flown down to the port's floor 200 km under Jupiter's clouds. Hot air's heat is left out (Elite's rule
    for it was not found).
  - Also in: the side panels (4.2: 1 the Navigation list of bodies and stars in range, 4 the right panel with modules you
    can switch off, the ship's functions and its status; Q/E tabs, W/S rows, Space select, Backspace close) and the planet
    HUD (4.3: altitude, vertical speed, heading, pitch and roll near a body; DISEMBARK (B) when landed). Flat, not Elite's
    holograms.
  - The check of steps 4.2 to 6.3 (checker 3) failed on one serious bug, now fixed: a fast supercruise dive could jump past
    the glide's entry into the ground (now Elite's swept test stops it, with an emergency drop when too fast); also fixed,
    the HUD's roll past 90 degrees, hyperspace's alignment now at the charge's end as Elite has it, and smaller things.
  - Phase 7: 7.1 (the pad's table test; the pad flight is yours), 7.2 done (the mod costs 0.35 ms a frame seated at your
    size; never spawned it changes no picture; the test release `release/Sandbox-Engine-sidewinder-test-windows.zip` works
    from a fresh folder). 7.3: the final check of the whole mod failed on one bug, now fixed: the flying ship went through
    buildings (now it hits them, and trees); also built, the spec's 60 s fallback for a tunnel that never loads, and
    `sw trace`. What isn't built is said in the Build log (sounds, the canopy and life support, the cargo scoop and lights,
    orbital cruise, Elite's holograms and tunnel).


- **The Sidewinder mod's earlier notes** (installs, step 0.1).
  - **Step 0.1 done (go/no-go G1 passed):** the game can now read Elite's open 3D mesh files
    (`crates/se_core/src/elite.rs`): 21,896 of 22,008 read, 215 million triangles; 300 of them drawn as contact sheets look
    like real things (ships, a helmet, a wine glass, rocks, station parts). The meshes' size in metres and their names
    are still unknown.
  - **Installs:** REA 6.7.0 (`npx rea-agents setup --client claude_code`: an MCP entry in `~/.claude.json`, backup
    `~/.claude.json.rea.backup`, and the skill `~/.claude/skills/reverse-engineer-anything`). ffmpeg 8.1.3 (the BtbN build
    ffmpeg.org links to, `ffmpeg-n8.1-latest-win64-gpl-8.1.zip`) in `C:\Users\liamw\tools\ffmpeg` (for step 0.8). Ghidra
    12.1.4 and JDK 21 were already in `C:\Users\liamw\tools`.
  - **Also built:** `crates/elite-sim` (the ship's numbers with their sources, jump fuel and range: your journal's 8.149506 ly
    matched; the trace format and the gate), the `.binds` reader (Elite's default keys read from its own file) and the
    mod's model format `.edm` (`se_core/src/elite_asset.rs`). Ghidra has analysed Elite's exe (143,913 functions).
  - **More installs (by the step 0.2 agent):** vgmstream r2168 (`C:\Users\liamw\tools\vgmstream`) and ww2ogg 0.24
    (`C:\Users\liamw\tools\ww2ogg`), both from their official GitHub releases, for Elite's Wwise sound streams.
- **The Sidewinder plan** (2026-11-13, your request: Elite Dangerous's Sidewinder in the
  Q menu, E to get in, everything as close to Elite as can be proven). Your
  answers are in its Decisions log. The data files use opaque names, so models, textures and sound recordings need to be
  matched to the Sidewinder by their contents. You bought the
  stock Sidewinder on 2026-11-14 (its journal `Loadout` is in the plan: gimballed lasers, 42.9 t, 8.15 ly); leave it stock. The survey's tools and data are in
  `re/elite/` (out of git).
- **The Skate 3 mod is complete** (the user, 2026-11-13, after trying 1.2.0: "the mod is now complete"). The workspace was
  cleaned the same day: unused build files, the debug build, the upstream reference build (`re/skate3/src/target`, made again
  by building `re/skate3/oracle`) and the 1.1.0 zip (still on GitHub) went to the Recycle Bin.
- **The Skate 3 mod now runs the Rust port's own simulation** (the user, 2026-11-13, after playing the first version: "the
  physics need to be byte for byte ported"; the push looked like tapping, tricks were missing, no score). `crates/skate-sim`
  is upstream `skate-game`'s per-tick simulation copied verbatim (2e16697; `UPSTREAM.md` lists every edit, all imports and
  stand-ins). Proven: `oracle_trace`, one scripted 1000-tick run on flat ground, gives the same per-tick hash of every body's
  rates as upstream itself built from `re/skate3/oracle` (identical files). The hand-made physics, clips and tuning are gone.
  Checked in the game (Canterbury, `SE_SANDBOX_SPOT=7`): Skate 3's push strokes (8.6 m/s after 3 s), carving, crouch and
  ollie, heelflip, kickflip, pop shove-its, late flips, landings "Clean", the multiplier (x1.5) and line score in the HUD,
  Y walking off the board (BipedGround), Skate 3's own camera, a 35 s ride with turns while its collision was remade 32 times
  (now at most every 0.3 s, at once when the ground moved; trees are in it since the review), the sounds started from its events (the push sound on every push plant, a held push too: the user found only one
  played while holding; `a_held_push_strokes_again_and_again`). All nine flick keys give their trick in the simulation
  (`every_flick_key_gives_its_trick`). Not checked: a real gamepad and real mouse flicks (only test input), a city's streets
  and buildings at speed, the sounds' loudness. Not there: props don't feel the board (the ground, buildings and trees do),
  grinds (no rails on a planet), the 360 flip has no key (no simple stick path found). The user's own exe is upstream 60efdef,
  an older build (73 of the simulation's files differ from 2e16697, what was copied); they play Easy, which the mod uses.
  Getting on the board costs a 0.3-0.4 s hitch (the simulation loads its files on the main thread).

- **A second mod: Skate 3 physics** (2026-11-13, the user's: "play as a skate 3 skater", the default skater and board, Skate 3's
  own sounds). **Sandbox Engine is GPL-3.0 from now on** (the user chose to copy the Rust port's code: `LICENSE`). Its files
  are in `assets/mods/skate3` (36 MB, shipped: the user's choice), its controls in README "Skate 3 physics".

- **Released 2026-11-13 as GitHub Release v1.2.0** (the user's go: "push to github and release on the wadeball collection
  website"): `Sandbox-Engine-1.2.0-windows.zip`, 640 MB (610.2 MiB), the latest release, made by `package_release.sh` (it holds
  LICENSE.txt and SOURCE.txt since the GPL change). Tested as a player gets it (unzipped outside the project, empty
  APPDATA/LOCALAPPDATA): the Skate 3 mod found its files beside the exe and a kickflip scored. The Wadeball Mod Collection's
  entry points at it (feature card, skate screenshot, changelog, EA and the Skate 3 Rust Engine credited; live and checked).
- **Released 2026-11-12 as GitHub Release v1.1.0** (`Sandbox-Engine-1.1.0-windows.zip`, 621 MB: the exe and its `assets`
  folder; the latest release), and the Wadeball Mod Collection site lists it. Before the push GitHub's 100 MB limit meant
  Garry's Mod's pack had to become ten files of at most 90 MB (`assets/gmod/`), and the 17 commits not yet pushed were
  rewritten so the old 518 MB file was never in them (their hashes changed; nothing published was rewritten).
- **The project moved to `C:\Users\liamw\Desktop\Sandbox Engine`** (2026-11-12, the user's: the version 2 folder had grown
  bloated). A git clone of version 2 (history included, its GitHub remote kept) plus `re/` and `.audit/work`; the build files
  (`target`, 4.8 GB) and test pictures stayed behind. The test scripts point here. Release zips go in `release/` (out of git):
  `release\Sandbox-Engine-1.1.0-windows.zip` is this state, made here.
- **The exe holds only code; everything else is in an `assets` folder beside it** (2026-11-12, the user's: the exe smaller and
  the big files in the game's folder, for every file that isn't SpaceEngine's). A player's download is now `Sandbox Engine\`
  with `spaceengine-rs.exe` (92 MB, was 197 MB with the assets built in) and `assets\` (shaders, textures, models,
  Megaton Rainfall's files, the mods, and Garry's Mod's packs in `gmod`); the zip is 621 MB. Nothing is unpacked to `%LOCALAPPDATA%` any more
  (`build.rs` and `embedded_assets.rs` are gone). The exe without its assets folder stops with a message saying where the
  folder belongs.
- **Garry's Mod's files ship with the game** (2026-11-12, the user's: only SpaceEngine is read from outside). Every file the
  sandbox uses (all 4,963 props of the stock spawn lists with their textures and collision, the weapons' models, the sound
  scripts and the 420 waves it plays, the spawn lists, the menu's 51 backgrounds shrunk to 1920x1200) is one pack,
  `crates/se_engine/assets/gmod/` (21,070 files, 1,084 MB deflated to 518 MB, in pieces of at most 90 MB by kind so GitHub
  takes them), read a file at a time from disk. Garry's
  Mod's install is never read while the game runs (only the pack tool `copy_garrys_mod` and the gmod tests read it); without
  the pack or with `SE_GMOD=0` the plain props and sounds remain. The pack tool reads everything back from the new pack and
  matched the install file for file.
- Both checked: a test run in the project (crate, drum, gravity gun, the Q menu's icons), `SE_GMOD=0`, and the release zip
  unpacked outside the project with empty APPDATA and LOCALAPPDATA (the pack, Megaton Rainfall's files, the mod and the
  shaders all read from its `assets` folder; nothing written to LOCALAPPDATA). A release build takes about 10 minutes again.
  Possible next step: a smaller pack (fewer props or smaller textures) if 518 MB is too big to share.
- **The gravity gun's and physics gun's beam no longer draws over the gun** (2026-11-12): the beam is a flat line on top of
  the picture, so it is now left out wherever it lies over the gun's own outline (the view model's triangles as posed this
  frame, `weapons.rs` `gun_outline`, `beam_start`): it appears where it comes out from behind the gun. Checked with the
  gravity gun; test pictures don't show the physics gun's beam even uncut (a capture quirk), so that one is yours to try.
- **Your three changes of 2026-11-12** (one commit each):
  1. **Omni-Man is silent in space** (your new D12): every sound of his fades out as the air thins (from 100 Pa down to 1 Pa) and
     is fully silent in orbit and on airless ground. Checked by the logs (every sound at 0 in orbit and on the Moon, Kansas as
     before) and by recording the speakers: nothing at all in orbit, his sounds as before in Earth's air.
     A sound already playing when he leaves the air (a boom, then up to orbit) fades out too (a follow-up commit, recorded).
  2. **No heat bar, no heat glow on Omni-Man:** the readout's Heat row is gone and his body no longer glows orange to white in fast
     flight; heat is still worked out (the roar, the plasma shell round him and the trail still follow it). Checked with pictures of
     a fast low flight before and after, the heat table, and the mod-off picture (unchanged). The plasma shell round him (from
     3,500 K) stays: your decision, 2026-11-12.
  3. **A main menu like Garry's Mod's** after the loading screen: one of your screenshots fills the screen and slowly zooms
     and changes (Garry's Mod's own backgrounds if you had none, plain dark without either), "Sandbox Engine" top left, Play,
     Mods, Options and Quit down the left (lit under the mouse, with Garry's Mod's hover and click sounds), a thin bar along
     the bottom. Esc while playing brings it back with Resume on top; Play then puts you back on Earth on foot. The world loads
     behind it, so Play is instant. Checked in test runs (every entry, Esc as walker, hero and in free flight, Esc with a
     ship flown still leaves flight, no Garry's Mod, no screenshots) and once as a player would: the game started normally,
     clicked and keyed with real Windows input (Play, walking, Esc, Esc held, Resume, Options, Quit).
     The independent check found map labels, orbits and the port's other windows drawing over the menu: now hidden while it
     is up and back after. Not done: the Settings window opens at its usual top-left place, over the menu's column; not
     tested: the window losing focus with the menu up, Play while a spacecraft is flown, how the sounds feel by ear.

- **The sandbox (2026-11-11): the game now starts on Earth's ground in first person, like Garry's Mod.**
  - **What works (all checked in the game):** it starts on foot in whichever of eight open places has the Sun highest
    (the Serengeti, the Pampas, Salisbury Plain, Kansas...). You walk, run, jump and duck at Garry's Mod's own speeds
    (200 / 400 / 100 / 60 units a second). Holding Q opens the spawn menu and letting go closes it: Garry's Mod's own spawn
    lists with a picture for every prop (4,963 props), a Weapons tab and a Mods tab. A click on a prop spawns it where you
    look; Z undoes it. Props fall under the planet's own gravity and rest on the ground (9.79 m/s2 on Earth, 1.63 on the
    Moon, where a jump goes 4 m up), you can push them by walking into them and stand on them. Six weapons with Half-Life
    2's sounds: crowbar, gravity gun, physics gun (carry, turn with E, freeze with the right button), pistol, SMG,
    shotgun. Half-Life 2's health and ammunition display. Clicking **Viltrumite powers** in the Mods tab plays as him;
    clicking **Yourself** comes back. V switches the old free flight on and off (and nothing else: photo mode is now B).
    A fall from 480 m lands on the ground and costs 10 health.
  - **Garry's Mod's files** are read from your install while the game runs (nothing copied, nothing changed there).
    Without Garry's Mod (a friend's PC) there are six plain props and plain sounds instead.
  - **Your second round (2026-11-11: "get the feel and sound, fix the weapon models, buildings/trees solid"), all
    checked in the game:**
    - **Weapons:** what you hold is now Half-Life 2's own first-person model with its hands, playing its own
      animations (draw, fire, reload, the shotgun's pump, the crowbar's swings, the gravity gun's prongs opening on
      what it can lift), with Half-Life 2's bob, sway and recoil and its firing rules. At night in a town the street
      lamps light it.
    - **Buildings and trees are solid:** walls and trunks stop you, bullets and props, and roofs hold you (checked in
      New York and in the Pampas). It uses the Viltrumite mod's list of nearby buildings, asked for round you. Found
      and fixed on the way: after a jump to another continent a town's near buildings and trees never appeared.
    - **Sound:** every sound is played as Half-Life 2's own sound scripts say (which recordings, how loud, what pitch),
      and the surface you walk on or hit decides the sound (grass, concrete in town, wood, metal). I recorded what the
      speakers play and measured it, which found two real faults, now fixed: sounds in the world came from the wrong
      ear (left and right were swapped), and the SMG's shots piled up to the loudness limit (in Half-Life 2 each shot
      cuts the last one off). Nothing clips at your volume setting; a barrel dropped on your right is louder on the
      right.
  - **Things not done:** props have no shadows; you walk on the sea; props more than 60 m away freeze until you come
    back; a tree is solid as its trunk only; no enemies, so the weapons only push props; no decals where bullets hit;
    without Garry's Mod the weapons are plain shapes.
  - **For you to judge:** how it feels in your hands. The rules and numbers are Valve's and the sound is measured,
    but only you can say whether it feels like Garry's Mod: the mouse's speed (its default), the eye height (Source's
    64 units: 1.22 m), how loud steps are next to guns (Half-Life 2's own ratio: steps are quiet).
- **Version 2 (this folder):** a copy of version 1 (`C:\Users\liamw\Desktop\Space Engine Recomp`)
  made on 2026-11-02, with its git history, for better visuals, add-ons and the like. It has its own
  settings folder (`%APPDATA%\SpaceEngine-rs-v2`). Still to decide: its own window title / exe name.
- **Sharing with friends (2026-11-07, fixed for other PCs 2026-11-09):** the first time it starts, it finds SpaceEngine
  through Steam (or asks for SpaceEngine.exe) and accepts it only if Steam installed it for an account that has signed in
  on that computer (`ownership.rs`; README, "The ownership check"). Every later start checks it again silently. The
  loading screen is only "Sandbox Engine Loading..." on black.
  - **Release 1.0.0 was black on other people's PCs:** the exe read its shaders, textures and models from this project
    folder, which only exists on this PC. **Since 1.0.1 everything the game needs except SpaceEngine is built into the
    exe** (shaders, textures, models, Megaton Rainfall's files, the Omni-Man mod: the user's decision of 2026-11-09). On
    a player's first start it unpacks them (about 115 MB) to `%LOCALAPPDATA%\SpaceEngine-rs-v2\assets`. The exe is
    197 MB; the download is a zip with just the exe in a `Sandbox Engine` folder, made by
    `bash .audit/tools/package_release.sh 1.0.1 OUT_FOLDER`. Tested 2026-11-09 from a fresh folder with blank AppData:
    unpacks, finds SpaceEngine through Steam, Earth draws, the mod loads. (Since 2026-11-12 the assets are a folder beside the exe instead: see the top.)
  - Released 2026-11-09 as GitHub Release v1.0.1 (`Sandbox-Engine-1.0.1-windows.zip`, 76 MB; the latest release),
    with the user's OK. The website's Download button is the other session's job.
- **Volumetric clouds and weather: mostly done (the user, 2026-11-04).** On High and Ultra the planet
  you are at has 3D clouds at every height (SE's flat clouds only beyond 40-60 radii, cross-faded):
  cumulus heaps and veils in SE's own cloud patterns, ground shadows, weather that changes with the date
  and a live weather simulation, rain, snow, lightning, fog and dust. Gas giants have volumetric decks
  under their cloud tops (hot ones glow). Plans: `docs/spec-volumetric-clouds-weather.md` (the first,
  10 steps) and `docs/spec-clouds-v3.md` (the second, from the user's Flight Simulator reference: steps
  1-6 and the gas giants done). How it works and what must not be undone: CLAUDE.md's gotchas. The
  step-by-step history and measurements: `docs/progress-archive.md`.
  - Cost at Ultra 3440x1440: 1-2.5 ms on the user's planets, 1.0-1.5 ms in Jupiter's decks.
  - Left for later: HD screenshots, skybox export and the projection modes still show SE's flat clouds
    (first plan, step 9); tuning (step 10): a full overcast is smooth from low orbit, Earth's cloud map
    is soft up close (SE's map is about 10 km a pixel), storm-track storms are too evenly spaced and
    alike, lightning from orbit is a pinprick, rain near the camera falls straight down whatever the
    wind, a few dark specks at some cloud edges from orbit; storms built from parts (second plan, step
    7); gas giants' own storms (SE's spots and cyclones are only in their colour). The detailed ground
    shadows reach about 40 km round the camera (a gentler average beyond).
- **Roads on steep ground (2026-11-06):** streets and arterials are cut level across into hillsides, with
  banks either side and the buildings and trees following. Picture checked on a hilly planet; Earth's
  map data is too smooth to show it. Accepted: objects may be off by up to 2 m at 1-2 km on the first
  levelled level, and road middles by up to 0.4 m near a cube face's corners.
- **Street furniture and 3D cars (2026-11-06):** within 250 m at Ultra (150 High, 100 Low) towns of level 2
  and up have Megaton Rainfall's lamps, benches, bins, hydrants, traffic lights and 14 kinds of car, driving
  the ground's own traffic with their lights on at night. Left as it is: cars pass through each other at
  junctions and ignore the traffic lights (their places are a hash of the clock, which is why they cost
  almost nothing), country roads keep the flat painted cars, level 3's future cities get the same modern
  furniture and cars, and domed colonies keep the flat ones. Very steep test towns show road markings
  stretched down the banks between roads.
- **Speed (Ultra 3440x1440, the user's settings are Custom: no MSAA, solids 85% of 1080):** the ground
  is the biggest cost near a surface (14-16 ms on the user's planet RS 8514-3620-1-7-69 1, was 21-25);
  then the volumetric nebula when a planet sits in one, and the biome detail textures with 4x MSAA.
  The slowdown only a restart cleared is fixed (2026-11-06, the user's planet RS 8514-495-4-971-146 2
  fell from 80 to 40 fps): wgpu's work per pass grows with the most GPU buffers and textures ever alive
  at once, and exploring reached 44,600 buffers. Now about 10,200 and 5,300 textures (one uniform per
  ground material, flat cloud shells only where they are drawn, a tighter node cache). Measured with roads,
  street furniture and cars all in (5 rounds of trips, `session_explore.sh`): the main thread stays at
  2.6-3.3 ms on that planet, 5.2-5.8 ms over New York (it reached 9.9 ms before) and 6.1-6.4 ms at street
  level; the peak stays at 10,205 buffers. The street objects cost nothing measurable (15.6-16.3 ms with,
  15.7 without). Still open: the graphics card's time on that planet reads 8.7 ms or 10.2 ms for the same
  view (not explained yet), memory still grows round by round, and the render graph's time rises from
  3.5 to about 6 ms over the first round. A proposed wgpu-core patch could lower the render graph's cost.
  The ground's shaders are built at start and the loading screen waits for the first view.
  `.optimize/REPORT.md` lists eight further optimization options.
- **Open oddities:** the `surface` dev command sometimes leaves the camera 1 m above the sea instead of
  at the height asked for; one or two log lines "RenderMesh ... cannot be extracted" while the galaxies
  load (nothing visible found); the user's planet 2 spot (25.5 N, 48.2 W) is clear-skied now (a dry
  belt in the weather), which is expected.
- **Earlier milestones:** V1 is `main` at 97094fd, tagged `v1.0` (local only); the 2026-11-01 bug hunt
  (55 fixes, `24c82fb`, list in `.bugfinder/REPORT.md`); the 2026-11-02 optimization (`083e5d7`, details
  in `.optimize/REPORT.md`). The port covers most of SpaceEngine: README.md "Status" and
  `docs/missing_features.md` list what is left.

## Next

- **Mods menu and Viltrumite powers** (the plan, from the user's interview of 2026-11-06: `docs/spec-mods-viltrumite-powers.md`,
  11 steps; what each step did, found and changed is in its Build log; the steps' longer notes in `docs/progress-archive.md`).
  - **Done (steps 1-9, and your controls):** the Mods button and window; Omni-Man drawn and lit like the ground, with a shadow and a
    cape on springs; flight to past light speed, real falling and orbits, walking, running, jumping, landings; sounds by the real air;
    the sonic boom and heating by real physics per planet; craters, dust, punches, the ground punch, the thunderclap, splashes; buildings
    are solid (he stands on roofs and slides along walls; the camera pulls in between them).
  - **Your controls (2026-11-07):** the ones of your own Viltrumite mod (README's Mods table): Space taps to take off or drop and holds
    to charge a launch (a full one breaks the sound barrier), W twice for fast flight and S twice back, W and S its speed, Ctrl dives,
    a full charge past the barrier adds a boost stack (x1.5 and a boom, up to 5), Shift and W twice a super run, the left button a combo
    and a charged punch, Ctrl+Space the super jump. The camera shakes and widens on every boom and launch; his sounds are twice as loud;
    the air rushes past in fast flight and the roar plays past the barrier; a line of keys, a cross and a charge bar are on screen.
    Checked over Kansas: a full ground charge broke the barrier with a boom, a full charge past it gave a boost stack and another boom.
  - **Step 10 (done):** buildings hit hard (35 m/s or more, or a punch) sink into the ground and leave rubble; they come back once he
    and the camera are 20 km away.
  - **Your second round (2026-11-07):** each boost stack now lifts the speed limit near planets with it (30 km/s in air, x1.5 a stack:
    228 km/s at 5); the wind is louder and follows his speed through the air in any flight (the roar file was four times quieter than
    the others: each loop now has its own gain), and a dive roars too; past the sound barrier the view buffets steadily (more with
    Mach and stacks) and faint speed lines run out from the middle of the screen.
  - **Your third round (2026-11-07): the lock-on and a new run.** In supersonic fast flight the left button selects what's under the
    cross (a planet or moon, or a star or galaxy through the game's own pick) instead of punching; G locks on (G again lets go); holding
    W flies him there, faster the further it is (to 10 million times light's speed), the view swinging round to it, easing in to stop
    in a hover 1.5 radii from a planet's middle (10 from a star's). Nothing more than 5 minutes away can be selected or locked on (about
    80 light years). A gold mark shows the target with its distance and time left. Checked: Earth to the Moon in about 10 s (from
    orbit, and from the ground climbing out over the horizon), Alpha Centauri in 34 s, Betelgeuse refused. The run and the sprint are
    new: leaning in, high knees, heel kicked up, a hop between steps, the arms pumping, the planted foot not sliding.
  - **Next:** step 11 (the rest of the spec's checks, the mod-off picture check, costs, notes).
  - **For you to judge (U3):** how it all feels and sounds; every number is in `crates/se_engine/src/viltrumite/tune.rs`. The idle,
    walk, run and sprint are Garry's Mod's since 2026-12-01; the turns on the spot and the first two punches are still stand-ins until you put
    those Mixamo clips in `re/viltrumite/mixamo` and re-run the converter (U1); the mod author's note on reusing assets is still to read (U2).
  - **Known and left:** the uphill foot sinks on slopes over about 30 degrees (no foot IK); with the 3D clouds off his glow and trail
    show through flat clouds; in thin air at high speed the cape can stand up like a flag; deep in Jupiter with the mod off one shade in
    0.2 % of a nearly black picture differs (step 7's fix there).
- **Vegetation and intelligent civilizations** (the plan, from the user's interview of 2026-11-04:
  `docs/spec-vegetation-civilizations.md`). Grass, bushes and forests on planets whose life and climate
  allow them, from orbit to the ground; a new life class, multicellular intelligent life (about 1 in 20
  planets with land life; Earth is one), at four levels: primitive villages, modern cities like Earth's,
  futuristic cities, interstellar (stations, colonized moons, space traffic). Budget about 3 ms at Ultra.
  It reuses Megaton Rainfall's trees, grass, building parts, roads and cars, read from the user's copy
  of that game, built step by step (the plan's Steps table; what each step learned is in its "Build
  log"). Research notes: `docs/megaton-rainfall-vegetation.md`, `docs/megaton-rainfall-cities.md`.
  - **Step 1 done (2026-11-04): the port reads Megaton Rainfall's files** from the user's copy at run
    time: its trees, grass, building parts, props and cars (549 of its 557 models; only animated
    people are left out) and all 587 of its textures. Nothing is copied into the project. Without the
    game the port runs as before and se.log says so.
  - **Step 2 done (2026-11-04): the GPU placement system ("scatter").** Trees (for now MR's tree_0,
    evenly, as a test: `SE_SCATTER_TEST=1` or the dev command `scatter test`) stand exactly on the
    drawn ground of any planet, Earth's flattened shape too, as the ground's detail changes; real
    meshes near the camera, baked pictures (impostors) to 3 km, lit and hazed like the ground (the
    ground's lighting is now a shared shader module; the ground looks the same as before). Cost at
    Ultra 3440x1440 with the test cover: 0.1-0.6 ms; GPU objects stay flat over a session.
  - **Step 3 done (2026-11-04): real vegetation.** Planets whose life includes plants on land (Earth,
    and SE's generated terra worlds with multicellular land life) get forests, copses, lone trees and
    grass, on by default (`scatter off` / `SE_SCATTER=0` to turn it off). Earth's forests come from
    its own map (dark green = forest; fields, steppe, deserts and ice told apart by colour); SE's
    worlds use the ground's own biome rules, so trees stand where the ground is drawn as forest. The
    trees take the ground's colour, the forest floor darkens under them, and past 3 km the ground
    draws the treetops instead, so a forest looks the same colour from orbit to the ground. Grass
    within 120 m, trees and grass sway in the weather's wind. Cost at Ultra 3440x1440 (with 4x MSAA):
    about 1.4-1.7 ms. Left open: Earth's taiga and tropics have broadleaf trees until step 4; the
    treetop pattern is faint under Earth's haze from 3-5 km; no Vegetation setting yet.
  - **Step 4 done (2026-11-04): the tree generator.** Trees are grown from recipes (six crown shapes,
    Megaton Rainfall's bark and leaves, two leaf cards made with the image generator). Earth now has
    spruce, pine and fir in its cold forests (the taiga, mountains), palms on tropical coasts, acacias
    and shrubs on the steppe, MR's broadleaf elsewhere. Each generated planet with land plants gets
    its own 8 species, shaped by its gravity (low: tall and thin; high: squat) and its air (dense:
    wide crowns), coloured by its ground: five such planets near the Sun all look different. The trees
    appear about a second after arriving (their pictures are made then). Cost: 0.6-1.1 ms.
  - **Step 5 done (2026-11-04): civilizations exist.** About 1 in 20 generated planets with land plants
    now carries an intelligent civilization: level 1 primitive, 2 modern, 3 futuristic or 4
    interstellar (about 45 / 15 / 20 / 20 %); Earth is level 2. Nothing else about any planet changed.
    The info panel says so ("Organic multicellular intelligent, Level 2 civilization (modern)") and the
    star browser can search for them (Life type "Intelligent", a Civilization filter). Nothing is drawn
    for them yet (steps 6-10). Test planets: level 1 WISE 19101+56342 3, level 2 2MASSI
    J1029216+162652 2 (better: WISEPA J090649.36+473538.6 1), level 3 2MASSW J1338261+414034 4.3, level 4 SDSS J212413.88+010000.2 1 (all
    within 70 light-years). Calibration: 20,000 generated systems, 1 in 20.1.
  - **Step 6 done (2026-11-05): civilizations seen from orbit.** A generated planet's civilization
    now has towns, cities and villages spread over its land (flat, low, fertile land near the coast
    first), each people with its own taste (its lights' colour, its towns' colour, how much it likes
    the coast). By night their lights show from orbit: level 1's fires are too dim to see from space,
    level 2 looks like Earth at night (clusters of town lights and a glow round them), level 3 has
    bright megacities, level 4 whole continents of light. By day the towns and a patchwork of fields
    colour the ground (hard to judge yet: every test planet nearby orbits a deep-red dwarf star).
    Earth is unchanged (its own maps). A better level 2 test planet is WISEPA J090649.36+473538.6 1
    (night side round 35 N 130 E): the first one has light on every side. Cost: 0.04-0.16 ms at
    3440x1440 (part of the ground's pixel).
  - **Step 7 done (2026-11-05): cities up close.** Towns now have streets, sidewalks, crossings
    and lots drawn in the ground, rural roads through the farmland, and buildings: houses in gardens,
    blocks, and towers in the business cores, with windows that light up at night; streets glow at
    night near the ground, with lamps along them and traffic (cars by day, head and tail lights by
    night). Earth's cities come from its lights map (New York looks like a city from 80 m to 10 km, by
    day and night). All buildings show within 7 km, the tall ones to 20 km (the skyline). Cost over
    New York's core: about 0.6 ms. Test switches: `SE_CIV_TEST=2` (a civilization on generated life worlds), `SE_CITY_TEST=1`
    (towns everywhere they can stand). Facades use Megaton Rainfall's own window tiles. Checked:
    flights into Tokyo and New York, the level 2 test planet's towns by night from orbit. Left for
    later: street furniture and 3D cars, a generated planet's town up close.
  - **Step 8 done (2026-11-05): primitive villages.** Level 1 civilizations live in villages of round
    thatched huts and longhouses (mud brick, timber or stone walls) on yards of packed earth, with
    wandering dirt paths and tracks between villages; by night hearth fires glow before the huts. The
    textures were made with the image generator. A temple stands in many villages and watchtowers
    on their edges (made in step 9).
  - **Step 9 done (2026-11-05): futuristic cities.** Level 3 cities have megatowers of 150-1,500 m in
    their business cores (tapering, stepped, twisted and round), skybridges between them, a few
    arcologies (stepped pyramids) and a landmark tower, flying traffic in two layers of lanes (streams
    of lights from afar), neon signs on the lower storeys, light strips and lit windows by night. The
    facades and signs were made with the image generator; the temple, watchtower and landmark were
    modelled in Blender by script (its 3D generators are switched off: they need an API key or the
    Premium plan). Costs about 1.6 ms over a dense core at the user's settings. Not done: elevated
    roads, 3D flying cars close up.
  - **Step 10 done (2026-11-05): interstellar civilizations in space.** A level 4 civilization has
    colonized many of its system's moons and planets: level 3 towns, under glass domes where there is
    no air. Orbital stations (a spinning ring station and a truss station, modelled in Blender by
    script) circle its home world and its big moons, lit by the stars; streams of ship lights arc
    between the home world, its stations and its colonies. The dev command `station N KM` looks at a
    station. Nothing of it costs anything outside such a system, and nothing measurable inside.
  - **The port no longer needs Megaton Rainfall (2026-11-05, the user's decision).** The files it uses
    (its 16 trees, their bark and leaves, the grass, the window tiles: 47 files, 51 MB) are copied into
    `crates/se_engine/assets/mr` and read from there; the game's folder only when that copy is missing.
    Checked with the game's folder pointed nowhere: trees, cities, stations all there. The copy is for
    private use only, not for sharing the port.
  - **Step 11 done (2026-11-05): polish.** Two new graphics settings, **Vegetation** and **Cities**
    (Off / Low / High / Ultra), in Settings > Graphics > "Vegetation and cities" and in every preset
    (Ultra on Ultra, High on High, Low on Medium and Low, Off on Potato). Ultra is what all the step
    pictures showed; High draws trees to 2.2 km and grass to 80 m, Low trees to 1.5 km and no grass;
    Cities High and Low draw the buildings less far. Off leaves the trees (or the buildings, stations
    and space traffic) out; the towns' streets and lights in the ground stay. Settings saved before
    these keys (the user's Custom ones) get Ultra. Broadleaf trees now follow the seasons by latitude
    and date: autumn colours in October, bare in winter, a fresh light green in spring (the tropics
    stay green; conifers and palms stay green). Trees near snow take snow on their tops. Measured at
    the user's screen size, every view is inside the plan's budget (numbers below in the plan).
    **Not done:** roads flattening steep ground (it changes the ground's heights, which trees and
    buildings stand on: a careful job of its own; San Francisco's hills look fine without it), street
    furniture and 3D cars up close, the ground's own forest colour does not change with the seasons
    (the trees fade back to it from 1.5 km, so a forest seen from high up stays green).
  - **The vegetation and civilizations plan is finished** (all 11 steps). Next: whatever the user
    picks; the open items above are the natural follow-ups.

## Notes

- **Disk (2026-11-11):** building the sandbox left `target/agent` (the quick builds) at 9.5 GB and `target/debug` at
  1.4 GB. Both can go to the Recycle Bin whenever you like (CLAUDE.md, "Disk space"); they come back when next used.
- **Folder cleaned up again (2026-11-07):** from 24.8 GB to 4.1 GB. Old builds (`target/agent`, `target/debug`, unused
  files in `target/release`) and test pictures (`.optimize/scratch`, all but `baseline` and `baseline_noassets`,
  which the mod's step 11 compares against) went to the Recycle Bin. Emptying it is the user's step.
- **Folder cleaned up (2026-11-06):** from 16.7 GB to 2.8 GB. Old builds and test pictures went to the
  Recycle Bin; the source, the game's exe, the assets, the notes and the reverse-engineering folders stayed.
  `target/debug` and `target/agent` come back when next used. How to do it again: CLAUDE.md, "Disk space".

- The user's SpaceEngine has a graphics mod installed, so SE screenshots don't show vanilla
  SE's exact textures.
- Seen while comparing: SE has Eris's spot at lat -36.29 lon -0.65 near nightfall around
  2026-10-30 19:00, while the port still has it well lit then. Eris's day/night timing may be
  off in the port (not looked into).
