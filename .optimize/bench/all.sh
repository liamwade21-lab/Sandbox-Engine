#!/usr/bin/env bash
# All benchmark scenes, one after another: bash .optimize/bench/all.sh [OUTDIR] [SCENE...]
# Each scene marks segments with `perf NAME`; see scene.sh. Summary lines go to OUTDIR/*.perf.
source "$(dirname -- "$0")/../../.audit/tools/project.sh" || exit 1
B="$REPO/.optimize/bench"
OUT="${1:-$REPO/.optimize/scratch/run}"; shift
D="date 2026-06-21 12:00:00"
declare -A S
# Measure the same 300 frames even on a fast machine that reaches the end
# of the sample while the first shaders are still compiling. Capture later.
S[start]="perf startup; wait 300; perf end; wait 900"
S[space]="$D; goto Earth 20000; wait 400; perf space_earth; wait 600; perf end"
S[galaxy]="$D; galactic 30000; wait 600; perf galaxy_view; wait 600; perf end"
S[fly]="$D; goto Earth 20000; wait 100; look Sagittarius A*; wait 60; perf fly_1e14; fly 1e14; wait 1200; perf fly_1e15; fly 1e15; wait 1200; perf end; fly 0"
S[earth]="$D; select Earth; surface 45 90 0.3 -10 0; wait 900; perf earth_still; wait 300; perf earth_look; spin 72; wait 1000; perf end; spin 0"
S[mars]="$D; select Mars; surface -14.6 175.5 0.3 -10 0; wait 900; perf mars_still; wait 300; perf mars_look; spin 72; wait 1000; perf end; spin 0"
S[nebula]="$D; select Skylias Stellar Nursery; go 150000000000000; wait 900; perf neb_still; wait 300; perf neb_look; spin 72; wait 1000; perf end; spin 0"
S[tarantula]="$D; select Tarantula Nebula; go 900000000000000; wait 900; perf tar_still; wait 300; perf tar_look; spin 72; wait 1000; perf end; spin 0"
# Allow the star field and then the new procedural system to load before
# selecting its planet. An early select otherwise leaves Earth selected.
R="goto Earth 20000; wait 650; rs RS 8514-1828-5-27938-309; wait 1200; select RS 8514-1828-5-27938-309 2"
S[rsplanet]="$D; $R; surface 20 30 0.3 -10 0; wait 900; perf rs_still; wait 300; perf rs_look; spin 180; wait 1000; perf end; spin 0"
S[rsground]="$D; $R; surface -35 120 0.002 -5 0; wait 900; perf rsg_still; wait 300; perf rsg_look; spin 180; wait 1000; perf end; spin 0"
ORDER="${*:-start space galaxy fly earth mars rsplanet rsground nebula tarantula}"
for s in $ORDER; do
    bash "$B/scene.sh" "$s" "${S[$s]}" "$OUT" || exit 1
    test -s "$OUT/$s.perf" && test -s "$OUT/$s.png" && test -f "$OUT/$s.png.log" || exit 1
    if grep -E 'command target not found|procedural star not found|unknown command|panicked at|Validation Error| ERROR ' "$OUT/$s.png.log"; then
        echo "Invalid benchmark scene: $s" >&2
        exit 1
    fi
done
