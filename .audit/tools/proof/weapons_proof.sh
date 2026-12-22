#!/usr/bin/env bash
# Every weapon of the sandbox used in a scripted run made to repeat (the walker set down again once the ground has loaded,
# the game clock paused, clock-frozen shaders): each sound as it starts, what is in hand, where the prop is, and a picture.
# Usage: PORT_BIN=.optimize/scratch/refactor/SIDE/spaceengine-rs.exe bash weapons_proof.sh OUTDIR
source "$(dirname -- "$0")/../project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; mkdir -p "$OUT"; rm -f "$OUT"/*.png
A="sbx arsenal; sbx props"
C="pause; timing frame; date 2026-11-12 01:00:00; wait 2400; sbx walk -43.70 171.90 0; wait 600; sbx look 0 -12; sbx spawn oildrum001; wait 300; sbx props"
C="$C; sbx weapon 1; wait 120; hero keys lmb 1; wait 120; $A"
C="$C; sbx weapon 4; wait 120; hero keys lmb 1; wait 120; $A; hero keys r 0.1; wait 150; sbx arsenal"
C="$C; sbx weapon 5; wait 120; hero keys lmb 1; wait 120; $A"
C="$C; sbx weapon 6; wait 120; hero keys lmb 0.1; wait 90; hero keys rmb 0.1; wait 150; $A"
C="$C; sbx weapon 2; wait 120; hero keys rmb 0.1; wait 60; hero keys lmb 0.1; wait 60; sbx look 0 -25; sbx spawn oildrum001; wait 240; hero keys rmb 0.1; wait 90; $A; hero keys lmb 0.1; wait 150; $A"
C="$C; sbx weapon 3; wait 120; sbx spawn oildrum001; wait 240; hero keys lmb 1; wait 30; $A; hero keys lmb+rmb 0.1; wait 90; sbx props; hero keys r 0.1; wait 90; sbx props; hero keys lmb 0.3; wait 60; sbx props"
C="$C; sbx weapon 4; wait 120; shot $OUT/weapons.png; wait 40"
SE_SANDBOX=1 SE_SANDBOX_SOUNDS=1 SE_SANDBOX_SPOT=7 bash "$REPO/.audit/tools/runport.sh" "$OUT/end.png" 5 "$C" > /dev/null
grep -E " sandbox: " "$OUT/end.png.log" | grep -vE "sandbox: (starting on|Garry's Mod's files|its sound scripts|[0-9]+ of [0-9]+ view models|set down on)" | sed -E 's/^[0-9TZ:.-]+ +//' | cut -c1-200 > "$OUT/weapons.lines"
wc -l < "$OUT/weapons.lines"
