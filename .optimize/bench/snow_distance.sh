#!/usr/bin/env bash
# Check a cold world where the rain stays liquid, then a separate snowpack.
# In 1.8.0 the snow disappeared as the camera rose through 1.6 km.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "${SNOW_TEST_ROOT:-$REPO/.optimize/scratch}/snow-distance.XXXXXX")
d=$(cygpath -am -- "$run")
echo "Snow distance check in $d"
cmd="timing frame; pause; levels 3; vclouds 2; date 2026-12-23 05:47:06; wait 800"
cmd+="; rs RS 8514-1792-4-961-139; wait 850; select RS 8514-1792-4-961-139 3; fov 41.957"
capture() {
    cmd+="; agl $1; wait $2; shot $d/$3.png; wait 16"
}
# This is the original distance site. Its rain is from a low freezing
# point solvent, and there is no separate supply of water ice.
cmd+="; surface -47.0095 49.2947 3.56 -66 55"
capture 15 1250 rain15
for h in 180 450 950 1600 3200 6000; do
    capture "$h" 260 "rain$h"
done
cmd+="; agl off; sbx walk -47.0095 49.2947 90; wait 950; sbx where; ocean state"
cmd+="; sbx look 0 -35; resume; wait 390; hero keys w 2.4; wait 185"
cmd+="; sbx look 180 -58; wait 95; shot $d/rainmarks.png; wait 20; sbx fly; pause; wait 25"
# Follow one patch of snow from a distance to a first person walk.
cmd+="; date 2026-12-22 17:04:37; rs RS 8514-928-8-13173822-223; wait 870; select RS 8514-928-8-13173822-223 3; fov 41.957"
cmd+="; surface 67 28 2.64 -12 55; agl 25; wait 1250; shot $d/hills.png; wait 18"
cmd+="; surface 67 28 2.64 -66 55"
for h in 15 180 450 950 1600 3200 6000; do
    capture "$h" 260 "clouds$h"
done
# Clear the cloud and fog passes. The ground material must still be snow.
cmd+="; switch ShowFog off; vclouds 0"
capture 6000 240 clear6000
capture 1400 250 clear1400
capture 20 460 clear20
# Follow the same piece of ground through a fast climb and return. Check
# parents still on screen while the quadtree is catching up, too.
cmd+="; agl off; fly -3.55"
for i in 1 2 3 4; do cmd+="; wait 48; shot $d/up$i.png"; done
cmd+="; fly 3.55"
for i in 1 2 3 4; do cmd+="; wait 48; shot $d/down$i.png"; done
cmd+="; fly 0; vclouds 2; switch ShowFog on; sbx walk 67 28 90; wait 950"
cmd+="; sbx where; ocean state; sbx look 0 -35; resume; wait 390; hero keys w 2.4; wait 185"
cmd+="; sbx look 180 -58; wait 95; shot $d/marks.png; wait 20"
# A mapped world, at lower detail. Use the flat clouds so we can look
# straight through the old circular boundary without fog hiding it.
cmd+="; sbx fly; pause; wait 25; preset Low; date 2026-06-21 12:00:00"
cmd+="; select Earth; fov 55; surface 68.4 21.6 0.3 -22 15"
capture 250 1400 tundra
capture 2250 430 upland
# The same test must reject a solid white coat over every cold body.
cmd+="; agl off; photo 0; fov 45; switch ShowClouds off; surface 53 -1 890 -90 0; wait 820"
cmd+="; shot $d/lowlands.png; wait 18; select Ganymede; surface 10 120 9050 -90 0; wait 1050"
cmd+="; shot $d/ice.png; wait 20"
# Check fresh snowfall over the mapped Earth snowpack.
cmd+="; select Earth; switch ShowClouds on; switch ShowFog on; switch ShowRain on; vclouds 2"
cmd+="; hud off; pointer off; surface 68.4 21.6 0.3 -6 15; agl 2; wait 1050; resume; wait 240"
cmd+="; shot $d/snowfall.png; wait 15"
unset SE_SANDBOX
if ! SE_SNOW_TRACE=1 SE_SANDBOX_SOUNDS=1 SE_WEATHER_AUDIO_TRACE=1 RUST_LOG=warn,spaceengine_rs=info \
    bash "$REPO/.audit/tools/runport.sh" "$d/end.png" 10 "$cmd" --size "${1:-1600x900}" >"$run/run.log" 2>&1; then
    tail -20 "$run/run.log"
    exit 1
fi
python - "$d" <<'PY'
import re
import sys
from pathlib import Path

import numpy as np
from PIL import Image

root = Path(sys.argv[1])
log = (root / "end.png.log").read_text(encoding="utf-8", errors="replace")
assert not re.search(r"ERROR |panicked at|Validation Error|target not found|star not found", log)
rain, flight = log.split("command: rs RS 8514-928-8-13173822-223")
snow, _, earth = flight.split("command: select Earth")
assert "set down on RS 8514-1792-4-961-139 3" in rain
assert "set down on RS 8514-928-8-13173822-223 3" in snow
def chemistry(visit):
    state = re.search(r"ocean: Some.* water ([\d.]+) .* mean_k ([\d.]+) freeze_k ([\d.]+) boil_k ([\d.]+)", visit)
    assert state, "Missing solvent information at the landing"
    return tuple(map(float, state.groups()))

