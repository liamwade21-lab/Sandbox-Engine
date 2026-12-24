#!/usr/bin/env bash
# Two reported views, plus a fixed camera above New York as the sun sets.
# PORT_BIN may point to an extracted package or the previous release.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "$REPO/.optimize/scratch/cities.XXXXXX")
d=$(cygpath -am -- "$run")
echo "City captures in $d"
printf 'Set EnableSelfEmission 0\n' > "$run/off.se"
printf 'Set EnableSelfEmission 1\nSet SelfEmissionBright 1\n' > "$run/on.se"

# Look almost straight down so heading stays stable at all dates.
cmd="pause; timing frame; preset High; vclouds 2; photo 0; date 2026-12-22 17:03:38; select Earth; wait 380"
cmd+="; fov 45; surface 8.8173 126.1246 51614 -89.999 50; wait 2250; shot $d/earth.png"
cmd+="; switch EnablePlanetShine off; wait 150; shot $d/nomoon.png"
cmd+="; switch EnablePlanetShine on; switch ShowClouds off; fov 28"
# Subtract an identical frame without self emission to isolate cities from the sun and sky.
paired_shot() {
    cmd+="; shot $d/$1.png; script $d/off.se; wait 65; shot $d/$1off.png; script $d/on.se; wait 12"
}
nyc() {
    cmd+="; date 2026-12-22 $1:00; surface 40.75 -73.98 4500 -89.999 0; wait $3"
    paired_shot "$2"
}
nyc 17:00 noon 950
nyc 21:20 first 140
nyc 21:40 second 140
nyc 22:00 third 140
nyc 22:20 fourth 140
nyc 23:20 dark 140

# The same level 4 civilization with and without an atmosphere. This also
# covers the airless lighting path, where direct irradiance drops to zero at sunset.
cmd+="; switch ShowClouds on; fov 45; date 2026-12-22 17:04:37; rs RS 8514-928-8-5794237-19; wait 820"
cmd+="; select RS 8514-928-8-5794237-19 1; surface -42.0215 -105.9159 8905.128 -89.999 180; wait 1350"
paired_shot alien
cmd+="; switch ShowClouds off; switch ShowAtmospheres off; wait 100"
paired_shot bare

# A colony of the same civilization has dark ring shadows across the day side.
# Check both faces so a disabled colony would fail the night test.
cmd+="; select RS 8514-928-8-5794237-19 3; surface 0 0 12000 -89.999 0; wait 855"
paired_shot rings
cmd+="; surface 0 -180 12000 -89.999 0; wait 580"
paired_shot colony

# A level 3 civilization on a moon where extra lava used to erase towns.
cmd+="; date 2026-12-22 17:03:38; select 2MASSW J1338261+414034; wait 230; go 300000000; wait 620"
cmd+="; select 2MASSW J1338261+414034 4.3; fov 54"
cmd+="; surface 14.9 -13.8 520 -89.999 0; wait 1450; shot $d/upper.png"
cmd+="; surface -14.7 -4.9 510 -89.999 0; wait 950; shot $d/lower.png"
# The original two regions and the former inlet are ordinary lowlands.
cmd+="; surface 14.89 -15.91 11 -89.999 0; wait 1150; shot $d/valley.png"
# Also revisit both centres and an edge of the former artificial lakes.
cmd+="; surface 24.047685 -9.425966 71.788 -89.999 0; wait 950; shot $d/west.png"
cmd+="; surface 7.810454 8.893851 64.539 -89.999 0; wait 950; shot $d/east.png"
cmd+="; surface 24.047685 -9.80 11 -89.999 0; wait 1150; shot $d/inlet.png"
cmd+="; surface 17.17 -14.22 5 -29 105; agl 1150; wait 1700"
paired_shot towers
cmd+="; agl off; wait 25"
if ! RUST_LOG=warn,spaceengine_rs=info bash "$REPO/.audit/tools/runport.sh" "$d/end.png" 10 "$cmd" --size 1600x900 > "$run/run.log" 2>&1; then
    tail -20 "$run/run.log"
    exit 1
