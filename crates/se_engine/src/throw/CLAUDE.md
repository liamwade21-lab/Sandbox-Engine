# Notes: Throw (the game side)

What the feature is: `docs/spec-throw.md`; how its code is organised: `docs/architecture-throw.md` (B2 is this folder's
first part). This file: what is here, who must honour it, and the gotchas.

## What it is

- `BodyOverrides` (`body_override.rs`) is the one way anything changes a catalog body of the active system for a while:
  where it is, how it is turned, its size and shape, its mass, whether it is there at all (`gone`), a star's light
  (`StarLight`). Whoever runs a simulation writes it every frame before `system.rs` `update_bodies` (order against
  `system::SystemSteps`: after `Select`, before `Bodies`). The bridge does for collisions (`bridge.rs`), the dev command's
  `override` arms by hand (`dev.rs`).
- `update_bodies` puts an override on the body's `SystemBody` after the orbits are solved, so a body's moons keep
  following its orbit, not its override. `SystemBody` keeps the catalog's radius and shape (`catalog_radius_m`,
  `catalog_shape`): when an override ends the body goes back to them. `scale()` is the drawn radius over the catalog's.
- Every override and collision ends when the active star system changes to another one (or to none). When a catalog
  record is changed in place (`Catalog::edits()` changes; `end_overrides`, `end_edited`) only those whose body's record
  is no longer the one they started on end: each dev override and each collision keeps a `RecordId` (the first name, the
  catalog radius and mass, bit for bit) and is checked against it. `edits()` also changes with no body in use touched
  (a procedural multiple star made real, `system.rs` `materialize_star`; the Milky Way rebuilt, `procsystems.rs`), which
  used to end everything. Not on `revision()`: it changes whenever records are only added (the procedural stars round the
  camera, and at start-up), and a record's index never moves, so an override still names the same body. The first system
  of a run is not a change either: a script's first commands may set overrides.
