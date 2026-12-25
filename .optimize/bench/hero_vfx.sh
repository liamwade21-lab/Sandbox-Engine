#!/usr/bin/env bash
# The Viltrumite mod's effects, filmed: bash .optimize/bench/hero_vfx.sh OUTDIR SCENE [extra run args]
# Scenes: boom (a full launch through the barrier, chase view), side (the same speed from the side), cruise (stills by speed), turn (a
# hard turn, then looking back along the trail), punch, smash, clap, land, high (a contrail at 11 km), plasma, run, or `cmds "..."`.
# Films land in OUTDIR/SCENE/NNN.jpg with a sheet OUTDIR/SCENE.jpg. PLACE and SIZE (a run's --size) can be given in the environment.
source "$(dirname -- "$0")/../../.audit/tools/project.sh" || exit 1
cd "$REPO" || exit 1
OUT="$1"; SCENE="$2"; shift 2
CMDS=""; if [ "$SCENE" = cmds ]; then CMDS="$1"; shift; fi
mkdir -p "$OUT"; D="$(cygpath -am "$OUT")/$SCENE"; rm -rf "${OUT:?}/$SCENE"; mkdir -p "$OUT/$SCENE"
PLACE="${PLACE:-date 2026-06-21 20:00:00; select Earth; surface 38.5 -98.5 0.3 -6}"
HEAD="timing frame; $PLACE; agl 60; wait ${LOAD:-900}; agl off; mods on viltrumite; wait 260"
UP="hero keys x 0.1; wait 240; hero dist 7; hero aim 0 -4; wait 5"
FLY="hero cruise 60 ${ALT:-150}; wait 60; hero cruise off"
COLS=6; N=36
case "$SCENE" in
  boom) C="$UP; hero aim 0 12; hero keys space 1.75; wait 104; film $D 48 2 640; wait 130"; N=48 ;;
  side) C="hero cruise 250 150; wait 60; hero aim 80 -4; hero dist 11; wait 20; hero cruise 420; film $D 36 1 640; wait 60" ;;
  cruise) C="hero dist 7; hero cruise 120 90; wait 90; hero aim 0 -5; film $D/a 1 1 1280; wait 4; hero cruise 250; wait 60; film $D/b 1 1 1280; wait 4; hero cruise 335; wait 40; film $D/c 1 1 1280; wait 4; hero cruise 350; wait 60; film $D/d 1 1 1280; wait 4; hero cruise 600; wait 60; film $D/e 1 1 1280; wait 4; hero cruise 1500; wait 60; film $D/f 1 1 1280; wait 8"; COLS=2 ;;
  turn) C="hero keys w 0.05; wait 4; hero keys w 1.2; wait 74; hero aim 40 5; wait 8; hero aim 40 5; film $D 24 3 640; wait 10; hero aim 40 0; wait 62; hero aim 170 4; wait 30; film $D/back 6 4 640; wait 40"; COLS=6 ;;
  punch) C="$UP; hero keys lmb 0.05; film $D 18 2 640; wait 60; hero aim 0 -20; hero keys lmb 2.3; wait 138; film $D/charged 24 2 640; wait 70" ;;
  smash) C="$UP; hero dist 8; hero aim 0 -48; wait 3; hero keys lmb 0.05; film $D 36 2 640; wait 90" ;;
  clap) C="$UP; hero dist 9; hero aim 0 -8; hero keys rmb 2.6; wait 160; film $D 48 3 640; wait 160"; N=48 ;;
  land) C="hero cruise 200 260; wait 60; hero cruise off; hero dist 8; hero aim 0 -30; wait 5; hero keys w 0.05; wait 4; hero keys w 0.05; wait 8; hero keys ctrl 6; film $D 60 4 640; wait 260"; N=60 ;;
  high) C="hero cruise 260 11000; wait 420; hero dist 8; hero aim 0 -5; film $D/a 1 1 1280; wait 6; hero aim 150 8; wait 30; film $D/b 1 1 1280; wait 6; hero aim 60 -20; hero dist 60; wait 30; film $D/c 1 1 1280; wait 8"; COLS=2 ;;
  plasma) C="hero dist 8; hero cruise 3200 3000; wait 90; film $D/a 1 1 1280; wait 4; hero cruise 6000; wait 90; film $D/b 1 1 1280; wait 4; hero aim 75 -4; wait 20; film $D/c 1 1 1280; wait 4; hero cruise 10500; wait 90; film $D/d 1 1 1280; wait 8"; COLS=2 ;;
  run) C="$UP; hero dist 7; hero aim 0 -6; hero keys shift+w 0.06; wait 5; hero keys shift 0.06; wait 3; hero keys shift+w 4; wait 70; film $D 48 3 640; wait 170"; N=48 ;;
  cmds) C="${CMDS//@/$D}" ;;
esac
SZ="${SIZE:-1600x900}"
PORT_BIN="${PORT_BIN:-$BENCH_BIN}" SE_CAPTURE_HIDDEN=1 bash .audit/tools/runport.sh "$OUT/$SCENE.end.png" 5 "$HEAD; $C" --size "$SZ" "$@" > /dev/null 2>&1
L="$OUT/$SCENE.end.png.log"
grep -E "panicked|ERROR|wgpu error|Validation|rror:" "$L" | cut -c1-400 | head -12
find "$OUT/$SCENE" -name '*.jpg' | sort | tr '\n' '\0' | xargs -0 python -I .optimize/bench/sheet.py "$OUT/$SCENE.jpg" "$COLS" $(( 1920 / COLS ))
