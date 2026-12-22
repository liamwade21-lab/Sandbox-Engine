#!/usr/bin/env bash
# The hero's walk, run and sprint on flat ground (Kansas): side views and his feet's log, whose slide_l and slide_r say how far a planted sole slides (m/s).
# Usage: [PORT_BIN=...] bash .optimize/bench/hero_walk.sh OUTDIR   (OUTDIR a C:/ path)
source "$(dirname -- "$0")/../../.audit/tools/project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; mkdir -p "$OUT"; rm -f "$OUT"/*.png "$OUT/hero.feet"
C="pause; timing frame; date 2026-06-21 12:00:00; select Earth; surface 38.5 -98.5 0.6 -5 90; agl 1.7; wait 1500"
C="$C; mods on viltrumite; wait 900; hero keys x 0.1; wait 300; hero aim 0 -15; hero dist 6; hero feet hero.feet; hero state; wait 60; shot $OUT/stand.png"
# Walking ahead (he sets off without turning), then stopping.
C="$C; hero keys w 2.5; wait 210"
# Walking to his right: he turns to it and the camera sees his side.
C="$C; hero keys d 3; wait 100; shot $OUT/walk1.png; wait 7; shot $OUT/walk2.png; wait 7; shot $OUT/walk3.png; hero state; wait 60"
# Stopping, then running and on into the sprint (Shift 1.5 s).
C="$C; wait 60; hero keys d+shift 4; wait 50; shot $OUT/run1.png; wait 4; shot $OUT/run2.png; wait 120; shot $OUT/sprint1.png; wait 3; shot $OUT/sprint2.png; hero state; wait 120"
# Back towards the camera and stopping.
C="$C; wait 60; hero keys s 1.2; wait 30; shot $OUT/back.png; wait 60; hero keys off 0; wait 60; shot $OUT/stop.png; hero state; wait 30"
bash "$REPO/.audit/tools/runport.sh" "$OUT/end.png" 5 "$C"
mv -f "$REPO/hero.feet" "$OUT/hero.feet" 2>/dev/null
grep -E "hero: on" "$OUT/end.png.log" | sed -E 's/^[0-9TZ:.-]+ +//' | cut -c1-200