- Collisions (P2b, the spec's "try-point A"). `ThrowWorlds` (`worlds.rs`) holds up to four `Collision`s, each one
  `se_core::usim::UsWorld` with its target and everything thrown at it. Each frame the bridge (`bridge.rs` `step_worlds`,
  between `SystemSteps::Select` and `Bodies`) steps every world, then writes the target's `BodyOverride` (its turn,
  radius and mass; `gone` once it is swallowed, and the swallower carries on as the collision's main body) and rebuilds
  `ThrownBodies` (everything else: thrown bodies, solid and gas fragments), which is all `draw.rs` reads. With no
  collision the bridge and the drawing return after one `is_empty` test.
- Where things are drawn (`frames::Shown`, the ONE conversion between a world's places and the game's, used by the
  drawing, the override and every throw): a world is inertial, but it is shown in the frame of its main body. The main
  body is drawn at the anchor (the target's place on its catalog orbit this frame, from the ephemeris) and everything else
  at `anchor + (its world place - the main body's world place)`. So a hit planet never leaves its orbit, its moons or its
  orbit line, however far the impact pushes it in its world (`throw state` shows both: "0.000 km from the orbit's place
  (its world has carried it 1,548,553 km)"). After a takeover the swallower becomes the main body and is drawn where it
  was (an offset from the anchor, kept from the frame it swallowed the target), so nothing jumps; the gone target's
  override stays at the anchor, so a camera following it does not jump either. A throw's place is an SE place, turned
  into world metres by the same `Shown`; a throw aimed at a body whose target is gone aims at the survivor
  (`ThrowWorlds::aim`).
- A world's clock (`clock.rs`, `WorldClock`, one per collision): it keeps the game time that has passed since the
  collision started (the date's forward steps while not frozen) and the world's own time, and each frame gives the world
  the speed that makes its next frame cover what is missing (US uses a speed one frame late, caps a frame at 0.1 s, and
  runs a new world's first two frames for 1e-5 s: all of that is made up on the next frame instead of piling up). When
  the speed given is too high for this frame (the game slowed down, or the frame is shorter) this frame's time is
  shortened instead, so the world never runs ahead (US reads the frame time only for that; the smoothed frame time, which
  eases radii, stays the real one). While paused or running backwards the world gets no time at all and is given the
  speed the game will resume at, so a resume costs nothing. So the target's turn stays on the catalog's for the same date:
  `throw state` says how far ("turned 0.000045 deg from the catalog's"; one frame's turn at 100,000x is 7 degrees) and the
  true lag (game time minus world time), which is only not 0 while a world's substep budget cannot keep up. Running time
  backwards and forward again leaves the world ahead of the date by the backward stretch (it cannot run backwards).
- The rest of a world's frame: US's real-time substep budget on a clock running N times fast for N worlds, or no budget
  in a test run's `timing frame`; the frame rate (smoothed; in `timing frame` the clock's own 60); the tick count US's
  seeds read: wall-clock milliseconds, or in `timing frame` the collision's frame count times 16. With those a test run
  that throws with `throw place` repeats bit for bit (a `throw rock` starts from the camera, whose place can differ by a
  little between runs).
- What ends by itself: a thrown body or a fragment that is unbound from the main body, moving away from it and more than
  1,000 of its radii away is removed (`worlds::escapes`; a rock still on its way in from further is kept). A collision
  with nothing thrown left, no fragments and a target nothing ever touched then ends and frees its slot (one log line).
  A collision any of whose bodies turns non-finite is ended at once, its target restored, with one error line naming it
  and its last throw (the safety net: nothing non-finite ever reaches an override or `ThrownBodies`; `throw poison`
  tests it).
- Frames and the pole (`frames.rs`): no mirror flip, a world's vectors are SE's universe vectors. SE's and US's body
  frames both have the pole on +Y (`Ephemeris::orientation * Y`; US's `orientation_from_axis`), so the fixed turn
  `BODY_TURN` is the identity. A target starts with the catalog's exact turn and its spin taken from the turn over 60 s;
  US's creation path is given the period that spins the same way (US's positive period spins about body -Y). The test
  `a_spinning_tilted_body_stays_on_its_catalog_turn` proves it.
- A target is made with `usim::create::from_mass_and_radius` (mass as the game's gravity has it, catalog radius, seeded
  from its name), starting at SE's own average temperature (the info panel's) or, without one, the equilibrium under its
  star (`tune.rs`). A rock is `usim::create::rock(.., keep_radius: true, ..)` at that equilibrium. Every number of ours
  is in `tune.rs` with its reason.
- Thrown bodies' stand-ins (`draw.rs`, until their own look): one ico sphere and one unlit grey `StandardMaterial` (the
  port has no Bevy lights, a lit one would be black) on a fixed pool of 256 slots made on the first throw. Placed
  camera-relative with the far space's compression of their collision's centre (as the fragments are, so they sit among
  them with true depth), written by the drawing itself and only for the slots in use, at least 2 px wide. A full pool is
  warned about once per collision.
- Fragments (P8b, `fragments.rs` main world, `fragments/gpu.rs` render world, shaders `assets/shaders/usim/`): drawn as
  Universe Sandbox draws them (the decompile's `docs/systems/rendering-fragments.md`, "RF"; port guide §9.2 rows 1, 2).
  - What is US's, ported exactly: the 112-byte instance record (`InstanceData`, as `FillBuffer` fills it, RF §3.1; its
    WESL twin `usim/particle.wesl` under the two-file test), the four stone meshes (`Seed` 0..3 picks `Stone_5`..`Stone_2`)
    and `cross.obj`, the textures, the size rule (at least 4 px across for solids, 5.6 px for gas: SpaceGoggles'
    Exaggerated x4), the shaders' maths formula by formula (`usim/fragments.wesl` = `SRP/Particles`, `usim/gas.wesl` =
    `SRP/Transparent Particles`, `usim/blackbody.wesl` the ramp at `v = T/31000`, `σT⁴/1000` through the Enhanced curve,
    with fxc's atan polynomial; every function names the asm lines it comes from), gas fading by `E/E₀` with the 0.2
    opacity floor and the soft edge, solids never fading (they go when they die), the gas visibility test.
  - What is ours (`tune.rs` or said in `fragments.rs`): the light is the collision target's `BodyLighting` (the sun as
    the planet is lit; US's main light, its `ExaggeratedLighting` point-light falloff not ported: no US lights exist in a
    world yet), the ambient is SE's `AmbientLighting` (US's SH ambient; the glossy environment is black space),
    `GLOW_SCALE` on the emission (one scale between US's emission and this engine's bloom, exposure and tone mapping,
    which stay), `SORT_GAS` (the gas drawn back to front: US computes the sort and throws it away, RF §4), the pool
    (`FRAGMENT_POOL`, 8,448: over it the biggest on screen are drawn, one warning), each fragment's birth look (mesh,
    dull brown/grey colour, gas noise offset) drawn from its `BodyId` with SplitMix64 (`birth_look`: a fragment keeps it
    for life and runs repeat; US draws it from `UnityEngine.Random`).
  - How it is drawn: one instance buffer, its light indices, five indirect argument records and a uniform, all made once
    at start (the meshes' two buffers and the bind group on the first frame with a fragment); written in place each frame
    with fragments; nothing per fragment or per frame, no entity, no Bevy asset written. The solids are one non-mesh item
    in Bevy's alpha-mask phase (US's queue AlphaTest; as the scatter's) issuing four indirect draws, opaque and depth
    written in the main pass with the planet. The gas is a pass of its own (`gas_pass`) after the main pass and the clouds,
    before the solids' upscale, into the solids' corner, one indirect draw blended over; it has no depth attachment and
    reads the scene's depth for US's soft edge, which also hides a puff behind anything. Both land in the HDR scene before
    `se_bloom` and the exposure. Pipelines are queued at start (solids for 1 and 4 samples, gas for both depth kinds).
  - Frames: US's meshes are left-handed; they are converted once, when loaded (`convert_mesh`: z negated with the normals'
    and tangents' z, the tangents' w negated, each triangle reversed), so they are counter-clockwise outside and the
    ported shaders run unchanged (`the_stones_face_outward_once_converted`). Places: camera-relative in f64, reduced to f32,
    scaled by the far-space factor of the collision's centre (`ThrownBody::centre`), as a planet's parts share their
    centre's: depth agrees with the planet, the scatter and the stand-ins.
  - With no fragment nothing is written (`no_fragment_writes_nothing`), so nothing is extracted or drawn.
  - `throw fragtemp K|off` (in `mod.rs`, not `dev.rs`) forces every fragment's drawn temperature (its glow computed as
    US would for it: `σT⁴/1000`), to compare the look with US's pictures while the physics heats fragments far more than
    US does (until P5).
