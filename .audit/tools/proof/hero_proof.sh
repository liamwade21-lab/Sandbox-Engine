#!/usr/bin/env bash
# The Viltrumite mod's hero through a scripted run, for comparing two exes: his traces, his log lines and two pictures.
# Usage: [PORT_BIN=...] bash hero_proof.sh OUTDIR [day|night|both]
#   day:   a forest by day; he stands, walks, takes off, cruises (trace, feet, sound trace, boom log, state lines, a picture)
#   night: a street in New York by night, where the street lamps light him (state lines, a picture)
source "$(dirname -- "$0")/../project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; WHICH="${2:-both}"; mkdir -p "$OUT"
RUN="$REPO/.audit/tools/runport.sh"
lines() { grep -E " viltrumite: | mods: " "$1" | sed -E 's/^[0-9TZ:.-]+ +//; s/[0-9.]+ (ms|s) (after|to)/N \1 \2/g; s/in [0-9]+ ms/in N ms/g' | cut -c1-260 > "$2"; }
if [ "$WHICH" != night ]; then
  rm -f "$OUT/hero.trace" "$OUT/hero.feet" "$OUT/sound.trace" "$OUT/boom.csv"
  C="pause; timing frame; date 2026-06-21 12:00:00; select Earth; surface 47.95 8.05 0.3 -5 90; agl 1.7; wait 1500"
  C="$C; mods on viltrumite; wait 900; hero hold on; hero trace $OUT/hero.trace; hero feet $OUT/hero.feet; hero sound trace $OUT/sound.trace; hero boom $OUT/boom.csv"
  C="$C; hero state; wait 60; hero keys w 2; wait 200; hero state; hero keys space 0.2; wait 200; hero state; hero keys w 2; wait 200"
  C="$C; hero cruise 400 300; wait 300; hero state; hero aim 20 0; wait 60"
  bash "$RUN" "$OUT/day.png" 5 "$C" > /dev/null
  lines "$OUT/day.png.log" "$OUT/day.lines"
fi
if [ "$WHICH" != day ]; then
  C="pause; timing frame; date 2026-06-22 03:00:00; select Earth; surface 40.7498 -73.9796 0.3 -4 40; agl 4; wait 2400"
  C="$C; mods on viltrumite; wait 900; hero hold on; hero state; wait 400; hero state; hero aim 150 5; wait 60"
  bash "$RUN" "$OUT/night.png" 5 "$C" > /dev/null
  lines "$OUT/night.png.log" "$OUT/night.lines"
fi
wc -l "$OUT"/*.lines "$OUT"/*.trace "$OUT"/*.feet "$OUT"/*.csv 2>/dev/null | tail -8
