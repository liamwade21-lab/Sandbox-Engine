#!/usr/bin/env bash
# Matched angles across the shell transition, then an ocean fog bank and real storms.
# From the checkout run bash .optimize/bench/weather.sh. See AGENTS.md for Python setup.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "$REPO/.optimize/scratch/weather.XXXXXX")
d=$(cygpath -am -- "$run")
echo "Weather captures in $d"
cmd="pause; timing frame; levels 3; vclouds 2; photo 0; date 2026-06-21 12:00:00"
cmd+="; select Venus; fov 2.0529; surface 0 130 450000 -90; wait 1600; shot $d/venus_far.png"
cmd+="; fov 3.1623; surface 0 130 290000 -90; wait 220; shot $d/venus_blend.png"
cmd+="; fov 3.9659; surface 0 130 230000 -90; wait 220; shot $d/venus_near.png"
cmd+="; select Earth; fov 2.3140; surface 20 0 420000 -90; wait 1500; shot $d/earth_far.png"
cmd+="; fov 3.9562; surface 20 0 243000 -90; wait 250; shot $d/earth_near.png"
cmd+="; fov 45; switch ShowLightning off; surface -16.6 -29.1 1.4 -23 108; wait 950; shot $d/fog.png"
cmd+="; switch ShowFog off; wait 190; shot $d/clear.png; switch ShowFog on"
cmd+="; surface 68.4 21.6 0.3 -6 15; agl 2; wait 1100; shot $d/snow.png"
cmd+="; switch ShowRain off; wait 180; shot $d/no_snow.png; switch ShowRain on; agl off"
# Set the camera before the date jump. Lightning is anchored to an event, even on a paused pan.
cmd+="; surface 0.3 40.3 0.3 6 148; agl 3; wait 1000; switch ShowLightning on"
cmd+="; date 2026-03-21 12:00:08.595; wait 280; shot $d/bolt.png"
cmd+="; switch ShowLightning off; wait 200; shot $d/no_bolt.png; agl off"
cmd+="; surface 0.3 40.3 0.3 -51 15; agl 1.65; wait 220; shot $d/rain.png"
cmd+="; wait 120; shot $d/paused.png; switch ShowRain off; wait 180; shot $d/dry.png; agl off"
# Look across a field of scattered cumulus at cloud base. Narrow spires
# extended almost to the zenith even in fair weather at this location.
cmd+="; date 2026-03-21 12:00:00; surface -5.62 49.38 0.003 14 0; wait 720; shot $d/sea.png"
cmd+="; surface -5.62 49.38 1.45 6 0; wait 280; shot $d/cumulus.png"
# The global relief midpoint is 6.3 km up on Mars. Fog in low terrain should stay shallow.
cmd+="; photo 2; date 2026-11-04 11:00:00; select Mars; wait 180; surface 0 0 8000 -90; wait 1120; shot $d/mars.png; wait 15"
if ! RUST_LOG=warn,spaceengine_rs=info bash "$REPO/.audit/tools/runport.sh" "$d/end.png" 10 "$cmd" --size 1600x900 > "$run/run.log" 2>&1; then
    tail -20 "$run/run.log"
    exit 1
fi
if grep -E 'ERROR |panicked at|Validation Error' "$run/end.png.log" | tail -10 | grep .; then exit 1; fi
python - "$d" <<'PY'
import sys
from pathlib import Path

import numpy as np
from PIL import Image

root = Path(sys.argv[1])
def frame(name):
    with Image.open(root / (name + ".png")) as im:
        return np.array(im.convert("RGB"), dtype=np.float32)

def detail(rgb):
    a = rgb.mean(axis=2)
    neighbours = (a[2:, 1:-1] + a[:-2, 1:-1] + a[1:-1, 2:] + a[1:-1, :-2]) / 4
    return (a[1:-1, 1:-1] - neighbours).std()

# Broad tolerances for different GPUs, dithering and asynchronous tiles. Avoid the HUD and limb.
checks = {}
v = [frame("venus_" + shot)[190:670, 578:1022] for shot in ("far", "blend", "near")]
checks["Venus stays bright"] = min(x.mean() for x in v) > 140 and np.ptp([x.mean() for x in v]) < 8
checks["No granular holes in Venus"] = max(detail(x) for x in v) < 2
far, near = [frame("earth_" + shot)[136:334, 690:956, 0] for shot in ("far", "near")]
checks["Earth keeps its northern cloud band"] = near.mean() > far.mean() - 12 and near.std() > 12
fog = frame("fog")[200:370, 470:1130]
checks["Fog is visible and smooth"] = detail(fog) < 1 and abs(fog - frame("clear")[200:370, 470:1130]).mean() > 10
ground = (slice(460, 790), slice(400, 1200))
rain = frame("rain")[ground]
checks["Rain hits the surface"] = ((rain - frame("dry")[ground]).mean(axis=2) > 22).sum() > 30
checks["Pausing holds the drops"] = (abs(rain - frame("paused")[ground]) > 15).mean() < 0.001
checks["Snow is visible"] = ((frame("snow")[ground] - frame("no_snow")[ground]).mean(axis=2) > 32).sum() > 10
sky = (slice(285, 550), slice(380, 1240))
bolt = frame("bolt")[sky]
checks["Lightning has a bright channel"] = ((bolt.min(axis=2) > 205) & ((bolt - frame("no_bolt")[sky]).mean(axis=2) > 45)).sum() > 35
# Clouds are nearly neutral against the blue sky. Keep both sky above the
# field and broken cloud at the horizon, so disabling clouds cannot pass.
cumulus = frame("cumulus")[:, 425:1385]
cloud = (cumulus[:, :, 2] - cumulus[:, :, 0] < 22) & (cumulus[:, :, 0] > 115)
checks["Fair weather clouds stay low"] = cloud[55:360].mean() < 0.30 and 0.1 < cloud[440:645].mean() < 0.95
# This strip is below the horizon in daylight, safely above the toolbar.
water = frame("sea")[782:835, 512:1200]
checks["Ocean reflects daylight under clouds"] = water[:, :, 1].mean() > 55 and water[:, :, 2].mean() > water[:, :, 0].mean()
mars = frame("mars")[476:714, 805:1090]
checks["Mars valleys avoid opaque blue fog from orbit"] = mars.mean() > 25 and (mars[:, :, 2] - mars[:, :, 0] > 22).mean() < 0.005
for label, result in checks.items():
    print("PASS" if result else "FAIL", label)
sys.exit(0 if all(checks.values()) else 1)
PY
