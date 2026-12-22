#!/usr/bin/env bash
# The real GPU flash, the listener, and the sound device. One known storm in Kenya.
# Keep time on real. See AGENTS.md for Python and the separate offline mixer tests.
set -eu
source "$(dirname -- "$0")/../../.audit/tools/project.sh"
mkdir -p "$REPO/.optimize/scratch"
run=$(mktemp -d "$REPO/.optimize/scratch/weather_audio.XXXXXX")
d=$(cygpath -am -- "$run")
echo "Weather sound check in $d"
cmd="pause; timing real; levels 3; vclouds 2; photo 0; fov 82; select Earth"
cmd+="; date 2026-03-21 11:30:00; surface 0.3 40.3 0.3 30 270; agl 3; wait 1000"
# Set the camera and let the ground settle before the jump seeds the lightning.
cmd+="; date 2026-03-21 12:00:37.040; wait 190; shot $d/flash.png"
cmd+="; resume; wait 1250; pause; wait 620; resume; wait 290"
cmd+="; switch ShowLightning off; switch ShowRain off; wait 530; agl off"
cmd+="; switch ShowRain on; date 2026-06-21 12:00:00; surface 68.4 21.6 0.3 -6 15; agl 2; wait 1120"
cmd+="; agl off; date 2026-03-21 12:00:40; surface -2.5 41 0.003 -7 135; wait 950"
cmd+="; date 2026-11-04 11:00:00; select Mars; surface 42 70 0.35 -3 55; agl 4; wait 1050"
cmd+="; switch ShowDust off; wait 590; agl off; select Moon; surface 0 60 0.1 0 0; wait 360"
if ! SE_WEATHER_AUDIO_TRACE=1 RUST_LOG=warn,spaceengine_rs=info bash "$REPO/.audit/tools/runport.sh" "$d/end.png" 8 "$cmd" --size 1600x900 > "$run/run.log" 2>&1; then
    tail -20 "$run/run.log"
    exit 1
fi
python - "$d/end.png.log" <<'PY'
from pathlib import Path
import re
import sys

import numpy as np
from PIL import Image

text = Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
events = [line.split("weather audio: ", 1)[1] for line in text.splitlines() if "weather audio: " in line]
rows = [dict(zip(w[::2], w[1::2])) for w in map(str.split, events) if w[0] == "t"]
checks = {}
checks["Clean launch and all recordings"] = "11 layers decoded" in text and not re.search(r"ERROR |panicked at|Validation Error", text)
with Image.open(Path(sys.argv[1]).parent / "flash.png") as im:
    sky = np.array(im.convert("RGB"))[175:700, 630:1190]
    checks["The close channel is in view"] = (sky.min(axis=2) > 224).sum() > 170
flashes = re.findall(r"flash (\w+) slot \d+ at [\d.]+s, (\d+) m", text)
close = [key for key, distance in flashes if 740 <= int(distance) <= 880]
arrivals = re.findall(r"arrival (\w+) at [\d.]+s, (\d+) m after ([\d.]+)s \(travel ([\d.]+)", text)
near = [(key, float(age), float(travel)) for key, _, age, travel in arrivals if key in close]
checks["Close bolt produces one timely peal"] = len(close) == len(near) == 1 and 2.2 < near[0][2] < 2.7 and -0.014 <= near[0][1] - near[0][2] < 0.10
checks["Return strokes do not double up"] = len({a[0] for a in arrivals}) == len(arrivals)
checks["Dry land rain"] = any(float(r["precip"]) > 0.25 and r["water"] == "false" and r["snow"] == "0" for r in rows)
checks["Silent pause keeps the arriving waves"] = any(r["held"] == "true" and int(r["pending"]) and float(r["peak"]) == 0 for r in rows)
off = text.partition("command: switch ShowRain off")[2].partition("command: switch ShowRain on")[0]
checks["Rain and lightning switches clear the storm"] = bool(re.search(r"precip 0\.000 .* pending 0 ", off))
checks["Snow"] = any(float(r["precip"]) > 0.1 and r["snow"] == "1" for r in rows)
checks["Rain over water"] = any(float(r["precip"]) > 0.04 and r["water"] == "true" for r in rows)
martian = text.partition("command: surface 42 70 ")[2].partition("command: select Moon")[0]
storm, _, clear = martian.partition("command: switch ShowDust off")
checks["Mars wind remains after the dust stops"] = bool(
    re.search(r"wind [1-9][\d.]* .* dust 0\.[1-9]", storm) and re.search(r"wind [1-9][\d.]* .* dust 0\.000 ", clear)
)
checks["Vacuum clears sound"] = bool(events and events[-1] == "silent, storm cleared")
if re.search("no audio device", text, re.I):
    print("SKIP Output levels, no audio device")
else:
    checks["Device receives a bounded stereo mix"] = bool(rows) and 0.10 < max(float(r["peak"]) for r in rows) <= 0.881
for name, passed in checks.items():
    print("PASS" if passed else "FAIL", name)
if near:
    print(f"Near bolt scheduled at {near[0][1]:.3f} s for a {near[0][2]:.3f} s trip")
sys.exit(0 if all(checks.values()) else 1)
PY
