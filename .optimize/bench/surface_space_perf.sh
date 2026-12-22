#!/usr/bin/env bash
# Real frames on a repeatable route. The fly and spin commands move a fixed amount per frame.
# bash .optimize/bench/surface_space_perf.sh [surface|planet|nebula|hole|all] [3440x1440]
# PORT_BIN may point to a saved build with its own assets/shaders. Keep the game in front.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
cd "$REPO"
size="${2:-3440x1440}"
mkdir -p .optimize/scratch
run=$(mktemp -d "$REPO/.optimize/scratch/surface-space.XXXXXX")
echo "Results in $run"
run_scene() {
    local scene=$1 labels=$2 cmd=$3 d
    mkdir "$run/$scene"
    d=$(cygpath -am -- "$run/$scene")
    cmd="date 2026-06-21 12:00:00; vclouds 2; photo 0; ${cmd//@D@/$d}; wait 20"
    if ! SE_PERF="$d/results.perf" SE_NO_VSYNC=1 RUST_LOG=warn,spaceengine_rs=info \
        bash .audit/tools/runport.sh "$d/end.png" 10 "$cmd" --size "$size" > "$d/run.log" 2>&1; then
        tail -10 "$d/run.log"
        return 1
    fi
    if grep -E 'command target not found|procedural star not found|unknown command|panicked at|Validation Error| ERROR ' "$d/end.png.log" | tail -8 | grep .; then return 1; fi
    grep -m1 "render_scale: Scene $size on $size" "$d/end.png.log" || return 1
    test -s "$d/end.png" || return 1
    for label in $labels; do test -s "$d/$label.png" || return 1; done
    cut -f1-7 "$d/results.perf"
    awk -F '\t' -v labels="$labels" '
      BEGIN {n=split(labels, names, " ")}
      {if ($1 != names[NR] || $2 !~ /^frames [0-9]+$/ || substr($2,8)+0 < 180 || $4 == "median 16.67") bad=1}
      END {exit (bad || NR != n)}
    ' "$d/results.perf"
}
surface() {
    local c="select Earth; surface 45 90 0.3 -16 0; agl 3; wait 2150; shot @D@/earth.png; wait 50; perf earth; wait 360; perf end"
    c+="; shot @D@/turn.png; wait 50; perf turn; spin 120; wait 600; perf end; spin 0; agl off"
    c+="; surface 40.75 -73.98 0.14 -20 80; wait 950; shot @D@/city.png; wait 50; perf city; fly 0.05; wait 500; perf end; fly 0"
    c+="; select Mars; surface -14.6 175.5 0.3 -20 0; agl 3; wait 1100; shot @D@/mars.png; wait 50; perf mars; spin 120; wait 600; perf end; spin 0; agl off"
    run_scene surface "earth turn city mars" "$c"
}
planet() {
    local c="wait 700; rs RS 8514-3620-1-7-69; wait 900; select RS 8514-3620-1-7-69 1; go 30000; wait 450; date 2026-11-03 20:44:21"
    c+="; surface 47.65 125.78 3 -20 90; wait 1250; shot @D@/approach.png; wait 50; perf approach; fly 0.22; wait 450; perf end; fly 0"
    c+="; surface 47.65 125.78 0.002 -15 90; agl 1.5; wait 1100; shot @D@/ground.png; wait 50; perf ground; wait 320; perf end"
    c+="; shot @D@/pan.png; wait 50; perf pan; spin 120; wait 600; perf end; spin 0"
    run_scene planet "approach ground pan" "$c"
}
nebula() {
    local c="wait 600; select Skylias Stellar Nursery; go 150000000000000; wait 650; shot @D@/skylias.png; wait 50"
    c+="; perf skylias; fly 4e13; wait 700; perf end; fly 0; shot @D@/inside.png; wait 50; perf inside; spin 120; wait 600; perf end; spin 0"
    c+="; select Tarantula Nebula; go 900000000000000; wait 600; shot @D@/tarantula.png; wait 50"
    c+="; perf tarantula; fly 2.5e14; wait 680; perf end; fly 0"
    run_scene nebula "skylias inside tarantula" "$c"
}
hole() {
    # Let stars stream in and the lens refresh its six sky faces before taking a sample.
    local c="wait 650; select Sagittarius A*; go 500000000; wait 1100; shot @D@/disk.png; wait 30; perf disk; orbit 45; wait 220; perf end; orbit 0"
    c+="; go 190000000; wait 100; shot @D@/close.png; wait 30; perf close; fly 70000000; wait 220; perf end; fly 0; shot @D@/near.png"
    c+="; go 105000000; wait 180; shot @D@/crossing.png; wait 35; perf crossing; fly 130000000; wait 344; perf end; fly 0; wait 40; shot @D@/out.png"
    c+="; select Gaia BH1; go 420; wait 240; shot @D@/shadow.png; wait 40; perf shadow; fly 165; wait 240; perf end; fly 0"
    run_scene hole "disk close crossing shadow" "$c"
}
case "${1:-all}" in
    surface|planet|nebula|hole) "$1" ;;
    all) surface; planet; nebula; hole ;;
    *) echo 'Choose surface, planet, nebula, hole or all' >&2; exit 1 ;;
esac
