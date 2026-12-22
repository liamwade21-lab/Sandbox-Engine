#!/usr/bin/env bash
# Fast giant descent, the same cloud field from orbit, and Io's active lava lake.
# Run from the checkout. PORT_BIN selects a local test build (default release).
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "$REPO/.optimize/scratch/flight.XXXXXX")
d=$(cygpath -am -- "$run")
echo "Flight captures in $d"
cmd="pause; timing frame; vclouds 2; photo 0; date 2026-12-21 18:05:33; select Jupiter; wait 240"
# Jump from beyond the map prefetch distance in one frame. A paused clock
# must not stop the new camera position, the map load or the sky occlusion.
cmd+="; surface -26 55 15000 0; look Sun; select Jupiter; wait 850; shot $d/outside.png"
cmd+="; surface -26 55 -100 0; look Sun; select Jupiter; wait 1; shot $d/inside.png"
cmd+="; wait 510; shot $d/deep.png"
cmd+="; surface -26 55 12 0; look Sun; select Jupiter; wait 200; shot $d/belt.png"
cmd+="; surface -26 55 95 0; look Sun; select Jupiter; wait 200; shot $d/back.png"
cmd+="; date 2026-12-21 18:01:00; select Earth; wait 200; fov 52; surface -21 -11 130 -90; wait 1400"
for alt in 415 315 250 200 150 125 105 85 65 45; do
    cmd+="; surface -21 -11 $alt -90; wait 120; shot $d/v$alt.png"
done
cmd+="; fov 45; vclouds 1; surface -21 -11 150 -45 270; wait 350; shot $d/oblique.png"
cmd+="; photo 2; date 2026-12-21 18:05:56; select Io; wait 170; surface 9.89 -106.7 110 -90; wait 1120"
cmd+="; surface 9.89 -106.7 22 -90; wait 500; shot $d/pit.png"
cmd+="; surface 9.89 -106.7 0.3 -6; agl 2; wait 1500; shot $d/pool.png; wait 180; shot $d/paused.png"
cmd+="; resume; wait 90; shot $d/moving.png; wait 180; shot $d/ejecta.png; pause; agl off; wait 15"
if ! RUST_LOG=warn,spaceengine_rs=info bash "$REPO/.audit/tools/runport.sh" "$d/end.png" 10 "$cmd" --size 1600x900 > "$run/run.log" 2>&1; then
    tail -20 "$run/run.log"
    exit 1
fi
if grep -E 'ERROR |panicked at|Validation Error|unknown command' "$run/end.png.log" | tail -10 | grep .; then exit 1; fi
python - "$d" <<'PY'
import sys
from pathlib import Path
import numpy as np
from PIL import Image

folder = Path(sys.argv[1])
def view(name, rect):
    with Image.open(folder / (name + ".png")) as im:
        return np.asarray(im.crop(rect).convert("RGB"), dtype=np.float32)

def centre(name):
    return view(name, (780, 430, 820, 470))

checks = {}
checks["The Sun is visible outside and on return"] = min(centre(s).max() for s in ("outside", "back")) > 235
checks["No solar disc, corona or tile skirts during loading"] = view("inside", (400, 130, 1200, 770)).max() < 90
checks["Deep clouds block direct sunlight"] = centre("deep").max() < 80
belt = centre("belt")
checks["The sunlit belt has a diffuse glow"] = belt.mean() > 55 and belt.max() < 226 and belt.std(axis=(0,1)).max() < 9

# The same patch (roughly 40 km square) should resolve without suddenly
# converting from a uniform bright sheet to a nearly clear patch of ocean.
clouds = {}
for h in (415,315,250,200,150,125,105,85,65,45):
    r = int(min(360, 18000 / h))
    clouds[h] = view(f"v{h}", (800-r, 450-r, 800+r, 450+r))[:,:,0]
checks["Stable area brightness on approach"] = max(abs(np.diff([c.mean() for c in clouds.values()]))) < 15
checks["Cloud structure is already visible at altitude"] = clouds[250].std() > 15 and clouds[125].std() > 25
checks["High resolves individual clouds on a slant"] = view("oblique", (620, 525, 1210, 750))[:,:,0].std() > 18

rect = (360, 80, 1330, 770)
pool, paused, moving, ejecta = [view(s, rect) for s in ("pool", "paused", "moving", "ejecta")]
lake = pool[340:,:,0]
checks["Hot surface with dark crust"] = (lake < 75).mean() > 0.035 and (lake > 205).mean() > 0.04 and (pool[:,:,0] - pool[:,:,2]).mean() > 40
checks["Pause holds the lake"] = abs(pool - paused).mean() < 2
checks["The lava flows with simulation time"] = abs(moving - paused).mean() > 4
hot = lambda im: (im[:210,:,0] > 220) & (im[:210,:,1] > 105)
checks["Glowing drops move above the lake"] = np.count_nonzero((hot(pool) ^ hot(ejecta)) & (abs(pool[:210,:,0] - ejecta[:210,:,0]) > 90)) > 45
for name, ok in checks.items():
    print("PASS" if ok else "FAIL", name)
sys.exit(0 if all(checks.values()) else 1)
PY
