# Sandbox Engine

Read PROGRESS.md first. CLAUDE.md points to the notes for each part of the game.
Use this checkout. Paths in older reports can refer to previous copies.

## Build and play

On Windows use stable Rust for MSVC, Microsoft C++ Build Tools, the Windows SDK and Git Bash.
The game uses Vulkan and reads the player's Steam copy of SpaceEngine. Leave that install alone.

Run these from the workspace root.

* Build with `cargo build --release --locked`. Rebuild the release executable after code changes.
* Launch `target\release\spaceengine-rs.exe` or use `cargo run --release -p se_engine`.
* Launch the separate demo with `cargo run --release -p se_engine --bin atmo_demo`.
* Test with `cargo test --release --locked -p se_core -p se_engine -p skate-sim --lib --bins --no-fail-fast`.
  Use a temporary directory outside the checkout for `TEMP` and `TMP` during the suite.
  The standalone download test checks that it cannot find project assets in a parent folder.

## Paths and tests

Use `config::asset_file` and `config::asset_roots`. The packaged game uses the assets beside the executable.
Inside this checkout the game can also find `crates/se_engine/assets` by walking up from the executable.
Keep the workspace manifests with the source when moving it. Keep absolute build paths out of runtime code.

In Git Bash use `bash .audit/tools/runport.sh "$TEMP/sandbox-test.png" 900 "timing frame; mods list"`
for a short test. Run one game at a time. Use a fresh screenshot name. Scripted runs skip player settings and saves.
Set `RUST_LOG=warn,spaceengine_rs=info` when inspecting game events. Set `PORT_BIN` to compare specific builds.

Test scripts source `.audit/tools/project.sh` to locate the workspace. For image comparisons, create a Python
environment with `python -m venv .optimize/scratch/python`, then run
`.optimize/scratch/python/Scripts/python.exe -m pip install numpy Pillow`. The scripts use it when present.
Run `bash .optimize/bench/weather.sh` for weather and `bash .optimize/bench/flight_visuals.sh` for
gas giants, cloud transitions and Io. Run `bash .optimize/bench/lava.sh` for dry high ground,
catalog lava, and generated planets and moons. These use game captures. Allow the shader cache to warm up.
Run `bash .optimize/bench/weather_audio.sh` for the live lightning, precipitation, dust and sound check.
Run `bash .optimize/bench/snow.sh` for walking, jumping, sprinting, icy moons, a generated planet and dry controls.
Run `bash .optimize/bench/snow_distance.sh` to check the same snow from 15 m to 6 km,
with and without a storm, in fast flight and after landing. It also checks low detail terrain,
temperate lowlands and an icy moon. Keep `SE_SANDBOX` unset for this flight.
Run `bash .optimize/bench/snow_mods.sh` for prop contacts, Viltrumite, Skate 3 and Sidewinder.
All three scripts check actual sound playback, so use an enabled audio device. For a silent test use
`cargo test --release --locked -p se_engine --bin spaceengine-rs snow`.
The shipped modding guide is `crates/se_engine/assets/mods/README.md`. Ground contact with snow
is recommended for mods. Keep normal controls and flight rules intact.
For Skate 3, compare all 1,000 ticks with `cargo test --release --locked -p skate-sim --lib oracle_trace -- --ignored`.
Set `SKATE3_ASSET_ROOT` to the absolute path of `crates/se_engine/assets/mods/skate3`,
`SKATE3_TRACE_EXPECT` to `crates/skate-sim/src/tests/fixtures/oracle_trace_upstream.txt` (absolute path)
and `SKATE3_TRACE_OUT` to a new file in your own scratch folder.
Set `SE_SNOW_TRACE=1` with `RUST_LOG=warn,spaceengine_rs=info` to log cover at `sbx where`, contacts,
mesh sizes, playback speed and fresh snow. Add `SE_SANDBOX_SOUNDS=1` to log voices that started.
For sliders use `uiclick X Y down; wait 5; uiclick X Y up` in a scripted run with `SE_UI_OPEN=settings`.
Use `cargo test --release --locked -p se_engine --bin spaceengine-rs volumetric_clouds::audio`
for the mixer and echo tests without a sound device. Set `SE_WEATHER_MIX_F32` to a new file in
scratch for the 40 second stereo test mix (48 kHz, interleaved floats).
Run `bash .optimize/bench/city_lights.sh` for Earth with moonlight, sunset over New York,
an alien world with and without air, a ringed colony and settlements near two lava shores.
Run `bash .optimize/bench/city_arrival.sh 3440x1440` to time the first approach to a level 4 city,
a second city and the flight back. Use real frame times. Keep the game visible and avoid concurrent builds.
Run `bash .optimize/bench/flight_perf.sh` for distant Earth and four speeds toward Sagittarius A*.
It defaults to 3440x1440. Pass another size as the first argument. Compare the same size and preset
with no build running. This benchmark measures real frame times and checks all seven segments.
Run `bash .optimize/bench/surface_space_perf.sh all 3440x1440` for 14 surface, nebula and black hole
segments. Replace `all` with `surface`, `planet`, `nebula` or `hole` for one route. Keep the game in
front and leave the clock on real time. Use `volres 1` in a separate scripted run to check full volume detail.
For a wider check use `RUST_LOG=warn,spaceengine_rs=info bash .optimize/bench/all.sh .optimize/scratch/scenes`
in Git Bash with a fresh output folder. Check the ten captures. The first 300 frames measure
startup even though the screenshot waits for shader compilation.

For low memory tests, `SE_VRAM_MB=2048` caps the selected adapter budget and presets in scripted runs.
It cannot reproduce a different GPU. Use a separate process with a fresh `APPDATA` for real startup,
settings, or `--safe-gpu` tests. Never put a test recovery flag in the player's settings folder.
Keep the executable beside its matching assets when testing a zip outside the checkout.
On Windows, `python .optimize/bench/startup.py` opens and closes five real test windows with isolated
profiles. For a packaged build pass the full path to the extracted executable as the first argument.
It checks fresh startup, recovery, settings backup, restart, the manual switch and old memory errors.

Preserve line endings, the player's data, `re/`, `.audit/work/` and the playable executable.
Keep generated assets and upstream copies intact. Only publish releases or push when asked.
After every task, permanently delete only the temporary test files you created and verified.
Check the exact paths first. Keep shared tools, player files, releases and the playable build.
