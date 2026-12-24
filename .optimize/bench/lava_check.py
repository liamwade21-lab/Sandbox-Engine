"""Read the actual Vulkan surface and validate the matching terrain decision."""
from pathlib import Path
import re
import sys

import numpy as np
from PIL import Image


def read(folder, name, size, rect=None):
    with Image.open(folder / (name + ".png")) as im:
        assert im.size == size, (name, im.size)
        return np.asarray(im.crop(rect).convert("RGB"), dtype=np.float32)


# Reference samples from the unanimated terrain colours (v1.6.0).
# These were taken from the actual shader inputs, before tone mapping.
# Each row spans the centre of the view at 0.1 screen-height intervals.
# + is original lava, o is original rock, . skips mixed edges and the HUD.
FOOTPRINT = {
    "hot": (
        "++.+...++++..", ".++++++++++oo", "..o....+++.oo",
        "..oooo.++.ooo", "..ooooooooooo", ".oooooooooooo",
        "ooooooooooooo", "ooooooooooooo", "ooooooooooooo",
    ),
    "planet": (
        ".ooooooo..+++", ".oooooooooo.+", "...ooooooooo.",
        "ooooooooooooo", "..oooooooooo.", ".ooooooooo..o",
        "...oooooo.++o", "...ooooo....o", "....oooo.oooo",
    ),
    "moon": (
        "..++++...++++", "..+++.oo..+++", "..++.ooo.o...",
        ".o..oo..o....", ".o.+.o..o.+..", ".o...o...++++",
        "....+.oo.++++", "...++.oo..++.", ".....ooo+..+.",
    ),
    "io": (
        "ooooooooooooo", "ooooooooooooo", "...oooooooooo",
        "ooooo..oooooo", ".....+++..ooo", ".oo....oooooo",
        "...oooooooooo", "ooooooooooooo", "ooooooooooooo",
    ),
}


def original_cells(name, solid, molten):
    height, width = solid.shape
    count = 0
    for j, row in enumerate(FOOTPRINT[name]):
        for i, expected in enumerate(row):
            if expected == ".":
                continue
            x = round(width / 2 + (i - 6) * height / 10)
            y = round(height / 2 + (j - 4) * height / 10)
            sample = (molten if expected == "+" else solid)[y - 6:y + 7, x - 6:x + 7]
            assert sample.mean() > 0.95, (name, "original lava colour mismatch", i, j, expected)
            count += 1
    print(f"{name}, {count} original material samples matched")


