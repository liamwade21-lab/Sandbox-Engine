#!/usr/bin/env bash
# Same camera path at four flight speeds. Measure real frames, not the fixed
# simulation clock used for visual tests. Use PORT_BIN for a different build.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
size="${1:-3440x1440}"
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "$REPO/.optimize/scratch/flight-perf.XXXXXX")
d=$(cygpath -am -- "$run")
echo "Flight results in $d"
cmd="date 2026-06-21 12:00:00; vclouds 2; select Earth; surface 20 0 150000 -90; wait 1250"
cmd+="; perf distant; wait 270; perf jump; shot $d/earth.png; goto Earth 20000; wait 220"
cmd+="; look Sagittarius A*; wait 90; perf fly14; fly 1e14; wait 1100; perf fly15; fly 1e15; wait 1100"
cmd+="; perf rush; fly 1e16; wait 1000; perf warp; fly 1e17; wait 1200; perf coast; fly 0; wait 420; perf end; wait 30"
if ! SE_PERF="$d/results.perf" SE_NO_VSYNC=1 RUST_LOG=warn,spaceengine_rs=info \
    bash "$REPO/.audit/tools/runport.sh" "$d/end.png" 10 "$cmd" --size "$size" > "$run/run.log" 2>&1; then
    tail -20 "$run/run.log"
    exit 1
fi
if grep -E 'ERROR |panicked at|Validation Error|unknown command' "$run/end.png.log" | tail -10 | grep .; then exit 1; fi
test -s "$run/earth.png" && test -s "$run/end.png" || exit 1
grep -m1 'render_scale: Scene ' "$run/end.png.log" || true
cut -f1-7 "$run/results.perf"
# Timing varies by GPU. Check the sample and sequence, not a machine-specific FPS.
awk -F '\t' '
  BEGIN {split("distant jump fly14 fly15 rush warp coast", labels, " ")}
  {if ($1 != labels[NR] || $2 !~ /^frames [0-9]+$/ || substr($2, 8) + 0 < 250) bad=1}
  END {exit (bad || NR != 7)}
' "$run/results.perf"
