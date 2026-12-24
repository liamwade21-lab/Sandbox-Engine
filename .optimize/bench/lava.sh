#!/usr/bin/env bash
# Check rendered material first. A red sun, sky or city is not molten rock.
# Each pass checks catalog and generated worlds in separate runs so even
# a cold shader cache has room within runport's 400 second limit.
# The light and vent flights check real colours, crust, bubbles and the clock.
# The boots flight checks the material in first person between visits.
set -euo pipefail
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
# Run a single flight by name when isolating a failure.
wanted=${1:-all}
case $wanted in
    all|mask|worlds|travel|light|vents|boots|impact) ;;
    *) echo "Expected all, mask, worlds, travel, light, vents, boots or impact" >&2; exit 2 ;;
esac
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "$REPO/.optimize/scratch/lava.XXXXXX")
d=$(cygpath -am -- "$run")
echo "Lava captures in $d"
export SE_LAVA_TRACE=1 RUST_LOG=warn,spaceengine_rs=info
export SE_NO_VSYNC=1
checker="$REPO/.optimize/scratch/python/Scripts/python.exe"
[[ -x "$checker" ]] || checker=python
capture() {
    local mode=$scene size=$1 mask=$2
    [[ $wanted == all || $wanted == "$mode" ]] || return 0
    mkdir "$run/$mode" "$run/$mode/profile" "$run/$mode/local"
    export APPDATA="$d/$mode/profile" LOCALAPPDATA="$d/$mode/local"
    if ! SE_LAVA_MASK="$mask" bash "$REPO/.audit/tools/runport.sh" "$d/$mode/end.png" 10 \
            "$cmd" --size "$size" > "$run/$mode/run.log" 2>&1; then
        tail -15 "$run/$mode/run.log"
        exit 1
    fi
    "$checker" -I -B "$REPO/.optimize/bench/lava_check.py" "$d/$mode" "$mode"
}

start="pause; timing frame 60; photo 2; pointer off; hud off; date 2026-12-21 18:05:56; goto Earth 20000; wait 650; fov 45"
open_sky="switch ShowAtmospheres off; switch ShowClouds off"
planet="RS 8514-916-5-1030-108"
moons="RS 8514-916-6-8246-147"
scene=mask
cmd="$start; $open_sky"
orbit() {
    cmd+="; select $2; go 18000; wait 365; surface ${3:-32.7334} ${4:-20.1783} ${5:-4500} -89.99; wait 665"
    cmd+="; shot $d/$scene/$1.png; wait 26"
}
orbit proxima "Proxima b"
orbit outer "TRAPPIST-1 e"
orbit tidal "TRAPPIST-1 d"
# The night side can be black even with the wrong camera. Verify the floor itself.
cmd+="; surface 32.7334 20.1783 4 -89.99; agl 180; wait 845; shot $d/mask/bank.png; wait 27; agl off"
orbit gliese "Gliese 12 b"
orbit titan Titan
orbit io Io 9.89 -106.7 110
orbit hot "Kepler-1415 b" 5 -35
# Two different points on the same world. The original lava colour
# only contributes at the second, even up close.
cmd+="; surface 5 -35 4 -89.99; agl 180; wait 845; shot $d/mask/ridge.png; wait 27; agl off"
cmd+="; surface 32.7334 -20.1783 4 -89.99; agl 180; wait 845; shot $d/mask/melt.png; wait 27; agl off"
orbit kepler "Kepler-444 A d" 5 -35
cmd+="; surface 5 -35 4 -89.99; agl 180; wait 845; shot $d/mask/dry.png; wait 27; agl off"
cmd+="; surface 3.8522 45.9094 4 -89.99; agl 180; wait 845; shot $d/mask/low.png; wait 27; agl off"
capture 1500x840 1

scene=worlds
cmd="$start; $open_sky; rs $planet; wait 1150"
orbit planet "$planet B1" 5 -35
cmd+="; rs $moons; wait 1150"
orbit moon "$moons 2.5" 5 -35
orbit cold "$moons 6.1" 21 30 50
orbit mild "$moons 4.3" 21 30 50
orbit warm "$moons 3.2" 21 30 50
# Follow the real A3 shoreline across a large tide after the hot system.
# The water mask can move across the rock without igniting the sea bed.
cmd+="; date 2026-12-23 15:18:18; select RG 0-6-88941-1144; wait 160"
cmd+="; at 14024212.419918576 -82864883.58926128 25577447.89639545; wait 1410"
cmd+="; select RS 0-6-88941-1144-1826-8-2231489-66 A3; fov 41.25"
cmd+="; surface 16.483 38.784 31.334 -89.89 126; wait 1200; ocean state; shot $d/$scene/bayflood.png; wait 26"
cmd+="; date 2026-12-23 21:18:18; surface 16.483 38.784 31.334 -89.89 126; wait 336"
cmd+="; ocean state; shot $d/$scene/bayebb.png; wait 26"
capture 1500x840 1

