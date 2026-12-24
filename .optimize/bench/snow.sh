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
cmd+="; sbx fly; wait 25; select Earth; sbx walk -79 0 90"
# An end point check missed changes tens of metres high while tiles
# on opposite sides of longitude zero were arriving independently.
for frames in 50 25 25 25 25 50 60 90 150 730; do
    if (( frames <= 90 )); then
        # One command per frame. The ocean listener reports the camera
        # after terrain selection, later than the movement checks.
        for ((i=0; i<frames; i++)); do cmd+="; ocean state"; done
    else
        cmd+="; wait $frames"
    fi
    cmd+="; sbx where"
done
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
for visit in rows:
    arrival, check, _ = visit.partition("command: sbx look ")
    assert check and "command: sbx where" in arrival, "Missing settled contact"
    assert "snow: step " not in arrival and "playing weather/step" not in arrival, (
        "Uncommanded landing during terrain streaming", visit.splitlines()[0])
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
        assert "under the ground field:" not in row, "Player spawned inside the ground"
        contacts = re.findall(r"snow: hull grounded (\w+) gap ([-.\d]+) m, support above centre [-.\d]+ m, terrain error ([-.\d]+) m", row)
        assert len(contacts) == 10, contacts
        assert all(grounded == "true" for grounded, _, _ in contacts), contacts
        gap = max(abs(float(g)) for _, g, _ in contacts)
        error = max(abs(float(e)) for _, _, e in contacts)
        print(f"return: maximum hull gap {gap:.4f} m, maximum terrain error {error:.4f} m")
        assert gap < 0.01 and error < 0.05, contacts
        # At this dry site, eye is height above the tide. Subtract the
        # displayed bed to get standing eye height above the ground.
        settled = row.partition("sandbox: set down on Earth")[2]
        frames = re.findall(r"ocean: .*?lat ([-.\d]+) lon .*? tide ([-.\d]+).*? bed ([-.\d]+).*? eye ([-.\d]+)", settled)
        eyes = [float(eye) + float(tide) - float(bed)
                for lat, tide, bed, eye in frames if abs(float(lat) + 79) < 0.001]
        assert len(eyes) >= 260, f"Only {len(eyes)} camera samples after the return"
        print(f"return: {len(eyes)} camera samples, eye height {min(eyes):.3f} to {max(eyes):.3f} m")
        assert min(eyes) > 1.12 and max(eyes) < 1.40, (min(eyes), max(eyes))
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
        # The uphill edge of the hull supports the player on this slope.
        # Check the contact there and compare the two surfaces at the centre.
        contact = re.search(r"snow: hull grounded true gap ([-.\d]+) m, support above centre ([-.\d]+) m, terrain error ([-.\d]+) m", row)
        assert contact, "Expected a grounded player on the Enceladus slope"
        gap, support, error = map(float, contact.groups())
        field, ground = map(float, re.search(r"([-.\d]+) m over the field's ground, ([-.\d]+) m over the terrain's", row).groups())
        print(f"moon: gap {gap:.4f} m, terrain error {error:.4f} m, uphill support {support:.4f} m")
        assert abs(gap) < 0.005 and abs(error) < 0.015, (gap, error)
        assert abs(field - ground) < 0.05 and abs(field - support) < 0.01, (field, ground, support)
PY
