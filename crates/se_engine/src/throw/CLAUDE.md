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
- Collisions (P2b, the spec's "try-point A"). `ThrowWorlds` (`worlds.rs`; one job a file under `worlds/`: `target.rs`
  the catalog body as a target, `collision.rs` one collision and its frame, `make.rs` making a thrown body, `suns.rs`)
  holds up to four `Collision`s, each one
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
  runs a new world's first two frames for 1e-5 s: all of that is made up instead of piling up). The catch-up is SPREAD
  (B3, decided 2026-12-07): a frame asks at most `tune::CATCH_UP` (2) times what the game's speed asks for one frame, a
  frame's real length counting for at most `tune::LONG_FRAME_S` (0.1 s); the rest of a lag is carried to the next frames
  (one extra frame's worth a frame). Making a lag up in one frame handed the world frames of 1.7e5 to 1.8e6 s when the
  arrival guard let go, and US moves a fragment in ONE prediction step a frame: fragments ran away at 1e9 m/s and more
  and one swallowed Earth from 4.8e20 km. While frames stay over 0.1 s the world falls behind (as US does) and makes it
  up once they shorten. `throw state` gives the frames handed (the last, the longest) and the fastest any body has moved
  relative to the main body. When
  the speed given is too high for this frame (the game slowed down, or the frame is shorter) this frame's time is
  shortened instead, so the world never runs ahead (US reads the frame time only for that; the smoothed frame time, which
  eases radii, stays the real one). While paused or running backwards the world gets no time at all and is given the
  speed the game will resume at, so a resume costs nothing. So the target's turn stays on the catalog's for the same date:
  `throw state` says how far ("turned 0.000045 deg from the catalog's"; one frame's turn at 100,000x is 7 degrees) and the
  true lag (game time minus world time), which is only not 0 while a world's substep budget cannot keep up or a spread
  catch-up is under way. Running time
  backwards and forward again leaves the world ahead of the date by the backward stretch (it cannot run backwards).
  A date JUMP is not owed (the final review, part 1, (d)): the game has no signal of its own for a date set (the `date`
  command, the date dialog, a place, a script, a session restored all write `SimTime::jd`), so the bridge takes a frame
  whose date moved by more than `tune::DATE_JUMP` (20) times what the rate gives for `LONG_FRAME_S` (any move while
  paused) as one (`clock::is_date_jump`; a real frame would have to last 2 s): each collision's clock is re-based
  (`WorldClock::rebase`: the jump is not simulated, the lag is dropped) and its target's turn re-anchored to the
  catalog's at the new date (`Collision::date_jumped`, one log line). A 7-day jump used to leave a world 604,314 s behind,
  made up 5 s a frame, the target drawn 5 to 8 degrees off. From about 300,000x a 7-day jump is under 2 s of play and is
  simulated like any lag.
- The arrival guard (`clock.rs` `arrival_limit_s`, ours, B3 "Corrections"): Universe Sandbox looks for contact once a
  frame, so at a high time speed a fast body could step right over the planet (the reviewer's table: a Moon-sized rock at
  30 km/s missed from 100,000x up). Each frame the collision (`collision.rs` `arrival_limit`) looks at every body the
  player threw (never a fragment, a gas puff or what is left of a former target: fragments falling into a black hole held
  a world to 3 s/s at 5,000x; and not at all while the main body is a black hole, whose own US contact rule swallows what
  crosses it; decided 2026-12-07) that is closing on the main body on a path that comes within 1.5
  of their combined radii of its centre (`tune::ARRIVAL_REACH`, the two bodies alone: a fly-by or debris in orbit is not
  watched), or is touching it whichever way it moves (so a graze takes the same steps until it is out again: without
  that a Moon-sized rock grazing Earth at 30 km/s merged at 1,000x but went through and survived at 10,000x), and the
  clock lets the frame cover only as much time as brings the nearest of them a quarter of their combined radii
  (`tune::ARRIVAL_SHARE`) past the gap between their surfaces (past touching, once touching), at the fastest it can be
  moving by then (its fall included). The frame's time is
  shortened, as when the game slows down, so the world lags for those few frames (the true lag, in `throw state` and the
  panel) and the speeds it is given next make it up, spread, once nothing closes in. Nothing closing: no limit, the frames are the
  same bit for bit. The log says when it holds and when it lets go ("the arrival guard lets go after 3 frames, its world
  663594.7 s behind the game"). Measured (the reviewer's table, 10 and 3,475 km rocks at 10 to 1,000 km/s, head on and
  grazing, 1,000x to 10,000,000x, fixed-frame and real time): every previewed hit hits, and grazes graze as at 1,000x
  but for two borderline cases (a 3,475 km rock grazing at 100 km/s merged at 1,000x in one run
  and grazed in another, and grazes above; at 1,000 km/s it destroyed Earth at 1,000,000x where it grazed at the others)
  (measured while the guard still watched solid fragments of 5 km and more too). Note US's own quirk (port guide
  §6.1): a body whose predicted closest approach over the NEXT frame lies inside the target is swallowed at once, so at
  a high speed a hit lands up to one (guarded) frame early, and its "contact" log line can come with the rock still
  tens of thousands of km out (the line gives the distance).
- The rest of a world's frame: US's real-time substep budget on a clock running N times fast for N worlds, or no budget
  in a test run's `timing frame`; the frame rate (smoothed; in `timing frame` the clock's own 60); the tick count US's
  seeds read: wall-clock milliseconds, or in `timing frame` the collision's frame count times 16. With those a test run
  in `timing frame` that throws with `throw place` repeats bit for bit ONLY with the surface grid off
  (`SE_THROW_SURFACE=0`; a `throw rock` starts from the camera, whose place can differ by a little between runs). With
  the grid on it does not: the hook waits for the seed in fixed frames but takes the GPU's readbacks (the surface
  temperature, sea level, material masses) in whichever frame they arrive (`hook.rs` `before_step`, `inbox.take_for`),
  and that depends on the GPU's timing, so two runs feed the world the same answers a frame apart and part once those
  answers matter (two 18,000x runs of the Roche pair agreed to 10,800 s, then 6,624 K against 5,727 K and 1,191 against
  1,240 pieces at 41,400 s). In real time no run repeats (frame lengths, the substep budget and the tick count follow
  the wall clock). Worlds step side by side on the compute pool (`ThrowWorlds::run_frames`; bit for bit, tested), so
  a frame's log lines are collected on its collision and written by the bridge once every world has stepped
  (`Collision::take_log`; a new line in a frame goes there, never straight to `info!`). The log names a contact between
  two real bodies (the target, the main body, what was thrown; never a fragment) once a pair; every other contact is
  counted and the count logged at most every `tune::LOG_COUNT_S` (5 s) (the final review, part 2: every contact of
  every fragment once made 5,934 lines in 20 s). The glow marks likewise (`marks.rs` `MarkCount`): the first one of a
  collision is announced, then a count at most every 5 s while marks are made (their coming and going had made 171
  lines). The 20 s Roche run (18,000x) logs 46 Throw lines in all.
