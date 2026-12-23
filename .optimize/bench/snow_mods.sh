#!/usr/bin/env bash
# Use the game's capture path and real physics. Each run has its own output
# directory. No player settings or saves are read or changed.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "${SNOW_TEST_ROOT:-$REPO/.optimize/scratch}/snow-mods.XXXXXX")
root=$(cygpath -am -- "$run")
size=${1:-1600x900}
echo "Snow contact tests in $root"
export SE_SANDBOX=1 SE_SANDBOX_SOUNDS=1 SE_SNOW_TRACE=1 RUST_LOG=warn,spaceengine_rs=info
capture() {
    if ! bash "$REPO/.audit/tools/runport.sh" "$root/$1.png" 10 "$cmd" --size "$size" >"$root/$1.log" 2>&1; then
        tail -15 "$root/$1.log"
        exit 1
    fi
}
home="timing frame; pause; levels 3; vclouds 2; date 2026-12-22 12:00:00; select Earth; sbx walk -79 0 90; wait 1530; sbx where"
# Compare models against their marks, then walk, jump and strike the same snow.
cmd="$home; sbx look 0 -32; wait 35"
model() {
    cmd+="; sbx spawn $1; wait 165; sbx props; shot $root/$2.png; wait 18; sbx clear; wait 65; shot $root/${2}mark.png; wait 15"
}
if [[ -f "$REPO/crates/se_engine/assets/gmod/models-1.pak" && ${SE_GMOD:-1} != 0 ]]; then
    model wood_crate001a crate
    cmd+="; sbx look 49 -35; wait 15"
    model oildrum001 drum
    cmd+="; sbx look -55 -34; wait 15"
    model furniturechair001a chair
    # Let the physics gun hold a crate still until the solver sleeps.
    # Releasing it must wake it, leave a second pad and play a crunch.
    cmd+="; sbx look 0 -32; sbx weapon 3; wait 125; sbx spawn wood_crate001a; wait 150; sbx look 0 -24; wait 25"
    cmd+="; hero keys lmb 2.5; wait 35; sbx look 8 -11; wait 105; sbx props; shot $root/held.png; wait 52"
    cmd+="; sbx look 8 -28; wait 90; sbx props; shot $root/released.png; wait 24; sbx clear; wait 56"
else
    export SE_GMOD=0
    model placeholder/crate crate
    cmd+="; sbx look 49 -35; wait 15"
    model placeholder/barrel drum
fi
cmd+="; sbx weapon 1; wait 105; sbx look -143 -67; wait 16; hero keys lmb 0.1; wait 8; shot $root/strike.png; wait 70"
cmd+="; sbx weapon 4; wait 95; sbx look 145 -52; wait 15; hero keys lmb 0.1; wait 53"
cmd+="; sbx look 135 -5; wait 25; mods on viltrumite; wait 750; hero keys x 0.1; wait 240; hero aim 0 -27; hero dist 4; wait 35"
cmd+="; hero keys w 3.8; wait 290; hero aim 180 -42; wait 74; shot $root/hero.png; wait 21; hero keys ctrl+space 0.14; wait 500"
cmd+="; hero state; hero dist 7; hero aim 15 -63; wait 16; hero keys lmb 0.05; wait 25; shot $root/smash.png; wait 190"
capture props

# A pushed board, ollie, foot brake and walk. Then land with all three legs
# deployed and repeat a descent with them retracted.
cmd="$home; sbx look 0 -10; wait 20; mods on skate3; wait 270; skate log on; skate state; skate pad a 3; wait 120"
cmd+="; shot $root/wheels.png; wait 85; skate flick ollie; wait 35; shot $root/ollie.png; wait 75"
cmd+="; skate pad b 2.8; wait 76; shot $root/brake.png; wait 125; skate pad y 0.18; wait 95; skate pad up 3; wait 205"
cmd+="; skate state; shot $root/shoe.png; wait 17; mods off; wait 50; sbx look 0 -6; wait 15; sw spawn; wait 850; sw feet"
cmd+="; sw board; wait 270; sw thrust 0 0.4 0 0.8; wait 155; sw thrust 0 -0.12 0 4; wait 340; sw state; sw feet"
cmd+="; sw thrust 0 0.5 0 0.85; wait 105; sw gear; wait 370; sw state; sw thrust 0 -0.11 0.11 5; wait 242; sw state; wait 120"
capture vehicles

