#!/usr/bin/env bash
# First entry into a level 4 megalopolis, another city on the same planet, then a return.
# Keep the game in front. PORT_BIN can select the last release with its own shaders.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
cd "$REPO"
size="${1:-3440x1440}"
mkdir -p .optimize/scratch
run=$(mktemp -d "$REPO/.optimize/scratch/arrival.XXXXXX")
d=$(cygpath -am -- "$run")
echo "City captures in $d"

# Start above the skyline's range. The simulation is paused, frame times are real.
# fly 12 moves 60 metres per frame. Keep every screenshot outside timed segments.
cmd="pause; preset High; levels 2; vclouds 2; photo 0; date 2026-12-22 17:04:37; select Earth; wait 700"
cmd+="; rs RS 8514-928-8-5794237-19; wait 880; select RS 8514-928-8-5794237-19 1; fov 55"
cmd+="; surface -45.565 -117.519 36 -89.999 0; wait 950; perf orbit; wait 105"
cmd+="; perf descent; fly 12; wait 199; perf load; wait 155; perf skyline; wait 135"
cmd+="; perf districts; wait 72; fly 0; perf overhead; wait 140; perf end; shot $d/above.png; wait 42"
cmd+="; perf dive; surface -45.565 -117.519 2 -24 5; agl 1250; wait 165; perf near; wait 230; perf end"
cmd+="; shot $d/near.png; wait 40; agl off; perf jump; surface -36.675 -111.296 2 -24 0; agl 1200"
cmd+="; wait 170; perf arrival; wait 240; perf end; shot $d/arrival.png; wait 45; agl off"
cmd+="; surface -45.565 -117.519 36 -89.999 0; wait 325; perf revisit; fly 12; wait 567; fly 0; perf end; wait 85"
if ! SE_PERF="$d/results.perf" SE_FRAMETIME_LOG="$d/frames.log" SE_NO_VSYNC=1 RUST_LOG=warn,spaceengine_rs=info \
    bash .audit/tools/runport.sh "$d/end.png" 10 "$cmd" --size "$size" > "$d/run.log" 2>&1; then
    tail -10 "$run/run.log"
    exit 1
fi
log="$d/end.png.log"
if grep -Ei 'ERROR |panicked at|Validation Error|unknown command|not found|height atlas is full' "$log" | tail -8 | grep .; then exit 1; fi
grep -Fq 'RS 8514-928-8-5794237-19 1: a level 4 civilization' "$log"
grep -Fq "render_scale: Scene $size on $size" "$log"
grep -Fq 'scatter: a flora for the body' "$log"
if grep -Fq 'scatter: streaming' "$log"; then
    grep -Fq 'scatter: local flora ready' "$log"
fi
for name in above near arrival end; do test -s "$d/$name.png"; done
cut -f1-7 "$d/results.perf"
awk -F '\t' '
    BEGIN {n=split("orbit descent load skyline districts overhead dive near jump arrival revisit", labels, " ")}
    {
        if ($1 != labels[NR] || $2 !~ /^frames [0-9]+$/ || substr($2,8)+0 < 70) bad=1
        if (NR>=2 && NR<=5) {
            ms=substr($6,5)+0
            if (ms>worst) worst=ms
        }
    }
    END {
        if (bad || NR != n || worst<=0) exit 1
        printf "Slowest frame on first descent %.2f ms\n", worst
    }
' "$d/results.perf"
