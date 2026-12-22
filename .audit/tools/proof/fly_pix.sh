#!/usr/bin/env bash
# Leaving first person for the free flight with V (the real key), then flying forward: a picture and the sandbox's lines.
# Usage: PORT_BIN=.optimize/scratch/refactor/SIDE/spaceengine-rs.exe bash fly_pix.sh OUTDIR
source "$(dirname -- "$0")/../project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; mkdir -p "$OUT"; rm -f "$OUT"/*.png
C="pause; timing frame; date 2026-11-12 01:00:00; wait 2400; sbx walk -43.70 171.90 0; wait 600; sbx look 0 -12; wait 60; sbx state"
C="$C; hero keys v 0.1; wait 90; sbx state; shot $OUT/left.png; wait 40; hero keys w 1; wait 120; shot $OUT/flown.png; wait 40; hero keys v 0.1; wait 300; sbx state"
SE_SANDBOX=1 SE_SANDBOX_SPOT=7 bash "$REPO/.audit/tools/runport.sh" "$OUT/end.png" 5 "$C" > /dev/null
grep -E "sandbox: (mode|set down|left|back)" "$OUT/end.png.log" | sed -E 's/^[0-9TZ:.-]+ +//' | cut -c1-230 > "$OUT/fly.lines"
ls "$OUT" | tr '\n' ' '; wc -l < "$OUT/fly.lines"
