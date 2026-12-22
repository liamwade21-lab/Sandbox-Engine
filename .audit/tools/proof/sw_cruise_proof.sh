#!/usr/bin/env bash
# A scripted Sidewinder flight through the parts of a tick sw_proof.sh does not reach: a test's placing over Earth, a
# descent on the gear to a touchdown, a liftoff, a hard arrival on the ground, the frame shift drive's charge, supercruise,
# a dive into the glide and out of it to normal flight, and a second, steeper dive that ends in an emergency drop. Its
# trace (a row a tick) and its log (a line a frame with `sw log`) can be compared before and after a change.
# Usage: PORT_BIN=... bash sw_cruise_proof.sh OUTDIR   ->   OUTDIR/sw.png(.log), OUTDIR/sw.trace, OUTDIR/sw.raw
source "$(dirname -- "$0")/../project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; mkdir -p "$OUT"; rm -f "$OUT/sw.trace"
C="timing frame; date 2026-11-12 01:00:00; wait 1500; sw spawn; wait 900; sw board; wait 120; sw trace $OUT/sw.trace; sw log on"
# The ground: 300 m up, the gear out, down at a fifth of the vertical thrusters to a touchdown; up again; down at full.
C="$C; sw put Earth 0.3; wait 30; sw gear; wait 400; sw thrust 0 -0.2 0 60; wait 2400; sw state"
C="$C; sw thrust 0 1 0 4; wait 300; sw state; sw thrust 0 -1 0 30; wait 900; sw state"
# Supercruise and the glide: 100 km up, the nose into the escape cone, the drive charged, then the nose 40 degrees down.
C="$C; sw put Earth 100; wait 30; sw aim 85; sw jump; wait 400; sw state; sw throttle 0.3; wait 240; sw throttle 0; sw aim -40; wait 1500; sw state"
# Supercruise again, straight at the planet: a glide refused as too steep on entry.
C="$C; sw put Earth 100; wait 30; sw aim 85; sw jump; wait 400; sw throttle 1; wait 200; sw aim -85; wait 600; sw state"
# At Jupiter, a gas giant: the glide goes by its radius.
C="$C; sw put Jupiter 1500; wait 1200; sw aim 85; sw jump; wait 400; sw throttle 0; sw aim -85; wait 3300; sw state"
# At the Sun, just outside its exclusion zone (1.05 of its radius): the dive ends in an emergency drop.
C="$C; sw put Sun 36000; wait 1200; sw aim 85; sw jump; wait 400; sw throttle 0; sw aim -89; wait 3000; sw state; sw parts"
SE_SANDBOX=1 SE_SANDBOX_SPOT=7 bash "$REPO/.audit/tools/runport.sh" "$OUT/sw.png" 5 "$C" | head -3
grep -E "sidewinder|sw:|sandbox:|mods:" "$OUT/sw.png.log" | sed -E 's/^[0-9TZ:.-]+ +//' > "$OUT/sw.raw"
wc -l "$OUT/sw.raw" "$OUT/sw.trace"