- What ends by itself: a thrown body or a fragment that is unbound from the main body, moving away from it and more than
  1,000 radii away is removed (`collision::escapes`; a rock still on its way in from further is kept), the radius being
  the larger of the main body's and the one the collision's first target started with (`Collision::far_radius_m`;
  decided 2026-12-07: a 5-solar-mass hole, 14.8 km, that broke Earth up and took over put the line at 14,800 km and 1,084
  pieces were removed within 9 frames at 100x). Measured since (100x): the debris cloud is in view just after the
  break-up (1,536 pieces, none removed at frame 21), but US's single fragment step beside the hole flings it at a median
  17,500 km/s (p90 109,000), so most of it passes Earth's 6,378,140 km line within seconds anyway: 319 removed by
  frame 43, 1,413 by frame 624. A collision
  with nothing thrown left, no fragments and a target nothing ever touched then ends and frees its slot (one log line).
  The gas puffs of US's stellar-wind loss (budget `VolatileFragmentation`, `collision::is_puff`: a planet US's table of
  known bodies does not hold has no magnetic field and sheds them for ever, 2 a frame for Kepler-16 b) are drawn but
  count for none of this: their contacts are no touch, they keep no collision alive, and the phase ignores them.
  A collision any of whose bodies turns non-finite is ended at once, its target restored, with one error line naming it
  and its last throw (the safety net: nothing non-finite ever reaches an override or `ThrownBodies`; `throw poison`
  tests it). The line names the body's first non-finite field (`Body::first_non_finite`), the frame's inputs (delta time,
  smooth delta time, speed, substeps, the time they covered) and where the core's finite watch first saw it: every
  collision's world runs with `UsWorld::watch_finite` on (0.1 ms a frame at 1,000 bodies), which records the frame, the
  group of systems just run (`frame/mod.rs`'s names, or "between frames" for something the game gave it), the body and
  the field (those fields, and the acceleration, jerk, force, torque and density that feed them within a frame); a
  warning line before it dumps that body as it was. It found the T3.3 recoil's division by an emptied body's mass
  (core-NF, repaired in dc78975: 4 of 7 heavy runs had ended so on 2026-12-07; since the review, under FR T1.7 item 2's
  floor, 0.01 of its mass before shedding, a parent gets no recoil, as in US).
- Suns that only shine (P7a-game, `worlds/suns.rs`; B8): before a collision's first frame the bridge (`ThrowWorlds::light`)
  adds one `usim::light_only_sun` for each star of its target's system the game's own lighting takes (not barycentres,
  black holes or rogue planets' centres: `climate.rs` `star_light_from`, `display.rs` `view_stars`), from the catalog's
  mass, radius, luminosity (`lum_bol` x SE's solar luminosity) and temperature, or a star's `BodyOverride.star` light
  while one is set; a gone star, a brown dwarf (at or below
  US's star line: the core refuses it) and a star that is the collision's own target are left out. One log line says
  which suns light it. After every frame `Collision::place_suns` puts each where its star is at the game's date, through
  the collision's `Shown` (so a sun is as far from the main body as drawn), with `BodyEdit::LightOnlySunPosition`, and
  gives it its star's light now (the override's, else the catalog's; `BodyEdit::LightOnlySunLight`, only on a change);
  a sun whose star is gone is taken out of that world and made again (`light_only_sun`, its star's place and light) once
  the star is back (the star's collision reset: the stars review's Earth stayed "lit by 0 suns" and cooled while it was
  drawn sunlit); a collision started while a star is gone gets its sun when the star is back. A sun whose place or light
  the world refuses is removed from the world, not only untracked.
  `Collision::suns` says which world body stands for which star (the trace labels a sun by its star's name). A sun is no
  body of the collision (`Body::is_light_only_sun`): never in `others()` (so not drawn, nor in `ThrownBodies`, the panel or
  `throw state`'s counts), the arrival guard, `others_round`, the removal of far bodies, the takeover's heir, the phase or
  `finished`; the NaN safety net still checks it. `throw state` adds a line per collision: how many suns light it and
  the main body's surface temperature. `throw suns off|on` (collisions started afterwards) shows what they do (Earth, the
  surface map on, over 5 days at 100,000x: lit 288.36 to 287.98 K, unlit 288.35 to 287.67 K and still falling).
- Frames and the pole (`frames.rs`): no mirror flip, a world's vectors are SE's universe vectors. SE's and US's body
  frames both have the pole on +Y (`Ephemeris::orientation * Y`; US's `orientation_from_axis`), so the fixed turn
  `BODY_TURN` is the identity. A target starts with the catalog's exact turn and its spin taken from the turn over 60 s;
  US's creation path is given the period that spins the same way (US's positive period spins about body -Y). The test
  `a_spinning_tilted_body_stays_on_its_catalog_turn` proves it, with a planet spinning once a day and once in two hours
  (once an hour, as it was, is faster than a planet of 5e24 kg and 6,000 km holds together: since the physics has tides it
  stretches it and slows its spin, as Universe Sandbox does).
- A target is made with `usim::create::from_mass_and_radius` (mass as the game's gravity has it, catalog radius, seeded
  from its name), starting at SE's own average temperature (the info panel's) or, without one, the equilibrium under its
  star (`tune.rs`). A rock is `usim::create::rock(.., keep_radius: true, ..)` at that equilibrium. Every number of ours
  is in `tune.rs` with its reason.
- Stars (P7b-game). A star thrown at (`worlds/target.rs`): `database_to_star` from the catalog's mass, radius, `Age`
  (Gyr, if given), light and temperature; by SE's class a white dwarf (`D…`, Sirius B) by `create_white_dwarf`, a neutron
  star (`Q`) by `create_neutron_star`, each at the catalog's `Age` (a thrown one's age with none, or one the table refuses;
  the stars review: Sirius B made a million years old jumped from 0.0115 to 0.60 suns when a collision started; at its
  0.23 Gyr the game's Sirius B, 1.0 solar mass, is 0.0114 suns, 20,759 K, 5,740 km: the light keeps within 1.3 %, the
  temperature and radius are the white-dwarf table's, as the catalog's 25,200 K and 3,929 km are no white dwarf of that
  mass in US's table; its sphere is drawn white before and after, its disc 46 % wider after, never black
  (`.optimize/scratch/run/throw_p8da1/sb_*.png`). SE's star sphere is black for the first few hundred frames of a run,
  collision or not (the review's "drawn black" was that): judge a star's picture after 1,000 frames or so); a
  neutron star's day the
  catalog's rotation, else (a spin under `tune::LEAST_SPIN_RAD_S`: the turn's rounding gives a star with no rotation
  3.5e-19 rad/s) drawn from the creation stream's `MathS`, never the thread stream, a spin about its pole; a black hole
  (`X`) by `database_to_black_hole`, each from the catalog's mass at its table's radius; any other class is a star. With
  no catalog age US's own fit gives one: the core's `fit_age` for a star, `usim::fit_compact_star_age` for a white dwarf
  or neutron star (`StarSpec::made_at_age`: the catalog age, else the fitted, else a thrown one's; a white dwarf of 1.3
  solar masses or more cannot be fitted). Its override carries `star: StarLight` from the body each frame
  (a black hole none)
  (`collision::star_light`), so SE's own sphere, sprite and light follow; when the body stops being a star (the core's
  stellar death turns the same body into a remnant) or is swallowed, the override goes `gone` and the remnant carries on
  as the main body (kind `Thrown`, listed in `ThrownStars`). Thrown star-like bodies (`worlds/make.rs`): `create_star`
  (age from the collision's thread stream, `Streams`: US's `ThreadSafeRandom` `NRandom` from the target's name, beside
  the core's `CreationRandom`; a refused draw drawn again, 8 at most), `create_white_dwarf` (1e6 yr),
  `create_neutron_star` (1e3 yr, day 1-499 h from the stream), `database_to_black_hole`; ages and ranges in `tune.rs`,
  masses in US's solar mass. Target creation never draws from the thread stream, so the panel knows the star a throw
  will make before its collision starts (`launch::made_size`). `ThrownStars` (bridge) lists every star-like body of
  `ThrownBodies` with its kind and luminosity. Drawn (`stars.rs`): SE's star sphere (`StarSurfaceMaterial`, a surface
  from SE's generator, seeded by the body's id) and its sun sprite (`SunSpriteMaterial`, `anchor.w = 2`: drawn at
  infinity along its `Transform`'s translation in pc, tinted by `system::disc_tint`), from a pool of 8 made on the first
  star and kept; components written per frame, a material only on a visible change; their light on everything else is
  `lights.rs`'s (below); a black hole is drawn as US's lens (`lens.rs`, below), never as a body.
  `system.rs` lends `star_sprite_mesh`, `star_noise_image` and `disc_tint` (made `pub(crate)` for this).
- What a collision lights (P8d-A1; port guide §9.2 row 10; architecture-throw.md B8 "P8d-A"). SE's lighting takes its
  suns from ONE list, `system.rs` `sun_list` (`system/suns.rs`): the system's star bodies that are not gone, then the
  loose lights (`LooseLights`, `body_override.rs`); `update_lighting` (every `BodyLighting`, so the ground, sky, clouds,
  rings, stations, far spheres), `viltrumite/light.rs` `free_light` (the hero, the props, the free camera) and `ship.rs`
  `update_ship_visuals` (SE's own ships) read it, and take their lights and intensities through `suns::shown`, so the
  copies cannot drift. With no loose light it is the old star list exactly (`suns.rs`'s test compares the
  old expressions bit for bit). A `full` light is a sun like any other (it can be the main light and the `(F/max)^0.35`
  reference); one that is not (a hot body) never leads while a full sun lights the place (`lights_at`, `main_light`),
  never sets the scale and is capped at the main light's intensity (`shown`), so a glowing rock cannot dim the daylight;
  with no full sun at all (the Sun gone, a rogue planet) the brightest hot body leads, measured against the scale's
  floor and capped at 1, a main sun's brightness (the P8d-A1 review: the Moon stayed dark beside a glowing Earth, and
  the hero showed 51 times too bright); a loose light with a non-finite or negative number is dropped; one with
  `on` does not light that body (and is no occluder of its own light in `free_light`: `system::disc_tint_except`). A
  loose main light casts eclipses from its place and radius (`eclipse.rs`, only while it lights); a loose extra light
  casts none; the ground's own eclipses (`terrain.rs`) go by the main light's place and radius, a thrown star's too.
  `update_lighting` is in `SystemSteps::Lighting`: whoever writes `LooseLights` runs before it.
  - `lights.rs` (after the bridge and the supernovae): every star, white dwarf and neutron star of `ThrownStars` with a
    luminosity (`full`, its `ThrownBodies` place, radius and temperature); the hot bodies by US's rule
    (`LightSystem.EmitsLight`: a body, not a fragment or black hole, whose blob colour's lightness is at least 0.003,
    `tune::HOT_LIGHT_K` 675.7 K where the shipped ramp crosses it, tested), their colour the blackbody's at their surface
    temperature, their strength `(R/R_sun)^2` times the visible Planck ratio against the Sun (`star_relative_luminance`,
    the CPU side of `usim/blackbody.wesl`'s, which a test reads; a Moon-sized body at 3,000 K is 1e-7 of the Sun's
    output, outshining the Sun from 20,000 km); a hot catalog target is one with `on` set to itself (it lights its moons,
    not itself); the 8 strongest (`tune::HOT_LIGHTS`). Fragments are no lights (US's fragment lights are developer-only).
  - Test aid: `throw rocktemp K|off` (`mod.rs`): rocks thrown from the camera start at K (to see a hot rock light).
    `throw effects` logs every loose light.
- Thrown bodies (P8c, `draw.rs` main world, `draw/gpu.rs` render world, shader `assets/shaders/usim/rock.wesl`): drawn as
  Universe Sandbox draws a fresh rock (port guide §9.2 row 8; the decompile's `rendering-surface.md` §5.2-§5.7, §5.18 and
  `rendering-surface/fresh-rock.md`). Every thrown body but a star, white dwarf or neutron star (`stars.rs`), a main
  body after a takeover too; a black hole is not drawn here (its lens is, `lens.rs`).
  - US's: the quad-sphere `QuadSphere_N2`..`N128` picked by its size on screen (`LoDHelper`), at least 4 px (US's
    `TransformToRenderSpaceSystem` rule: `px = H / (tan(fov/2) d) R`, under 4 a 4 px sphere); pushed in by the normal
    maps' alpha by `Roughness` (1 below 1e17 kg, 0 from 1e19 kg, by the current mass: a 10 km rock is a potato, 100 km and
    up round); coloured High / Mid / Low = c^0.6, c, c^1.5 of the outer material's `solidColor` (sRGB-decoded) by the
    height maps and the slope with `Contrast` (`CUSTOM_COLOR_ON`); URP lit at roughness 1 by the collision's sun (as the
    fragments: `fragments::Collisions`) and SE's ambient.
  - Its two maps, mixes, offsets and flips are its own (`ThrownBody::height_maps`, below: "A body's height maps").
    Ours: the contrast, drawn from .NET's generator seeded by its id (`fragments::id_hash`; the core holds no contrast,
    US's generator is unseeded and shared); a map the game does not ship drawn at mix 0; `Roughness` applied with or without
    the surface grid (US applies it only to a body with a tile, which in US every body has); `N8`'s missing tangents
    made as the other levels have them. The outer material comes through `ThrownBody::outer_material` (the bridge: the
    radial profile's outermost point, else the most prevalent material); its colour from `tables/material_colors.json`.
  - Without the tile (P6): no crater normal, liquid, ice, snow or heat glow; `rock.wesl` marks the hooks (`P6:`).
  - How: US's files are read on a thread at start (`start_loading`, about 0.4 s; the 16 height maps and their normal
    maps as two texture arrays, level 0 only, 64 MB: US reads level 0 alone). One instance buffer (`tune::ROCK_POOL`,
    256), indirect arguments and a uniform made at start, the meshes' buffers and the bind group on the first frame with
    a thrown body; one non-mesh item in the alpha-mask phase, one indirect draw per level, depth written. Nothing per
    body or per frame; with no thrown body nothing is written (`no_thrown_body_writes_nothing`).
  - Test pictures (10, 500 and 3,000 km, lit and at the terminator): `.optimize/scratch/run/throw_p8c/rocks_sheet.png`.
    To place the camera by a rock, throw it from the camera (`throw rock D 0.001 Earth`: 3 radii ahead on the line to the
    centre) and use `bodypos` along that line: `throw place` and `bodypos` are not in the same frame.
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
    world yet), the ambient is SE's `AmbientLighting` (US's SH ambient; the glossy environment is black space), the
    glow (P8d-A2): gas takes US's emission as it is; a SOLID takes US's ramp colour (its hotter cracks included) at the
    hit ground's brightness for that temperature, with the ground's knee (`blackbody.wesl` `knee_glow`, `tune::GLOW_KNEE_K`,
    `GLOW_STEP`, `GLOW_MAX`; in its collision's sun's surface radiance, `fragments::Collisions`, times SE's self-emission
    setting), so it stands to its sunlit side as the hit ground's glow does. Why: US's emission (radiated power through
    its brightness filter, flat from about 870 K) plus the old bloom stand-in (`SOLID_GLOW_EXTRA`, gone) put every
    channel on ACES's shoulder: at 3,000 K every fragment was one cream (green 236-240, blue 195-204 over all its
    pixels; now green 178-194, blue 114-137: `.optimize/scratch/run/throw_p8da2/frag_pair.png`). `draw_maps.wesl`
    `glow_of` is the same maths with its own copy: it should call `knee_glow` (not this task's file). The surface
    kernels' composer pastes all of `blackbody.wesl` into `draw_maps.wesl`: no name there may repeat one of that file's.
    The gas drawn at half resolution (`GAS_DIVISOR`, below),
    `SORT_GAS` (the gas drawn back to front: US computes the sort and throws it away, RF §4), the pool
    (`FRAGMENT_POOL`, 8,448: over it the biggest on screen are drawn, one warning), each fragment's birth look (mesh,
    dull brown/grey colour, gas noise offset) drawn from its `BodyId` with SplitMix64 (`birth_look`: a fragment keeps it
    for life and runs repeat; US draws it from `UnityEngine.Random`).
  - How it is drawn: one instance buffer, its light indices, five indirect argument records and a uniform, all made once
    at start (the meshes' two buffers and the bind group on the first frame with a fragment); written in place each frame
    with fragments; nothing per fragment or per frame, no entity, no Bevy asset written. The solids are one non-mesh item
    in Bevy's alpha-mask phase (US's queue AlphaTest; as the scatter's) issuing four indirect draws, opaque and depth
    written in the main pass with the planet; queued from the frame just extracted (Bevy queues before it prepares: they
    used to come a frame late), and the phase is touched only when that changes. The gas (`gas_pass`, after the main pass
    and the clouds, before the solids' upscale) is drawn at half the solids' size (`tune::GAS_DIVISOR`) into ONE target
    cleared to nothing, then laid over the solids' corner (`LoadOp::Load`, One / OneMinusSrcAlpha: the same as blending
    each puff over the scene); no depth attachment, each puff reads the scene's depth (the full-size pixel under it) for
    US's soft edge, which also hides it behind anything. The target and its bind group are made once and remade only when
    the view's size changes, the depth's bind group only when the depth texture is another one (`GasTargets`). Measured
    at 3440x1440 in the review's scene (fragtemp 3000, no surface grid, two runs agreeing): `throw_gas` inside the cloud
    2.53 / 2.80 / 3.04 / 2.32 ms (9.16 / 7.50 at full size), at its edge 2.25 (6.70), from 63,000 km 1.15 (3.00); the
    wgpu counts stay put over 600 frames with gas on screen. Under 2.5 ms everywhere would need a third of the size or
    puffs at US's own size (the physics' puffs are oversized until P5). Both land in the HDR scene before `se_bloom` and
    the exposure; puffs behind the volumetric clouds still show through (the clouds write no depth). Pipelines are queued
    at start (solids for 1 and 4 samples, gas for both depth kinds, the composite), not in `pipeline_watch.rs`
    `WARM_ORDER`, whose entries are the ground's material variants only.
  - Frames: US's meshes are left-handed; they are converted once, when loaded (`convert_mesh`: z negated with the normals'
    and tangents' z, the tangents' w negated, each triangle reversed), so they are counter-clockwise outside and the
    ported shaders run unchanged (`the_stones_face_outward_once_converted`). Places: camera-relative in f64, reduced to f32,
    scaled by the far-space factor of the collision's centre (`ThrownBody::centre`), as a planet's parts share their
    centre's: depth agrees with the planet, the scatter and the thrown bodies.
  - With no fragment nothing is written (`no_fragment_writes_nothing`), so nothing is extracted or drawn.
  - `throw fragtemp K|off` (in `mod.rs`, not `dev.rs`) forces every fragment's drawn temperature (its glow computed as
    US would for it: `σT⁴/1000`), to compare the look with US's pictures while the physics heats fragments far more than
    US does (until P5).
