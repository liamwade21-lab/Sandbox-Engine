#!/usr/bin/env bash
# The hero's super run on flat ground (Kansas): Shift held and W twice, past the barrier, then let go; his trace and the air's log
# (hero.trace, hero.boom: the speed, Mach and the boom's events), and pictures on the way.
# Usage: [PORT_BIN=...] bash .optimize/bench/hero_superrun.sh OUTDIR [END]   (OUTDIR a C:/ path; END: "stop" lets go of the keys
# (default), "fly" taps Space off the run, "run" taps Space off a plain run)
source "$(dirname -- "$0")/../../.audit/tools/project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; END="${2:-stop}"; mkdir -p "$OUT"; rm -f "$OUT"/*.png "$OUT/hero.trace" "$OUT/hero.boom"
C="pause; timing frame; date 2026-06-21 12:00:00; select Earth; surface 38.5 -98.5 0.6 -5 90; agl 1.7; wait 1500"
C="$C; mods on viltrumite; wait 900; hero keys x 0.1; wait 300; hero aim 0 -10; hero dist 6; hero trace hero.trace; hero boom hero.boom; hero state; wait 30; shot $OUT/stand.png"
if [ "$END" = "run" ]; then
  # A plain run (Shift held, W), then Space tapped off it, W still held.
  C="$C; hero keys w+shift 3; wait 150; shot $OUT/run.png; hero keys w+shift+space 0.15; wait 2; shot $OUT/up1.png; hero keys w+shift 3; wait 10; shot $OUT/up2.png; wait 20; shot $OUT/up3.png; wait 60; shot $OUT/up4.png; hero state; wait 120; hero keys off 0; wait 60"
else
  # W twice with Shift held, then held: the push-off, the run up past the barrier.
  C="$C; hero keys w+shift 0; wait 4; hero keys w+shift 30; wait 20; shot $OUT/go.png; wait 100; shot $OUT/fast.png; hero state; wait 40; shot $OUT/boom1.png; wait 6; shot $OUT/boom2.png; wait 60; shot $OUT/super1.png; wait 5; shot $OUT/super2.png; wait 60; shot $OUT/super3.png; hero state"
  if [ "$END" = "fly" ]; then
    C="$C; hero keys w+shift+space 0.15; wait 2; shot $OUT/fly1.png; hero keys w 3; wait 10; shot $OUT/fly2.png; wait 20; shot $OUT/fly3.png; wait 60; shot $OUT/fly4.png; hero state; hero keys off 0; wait 30"
  else
    C="$C; hero keys off 0; wait 20; shot $OUT/brake1.png; wait 40; shot $OUT/brake2.png; wait 80; shot $OUT/stop.png; hero state; wait 30"
  fi
fi
bash "$REPO/.audit/tools/runport.sh" "$OUT/end.png" 5 "$C"
mv -f "$REPO/hero.trace" "$OUT/hero.trace" 2>/dev/null
mv -f "$REPO/hero.boom" "$OUT/hero.boom" 2>/dev/null
grep -E "hero: on|Boom|viltrumite: (boost|crater)" "$OUT/end.png.log" | sed -E 's/^[0-9TZ:.-]+ +//' | cut -c1-200
# Speed and state each 0.25 s, from the trace (clock, state, pose, speed).
awk -F, 'NR>1 && $1-last >= 0.25 {print $1, $5, $6, $11, $10; last=$1}' "$OUT/hero.trace" 2>/dev/null | tail -60
