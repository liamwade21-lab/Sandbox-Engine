# Notes: testing and measuring (speed, far places, settings, disk space)

Part of the project's notes: the top `CLAUDE.md` holds what every session needs, and this file was split
out of it on 2026-11-29, word for word. Read it before working in this area; keep it current when the area changes.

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
