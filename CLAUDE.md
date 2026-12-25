# Sandbox Engine (the SpaceEngine Rust/Bevy port, version 2)

**This folder is the project.** See `AGENTS.md` for current build and launch instructions.
It is a clean copy of version 2 (`C:\Users\liamw\Desktop\SpaceEngine Rust Port
Version 2`: its git history, plus `re/` and `.audit/work`, which git doesn't hold), made because that folder had grown
bloated with build files and test pictures; it stays as it is, as does version 1 (`C:\Users\liamw\Desktop\Space Engine
Recomp`), from which version 2 was copied on 2026-11-02. Work here, never in the older
folders. The test scripts (`.audit/tools`, `.optimize/bench`) locate the project from their own files. The older
briefs and reports in `.audit`, `.bugfinder`, `.optimize` and `docs` still name the version 1 or 2 folders, as
history. Release zips go in `release/` (out of git). Version 2 keeps the user's settings, log, saved session, places and ships in its own
`%APPDATA%\SpaceEngine-rs-v2` folder (`settings.rs` `USER_DIR`; the atmosphere cache too). On its
first run it copied version 1's `%APPDATA%\SpaceEngine-rs` there (done 2026-11-02, by a test run);
it never writes version 1's folder. Screenshots still go to the shared `Pictures\SpaceEngine-rs`.
Test runs write `se-test.log` there (since 2026-11-04; the user's own `se.log` is kept for looking
into what they saw), and skip the settings and session.

A private rebuild of SpaceEngine 0.991 in Rust (Bevy 0.20), drawn with Vulkan. It reads the
game's own files from the SpaceEngine install at run time; nothing from the game is copied here.
`docs/manual.md` explains the features, controls and command-line options (it was README.md until 2026-11-30; README.md is
now the short GitHub page, the user's: "it is just so much text on that github page": keep it short, a new feature gets
a line there at most and its detail goes in the manual); `docs/progress-archive.md` holds
finished work's detailed notes moved out of PROGRESS.md; `docs/` holds the notes on
SE's file formats and reverse engineering; `docs/missing_features.md` lists what still differs
from SE. `.bugfinder/REPORT.md` is the 2026-11-01 bug hunt: what was found, fixed and left.

## Where the notes are

This file holds only what every session needs. Each area's rules and gotchas are in a notes file of its own (split
out of this file on 2026-11-29, word for word, so every session's context stays small). Read the one for the area
you work in before changing anything there; the ones inside a code folder also load by themselves when a file in that
folder is read. New notes go in the area's file, not here.

| Area | Notes | Read it too before touching |
|---|---|---|
| The Sidewinder mod (Elite Dangerous) | `crates/se_engine/src/sidewinder/CLAUDE.md` | `crates/elite-sim`, `elite-ui`, `elite-gfx`, `vendor/ruffle`, `se_core`'s `elite*.rs` and `elite_sound/`, `sidewinder_*.wesl`, `assets/mods/sidewinder` |
| The Skate 3 mod | `crates/se_engine/src/skate/CLAUDE.md` | `crates/skate-*`, `se_core/src/skate3.rs`, `assets/mods/skate3` |
| The sandbox (first person, Garry's Mod, the main menu) | `crates/se_engine/src/sandbox/CLAUDE.md` | `se_core/src/gmod.rs`, `assets/gmod`, `sandbox_*.wesl`, the sandbox's sounds |
| The Viltrumite mod (the hero) | `crates/se_engine/src/viltrumite/CLAUDE.md` | `hero*.wesl`, `se_core/src/hero_asset.rs`, `assets/mods/viltrumite` |
| Vegetation, cities, civilizations, stations | `crates/se_engine/src/scatter/CLAUDE.md` | `scatter.rs`, `scatter*.wesl`, `city.wesl`, `settlement.wesl`, `vegetation.wesl`, `orbital.rs`, `road_level.rs`, `mr_assets.rs`, `se_core`'s `mr.rs` and `procgen/civilization.rs`, `city_roads.rs` |
| Clouds, weather, gas giants' decks | `crates/se_engine/src/volumetric_clouds/CLAUDE.md` | `volumetric_clouds.rs`, `*cloud*.wesl`, `weather_sim.wesl`, `gas_giant.wesl`, `se_core/src/weather.rs` |
| The ground, flattened planets, GPU pipelines, slowdowns | `docs/notes/rendering.md` | `terrain.rs`, `planet.wesl`, `pipeline_watch.rs`, anything that makes GPU buffers or textures |
| Testing and measuring | `docs/notes/testing.md` | speed measurements (`SE_PERF`, `perf`), other galaxies and nebulae, settings save/load, freeing disk space, proving a refactor changed nothing (`.audit/tools/proof`) |
| What players get, the ownership check, the Mods menu | `docs/notes/assets-and-mods.md` | `config.rs`, `ownership.rs`, `mods.rs`, a release |
| Adding a new mod | `crates/se_engine/assets/mods/README.md` (the user's 2026-11-30: pointers for new sessions and people; hand-written, ships with the game) | making a mod's folder, its `mod.cfg`, its module, anything in `mods.rs` that every mod goes through. Keep it current in the same commit |
| Throw (Universe Sandbox's physics: bodies thrown at planets; its toolbar button and panel read "Universe Sandbox", the user's 2026-12-07) | `docs/architecture-throw.md`, and what it does in `docs/spec-throw.md` | `crates/se_core/src/usim`, `crates/se_engine/src/throw`, `assets/usim`, `assets/shaders/usim`; nothing there "repairs" an oddity of Universe Sandbox without a `Quirks` switch; a thrown rock is a temporary body of the star system (so the ground, the camera's floor and landing serve it), made and dropped only by `throw/thrown_planets.rs` |

## Build and play

- Build: `cargo build --release` (always release). The user plays from
  `target\release\spaceengine-rs.exe`, so rebuild release after every change.
- Tests: `cargo test -p se_core` and `cargo test -p se_engine --release`. The Skate 3 mod's simulation: `cargo test --release -p skate-sim`. Everything at once:
  `cargo test --workspace --release --no-fail-fast`, where one `skate-core` test fails in the untouched upstream copy too
  (its `UPSTREAM.md`).
- SpaceEngine install (read only): `D:\SteamLibrary\steamapps\common\SpaceEngine`.
- No .bat launchers yet.
- What a launch does (since 2026-11-11): it starts on Earth's ground in first person (the sandbox). `SE_SANDBOX=0` gives the
  port as it was (free flight at Earth, the saved session restored); test runs (`--run`, `--screenshot`, `--script`) and
  `--start NAME` keep the old start unless `SE_SANDBOX=1`. The sandbox's props' physics is the `rapier3d` crate (0.36, its own
  world, no Bevy plugin), and Bevy's `wav` feature is on for Half-Life 2's sounds. Since 2026-11-12 the main menu comes
  after the loading screen (the sandbox's `main_menu.rs`); test runs skip it unless `SE_MENU=1`, `SE_MENU=0` skips it in a
  normal launch, and there is none with `SE_SANDBOX=0`.
- What players get (the exe and an `assets` folder beside it), where the assets are looked for, and the ownership
  check (it starts only with the player's own Steam SpaceEngine): `docs/notes/assets-and-mods.md`. Never read
  `CARGO_MANIFEST_DIR` at run time outside tests: go through `config::asset_file` / `asset_roots` (v1.0.0 did, and
  everyone else's universe was black). Test a release the way a player gets it (`.audit/tools/package_release.sh`, that note).

## Rules from the user

- Vulkan only. VR and SE's editors are out of scope.
- SpaceEngine's assets are read from its install, never copied into the project. Megaton Rainfall's
  are the exception (the user, 2026-11-05: the port must not rely on that game): the files the port
  uses are copied into `crates/se_engine/assets/mr` and read from there. Since 2026-11-09 the user ships
  them with the port (the user: they are free to use), in its assets folder. The Viltrumite
  powers mod is the second exception (the user, 2026-11-06): the Omni-Man model and the parts of a GTA 5
  Superman mod it uses are converted once, by a tool outside the game, into `crates/se_engine/assets/mods/viltrumite`,
  shipped the same way since 2026-11-09. The game has no GTA format readers. Since 2026-12-01 his idle, walk and runs are
  Garry's Mod's player animations (the user: "use Garry's Mod's walking and running animations"), retargeted onto him by
  the same tool into that folder's `clips.sevc` (the Viltrumite notes say how). Any other game's assets stay in their installs.
- Garry's Mod's files are packs in the game's own assets (`assets/gmod/*.pak`, made by `copy_garrys_mod`); its install is
  never read while the game runs (the user, 2026-11-12: "only space engine should be loaded"). Never commit a file over
  100 MB: a push with one in its history fails. The full rule: the sandbox's notes.
- Mods' files sit outside the exe (the user, 2026-11-12: "that is how mods will be created now, files will sit outside
  exe"): every mod is a folder of its own files under `assets/mods/NAME` (its `mod.cfg` and what it `Need`s), shipped in the
  `assets` folder beside the exe and read from there at run time. Nothing of a mod is ever built into the exe (no
  `include_bytes!`, no build script embedding); its code goes in the exe only as the game's support for it (`KNOWN_CODES`).
  A big mod's files may be one pack of their own in its folder, read from disk as `assets/gmod`'s are.
- Skate 3's files (`assets/mods/skate3`, shipped, credited to EA) are written only by `copy_skate3` and `make_sounds.py`, never
  by hand. The full rule: the Skate 3 mod's notes.
- Universe Sandbox (the Throw feature, `docs/spec-throw.md`): the decompile in `C:\Users\liamw\Desktop\us decomp` may
  be used without limits (the user, 2026-12-05: "do NOT have any restrictions on what i can do with the decomps code"),
  and the textures and sounds its look needs are copied by a tool into `crates/se_engine/assets/usim` and shipped (the
  user, the same day: "Copy the needed ones and ship them"). The game never reads the Universe Sandbox install while it
  runs.
- Elite Dangerous (Sidewinder mod): follow D1 in [the Sidewinder spec](docs/spec-mods-sidewinder.md#asset-access-for-claude-d1).
  The full rule (reading the install, measuring in the user's Elite, closing it; nothing tuned by feel) is in the
  Sidewinder mod's notes.
- V switches the free flight on and off and does nothing else (the user, 2026-11-11): photo mode moved to B. Q held is the
  spawn menu while on foot or playing a mod (in free flight Q is still the roll key, as "keep the existing flight controls" says).
- When SpaceEngine itself needs running (to compare with it), a Sonnet agent (high effort) drives
  SE and takes the screenshots.
- Commit each piece of work once it builds, passes the tests and is checked; never push. Commit
  messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Keep each file's line endings (many files are CRLF): don't use `sed -i` on them.
- Never delete the user's own data (settings, saved sessions, places,
  screenshots, the game installs); scratch, build and test files may go.

## Gotchas

- Never edited by hand: the copied Skate 3 crates (`skate-core`, `skate-data`, `skate-dynamics`, `skate-net`,
  `skate-mods`, and `skate-sim` but for the files its `UPSTREAM.md` lists as ours; `oracle_trace` proves the copy),
  `vendor/ruffle` (only its numbered patches), and every file a tool writes (`assets/mods/*` but its `README.md`, the hand-written guide to adding a mod; `assets/gmod`,
  `assets/mr`, `assets/models/hero/*.bin`, `place_vectors.rs`, `effects.json`): re-run the tool (each area's notes name it).
- Things that change together (one side alone breaks the game; the areas' notes have the detail): `CloudShadow`'s last
  fields in `ground_light.wesl`, `clouds.wesl` and `volumetric_clouds.rs`; `PALETTE_BONES` in `material.rs`,
  `sidewinder_ship.wesl` and `sidewinder_shadow.wesl`; `ModelGpu` (64 bytes) and both scatter shaders' `Model`; `city.wesl`'s layout and `se_core`'s
  `city_roads.rs`; `classify` and `veg_classes`; the scatter's `S_*` / `M_*` and `library.rs`'s order; `put_building`
  and `cull_building`; `ProbeRecGpu`; the ground's vertices and geomorph with `terrain::node_vertices` and `scatter.wesl`
  `drawn_vertex`; `hero_asset.rs` and convert.py's writers; Throw's tile mapping in `throw/surface/mapping.rs` and `planet.wesl` `surf_coord`; `draw_maps.wesl`'s layout with `throw/surface/draw.rs` and `planet.wesl`'s `surf_*`; the ground's dent `surf_vertex_dent` with `scatter.wesl` `drawn_vertex` and `terrain::node_vertices`; the craters' pits `terrain/pits.rs` with `pits.wesl` (`planet.wesl`, `scatter.wesl` and `scatter_draw.wesl` bind its table); `usim/surface/dent.wesl` with its CPU twin `throw/surface/walk.rs`; the draw maps' `look` layer 3 in `draw_maps.wesl`, `dent_alive` and `walk.rs`'s decoding; `BodyGpu::surface` with both scatter shaders' `Body`; the ground's light record `PatchLight` (`terrain.rs`) with `ground_light.wesl` and `clouds.wesl`'s own copy of it. A Rust GPU record and its
  shader twin get a test that reads both files (`shader_text::assert_same_record`, or `assert_same_bytes` for a
  plain-bytes `#[repr(C)]` record: `docs/notes/rendering.md`).
- Keep the GPU's object count down: wgpu sizes every pass by the most buffers and textures ever alive at once, and that
  peak never comes down (the user's 80 to 40 fps). Cap every cache of GPU objects and pool instead of a buffer per object
  (`docs/notes/rendering.md`, "Slowdowns over a session").
- Disk space: `target/`, `target-trace/` and `.optimize/scratch/run` may go (the Recycle Bin, never a hard delete); keep
  `target/release/spaceengine-rs.exe`, `re/` and `.audit/work` (`docs/notes/testing.md`).
- Keep test runs short (the user, 2026-11-04): the ground loads in about 30 s after a jump, so wait
  about that (`wait 1500`-`2400` with `timing frame`, which runs as fast as it can), take the picture
  and end the run; never a fixed wait of several minutes "to be safe". The star browser's search
  (`search LY life|civ`) finishes in about 30 s (it stops at 10,000 systems): end the run then.
- Test runs' `shot PATH` needs a Windows path (`C:/...`): a Git Bash `/c/...` path inside `--run` is
  not converted and the picture is not saved. After a camera jump let the ground load before judging
  a picture (`wait 1200` or more): its fine nodes arrive over hundreds of frames.
- Shaders are loaded at run time from `crates/se_engine/assets/shaders` (no rebuild needed to
  try a shader change), but an edited shader takes a few hundred frames to compile in a test
  run: the ground is missing until then, so wait ~900 frames before judging a screenshot.
- Judging screenshots:
  - Make sure a screenshot is from THIS run: the port exits a few frames after requesting it
    once the file exists, so an old file with the same name used to stay (runport.sh now deletes
    it first; still check the run's log says "Screenshot saved" and the file's time).
  - Let the game load fully first. After any shader edit (planet.wesl above all) the edited
    pipelines compile for a long time and the ground or clouds are missing meanwhile (a milky or
    hazy picture with no ground is that, not a lighting bug): wait 2400+ frames, and compare with
    a run of the unedited shader before blaming the change.
- Test runs: `bash .audit/tools/runport.sh OUT.png FRAMES "cmds"` (one run at a time). Useful
  dev commands: `select NAME`, `surface LAT LON ALT_KM PITCH`, `agl M` (hold M metres above
  the ground), `fly KMS`, `spin DEG` (turn in place), `orbit DEG` (swing round the selection, as the
  right mouse button does; degrees a second), `photo 0|1|2` (photo mode: 2 is auto exposure), `exposure STOPS` (compensation, to measure dark pictures: a night's trees are level 0 or 1 in a PNG), `ambient X` (SE's
  ambient light), `shot FILE`, `wait N`, `date`, `pause`, `mods list|on NAME|off|window [off]|sound NAME` (the Mods menu; `sound` plays `sfx/NAME.ogg`, the log says decoded, playing, finished), `hero keys KEYS SECS|aim Y P|state|trace FILE [BODY]|orbit K|clip NAME|light` (the mod's hero: `hero keys w+shift 3`, `hero keys off 0`), `script PATH`
  (start a script, a file on disk too), `uiclick X Y` (a real left click for egui at that window point: the menus' buttons
  can be tested). A 1x1 screenshot
  (72 bytes) means the window was minimised at that moment: take each picture twice.
- The user's own `se.log` and `settings.cfg` are in `%APPDATA%\SpaceEngine-rs-v2`.
- Python on Windows: `read_text`/`write_text` turn LF files into CRLF. Patch files with
  `read_bytes`/`write_bytes` (and keep each file's own line endings: `git ls-files --eol FILE` says which it has; the repo is
  a mix, and `grep -c $''` counted every line of LF files here).
- wgpu's `Operations::default()` CLEARS the attachment: a pass that blends over the scene must use
  `LoadOp::Load`.
- Reverse engineering: Ghidra project in `re/ghidra_projects/se`; decompile with
  `python -I .audit/tools/dec.py FUN_x`; SE's decrypted shaders are in `re/se_shaders`.
- Test runs skip the user's settings: they use the High preset (solids at 85% of 1080 lines, no
  MSAA) and a 1600x900 window. The user plays maximised on a 3440x1440 screen (RTX 5080), since
  2026-11-04 with Custom settings (no MSAA, solids 85% of 1080 lines, VSync on, Ultra clouds; it was
  Ultra with 4x MSAA at full resolution, several times the GPU time). Measure what they see with
  `--size 3440x1440` and `vclouds 2` (or the `preset Ultra` dev command for the old settings,
  `.optimize/bench/rsn_ultra.sh`).
- Never change a Bevy material asset every frame (`Assets::get_mut`, `iter_mut`): Bevy then
  re-prepares every object using it. Per-frame values go in a storage buffer written in place: the
  star/galaxy sprites' camera values (`stars.rs` `SPRITE_CAMERA`) and terrain lighting (`terrain.rs`
  light pages). Write material assets only when a value really changes.
- After editing a shader, an older exe reading the new shaders can fail (bindings differ): rebuild.
- The catalog counts its changes (`Catalog::revision()`, and `edits()` for records changed in
  place); the nearest-star cache and the black-hole list rely on them. Change the catalog only
  through its own methods or `SeData::catalog_mut` / `catalog_get_mut`, and bump `edits` when code
  edits an existing record in place.
