# Notes: what players get, the ownership check, the Mods menu

Part of the project's notes: the top `CLAUDE.md` holds what every session needs, and this file was split
out of it on 2026-11-29, word for word. Read it before working in this area; keep it current when the area changes.

## Gotchas

- What players get (since 2026-11-12, the user's: "the exe smaller and the big files in the folder where the exe is", for
  every file that isn't SpaceEngine's): a `Sandbox Engine` folder with the exe (code only, nothing built in) and an `assets`
  folder beside it holding `shaders`, `textures`, `models`, `mr`, `mods`, `gmod`, `usim` (Throw's Universe Sandbox
  files) and `weather` (eleven Ogg recordings and their credits). These come from `crates/se_engine/assets`. From 1.0.1 to 2026-11-12 these were built into the exe (`build.rs`, `embedded_assets.rs`,
  unpacked to `%LOCALAPPDATA%\SpaceEngine-rs-v2\assets`): gone, and a player's old unpacked copy there is no longer read.
  Order (`config::asset_dir`, found once): an `assets` folder beside the exe with `shaders` in it, then the source tree but
  ONLY for an exe inside the project folder (`config::source_assets`: `target\release`, tests, bench copies in
  `.optimize/scratch`, so shader edits need no rebuild there). Both the game and atmosphere demo look for
  the workspace and both crate manifests above the running executable. A moved checkout keeps working, even
  when launched from another folder. Never read `CARGO_MANIFEST_DIR` at run time outside tests: go
  through `config::asset_file` / `asset_roots` (v1.0.0 did, and everyone else's universe was black). If nothing is found the
  port stops with a message saying where the assets folder belongs (`ownership::check_assets`). The Megaton Rainfall
  install default (`DEFAULT_MR_PATH`) is used only by an exe inside the project. Test a release the way a player gets it:
  `bash .audit/tools/package_release.sh VERSION OUT_FOLDER` makes the zip (Python's zipfile: PowerShell's Compress-Archive
  writes backslashes in the paths); unzip it in a folder outside the project and run it with `LOCALAPPDATA` and `APPDATA`
  set to empty scratch folders (a new PC: it must find SE through Steam and log its files' folder there).
  `PACKAGE_EXE=PATH` packages another exe (an agent build) for such a test. Measured 2026-12-07: the zip is 918 MB (91
  MB of it `usim`, 117 MB unpacked, its largest file `molten_01.ktx2` 11 MB); a throw at Earth from the unzipped copy read
  everything from its own `assets` (the log's "The port's own files" line is the only root: an exe outside the project
  never reads the source tree), decoded the three collision sounds and ran the surface map, with no error.
- Publishing a release (only when the user asks for it; done this way for 1.1.0 to 1.5.1; the site's publishing took
  about 5 minutes for 1.5.0, not the usual one: `gh run list -R liamwade21-lab/wadeball-mod-collection -L 1` says
  when it is done): `cargo build --release`;
  `bash .audit/tools/package_release.sh VERSION release` (the version is only the zip's and the tag's name: the code's
  own stays 0.1.0); test the zip as above with one short run; `git push origin main`; `gh release create vVERSION
  release/Sandbox-Engine-VERSION-windows.zip -R liamwade21-lab/Sandbox-Engine --target main --title "Sandbox Engine
  VERSION" --notes-file FILE --latest` (the upload of 0.8 GB takes a few minutes: run it in the background). Then the
  website, which is another project, `Desktop\Wadeball Mod Collection` (read its `CLAUDE.md` first): in `data/mods.js`
  the Sandbox Engine entry's `version`, `released`, `download` (url, label, size in MiB) and a new first `changelog`
  entry; commit and push it (pushing publishes the site), then check the live `data/mods.js` serves the new version.
- The ownership check (`ownership.rs`, the user's 2026-11-07: friends may play it only with their own SpaceEngine): before
  anything reads SE's files, `main` calls `ownership::check`, which sets `cfg.se_path` to the verified install. First run:
  the copy Steam lists is kept without asking if it passes (since 2026-11-09), else a Windows dialog asks for SpaceEngine.exe; it passes only if it is SE's program (version resource), in a Steam library
  beside `data`, with `appmanifest_314650.acf` naming its folder (StateFlags 4), the library in Steam's
  `libraryfolders.vdf` with 314650 in it, and the manifest's `LastOwner` in Steam's `config/loginusers.vdf`. The choice is
  kept in `ownership.cfg` in the user folder and checked again every start. Test runs open no dialog (they check the copy
  Steam lists, writing nothing); `--se-path` / `SE_PATH` must pass the same check. It reads Steam's files only, never runs
  or changes anything. The loading screen is only "Sandbox Engine Loading..." on black (`splash.rs`, the user's choice):
  don't bring SE's splash art back.
- Adding a new mod: `crates/se_engine/assets/mods/README.md` is the guide (what a mod is, which of the three to copy
  from, every place in the code a new one is wired in, the rules, a checklist). It is hand-written, ships with the game,
  and names functions in `mods.rs`: when one of them is renamed or the way mods are wired changes, change the guide in
  the same commit.
- Mods menu (`mods.rs`; the plan is `docs/spec-mods-viltrumite-powers.md`, its Build log says what each step did): a
  mod is a folder under `assets/mods` with a `mod.cfg` (`Name`, `Description`, `Code`, repeated `Need "relative path"`).
  The scan and `mod_file` look beside the exe first, then in the source tree, per file (as orbital.rs's textures). List
  in `Need` only files that exist: one missing greys the row. A new mod's `Code` goes in `KNOWN_CODES`. Every way off goes
  through `ModControl::off`; `off_for_pilot_or_script` runs after `ship_input`, `move_mode_keys` (key 4) and `input_controls` and before `run_script`,
  so the mod is off first. With the mod off only run conditions run; keep it so. `SE_MODS=0` hides it all. Test a grey row
  with a copy of the exe beside `assets/shaders` and `assets/mods/NAME/mod.cfg` (`SE_UI_OPEN=mods` or `mods window`), and
  wait 1500 frames before judging a picture: earlier ones can be black, even the panels. A pale Earth ground with the rocks
  still brown (`refs.sh` used to catch it at 1200 frames) is the ground half loaded, not a bug: it is gone by 3000.
