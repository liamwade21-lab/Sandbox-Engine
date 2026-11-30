#!/usr/bin/env bash
# Compare two proof folders: every text file line for line (count of differing lines), every picture by pixel_cmp.
# Usage: bash cmp_dirs.sh A B
A="$1"; B="$2"
for f in "$A"/*.lines "$A"/*.trace "$A"/*.feet "$A"/*.csv; do
  [ -f "$f" ] || continue
  n=$(basename "$f")
  if [ ! -f "$B/$n" ]; then echo "$n: missing in B"; continue; fi
  d=$(diff "$f" "$B/$n" | grep -c '^[<>]')
  echo "$n: $(wc -l < "$f") lines, $d differing lines"
done
python -I "C:/Users/liamw/Desktop/Sandbox Engine/.optimize/bench/pixel_cmp.py" "$A" "$B"