fi
if grep -Ei 'ERROR |panicked at|Validation Error|unknown command|not found|failed to load script' "$run/end.png.log" | tail -10 | grep .; then exit 1; fi
grep -Fq 'RS 8514-928-8-5794237-19 1: a level 4 civilization' "$run/end.png.log"
grep -Fq '2MASSW J1338261+414034 4.3: a level 3 civilization' "$run/end.png.log"
python - "$d" <<'PY'
import sys
from pathlib import Path
import numpy as np
from PIL import Image

folder = Path(sys.argv[1])
def view(name):
    with Image.open(folder / (name + ".png")) as im:
        assert im.size == (1600, 900), (name, im.size)
        return np.asarray(im.crop((470, 120, 1130, 780)).convert("RGB"), dtype=np.float32)

def delta(name):
    return view(name) - view(name + "off")

# Count the warm city pixels on the dark side, well inside the atmospheric rim.
yy, xx = np.mgrid[-330:330, -330:330]
counts = []
for name in ("earth", "nomoon"):
    r, g, b = view(name).transpose(2, 0, 1)
    lights = (xx**2 + yy**2 < 104**2) & (r - b > 30) & (r - g > 8) & (g > 14)
    counts.append(int(lights.sum()))
print("Earth, warm pixels with and without planet shine", counts)
assert min(counts) > 150 and min(counts) > max(counts) * 0.65, "moonlight suppressed Earth's lights"

hours = ("noon", "first", "second", "third", "fourth", "dark")
ny = np.array([delta(n)[275:385, 275:385, 0].mean() for n in hours])
print("New York, additional red through sunset", ny.round(2))
assert abs(ny[0]) < 1 and ny[-1] > 40 and np.all(np.diff(ny[1:]) > 2)
assert np.diff(ny).max() < 0.48 * ny[-1], "lights switched in a single step"

# Average along the tilt of the day/night boundary in this view. The old
# radiance threshold put almost the entire change in one or two 5 px bins.
offset = xx[180:480, 185:475] + 0.115 * yy[180:480, 185:475]
for name in ("alien", "bare"):
    emit = delta(name).max(axis=2)
    assert emit[220:440, 145:215].mean() < 6, "bright cities in daylight"
    assert emit[220:440, 445:515].mean() > 38, "unlit cities at night"
    band = emit[180:480, 185:475]
    profile = np.array([band[(offset >= x) & (offset < x + 5)].mean() for x in range(-105, 15, 5)])
    print(name, "twilight", profile.round(1))
    assert np.diff(profile).max() < 19 and ((profile > 6) & (profile < 40)).sum() >= 4, "hard boundary"

# The stripe remains in the ground lighting, but not the city emission.
light = view("ringsoff").mean(axis=(1, 2))
stripe = delta("rings").max(axis=2).mean(axis=1)
print("Colony, brightest row of daytime emission and average at night", stripe.max(), delta("colony").mean())
assert light[430:480].mean() < light[380:405].mean() * 0.7, "missing ring shadow"
assert stripe.max() < 5 and delta("colony").mean() > 25, "daylight stripe or missing colony"

# These sites used to get extensive lava solely from an activity score.
for name in ("upper", "lower", "valley"):
    r, g, b = view(name).transpose(2, 0, 1)
    red = (r > 75) & (r - g > 50) & (r - b > 57)
    print(name, "former lowland lava", red.sum())
    assert red.mean() < 0.001, "lowland reflooded"
    if name != "valley":
        assert (b > 65).sum() > 12000, "ordinary town lost"

# The original terrain has no lava at these three sites. Check that
# normal settlements return and that a red lake has not replaced them.
for name in ("west", "east", "inlet"):
    r, g, b = view(name).transpose(2, 0, 1)
    lava = (r > 75) & (r - g > 50) & (r - b > 57)
    towns = (g > 45) & (b > 45) & (r - g < 21)
    print(name, "false lava and town pixels", lava.sum(), towns.sum())
    assert lava.mean() < 0.001, "extra animated lake at " + name
    if name != "inlet":
        assert towns.sum() > 12000, "missing settlements at " + name

blue = view("towers")[:, :, 2]
detail = np.abs(np.diff(blue, axis=1)).mean()
print("Inland building detail", round(float(detail), 2))
assert detail > 2.0 and delta("towers").mean() > 12, "missing inland buildings"
assert view("towersoff").mean() < 12, "building lights ignored the emission switch"
print("PASS Earth, twilight, ringed colonies, airless cities and restored settlements")
PY