def material(folder, log, scene):
    # Measure only the centre of the visible disc. Use a smaller circle
    # for Io and Kepler. The diagnostic buffer goes through bloom and the
    # display transform, so compare channels instead of exact byte values.
    y, x = np.ogrid[-420:420, -750:750]
    catalog = {
        "proxima": ("Proxima b", "none", 0, 0),
        "outer": ("TRAPPIST-1 e", "none", 0, 0),
        "tidal": ("TRAPPIST-1 d", "none", 0, 0),
        "gliese": ("Gliese 12 b", "none", 0, 0),
        "titan": ("Titan", "none", 0, 0),
        "io": ("Io", "map", 0.220, 0.245),
        "hot": ("Kepler-1415 b", "terrain", 0.275, 0.320),
        "ridge": ("Kepler-1415 b", "terrain", 0, 0),
        "melt": ("Kepler-1415 b", "terrain", 0.99, 1),
        "kepler": ("Kepler-444 A d", "none", 0, 0),
        "dry": ("Kepler-444 A d", "none", 0, 0),
        "low": ("Kepler-444 A d", "none", 0, 0),
        "bank": ("TRAPPIST-1 d", "none", 0, 0),
    }
    worlds = {
        "planet": ("RS 8514-916-5-1030-108 B1", "terrain", 0.028, 0.080),
        "moon": ("RS 8514-916-6-8246-147 2.5", "terrain", 0.385, 0.45),
        "cold": ("RS 8514-916-6-8246-147 6.1", "none", 0, 0),
        "mild": ("RS 8514-916-6-8246-147 4.3", "none", 0, 0),
        "warm": ("RS 8514-916-6-8246-147 3.2", "none", 0, 0),
        "bayflood": ("RS 0-6-88941-1144-1826-8-2231489-66 A3", "none", 0, 0),
        "bayebb": ("RS 0-6-88941-1144-1826-8-2231489-66 A3", "none", 0, 0),
    }
    travel = {
        "earth": ("Earth", "none", 0, 0),
        "io": catalog["io"],
        "ice": ("Ganymede", "none", 0, 0),
        "hot": catalog["hot"],
        "redrock": ("2MASSW J1338261+414034 4.3", "none", 0, 0),
        "mars": ("Mars", "none", 0, 0),
        "venus": ("Venus", "none", 0, 0),
        "luna": ("Moon", "none", 0, 0),
        "return": ("Earth", "none", 0, 0),
    }
    boots = {
        "earth": travel["earth"], "hot": ("Kepler-1415 b", "terrain", 0.99, 1),
        "outer": catalog["outer"], "bank": catalog["bank"],
        "tidal": ("TRAPPIST-1 d", "none", 0, 0),
        "margin": ("TRAPPIST-1 d", "none", 0, 0),
        "cold": worlds["cold"], "mild": worlds["mild"], "return": travel["return"],
    }
    # A selection that only appears somewhere in the log cannot establish
    # which ground a particular capture shows, especially on the way back.
    targets = {}
    selected = None
    for line in log.splitlines():
        if "command: select " in line:
            selected = line.split("command: select ", 1)[1].strip()
        elif "command: shot " in line:
            targets[Path(line.split("command: shot ", 1)[1]).stem] = selected
    sources = {}
    for n, k, mode, level, tk in re.findall(
        r"lava source: (.+?) K (\S+) mode (\S+) level (\S+) thermal (\S+)", log
    ):
        # The catalog has a moon and an asteroid named Io. Do not
        # overwrite the mapped moon with the later asteroid record.
        sources[n, mode] = (float(k), float(level), float(tk))
    rules = {"mask": catalog, "worlds": worlds, "travel": travel, "boots": boots}[scene]
    if scene == "worlds":
        # Tie the material captures to the real flooded and exposed views.
        a3 = log.split("command: select " + worlds["bayflood"][0] + "\n")[-1]
        flood, ebb = a3.split("command: date 2026-12-23 21:18:18")
        def tide(visit, tag):
            sample = visit.partition(f"/{tag}.png")[0].rsplit("command: ocean state", 1)
            assert len(sample) == 2 and "seed 8420868282144074771 " in sample[1], tag
            return float(re.search(r" tide ([-.\d]+) ", sample[1])[1])
        levels = tide(flood, "bayflood"), tide(ebb, "bayebb")
        assert levels[0] > 9.8 and levels[1] < -13, levels
        print(f"A3 water level {levels[0]:.3f} m to {levels[1]:.3f} m")
    if scene in ("travel", "boots"):
        assert list(targets) == list(rules), "Missing or reordered travel stops"
    if scene == "boots":
        visits = log.split("command: sbx walk ")[1:]
        assert len(visits) == len(boots), len(visits)
        for (name, (body, *_)), visit in zip(boots.items(), visits):
            before, shot, _ = visit.partition(f"/{name}.png")
            assert shot and f"mode Walk placed true on {body} at " in before, name
            point = re.search(r"where: on " + re.escape(body) + r" at ([-.\d]+) ([-.\d]+),", before)
            assert point, f"Wrong body under the player at {name}"
            requested = map(float, visit.splitlines()[0].split()[:2])
            actual = map(float, point.groups())
            assert all(abs(a - b) < 0.01 for a, b in zip(requested, actual)), name
    if "io" in rules:
        visit = log.partition("command: select Io\n")[2].partition("command: shot ")[0]
        assert "Mapped lava:" in visit, "No mapped pools when visiting Io"
    for name, (body, mode, minimum, maximum) in rules.items():
        assert targets.get(name) == body, f"Wrong target at {name}, expected {body}"
        assert (body, mode) in sources, (body, mode, [k for n, k in sources if n == body])
        k, level, tk = sources[body, mode]
        if mode == "terrain":
            assert level == 0.5 and tk > 900, (body, level, tk)
        elif mode == "none":
            assert level == 0, (body, level)
            group = {
                "cold": (0, 200), "mild": (245, 350), "warm": (350, 450),
                "earth": (270, 320), "return": (270, 320), "ice": (0, 150), "venus": (650, 850),
            }.get(name)
            if group:
                assert group[0] < k < group[1], (name, k)
        r, g, b = read(folder, name, (1500, 840)).transpose(2, 0, 1)
        radius = {"io": 285, "kepler": 355}.get(name, 375)
        if scene == "boots":
            # Omit the weapon and reticle from the first person view.
            d2 = x * x + y * y
            disc = (d2 > 12**2) & (d2 < 222**2)
        else:
            disc = x * x + y * y < radius**2
        molten = (r > 159) & (r - b > 8) & (r - g > 68)
        solid = (b > 143) & (b - r > 8) & (b - g > 60)
        valid = (solid | molten)[disc].mean()
        fraction = molten[disc].mean()
        print(f"{name} on {body}, molten {molten[disc].sum()} of {disc.sum()} "
              f"({fraction:.5%} of sampled view), classified {valid:.2%}")
        assert valid > 0.97, f"Missing terrain or inactive diagnostic on {body}"
        assert minimum <= fraction <= maximum, f"Unexpected lava on {body}"
        if scene != "boots" and name in FOOTPRINT:
            original_cells(name, solid, molten)


