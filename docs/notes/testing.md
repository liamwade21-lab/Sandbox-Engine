# Notes: testing and measuring (speed, far places, settings, disk space)

Part of the project's notes: the top `CLAUDE.md` holds what every session needs, and this file was split
out of it on 2026-11-29, word for word. Read it before working in this area; keep it current when the area changes.

## Surface and space routes

Run `bash .optimize/bench/surface_space_perf.sh all 3440x1440` from the root in Git Bash.
It tests open ground, turns, city flight, Mars, a generated planet, two nebulae and two black holes.
Use `PORT_BIN` for an older executable with its own matching `assets/shaders`. Use the same resolution,
keep the window visible, let the shader cache warm up, and compare repeat runs without a build running.
Read `results.perf` for mean and slow frame times. Use `timing frame` only for matched pictures.
For a separate quality test, `volres 0.5` and `volres 1` change the volume resolution during a scripted run.
Use `preset Ultra` to exercise multisampled depth. The ground and its edge walls are included in
`main_opaque_pass_3d`. Check `render` for mesh instances and `wgpu` for buffers and bind groups.
Include a low turn and a flight over the city when changing terrain order or mesh layout.

## First city approach

Use `bash .optimize/bench/city_arrival.sh 3440x1440` from the root. This covers two natural level 4
cities on `RS 8514-928-8-5794237-19 1` on High. It writes screenshots, frame times and the log to a fresh
`.optimize/scratch/arrival.*` directory. Compare the worst frame and p99 during `load`, `skyline` and
`districts` to `revisit`. The first approach should stream the local flora once. Check that the skyline
and the next city both have towers, lights and traffic. Use the same executable and shader version
together. A screenshot pauses the game briefly, so the script takes the pictures outside timed segments.

## Gotchas

- A `perf NAME` segment runs until the next `perf`: put `perf jump` before a camera jump, or the jump
  and the next view count in the segment being measured. Test with `SE_CIV_TEST=2 SE_CITY_TEST=1` on a generated life world (towns on
  all suitable land), or Earth (New York 40.75 -73.98).
