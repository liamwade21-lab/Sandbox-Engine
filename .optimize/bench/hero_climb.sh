#!/usr/bin/env bash
# The hero climbing steeply in fast flight, W held, past Hyper's arm-out speed (`tune::ARM_AHEAD_MS`): his trace (pose, speed,
# lead_deg: how far the way his clip leads is off his velocity) and pictures on the way.
# Usage: [PORT_BIN=...] bash .optimize/bench/hero_climb.sh OUTDIR [moon|earth|stack] [PITCH]   (OUTDIR a C:/ path; PITCH the
# climb, default 70)
#   moon: airless, the cap far over 31 km/s, so the arm comes out; above 8.7 km the view holds no horizon there, so the climb
#         reads as level and it's the arm ahead, never the arm up.
#   earth: in air, capped at 30 km/s, so his arms stay back all the way.
#   stack: earth, then a boost stack (Space held a full charge, let go) at the cap: 45 km/s, the arm up while he climbs.
source "$(dirname -- "$0")/../../.audit/tools/project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; WHERE="${2:-moon}"; PITCH="${3:-70}"; mkdir -p "$OUT"; rm -f "$OUT"/*.png "$OUT/hero.trace"
if [ "$WHERE" = "moon" ]; then P="select Moon; surface 0 30 20 0"; else P="select Earth; surface 38.5 -98.5 3 0"; fi
C="pause; timing frame; date 2026-06-21 12:00:00; $P; wait 1200"
C="$C; mods on viltrumite; wait 600; hero air; hero aim 0 $PITCH; hero dist 8; hero trace hero.trace; hero state; wait 60; shot $OUT/hover.png"
# W twice: fast flight, then held.
C="$C; hero keys w 0; wait 4; hero keys w 20; wait 120; shot $OUT/w2s.png; wait 120; shot $OUT/w4s.png; hero state"
if [ "$WHERE" = "stack" ]; then
  # Space held past the tap's time and a full charge (`TAP_S` + `STACK_CHARGE_S`), W still held, then let go.
  C="$C; hero keys w+space 1.3; wait 80; hero keys w 10; wait 4; shot $OUT/stack1.png; wait 10; shot $OUT/stack2.png; hero state"
  # SIDE (a 4th argument, degrees): the view swung that far round as the arm-up settles, to see him side on while he turns.
  if [ -n "$4" ]; then C="$C; hero aim $4 $PITCH; shot $OUT/side1.png; shot $OUT/side2.png"; fi
  C="$C; wait 20; shot $OUT/stack3.png; wait 40; shot $OUT/stack4.png; hero state; wait 60"
else
  C="$C; wait 120; shot $OUT/w6s.png; wait 90; shot $OUT/w8s.png; wait 90; shot $OUT/w10s.png; hero state; wait 90; shot $OUT/w12s.png; wait 60"
fi
bash "$REPO/.audit/tools/runport.sh" "$OUT/end.png" 5 "$C"
mv -f "$REPO/hero.trace" "$OUT/hero.trace" 2>/dev/null
grep -E "hero: on|hero air|viltrumite: (boost|crater)|top" "$OUT/end.png.log" | sed -E 's/^[0-9TZ:.-]+ +//' | cut -c1-220 | head -12
# Each change of state, pose or frame, then state, pose, speed, height and lead_deg each 0.5 s, from the trace.
awk -F, 'NR>1 {k=$5" "$6" "$4; if (k!=last) {print "change", $1, k, $11, $10, $19; last=k}}' "$OUT/hero.trace" 2>/dev/null | head -20
awk -F, 'NR>1 && $1-last >= 0.5 {print $1, $5, $6, $11, $10, $19; last=$1}' "$OUT/hero.trace" 2>/dev/null | tail -30