water, mean, freeze, boil = chemistry(rain)
assert water < 0.01 and freeze < mean < boil < 273.15, (water, mean, freeze, boil)
assert re.search(r"snow: sample .*water ice 0\.000 kg/m2, solvent frost true.*powder 0\.000", rain)
assert all(tag not in rain for tag in ("snow: step ", "playing weather/step", "snow: mesh "))
assert chemistry(snow)[0] > 0.95, chemistry(snow)
assert re.search(r"snow: sample .*solvent frost false.*powder 1\.000", snow)
steps, sounds = snow.count("snow: step "), snow.count("playing weather/step")
assert steps == sounds and steps >= 4 and "snow: mesh " in snow, (steps, sounds)
print(f"Snow walk {steps} footprints and {sounds} crunches. Both zero on the wet rock.")
assert all((root / file).is_file() for file in ("marks.png", "snowfall.png"))
for visit, phase, site in [(rain, 0, "cold liquid rain"), (earth, 1, "Earth snowfall")]:
    rates = [float(x) for x in re.findall(rf"held false .*?precip ([\d.]+) snow {phase}\b", visit)]
    assert max(rates, default=0.) > 0.01, f"Expected {site}"
    print(f"{site} peak {max(rates):.3f}")
failed = []
# The atmosphere filters light from the brown rock
# with distance. Check the soil colour as well as the ground query.
rain_light = []
for name, minimum in [("rain15", 40), ("rain180", 38), ("rain450", 36), ("rain950", 30),
                      ("rain1600", 25), ("rain3200", 12), ("rain6000", 5), ("rainmarks", 40)]:
    with Image.open(root / (name + ".png")) as image:
        rgb = np.asarray(image.convert("RGB"), dtype=np.float32)
    h, w = rgb.shape[:2]
    area = rgb[h//5:4*h//5, w//4:3*w//4]
    warmth = np.median(area[:, :, 0] - area[:, :, 2])
    print(f"{name:11s} median red minus blue {warmth:.1f}")
    if warmth < minimum or area.mean(axis=2).std() < 0.8:
        failed.append(name + " missing bare rock")
    if name != "rainmarks":
        rain_light.append(area.mean())
assert max(abs(np.diff(rain_light))) < 23, rain_light

def frame(name):
    with Image.open(root / (name + ".png")) as image:
        rgb = np.asarray(image.convert("RGB"), dtype=np.float32)
    h, w = rgb.shape[:2]
    # Ignore the HUD. For the oblique view look along the horizon, where
    # a thin ring of rock showed up even while the terrain below was white.
    band = slice(h//8, h//4) if name == "hills" else slice(h//5, 4*h//5)
    field = rgb[band, w//4:3*w//4]
    # This star gives the snow a warm cast. Measure the blue to red
    # ratio across the whole field so a band of darker soil fails too.
    ratio = field[:, :, 2] / np.maximum(1.0, field[:, :, 0])
    bright = field.mean()
    bare = (ratio < 0.80).mean()
    print(f"{name:11s} brightness {bright:5.1f}  bare rock {100*bare:5.2f}%  median B/R {np.median(ratio):.3f}")
    if bare > 0.015 or not 120 < bright < 245:
        failed.append(name)
    if name.startswith("clear") and field.mean(axis=2).std() < 0.8:
        failed.append(name + " has no surface detail")
    return bright

frame("hills")
clouds = [frame("clouds" + str(h)) for h in (15, 180, 450, 950, 1600, 3200, 6000)]
clear = [frame("clear" + str(h)) for h in (6000, 1400, 20)]
for direction in ("up", "down"):
    for i in range(1, 5):
        frame(direction + str(i))
for name in ("tundra", "upland"):
    with Image.open(root / (name + ".png")) as image:
        rgb = np.asarray(image.convert("RGB"), dtype=np.float32)
    h, w = rgb.shape[:2]
    # The dark green summer texture used to appear across the middle of
    # this view. Look at the median so lakes and isolated rocks can stay.
    red = np.median(rgb[2*h//5:3*h//5, w//4:3*w//4, 0])
    print(f"{name:11s} median red {red:.1f}")
    if red < 115:
        failed.append(name)
for name in ("lowlands", "ice"):
    with Image.open(root / (name + ".png")) as image:
        rgb = np.asarray(image.convert("RGB"), dtype=np.float32)
    h, w = rgb.shape[:2]
    centre = rgb[3*h//8:5*h//8, 27*w//64:37*w//64]
    tint = (centre[:, :, 0] - centre[:, :, 2]).mean()
    contrast = centre.mean(axis=2).std()
    print(f"{name:11s} red minus blue {tint:5.1f}  contrast {contrast:5.1f}")
    if name == "lowlands" and tint > -38:
        failed.append("snow in temperate lowlands")
    if name == "ice" and (tint < 6 or contrast < 9):
        failed.append("missing surface markings on mapped ice")
assert not failed, failed
assert max(abs(np.diff(clouds))) < 23 and max(abs(np.diff(clear))) < 23, (clouds, clear)
PY