- Collision dev commands: `throw rock|iron|ice DIAM_KM SPEED_KMS [TARGET [LAT LON]]` (from 3 of its radii ahead of the
  camera, at the target's centre or a surface spot; `launch.rs`, shared with the panel's click), `throw place KIND DIAM_KM X Y Z VX VY VZ [TARGET]` (relative to the
  main body, m and m/s), `throw reset [TARGET]`, `throw state`, `throw trace FILE|off` (the recordings' `frames.csv`
  columns), `throw quirks us|game`, `throw poison [TARGET]` (the safety net's test: the main body gets a velocity no world
  can hold). Refused, with the reason in the log and nothing changed: a fifth target; a throw from the camera whose start
  would touch the target, lie inside it or beyond the aimed point, with how far to back away (to where the start is one
  rock radius clear); a target that is not in the active system; any number that is not finite or out of its range
  (`worlds::check_throw`: a diameter above 0 and at most 1e9 km, a speed at most light's, a start within 1e13 m of the
  target; the `override` arms' numbers must be finite too).
- The dev command (it stays in the game): `throw override NAME scale S`, `ramp S0 S1 SECS` (the scale going from S0 to S1
  over that many real seconds, then holding: a size that changes every frame), `offset X Y Z` (km from the orbit's place),
  `gone`, `star LUM_SUNS TEMP_K`, `throw override off`. Arms for one body add up (a scale replaces a ramp). A command
  with bad arguments is refused before anything is set. Dev overrides are written before the bridge, so on a body in a
  collision the collision's override wins (the command says so). The log says `throw: override ...`. `throw camera` logs where the
  camera is on the nearest body to the centimetre (for round trips of size).

- The Throw panel (P3, the spec's "try-point B"). In free flight a Throw button in the main toolbar (after Mods; `hud.rs`,
  `HudState::show_throw`) opens a panel docked top right, left of the filters toolbar (`panel.rs`, 260 px; at 3440x1440 it
  stays that size in the top right). It shows only when the button is on, in free flight (`sandbox::Mode::Fly`), with the
  interface shown (not `hud.hidden`, not `ModControl::panels_hidden()`) and not in photo mode (B: `PhotoMode` Manual or
  Auto) (`click.rs` `Gate`); collisions run in every mode. Its choices (`ThrowUi::launch`: rock, iron or ice, the size,
  the speed relative to the target) last for the play session, never saved. The Stars row waits for P7 (a comment marks
  its place).
- Aiming (`click.rs` `track_aim`, every frame while the panel shows and the cursor is not over the interface; the
  geometry is `aim.rs`, pure and tested): a ray from the camera through the cursor (`overlay.rs` `View::ray`). Bodies
  drawn 3 px or more in radius are hit as their ellipsoids as they are now (`SystemBody` place, turn, radius, shape;
  gone ones skipped), giving the spot's latitude and longitude; smaller ones by their screen markers within 14 px (only
  what the overlay shows), aimed at the centre; the thrown bodies (`ThrownBodies`, kind Thrown: also a main body after a
  takeover) as spheres, or as points when tiny. The nearest wins (a nearer body hides a farther one). A ray that meets
  nothing but passes within 2 radii of a body aims PAST it, at the ray's point nearest its centre (`tune::BESIDE_RADII`;
  ours, so a throw can be made to miss or bend down onto it). Stars are hit like anything (they hide what is behind) but
  the bridge refuses them: the click shows its message.
