#!/usr/bin/env bash
# What the hero's effects cost at the user's size (3440x1440, Ultra clouds): bash .optimize/bench/hero_air_cost.sh NAME
# On foot, flying under the barrier and past it, in his plasma, then a ground punch, a charged punch and a clap from close by, their dust
# and rock in the air. A row a scene: all the GPU's passes together (ms; the frame clock is the run's own, so not the frame's time), the CPU's, then every pass of his on the GPU.
# An older exe needs its own shaders: put it in a folder of its own under .optimize/scratch with `assets/shaders` beside it.
source "$(dirname -- "$0")/../../.audit/tools/project.sh" || exit 1
cd "$REPO" || exit 1
S=.optimize/scratch/run/s7; mkdir -p "$S"; N="$1"; rm -f "$S/$N.perf"
C="pause; timing frame; vclouds 2; levels 3; date 2026-06-21 20:00:00; select Earth; surface 38.5 -98.5 0.3 -6; agl 60; wait 900; agl off; mods on viltrumite; wait 260"
C+="; perf hover; wait 150; perf x; hero cruise 300 120; wait 90; perf m09; wait 150; perf x; hero cruise 420 120; perf boom; wait 90; perf m13; wait 150; perf x; hero cruise 420 8; wait 60; perf low; wait 150; perf x"
C+="; hero cruise off; hero keys s 2; wait 200; hero keys x 0.1; wait 300; hero state; perf stand; wait 150; perf x"
C+="; hero dist 9; hero aim 0 -48; wait 3; hero keys lmb 0.05; wait 20; hero aim 40 -10; perf smash; wait 90; perf x; wait 200; hero aim 0 -8; hero keys rmb 2.6; wait 192; perf clap; wait 90; perf x; wait 200; hero aim 60 -8; hero keys lmb 2.3; wait 165; perf charged; wait 90; perf after; wait 150; perf x; hero aim 0 10; hero keys space 0.05; wait 60; hero cruise 900 3500; wait 420; hero cruise 4900 3500; wait 60; perf plasma; wait 120; perf x"
env SE_PERF="$S/$N.perf" SE_NO_VSYNC=1 PORT_BIN="${PORT_BIN:-$BENCH_BIN}" bash .audit/tools/runport.sh "$S/$N.png" 5 "$C" --size 3440x1440 > /dev/null 2>&1
grep -E "ERROR|panicked" "$S/$N.png.log" | cut -c1-200 | head -3
python -I - "$S/$N.perf" <<'PY'
import sys
for l in open(sys.argv[1]):
    f = l.rstrip().split('\t'); d = {}
    for x in f[7:]:
        k, _, v = x.rpartition(' ')
        d[k] = v
    if f[0] == 'x': continue
    his = {k.split('/')[0]: d[k] for k in d if ('hero' in k or 'fx_' in k) and 'gpu' in k}
    gpu = sum(float(v) for k, v in d.items() if k.endswith('elapsed_gpu'))
    print(f[0].ljust(8), f'gpu passes {gpu:5.2f} ms  cpu_main {d.get("cpu_main")} cpu_render {d.get("cpu_render")} | opaque', d.get('main_opaque_pass_3d/elapsed_gpu'), '|', his)
PY
