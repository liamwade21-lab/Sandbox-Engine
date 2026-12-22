#!/usr/bin/env bash
# The hero's controls that change how he moves (the code change 16 moves), each pressed in a scripted run: the super jump,
# the take-off tap, W twice into fast flight, the speed ramp, the dive and its pull-up, S twice to a hover, X's drop, a full
# ground charge and its launch, Z's stop. His trace, feet and boom logs and his state lines, to compare two exes.
# Usage: [PORT_BIN=...] bash hero_keys.sh OUTDIR
source "$(dirname -- "$0")/../project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; mkdir -p "$OUT"; rm -f "$OUT/hero.trace" "$OUT/hero.feet" "$OUT/boom.csv"
C="pause; timing frame; date 2026-06-21 12:00:00; select Earth; surface 47.95 8.05 0.3 -5 90; agl 1.7; wait 1500"
C="$C; mods on viltrumite; wait 900; hero hold on; hero trace $OUT/hero.trace; hero feet $OUT/hero.feet; hero boom $OUT/boom.csv; hero state"
C="$C; hero keys ctrl+space 0.1; wait 150; hero state; wait 200; hero state"
C="$C; hero keys space 0.1; wait 150; hero state"
C="$C; hero keys w 0.05; wait 8; hero keys w 0.05; wait 60; hero state; hero keys w 1.5; wait 120; hero state"
C="$C; hero keys ctrl 0.6; wait 60; hero state"
C="$C; hero keys s 0.05; wait 8; hero keys s 0.05; wait 60; hero state"
C="$C; hero keys x 0.1; wait 300; hero state"
C="$C; hero keys space 1.9; wait 200; hero state; hero keys z 0.1; wait 60; hero state; wait 30"
bash "$REPO/.audit/tools/runport.sh" "$OUT/keys.png" 5 "$C" > /dev/null
grep -E " viltrumite: | mods: " "$OUT/keys.png.log" | sed -E 's/^[0-9TZ:.-]+ +//; s/[0-9.]+ (ms|s) (after|to)/N \1 \2/g; s/in [0-9.]+ ms/in N ms/g' | cut -c1-260 > "$OUT/keys.lines"
wc -l "$OUT"/keys.lines "$OUT"/hero.trace "$OUT"/hero.feet "$OUT"/boom.csv | head -4
