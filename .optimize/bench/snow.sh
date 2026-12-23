#!/usr/bin/env bash
# A first person trail, a jump, two airless surfaces, a cold generated world
# and a dry control. One game, a new folder, no player settings or saves.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "${SNOW_TEST_ROOT:-$REPO/.optimize/scratch}/snow.XXXXXX")
d=$(cygpath -am -- "$run")
echo "Snow check in $d"
cmd="timing frame; pause; levels 3; vclouds 2; date 2026-12-22 12:00:00"
cmd+="; select Earth; sbx walk -79 0 90; wait 1550; sbx where; sbx look 0 -46"
cmd+="; hero keys w 3.2; wait 220; hero keys ctrl+w 5.9; wait 395; sbx look 180 -51; wait 60"
cmd+="; shot $d/trail.png; wait 16; hero keys space 0.19; wait 128; sbx look 180 -81; wait 46"
cmd+="; shot $d/boots.png; sbx state; wait 14"
walk() {
    cmd+="; select $1; sbx walk $2 $3 90; wait 1040; sbx where; sbx look 0 -30; wait 20"
    cmd+="; hero keys w 2.4; wait 175; sbx look 180 -55; wait 55; shot $d/$4.png; wait 14"
}
walk Mars 83 0 polar
walk Mars 0 30 rock
walk Enceladus 34 -29 moon
walk Moon 0 60 dust
# Returning to the start without moving must restore the same trail from
# body coordinates, even after its terrain and collision tiles went away.
cmd+="; sbx fly; wait 25; select Earth; sbx walk -79 0 90; wait 1230; sbx where"
cmd+="; sbx look 0 -29; wait 60; shot $d/return.png; wait 20"
# At the centre of the collision grid these directions put the two
# boots directly on grid lines. Check takeoff and landing on both axes.
cmd+="; sbx look 90 -65; wait 12; hero keys space 0.14; wait 85"
cmd+="; sbx look 0 -65; wait 12; hero keys space 0.14; wait 85; shot $d/jumps.png; wait 16; sbx look 0 -20; wait 12"
# Sprint across the shallow seams on this route. Each footfall gets one
# impression. A spurious takeoff and landing on a seam leaves a pair.
cmd+="; hero keys w+shift 13; wait 825; sbx where; sbx look 180 -35; wait 48; shot $d/sprint.png; wait 15"
cmd+="; sbx fly; wait 15; date 2026-12-22 17:04:37; rs RS 8514-928-8-5794237-19; wait 870"
walk "RS 8514-928-8-5794237-19 1" 67 28 generated
if ! SE_SANDBOX=1 SE_SANDBOX_SOUNDS=1 SE_SNOW_TRACE=1 RUST_LOG=warn,spaceengine_rs=info \
    bash "$REPO/.audit/tools/runport.sh" "$d/end.png" 8 "$cmd" --size "${1:-1600x900}" >"$run/run.log" 2>&1; then
    tail -20 "$run/run.log"
    exit 1
fi
python - "$d" <<'PY'
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
log = (root / "end.png.log").read_text(encoding="utf-8", errors="replace")
assert not re.search(r"ERROR |panicked at|Validation Error|no sound for weather/step", log)
rows = log.split("command: sbx walk ")[1:]
assert len(rows) == 7
home, run = rows[5].split("command: hero keys w+shift 13")
rest, jumps = home.split("command: sbx look 90 -65")
rows[5:6] = [rest, jumps, run]
for label, row in zip(("trail", "polar", "rock", "moon", "dust", "return", "jumps", "sprint", "generated"), rows):
    assert (root / f"{label}.png").stat().st_size > 1024
    steps = re.findall(r"snow: step \d+ (left|right) force ([\d.]+)", row)
    meshes = [int(n) for n in re.findall(r"snow: mesh .*?vertices (\d+)", row)]
    sounds = re.findall(r"playing weather/step(\d)\.ogg", row)
    print(f"{label}: {len(steps)} impressions, {len(sounds)} crunches, largest patch {max(meshes, default=0)} vertices")
    if label in ("rock", "dust"):
        assert not (steps or sounds or meshes)
        continue
    if label == "return":
        assert meshes and not (steps or sounds)
        continue
    assert len(steps) >= 4 and 0 < max(meshes) < 110000
    if label == "jumps":
        assert len(sounds) == 4 and len(steps) == 8
        assert all(a[0] != b[0] for a, b in zip(steps[::2], steps[1::2]))
        continue
    assert len(steps) == len(sounds) + (2 if label == "trail" else 0)
    if label == "trail":
        walk = steps[:-4]
        assert all(a[0] != b[0] for a, b in zip(walk, walk[1:]))
        assert len(set(sounds[:8])) == 8
        assert min(float(f) for _, f in walk) < 0.8
        assert (root / "boots.png").stat().st_size > 1024
    if label == "sprint":
        assert len(steps) >= 45 and all(a[0] != b[0] for a, b in zip(steps, steps[1:]))
        assert float(re.search(r"on Earth at [-.\d]+ ([-.\d]+),", row)[1]) > 0.0044
    if label == "moon":
        z = float(re.search(r"([-.\d]+) m over the terrain's", row)[1])
        assert abs(z) < 0.05, z
PY