# Stay in one process. Check both kinds of hot world and revisit the
# original coast after going to another star and returning to the Sun.
scene=travel
cmd="$start; $open_sky"
orbit earth Earth -4.65 55.46 1200
orbit io Io 9.89 -106.7 110
orbit ice Ganymede 17 32 1200
orbit hot "Kepler-1415 b" 5 -35
# This valley looks red in daylight even when all its rock is solid.
# Compare the same region checked for city emission in city_lights.sh.
cmd+="; select 2MASSW J1338261+414034; wait 230; go 300000000; wait 620"
cmd+="; select 2MASSW J1338261+414034 4.3; fov 54; surface 14.9 -13.8 520 -89.999 0"
cmd+="; wait 1380; shot $d/$scene/redrock.png; wait 35; fov 45"
orbit mars Mars 18.6 -133.8 1200
orbit venus Venus 6 25 1200
orbit luna Moon 25 23 1200
orbit return Earth -4.65 55.46 1200
capture 1500x840 1

scene=light
cmd=$start
land() {
    local label=$1 lat=$2 lon=$3
    cmd+="; surface $lat $lon 0.3 -9; agl 2; wait 1250; shot $d/$scene/$label.png"
    cmd+="; wait 165; shot $d/$scene/${label}_still.png; wait 26"
    cmd+="; resume; wait 165; shot $d/$scene/${label}_later.png; wait 26; pause; agl off; wait 20"
}
cmd+="; select Kepler-444 A d; go 18000; wait 410"
land dry 5 -35
land low 3.8522 45.9094
cmd+="; select Kepler-1415 b; go 18000; wait 410"
land catalog 32.7334 -20.1783
# Both formerly invented vents on this route must stay solid.
cmd+="; $open_sky; select TRAPPIST-1 d; go 18000; wait 410"
land bank 32.7334 20.1783
land tidal -27.828185 167.118829
capture 1280x720 0

scene=vents
cmd="$start; $open_sky; rs $planet; wait 1150; select $planet B1; go 18000; wait 460"
land planet -8.877422 -28.722849
cmd+="; rs $moons; wait 1150; select $moons 2.5; go 18000; wait 460"
land moon 25 -10
capture 1280x720 0

# On foot the movement controller can change which tiles get drawn.
# Return to the same place after crossing a hot planet and a cold one.
scene=boots
cmd="pause; timing frame 60; photo 2; pointer off; hud off; date 2026-12-21 18:05:56; wait 720; $open_sky; sbx fly; wait 30"
stand() {
    cmd+="; select $2; go 18000; wait 355; sbx walk $3 $4 90; wait 1120"
    cmd+="; sbx look 0 -76; wait 36; sbx where; sbx state; wait 8"
    cmd+="; shot $d/$scene/$1.png; wait 25; sbx fly; wait 35"
}
stand earth "Earth" -79 0
stand hot "Kepler-1415 b" 32.7334 -20.1783
stand outer "TRAPPIST-1 e" 32.7334 20.1783
stand bank "TRAPPIST-1 d" 32.7334 20.1783
stand tidal "TRAPPIST-1 d" -27.828185 167.118829
# A nearby lit slope on the same cold planet.
stand margin "TRAPPIST-1 d" -28.12 167.5
cmd+="; rs $moons; wait 1110"
stand cold "$moons 6.1" 21 30
stand mild "$moons 4.3" 21 30
stand return "Earth" -79 0
( export SE_SANDBOX=1; capture 1500x840 1 )

# A cold Moon has no permanent lakes. Only a real collision may expose melt.
scene=impact
cmd="timing frame 60; hud off; pointer off; photo 0; date 2026-12-21 18:05:56; fov 46; select Moon; go 9500; "
cmd+="wait 565; surface 15 10 620 -89.999; wait 930; throw camera; shot $d/$scene/before.png; wait 38; rate 15; "
cmd+="throw rock 40 18 Moon 15 10; wait 360; throw state; shot $d/$scene/contact.png; wait 390; throw state; "
cmd+="shot $d/$scene/dent.png; wait 510; rate 65; wait 990; throw state; pause; wait 70; "
cmd+="surface 15 10 620 -89.999; wait 760; throw camera; shot $d/$scene/wide.png; wait 44; "
cmd+="surface 15 10 135 -89.999; wait 657; shot $d/$scene/core.png; wait 34; rate 1; resume; wait 170; "
cmd+="shot $d/$scene/corelater.png; wait 31; throw reset; wait 190; surface 15 10 620 -89.999; wait 800; "
cmd+="throw state; shot $d/$scene/restored.png; wait 31; "
capture 1280x720 1
