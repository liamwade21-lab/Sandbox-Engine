#!/usr/bin/env bash
# Pictures of the sandbox's lit things (a prop, the weapon in hand, the skater) made to repeat: the walker is set down again
# once the ground has loaded, the game clock is paused, and PORT_BIN's folder holds clock-frozen shaders.
# Usage: PORT_BIN=.optimize/scratch/refactor/SIDE/spaceengine-rs.exe bash sbx_pix.sh OUTDIR
source "$(dirname -- "$0")/../project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; mkdir -p "$OUT"; rm -f "$OUT"/*.png
C="pause; timing frame; date 2026-11-12 01:00:00; wait 2400; sbx walk -43.70 171.90 0; wait 600; sbx look 0 -12"
C="$C; sbx spawn oildrum001; wait 300; sbx weapon 4; wait 240; sbx state; sbx props; shot $OUT/weapon_prop.png; wait 40"
C="$C; mods on skate3; wait 600; skate state; shot $OUT/skater.png; wait 40"
SE_SANDBOX=1 SE_SANDBOX_SPOT=7 bash "$REPO/.audit/tools/runport.sh" "$OUT/end.png" 5 "$C" > /dev/null
grep -E "sandbox: (mode|prop |set down)|skate: |pipeline|error|panic" "$OUT/end.png.log" | sed -E 's/^[0-9TZ:.-]+ +//' | cut -c1-230 > "$OUT/sbx.lines"
ls "$OUT" | tr '\n' ' '; wc -l < "$OUT/sbx.lines"
