#!/usr/bin/env bash
# Throw's cost at the user's settings (3440x1440, Ultra clouds `vclouds 2`, uncapped): one run a scene, `perf` segments
# (SE_PERF, perf.rs), fixed frames (`timing frame`) so a scene repeats.
# Usage: PORT_BIN=EXE bash .optimize/bench/throw_scenes.sh OUTDIR [SCENE...]
#   scenes: idle moon peak ground novas four rounds firstrt (default: all). Writes OUTDIR/SCENE.perf, .png, .png.log.
#   firstrt runs in real time (no `timing frame`): rt_first's max is the first throw's real frame.
# Segments: idle_orbit / idle_ground (no collision), first (the throw's frames), onway (a Moon-sized rock falling),
# impact (the frames round contact), p0..p14 (the same, ten frames each), after_far / after_in (an hour after, from 20,000 km and inside the gas),
# g_onway / g_impact / g_after (a 100 km rock seen from the ground 2,000 km away), nova (two Suns, inside the shells),
# four (four collisions at once), round1..round5 (each after a throw and a reset: the GPU object counts).
source "$(dirname -- "$0")/../../.audit/tools/project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1
shift
SCENES="${*:-idle moon peak ground novas four rounds firstrt}"
mkdir -p "$OUT"
W="$OUT"
BASE="timing frame; date 2026-03-21 12:00:00; vclouds 2"
cmds() {
  case "$1" in
    idle) echo "$BASE; select Earth; surface 15 10 20000 -90; wait 900; perf idle_orbit; wait 600; perf end;
      surface 23 10 0 0 90; agl 2; wait 2000; perf idle_ground; wait 600; perf end; shot $W/idle_ground.png" ;;
    moon) echo "$BASE; select Earth; surface 15 10 20000 -90; wait 900; rate 300; perf first; throw rock 3475 10 Earth 15 10;
      wait 3; perf onway; wait 190; perf impact; wait 150; shot $W/moon_impact.png; perf end; wait 600; rate 30;
      perf after_far; wait 600; perf end; shot $W/moon_far.png; surface 15 10 3000 -90; wait 300; perf after_in; wait 600;
      perf end; shot $W/moon_in.png; throw state" ;;
    firstrt) echo "date 2026-03-21 12:00:00; vclouds 2; select Earth; surface 15 10 20000 -90; wait 900; perf rt_pre; wait 300;
      perf rt_first; throw rock 3475 10 Earth 15 10; wait 30; perf end; throw state" ;;
    peak) p="$BASE; select Earth; surface 15 10 20000 -90; wait 900; rate 300; throw rock 3475 10 Earth 15 10; wait 193"
      for i in $(seq 0 14); do p="$p; perf p$i; wait 10"; done
      echo "$p; perf end" ;;
    ground) echo "$BASE; select Earth; surface 15 28 0 5 270; agl 2; wait 2000; surface 15 10 1500 -90; wait 2;
      throw rock 100 10 Earth 15 10; wait 2; surface 15 28 0 5 270; agl 2; rate 10; wait 60; perf g_onway; wait 300;
      perf end; throw state; wait 400; perf g_impact; wait 300; perf end; shot $W/ground_impact.png; wait 300;
      perf g_after; wait 600; perf end; shot $W/ground_after.png; throw state" ;;
    novas) echo "$BASE; select Sun; surface 0 0 45000000 -90; wait 300; rate 1000;
      throw place star 1 2.1e9 0 0 -1e6 0 0 Sun; wait 150; perf nova; wait 400; perf end; shot $W/nova.png; throw effects" ;;
    four) echo "$BASE; select Earth; surface 15 10 20000 -90; wait 900; rate 300;
      throw place rock 3475 -13343042 0 0 7807.3 0 0 Earth; throw place rock 1000 -3237000 0 0 3000 0 0 Moon;
      throw place rock 1000 -8390000 0 0 6000 0 0 Mars; throw place rock 1000 -11052000 0 0 8000 0 0 Venus;
      wait 400; perf four; wait 600; perf end; shot $W/four.png; throw state" ;;
    rounds) r="$BASE; select Earth; surface 15 10 20000 -90; wait 900; rate 300; perf round0; wait 120; perf end"
      for i in 1 2 3 4 5; do
        r="$r; throw place rock 3475 -13343042 0 0 7807.3 0 0 Earth; wait 500; throw reset; wait 120; perf round$i; wait 120; perf end"
      done
      echo "$r" ;;
  esac
}
for s in $SCENES; do
  rm -f "$OUT/$s.perf"
  SE_PERF="$OUT/$s.perf" SE_NO_VSYNC=1 bash "$REPO/.audit/tools/runport.sh" "$OUT/$s.png" 5 "$(cmds "$s" | tr '\n' ' ')" --size 3440x1440 > /dev/null
  echo "== $s"
  cut -f1-6 "$OUT/$s.perf" 2>/dev/null
  grep -iE "panic| ERROR " "$OUT/$s.png.log" | grep -v wgpu_hal | head -3
done
