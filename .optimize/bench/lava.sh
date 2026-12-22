#!/usr/bin/env bash
# Visit a dry ridge, a catalog lake and two different generated systems.
# Io's mapped pits and gas giants are covered by flight_visuals.sh.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "$REPO/.optimize/scratch/lava.XXXXXX")
d=$(cygpath -am -- "$run")
echo "Lava captures in $d"
cmd="pause; timing frame; photo 2; date 2026-12-21 18:05:56; goto Earth 20000; wait 660"
visit_lake() {
    local label=$1 name=$2 lat=${3:-5} lon=${4:-35}
    cmd+="; select $name; go 18000; wait 400; surface $lat $lon 4500 -90; wait 680; shot $d/${label}_orbit.png"
    cmd+="; surface $lat $lon 0.3 -9; agl 2; wait 1250; shot $d/$label.png; wait 165; shot $d/${label}_still.png"
    cmd+="; resume; wait 165; shot $d/${label}_later.png; pause; agl off; wait 20"
}
visit_lake dry "Kepler-444 A d"
# The same world also has a low basin. Reuse the existing terrain cache.
cmd+="; surface 3.8522 45.9094 0.3 -8; agl 2; wait 1100; shot $d/low.png"
cmd+="; resume; wait 165; shot $d/low_later.png; pause; agl off; wait 20"
visit_lake catalog "Kepler-1415 b"
cmd+="; rs RS 8514-916-5-1030-108; wait 1150"
visit_lake planet "RS 8514-916-5-1030-108 B1"
# With clouds disabled the lava still needs its own simulation clock.
cmd+="; switch ShowClouds off; rs RS 8514-916-6-8246-147; wait 1150"
visit_lake moon "RS 8514-916-6-8246-147 2.5"
# A world with liquid water and volcanic activity below 900 K. Look
# through the atmosphere to see the actual ground on the night side.
cmd+="; switch ShowAtmospheres off"
visit_lake tidal "TRAPPIST-1 d" 32.7334 20.1783
if ! RUST_LOG=warn,spaceengine_rs=info bash "$REPO/.audit/tools/runport.sh" "$d/end.png" 10 "$cmd" --size 1280x720 > "$run/run.log" 2>&1; then
    tail -20 "$run/run.log"
    exit 1
fi
if grep -Ei 'ERROR |panicked at|Validation Error|unknown command|object not found' "$run/end.png.log" | tail -10 | grep .; then exit 1; fi
python - "$d" <<'PY'
import sys
from pathlib import Path
import numpy as np
from PIL import Image

folder = Path(sys.argv[1])
def read(name, rect=(344, 346, 1050, 619)):
    with Image.open(folder / (name + ".png")) as im:
        assert im.size == (1280, 720)
        return np.asarray(im.crop(rect).convert("RGB"), dtype=np.float32)

checks = {}
for name in ("dry", "catalog", "planet", "moon", "tidal"):
    first, still, later = (read(name + s) for s in ("", "_still", "_later"))
    red, green, blue = first.transpose(2, 0, 1)
    molten = (red > 180) & (red - blue > 75)
    stopped = abs(first - still).mean()
    moving = abs(still - later).mean()
    checks[name + " holds still on pause"] = stopped < 2.5
    if name == "dry":
        checks["High ground stays dry"] = molten.mean() < .01 and moving < 1.5 and red.std() > 3
        low = read("low")
        checks["A low basin on the same planet is hot"] = (low[:, :, 0] - low[:, :, 2]).mean() > 60 and low[:, :, 0].std() > 25
        checks["The low basin moves"] = abs(low - read("low_later")).mean() > 4
        orbit = read("dry_orbit", (392, 140, 908, 562))
        contrast = orbit[:, :, 0] - orbit[:, :, 2]
        checks["Both glowing basins and cold terrain from orbit"] = (contrast > 65).mean() > .04 and (contrast < 35).mean() > .12
    else:
        checks[name + " has molten seams and crust"] = molten.mean() > .045 and red.std() > 28 and (red < 110).mean() > .025
        checks[name + " moves on resume"] = moving > 4 and moving > 3 * stopped
for name, ok in checks.items():
    print("PASS" if ok else "FAIL", name)
sys.exit(0 if all(checks.values()) else 1)
PY