- Disk space: what grows is `target/` (`target/agent`, the `--profile agent` builds, reached 6 GB;
  `target/debug`; old unused files in `target/release/deps`), `target-trace/` and the test pictures in
  `.optimize/scratch/run` (up to 8 MB each). All of that can go, builds come back by themselves. Keep
  `target/release/spaceengine-rs.exe` (what the user plays) and the folders git does not hold, which
  nothing can restore: `re/` (the Ghidra project, SE's shaders, the notes on other games) and `.audit/work`.
  Use the Recycle Bin, never a hard delete: emptying it is the user's step. A full release build is slow, so
  to thin `target/release/deps` list what is in use (`cargo build --release --message-format=json` and
  `cargo test -p se_engine --release --no-run --message-format=json`, the `filenames` of each artifact) and
  take only the rest; `cargo build --release` should then compile nothing.
- Testing settings save/load (scripted runs skip the settings): run the exe unscripted with
  `APPDATA` set to a scratch folder and `timeout 60` (first run writes `settings.cfg` there at once).
  Edit that file and delete its `Version` line, run again: the port rewrites the file from what it
  loaded. Never point such runs at the user's real folder.
- Reaching the user's RSN planets by dev commands (`.optimize/bench/rsn_ultra.sh`) needs the
  `--size 3440x1440` window: at the default size the nebula's star was "not found".
- Reaching a star in another galaxy with dev commands: `select RG …` twice, `go <km inside it>`,
  `wait 600`, then `rs RS …`. The planet names then work with `select`. A nebula's star (`RSN …`):
  from inside the galaxy (`go 30000000000000000`), `goto RN …` twice with `wait 1500`, then
  `goto RSN …` (put a harmless command such as `spin 0` before it after a long wait: the name
  resolver gives up after 3000 frames of a name waiting at the front of the queue).
- Measuring speed: `SE_PERF=FILE` turns on the frame-time logger (`perf.rs`); the dev command
  `perf NAME` … `perf end` marks a segment (it runs until the next `perf`: rs8514_ultra.sh's
  `km114` also holds the jump to 3 km). The scripts in `.optimize/bench/` (`all.sh` scenes,
  `refs.sh` reference shots, `compare.py`) do this for fixed scenes; `.optimize/REPORT.md` has the
  2026-11-02 optimization results. A segment whose median sits at ~16.6 ms was capped at 60 fps by
  Bevy's own default (`WinitSettings::game()`: 60 updates a second while the window is not in focus; the port never sets it): rerun it with the window in front. A segment with passes'
  GPU times missing or tiny (seen once with the clouds off) is broken the same way: rerun it. The
  clouds' parts show as `volumetric_clouds/sim`, `shadow`, `trace`, `resolve`, `near`, `fx`.

## Proving a change changed nothing (measured in the 2026-11-29 refactor pass)

- Keep a copy of the exe from BEFORE the first change, and compare runs of it with runs of the new one. Both sides are a
  folder INSIDE the project (`.optimize/scratch/NAME/` holding the exe and `assets/shaders` made by
  `.optimize/bench/freeze_clocks.py`; `PORT_BIN` picks the exe): an exe outside the project does not find the assets.
- Always run the old exe twice first: what two runs of ONE exe differ by is the noise, and it is rarely zero.
- The bit-exact pixel check (`.optimize/bench/pixel_scenes.sh`, `pixel_cmp.py`) covers the game with the mods OFF only.
  Two runs of one exe: `town_day` identical; `forest` and `mars` differ in a few HUD digits (0.03 % of pixels by 1-2
  levels); `earth` and `jupiter` carry cloud noise (2-4 % by 1-2 levels: don't judge by them); `town_night` has its two
  states (the Viltrumite notes).
- Never compare a picture taken with the camera resting on the ground inside a forest: two builds with no change in the
  drawing differed by 1.2 % of pixels (Throw's fix round 2), because the camera's floor leaves it centimetres apart
  (6.097 m against 6.078 m over the ground, by which ground nodes had loaded when it was pushed up) and it stands inside
  a tree. Compare from a fixed place above the trees instead (`surface 48.0 8.2 3 -45`: new against base 0.0000 %, max 7).
- `.audit/tools/proof/` holds scripted runs for the sandbox and the mods (`PORT_BIN=... bash SCRIPT OUTDIR`);
  `cmp_dirs.sh A B` compares two runs' text files line for line and their pictures, `cmp_csv.py A B` a trace column by
  column. What each repeats to on one exe:
  - `sbx_pix.sh` (a prop, the pistol in hand, the skater) and `weapons_proof.sh` (every weapon: each sound as it starts,
    what is in hand, three barrels' places): the log lines repeat exactly; the pictures are one of TWO states that differ
    by 0.2 % of pixels (the first set-down's ground: the log's "which is 488 m" or "185 m over the body's radius"), so a
    changed exe must match one of the old exe's two bit for bit. What makes them repeat: `pause; timing frame`, `wait
    2400`, then `sbx walk LAT LON` to set him down AGAIN on ground that has loaded. A sandbox run without that second
    set-down does not repeat (half the picture's pixels differ). Within a state two things still flicker between runs of
    one exe, always in the same pixels: 12 pixels of `skater.png` (x 1346-1359, y 231-242, by one level) and 82 of
    `end.png` (by up to 7). `diffbox.py A.png B.png [CROP.png]` lists where two pictures differ, cluster by cluster: a
    change is this flicker when its clusters are these ones (so the shared lighting module, `sandbox_light.wesl`, was
    proven: the prop-and-weapon picture bit for bit, the skater's but for those 12 pixels).
  - `fly_pix.sh` (V to the free flight and back): the picture right after V repeats (the same two states); the last one,
    after he is set down again, does not (12 %).
  - `hero_proof.sh OUT day`: his trace, feet and boom logs repeat exactly, his picture to 0.1 % by 4 levels. `night` (a
    street in New York) has the two-state flake. `hero_keys.sh` (every movement key): state, pose and speed repeat
    exactly in every row; his place wanders by up to 5 cm on a few per cent of rows (a finer ground node arriving on
    another frame: the feet log's `level`), the boom log's pressure and `q` with it. His velocity repeats too but for
    one row (705, a frame where fast flight skims the ground), whose `vx` one exe prints as -146.2199, -146.2200 or
    -146.2201 from run to run: three runs of the old exe never showed it, the fourth did. So when a last digit differs
    between an old run and a new one, fly both a few more times before believing it (the runs pair off).
  - `sw_proof.sh` (a scripted Sidewinder flight): every column of `sw trace` repeats but `speed`, which wanders by up to
    0.005 m/s between runs (the start height). The pictures do not repeat.
  - `sw_cruise_proof.sh` (the flight's other parts: a test's `sw put` over Earth, a descent to a touchdown, a liftoff, a
    hard arrival, the drive's charge, supercruise, a glide and its end, a glide refused as too steep, a glide at Jupiter,
    an emergency drop at the Sun's exclusion zone; `sw log on` writes a line a frame): its trace repeats exactly (7,378
    rows) and so do its log's flight lines (about 17,000: `grep "pilot: \|sidewinder: seated\|km from\|sidewinder: put"`)
    but the two written before the first `sw put`, because `sw put` places the ship by numbers alone. About 4 minutes.
    Things learned writing it: a planet's speed cap brings a dive down to 30 km/s before the glide's height, so
    "closing too fast" cannot be flown at Earth; a gas giant is glided into, by its radius; only a star's zone gives the
    emergency drop; and after any drop the drive wants 10 s (`wait 1200` in the script) before the next `sw jump`.
  - `cursor_proof.sh` really grabs the cursor (`SE_HERO_GRAB=1`, `SE_MENU=1`) and logs every lock and release through
    the main menu, the walker, the Q menu, the hero and the seat: repeats exactly. `mods_proof.sh`: the mods'
    first-enable lines (timings masked).
- A test that reads source or shader text can be seen to fail without a rebuild: change the file, run the built test exe
  directly (`target/release/deps/spaceengine_rs-*.exe TESTNAME`, from `crates/se_engine`), then put back the file's
  bytes AND its times (cargo rebuilds on a changed time).
- A release build of `se_engine` takes about 11 minutes and its tests' build 4 more. `cargo check -p se_engine --release
  --tests` answers in about a minute once its first run is done: find a refactor's compile errors and unused imports with
  it first (`--message-format=json` carries the compiler's own removal of each unused import).

## Throw's cost (P10, 2026-12-07)

- `.optimize/bench/throw_scenes.sh` (`PORT_BIN=EXE bash ... OUTDIR [SCENE...]`) runs the scenes at 3440x1440 with
  `vclouds 2`, uncapped, in fixed frames; `python -I .optimize/bench/throw_table.py OUTDIR` makes the table. Under
  `timing frame` perf.rs's own frame times are the fixed 1/60 s (Bevy's `ManualDuration` drives `Time<Real>` too), so the
  table's real frame time is the log's wall clock between `perf` commands over the frames; `firstrt` runs in real time.
- Release exe of 4ef6300 (real ms a frame / main-thread CPU / Throw's GPU passes): no collision 5.8 (orbit) and 6.3
  (ground), no Throw pass recorded; a Moon-sized rock on its way 5.4 (surface 2.9); around its contact at 300x 6.7,
  10-frame peaks 8.4 (surface up to 4.3, draw maps 0.35); an hour after, 20,000 km 12.2 / 11.6 CPU (surface 2.9, draw
  maps 1.0, gas 0.8), inside the gas 12.8 (gas 1.3); a 100 km rock seen from the ground 2,000 km away, after 12.7
  (surface 6.0: the fragments' many small impacts); two Suns inside the novas 5.6 (effects 0.7); four collisions 12.5
  (surface 6.1 over the four sets). Every scene holds 60 fps. What grows after a contact is the main thread: the
  trace (`bevy/trace_chrome`, agent profile) gives `bridge::step_worlds` (the core's step) 1.6 ms a frame at contact,
  3.6 to 6.2 ms an hour after, `marks::build_impact_look` 0.6-0.7, `fragments::build_frame` 0.5.
- With no collision the 48 Throw systems run their one test each: 1-3 µs a system in the trace build (the span's own
  cost), about 0.1 ms a frame all together there; no render node records time.
- The first throw (real time, release): one frame of 29 ms against 8 ms before. Where (trace and log): the throw itself
  2.6 ms (the target's record 1.5, the world 1.2), making the 4096x2048 set 5 ms, the seed 4.3 ms on the main thread,
  the first jobs and their ~100 bind groups 2.4 ms, decoding the three collision WAVs 5.7 ms (`sound.rs`, on the first
  collision), packing the seed 1.7 ms in the render world. No pipeline is built then (all at start).
- GPU objects: peak 833 bind groups, 943 buffers before a throw; 460 textures and 494 views from round 1 (the set) and
  the same after five throw-and-reset rounds; the live counts are flat from round 2 (round 1 is 5 bind groups and 5
  buffers under: the bind-group cache's working set).
- Speed-2 (2026-12-07): the core's own cost test `cargo test -p se_core --release moon_cost -- --ignored --nocapture
  --test-threads=1` (`usim/acceptance/cost.rs`) rebuilds the bench's `moon` scene in the core (the game's settings,
  quirks and finite watch) and prints every system's share at two states, just after contact and an hour after, with
  the grid (its readbacks unanswered) and with Earth's surface fed 1,780 K (the recording) or 2,470 K (the grid's fault
  of 2026-12-07, which sheds gas puffs for ever: 2,400 bodies an hour after). `moon_fingerprint` folds every body and
  report of those whole collisions into numbers printed every 100 frames: a speed change must leave every line the same.
  The step is 0.9-1.5 ms (Earth's 100-layer radius model, rebuilt whenever its mass changes, about half; the finite
  watch next) and 2.4 ms with the gas, where everything that walks the bodies grows. The watch went from 0.73 to 0.38 ms
  there (one test a body, and no look after two groups that write nothing it watches). The game: several collisions
  step side by side (row (g)'s physics 5.3 ms in turn, 1.8-2.9 ms side by side), `marks.rs` 0.35-0.9 ms to under 0.1
  (each host placed once a frame, not once a mark), the sounds decoded from the first frame. Agent-build runs share the
  machine with builds and reviewers: a segment's CPU wanders by 2 ms between runs, so compare the parts, not the totals.
- The package (`.audit/tools/package_release.sh`) carries `assets/usim` since P10 (it did not before: a player's throw
  would have found no textures, meshes, sounds or stellar tables). The zip 918 MB (91 MB of it `usim`).