# The star catalog needs to be ready before resolving a procedural address.
export SE_GMOD=0
cmd="$home; sbx fly; wait 50; date 2026-12-22 17:04:37; rs RS 8514-928-8-5794237-19; wait 970"
cmd+="; select RS 8514-928-8-5794237-19 1; sbx walk 67 28 90; wait 1460; sbx where; sbx look 3 -37; wait 16"
model placeholder/crate generated
cmd+="; sbx look 62 -34; wait 16"
model placeholder/ball ball
cmd+="; sbx fly; wait 25; select Mars; sbx walk 0 30 90; wait 1290; sbx where; sbx look 3 -39; wait 23"
model placeholder/crate dry
cmd+="; sbx weapon 4; wait 95; hero keys lmb 0.1; wait 42; sbx look 58 -8; wait 20; mods on skate3; wait 300"
cmd+="; skate pad a 2; wait 195; skate state; mods off; wait 22"
capture worlds

python - "$root" <<'PY'
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
def log(name):
    data = (root / f"{name}.png.log").read_text(encoding="utf-8", errors="replace")
    problem = re.search(r"ERROR |panicked at|Validation Error|no prop named|target not found|star not found|no sound for weather/step", data)
    assert not problem, (name, problem.group())
    meshes = [int(n) for n in re.findall(r"snow: mesh .*?vertices (\d+)", data)]
    assert meshes and max(meshes) < 110000, name
    print(f"{name} largest patch {max(meshes)} vertices")
    return data

def sound(data):
    return "playing weather/step" in data

def picture(*names):
    for name in names:
        assert (root / f"{name}.png").stat().st_size > 1024, name

props, hero = log("props").split("command: mods on viltrumite")
picture("crate", "cratemark", "drum", "drummark", "strike", "hero", "smash")
assert sound(props) and "snow: prop 1 " in props and "snow: prop 2 " in props
assert "snow: ground hit Crowbar" in props and "snow: ground hit Pistol" in props
if "furniturechair001a" in props:
    picture("chair", "chairmark", "held", "released")
    legs = re.findall(r"snow: (?:prop|drag) 3 part (\d+).*?half \[([.\d]+), ([.\d]+)\]", props)
    assert len({i for i,x,y in legs if max(float(x), float(y)) < .075}) >= 4, legs
    drop = props.split("command: hero keys lmb 2.5", 1)[1].split("command: sbx clear", 1)[0]
    heights = re.findall(r"prop 4 \(WoodCrate, .*? ([.\d]+) m over the ground, .*?m/s(, held)?", drop)
    assert len(heights) == 2 and heights[0][1] and not heights[1][1], heights
    assert float(heights[0][0]) - float(heights[1][0]) > .25, heights
    assert "snow: prop 4 " in drop and sound(drop) and "snow: drag 4 " not in drop
assert sound(hero) and hero.count("snow: Viltrumite step") >= 5
assert "snow: Viltrumite push" in hero and hero.count("snow: Viltrumite landing") >= 2
assert "snow: Viltrumite crater" in hero
print("Props, ground hits, hero walk, takeoff, landing and crater passed")

board, ship = log("vehicles").split("command: sw spawn")
picture("wheels", "ollie", "brake", "shoe")
assert sound(board) and "snow: skate 4 wheels" in board and "landing true" in board
air = board.split("-> KnownAir", 1)[1].split("KnownAir ->", 1)[0]
assert "snow: skate" not in air
assert "walking false braking false" in board and "braking true" in board
shoes = re.findall(r"snow: skate shoe .*?left (\w+) walking true", board)
assert len(shoes) >= 5 and all(a != b for a,b in zip(shoes, shoes[1:])), shoes
assert sound(ship) and len(set(re.findall(r"snow: gear \d+ part (\d+)", ship))) >= 3
flight = ship.split("command: sw board", 1)[1]
landing, skid = flight.split("command: sw gear", 1)
assert "sidewinder: touchdown" in landing and sound(landing)
assert set(re.findall(r"snow: Sidewinder leg (\d).*?landed true", landing)) == {"0", "1", "2"}
assert "gear up" in skid and "snow: Sidewinder belly" in skid and sound(skid)
print("Wheel tracks, ollie gap, brake, alternating shoes, landing gear and hull passed")

worlds, dry = log("worlds").split("command: select Mars")
picture("generated", "generatedmark", "ball", "ballmark", "dry", "drymark")
assert "where: on RS 8514-928-8-5794237-19 1 " in worlds
assert "snow: prop 1 " in worlds and "snow: prop 2 " in worlds and sound(worlds)
assert "where: on Mars" in dry and "spawned placeholder/crate" in dry and "skate: on the board" in dry
assert not sound(dry) and not re.search(r"snow: (prop|drag|ground hit|skate|step|mesh)", dry)
print("Generated snow and dry Mars passed")
PY
