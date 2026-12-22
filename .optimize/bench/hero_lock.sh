#!/usr/bin/env bash
# The lock-on (`viltrumite/lock.rs`): from a hover over Kansas, W twice into fast flight, then a star selected and locked on (G)
# after SECS of W, then W held all the way there. The log's lock lines (the trip time it promised) and, from the trace, his
# speed and state each second, so the promise can be held against the real trip.
# Usage: [PORT_BIN=...] bash .optimize/bench/hero_lock.sh OUTDIR [TARGET] [SECS] [FRAMES]   (OUTDIR a C:/ path; TARGET default
# Sirius; SECS of fast flight before the lock, default 1; FRAMES waited after it, default 2400, at 60 a second)
source "$(dirname -- "$0")/../../.audit/tools/project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; TARGET="${2:-Sirius}"; SECS="${3:-1}"; FRAMES="${4:-2400}"; mkdir -p "$OUT"; rm -f "$OUT"/*.png "$OUT/hero.trace"
W=$(awk -v s="$SECS" 'BEGIN { printf "%d", s * 60 }')
C="pause; timing frame; date 2026-06-21 12:00:00; select Earth; surface 38.5 -98.5 3 0; wait 1200"
C="$C; mods on viltrumite; wait 600; hero air; hero aim 0 30; hero dist 8; hero trace hero.trace; wait 60"
C="$C; hero keys w 0; wait 4; hero keys w 600; wait $W; hero state; select $TARGET; hero keys w+g 0; wait 2; hero keys w 600; wait 60"
C="$C; shot $OUT/locked1s.png; wait $FRAMES; hero state"
bash "$REPO/.audit/tools/runport.sh" "$OUT/end.png" 5 "$C"
mv -f "$REPO/hero.trace" "$OUT/hero.trace" 2>/dev/null
grep -E "viltrumite: |hero: (state|on)" "$OUT/end.png.log" | sed -E 's/^[0-9TZ:.-]+ +//' | cut -c1-200 | head -20
# State, pose, speed (m/s) and height each second, from the trace.
awk -F, 'NR>1 && $1-last >= 1.0 {print $1, $5, $6, $11, $10; last=$1}' "$OUT/hero.trace" 2>/dev/null | tail -45
