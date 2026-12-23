# Notes: the sandbox (first person, Garry's Mod, the main menu)

Part of the project's notes: the top `CLAUDE.md` holds what every session needs, and this file was split
out of it on 2026-11-29, word for word. Read it before working in this area; keep it current when the area changes.

## What it is

**The sandbox (the user's feature of 2026-11-11):** the game starts on Earth's ground in first person, with Garry's Mod's
movement, controls, weapons and sounds, a spawn menu on Q held down (props, weapons, the mods to play as), props with real
physics under the planet's own gravity, and V switching the port's free flight on and off. It is `crates/se_engine/src/sandbox/`
(`mod.rs` says what each file is) and `crates/se_core/src/gmod.rs` (the reader of Garry's Mod's files). The references it was
built from: Valve's Source SDK 2013 (`gamemovement.cpp`, the weapons' `.cpp` files) and Garry's Mod's own Lua and scripts in
the user's install (`D:\SteamLibrary\steamapps\common\GarrysMod`: `garrysmod/gamemodes/sandbox`, `cfg/config_default.cfg`,
`settings/spawnlist_default`), read for their numbers and rules, never copied. The Garry's Mod files the sandbox uses are
one pack in the assets folder since 2026-11-12 (see the rules below).

## Rules from the user

- Garry's Mod's files (the user, 2026-11-12, replacing 2026-11-11's "read from the install": "i want the garrys mod files in
  the game itself, not being loaded from the outside, only space engine should be loaded"): the files the sandbox uses (every
  prop of the stock spawn lists with its textures and collision, the weapons' models, the sound scripts and the waves it plays,
  the spawn lists, the backgrounds re-encoded to 1920x1200) are packs in `crates/se_engine/assets/gmod/` (518 MB in all,
  deflated per file, split by kind into files of at most 90 MB, the user's 2026-11-12: GitHub refuses files over 100 MB:
  `scripts.pak`, `models-N.pak`, `materials-N.pak`, `sound.pak`, `backgrounds.pak`), beside the exe in a player's copy
  (`assets/gmod/`), read as one pack a file at a time from disk (`GmodInstall::open_pack_files`: the tables at start, each
  file's bytes when asked for; never unpacked). Never commit a file over 100 MB: a push with one in its history fails. Garry's Mod's install is never read while the
  game runs, and still never changed. The pack is made from the install by
  `cargo test -p se_engine --release copy_garrys_mod -- --ignored --nocapture` (`sandbox/assets.rs`), which reads everything
  back from the new pack and fails if it misses anything: run it after any change to what the sandbox reads (a new weapon,
  sound name or prop list). Without the pack (no packs in the assets folder's `gmod`, or `SE_GMOD=0`) the sandbox must still work
  (plain props, plain sounds: `sandbox/assets.rs`).

## Gotchas

- `world/powder.rs` reads the height field contact points after each physics tick. Rapier can merge
  the solver contacts on flat ground. The original points and their subshape transforms keep
  individual supports distinct. A prop resting on another prop or a roof has no contact here.
  Loose props lose speed in powder. A held prop stays under gun control. Reset the sleep timer
  when releasing a held prop so it falls even after being held still for a long time.
- `snow/spray.rs` shares a bounded set of grains across contacts. The motion uses body coordinates
  and local gravity. Reuse the prop light and one material. Check `.optimize/bench/snow_mods.sh`
  with and without the prop pack. The optional integration guide ships as `assets/mods/README.md`.

- Walking in snow uses the same tick for the boot and the sound (`snow.rs`). Only a walkable hit
  on snow qualifies. A prop, a roof or a water surface keeps the normal step. On flattened worlds
  `vertical_sample` follows the local up axis so the ground is under the boots even on high slopes.
  `Tracer::gentle_ground` checks both sides of a terrain seam when a box sweep reports a steep
  hit. Without it a sprint can launch the player into the air on almost flat ground.
  The left and right sounds in `assets/weather` are independent of the Garry's Mod pack.
  `sbx where` with `SE_SNOW_TRACE=1` reports the ground sample. See `.optimize/bench/snow.sh`.

- The sandbox (`sandbox/`; `docs/manual.md`'s "The sandbox" has the keys). Three modes (`sandbox::Mode`): `Walk` (the player owns the
  camera and the keys: `ModControl::walker`, set every frame, gates the free camera's mouse, wheel and steering keys in
  `input_controls`, skips `travel_and_move`, hides the panels and the selection pointer), `Fly` (the port's free flight,
  untouched) and `Hero` (a mod plays; `ModControl::spawn_menu` frees the mouse for the Q menu). `read_input` (PreUpdate, before
  `mods::snapshot_input`) reads his keys and clears their presses so nothing else sees them (Space pauses the clock, 1-4 change
  the flight mode...): a new key of his goes in its `HIS` list.
  - The camera: `sandbox_step` runs in `UniverseSet::Camera` after `travel_and_move` and BEFORE `hero_move`, writes the camera at
    his eyes and binds it to the body as of this frame (`bind_camera`). The body moves 500 m a frame round the Sun: whenever the
    sandbox stops writing the camera (V, a mod taking over) it must write it once more in that same frame and leave it bound, or
    whatever takes over starts 500 m off (it did: the free camera jumped 230 m into the air on V). Leaving first person is
    therefore done at the END of `sandbox_step`. While he waits to be set down (`Pending`) the camera is held on the body too.
    `FlyCamera::eye_floor_m` (set every walking frame) lets his eyes below SE's 1.5 m floor in `keep_camera_above_ground`.
  - Units and frames: `movement.rs` is in Source units (`UNIT_M` 0.01905 m), x east, y north, z up, in `world::LocalFrame` (east,
    north, up at an anchor on the body, turning with it). The anchor follows the player (`REBASE_M`), because rapier is `f32`.
    Garry's Mod's models are x forward, y left, z up; its weapon world models point along +y (the gravity gun's along -y).
  - The ground is a height field sampled from `ship::ground_on` (the terrain's loaded heights) 60 m round the anchor, remade
    when he walks off, and when the terrain under it changes: a coarse terrain node can stand 150 m off the real ground, and
    finer ones arrive over the first half minute. `replace_ground` (and the player's share in `step_world`) keeps everything's
    height over the ground through a change, or it is all dropped or buried (he fell through the planet). `unstick` lifts him out
    of the surface. Props off the field are frozen until it covers them again.
  - A planet that changes size under him (`throw::BodyOverrides`, a collision: `throw/CLAUDE.md` has the detail): the world
    keeps its frame and field as made, for the body's size then (`world::Size`), and draws them at the size now by one
    multiplication (`carry_frame`, `Stretch`); he and the props are kept as where they are on the made field in f64
    (`world::Carried`), the buildings and trees are carried with the ground at their own size (`Solids::carry`: one carried
    into him pushes him out). On a planet shrunk far (0.05) the trees and shrubs stand 20 times closer together on the
    ground (as the scatter draws them): he can be boxed in by trunks; that is the drawing's rule, not a fault of the carry. Never carry anything by a
    chain of per-frame steps in f32: changes under 6e-8 a frame round to nothing and the frame walks away from him. A field
    is always sampled for one size (`Build::size`) and carried when done. With no change of size none of this runs (one
    comparison a frame). Limits: the field is a height field, so a change of the body's SHAPE can only be followed
    approximately (it is remade when 3 cm off); the Skate 3 mod's own ground and the Viltrumite hero don't follow a resize.
  - While he waits to be set down (`Pending`) the camera waits at the spot (`world_frame`); `step_world` must not write it at
    his old eyes, or the ground there never loads (`sbx walk LAT LON` to a far place did nothing). `sbx state` / `sbx where`
    asked meanwhile answer once he is down.
  - rapier: rays and sweeps go by a tree that only a step updates: after adding, removing or moving anything by hand call
    `SandboxWorld::refresh` (`detect_collisions`), or the next query misses it. In `cast_shape`'s answer `normal1` and `witness1`
    are the collider's, in world space. The player's sweeps go by collision groups: a collider he must meet has `G_PLAYER` in
    its filter.
  - Light: props and the weapon are lit by `ground_light.wesl` through the hero's light pass run a second time for the player's
    place (`viltrumite/light.rs` `LightPass`, `LightProbe`; `sandbox/light.rs`; `sandbox_prop.wesl`): change `hero_light.wesl`'s
    bindings and both users follow. `PropMaterial` is never changed after it is made. The props', the weapon's
    (`ViewMaterial`) and the skater's (`SkaterMaterial`) materials are one layout (bindings 0 to 5, a skinned one's palette at
    6) with one pipeline set-up and alpha rule (`light.rs` `lit_pipeline`, `cutout_mode`) and one bone palette
    (`light.rs` `Palette`): a new lit or skinned thing of a mod's takes those. Their three shaders (`sandbox_prop.wesl`,
    `sandbox_viewmodel.wesl`, `skate_skater.wesl`) take their light from one function, `sandbox_light.wesl` `sandbox_lit` (no
    bindings: each passes its light record and three values of the frame record, never the frame record itself, whose arrays
    would be copied for every pixel): change the light there. Effects (muzzle flash, dust, the physics
    gun's beam) and the HUD are egui shapes (`weapons::draw_hud`).
  - Garry's Mod's files: `se_core/gmod.rs` (VPK archives, `.mdl`/`.vvd`/`.vtx` models, `.vtf` textures, `.phy` collision pieces,
    WAV sounds incl. ADPCM, spawn lists; the pack, `write_pack`/`open_pack`). Its own tests read the install and skip without
    it; the sandbox's tests read the pack. A tenth of the models keep their
    collision pieces in another pose's frame: `assets::collision_shape` falls back to the mesh's hull when they don't fit.
    Half-Life 2's scripts are loose files under `sourceengine/`: `GmodInstall::loose` looks there after `garrysmod/`.
  - Testing: `SE_SANDBOX=1` in a `runport.sh` run; `sbx state|props|solids|arsenal|look YAW PITCH|spawn NAME|undo|clear|menu on|off|mods|weapons|
    weapon N|walk [LAT LON [HEADING]]|fly` (`sandbox::dev_command`; `look`'s yaw is 0 east, 90 north, its pitch up); keys with `hero keys w+shift 2` (also `lmb`, `rmb`, `v`,
    `space`, `ctrl`, `1`..`6`: a new `hero keys` lets the old ones go and presses the new in the same frame, so `lmb` then
    `lmb+rmb` keeps the left button down); `uiclick X Y` clicks the Q menu; `SE_SANDBOX_SOUNDS=1` logs each sound as it starts to
    play (a test can't listen); `SE_SANDBOX_SPOT=N` the starting place; `SE_GMOD=0` the no-Garry's-Mod path (plain props and sounds).
    `surface LAT LON ALT_KM`'s height is over the ellipsoid, not the ground (the Serengeti stands 1.7 km over it). A new starting
    place goes in `SPOTS` and must be checked to be dry land (the "set down" log line says "(the sea)").
  - Solid buildings and trees (`sandbox/solids.rs`, the user's 2026-11-11): every walking frame the walker asks the scatter's
    probe (`ProbeAsk`, the Viltrumite mod's: `scatter/probe.rs`) for what stands within 45 m, and trees within 35 m
    (`ProbeCapsule::trees_m`, the shader's `body.street.w`; `probe_tree` in the cull lists them as records of kind 4, which
    the hero's `Solid::of` skips). `Solids::sync` makes rapier colliders of the list (group `G_SOLID`): a building's slices
    from `viltrumite/solid.rs` (boxes, hulls for turned ones), a tree's trunk as a cylinder from `ScatterLibrary::trunks`
    (the bark's radius at chest height). The list is 3-5 frames old; what would hold him inside waits until he is out; a
    rebase clears them (`solids_cleared`) and they are made again. Nothing is solid that isn't drawn. `sbx solids` lists the
    nearest with the yaw to walk at them; a wall or trunk met at an angle slides him along it (Source's rule), so test by
    walking straight at one. Checked in New York: a wall stops him, a roof holds him (V, `surface`, `agl 22`, `sbx walk`),
    a shot at a wall plays concrete's sound.
  - The scatter places a cell once (`gpu.rs` `placed` keys). After a jump of hundreds of km (`sbx walk LAT LON`, a Go To, a
    place) the cells in range were placed against the old map patch (`scatter/earth.rs`, 600 km wide) and stayed empty: New
    York stood without its near buildings and trees. `Scatter::replace` counts the patches that reach the camera again
    (`EarthVeg::covers`) and is part of the slots' key, so everything is placed anew then. Keep that when touching either.
  - The weapons' view models (`sandbox/viewmodel.rs`, `sandbox_viewmodel.wesl`, `se_core/gmod.rs` `skeleton`): Half-Life 2's
    `v_*.mdl` with bones, sequences, events, the muzzle attachment and bone weights, skinned by a palette buffer written in
    place (as the hero's), drawn with their own field of view (`FOV_RATIO`: 54 against 75 degrees, x and y scaled in view
    space) in the nearest depth slice. Placement is the SDK's `CalcViewModelView`: the eyes, the view WITHOUT its punch, the
    bob and the lag (`Sway`). Model space is Source's (x forward, y left, z up). `weapons.rs` is the SDK's weapon code rule by
    rule: `weapon_frame` does what every weapon shares (what the hands hold, the selection), then one function a weapon
    (`crowbar_frame`, `pistol_smg_frame`, `shotgun_frame`, `gravity_gun_frame`, `phys_gun_frame`, each handed the frame's
    `FrameIn`); a new weapon is a `Kind`, a `WEAPONS` entry (`WEAPON_COUNT`) and its function. A scripted run of
    every weapon repeats line for line (`.audit/tools/proof/weapons_proof.sh`, `docs/notes/testing.md`): compare it before
    and after touching one, and keep the order of the random draws (deploy times from the sequences' own lengths, the pistol's accuracy penalty, the SMG's kick, the shotgun's reload
    states); sequence names differ per model (`WeaponDef::sequences`, checked against the files by a test). The gravity gun's
    prongs are its autoplay sequence `prong_blend` (two animations and a weight list: `GmodSequence::blend_to`, `weights`)
    laid over whatever plays by `ViewModel::open`. The crowbar's miss swing really does leave the screen for a third of a
    second. `sbx arsenal` logs what is in hand and playing. Without the pack the stand-in world models are used.
  - Sounds (`sandbox/soundscript.rs`, `audio.rs`): a cue names one of the game's sounds (`Cue::named("Weapon_SMG1.Single")`)
    and the install's scripts (`scripts/game_sounds_manifest.txt`, `surfaceproperties_manifest.txt`) say its waves, volume,
    pitch, level and channel. A new name goes in `audio::NAMED`: a test checks every one, and every surface's five sounds,
    against the install, and `every_named_sound_played_is_listed` fails when the code plays a name the list lacks (the pack
    tool ships `NAMED`'s waves: an unlisted name would reach players as a beep). The menus' waves that several places play
    are `audio::WAVE_*`. Rules from the SDK that must stay: a surface starts as `default` (dirt names no soft impact); a
    step's volume is the code's, by `gamematerial` and speed, not the script's; a sound on a channel other than auto and
    static cuts the last one there (`ChannelVoice`: without it the SMG's shots piled up to the ceiling); each wave of a set
    plays before any plays again (`SoundScripts::pick`); step times are Garry's Mod's (350 ms, 250 running). Placed sounds
    are spatial voices half a metre from the ears in their direction, their loudness by `distance_gain` (Source's
    `SND_GetGainFromMult`). The ears (`audio::Ears`) are the game's ONE listener and are made with the sandbox on or off
    (`SandboxPlugin` adds `spawn_ears` before its `enabled()` return; the collision sounds and the mods' are heard by them):
    on, `play_cues` turns them with the view; with `SE_SANDBOX=0`, `ears_follow_view` does (the log says once "the listener
    rides the camera (1 listener in the game)"). Never spawn a second `SpatialListener`.
    **rodio's `Spatial` makes the ear FURTHER from a sound the louder one, so `spawn_ears` swaps the
    ears' offsets on purpose** (measured: don't "fix" it). The ground is concrete among buildings, grass or dirt elsewhere. **Never pass a speed to rodio** (`with_speed`, `AudioSink::set_speed`, `PlaybackSettings { speed }`): rodio 0.22's resampler overflows a u32 for odd rate pairs and hangs the audio thread about ten seconds a sound when Windows' output is 176.4 or 192 kHz and a sound has a random pitch (a player's sound cut off for good at the crowbar, 2026-11-26). Pitched or looping voices of the sandbox, the Viltrumite mod and the Skate 3 mod are `pitched_audio::PitchedSound` (decoded once, the speed applied by us with linear interpolation, the wave's own standard rate reported) played with `PlaybackMode::Once` (a loop loops inside the source: rodio's `repeat_infinite` buffers the first pass and would freeze a changing pitch), their `Speed` handle set where a sink's speed was; the test `no_speed_reaches_rodio` fails otherwise, and `the_worst_case_plays_at_once` drives rodio's own mixer at 192 kHz (the dev-only `rodio` line in `crates/se_engine/Cargo.toml` is for it).
  - Measuring sound (no test can listen, but the speakers can be recorded): `.audit/tools/loopback` (its `Cargo.toml` says
    how to build it) records the default output device to a WAV and `analyze.py` lists each sound's time, peak and
    left/right balance. Run the game WITHOUT `timing frame` (sounds would overlap) with `SE_SANDBOX_SOUNDS=1` and line the
    events up with the log's times (the log is UTC). The user hears the run. Measured 2026-11-11 at the default volume
    (`SoundVolume 30`): pistol peak 0.43, shotgun 0.67, an SMG burst 0.79, walking steps 0.04-0.07, nothing clipped; a
    barrel dropped on his right is 5.7 dB louder on the right.
  - The street lamps light the props and the weapon at night as they do the hero (`LightProbe`'s town share, `viltrumite/light.rs`
    `town_light`; the term is in `sandbox_light.wesl` `sandbox_lit`, which the props', the weapon's and the skater's shaders call, as in `hero.wesl`).
  - The main menu (`sandbox/main_menu.rs`, the user's 2026-11-12; layout from Garry's Mod's `html/`, nothing copied): an egui
    Area at `Order::Background`, so the Settings window (Options: `hud.show_settings`, Middle) draws over it, and the loading
    screen (Foreground) covers it until it has faded (`Splash::covering`: no click before). egui paints layers that aren't
    areas (`ctx.layer_painter`) after the areas of their order, so they land on it: each must be gated on
    `ModControl::main_menu` (the walker's HUD, his readout, the selection pointer, the centre messages, orbits, labels and
    markers, constellations, grids and waypoints are; test with `SE_OVERLAY=orbits,labels=2,markers,constellations,grids`:
    test runs have them off). The panels go by `panels_hidden`, which includes it; the port's other windows (Find, Places,
    Help, the star browser, Ships, the scripts' toolbars, the ship's HUD) by `hud.hidden`, which the menu turns on while up
    and gives back after (`saved_hidden`); the Settings window obeys neither, so Options works. While it is up `menu_input` (PreUpdate, after `InputSystems` and
    `viltrumite::dev_keys`, before `sandbox::read_input` and `mods::snapshot_input`) resets every key and button and zeroes the
    mouse's motion and wheel; Esc's held state is kept, or the key's auto-repeat presses it again. `ModControl::main_menu`
    (in `menus_open` and `panels_hidden`) frees the cursor and lets the pointer reach egui in `sandbox::read_input` /
    `strip_egui_input` and `mods::snapshot_input`, without surrendering a text field's focus (Options). Esc: a flown ship's
    first (ship.rs), else the menu (Options, then the Mods page, then closed). Mods is the Q menu's own rows (`menu::mod_rows`).
    Play once playing goes back on Earth through `restart_on_earth` (the mod off first, then `put_on_earth`, the launch's own
    spot choice). Pictures: `screenshot::folder()` and its `screenshots-hd` (never `export`), else Garry's Mod's
    backgrounds from the pack (`backgrounds/`, `main_menu::Pic`), decoded on worker threads (the `image` crate's jpeg and png), two textures at most. Tests: `SE_MENU=1`,
    `menu on|off|state|mods|main` (`state` logs each entry's middle for `uiclick`), `hero keys esc 0.2`; `main menu: cursor`
    lines log the grab for runs with a real mouse.
