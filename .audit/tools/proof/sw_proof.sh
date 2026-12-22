#!/usr/bin/env bash
# A scripted Sidewinder flight whose trace and log lines can be compared before and after a change.
# Usage: bash sw_proof.sh OUTDIR   ->   OUTDIR/sw.png(.log), OUTDIR/sw.trace, OUTDIR/sw.raw
source "$(dirname -- "$0")/../project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; mkdir -p "$OUT"; rm -f "$OUT/sw.trace"
CMDS="timing frame; date 2026-11-12 01:00:00; wait 1500; sw spawn; wait 900; sw board; wait 120; sw trace $OUT/sw.trace"
CMDS="$CMDS; sw state; sw thrust 0 1 0 2; wait 150; sw gear; sw throttle 0.6; wait 240; sw stick 0.4 0.3 0.1 2; wait 200"
CMDS="$CMDS; sw pip eng; sw boost; wait 200; sw hardpoints; sw fire 1; wait 120; sw fa off; sw stick -0.3 0 0.2 1; wait 120"
CMDS="$CMDS; sw fa on; sw mouse 300 -200; wait 60; sw state; sw parts; wait 60"
SE_SANDBOX=1 SE_SANDBOX_SPOT=7 bash "$REPO/.audit/tools/runport.sh" "$OUT/sw.png" 5 "$CMDS" | head -3
grep -E "sidewinder|sw:|sandbox:|mods:" "$OUT/sw.png.log" | sed -E 's/^[0-9TZ:.-]+ +//' > "$OUT/sw.raw"
wc -l "$OUT/sw.raw" "$OUT/sw.trace"