- The path preview (`preview.rs`, pure and tested; drawn by `click.rs` on the overlay's layer, no GPU objects): from the
  start (3 rock radii ahead of the camera on the line to the aimed point, `launch::plan`), the rock and the target alone
  as two bodies, worked out exactly (universal-variable Kepler steps, which also cover a fall straight at the centre),
  with G times BOTH masses (the target's as the game has it now, `ship::body_mass_now`, plus the rock's from
  `usim::rock`, kept per choice): measured, it lands within 0.3 s of the real first contact (4,327.4 s against 4,327.2;
  10,721.6 against 10,721.3) and 3 km of its place. It ends at first contact (the rock's centre within its radius of the
  target's ellipsoid), with a ring and the arrival time, or, missing, at its closest approach, marked, with "misses".
  Limits: the target is taken as fixed in its own frame and not spinning; nothing else of the collision pulls; at a
  flying thrown body its own mass and frame are used while the throw itself goes relative to the collision's main body.
  The panel's Target line gives the name, the distance to its centre, the arrival in game time and at the time speed now,
  "misses", or the refusal (red crosshair; how far to back away).
- The click: the overlay keeps the one click rule (`overlay.rs` `pick_on_click`: under 4 px of movement between press and
  release, not pressed over the interface); while the panel aims at a body it hands the click over (`ThrowUi::clicked`)
  instead of picking, and `click.rs` `take_click` throws through `launch::throw_from_camera`, the SAME function as
  `throw rock|iron|ice` (same refusals and messages, one log line each), and selects the target. A refusal (a fifth
  target, too close, a star) shows in the panel for 5 s. A drag still looks around; a click on empty sky picks as
  before; a click on the panel never reaches the overlay.
- The Collisions list: each target, how many were ever thrown at it, on its way (nothing touched it yet) / merging
  (something did and bodies besides the main one are left) / settled, the speed it really runs at when it lags (over half
  a real second's worth behind), a Reset button each and Reset all; "physics is frozen" while paused or running backwards.
  Note: in tests so far no collision ever lagged: the core keeps up even at 100,000,000x, because its fragments leave and
  are removed within a few frames.
- Panel test commands (they stay in the game): `throw panel on|off`, `throw ui KIND DIAM_KM SPEED_KMS`, `throw aim X Y|off`
  (the cursor taken to be at that window point: hover, crosshair and preview follow), `throw click [MOVED_PX]` (a press
  and release at the aimed point so far apart, through the overlay's rule: 4 or more is a drag; dropped over the
  interface, as a real press there is), `uiclick X Y` for its buttons. `throw state` logs the panel first: open, the
  choices, the hover (body, lat / lon, distance, arrival or misses or the refusal, the previewed first contact and its
  place) and every button's centre for `uiclick`. `SE_UI_OPEN=throw` opens it at start.

## Universe Sandbox's files (`assets/usim`, P8a)

- `crates/se_engine/assets/usim/` holds the Universe Sandbox files Throw's look and sound use (the spec's D13): 43
  textures (KTX2, as the game stores them), 14 meshes (`.usm`, our own small format), the 3 collision sounds (WAV), 14
  material property sets and 9 look tables (JSON / CSV), and the physics' 4 stellar tables (`tables/*.csv`). About 122 MB,
  the largest file 11 MB. It ships inside the `assets` folder like `mr` and `gmod`. `SOURCES.txt` there says where every
  file came from (with its sha256); Universe Sandbox is by Giant Army.
- It is written only by the copy tool, never by hand: `cargo test -p se_engine --release copy_universe_sandbox --
  --ignored --nocapture` (`copy.rs`). It needs Universe Sandbox 2 installed (`US_PATH`, default the Steam folder on D:),
  the decompile (`US_DECOMP`, default `Desktop\us decomp`) and Python with UnityPy; it runs the decompile's extractor
  into `.optimize/scratch/usim_extract`, checks it, converts and copies, and reads everything back. Running it twice gives
  the same bytes. The game itself never reads the install or the decompile: a clean clone needs neither.
- `assets.rs` is the one list of what is shipped (`USIM_TEXTURES`, `USIM_MESHES`, `USIM_SOUNDS`, `USIM_MATERIALS`,
  `USIM_TABLES`, `USIM_STELLAR_TABLES`, with AL's row, size and format) and the loaders: `usim_file` / `read_usim`
  (through `config::asset_file`), `load_usim_texture` / `load_ktx2_image`, `load_usim_mesh` / `load_usm` and
  `UsmMesh::to_bevy_mesh`, `load_usim_sound` (the mods' own `check_wav`). A missing or damaged file is an `Err` naming it.
  To ship another file: add it to a list there and re-run the tool; the test `the_folder_holds_exactly_the_lists` fails
  until the folder matches.
- Rules a drawing or sound task must keep (AL §2.2; spelled out in `assets.rs`): textures are not flipped (Unity's row
  order, v = 0 is the first row); the height maps are R8, so read `.r` where US reads `.a`; the RGB24 ramps are RGBA8;
  sRGB or linear is the file's own (the loader refuses the wrong one); set each sampler yourself (KTX2 has none, and
  where US's shader brings its own sampler, use that one); meshes are in Unity's left-handed space with clockwise
  triangles, NOT converted: keep US's conventions in the ported shaders and convert at the boundary (negating an axis
  also flips the tangents' w). Play the sounds through `pitched_audio.rs` (two are at 6,210 Hz), never with a speed
  given to rodio.

## Who honours it (keep this list current)

- Gone: `update_projected_size` sets its `px_radius` to 0, so everything shown by size on screen hides by itself (the
  ground, sea and clouds, the sky shell, the star sphere, rings, models). Besides that it is skipped by the lighting (a
  gone star lights nothing; a gone planet reflects nothing; the ships', the hero's and the sandbox's light too), the star
  and point sprites (the glare), the lens flares and the corona, the star tint's occluders, eclipses (`eclipse.rs`,
  terrain's `update_eclipses`), the markers, labels and orbit lines, the selection pointer, `update_nearest`, the
  scatter, the volumetric clouds, the aurora, `keep_camera_above_ground`, the ship's camera, ship and hero gravity (a gone
  body is not in their lists: the hero attached to it goes on in free fall), the orbital stations and traffic (hidden,
  and none to or from it), and the sandbox (the player on a gone body is put in free flight where he was). Go To, Land,
  Center and Horizon to a gone body are refused with a centre message.
- Scale: what was built once from the catalog radius is drawn `scale()` times about the body's centre. The ground's
  nodes, cloud shells and sea (`terrain.rs` placement and `update_node_transforms`: position by `to_drawn`, `MeterScale`
  by `drawn_shape`), body models (`BodyAttached::model_m`), the aurora, the scatter (its body matrix and pages), the
  volumetric clouds (`sphere_from_world`), a star's corona (`MeterScale` by `drawn_shape`, written only on a change),
  the hero's and the sandbox's light record (`viltrumite/light.rs` `body_light`: `drawn_shape`). The shaders work in the
  node's own units and take the size from the model matrix, so depth is true and the atmosphere, geomorph and haze stay
  right without shader changes. The sky shell follows `radius_m` by itself.
- Buildings and trees are drawn at their own true size on the scaled ground (the scatter's instances carry metres), so
  the probe's list (`scatter/probe.rs`) is in the drawn body frame. A list comes back 3-5 frames after its ask, and a
  planet growing over 20 s moves its ground tens of km a second: `BuildingProbe::list_on(b)` carries the feet from the
  size of the ask (`list_drawn`) to the size now. The sandbox's and the hero's solids take it so.
- The camera, LOD and culling go the other way: the camera into the terrain's units by `from_drawn`.
- Heights: `Terrain`'s heights (`surface_height`, `ground_height`, `surface_sample`) stay in catalog metres. Code that
  adds them to the drawn radius scales them (`ship::ground_on` by `radius / Terrain::radius`, which also serves the
  sandbox, the hero and the Sidewinder; `keep_camera_above_ground` and Land by `scale()`).
- Place and size now: camera follow, Go To, Land, Track, the mouse's orbit and zoom round the pivot, Shift+F / Shift+R
  and the dev commands `surface`, `bodypos`, `look`, `orbit`, `bind` take the target from its `SystemBody` while any
  override is set (`camera.rs` `target_now`; with none, the ephemeris exactly as before). The selection pointer too
  (`overlay.rs`). Stations and traffic follow the planet's place (they never scale).
- Star light: `system::star_light` (the planets' lighting, the ships', the hero's and sandbox's free light), the lens
  flare's brightness, the star's own sprite and its sphere: those two are redrawn only when the light differs from what
  they SHOW by over 2 % of luminosity or 1 % of temperature (`StarLight::differs_visibly`, `star_redraw`; the log says
  `throw: the sprite of ... redrawn`), so a light that changes every frame rewrites them rarely.
- Rings do not scale (`rings3d.rs` keeps the catalog radius as its unit) but the planet's shadow on them and its own
  light on them are the planet's as drawn: `rings.wesl` takes `params.w` (the drawn radius over the catalog's, 1 without
  an override) for the shadow and the planet's size seen from the ring, `rings.rs` gives the host light the outer edge in
  drawn radii (a bigger planet shines more on its rings), `rings3d.rs` `u.planet.x/y` the drawn radius. `RingUniform` and
  `rings.wesl`'s `Ring` have a test that reads both files (`the_ring_record_is_the_shaders`).
- The info panel (`hud.rs`): while any override is set, the selection's distance, size, height over the ground and
  latitude / longitude come from its `SystemBody` (place, turn, radius, shape now), its mass from the override; with none,
  the ephemeris and the catalog exactly as before. A collision's target starts at the panel's average temperature through
  the one function both use, `hud::climate_model`.
- Mass: `ship::body_mass_now` (ship gravity, the hero's, the sandbox, the ship trajectories); the info panel shows the
  override's radius and mass.
- A free camera near a body whose size changes is carried with it (`carry_camera_with_scale`, which runs before
  `update_bodies` so it sees the old size and the new): over the same place of the ground, as many METRES over it as
  before, so a round trip of sizes brings it back (in proportion it was floored at 1.5 m on a small planet and came back
  higher). `agl` and the walker are put on the ground by their own code.
- The sandbox's walker (`sandbox/mod.rs` `resize_world`, `world.rs` `SandboxWorld::resize`, since the second round of
  fixes): the world keeps its frame and ground field AS MADE, with the body's size they were made for (`world::Size`: the
  `SystemBody`'s radius and shape). Each frame the size now is compared with the world's (one test); when it differs the
  frame and field in use are the made ones carried to it by ONE multiplication (`carry_frame`: a plain scale about the
  body's centre when the shape is kept, so of the frame about its anchor), never a chain of per-frame steps. He and the
  props are kept in f64 as where they are on the made field and how high over it (`world::Carried`); what the physics
  moves them by is taken in as a difference. So a round trip of sizes brings everything back bit for bit, and a change of
  1e-9 a frame is not lost (an f32 step rounds it to nothing). The buildings and trees are carried with the ground under
  their feet, not cleared (`Solids::carry`); they keep their own size while the ground between them stretches, so one he
  leans on comes into him as the planet shrinks: it pushes him out (up to 0.5 m), and only past that waits until he is out. A field being sampled is sampled
  for the size it began at and carried when done. A field carried below half its size is made again at the size now, the
  distances that decide a new field shrink with it, near its edge a new one is sampled at once, and off it he is held
  (not placed) until one covers him; under the field's surface he is put back on it (`keep_over_ground`). A change of
  shape stretches the ground unevenly: when that error passes 3 cm a new field is made (`CARRY_ERROR_M`). A waiting
  set-down (`Pending::drawn`) is carried from its own size. `sbx where` logs his place to 9 decimals.

## Gotchas

- Collisions (P2b, found while building the bridge):
  - A `UsWorld` is `Send + Sync` (since 2026-12-05): each `Collision` holds its world directly (the old `Mutex` is gone).
  - US keeps a body's turn in f32: it wanders by about 1e-7 rad a substep (1.3e-6 rad after 120 substeps), so a turn
    compared with the catalog's over many frames drifts by that much; it is not a frame error.
  - Before P7 no sun is in a world: a target slowly cools (Earth 286.6 to 286.1 K over four days at high speed).
  - The core's tier-1 surface temperature runs far hotter than the recordings: Earth after the Moon-sized impact peaks
    near 1.1e5 K and is 1.2e4-1.6e4 K hours later, where the recording (R5, R3b) climbs to about 1,800 K by frame 600
    (the core's acceptance notes give surface temperature to P5's surface grid).
  - The impact's momentum moves the target in its world (Earth by 1.5 million km over 120 days after the main run's
    hits); it is still drawn on its orbit (the main body's frame, above). Never draw a world's places as `anchor + world
    metres`: that is how a hit planet drifted away from its orbit and moons without limit.
  - A speed given to a world is used the frame after, so never pass the game's speed straight through: every frame lost
    (two at the start, one at each resume or speed change, one for every frame over 0.1 s) became a permanent turn offset
    (seen: Earth 20.9 degrees off its catalog turn after one throw at 100,000x, 41.8 after three pauses). The clock
    (`clock.rs`) is the only thing that decides a world's speed and frame time.
  - Measured (2026-12-05, 1600x900 test window, real-time budget): one collision with 700-1,100 fragments added 2.6 ms
    a frame (5.1 to 7.7 ms mean), nearly all of it main-thread CPU (the world's step).

- With the resource empty nothing may change: same pictures bit for bit. `scale()` is then exactly 1, and every scaled
  expression multiplies or divides by it (exact), never re-associates. Gone is a plain bool on `SystemBody`; lookups in
  the resource only happen while it is not empty (`BodyOverrides::get` does not hash an empty map).
- Never write a material or mesh every frame for an override: the sprite and sphere remember what they show
  (`BodySprite::shown`, `StarSphere::shown_teff`) and are written only on a visible change. Careful with `if let (Some(a),
  Some(m)) = (want, assets.get_mut(..))`: the tuple calls `get_mut` every frame and marks the asset changed.
- A size change moves the ground fast: 0.9 of Earth is 637 km lower, and a 20-second ramp from 0.9 to 1.1 moves it 64 km
  a second. Anything kept in body-frame metres across frames (the walker's frame, a waiting set-down, the probe's list,
  the hero's `Frame::Attached` place) must be carried with the size, or it ends far over or under the ground.
- The camera's `Follow` stores where its target was last frame. `Follow::new` takes the ephemeris (the orbit's place);
  `Follow::at` takes a place you give it. Binding to a body moved by an override must use `Follow::at` with its
  `SystemBody` place, or the first frame jumps by the override's offset (`camera.rs` does; see "Not honoured yet").
- The sandbox's carry (found in the second round): a field carried by a factor is exact for a scale (the terrain scales
  with the planet), so "is it still the right ground" is the existing check against the terrain (`terrain_changed`, 3
  cm, every 40 ticks); the field only gets coarser or smaller. Its cell follows the factor, so at 0.05 a fresh 120 m field
  is remade every few metres of walking: fine, each is sampled for the size of its start. While he waits to be set down
  elsewhere (`sbx walk LAT LON` far away) the camera must stay at the waiting spot: the walker's frame used to write it
  back at his old eyes every frame, so the ground there never loaded and he was never set down.
- Not honoured yet (files outside this work): the Viltrumite hero walking or attached on a planet whose size changes
  (`Frame::Attached` keeps body-frame metres: he ends over or under the ground; his light and gravity follow), the Skate 3
  mod's own ground on a resizing planet (it is told `ground_moved`, but its collision is remade off-thread, too slow for
  a ramp), the Sidewinder (`sidewinder/pilot.rs`: star heat and gravity read gone stars and catalog masses), a camera bound
  by `hud.rs`, `session.rs`, `scripting.rs` or `viltrumite/mod.rs` (they use `Follow::new`: one frame's jump by the
  override's offset), script waypoints on a body (`waypoints.rs`, the ephemeris), the corona's colour under a star
  light (the catalog's temperature), the moons' eclipses on a scaled planet's flat rings (in catalog radii).