def lighting(folder, log, generated):
    # Check the camera target as well as illumination and movement.
    # A stable black frame alone cannot establish the right location.
    if generated:
        sites = ("planet", "moon")
    else:
        sites = ("dry", "low", "bank", "catalog", "tidal")
    expected = {"catalog": "Kepler-1415 b", "dry": "Kepler-444 A d", "low": "Kepler-444 A d",
                "bank": "TRAPPIST-1 d", "tidal": "TRAPPIST-1 d", "planet": "RS 8514-916-5-1030-108 B1",
                "moon": "RS 8514-916-6-8246-147 2.5"}
    for name in sites:
        before, shot, _ = log.partition(f"/{name}.png")
        assert shot and before.rsplit("command: select ", 1)[-1].splitlines()[0] == expected[name], name
        first, still, later = (
            read(folder, name + suffix, (1280, 720), (344, 346, 1050, 619))
            for suffix in ("", "_still", "_later")
        )
        red, green, blue = first.transpose(2, 0, 1)
        # TRAPPIST-1 d has tan sunlit rock (194, 152, 102). Separate it
        # from the red seams and check motion and the material independently.
        molten = (red > 180) & (red - green > 65) & (red - blue > 75)
        stopped = abs(first - still).mean()
        moving = abs(still - later).mean()
        print(f"{name}, bright seams {molten.mean():.2%}, pause {stopped:.2f}, resume {moving:.2f}")
        assert stopped < 2.5, f"Lava moved while paused at {name}"
        if name in ("dry", "low", "bank", "tidal"):
            assert molten.mean() < 0.01 and moving < 1.5, f"Glowing lowlands at {name}"
            # The ridge is on the night side. It must have real relief,
            # while the former lowland is bright enough for fine texture.
            # The independent material check above also samples both floors.
            if name == "dry":
                assert np.percentile(red, 99) - np.percentile(red, 10) > 8, "Missing ridge"
            elif name == "low":
                assert red.std() > 3 and red.mean() > 35, "Missing sunlit rock"
        else:
            assert molten.mean() > 0.045 and red.std() > 28 and (red < 110).mean() > 0.025, name
            assert moving > 4 and moving > 3 * stopped, f"No surface motion at {name}"


def impact(folder, log):
    assert "starts a collision at Moon" in log and "collisions ended: Moon" in log
    # Dust can obscure part of the crater at contact. Also check the
    # exposed centre after it settles and the same view after a reset.
    for name, low, high in (("before", 0, 0), ("dent", .08, .40), ("wide", .08, .40),
                            ("core", .95, 1), ("corelater", .95, 1), ("restored", 0, 0)):
        r, g, b = read(folder, name, (1280, 720)).transpose(2, 0, 1)
        hot = (r > 159) & (r - b > 8) & (r - g > 68)
        rock = (b > 143) & (b - r > 8) & (b - g > 60)
        print(f"{name}, impact melt {hot.mean():.2%}")
        assert (hot | rock).mean() > .94, f"Missing lunar terrain at {name}"
        assert low <= hot.mean() <= high, f"Unexpected impact melt at {name}"
        if name == "wide":
            assert hot[300:420, 580:700].mean() > .95
            assert not hot[:, :220].any() and not hot[:, -220:].any()


def main(folder, mode):
    log = (folder / "end.png.log").read_text(encoding="utf-8", errors="replace")
    errors = re.findall(r"(?im)^.*(?:ERROR |panicked at|Validation Error|unknown command|object not found).*$", log)
    assert not errors, errors[-5:]
    if mode in ("light", "vents"):
        lighting(folder, log, mode == "vents")
    elif mode == "impact":
        impact(folder, log)
    else:
        material(folder, log, mode)
    print(f"PASS lava {mode}")


if __name__ == "__main__":
    main(Path(sys.argv[1]), sys.argv[2])