- Collision dev commands: `throw rock|iron|ice DIAM_KM SPEED_KMS [TARGET [LAT LON]]` and `throw
  star|whitedwarf|neutron|blackhole MASS_SUNS SPEED_KMS [TARGET [LAT LON]]` (from 3 of its radii ahead of the
  camera, at the target's centre or a surface spot; `launch.rs`, shared with the panel's click), `throw place KIND SIZE X Y Z VX VY VZ [TARGET]` (relative to the
  main body, m and m/s), `throw reset [TARGET]`, `throw state` (also each star-like body's kind, light, temperature and
  radius, and a star target's light as SE draws it), `throw trace FILE|off` (the recordings' `frames.csv`
  columns), `throw quirks us|game`, `throw suns on|off`, `throw poison [TARGET]` (the safety net's test: the main body gets a velocity no world
  can hold). Refused, with the reason in the log and nothing changed: a fifth target; a body that cannot be made (a
  mass outside its kind's panel range, the physics refusing 8 ages); a throw from the camera whose start would touch the target, lie inside it or past the point aimed at, or touch,
  lie inside or behind (between the camera and the start) another body of its collision (a thrown body, one still waiting
  to join included, or a solid fragment of 5 km or more), with how far to back away (to where the start is one rock radius
  clear; `launch::plan`, `launch::clear_of`); any throw at all, `throw place` too, whose start touches any of those
  (`worlds::ready`: nothing is ever started overlapping something; ten rocks at one spot made a body non-finite); a
  target that is not in the active system; any number that is not finite or out of its range
  (`worlds::check_throw`: a diameter above 0 and at most 1e10 km, a speed at most light's, a start within 1e14 m of the
  target, raised from 1e9 km and 1e13 m so the panel's 1e9 solar mass black hole can be thrown; the `override` arms'
  numbers must be finite too).
- The dev command (it stays in the game): `throw override NAME scale S`, `ramp S0 S1 SECS` (the scale going from S0 to S1
  over that many real seconds, then holding: a size that changes every frame), `offset X Y Z` (km from the orbit's place),
  `gone`, `star LUM_SUNS TEMP_K`, `throw override off`. Arms for one body add up (a scale replaces a ramp). A command
  with bad arguments is refused before anything is set. Dev overrides are written before the bridge, so on a body in a
  collision the collision's override wins (the command says so). The log says `throw: override ...`. `throw camera` logs where the
  camera is on the nearest body to the centimetre (for round trips of size).

- The Throw panel (P3, the spec's "try-point B"). Since 2026-12-07 the button and the panel's title read "Universe Sandbox" (the user: "change the menu button from 'throw' to 'Universe Sandbox'"); the code and these notes still call the feature Throw. In free flight the button in the main toolbar (after Mods; `hud.rs`,
  `HudState::show_throw`) opens a panel docked top right, left of the filters toolbar (`panel.rs`, 260 px; at 3440x1440 it
  stays that size in the top right). It shows only when the button is on, in free flight (`sandbox::Mode::Fly`), with the
  interface shown (not `hud.hidden`, not `ModControl::panels_hidden()`) and not in photo mode (B: `PhotoMode` Manual or
  Auto) (`click.rs` `Gate`); collisions run in every mode. Its choices (`ThrowUi::launch`: a `launch::Pick`, rock, iron,
  ice or a star kind; the size, a diameter or a mass in solar masses by kind; the speed relative to the target) last for
  the play session, never saved. The Stars row's presets (`tune::STAR_PRESETS`) set the kind and mass; the Size slider
  takes the kind's range; picking another kind keeps a size inside its range, else takes its preset. The hover's body
  is made as the throw would make it (`ThrowUi::made_size`, cached by choice and stream): its real radius for the
  refusals and its mass for the preview; one that cannot be made is a refusal with why.
  One width for every choice (the final review, part 2: a star's "solar masses" widened it by 19 px and moved the buttons
  under the cursor): the Size and Speed rows are `panel::slider_row`, what is beside the slider on the right and wrapped
  to leave it at least `tune::PANEL_SLIDER_MIN_PX`, the slider filling the rest; a new row must not be wider than the
  panel either. Every line is in the panel's normal text colour (`.weak()` read at 1.1:1). The panel's words are a
  player's: separators and a sensible unit (`panel::distance`: "back away 3,048,286 km", AU past a tenth of one), "an iron
  ball", "past the point you aimed at", a lag as the game shows a time speed ("lags: runs at x12,345"). The surface-off
  line is a player's too (`surface/setting.rs` `Off`: "Surface map off: this graphics card cannot run it, so the ground
  will not change"); the technical reason ("float textures", `SE_THROW_SURFACE=0`) goes to the log only.
- The info panel (`hud.rs`) shows a body in a collision as the simulation has it: a star's luminosity and temperature
  from its override's `star` light, a planet's average temperature from its world body (`ThrowWorlds::
  target_temperature_k`, "15.0 °C (288 K, simulated)"); with no override, SE's own lines.
- Aiming (`click.rs` `track_aim`, every frame while the panel shows and the cursor is not over the interface; the
  geometry is `aim.rs`, pure and tested): a ray from the camera through the cursor (`overlay.rs` `View::ray`), and in
  this order (since the fix round: a click beside Earth with the markers hidden went to an asteroid 1.35 AU away):
  1. a body drawn 3 px or more in radius that the ray hits, as its ellipsoid as it is now (`SystemBody` place, turn,
     radius, shape; gone ones skipped), the nearest first, giving the spot's latitude and longitude; the thrown bodies
     (`ThrownBodies`, kind Thrown: also a main body after a takeover, whatever its kind: a destroyed target's heaviest
     piece is one, `Collision::others`) likewise as spheres;
  2. else a drawn body the ray passes within 2 radii of: aimed PAST it, at the ray's point nearest its centre
     (`tune::BESIDE_RADII`; ours, so a throw can be made to miss or bend down onto it);
  3. else a marker the player can SEE within 14 px (`overlay.rs` `Marker::seen`: its marker or label is drawn by the
     filters, among the 400 drawn, `MARKERS_DRAWN`; the same rule the overlay draws by), aimed at the centre; a tiny
     thrown body likewise (its stand-in is always drawn).
  A click that aims at nothing picks as it always did. The markers are looked up by body once a frame (a small map,
  reused), not searched for each body: the reviewer measured the old search at 0.55 ms a frame. Stars are hit like
  anything and are targets like anything (P7b-game).
- The path preview (`preview.rs`, pure and tested; drawn by `click.rs` on the overlay's layer, no GPU objects): from the
  start (3 rock radii ahead of the camera on the line to the aimed point, `launch::plan`), the rock and the target alone
  as two bodies, worked out exactly (universal-variable Kepler steps, which also cover a fall straight at the centre),
  with G times BOTH masses (the target's as the game has it now, `ship::body_mass_now`, plus the rock's from
  `usim::rock`, kept per choice): measured, it lands within 0.3 s of the real first contact (4,327.4 s against 4,327.2;
  10,721.6 against 10,721.3) and 3 km of its place. It ends at first contact (the rock's centre within its radius of the
  target's ellipsoid), with a ring and the arrival time, or, missing, at its closest approach, marked, with "misses".
  Limits: the target is taken as fixed in its own frame; nothing else of the collision pulls. The ring stays where the
  rock meets the surface in space (where the player will see it hit), but the planet turns meanwhile (20.7 degrees during
  a 10 km/s head-on throw at Earth from 60,000 km), so the latitude and longitude the panel gives are those under the ring
  at ARRIVAL (`preview::arrival_lat_lon`, the catalog's spin over the flight time): "lands at 23.3 N 28.7 W in 1 h 22
  min" (aimed at 23.3 N 8.0 W; the real contact, measured at 1,000x: 23.27 N 28.73 W). At a thrown body that is itself
  moving (over 1 m/s relative to its collision's main body, `tune::MOVING_TARGET_MS`) the preview would be made up, so it
  makes no landing claim (`preview::outlook`): the Target line says it is a moving body and gives its distance and
  closing speed (on the camera, taken to stand in the main body's frame), the path is a plain straight aim line.
  The panel's Target line gives the name, the distance to its centre, where and when it lands in game time and at the
  time speed now, "misses", the moving body, or the refusal (red crosshair; how far to back away). Long names are cut
  with an ellipsis (the Collisions rows too, so they never run into their Reset button).
- One instant, one frame (`launch.rs`, since the fix round): a throw is worked out as the camera's place RELATIVE TO the
  body aimed at, both as drawn (`launch::Planned`: camera, start and velocity from that body's centre), and that relative
  start is what the world gets, from its main body, whenever its next frame runs (`ThrowWorlds::frame_centre`: the
  target's catalog place only converts and cancels out). It used to be placed from the drawn body and converted with the
  catalog place for the current date, a frame's orbital motion apart: the first throw started 57 km off at 1,000x and
  43,654 km off (a miss where a hit was previewed) at 100,000x. Now the hover, the log ("59985.000 km from the centre")
  and the world's start agree to the metre at every speed; `throw place` goes the same way.
- The click: the overlay keeps the one click rule (`overlay.rs` `pick_on_click`: under 4 px of movement between press and
  release, not pressed over the interface); while the panel aims at a body it hands the click over (`ThrowUi::clicked`)
  instead of picking, and `click.rs` `take_click` throws EXACTLY the plan the panel shows (`launch::throw_planned`, the
  dev command's own function after its planning, with the same refusals and messages, one log line each), checked once
  more against the collision as it is then (a rock thrown a frame before, still waiting to join, refuses the next click
  at the same spot), or, when the panel shows a refusal, nothing: that refusal is logged and shown. A throw selects its
  target. A refusal (a fifth target, too close, crowded, a star) shows in the panel for 5 s. A drag still looks around;
  a click on empty sky picks as before; a click on the panel never reaches the overlay.
- The panel yields to the interface's windows (`panel.rs` `yielded_top`): when it would cover one (the Settings window at
  1280x720 sat under it), it moves down below it if it fits there, else it is not drawn while the window is open.
- The Collisions list: each target, how many were ever thrown at it, on its way (nothing touched it yet) / merging
  (something did and bodies besides the main one are left) / settled, the speed it really runs at when it lags (over half
  a real second's worth behind), a Reset button each and Reset all; "physics is frozen" while paused or running backwards.
  Note: without the arrival guard no collision ever lagged in tests (the core keeps up even at 100,000,000x: its
  fragments leave and are removed within a few frames); the guard makes a world lag for the frames before a contact.
- Panel test commands (they stay in the game): `throw panel on|off`, `throw ui KIND DIAM_KM SPEED_KMS`, `throw aim X Y|off`
  (the cursor taken to be at that window point: hover, crosshair and preview follow), `throw click [MOVED_PX]` (a press
  and release at the aimed point so far apart, through the overlay's rule: 4 or more is a drag; dropped over the
  interface, as a real press there is), `uiclick X Y` for its buttons. `throw state` logs the panel first: open, the
  choices, the hover (body, lat / lon, distance, arrival or misses or the refusal, the previewed first contact and its
  place) and every button's centre for `uiclick`. `SE_UI_OPEN=throw` opens it at start.

- A collision with a star's look (P8d-A2; port guide §9.2 rows 11, 12, 14, 15; the decompile's
  `rendering-impacts.md` "RI" and `rendering-stars/compact-objects.md`). All from the core's report in a frame its
  world was stepped, aged by the world's `simulation().time_delta` (frozen while paused), random draws from .NET's
  generator seeded by a body's id (`marks::Draws`; US's are unseeded), dropped with their collision.
  - Shockwave rings and glow marks (`marks.rs`, RI §5.2-§5.4): from `ImpactStarted` (with its pair's `impact_event`), US's
    gates (hardness 0.02; a ring when the struck body is a star, white dwarf or neutron star and the impactor a body,
    both generations at most 1; a mark when the impactor is a fragment, type None or generation-0 ice). A ring's reach,
    speed of sound (by the most prevalent material, `data/t08/materials.json`), 1.01 shell, `T x 1.5` and brightness
    `(1 - ext/max) 10 hardness` are US's; small impacts give a filled disc (US's formula: the front's falloff is wider
    than the reach). A mark: size `clamp(r/R, 0.01, 0.1) U(2, 4)`, life U(1500, 3000) s, US's envelope; it lies on the
    struck body's ground as drawn (`ship::ground_on`, the dent included) within `tune::MARK_GROUND_RADII`, else on its
    radius. A struck catalog target is drawn from its `SystemBody`, a struck thrown body from `ThrownBodies` (what is
    not in `ThrownBodies` is the target). Measured: a rock of 800 km into Earth at 15 km/s left 786 marks over its
    fragments' fall, all gone some 3,000 s later; a 2,000 km rock into the Sun a ring living 32,000 s (faint against
    SE's blown-out solar disc: SE's star is far brighter than US's ring scale assumes).
  - Supernovae (`nova.rs`, RI §5.9): 60 blobs (US's High) from `Supernova`, moved in closed form (US's per-frame sum
    of its slow-down, tested), drawn with US's `Cube` and `SRP/NovaGalaxyParticle` maths, back to front; the nova's
    `cb0[132].x` is taken as `_Time.x` (real seconds / 20, the decompile's likelier reading). The light goes to
    `LooseLights::set(LooseSource::Novas, ..)`, `full`, at the star's place, its luminosity the shell's
    (`SupernovaLight`), ended at `ShellDissipated` (`tune::NOVA_LIGHT_ENDS`; US leaves it on); its temperature (SE's
    lighting wants one) the blackbody whose colour (US's 1x512 ramp) points the nearest way to US's crab-lookup light
    colour; SE's lighting takes it through `sun_list` like any loose light (above). Two Suns meeting both go Type Ia: two novas, shells gone after
    27 and 29 days (`.optimize/scratch/run/throw_p8da2/novafar_sheet.png`).
  - Drawn by `draw/effects.rs` (`usim/effects.wesl`): one pass after the clouds, over the solids' corner (`LoadOp::Load`),
    before the upscale and bloom, depth tested in the shader against the scene's depth (no attachment); one pooled
    buffer a kind (`tune::RING_POOL`, `MARK_POOL`, `NOVA_POOL` x 60), pipelines queued at start, the meshes
    (`QuadSphere_N8`, `Cube`) and bind group on the first effect; the files are read on the rocks' loading thread.
    Cost at 3440x1440: 0.77 ms inside a nova's cloud, 0.07 ms from 5 AU, marks under 0.05 ms. Limits: the clouds write no
    depth, so a mark under a cloud deck is added over the clouds (the gas puffs' limit too); a nova's blobs share one
    far-space factor (its light's place; US moves each blob into render space on its own) and are drawn after the rings
    and marks whatever their depth. At start the effects make 4 buffers and the lens 2 (about 41 KB, made once) and the
    effects' 4 textures are loaded: the idle counts are that much over a game without them.
  - Black holes (`lens.rs`, `usim/lens.wesl`, compact-objects §5.1): US's screen-space lens, run AFTER SE's bloom and
    before the exposure's tone mapping (US: before its post-processing; this engine's bloom has no threshold and spread
    the sunlit Earth into a small hole's disc, (39, 50, 65) at 31 radii; now (0, 0, 0) at 100 and 30 radii), through the
    post-process copy (its two bind groups kept) and the scene's depth (read at the solids' corner size), the holes
    farthest first, at least 2 px (US's minimum, which stands in for its 2-px dot). US's three slips (§5.1 lines 266-277;
    architecture-throw.md B8, "The lens's three slips") are fixed behind `tune::LENS_FROM_WITHIN` (US shows nothing of
    a hole within 4 radii; here the pull is US's re-expressed in the angle θ between the ray and the hole, `lens.wesl`
    `angle_pull`: `s = (D/4R) sin θ` from outside, US's own on the view axis, and `sin θ` toward the hole, none away,
    from inside, so the picture is the same at 4 radii from either side and the pull fades smoothly to nothing by 90
    degrees; black where the ray meets the horizon, all black inside it; checked at 0.4, 1.14, 2, 3.9 and 4.1 radii
    looking at, beside and away from a 1,000-sun hole: `.optimize/scratch/run/throw_p8da2/lens3/sheet.png`),
    `LENS_DEPTH` (the scene nearer than the hole's centre is left alone) and `LENS_PULL_AT_HOLE` (the pull round the
    hole's place on the screen, US's `1 - tgt` becoming the mirror about it); off, US's own exactly (pictures of both:
    `.optimize/scratch/run/throw_p8da2/lens2/on_sheet.png`, `us_sheet.png`, `edge_pair.png`). Cost 0.05 ms at
    3440x1440. Glow marks are not gated on the struck body's `Heat.EmitsLight` (RI §5.2, §5.4): the core hands no such
    value out, and US's default is true.
  - `throw effects` logs the rings, marks, novas, lensed holes and every loose light.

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

## The surface map on the GPU (`surface/`, P5b, P5c)

- What it is: in Universe Sandbox every planet, moon and thrown rock (not stars, black holes or fragments) has a tile in
  a big set of float textures, its surface map: per texel the sea-level temperature, the height, the crater's dent, a
  rim mark, four material layers (liquid, gas pressure, solid, snow), flows. Small GPU programs ("kernels") heat it, dig
  craters, move, mix, melt and boil the materials; sums of it are read back and give the body its surface temperature,
  sea level and material masses. The core (`se_core::usim::surface`) does everything US does on the CPU and lists each
  frame's GPU jobs; `surface/` runs all 35 kernels. **On by default** (since P5c).
- Switches: `SE_THROW_SURFACE=0`, or `ThrowSurfaceGrid "off"` in `settings.cfg` (`auto`, `off` or 256/512/1024/2048;
  no menu entry; `settings.rs`). Off, or on a graphics card that cannot read and write float textures in place: no
  kernel, texture or buffer of this module is made (the log says so once), every collision uses the single-point
  temperature and the panel shows one line why. The decision is made on the first frame (after the settings load):
  switch, then the adapter, then the shaders, whose pipelines Bevy's cache builds in the background.
- Size (`tune::surface_resolution`): US's own rule (`determine_best_atlas_size`) on the card's video memory
  (`graphics::video_memory_mb`, read once at start): over 6 GB the first collision's set is 4096×2048 (1.6 GB), over 4
  GB 2048×1024, over 1.5 GB 1024×512, else 512×256 (~30 MB); the other three sets one step smaller. Unknown video memory:
  8 GB on a discrete card, US's smallest on any other: a small or integrated card runs the same physics on a coarser
  map. `SE_THROW_SURFACE_RES=N` (a US size) overrides. A set wider than the GPU's largest texture is tried one size
  smaller down to 256; failing that the collision runs without a grid. No wgpu error scope is used (removed 2026-12-07):
  wgpu keeps one scope stack per thread, Bevy's pipeline cache pushes and pops its own around every shader it compiles
  in the background, and the two interleaved on one stack, which wgpu answers with a panic (3 of ~12 test runs that
  threw right after start). What guards the set now: the adapter check (read-write float storage) and the size from
  the card's real video memory; a set the card truly cannot hold would be wgpu's uncaptured error. The set is made,
  and the world's grid switched on at its size (`set_surface_resolution`, `set_surface_grid`), before the world's first
  step.
- Runs: the bridge's hook (`surface/hook.rs` `SurfaceHook`; the switch and size in `setting.rs`, the render world's
  systems in `render.rs`) gives each new collision a set, readbacks back before each step, the frame's jobs to the
  render world after it. The render world (`executor.rs`) runs them in the render graph,
  each as `kernels::expand` splits it (MaterialInFlow one slot at a time from the slot's map into tempSurface, then a
  swap: the core asks for old-value neighbour reads, US races in place; a CopyFromArray of several seeds one seed each),
  and maps readbacks after the submit (`readback.rs`). A swap happens only after its job ran; a job that cannot run
  stops that world's frame and the bridge ends the collision like the NaN safety net (`worlds.rs` `Collision::broken`).
  The render-only kernels (normals, phase colours) are skipped until the drawing calls `SurfaceGpu::draw_surface_maps`
  (their influence-map clear still runs). `SurfaceAtlases::maps(target)` gives the drawing the textures playing each
  role now (`SurfaceViews`).
- Pool (`atlas.rs`): at most 4 sets, made on first need, reused, never freed (24 textures a set). Bind groups: an LRU
  cache capped at 640 (one Earth collision uses ~100). Constants and records go into two pooled buffers written once a
  frame (the record buffer's first 1 MB is never written: empty buffers bind there and read 0); seeds are packed straight
  into the upload buffer (32 MB in ~1 ms).
- Seeding (`seed.rs`): the target's tile gets its heights from the game's loaded terrain (16 bands sampled and cleaned
  off the main thread) and the game's sea level; the world waits for it (in a test run's fixed frames on the spot).
  Starting a collision on Earth is NOT invisible yet: the readbacks give 286.95 K (the lapse-corrected mean of the
  289.14 K profile), a sea level 25 m below the seeded one (US's 4-point curve) and 6.8 % less water (US sets the water
  mass from the ocean the seeded relief holds): core-side, `.optimize/scratch/throw_briefs/p5c_for_core.txt`. A target
  whose ground SE has not loaded (Mars thrown at from Earth's orbit) cannot be sampled (the game has no CPU height
  generator: `GroundSampler` copies loaded grids only): its tile keeps US's own `InitializeElevation` from its height maps
  (below); the seed's log line says which seed was used and from which maps.
  In real time the seed costs ~2.4 ms on the main thread (0.8 of it in the core's `seed_surface`, measured 2026-12-07);
  in a test run's fixed frames the hook waits for the bands on the spot, so its log line's "ms on the main thread" (~80)
  is that wait. The throw's own slow frame (48 ms) is before any seed: ~28 ms from the `throw` command to the
  collision's start (launch and the target's making) and ~5 ms making the set (`grid_for`).
- A body's height maps (P7c): the core makes them (`Body::height_maps`, `usim::surface::HeightMaps`; `usim::create`
  as US's creation path does) and nothing in the game picks its own. A collision keeps the creation stream its target
  was made with (`worlds.rs` `Collision::random`) and gives each thrown rock `initialize_appearance`'s draws from it, so
  runs repeat. Readers: `InitializeElevation` (the core names the two maps in its job; `executor.rs` binds the 16
  shipped `planet<N>_height` maps as one view a layer of the rocks' own array, `RockAssets::heights`: no texture is made
  for it; a world waits while those files load), the rock look (`bridge.rs` copies them into `ThrownBody::height_maps`,
  `draw.rs` `look`) and `throw maps` (logs them). The 13 catalog bodies' own maps (`Textures/Planets/earth_height`, ...)
  are NOT shipped (decided 2026-12-06): `kernels::stand_in_missing_maps` binds Unity's grey there in the main world
  with one log line naming map and body (a flat tile; it never ends the collision). A body US does not know (an
  exoplanet, Triton) gets two of the 16 maps and a relief from them.
- Kernels: one WESL file each in `assets/shaders/usim/surface/` (+ `grid.wesl`, `records.wesl` appended to each), ported
  op for op from the `.asm` (ChangeSeaLevel and ChangeMaterialVolume from their own folders' `.asm`; same-named kernels in
  `ComputeUtils` are older ones), constants from the naga literals. Every D3D `max`/`min`/`saturate` that drops a NaN is a
  `d3d_*` call. Quirk bits T2.2, T2.3, T2.7 (cap, boiling point), T2.9 (liquid, gas) beside US's code.
- Tests: `cargo test -p se_engine --profile agent throw::surface` (two-file tests of every constants struct and record,
  bindings against the WESL, the core's jobs bind and split, the bind-group working set); `... throw::surface --
  --ignored --nocapture` runs `throw selftest`'s 46 checks on this GPU (SI §8, STF §8, FR T2.7/T2.9's worked values,
  US's LiquidDiffusionTest, GasDiffusionTest, MaterialTransferTest through the whole loop, InitializeElevation from two
  shipped maps against the arithmetic by hand) and the recorded scenes replayed headless with the real kernels and
  readbacks (`selftest/us_tests.rs` `replay`; need the decompile, ~5 s each): `r6b_replay_with_the_grid` (prints),
  `r3b_replay_with_the_grid_holds_the_surface_temperature` (HOLDS Earth's surface temperature to R3b's over 600 frames
  under US's quirks, at US's own R5-against-R3b spread × 1.5: 10 % while it heats, 3.6 % on the plateau; and the
  births, 1,602 against 1,595, none after frame 300; prints the game's set: 8 % cooler, 1,465 births) and
  `r4a_replay_with_the_grid` (prints; see "Hot surfaces" below).
- Hot surfaces (2026-12-07, the surface-heat task): the grid reproduces R3b (Moon into Earth at 10 km/s) in the game too:
  `throw place rock 3244 -13264856 0 0 7829.8 0 0 Earth` at `rate 600` gives 1,724 K at 3,010 s and 1,836 K at 6,000 s
  (US 1,730 and 1,846), births ending by 2,000 s. `throw rock 3244 10 Earth` is NOT R3b: launched at 10 km/s from 21,510
  km it hits at 12.8 km/s (1.63 times the energy), Earth sits at ~2,450 K and sheds gas for ever, as US's own R3c
  does (Earth at 2,000-3,670 K, 1,792 volatile births, 5 a frame to the end). The shedding line is ~2,400 K
  (volatilization needs ~1,400 kg/s of atmospheric loss: 0.02 kg/s at 2,216 K, 7,700 at 2,464 K), and a hot Earth
  cools at ~5 K an hour (surface heat capacity 2.9e8 J/(m² K), a steam greenhouse's emissivity factor 0.81). At long
  frames (300 s and more) one fragment skimming the planet for a few frames heats it by thousands of K (US's impact
  heat is the event's power times the frame's length over a shock cap that grows a frame's travel: `r4a_replay`'s
  doc); half-length frames (5 s against 10) run R3b ~7 % hotter. `throw state`'s surface lines give the heat inputs. `throw surface dump ["BODY"] [MAP] FILE` writes a target's datamap tile, or MAP's (`acc` the
  accumulated phase, `mat0`-`mat3` a material slot: x liquid / ER, y gas Pa, z solid / ER, w snow) (the rest of the line
  is the path, spaces and all; a body name goes first, in double quotes; `"rock"`, `"iron"` or `"ice"` names the first thrown
  body of that kind); `throw state` lists each target's sea level, surface
  temperature and surface materials as the core holds them.
- Speed (3440×1440, one Earth collision at 4096×2048, `throw_surface/elapsed_gpu`, `timing frame`): 2.1 ms the first
  20 frames, 2.5-3.7 ms later before contact (more material slots in play: 10 then 14 jobs a frame, and a readback
  chain every other frame, +1.5 ms by the test's wall clock), ~9 ms around a Moon-sized impact (ImpactArea, ImpactInfluence, MaterialTransfer loop
  over every impact record per texel, as US's do), 3.3 ms after; its CPU time ~0.1 ms. Where it goes kernel by kernel:
  the ignored test `surface_kernel_costs`. The kernels are bandwidth-bound over two 2048×1024 tiles; nothing further can
  be cut without changing a result (dispatching the reductions over the tiles in use only changes a new body's first
  readback, which reads its tile from before it had it, as in US).
- Gotchas: the `.asm` text can misprint a swizzle (check the `.dxbc` or naga); `target`, `common`, `filter`, `out` are
  reserved in WGSL; Vulkan may round 0.5 to 127 or 128 in an RGBA8 write; area sums move ~1e-4 relative with the GPU's
  sine (as on D3D).

## The hit planet's ground (`surface/draw.rs`, `draw_gpu.rs`, `mapping.rs`; P6a)

- The surface maps swap roles every job, so the ground never binds them. Each pool set gets three Bevy images made with
  it (counted in its MB in `throw state`, never freed): `state` RGBA16F (x the dent from the start in m, yzw the glow;
  one extra row with each pole's mean), `look` RGBA8 array of 4 (liquid transmittance + wet mask, liquid light + the
  weight, ice and snow as one cover, what still stands: P6b below), `start` RGBA32F (the start's sea-level temperature,
  crater depth in m, the weight so far, the temperature now). 80 MB for the 4096×2048 set. The dent is in the START's
  metres (the elevation range when the start was taken, `DrawState::start_range_m`): the ground is built in catalog
  metres and drawn `scale()` times, so a merge keeps a crater in place and to scale (in the range now it grew twice). The tile is resampled to the largest tile's size, so a grid-size change never
  moves them.
- Our pass (`draw_maps.wesl`, not US's) runs after a collision's jobs: the start copy once (`tune::DRAW_START_AFTER`
  frames after the seed's jobs, or after the tile is made when not seeded), then a fill every `tune::DRAW_FILL_EVERY`
  frames only while the target's ground is drawn (`px_radius > 0.5`, not gone) and its jobs ran. US's per-pixel maths
  (rendering-surface.md §5.6, §5.9-§5.11) is done per texel there. The glow (P8d, `draw::GLOW_STORE`) is US's ramp colour
  at SE's own brightness for ground that hot (planet.wesl `thermal_emission`: Planck against the star, by luminance), in
  the star's surface radiance; the ground multiplies by its light's star radiance and the self-emission setting. US's
  strength saturates at 866 K and drew every floor alike, far over sunlit ground for weeks. Measured (100 km rock, 20
  km/s, Sahara): the floor is 5,300 K minutes after, 2,170 K at 3 days, 1,320 K at 14, 720 K at 90; in SE's scale 2,000 K
  is 36 times sunlit ground (albedo 0.3), 1,500 K half, 1,200 K a hundredth. Planck alone whited out the view from 250
  km for days, so `glow_of` (the ONE function, `draw_maps.wesl`) has a soft knee: above `tune::GLOW_KNEE_K` (1,500 K)
  each doubling of the physical brightness adds `GLOW_STEP` (0.25) of the knee's, up to `GLOW_MAX` (3) times it, the
  colour still US's ramp. Measured: pixels at 245+ in all channels from 250 km minutes after a 100 km rock 30.6 % to 0 %;
  day 14 (below the knee) unchanged; the crater disc's luminance spread from orbit at day 3 sd 5.9 (US: flat) to 9.8. The
  stored glow is times the texel's weight (0 untouched), so the ground and the gas giants' decks read it as it is. The
  rule lives ONCE, `blackbody.wesl` `knee_glow` (the solid fragments call it too; `glow_of` adds the storage scale); a
  non-finite temperature gives no glow. Far from the star the knee's brightness is at most `tune::GLOW_KNEE_LOCAL` (0.6)
  times the sunlit ground there (`draw::knee_local_cap`, albedo 0.3 under the sun overhead; `knee.w`, which the fragments
  leave 0): Earth's own ratio is 0.556 at 1 AU (0.575 at aphelion), so Earth keeps the 1,500 K rule; at Jupiter the
  fresh patch went from 15 % / 64 % of pixels at 245+ (orbit / inside the deck) to 0 %. No sun: no cap. The weight counts only what a collision does (a crater past `tune::DRAW_CRATER_M`, heat past
  `tune::DRAW_HEAT_K` over the start) and never falls. `draw_surface_maps` is on only while such a ground is drawn.
- `SurfaceDraw` (main world) tells the ground per target: the images, their size, the elevation range, the turn from
  SE's body frame to the tile's (`mapping.rs`: ONE mapping, seeding uses it too). An entry comes once the render world
  says the start copy was taken (`DrawStarted`), so a reused set never shows its last collision; it goes when the
  collision ends. `terrain.rs` `apply_surface_draw` rewrites the target's node materials then (64 nodes a frame), never
  per frame; every other body binds 1x1 black stand-ins, so the ground's pipelines are the same always (no compile at a
  throw). `planet.wesl`: `surf_vertex_dent` (Catmull-Rom over 16 texels, along the radial up, not the sea surface or a
  giant), `surf_ground` (the normal tilted by the dent's true slope, then the weight; nothing more is read where it is
  0), the overlay in `lit_ground` (liquid, cover, glow by the weight) and SE's sea fading by it.
- Gas giants (P8d-B): the trace pass of the volumetric decks binds the giant's `state` map (`volumetric_clouds.rs`
  binding 32, `CloudView::surf`/`surf_turn`; a 1x1 stand-in on every other body) and `deck_tile_glow` adds the hotter of
  the giant's own glow and the tile's at the point. Measured: a 3,000 km rock at 40 km/s into Jupiter leaves a bright
  patch, red and structured 6 days later, on the flat bands from orbit and on the decks from inside. `CloudView` and its
  shader twin have the two-file test (`the_cloud_view_is_the_shaders`).
- `throw surface glow off|on` (a test aid): the draw maps carry no glow, so the ground under a hot crater can be seen
  (fills after the command; the glow otherwise outshines it for the first days).
- The dent the ground draws is smoothed where the collision touched (`draw::SMOOTH_TEXELS`, `draw_maps.wesl`
  `drawn_dent`: the median of 5×5 texels; ours, presentation only, the tile untouched): US's ImpactArea pulls a crater's
  depth to a later impact's own at that impact's centre (FR on T2.2), so ejecta leave texels up to 1.2 km proud of a
  floor (still so under the game's fix set). The median takes single ones (95th percentile step 1,170 m to 38 m); a later
  impact's whole small crater (a patch of 3+ texels) stays. Every reader (ground, scatter, CPU copy) reads it.
- SE's sea where the ground changed follows the tile's WATER slot (`draw_maps.wesl` binding 11, `DrawOrder::water`), not
  any liquid: a melt of rock is a liquid too (US draws it as one). With no water slot, any liquid (as before).
  In the draw map only, the water mask fades as the bedrock melts. See the lava section in
  `docs/notes/rendering.md`. Keep the simulated quantities unchanged.
- The dent's WGSL is ONE module, `usim/surface/dent.wesl` (`dent_coord`, `dent_state`, `dent_displacement`,
  `dent_alive`), imported by planet.wesl and scatter.wesl as `super::usim::surface::dent` (a nested import works); the CPU
  copy (`walk.rs`) is the same arithmetic in Rust, proved by the ignored GPU test
  `the_cpu_copy_samples_as_the_ground_shader_does` (within 3 mm two rows or more from a pole; within two rows of one 20
  cm on a 2048-wide tile under a turned frame, where the GPU turns a near-polar direction in f32; the game's turn is the
  identity).

## Standing on the changed ground (`surface/walk.rs`, P6b)

- The CPU copy: after each fill (and when the point under the camera nears the window's edge) a window of `state`,
  `start` and `look` layer 3 round the camera (64 rows, and as many columns as 64 rows of ground take at its poleward
  edge: 65 at the equator, the whole way round once it reaches a pole, where the ground's filter reads texels half a
  turn round), `state`'s pole row and the set's extent are copied to a pooled staging buffer (~112 KB at the equator,
  3.7 MB at a pole; a window wider than 256 texels is copied for a fill at most every 10 frames, `walk::WIDE_EVERY`, so
  near a pole the ground one stands on catches up with the drawn one in steps of up to 1/6 s while it changes) and
  mapped; one in flight, stale ones dropped by generation and number, lost ones forgotten
  after 30 frames. Not the whole tile: 16 MB of `state` alone, milliseconds every change. `walk::apply_copies` gives the
  newest copy to the target's `Terrain` (`set_dent`, through the trait `terrain::GroundDent`): every height the terrain
  answers adds the dent (Catmull-Rom, as the vertices), so `ship::ground_on` (the sandbox, the hero, the Sidewinder,
  ships), `keep_camera_above_ground` (the camera's floor, `agl`, the HUD's height), Land and the scatter's LOD all stand on
  the drawn ground. SE's sea counts only where the copy says it is drawn. Outside the window: no dent (SE's ground).
  `GroundSampler` (the seed) and `nearest_shore` stay on SE's own ground. `throw state` logs the copy under the camera.
- A jump (`surface`, a place, Go To) landing outside the copy's window is answered without the dent for a few frames,
  and the camera's floor pushes it up onto SE's ground: `keep_camera_above_ground` keeps that push provisional
  (`FloorHold`, one body's) and gives back the place the jump asked for once the copy covers it (unless the camera
  drifted 5 cm from where the hold left it, counted from there; never for the sandbox's walker, whose set-down carries
  him down itself; the hold ends when he takes over or the body is gone or out of range). The window follows the camera by itself.
- The sandbox remakes its ground field at once when the dent under it moved by over `DENT_NOW_M` (0.1 m), keeping
  everyone's height over the ground (`replace_ground`); smaller changes by the 3 cm check every 40 ticks.
- Culling: Bevy culls nodes by their undented mesh box, so `terrain.rs` `pad_dented_bounds` grows the box shared
  by each target node and its skirt by the tile's largest dent (`extent`: an `atomicMax` in the draw pass where the ground moved, read back
  with the copy; the elevation range until the first copy). Every other body untouched.
- What stands (`look` layer 3, the draw pass): x vegetation by US's §5.8 (temperature, pressure, not under liquid), y a
  settlement by §5.12 (the city lights' ranges), each faded in from 1 by the weight, both taken where the ground moved
  over `draw::DUG_M` (10-30 m, ours); z SE's sea: `mix(1, wet, weight)` (the simulation's liquid decides where the ground
  changed; the 3D sea fades by it, no cut). The scatter drops trees by x against a number of their own and every town
  object (`town_land`) where y < 0.5; the ground fades its canopy, towns, lamps and city lights alike.
- Gas pressure (P8d, measured): Earth's seeded tile holds 0.99 bar (N2 0.77, O2 0.21, Ar 0.01, water vapour 0.30: US's
  own vapour, 0.09 % of the water); touched ground that cooled passes US's 0.5-2 bar test (14 and 90 days after a 100 km
  rock: everywhere back under 323 K both tests pass). Only hot ground holds over 2 bar (boiled-off water vapour, up to
  14 bar), so the old "trees never return" does not reproduce under the game's fix set; ground dug past `DUG_M` keeps none
  (ours).
- Measured (2026-12-07): a 100 km rock at 20 km/s into Earth leaves a 1,100 km-wide, 1.26 km deep floor at once
  (jagged texel to texel, as the physics digs it); in the game's fix set (P8d's dumps) the tile's crater channel is the
  same from 3 to 90 days. Its heat: above.

## The collision sound and the shake (`sound.rs`, `shake.rs`, P9)

- The sound is US's rule (the decompile's `audio.md`): EVERY frame each live impact of two major bodies with an impactor
  over 2,000 kg/m³ is heard at `Scale = opening angle / 54°`, up to 15 handed on, a new voice when fewer than 256 play
  and 0.05 to 0.1 s of audio time has passed (so a contact is a train of hits, 10 to 15 a second, louder and bigger as
  the crater opens). Clip by `Scale` (0.33, 0.66), pitch 0.8 to 1.2, volume `Scale × fade × (1 − d/100R)²` × SE's
  "Sound effects", five-frame fades. Ours: it starts in the frame of the impact (US: three frames later), nothing new
  while frozen (playing voices fade out and pause, then play on), a voice whose struck body or collision is gone is
  dropped (a reset, leaving the system), the pool of 256 is never overshot. Its generator is its own, seeded by the
  target's name (never a world's). Read from `UsWorld::pairs()`: a pair US has stripped while its impact decays is not
  there, so a graze that has parted is silent. A known difference from US (which goes on sounding until the impact
  decays), accepted 2026-12-07: no core accessor for stripped pairs. Clips: decoded on a thread from the first frame.
- Measured (fixed frames, 1x): a 100 km rock into Earth at 20 km/s gives 58 small hits at `Scale` 0.000 to 0.016 (all but
  inaudible: a narrow crater, as in US); a Moon-sized rock at 100x gives 9 small then 7 medium (`Scale` up to 0.51; US's
  own R3b tops out at 0.57, never large); a Mars-sized one at 10 km/s, 100x, 10 small, 18 medium, 17 large. The crater
  widens per frame with the frame's sim time, so a higher time speed reaches bigger clips but ends the contact sooner.
- The shake is ours: an impact's `ImpactStarted` energy over the impact's `max_duration`, as flux at the camera (floored
  at the crater's radius), log-scaled (`tune.rs` `SHAKE_*`), only within 5 radii of the contact, decaying in under 5 s;
  a turn of the view after `sync_camera_transform` (as the Viltrumite shake), never the camera, the player or anything
  physical; none in photo mode (`PhotoMode` not 0). The clouds' `ViewShake` is cleared before the camera's transform is
  set each frame and every shake ADDS to it (`ViewShake::add`), so the two shakes in one frame give both, in either order.
- Both see a collision's report only in a frame its world was stepped (`sound::StepWatch`: a held world keeps last
  frame's report). Dev: `throw sound` (every sound of the run), `throw shake` (the last shake, its peak turn and decay).

## Tidal shapes and the rest of the game following a changed body (P6c)

- A thrown body's tidal shape is truly turned: the bridge turns the core's `DeformationState` (eigenvectors, eigenvalues)
  into `frames::Stretch` (axes, and the turn from SE's body frame to them; each axis paired with the body axis it lies
  nearest, so a body flattened only about its pole has the identity frame; a sphere, eigenvalues all equal, exactly the
  identity) and carries it in `ThrownBody::shape` / `shape_frame`; `rock.wesl` `stretched` applies it before the body's
  turn (normals by the inverse). At rest (identity, 1) every step is exact: the rock is drawn as before, bit for bit.
  Measured: a Moon-sized rock thrown at 2 km/s grazing Earth stretched 2.1 % at 13,400 km, 4.6 % at contact, its long
  axis on the line to Earth to within 4 degrees (`.optimize/scratch/run/throw_p6c/g_rock.png`).
- A collision's TARGET is drawn with the NEAREST DIAGONAL shape (`BodyOverride::shape_frame` stays the identity): the
  bridge's `TargetRest` keeps the radii of the target's deformed ellipsoid along its own axes at its collision's start
  (`frames::axis_lengths`: `1 / |F⁻¹ e|`, not `|F e|`, which overstated a bulge between two axes by up to 16 % in
  volume) and draws the catalog shape times how far they have moved since (`frames::target_stretch`),
  smoothed over `tune::STRETCH_SMOOTHING_S` (0.3 s: the bulge sweeps the body's axes as it spins, ±1.2 % at 5 Hz at
  100,000x, ±0.2 % smoothed) and exactly the catalog shape within `tune::STRETCH_AT_REST` (1e-5, 64 m on Earth) of rest. Every reader of
  `shape` stays as it was. `SystemBody` carries and composes `shape_frame` (`to_shape`, `from_shape`; tested, unused).
- What a truly turned planet would need, all changed together: the scatter's body matrix (`scatter.rs:918`, `:953`) and
  the probe's carry; `ship::ground_on` / `surface_radius_on` / `BodyInfo` and their 25 callers; the sandbox's carry
  (`sandbox/world.rs`); the `shape` maths in `camera.rs`, `hud.rs`, `sandbox/mod.rs` and the hero's files; the cloud
  decks' own spin.
- The hero (`viltrumite/`): `Frame::follow_size` carries an attached hero with his body's size (as high over the ground,
  over the same place), from `Hero::size`, kept only while an override is set or he is on a body not back to its catalog
  size; on a gone body he is put in a hover where he was (his old rule); `ground::footing` asks `Terrain::sea_at` (a dry
  crater below sea level is land).
- Waypoints (`waypoints.rs`): drawn on their parent as drawn (place, turn, the offset times `scale()`, their own radius);
  a gone parent's are not drawn. Scripts aim where they are drawn (`Waypoints::drawn_place`, from `parents_now`: the
  approach, see and select triggers, Center, the selection pointer's highlight); one whose parent is gone is no waypoint
  to a script, as a name never defined: a trigger on it warns and passes after `UNSUPPORTED_WAIT_S` (4 s), Center does
  nothing. Places are unchanged: an absolute spot and date (`hud.rs`): on a gone body the camera
  arrives where it was, in empty space.
- Skate 3 (`skate/`): on a size change `Skater::origin` goes with the ground and his height over the sandbox's field is
  kept (no remake waited for); his planet gone ends the session (the mod off, one log line). The Sidewinder (`sidewinder/`): masses
  from `ship::body_mass_now`, gone bodies in nothing (wells, star heat, obstructions, targets, glides, the Navigation
  panel); a ship whose body is gone flies on in the nearest body's frame, or, parked with nobody in it, goes with it.

## Who honours it (keep this list current)

- Thrown planets (`thrown_planets.rs`) are overridden bodies like any other, so everything below serves them; besides:
  the ephemeris answers one from `RuntimePlaces` (no orbit), `SystemBody::runtime` hides one without its override
  (`system.rs` `update_bodies`), no point sprite and no orbit line for one, `Terrain::whole` holds its ground back until
  it can be drawn whole and `Terrain::suspended` keeps the ones past the 8 grounds unresolved (planet-shine and eclipses
  skip them), `PatchLight::heat` gives its ground its temperature, `draw.rs` draws no rock while it is drawn as a body,
  `click.rs` offers it once, `launch.rs` and `dev.rs` send a throw named at it to its collision, the session saves none,
  the hero's lock-on and the Sidewinder's destination let go of it when gone.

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
  `throw: the sprite of ... redrawn`), so a light that changes every frame rewrites them rarely. Not rarely enough: the
  Sun in a collision was redrawn (and logged) 146 times in 2 s. `stars.rs` `RedrawPace` (tested) paces it: at most every
  `tune::STAR_REDRAW_S` (0.25 s) while the light keeps changing, and at once when the change ends, to exactly the
  light it settled on (so the last redraw shows the final values); it tells the first redraw of a
  visible change, the one to log. The thrown stars, a catalog star's sprite (`system.rs` `update_sprites`, its log line
  "the sprite of Sun follows a new light") and its sphere (`update_star_spheres`) all go through it: a planet into the
  Sun logs 2 lines where it logged 148.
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

## Thrown planets (`thrown_planets.rs`, B10, 2026-12-07; fix rounds 1 and 2 the same day)

The user: "i can't land on the planets i throw, there is no collision at all ... just reuse space engine terrain for the
planets that are thrown". A rock the player throws (`Make::Rock`, any mix, any size) is, while it lives, a real body of
the active star system: a runtime catalog record and a `SystemBody`, placed every frame by a `BodyOverride` the bridge
writes, as a collision's target is. Nothing new draws its ground or answers its heights: everything in "Who honours it"
serves it. Thrown stars, dead stars, black holes and fragments stay as they were.

- One owner, `thrown_planets.rs`. `made` (called by `launch::throw_at` after every successful throw, so in the throw's
  frame) makes the record (`Catalog::add_runtime_body`, `se_core`), gives it its place (below) BEFORE it queues the
  spawn (`system::spawn_member`, the one public way to add a member to the entered system: `SystemLoad` stays private),
  and adds a row to the table (its collision's `serial`, its rock's `BodyId`, its `ObjectRef`). Order in a frame:
  `SystemSteps::Members` (the spawn) runs before the throw chain (`allot_grounds`, then the bridge), which runs before
  `Bodies`, so a new member's override is in place the first frame its entity exists. The bridge asks the table each
  frame: `Planets::place` writes the override where the rock is (place, turn, radius, mass, the surface temperature, and
  its tidal shape as a target's is drawn: the nearest shape without a turn, `TargetRest`, keyed by any body),
  `Planets::planet_of` sets `ThrownBody::planet` / `as_body`, and `Planets::settle` ends it.
- The record has NO orbit (`add_runtime_body` refuses one). Its place is in `se_core`'s `RuntimePlaces`, a shared table
  inside the catalog (`Catalog::runtime_places()`, interior: no `catalog_mut`, `revision` and `edits` do not move): the
  owner writes the place, velocity (the anchor's motion plus the rock's velocity against its world's main body) and
  turn every frame and at the throw; `Ephemeris::position_depth` and `orientation` answer a runtime body from it (the
  stored place carried by the stored velocity to the date asked), so everything that asks the ephemeris (a camera
  binding, the hero's lock-on, the sandbox's `place_on`, a script's Go To, the HUD) finds it where it is drawn. The place
  goes with the record. The info panel shows no orbit rows for one.
- The record: parent the system's root; class by mix (`class_of`: rock Selena, iron Ferria, ice Glacia; under
  `tune::PLANET_MIN_RADIUS_M`, 200 km radius, the port's generator's limit for a round body, an `Asteroid` of tag
  Asteroid whatever the mix); radius and mass the rock's at birth; `NoAtmosphere`, `NoOcean`, `NoClouds`, `NoRings`
  (without them SE's completion fills air and sea in on a solid planet, `climate::catalog_body_in`); no life, so no
  trees, towns or stations; surface SE's generator's from its seeds (its name and parent). Names "Rock 1", "Iron ball
  2", "Ice ball 3", one count over the run, never given again (a name taken by another object is skipped).
  `SystemBody::runtime` bodies are hidden (as gone) on any frame without an override (`system.rs` `update_bodies`), and
  the overlay draws no orbit line for one; no `BatchedSprite` is made for one (no point sprite: far away it is the rock).
- Rock or planet (C; fix round 2): the owner alone decides. A thrown planet is a candidate for ground only while drawn
  larger than its rock's smallest size, `draw::ROCK_LEAST_PX_RADIUS` (US's 4 px across = 2 px of `px_radius`, from
  the same `BODY_SCALE_MULTIPLIER` the rock is drawn by); one drawn as a planet now (not `suspended`) stays one down to
  that over `PLANET_GROUND_KEEP` (1.6 px). Every other one is `Terrain::suspended` (its rock), so the terrain's own 0.5 px
  "resolved" test never decides for one. The planet draws while it holds ground AND its ground can draw whole
  (`Terrain::whole`: none of it before its six roots are built, asking only for the missing roots meanwhile;
  `Terrain::ground_ready` true exactly from the frame it first draws); else the rock is drawn (`draw.rs` draws no rock
  for a body with `as_body`), so never both, never neither (but for a camera jump, or the first run after a
  `planet.wesl` edit, whose ground pipelines compile for a while: then neither shows). Measured (a 100 km rock, steps
  of 200 km, 2 frames apart): coming in it turns planet at 2.01 px, going out rock at 1.60 px; the dot's light in the
  pictures 4,723 to 4,786 and 3,879 to 4,058 across the two switches, no empty frame. Going out the rock is drawn at 2
  px where the planet was 1.6 (the hysteresis's 0.8 px across); coming in, no step. The cursor (`click.rs`) offers a thrown planet once: as its rock (its collision, `Spot::Place`), the
  `SystemBody` only while it is drawn as a body.
- Grounds (D): at most `tune::PLANET_GROUNDS` (8) hold ground, the largest on screen first, one holding keeping its
  place against another up to `PLANET_GROUND_KEEP` (1.25) times larger (`ThrownPlanets::grounds`; `allot_grounds`, a
  system of its own before the bridge, since `Planets` reads `Terrain` and the surface hook writes it). The others are
  `Terrain::suspended`: unresolved to the terrain (no nodes asked), and after `PLANET_GROUND_IDLE_FRAMES` (60) their
  nodes are freed (`terrain::free_ground`: nodes, light pages, shells; one log line "frees its ground"). A suspended
  ground is also skipped by the planet-shine receivers (`system.rs` `update_lighting`) and the ground's eclipses
  (`terrain.rs` `update_eclipses`): those per-resolved-body costs were most of F1's 2.4 ms. A planet holding no ground
  owns no GPU object.
- The heat look (G): the override carries the rock's surface temperature (`BodyOverride::temperature_k`, `None` for every
  other body), `update_bodies` copies it onto `SystemBody::temperature_k`, and the terrain puts it in the light record
  it already writes in place (`PatchLight::heat`, `throw::heat_record`: x the temperature, yzw the knee), relit whenever
  it changes (`last_heat`; the temperature rounded to whole kelvin, so a cooling planet relights once a kelvin).
  `planet.wesl` `thermal_emission` then takes its ground at that temperature, cooler with height as on SE's own hot
  worlds (`(1 - 0.2 h) T`, the giants' branch), with SE's own emission maths (Planck against the star by luminance), through
  `blackbody.wesl` `knee_glow` with the solid fragments'
  knee (`GLOW_KNEE_K`, `GLOW_STEP`, `GLOW_MAX`; no `knee.w` cap for the distance to the star, which the hit ground adds:
  a hot planet far from the Sun is brighter against its sunlit ground than near it). Every other body's record holds 0
  there: same pipelines, same pictures (Earth from orbit against base.exe: 72 pixels differ, by at most 3). The info
  panel's temperature for one is the temperature now. `PatchLight` grew 16 bytes (752 to 768): its twins
  `ground_light.wesl` and `clouds.wesl` changed with it. Limit (measured): the relief shows in the glow only under about
  2,200 K. Above it the knee's `GLOW_MAX` (3 times the knee's brightness) holds every temperature to one brightness, so a
  3,000 K planet is one flat glow from orbit and from the ground (luminance sd 0.5 from orbit, 0.3 at 2 m) while a 1,900
  K one shows its maria (sd 9.0 from orbit); the hit ground's glow has the same cap. A 1,000 K one shows its sunlit
  ground and is dark at night.
- Not built (fix round 2, item 4, stopped at its bound): the rock drawn in the planet's own far colour. SE's generator's
  colour (`Terrain::surf_gen.color`, linear, what a point sprite is tinted with) is not what its ground looks like (the
  ground's colour comes from its textures). Measured at the switch, the disc's mean colour, rock (frame 1) then planet:
  rock US (183,166,148) / generator (190,187,184) then (166,152,116); iron US (178,180,180) / generator (176,167,156)
  then (172,174,170); ice US (187,191,193) / generator (175,175,173) then (207,207,206). US's colour is the nearer in all
  three, so the rock keeps it. A matching colour would have to be read from the drawn ground (its mean albedo map).
- Its life: placed each frame while its rock is in its world. Not placed (merged, swallowed, broken up, removed far
  away, its collision reset or ended) its override repeats its last one with `gone` (its runtime place frozen, velocity
  0) for `tune::PLANET_DROP_FRAMES` (10) frames, so every reader of `gone` sees it (the walker and the camera let go, Go
  To is refused, the hero's lock-on and the Sidewinder's destination let go: `viltrumite/hero.rs`, `sidewinder/pilot.rs`,
  which also let go of a lock on a placeholder, `Catalog::is_placeholder`, should they not have run meanwhile); then, in
  the world's commands, `system::despawn_member` despawns its entity with the member entities it owns (`BodyAttached`
  nodes, a `SkyOf`), `Catalog::drop_runtime_body` leaves a placeholder (and drops its runtime place), and the camera
  lets go of it (follow, flight, selection, history). Leaving its system drops it at once. After a takeover the planet
  is the collision's main body and lives on. The session never names one (`session.rs` `saved_refs`: neither the
  selection nor the bound body is saved; the binding is then free).
- Never a target of its own: a throw aimed at it (the cursor, `throw rock ... "Rock 1" [LAT LON]`, `throw place ...
  "Rock 1"`) joins its collision: `launch::throw_at` maps it itself (`throw_target`: in the gone frames it aims at the
  collision's survivor), as do `throw reset` / `throw poison` with its name; `throw override` refuses it.
- The star browser's search shares the catalog: a throw or a drop while a search runs copies the catalog once
  ("catalog shared: copied it in 203ms", `Arc::make_mut`). With `RuntimePlaces` nothing else of a thrown planet
  touches `catalog_mut` per frame.
- Cost (F1, the tester's 30 rocks in real time): 6.15 ms against base.exe's 5.38 ms (+0.77 ms; 5.64 with no ground
  held): what remains is the 8 grounds' nodes and the 30 labels and markers; the GPU counts after a reset are base's.
- `throw state` lists the planets ("Rock 1 (Body(10015)): the rock BodyId {..} of collision 1 ...; found by its name"),
  each one as drawn (radius, px, shown or hidden, ground held, ready, nodes) and how many the system, the search box and
  the runtime places hold.
- Gotchas met: a record without an orbit sat at its star's centre until it had a runtime place (lava ground); a ground
  drawn face by face showed the rock and the ground over each other for four frames; the back face's root was never
  asked for, so the ground was never "ready" (both fixed by `Terrain::whole`). `Catalog::retire` leaves child links:
  the twin method takes both, or the body would spawn again when the system is entered next. Adding and dropping change
  `revision` only, never `edits`, so no collision or override ends (`end_edited`). A query of `&mut Terrain` in the
  bridge's `SystemParam` conflicts with the surface hook's (B0001): the allotment is its own system. The takeover scene
  (6,000 km at the Moon) looked black from the ground at the tester's spot: it was the night side under the gas, now
  glowing by G.

## Speed, the package, the manual (P10, 2026-12-07)

- Costs at the user's settings, the first throw's frame and the GPU counts over five rounds, and how to measure again
  (`.optimize/bench/throw_scenes.sh`, `throw_table.py`): `docs/notes/testing.md` "Throw's cost". The release package
  carries `assets/usim` (`package_release.sh`). The players' words are `docs/manual.md` "Throw": keep it in step.

## Gotchas

- Collisions (P2b, found while building the bridge):
  - A `UsWorld` is `Send + Sync` (since 2026-12-05): each `Collision` holds its world directly (the old `Mutex` is gone).
  - US keeps a body's turn in f32: it wanders by about 1e-7 rad a substep (1.3e-6 rad after 120 substeps), so a turn
    compared with the catalog's over many frames drifts by that much; it is not a frame error.
  - Before P7a-game no sun was in a world: a target slowly cooled (Earth 286.6 to 286.1 K over four days at high speed);
    now the suns hold it (above).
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
  (`BodySprite::shown`, `StarSphere::shown`, each with its `RedrawPace`) and are written only on a paced visible change. Careful with `if let (Some(a),
  Some(m)) = (want, assets.get_mut(..))`: the tuple calls `get_mut` every frame and marks the asset changed.
- A size change moves the ground fast: 0.9 of Earth is 637 km lower, and a 20-second ramp from 0.9 to 1.1 moves it 64 km
  a second. Anything kept in body-frame metres across frames (the walker's frame, a waiting set-down, the probe's list,
  the hero's `Frame::Attached` place) must be carried with the size, or it ends far over or under the ground.
- The camera's `Follow` stores where its target was last frame. `Follow::new` takes the ephemeris (the orbit's place);
  `Follow::at` takes a place you give it. A binding by the ephemeris goes through `FlyCamera::bind` or
  `FlyCamera::bound` (hud.rs, session.rs, scripting.rs, camera.rs), which move it by the body's drawn offset and turn
  (`FlyCamera::drawn_offsets`, written each frame by `travel_and_move` while an override is set): binding during an
  override jumped the camera by the override's offset (1,313 km over the ground instead of 2,000 under a 5,000 km offset;
  now 2,000,000.003 m before and after). A collision starting, ending or reset never moved a bound camera (the override
  stands at the orbit's place): measured 2,000,000.003 m over the ground every frame across `throw rock` and `throw reset`.
- The sandbox's carry (found in the second round): a field carried by a factor is exact for a scale (the terrain scales
  with the planet), so "is it still the right ground" is the existing check against the terrain (`terrain_changed`, 3
  cm, every 40 ticks); the field only gets coarser or smaller. Its cell follows the factor, so at 0.05 a fresh 120 m field
  is remade every few metres of walking: fine, each is sampled for the size of its start. While he waits to be set down
  elsewhere (`sbx walk LAT LON` far away) the camera must stay at the waiting spot: the walker's frame used to write it
  back at his old eyes every frame, so the ground there never loaded and he was never set down.
- Not honoured yet (files outside this work): a camera bound by `viltrumite/mod.rs` (`Follow::new`: one frame's jump by
  the override's offset; `FlyCamera::bound` is the cure), a script's own Go To flight and `GotoLocation` (`scripting.rs`:
  they fly to the catalog's place, and the binding at the flight's end takes it), the corona's colour under a star light (the catalog's temperature), the moons' eclipses on a scaled planet's flat rings (in
  catalog radii), a star light's change in the Sidewinder's star heat (`elite_sim::stars::heat_rate` takes only distance
  and radius), a truly turned target (above). A thrown planet's spin: `RuntimePlaces` holds a turn, no spin, so the
  ephemeris gives one a fixed turn within a frame; `ship::spin_at` (the ship's and the walker's carried velocity) and the
  hero's smoothed spin read none for it (decided 2026-12-07, not built).
- Measured and accepted (fix round 2): a throw's frame costs about 4 ms more than before thrown planets (the slowest
  frame 27 ms against 22 at the first throw, 13 against 9 at the tenth: the record, its spawn and its ground's first
  nodes); the peak GPU counts while planets hold ground (8, plus those in their idle frames) were 1,162 / 1,239 / 1,211
  bind groups / buffers / textures against 1,066 / 1,135 / 1,163 with ten 300 km rocks, back to base after a reset.
