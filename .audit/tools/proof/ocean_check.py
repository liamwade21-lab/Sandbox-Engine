"""Verify the ocean scenarios using the commands, actual capture paths and game telemetry."""
from array import array
import math
import re
import sys
import wave
from pathlib import Path


def require(ok, reason):
    if not ok:
        raise SystemExit("Ocean check failed. " + reason)


def samples(log, pattern):
    return [float(x) for x in re.findall(pattern, log)]


def recording(path, require_sound, expected_time=None):
    """Check PCM captured in the game, independent of a particular sound device."""
    with wave.open(str(path)) as w:
        require(w.getnchannels() == 2 and w.getsampwidth() == 2, "Expected 16 bit stereo " + str(path))
        rate = w.getframerate()
        require(rate >= 22050 and w.getnframes() >= rate // 4, "Truncated audio")
        if expected_time is not None:
            require(math.isclose(w.getnframes() / rate, expected_time, abs_tol=0.001),
                    "Audio and image duration differ")
        peak = 0
        stereo = False
        frames = 0
        while raw := w.readframes(32768):
            chunk = array("h", raw)
            if sys.byteorder != "little":
                chunk.byteswap()
            frames += len(chunk) // 2
            peak = max(peak, abs(min(chunk)), max(chunk))
            stereo |= chunk[::2] != chunk[1::2]
        require(frames == w.getnframes(), "Short read on audio recording")
        require(peak < 32767, "Clipped audio")
        if require_sound:
            require(peak > 30 and stereo, "Missing stereo water audio")
        print(f"Recorded {frames / rate:.3f} s, peak {peak / 32768:.4f}")
        return peak


def gpu_samples(log, name):
    grid = re.search(r"ocean: wave grids (\d+)x\1", log)
    require(grid, "Missing wave grid size")
    probes = []
    for line in log.splitlines():
        if "ocean compare: tick " not in line:
            continue
        pairs = dict(re.findall(r"([A-Za-z_]+) (\S+)", line.partition("ocean compare: ")[2]))
        measurements = tuple(float(pairs[key]) for key in ("rms", "peak", "eye", "slope", "foam", "reference"))
        require(all(math.isfinite(x) and x >= 0 for x in measurements) and pairs["count"] == "32",
                "Incomplete or invalid GPU comparison")
        probes.append((pairs, measurements))
    require(len(probes) >= 8, "Missing surface comparisons")
    require(all("sky_rms" in d and "sky_max" in d for d, _ in probes),
            "Missing visible reflection comparisons")
    for key, limit in (("sky_rms", 0.012), ("sky_max", 0.04)):
        values = [float(d[key]) for d, _ in probes]
        require(all(0.0 <= v <= limit for v in values), f"Invalid {key} in a visible reflection comparison")
    print(f"Sky reflection RMS up to {100 * max(float(d['sky_rms']) for d, _ in probes):.3f} percentage points, "
          f"peak {100 * max(float(d['sky_max']) for d, _ in probes):.3f}")
    factor = max(1.0, (512 / int(grid.group(1))) ** 3)
    if name == "measure":
        require(any(float(d["Hs"]) > 18 for d, _ in probes), "Storm did not reach the GPU")
    if name in ("impact", "cone", "wade", "clap", "camera"):
        require(any(int(d["packets"]) for d, _ in probes), "Missed every pressure pulse")
    if name in ("canyon", "wade", "rollers"):
        require(any(d["coast"] == "true" for d, _ in probes), "Did not check a coastal grid")
    def rms(i):
        return math.sqrt(sum(v[i]**2 for _, v in probes) / len(probes))
    peak = max(v[1] for _, v in probes)
    print(f"{len(probes) * 32} field samples. Height RMS {1000 * rms(0):.2f} mm, peak {1000 * peak:.2f} mm, "
          f"eye RMS {1000 * rms(2):.2f} mm, slope {rms(3):.4f}, foam fraction {rms(4):.4f}")
    # Tight at default detail. Accommodate lower memory hardware, which
    # has wider cells. Express limits in metres plus a relative term for
    # extreme seas. The trace tests the shared sampler before tessellation.
    require(rms(0) <= factor * (0.004 + 0.006 * rms(5)), "CPU and GPU surface heights diverged")
    require(rms(2) <= factor * (0.005 + 0.006 * rms(5)), "Waterline disagrees with the observer")
    require(peak <= factor * (0.09 + 0.03 * rms(5)), "Large local displacement error")
    require(rms(3) < factor * 0.10 and rms(4) < factor * 0.1, "Inconsistent slope or breaking fraction")


def glint_spectrum(path):
    """Remove perspective before testing for a regular grid in the sunlight."""
    import numpy as np
    from PIL import Image

    with Image.open(path) as frame:
        luma = np.asarray(frame.convert("L"), dtype=float)
    h, w = luma.shape
    # Project three six metre squares on the surface into this 45 degree view.
    f = h * .5 / math.tan(math.radians(22.5))
    pitch, eye = math.radians(10.), 2.35
    c, s = math.cos(pitch), math.sin(pitch)
    # Follow the tangent, where the dark ridge meets the reflection.
    # A thin cyan band here comes from an unstable atmospheric lookup.
    with Image.open(path) as frame:
        edge = round(h * .5 - f * s / c)
        rect = (round(w * .5 - .26 * h), edge - round(.016 * h),
                round(w * .5 + .26 * h), edge + round(.006 * h))
        rows = np.asarray(frame.crop(rect).convert("RGB"), dtype=float).mean(axis=1)
        cyan = rows[:, 1:].mean(axis=1)
        excess = cyan.max() - max(cyan[0], cyan[-1])
        print(f"Shoreline halo {excess:.2f} levels")
        require(excess < 12., "Bright seam between land and water at grazing incidence")
    n = 256
    k = np.fft.fftfreq(n) * n
    kx, kz = np.meshgrid(k, k)
    radial = np.hypot(kx, kz)
    band = (radial > 9.) & (radial < n * .45) & (kx > 1.)
    taper = np.outer(np.hanning(n), np.hanning(n))
    q = np.arange(n) * (6. / n)
    peaks, details = [], []
    for start in (10., 16.5, 23.):
        x, z = np.meshgrid(q - 3., start + q)
        u = w * .5 + f * x / (z * c + eye * s)
        v = h * .5 + f * (eye * c - z * s) / (z * c + eye * s)
        a, b = u.astype(int), v.astype(int)
        require(a.min() >= 0 and a.max() < w - 1 and b.min() >= 0 and b.max() < h - 1,
                "Use a landscape view of the bay")
        du, dv = u - a, v - b
        first = (1. - du) * luma[b, a] + du * luma[b, a+1]
        second = (1. - du) * luma[b+1, a] + du * luma[b+1, a+1]
        tile = (1. - dv) * first + dv * second
        tile -= tile.mean(axis=1, keepdims=True)
        power = np.abs(np.fft.fft2(tile * taper)[band]) ** 2
        peaks.append(float(power.max() / max(.001, power.sum())))
        details.append(float(np.sqrt(2. * power.sum()) / (n * np.linalg.norm(taper))))
    print("Bay glints, strongest cycle", " ".join(f"{p:.2%}" for p in peaks),
          "detail", " ".join(f"{d:.2f}" for d in details))
    return peaks, details


def glint_motion(frames):
    """An otherwise good still can hide a shimmer, pause or lighting jump."""
    from PIL import Image, ImageChops, ImageStat
    from statistics import median

    prev, changes = None, []
    for path in frames:
        with Image.open(path) as frame:
            w, h = frame.size
            centre = frame.crop((w // 4, h * 2 // 5, w * 3 // 4, h * 3 // 4))
            light = centre.convert("L").resize((224, 96), Image.Resampling.BOX)
        if prev is not None:
            changes.append(ImageStat.Stat(ImageChops.difference(prev, light)).rms[0])
        prev = light
    step = median(changes)
    print(f"Sun path frame step {step:.3f}, largest {max(changes):.3f}")
    require(min(changes) > .12 and .32 < step < 12. and max(changes) < 3. * step,
            "Frozen or flashing sun path during the glide")


def ripple_flight(frames):
    """Keep the sparkle at rest, limit it in flight and recover on stopping."""
    from PIL import Image, ImageChops, ImageFilter, ImageStat
    from statistics import mean

    with Image.open(frames[0]) as image:
        w, h = image.size
    rect = (round(w * .13), round(h * .515), round(w * .885), round(h * .954))

    def band(first, last):
        details, changes = [], []
        prev = None
        for frame in frames[first:last]:
            with Image.open(frame) as image:
                light = image.crop(rect).convert("L")
            low = light.filter(ImageFilter.GaussianBlur(2.))
            # Signed high frequency residual. Halve it to fit one byte.
            ripple = ImageChops.subtract(light, low, 2., 128)
            details.append(ImageStat.Stat(ripple).stddev[0] * 2)
            if prev is not None:
                diff = ImageChops.difference(ripple, prev)
                changes.append(ImageStat.Stat(diff).rms[0] * 2)
            prev = ripple
        return mean(details), mean(changes)

    start = band(7, 23)
    flight = band(66, 103)
    end = band(163, 179)
    detail, change = (2 * flight[i] / max(0.1, start[i] + end[i]) for i in range(2))
    print(f"Stopped detail {start[0]:.2f} and {end[0]:.2f}, moving {flight[0]:.2f}. "
          f"Detail ratio {detail:.3f}, temporal change ratio {change:.3f}.")
    require(min(*start, *end) > 1., "No moving highlights at rest")
    # These windows compare the identical 60 Hz route, resolution and
    # glow settings. Rebase the reference for a different pixel pitch.
    if (w, h) == (1920, 960):
        require(0.41 < detail < 0.84 and 0.40 < change < 0.99,
                "Fast surface flight lost the ripples or the exposure filter")


def dome(frames, log):
    """Look for an unlit patch of bottom leaking across the waterline."""
    from PIL import Image, ImageChops

    h = samples(log, r"ocean frame: \d+ .+? eye ([-\d.]+)")
    require(len(h) == len(frames) and h[0] > .09 and h[-1] < -.12, "Incomplete lens crossing")
    require(max(abs(a - b) for a, b in zip(h, h[1:])) < .006, "Jump in dome height")
    leaks = []
    for i, eye in enumerate(h):
        if not .042 < eye < .104 or i % 2:
            continue
        with Image.open(frames[i]) as shot:
            width, height = shot.size
            crop = shot.crop((0, height * 5 // 9, width, height)).convert("RGB")
        red, green, blue = crop.split()
        # On this particular bank, the raw cracked sediment is green
        # against a teal water column and a warm, nearly grey sky.
        a = ImageChops.subtract(green, red).point(lambda v: 255 if v > 16 else 0)
        b = ImageChops.subtract(green, blue).point(lambda v: 255 if v > 10 else 0)
        leaks.append(ImageChops.darker(a, b).histogram()[255] / (width * height))
    require(len(leaks) > 6, "Missing waterline views")
    print(f"Largest exposed sediment patch at the lens was {100 * max(leaks):.4f}% of the view.")
    require(max(leaks) < .003, "Refracted raw bottom above the waterline")


def crossing(frames):
    """Detect one frame jumps on the straight, constant height boundary flights."""
    from statistics import median
    from PIL import Image, ImageChops, ImageStat

    center = len(frames) // 2
    previous = None
    errors = {}
    for i in range(center - 21, center + 22):
        with Image.open(frames[i]) as image:
            # Keep the moving water, omit the stationary horizon and the image border.
            current = image.convert("L").resize((500, 250), Image.Resampling.BOX).crop((40, 60, 460, 235))
        if previous is not None:
            delta = ImageStat.Stat(ImageChops.difference(current, previous))
            # Compare texture after removing a uniform exposure change.
            offset = ImageStat.Stat(current).mean[0] - ImageStat.Stat(previous).mean[0]
            errors[i] = math.sqrt(max(0., delta.rms[0] ** 2 - offset ** 2))
        previous = current
    # Date line, cube face and pole crossings happen near the middle.
    # Compare each frame with the nearby speed of motion, allowing for waves.
    def ratio(i):
        nearby = [errors[i + d] for d in range(-6, 7) if d]
        return errors[i] / max(2., median(nearby))
    worst = max(range(center - 12, center + 13), key=ratio)
    print(f"Crossing image change at frame {center} was {errors[center]:.2f} RMS. "
          f"Largest change relative to neighbours was {ratio(worst):.2f} at frame {worst}.")
    require(ratio(worst) < 1.75, "Discontinuous water image at a coordinate boundary")


def foam_approach(folder, log, diagnostic):
    """Follow foam through the local swash grid in both the material and the final image."""
    import numpy as np
    from PIL import Image
    require(log.count("ocean glide: complete") == 2 and "command: pause" in log, "Missing surf approach")
    require("seed 10747332214029113303 " in log and "coast true swash 1.000" in log,
            "Did not sample the local shoreline solver")
    last = stills(log)["l.png"]
    require(float(last.split(" foam ")[1].split()[0]) > .20, "The local solver erased incoming foam")
    for frame in ("g", "j", "k", "l"):
        with Image.open(folder / (frame + ".png")) as im:
            r, g, b = np.asarray(im.convert("RGB"), dtype=np.int16).transpose(2, 0, 1)
        h, w = r.shape
        # In the mask white is the strongest class. In daylight this
        # selects neutral bright bubbles and rejects sand and clear water.
        white = (r > 179) & (g > 174) & (b > 172) & (abs(r - b) < 19) & (abs(g - r) < 16)
        region = (white[h // 2:5*h // 6, w // 14:9*w // 20] if frame == "g" else
                  white[3*h // 8:5*h // 8, 3*w // 8:5*w // 8])
        fraction = region.mean()
        print(f"{frame}, bright area in breaker {fraction:.2%}, in image {white.mean():.2%}")
        require(fraction > (0.17 if frame == "g" else 0.27), f"White crest disappeared in {frame}")
        require(white.mean() < .91 and r.std() > 8., f"Unbroken white sheet in {frame}")
        if diagnostic and frame in ("k", "l"):
            require(g.mean() > 85., f"Missing resolved froth at {frame}")


def cloud_range(folder):
    """Ground shadows can survive a missing cloud layer. Check the actual sunlit tops."""
    import numpy as np
    from PIL import Image
    samples = []
    for km in (1900, 2200, 2400, 2500, 2620, 2700, 2800, 2900, 3150, 3700, 6500, 10100, 12500, 2400):
        with Image.open(folder / f"c{len(samples)}_{km}.png") as frame:
            r, g, b = np.asarray(frame.convert("RGB"), dtype=np.int16).transpose(2, 0, 1)
        earth = (b > 95) & (b > r - 30)
        cloud = (g > 174) & (b > 166) & (r > 163) & (abs(r - b) < 60)
        fraction = cloud.sum() / max(1, earth.sum())
        print(f"{km:5} km, bright cloud fraction {fraction:.2%}")
        require(earth.sum() > 0.002 * b.size and 0.15 < fraction < 0.85, f"Cloud layer missing at {km} km")
        samples.append(fraction)
    require(abs(samples[2] - samples[-1]) < .035, "Clouds changed on the return to 2400 km")


def coverage(folder, route):
    """Sample the shader's green threshold separately over two ranges."""
    from PIL import Image, ImageDraw
    bands = {}
    for count, prefix, speed in re.findall(r"ocean sequence (\d+) \d+ @D@/(w(\d+))", route):
        wind = int(speed)
        frames = sorted((folder / prefix).glob("*.png"))
        require(len(frames) == int(count) == 12, f"Missing masks at {wind} m/s")
        rows = []
        for i, frame in enumerate(frames):
            require(frame.stem == f"{i:05}", f"Missing cap frame {i}")
            with Image.open(frame) as im:
                require(im.size == (1224, 768), "The cap route uses a fixed camera and aspect ratio")
                green = im.getchannel("G")
                row = []
                # Top down at 146 m, vertical FOV 70 degrees. Nominal
                # distances neglect the changing height of the crests.
                for radius, inside in [(60, True), (117, False)]:
                    x, y = im.width / 2, im.height / 2
                    r = radius * y / (146 * math.tan(math.radians(35)))
                    mask = Image.new("L", im.size, 0 if inside else 255)
                    ImageDraw.Draw(mask).ellipse((x-r, y-r, x+r, y+r), 255 if inside else 0)
                    histogram = green.histogram(mask=mask)
                    row.append(100 * sum(histogram[110:]) / sum(histogram))
                rows.append(row)
        near, far = (sum(series) / len(series) for series in zip(*rows))
        bands[wind] = near, far
        print(f"Wind {wind:2} m/s, bright foam within 60 m {near:.2f}%, beyond 117 m {far:.2f}%")
    require(len(bands) == 9 and max(bands[4]) < 0.15, "Unexpected whitecaps in light wind")
    for i in (0, 1):
        require(0.15 < bands[12][i] < 5.0 and 1.0 < bands[24][i] < 14.0,
                "Moderate seas and gales need visible crests")
        require(bands[8][i] < bands[16][i] < bands[30][i] < 21., "Missing change in foam with wind")
        require(max(d[i] for d in bands.values()) < 24., "Storm foam saturated")
    for wind in (12, 16, 20, 24):
        near, far = bands[wind]
        require(near * 0.32 < far < near * 2.4, f"Missing or excessive outer caps at {wind} m/s")


def stills(log):
    """Associate a shot with the last measured condition, ignoring periodic telemetry."""
    latest = None
    frames = {}
    for line in log.splitlines():
        if "dev: ocean: Some" in line:
            latest = line.split("dev: ocean: ")[1]
        if "command: shot " in line and latest:
            frames[line.rsplit("/", 1)[-1].strip()] = latest
    return frames


def surface_light(folder, shot):
    """Avoid the sky and measure the water in the lower half of a frame."""
    from PIL import Image, ImageStat
    with Image.open(folder / (shot + ".png")) as im:
        bottom = im.crop((0, im.height // 2, im.width, im.height)).convert("RGB")
    return ImageStat.Stat(bottom)


def check_forecast(log, name, states):
    charts = re.findall(
        r"ocean chart: seed (\d+) hours (\d+) jd ([\d.]+) live ([-\d.]+) "
        r"samples ([-\d. ]+) liquid (\[[^\n]+\])", log)
    require(charts, "The Ocean tab did not chart the selected world")
    require(len(charts) < 24, "Redundant forecasts on a paused planet")
    for seed, hours, _, live, levels, mixture in charts:
        require(f" seed {seed} " in "\n".join(states), "Chart used another planet's seed")
        parts = samples(mixture, r', ([\d.e+-]+)\)')
        require(abs(sum(parts) - 1.) < 1e-5, "Solvent mass is not conserved")
        predicted = list(map(float, levels.split()))
        require(len(predicted) == 5 and abs(predicted[0] - float(live)) < 0.0002,
                "Initial prediction disagrees with the observed tide")
    if name in ("forecast", "shorttide", "longtide"):
        hours = {"shorttide": 6, "forecast": 24, "longtide": 72}[name]
        wanted = [chart for chart in charts if int(chart[1]) == hours]
        photos = stills(log)
        visits = [photos[k] for k in ["chart.png"] + [f"ahead{i}.png" for i in range(1, 5)]]
        require(wanted and len(visits) == 5, "Missing forecast or dated observations")
        predicted = list(map(float, wanted[0][4].split()))
        observations = samples("\n".join(visits), r"tide ([-\d.]+)")
        require(len(observations) == 5 and max(observations) - min(observations) > 0.1,
                "The tide did not change across the observed dates")
        errors = [abs(a - b) for a, b in zip(predicted, observations)]
        print(f"{hours} h chart at five dates, peak error {1000 * max(errors):.3f} mm")
        require(max(errors) < 0.0005, "Forecast missed the observed tide " + str(errors))
    else:
        require(min(samples("\n".join(states), r"eye ([-\d.]+)")) < -1., "Missed the dive")
        if name == "titaninfo":
            require('"CH4"' in charts[0][5], "Titan lost its methane")
            tail = log.partition("command: select Moon")[2]
            require(tail and "ocean chart:" not in tail and "ocean audio: silent" in tail,
                    "Ocean persisted after switching to the Moon")


# The eight close surveys in tidalplain. Each row gives image coordinates
# at 330 lines and 41.25 degrees, then latitude, longitude and bed height (m).
BAY_SITES = {
    "anchorage": (394, 165, 16.4827268, 38.7843922, -5.099),
    "flat": (291, 163, 16.5280842, 38.8201819, 3.111),
    "lagoon": (610, 89, 16.3615837, 38.7466929, 4.459),
    "neck": (481, 229, 16.4646363, 38.7251372, 0.211),
    "beach": (558, 172, 16.4117455, 38.7256292, 18.46),
    "bluff": (617, 242, 16.4081087, 38.6730554, 23.268),
    "inlet": (327, 278, 16.5493241, 38.7544307, 5.497),
    "sandbar": (346, 187, 16.5113061, 38.790389, 7.455),
}


def bay_colours(im, scale):
    from PIL import ImageStat
    points = {}
    for station, (x, y, *_) in BAY_SITES.items():
        # Coordinates refer to the vertical 41.25 degree field. Use
        # the image height so the test accepts different aspect ratios.
        u = round(im.width * 0.5 + (x - 394.) * scale * im.height / 330.)
        v = round(im.height * 0.5 + (y - 165.) * scale * im.height / 330.)
        if 6 <= u < im.width - 6 and 6 <= v < im.height - 6:
            r, _, b = ImageStat.Stat(im.crop((u-6, v-6, u+7, v+7))).mean[:3]
            points[station] = r - b
    return points


def bay_zoom(frames):
    """Follow the same flooded neck in both directions during terrain detail changes."""
    from PIL import Image
    checked = 0
    neck = 0
    for i, path in enumerate(frames):
        # The two glides move along the normal. Use the camera's smoothstep
        # easing and allow up to one frame of capture delay far from the edge.
        u = min(1., (2*i + 1) / 243.)
        v = min(1., max(0., (2*i - 243) / 224.))
        altitude = 51.99 - 43.79*u*u*(3. - 2.*u) + 39.3*v*v*(3. - 2.*v)
        with Image.open(path) as im:
            points = bay_colours(im, 31.324 / altitude)
        for place, colour in points.items():
            wet = place not in ("beach", "bluff")
            require((colour < 14.) == wet, f"Zoom frame {i}, {place} changed sides, R minus B {colour:.2f}")
            checked += 1
            neck += place == "neck"
    require(checked > 850 and neck > 120, "Missed the flooded peninsula during zoom")
    print(f"Matched {checked} visible sites, including the neck in {neck} frames.")


def crest_edges(frames):
    """Find the edge of the dark front below the bright shelf in this fixed glide."""
    from PIL import Image
    from statistics import median
    errors = []
    eligible = False
    for i in range(56, 97, 4):
        with Image.open(frames[i]) as im:
            scale = im.height / 960.
            y0, y1 = round(310 * scale), round(454 * scale)
            # A fixed angular window left of centre, regardless of viewport aspect.
            x0, x1 = round(im.width / 2 - 955 * scale), round(im.width / 2 - 350 * scale)
            if x0 < 0 or scale < 0.50:
                continue
            eligible = True
            edge = im.crop((x0, y0, x1, y1)).getchannel("B")
            pixels = edge.load()
            heights = [next((y for y in range(edge.height) if pixels[x, y] < 176), -1)
                       for x in range(edge.width)]
        radius = round(24 * scale)
        residuals = [abs(b - (a + c) * 0.5) / scale
                     for a, b, c in zip(heights, heights[radius:], heights[2*radius:])
                     if min(a, b, c) > 0]
        if len(residuals) > len(heights) // 2:
            errors.extend(residuals)
    if errors:
        print(f"Breaker median edge deviation {median(errors):.2f} px at 960 lines.")
        require(median(errors) < 3.5, "Regular cell ridges on the breaking face")
    else:
        require(not eligible, "Breaking front missing from the fixed glide")
        print("Window too small to measure the crest. Inspect the breaker visually.")


def telescope(folder):
    """A fixed field of terrain seen under increasing magnification."""
    from PIL import Image
    checked = 0
    for i, altitude in enumerate([31.334, 180, 680, 1100, 2450, 4820, 7200, 10900, 12600, 15300, 24500]):
        with Image.open(folder / f"o{i}.png") as im:
            colours = bay_colours(im, 1.)
        require(len(colours) == 8, f"Missed part of the field at {altitude} km")
        for place, colour in colours.items():
            wet = place not in ("beach", "bluff")
            require((colour < 14.) == wet, f"{place} changed sides at {altitude} km")
            checked += 1
    print(f"Matched {checked} projected sites including distant views outside the active atmosphere.")


def frame_samples(log):
    results = []
    for line in log.splitlines():
        item = line.partition("ocean frame: ")[2]
        if not item:
            continue
        fields = item.split()
        require(int(fields[0]) == len(results), "Frame telemetry out of order")
        jd, level = float(fields[2]), float(fields[6])
        tensor = tuple(map(float, fields[8:14]))
        mesh = float(fields[fields.index("mesh") + 1])
        require(0. <= mesh <= 1. and all(map(math.isfinite, (jd, level, *tensor))), "Invalid frame sample")
        results.append((jd, int(fields[4]), level, tensor, mesh))
    return results


def bay_grid(im):
    """One sample per cell, limited to the same central field on ultra wide monitors."""
    import numpy as np
    stride = max(1, round(im.height / 120))
    margin = max(0, im.width // 2 - im.height)
    xs = np.arange(margin + stride // 2, im.width - margin, stride)
    ys = np.arange(stride // 2, im.height, stride)
    rgb = np.asarray(im)[ys[:, None], xs, :3].astype(np.int16)
    return xs, ys, im.size, (rgb[:, :, 0] - rgb[:, :, 2]).ravel()


def bay_order(grid, samples, mask):
    """At a fixed pixel, high water must cover everything covered by a lower tide."""
    import numpy as np
    require(len(samples) == len(grid), "Missing tidal grid samples")
    xs, ys, (w, h), _ = grid[0]
    # This fixed camera looks almost straight down. Fit the variation in
    # direction from the surveyed positions. This corrects the local *tide*
    # gradient only. Neither bed heights nor water pixels enter this fit.
    u, v, lat, lon, _ = np.array(list(BAY_SITES.values())).T
    lat, lon = np.radians(lat), np.radians(lon)
    directions = np.stack([np.cos(lat)*np.cos(lon), np.sin(lat), -np.cos(lat)*np.sin(lon)], axis=1)
    view = np.stack([(u-394)/330, (v-165)/330, np.ones_like(u)], axis=1)
    transform = np.linalg.lstsq(view, directions, rcond=None)[0]
    xx, yy = np.meshgrid((xs+0.5-w/2)/h, (ys+0.5-h/2)/h)
    d = np.stack([xx.ravel(), yy.ravel(), np.ones(xx.size)], axis=1) @ transform
    x, y, z = (d / np.linalg.norm(d, axis=1, keepdims=True)).T
    terms = np.stack([x*x, y*y, z*z, x*y, y*z, z*x])

    # The entire test bay floods and drains. The mask uses red and blue.
    # In the normal view, sun and transparent shallows change the colour.
    # Calibrate against the light at each pixel during the two extremes.
    levels = [s[2] for s in samples]
    high = grid[np.argmax(levels)][3]
    low = grid[np.argmin(levels)][3]
    if mask:
        require(np.all(high < -80) and np.all(low > 80), "Uncovered patch at full flood or at low water")
    else:
        require(np.mean(low - high > 8) > 0.99, "Missing visible change across the tide")
    threshold = 0. if mask else (high + low) * 0.5
    min_wet = np.full(x.size, np.inf)
    max_dry = np.full(x.size, -np.inf)
    for (_, _, _, colour), sample in zip(grid, samples):
        local = sample[3] @ terms
        np.minimum(min_wet, local, out=min_wet, where=colour < threshold)
        np.maximum(max_dry, local, out=max_dry, where=colour > threshold)
    gap = max_dry - min_wet
    at = int(np.argmax(gap))
    # Visible colour can change a little before or after the coverage edge.
    # Allow a single colour step at the interpolated edge, not reversals
    # by metres as would occur if a tile reverted to a static coastline.
    limit = 0.10 if mask else 0.25
    print(f"Tide grid: {x.size} sites, {len(grid)*x.size} samples. "
          f"Peak reversal {max(0., gap[at]):.4f} m, {np.count_nonzero(gap > limit)} outside tolerance.")
    require(gap[at] <= limit, f"Water level reversed at pixel {xs[at%len(xs)]}, {ys[at//len(xs)]}")


def tide_mask(frames, samples):
    """Compare the actual red and blue water mask with the per-frame quadrupole."""
    from PIL import Image
    grid = []

    def products(lat, lon):
        lat, lon = map(math.radians, (lat, lon))
        x, y, z = math.cos(lat) * math.cos(lon), math.sin(lat), -math.cos(lat) * math.sin(lon)
        return x*x, y*y, z*z, x*y, y*z, z*x

    def height(tensor, basis):
        return sum(a*b for a, b in zip(tensor, basis))

    require(len(samples) == len(frames), "Missing waterline measurements")
    nadir = products(16.483, 38.784)
    confidence = []
    errors = []
    for i, (path, (jd, seed, level, tensor, detail)) in enumerate(zip(frames, samples)):
        require(seed == 8420868282144074771 and detail == 0., "Unexpected planet or active surface mesh")
        require(abs((jd - samples[0][0]) * 1440 - i) < 0.001, "Wrong tide film clock")
        require(abs(height(tensor, nadir) - level) < 0.00002, "Tide tensor disagrees with the camera")
        with Image.open(path) as im:
            points = bay_colours(im, 1.)
            grid.append(bay_grid(im))
        for site, (_, _, lat, lon, bed) in BAY_SITES.items():
            depth = height(tensor, products(lat, lon)) - bed
            confidence.append(abs(points[site]))
            if (depth > 0) != (points[site] < 0):
                errors.append((abs(depth), i, site))
    max_error = max(errors, default=(0., 0, ""))
    print(f"Measured {len(confidence)} points. {len(errors)} changes near the bank, worst {max_error}")
    require(sum(c > 80. for c in confidence) > 0.95 * len(confidence), "Missing diagnostic coverage")
    # The close survey is at a point. The 13 pixel area and
    # orbital mesh can straddle either side of a shallow edge.
    require(max_error[0] < 0.10, f"Wrong coast at {max_error[2]} in frame {max_error[1]}")
    bay_order(grid, samples, True)


def tide_film(frames, tide, samples):
    """Follow the measured slopes as the bay floods and drains over six hours."""
    from PIL import Image
    require(max(tide) > 31. and min(tide) < -18. and abs(tide[-1] + 13.5885) < 0.05,
            "Did not pass both tides and return to the six hour prediction")
    # Ordered by measured bed (m) in tidalplain, low to high.
    sites = ("anchorage", "neck", "flat", "lagoon", "inlet", "sandbar", "beach", "bluff")
    changes = []
    grid = []
    for i, path in enumerate(frames):
        with Image.open(path) as im:
            points = bay_colours(im, 1.)
            grid.append(bay_grid(im))
        require(len(points) == len(sites), "Bay left the frame")
        wet = [site for site in sites if points[site] < 14.]
        require(wet == list(sites[:len(wet)]), f"Water skipped a lower station at frame {i}: {wet}")
        if not changes or len(wet) != changes[-1]:
            changes.append(len(wet))
    # First high water, ebb, second high water, final ebb. A swapped
    # mask or a detail change can briefly reverse the monotonic order.
    expected = [6, 7, 8, *range(7, -1, -1), *range(1, 9), *range(7, -1, -1)]
    require(changes == expected, f"Unexpected tidal sequence: {changes}")
    print(f"Matched {len(frames) * len(sites)} site observations with {len(changes) - 1} waterline crossings.")
    bay_order(grid, samples, False)


def tidal_plain(folder, log):
    """A once split bay in A3. Compare the visible coast with close samples at the same locations."""
    from PIL import Image
    photos = stills(log)

    def value(shot, key):
        return float(photos[shot + ".png"].split(" " + key + " ")[1].split()[0])

    require(all("seed 8420868282144074771 " in state for state in photos.values()),
            "Did not return to the A3 tidal plain")
    require(value("u0", "tide") > 9.8 and value("ebb", "tide") < -13.0,
            "Missing high or falling tide")
    require(value("anchorage", "column") > 14. and value("neck", "column") > 9. and
            value("ebb", "column") == value("low", "column") == 0.,
            "Expected a flood across the neck and a dry anchorage at low water")
    require(sum(value(place, "column") > 0. for place in ("anchorage", "flat", "lagoon", "neck", "beach", "bluff", "inlet", "sandbar")) == 6,
            "The test needs six flooded sites and two above the tide")

    # Use the captured light itself. On this date the dry sediment is redder
    # than the flooded flats. The known land and water sites anchor a colour
    # threshold for each elevation. Avoid relying on exact RGB or exposure.
    matched = 0
    for i, height in enumerate([31.334, 23.6, 17.6, 48., 28., 12.]):
        with Image.open(folder / f"u{i}.png") as im:
            scale = (31.334 - 0.01) / (height - 0.01)
            points = bay_colours(im, scale)
            if "beach" not in points:
                continue
            gap = points["beach"] - points["anchorage"]
            require(gap > 24, f"No visible water and sand contrast at {height} km")
            cutoff = points["anchorage"] + gap * 0.53
            for place, colour in points.items():
                require((colour < cutoff) == (value(place, "column") > 0.),
                        f"{place} disagrees with the measured shore from {height} km")
                matched += 1
    require(matched >= 24, "Too few projected shoreline sites")
    print(f"Shoreline matched the measured water column at {matched} projected sites.")


def sea_pixels(path):
    """Share of the clear blue study area on a fixed fair weather route."""
    from PIL import Image, ImageChops
    with Image.open(path) as im:
        view = im.convert("RGB").resize((256, 128)).crop((12, 12, 244, 95))
        blue = ImageChops.subtract(view.getchannel("B"), view.getchannel("R"))
        return sum(blue.histogram()[19:]) / (blue.width * blue.height)


def png_size(path, expected):
    with path.open("rb") as f:
        header = f.read(24)
    require(header[:8] == b"\x89PNG\r\n\x1a\n" and header[12:16] == b"IHDR", f"Bad capture {path}")
    w, h = int.from_bytes(header[16:20], "big"), int.from_bytes(header[20:24], "big")
    require(w > 1 and h > 1, f"Empty {w}x{h} capture at {path}. Check for a minimized window")
    if expected:
        require(f"{w}x{h}" == expected, f"Expected {expected} pixels at {path}. Got {w}x{h}")


# Bevy emits an uppercase level. The word in "terrain error -0.0005 m"
# is a signed measurement at INFO level, even when the player is grounded.
LOG_FAILURE = re.compile(
    r"(?-i:\bERROR\b)|^\s*error\b|panicked at|validation error|device lost"
    r"|target not found|star not found|unknown command|ocean seek: no "
    r"|failed to compile shader|ocean: cannot create|ocean audio: capture missed"
    r"|ocean glide: need|no such command|could not open recording|duplicate render target for screenshot",
    re.I,
)


def check_footing(log, count):
    # Match the stationary landing limits in the snow walk. A grounded
    # player can still be standing on an old copy of the terrain.
    points = re.findall(r"snow: hull grounded (\w+) gap ([-.\d]+) m, "
                        r"support above centre [-.\d]+ m, terrain error ([-.\d]+) m", log)
    require(len(points) == count, f"Expected {count} contacts with the ground, got {len(points)}")
    for grounded, gap, error in points:
        require(grounded == "true" and abs(float(gap)) < 0.01 and abs(float(error)) < 0.05,
                f"Player and terrain disagree. Grounded {grounded}, gap {gap} m, height error {error} m")


def check_transfers(log):
    visits = log.split("command: select ")[1:]
    planets = ("Earth", "Mars", "Titan", "Kepler-1415 b", "Earth")
    require([v.splitlines()[0] for v in visits] == list(planets), "Unexpected travel order")
    for body, visit, count in zip(planets, visits, (2, 3, 2, 1, 1)):
        checks = visit.split("command: sbx where")[1:]
        require(len(checks) == count and all(f"where: on {body} at " in s for s in checks),
                f"Player did not reach {body}")
        require(all("water player: health 100" in s for s in checks), f"Health changed on {body}")
        if body in ("Mars", "Kepler-1415 b"):
            check_footing(visit, count)
            require(all("water: dry" in s and "ocean audio: depth" not in s for s in checks)
                    and "silent, cleared water voices" in visit,
                    f"Water or audio followed the player to {body}")
            mode = "none" if body == "Mars" else "terrain"
            require(re.search(r"lava source: " + re.escape(body) + r" K .*? mode " + mode + r" ", log),
                    f"Unexpected lava source for {body}")
            continue

        # Look at the player after landing. The previous body can be active
        # while the camera is travelling or a new height tile is streaming.
        swimmers = []
        for reading in checks:
            player = re.search(r"water: swim true .*?eye ([-.\d]+) m .*?pressure ([.\d]+) Pa", reading)
            mixture = re.search(r"dev: ocean: Some.*? water ([.\d]+) hc ([.\d]+)", reading)
            require(player and mixture, f"Missing swim or composition on {body}")
            amount = float(mixture.group(1 if body == "Earth" else 2))
            require(amount > 0.9, f"Wrong liquid after arrival on {body}")
            fluid = re.search(r"dev: ocean: Some.*? g ([.\d]+) K \S+ rho ([.\d]+)", reading)
            require(fluid, f"Missing gravity or density on {body}")
            depth, pressure = map(float, player.groups())
            gravity, density = map(float, fluid.groups())
            swimmers.append((depth, pressure, max(0., depth) * density * gravity))
        require("ocean audio: depth" in visit, f"Sound failed to resume on {body}")
        if len(swimmers) == 2:
            (top, surface, start), (bottom, pressure, end) = swimmers
            require(top < 0.4 and bottom > 1.0 and pressure > surface,
                    f"No dive or pressure increase on {body}")
            require(math.isclose(pressure - surface, end - start, rel_tol=0.01),
                    f"Pressure rise disagrees with density, gravity and depth on {body}")
            print(f"{body} dive {bottom:.2f} m, pressure increase {pressure - surface:.1f} Pa")


def check(folder, name, route, size=None):
    log = (folder / "end.png.log").read_text(encoding="utf8", errors="replace")
    for line in log.splitlines():
        if LOG_FAILURE.search(line):
            require(False, line[:260])
    # Base slots cover the active contacts, 48 crests, 96 detached
    # sources and 16 wet shot chords. A further 96 groups are shared.
    for emitters, batches in re.findall(r"emitters (\d+) batches (\d+)", log):
        require(int(emitters) <= 208 and int(emitters) <= int(batches) <= 304,
                "Spray allocator exceeded its fixed budget")
    files = ["end.png"] + re.findall(r"shot @D@/([^;]+\.png)", route)
    for path in files:
        png_size(folder / path, size)
    states = [line.partition("dev: ocean: ")[2] for line in log.splitlines() if "dev: ocean: Some" in line]
    require(states, "No active ocean telemetry in log")
    for s in states:
        # Missing terrain during a jump is represented by bed NaN only.
        require(not re.search(r"\b(nan|inf)\b", s.replace("bed NaN", ""), re.I), "Invalid sample " + s)
    field = "\n".join(states)
    columns = samples(field, r"column ([\d.]+)")
    require(max(columns) > 0, "Did not reach liquid")
    waves = samples(field, r"Hs ([\d.]+)")
    tide = samples(field, r"tide ([-\d.]+)")
    eye = samples(field, r"eye ([-\d.]+)")
    if name in ("measure", "pole", "polarwind", "polarice", "dateline", "face", "spindrift", "wade", "impact", "canyon", "cone", "titan", "cycle", "rollers", "clap", "camera"):
        gpu_samples(log, name)
    if name in ("performance", "live", "flyby", "endurance"):
        data = (folder / "frame.perf").read_text(encoding="utf8")
        scenes = {
            "performance": ("sea", "submerged", "beach", "orbit", "dry"),
            "live": ("clear", "gale", "reef", "submerged", "ice"),
            "flyby": ("coast_wake", "mach_wake", "side_wake"),
            "endurance": tuple(f"{scene}{lap}" for lap in range(1, 5)
                               for scene in ("clear", "storm", "reef", "dive", "ice")),
        }[name]
        if name == "endurance":
            require(log.count("ocean glide: complete") == 8, "Missed a storm pass or dive")
            require(min(eye) < -1. and max(waves) > 14., "Missing submergence or storm")
            require(sum(samples(data, r"\tframes (\d+)")) >= 13000, "Short endurance run")
            require(len(samples(data, r"\t[^\t\n]*private (\d+) MB")) == 20, "Missing memory samples")
            # Compare the same final ice view after each visit. Geometry and
            # streaming vary, so print the counts instead of guessing a leak.
            for line in data.splitlines():
                fields = line.split("\t")
                if fields[0].startswith("ice"):
                    report = [item for item in fields if item.startswith(("ram ", "wgpu ", "gpu_images "))]
                    require(len(report) == 3, "Missing graphics resource counts")
                    print(fields[0], *report)
        if name == "flyby":
            require(re.search(r"hero: on true .+? 5[6-9][0-9]\.\d+ m/s", log), "Missed high speed pass")
            require(any(x == 48 for x in samples(log, r"ocean spray: active (\d+)")), "Wake never filled")
        for scene in scenes:
            require(re.search("^" + scene + r"\s+frames", data, re.M), f"Missing timing block {scene}")
        require(len(samples(data, r"p99 ([\d.]+)")) >= len(scenes), "Missing percentile timings")
    elif name in ("forecast", "shorttide", "longtide", "titaninfo", "worldinfo"):
        check_forecast(log, name, states)
    elif name == "phases":
        photos = stills(log)

        def at(shot, key):
            return float(photos[shot + ".png"].split(" " + key + " ")[1].split()[0])

        # Compare the stable climate with each catalog or procedural world's
        # own thermal solution. Generation temperatures are not local readings.
        for shot, expected, seed in (
                ("earth", 283.6, 10747332214029113303), ("titan", 94.7, 11105023264623543033),
                ("sea", 225.6, 6572139803711210832), ("coast", 313.0, 13490369682146741336)):
            require(f" seed {seed} " in photos[shot + ".png"], "Wrong body at " + shot)
            require(abs(at(shot, "mean_k") - expected) < 1.0, "Unexpected reference climate on " + shot)
            require(at(shot, "column") > 5 and at(shot, "freeze_k") < at(shot, "boil_k"),
                    "Missing liquid inventory or phase data on " + shot)
            print(shot, "mean", at(shot, "mean_k"), "K, local", at(shot, "K"), "K, ice", at(shot, "ice"))
        for shot in ("earth", "titan", "coast"):
            require(at(shot, "freeze_k") < at(shot, "K") < at(shot, "boil_k")
                    and at(shot, "ice") < 0.01 and at(shot, "gas") < 0.01, "Expected open water on " + shot)
        require(at("titan", "hc") > 0.90 and at("earth", "water") > 0.96, "Wrong solvent")
        require(at("coast", "K") < 340 and at("coast", "water") > 0.95, "Hot generation step leaked into the coast")
        for shot in ("sea", "low"):
            require(at(shot, "K") < at(shot, "freeze_k") - 10 and at(shot, "ice") > 0.99
                    and at(shot, "Hs") < 0.001, "Liquid gravity waves on a solid sheet")
        require(at("sea", "eye") > 200 and abs(at("low", "eye") - 3) < 0.1, "Ice height follow failed")
        for shot in ("rock", "rim", "vent"):
            require(at(shot, "bed") > 1000 and at(shot, "column") == 0, "Dry terrain covered by an ocean")
    elif name == "nightsea":
        require("seed 10747332214029113303 " in field and min(eye) < -1 and max(eye) > 21
                and max(columns) > 4000, "Missed the deep Earth ocean or the dive")
        for shot in ("earth", "low", "high", "under", "cloud", "air", "dusk"):
            require(max(surface_light(folder, shot).mean) < 26, "Seafloor data glows at night in " + shot)
        day = surface_light(folder, "day")
        eve = surface_light(folder, "eve")
        require(day.mean[2] > day.mean[0] + 25 and day.stddev[0] > 10,
                "The blue water and daylight reflections are missing")
        require(eve.mean[0] > eve.mean[2] + 1 and eve.stddev[0] > 1 and max(eve.mean) < 40,
                "Missing warm twilight on the moving surface")
        print("Lower half mean RGB at night, in daylight and at dusk",
              *([round(x, 1) for x in v.mean] for v in (surface_light(folder, "earth"), day, eve)))
    elif name == "channel":
        h = samples(log, r"ocean frame: \d+ .+? eye ([-\d.]+)")
        record = frame_samples(log)
        require(len(record) == len(h) == 276 and all(row[1] == 8420868282144074771 for row in record),
                "Lost the A3 neck during the live dive")
        require("command: ocean wind" not in log and "command: ocean kelvin" not in log
                and 9.1 < (record[-1][0] - record[0][0]) * 86400. < 9.25, "Frozen clock or weather override")
        require(record[-1][2] > record[0][2] + .02 and min(row[2] for row in record) > 9.,
                "The A3 tide did not advance")
        require(h[0] > 1 and h[-1] > .8 and min(h) < -1.85 and log.count("ocean glide: complete") == 3,
                "Missed the A3 dive or return to air")
        require(max(abs(a - b) for a, b in zip(h, h[1:])) < .24 and min(samples(
            log.partition("command: ocean sequence ")[2], r"column ([\d.]+)")) > 8,
                "Abrupt lens crossing or the tide moved off the neck")
        pressure = samples(field, r"pressure ([\d.]+)")
        require(max(pressure) - min(pressure) > 18000, "No hydrostatic pressure on the A3 dive")
    elif name == "glitter":
        point = stills(log)["spec.png"]
        # The shore command follows the closest flooded edge in the
        # loaded mesh. The chosen triangle varies with resolution.
        lat, lon = map(float, re.search(r"lat ([-\d.]+) lon ([-\d.]+)", point).groups())
        require("seed 8930692041496842209 " in point and "ocean seek: shore" in log
                and abs(lat + 43.458) < .007 and abs(lon - 50.636) < .009
                and abs(float(point.split(" bed ")[1].split()[0]) -
                        float(point.split(" tide ")[1].split()[0])) < .40
                and 2.31 < float(point.split(" eye ")[1].split()[0]) < 2.39,
                "Did not reach the low sun view on the generated coast")
        peaks, detail = glint_spectrum(folder / "spec.png")
        if size in ("1680x840", "3440x1440"):
            require(max(peaks) < .048, "Strong repeating pattern on the water")
            require(min(detail) > 1.75 and detail[0] > 4., "Filter erased visible short waves")
        rows = frame_samples(log)
        require(len(rows) == 144 and all(r[1] == 8930692041496842209 for r in rows)
                and "ocean glide: complete" in log and (rows[-1][0] - rows[0][0]) * 86400. > 4.7,
                "No live flight across the sun path")
    elif name == "solvent":
        from PIL import Image, ImageStat
        photos = stills(log)
        def value(label, field):
            return float(photos[label + ".png"].split(" " + field + " ")[1].split()[0])

        # Independent of the standing liquid, neither body has a frozen
        # water reservoir. Sample the same substrate from 1.8 km and on foot.
        sites = ("valley", "line", "peak", "warm")
        check_footing(log, len(sites))
        rows = re.findall(r"snow: sample .*?water ice ([\d.]+) kg/m2, solvent frost (\w+).*?powder ([\d.]+)", log)
        require(len(rows) == len(sites) and all(float(ice) == 0.0 and active == "true"
                                                for ice, active, _ in rows),
                "Unexpected water snow or missing ground contact")
        powder = [float(row[2]) for row in rows]
        print("Condensate frost from the valley to the peak, then the second world", powder)
        require(powder[0] < .04 and .04 < powder[1] < .97 and powder[2] > .95 and powder[3] < .04,
                "No stable frost line in the actual collision grid")
        require(value("shallows", "column") > 0. and .2 < value("crust", "ice") < .99,
                "Missing partial freeze over the polar lake")
        for label in sites:
            seed = "1335072008753197963" if label == "warm" else "8637771541074755"
            for suffix in ("air", ""):
                shot = label + suffix
                require("seed " + seed + " " in photos[shot + ".png"] and
                        value(shot, "water") == 0. and 197. < value(shot, "freeze_k") < 198.,
                        "Wrong solvent at " + shot)
            require(abs(value(label, "bed") - value(label + "air", "bed")) < 5.,
                    "Ground changed during descent at " + label)
        require(value("valley", "bed") < 1000. < value("line", "bed") < 3500. < value("peak", "bed"),
                "Missed the low, boundary or high terrain")
        for suffix in ("air", ""):
            light = []
            for label in sites:
                with Image.open(folder / (label + suffix + ".png")) as im:
                    w, h = im.size
                    field = im.convert("RGB").crop((w // 4, h // 4, 3 * w // 4, 3 * h // 4))
                    light.append(sum(ImageStat.Stat(field).mean) / 3.)
            print("Surface brightness", suffix or "boots", " ".join(f"{v:.1f}" for v in light))
            require(light[2] > light[0] + 42. and light[2] > light[3] + 24.,
                    "Bare terrain and powder have the same appearance at " + (suffix or "the ground"))
    elif name == "snowline":
        check_footing(log, 1)
        from PIL import Image, ImageStat

        photos = stills(log)
        require(all("seed 6572139803711210832 " in state and "ice 1.000 " in state
                    and abs(float(state.split(" mean_k ")[1].split()[0]) - 225.55) < .8
                    for state in photos.values()), "Unexpected thermal state on TRAPPIST-1 d")
        # Identical low latitude snow in the ochre light of the same star.
        # A terrain generation temperature of 304 K exposed orange rock
        # at distance while the walking snow grid used 226 K.
        ratios = []
        for view in ("snow6000", "snow1650", "snow350", "snow45", "boot"):
            with Image.open(folder / (view + ".png")) as im:
                w, h = im.size
                centre = im.crop((w // 4, h // 4, 3 * w // 4, 3 * h // 4))
                r, _, b = ImageStat.Stat(centre.convert("RGB")).mean
                ratios.append(b / max(1., r))
        print("TRAPPIST-1 d, snow blue to red ratios", " ".join(f"{r:.3f}" for r in ratios))
        require(min(ratios) > .54 and max(ratios) - min(ratios) < .07,
                "Distant and walking snow use different surface climates")
        require("command: sbx where" in log and "snow: sample kind" in log
                and re.search(r"snow: sample kind .*?mean 225\.[56] K.*?powder (?:0\.9|1\.)", log)
                and max(columns) > 10.,
                "Missing thermal reference, player contact or ocean ice")
    elif name == "orbital":
        require("seed 8420868282144074771 " in field, "Missed the A3 system")
        telescope(folder)
    elif name == "drying":
        from PIL import Image, ImageStat
        photos = stills(log)

        def reading(shot, key):
            return float(photos[shot + ".png"].split(" " + key + " ")[1].split()[0])

        def light(shot):
            # Sample the same exposed bank, left of the mid-channel line.
            with Image.open(folder / (shot + ".png")) as im:
                w, h = im.size
                crop = im.convert("RGB").crop((w // 12, h // 4, w // 3, 3 * h // 4))
                r, g, b = ImageStat.Stat(crop).mean
                return 0.2126 * r + 0.7152 * g + 0.0722 * b

        require("seed 8420868282144074771 " in field and reading("covered", "column") > 9.,
                "Did not begin over the flooded land bridge")
        for shot in ("new", "old", "exposed", "again"):
            require(reading(shot, "column") == 0. and reading(shot, "flood_m") > 20.
                    and abs(reading(shot, "tide") - reading("new", "tide")) < 0.014,
                    f"Missing the exposed bank at matching tide on {shot}")
        require(0.04 < reading("new", "pore_m") < 0.25 and 3600. < reading("new", "dry_half_s") < 12500.,
                "Implausible capillary fringe or drying time")
        early, late, other, rewind = (light(key) for key in ("new", "old", "exposed", "again"))
        print(f"Bank brightness at the same tide. Fresh {early:.2f}, after 88 minutes {late:.2f}, "
              f"fresh again {other:.2f}, rewind {rewind:.2f}.")
        require(late - max(early, other) > 1.5 and abs(rewind - early) < 0.35,
                "Missing exposure history, drainage or reproducibility on time reversal")
    elif name == "tidalplain":
        tidal_plain(folder, log)
    elif name in ("bayzoom", "baylanding"):
        require("seed 8420868282144074771 " in field, "Missed A3")
        if name == "bayzoom":
            require(log.count("ocean glide: complete") == 2, "Did not complete both zooms")
        else:
            photos = stills(log)

            def reading(shot, key):
                return float(photos[shot + ".png"].split(" " + key + " ")[1].split()[0])

            require("shore: no coast" not in log and 1. < reading("edge", "eye") < 5.,
                    "Shore camera missed the tide")
            require(0.04 < reading("neck", "eye") < 0.35 and reading("sunk", "eye") < -1.
                    and reading("sunk", "column") > 8., "Dry or unplayable flooded neck")
            require(reading("bottom", "column") == 0. and reading("bottom", "tide") < -10.
                    and "water: dry" in log.partition("date 2026-12-23 21:18:18")[2],
                    "Emergent land remained wet")
            after = log.partition("command: date 2026-12-23 21:18:18")[2]
            fall = samples(after, r"clock jump moved swimmer ([-\d.]+) m")
            health = re.findall(r"water player: health (\d+) grounded (\w+)", log)
            require(len(fall) == 1 and -10. < fall[0] < -5. and len(health) >= 3
                    and health[0][0] == health[-1][0] == "100" and health[-1][1] == "true",
                    "Clock jump left the swimmer falling or caused impact damage")
    elif name in ("icebreak", "icewalk", "icefall", "icerock"):
        photos = stills(log)
        require(any("ice 1.000" in s and "holes 1" in s for s in states),
                "Strong hit did not break through consolidated ice")
        opened = re.findall(r"ocean fracture: radius ([\d.]+) m plate ([\d.]+) m", log)
        require(len(opened) == 1 and float(opened[0][0]) > 2. and float(opened[0][1]) > 0.4,
                "Missing impact or duplicate fracture event")
        if name == "icerock":
            gpu_samples(log, name)
            after = log.partition("command: sbx spawn wood_crate001a")[2]
            levels = samples(after, r"dev: ocean: Some.*? level ([-\d.]+)")
            crate = samples(after, r"WoodCrate centre depth .*? vertical ([-\d.]+)")
            require(len(levels) >= 30 and len(crate) >= 30, "Missing floating crate measurements")
            require(max(levels) - min(levels) > 0.04 and max(levels[-6:]) - min(levels[-6:]) < 0.023,
                    "Expected a decaying wave in the opening")
            require(min(crate[5:16]) < -0.007 and max(crate[5:16]) > 0.008 and abs(crate[-1]) < 0.004,
                    "The hull did not follow the water or settle")
            require("opening true" in photos["rest.png"], "The raft hit solid ice")
            print(f"Open surface range {100. * (max(levels) - min(levels)):.2f} cm, "
                  f"crate velocity {min(crate[5:16]):.3f} to {max(crate[5:16]):.3f} m/s")
        elif name == "icefall":
            require(re.search(r"ocean contact: Entry speed 4[0-9][0-9]", log),
                    "Missing fast powered dive")
        elif name == "icewalk":
            require("holes 0" in photos["tap.png"] and "opening true" in photos["rest.png"],
                    "Low and high energy contacts did not separate")
            require("opening true" in photos["below.png"] and "opening true" in photos["back.png"],
                    "Swimmer did not stay in the opening")
            require(min(eye) < -1. and 0.05 < float(photos["back.png"].split("eye ")[1].split()[0]) < 0.3,
                    "Could not dive through and return to the opening")
            require(any("swim true" in l for l in log.split("command: ocean impact 460 ", 1)[-1].splitlines()),
                    "The collision grid stayed closed")
        elif name == "icebreak":
            gpu_samples(log, name)
            require("holes 0" in photos["pre.png"] and "holes 1" in photos["hit.png"] and
                    "holes 1" in photos["below.png"] and "holes 0" in photos["melt.png"],
                    "Break and thaw sequence is wrong")
    elif name == "measure":
        require("ocean glide: complete" in log and min(waves) < 1. and max(waves) > 18.,
                "Missing calm water, gale or storm glide")
    elif name in ("pole", "polarwind", "polarice", "dateline", "face"):
        require("ocean glide: complete" in log, "Interrupted surface crossing")
        lat = samples(field, r"lat ([-\d.]+)")
        lon = samples(field, r"lon ([-\d.]+)")
        if name in ("pole", "polarwind", "polarice"):
            require(max(lat) >= 89.99997 and max(lon) - min(lon) > 165.,
                    "Did not cross the geographic pole")
            if name == "polarwind":
                require(max(waves) >= 3. and "wind 16.400" in field, "Missing strong polar wind")
            if name == "polarice":
                require(any(0.1 < x < 0.95 for x in samples(field, r"ice ([\d.]+)")), "No moving pack ice")
        elif name == "dateline":
            require(max(lon) > 179.999 and min(lon) < -179.999, "Did not wrap the date line")
        else:
            require(min(lon) < -135.00005 and max(lon) > -134.99995 and max(map(abs, lat)) < 20.,
                    "Did not cross the cube edge")
    elif name in ("climb", "altitude"):
        upper = 8800 if name == "altitude" else 8000
        require(min(eye) < 110 and max(eye) > upper, "Missed part of the ascent")
        require(max(waves) > 3 and len(files) >= 7, "Missing aerial wave coverage")
    elif name == "spindrift":
        before, _, after = log.partition("command: ocean wind 5.5 16")
        tau = samples(before, r" spume ([\d.]+)")
        final = samples(after, r" spume ([\d.]+)")
        peak = samples(before, r" maximum ([\d.]+)")
        crests = samples(before, r" batches \d+ crests (\d+)")
        require(crests and 12 <= max(crests) <= 48, "Missing or unbounded spray from breaking waves")
        require(len(tau) >= 20 and max(waves) > 18., "Missing sustained high wind")
        require(sum(t > 1e-5 for t in tau) >= 8 and max(peak) > 0.002,
                "Fine spray did not leave the breaking crests")
        require(len(final) >= 16 and max(final[-8:]) < 1e-5, "Spray remained after the wind fell")
        print(f"Spindrift optical depth up to {max(peak):.5f}, after {max(final[-8:]):.6f}")
    elif name == "incoming":
        # Read the state attached to each requested screenshot after the
        # terrain settles. During a jump an unloaded ray may still be dry.
        def at_shot(file):
            part = re.split(r"command: shot [^\n]*/" + re.escape(file) + r"\.png", log)
            require(len(part) == 2, "Missing swell sample " + file)
            sample = part[0].rsplit("dev: ocean: Some", 1)[-1].splitlines()[0]
            return {k: float(sample.split(" " + k + " ")[-1].split()[0])
                    for k in ("arriving", "age_h", "path_km", "wind", "Hs", "bearing", "coherence")}

        reference = at_shot("north")
        series = [at_shot(f"d{i}") for i in range(14, 21)]
        heights = [row["arriving"] for row in series]
        require(min(heights) > 0.1 and max(heights) > 1.5 * min(heights), "No historical forcing")
        require(all(0 < x["age_h"] < 150 and 254 < x["path_km"] <= 1091
                    and 0 <= x["coherence"] <= 1 and x["wind"] == 0 for x in series),
                "Source, travel time or calm sea missing")
        for file in ("d17", "east", "west", "calm"):
            row = at_shot(file)
            require(abs(row["arriving"] - reference["arriving"]) < 0.005
                    and abs(row["age_h"] - reference["age_h"]) < 0.05
                    and abs(row["bearing"] - reference["bearing"]) < 0.2,
                    "Local override or time jump lost the incoming train")
            if file in ("east", "west"):
                require(row["wind"] == 18 and row["Hs"] > reference["Hs"] * 1.5, "Missing local sea")
            else:
                require(abs(row["Hs"] - reference["Hs"]) < 0.01, "Swell did not repeat")
    elif name == "tides":
        require(max(tide) - min(tide) > 0.45, "Lunar and solar day sample has little variation")
        require(abs(tide[0] - tide[-1]) < 0.005, "Tide failed to repeat")
    elif name == "orbit":
        require(max(tide) - min(tide) > 3.0, "No change across Titan orbit")
        require(max(samples(field, r"permanent ([\d.]+)")) > 90, "Missed permanent component")
        require(abs(tide[0] - tide[-1]) < 0.005, "Orbit failed to repeat")
    elif name == "titan":
        polar = [s for s in states if "hc 0.95" in s and "wind 1.700 " in s]
        heights = samples("\n".join(polar), r"Hs ([\d.]+)")
        require(heights and max(heights) > 1.5 * min(heights), "Fetch did not respond to wind reversal")
        length = samples("\n".join(polar), r"fetch ([\d.]+)")
        require(min(length) < 500 and max(length) > 50000, "Unexpected reach of Titan wind")
    elif name == "coast":
        require("coast true" in field, "No active coastal grid")
        require(sea_pixels(folder / "wade.png") > 0.9, "Street furniture or buildings in the sea")
    elif name == "shelf":
        from PIL import Image, ImageStat
        require(max(columns) > 185. and max(eye) > 1.5e6, "Missing the deep basin or orbit view")
        # The west shore of Tahoe should retain both its mapped lake and dry land.
        with Image.open(folder / "upland.png") as im:
            patch = im.convert("RGB").resize((200, 100))
            forest = ImageStat.Stat(patch.crop((12, 24, 56, 80))).mean
            lake = ImageStat.Stat(patch.crop((155, 12, 186, 45))).mean
            require(lake[2] - lake[0] > forest[2] - forest[0] + 26, "Lost the elevated lake shore")
        # The offshore side of the 12 m contour used to expose the brown
        # ground. Both sides of that contour should have deep blue water.
        with Image.open(folder / "inlet4.png") as im:
            patch = im.convert("RGB").resize((200, 100))
            for y in (9, 25, 46):
                r, _, b = ImageStat.Stat(patch.crop((100, y, 116, y+8))).mean
                require(b - r > 86., "False coastline or visible shelf boundary")
    elif name == "harbour":
        from PIL import Image, ImageChops
        # Look for street and window contrast in both Manhattan frames.
        for shot in ("city", "night"):
            with Image.open(folder / (shot + ".png")) as im:
                lum = im.convert("L").resize((256, 128)).crop((12, 12, 244, 95))
                edges = ImageChops.difference(lum, ImageChops.offset(lum, 1, 0))
                require(sum(edges.histogram()[16:]) > 0.07 * lum.width * lum.height,
                        f"Lost the dry city at {shot}")
        require(sea_pixels(folder / "bay.png") > 0.94, "The Seychelles inlet contains buildings")
    elif name == "transfer":
        check_transfers(log)
    elif name == "walk":
        eyes = samples(log, r"water: swim true feet [\d.\-]+ m eye ([\d.\-]+)")
        require(eyes and max(eyes) > 1.5 and min(eyes) < 0, "Missing dive or return")
        require(max(samples(log, r"water: swim true.*?pressure ([\d.]+)")) > 115000., "Pressure did not rise")
        for label in ("WoodCrate", "MetalBarrel"):
            require(any(0.01 < x < 0.85 for x in samples(log, label + r" centre depth \S+ m immersed ([\d.]+)")),
                    f"{label} did not float")
        require(any(x > 6 for x in samples(log, r"Concrete centre depth ([\d.]+)")), "Sinker did not sink")
        require(re.search(r"hits [1-9]", field), "No water impact from sandbox")
    elif name in ("wood", "mineral", "drift", "delta"):
        # A floating prop displaces its own mass. The same test hulls
        # have effective bulk densities of 69 and 160 kg per cubic metre.
        # Sample the tail, past the placement splash, allowing for waves.
        origin, limits = {
            "wood": ("Earth", (1000, 1050)),
            "mineral": ("RS 8514-928-8-5794231-235 3", (1120, 1200)),
            "drift": ("Titan", (585, 695)),
            "delta": ("RS 8514-928-8-5906586-2 4.4", (420, 535)),
        }[name]
        rho = samples(field, r"rho ([\d.]+)")[-1]
        require(f"sandbox: set down on {origin} at" in log and limits[0] < rho < limits[1],
                "Player landed on the wrong world or liquid")
        depths = samples(log, r"water: swim true .*?eye ([-\d.]+)")
        require(len(depths) >= 8 and depths[0] < .25 and depths[-1] < .25 and max(depths) > 1.,
                "Did not start at the surface, dive and come back")
        for label, expected in [("WoodCrate", 69.), ("MetalBarrel", 160.)]:
            fractions = samples(log, label + r" centre depth \S+ m immersed ([\d.]+)")[-4:]
            require(len(fractions) == 4, "Missing buoyancy readings " + label)
            bulk = sum(fractions) * rho / 4
            print(f"{label} displaced {bulk:.1f} kg per cubic metre of hull")
            require(abs(bulk - expected) < 0.19 * expected, "Incorrect flotation " + label)
        require(max(samples(log, r"Concrete centre depth ([\d.]+)") or [0.]) > 3.,
                "Concrete did not sink")
    elif name == "dunk":
        player = re.findall(r"ocean contact: (\S+) speed (\S+) radial (\S+) mass 79[.]", log)
        require(len(player) == 1 and player[0][0] == "Entry" and float(player[0][2]) < -2.,
                "Free fall did not produce exactly one entry")
        depths = samples(log, r"water: swim true .*?eye ([-\d.]+)")
        require(depths and max(depths) > 1. and depths[-1] < 0., "Missing recovery from fall")
    elif name == "wade":
        require(re.search(r"water: dry.*?water: swim false.*?water: swim true.*?water: dry", log, re.S),
                "Missing dry, wade, swim and exit sequence")
        require(any(0.15 < d < 1.1 for d in samples(log, r"water: swim false feet ([-\d.]+)")),
                "No wading depth")
        require(log.count("water input: forward 1.00 side 0.00 dive true") >= 5,
                "Lost held swim or dive control")
        require(max(samples(log, r"water: swim true .*?eye ([-\d.]+)")) > 1., "Missing diagonal dive")
    elif name == "freeze":
        ice = samples(log, r"water: solid ice ([-\d.]+)")
        require(any(abs(z) < 0.05 for z in ice), "Missing ice support above")
        require(any(z < -1.3 for z in ice), "Missing ice ceiling below")
        require("ice 0.000 " in states[-1], "Ice failed to thaw")
    elif name == "survey":
        require("ocean seek: shore" in log and "ocean seek: sea" in log, "No loaded coast and sea")
        require("RS 8514-1792-4-961-139 3" in log and any("g 4.889 " in s for s in states),
                "Wrong procedural star or planet")
        require(min(eye) < -1.0, "No dive on the generated world")
    elif name == "cycle":
        points = [s for s in states if "g 4.889 " in s and "lat -14.6700" in s]
        require(len(points) >= 3 and len({s.split(" seed ")[1].split()[0] for s in points}) == 1,
                "Missing procedural body or inconsistent generation")
        levels = samples("\n".join(points), r"tide ([-\d.]+)")
        require(max(levels) - min(levels) > 5.0, "Missing binary tide")
    elif name in ("impact", "cone", "wake", "dive"):
        rings = samples(field, r"rings (\d+)")
        require(max(rings) >= (12 if name == "wake" else 1), "Missing pressure packets")
        if name in ("wake", "cone"):
            require("hero cruise 580" in log and max(samples(field, r"fresh_wake (\d+)")) > 10,
                    "No new leading wake packets at high speed")
        if name == "dive":
            require("ice 1.000" in states[-1], "Did not reach frozen sea")
            require(any(v > 200 for v in samples(log, r"Splash \{[^}]*?speed: ([\d.]+)")), "No fast impact")
    elif name == "skate":
        require('trick "Ollie"' in log, "No ollie")
    elif name == "tidaldock":
        require("A3 at 16.464" in log and "water: swim true" in log and max(columns) > 9.,
                "Did not walk into deep water on the flooded A3 neck")
        places = re.findall(r"sidewinder: spawned at [\d.-]+ [\d.-]+ ([\d.-]+) m in the sandbox's frame, ([\d.]+) m away", log)
        require(len(places) == 1 and abs(float(places[0][0])) < 0.65 and 17. <= float(places[0][1]) < 20.,
                "The ship did not start on the local waterline")
        feet = samples(log, r"sidewinder: foot \d+ at [^\n]*?\(model\): ([\d.-]+) m over the field")
        submerged = samples(log, r"water: prop \d+ Metal centre depth [\d.-]+ m immersed ([\d.]+)")
        require(len(feet) >= 6 and min(feet) > 6. and max(feet) < 12.
                and submerged and 0. < max(submerged) < 0.25, "The ship did not float clear of the bank")
    elif name == "ship":
        require("sw board" in log and "sw feet" in log and "sidewinder: touchdown" in log.lower()
                and "sidewinder: foot 2" in log.lower() and max(samples(field, r"rings (\d+)")) > 2,
                "Missing Sidewinder sequence")
    elif name == "steam":
        require(max(samples(field, r"gas ([\d.]+)")) > 0.99 and min(eye) < -42.,
                "Missing deep water or phase transition")
        hot = "\n".join(s for s in states if "gas 1.000" in s)
        require(any(h > 0.05 for h in samples(hot, r"Hs ([\d.]+)")), "Boiling stopped the surface")
    elif name == "storms":
        require(max(waves) > 4. and max(samples(field, r"storm ([\d.]+)")) > 0.4, "Weather did not build seas")
        require("ocean wind" not in route, "The storm route needs actual weather")
    elif name == "onshore":
        require("coast true" in field and max(samples(field, r"wetness ([\d.]+)")) > 0.05, "No wet shore")
        require(max(waves) > 1., "No incoming swell")
    elif name == "crossing":
        require("ocean glide: complete" in log and min(eye) < -0.12 and max(eye) > 0.1,
                "Did not pass through the interface")
    elif name == "ribbon":
        # With no shots in this flight the 16 chord slots remain free.
        flights = samples(log, r"detached (\d+)")
        batches = samples(log, r"emitters (\d+)")
        require(flights and 38 <= max(flights) <= 96, "Missing detached spray or over budget")
        require(batches and 62 <= max(batches) <= 192, "Unexpected emitter count")
        require(max(samples(log, r"emitters \d+ batches (\d+)")) <= 288, "Exceeded spray batch budget")
    elif name == "reefglide":
        require(log.count("ocean glide: complete") == 3 and min(eye) < -1.6 and eye[-1] > .75,
                "Shallow dive missed the interface")
        require(max(samples(field, r"pressure ([\d.]+)")) > 115000., "No increase in pressure")
    elif name == "northpacific":
        require("ocean glide: complete" in log and max(samples(field, r"storm ([\d.]+)")) > .4
                and max(waves) > 6. and "command: ocean wind" not in log, "Missing natural storm")
    elif name in ("westerly", "windward", "suntrack"):
        minimum = {"westerly": 9., "windward": 4., "suntrack": 1.}[name]
        require("ocean glide: complete" in log and max(waves) > minimum, "Incomplete ocean flight")
    elif name == "lowpass":
        detail = [r[-1] for r in frame_samples(log)]
        require(len(detail) == 215 and min(detail) > 0.25 and min(detail[72:86]) > 0.86,
                "Fast wake left the high resolution water mesh")
        require("hero cruise 580" in log and max(samples(field, r"fresh_wake (\d+)")) > 10,
                "Missing high speed wake")
        require(max(samples(log, r"ocean spray: active (\d+)")) == 48 and
                max(samples(log, r"detached (\d+)")) >= 48, "Missing detached spray at speed")
    elif name == "breaker":
        require("ocean glide: complete" in log and max(samples(field, r"rollers (\d+)")) >= 12,
                "Did not cross an active breaking front")
    elif name == "plummet":
        speed = samples(log, r"last impact Some\(Splash \{ .*?speed: ([\d.]+)")
        require(speed and max(speed) > 220., "Missing first fast splash on descent")
        require("hero keys ctrl" in log and max(samples(field, r"rings (\d+)")) > 0
                and any(0.0 < z < 40. for z in eye), "Missing powered descent into ocean")
    elif name == "amber":
        require("ocean glide: complete" in log and any(1100. < d < 1300. for d in samples(field, r"rho ([\d.]+)")),
                "No dense liquid on the warmest of the two generated worlds")
    elif name in ("canyon", "ravine"):
        require("hc 1.000" in field and any(400. < d < 520. for d in samples(field, r"rho ([\d.]+)")),
                "Missing hydrocarbon river")
        if name == "canyon":
            require(log.count("ocean transect: heading") == 3, "Missing canyon section")
            eta = samples(log, r"ocean bank: metre .+? eta ([-\d.]+)")
            for part in log.split("ocean transect: heading")[1:]:
                for edge in ("-43", "43"):
                    require(re.search(r"ocean bank: metre " + edge + r" bed \S+ dry", part), "Missing bank " + edge)
                require(len(samples(part, r"ocean bank: metre .+? eta ([-\d.]+)")) >= 30, "Missing wet section")
            require(max(map(abs, eta)) < 0.75, "Mean current piled up against canyon wall")
        else:
            require("ocean glide: complete" in log, "Did not fly along the canyon")
    elif name == "rollers":
        require(any(x > 0.08 for x in samples(log, r"crash ([\d.]+)")), "No sound from falling crests")
        active = samples(field, r"rollers (\d+)")
        drop = samples(field, r"fall ([\d.]+)")
        lifetime = samples(field, r"foam_seconds ([\d.]+)")
        require(active and min(active) < max(active) <= 96 and max(active) >= 10,
                "No changing breaker fronts or exceeded the sheet budget")
        require(drop and max(drop) > 0.30 and lifetime and min(lifetime) > 1.,
                "No falling sheet or short-lived foam")
    elif name in ("strike", "echo", "rebound"):
        incident = samples(log, r"ocean: collision on [^\n]*?, ([\d.e+\-]+) J incident")
        require(incident and max(incident) > 1.e11 and max(samples(field, r"rings (\d+)")) >= 1,
                "Missing planetary strike or wave train")
    elif name == "bubbles":
        movie = log.partition("command: ocean sequence ")[-1]
        ribbons = re.findall(r"ocean bubbles: speed ([\d.]+) start ([\d.]+) end ([\d.]+) length ([\d.]+)", movie)
        require(len(ribbons) == 3 and all(float(v) > 300 and min(float(a), float(b)) > 0.5
                and 0.5 < float(span) < 4 for v, a, b, span in ribbons),
                "Missed a terminated trail under the surface")
        require("ocean contact: Shot" not in movie, "Submerged fire generated a surface hit")
    elif name == "bend":
        require("sandbox: set down on RS 8514-928-8-5906586-2 4.4" in log, "Wrong canyon")
        depths = samples(log, r"water: swim true .*?column ([\d.]+)")
        require(len(depths) >= 8 and depths[0] > 13 and min(depths) < 7,
                "Current did not approach the bank")
        fractions = samples(log, r"MetalBarrel centre depth \S+ m immersed ([\d.]+)")
        require(len(fractions) >= 3 and all(.18 < f < .45 for f in fractions[-3:]),
                "Barrel lost buoyancy near the bank")
    elif name == "gun":
        crossings = re.findall(r"ocean contact: Shot speed ([\d.]+) radial ([-\d.]+) mass ([\d.]+)", log)
        shots = [(float(v), float(z), float(m)) for v, z, m in crossings]
        require(any(v > 300 and z < 0 and m == .008 for v, z, m in shots),
                "No pistol entry from air")
        require(any(0 < v < 350 and z > 0 and m == .008 for v, z, m in shots),
                "No slowed pistol round leaving liquid")
        require(sum(v > 250 and z < 0 and m == .0035 for v, z, m in shots) >= 2,
                "Missing shotgun spread on the water")
        submerged = log.partition("command: shot ")[2].partition("/exit.png")[2].partition("/deep.png")[0]
        require("command: hero keys lmb" in submerged and "ocean contact: Shot" not in submerged
                and "ocean bubbles:" in submerged
                and max(samples(submerged, r"water: swim true .*?eye ([-\d.]+)") or [0]) > 1.,
                "Missed deep shot or created a surface hit from below")
    elif name == "camera":
        before, event, after = log.partition("ocean contact: Blast speed 380.")
        height = r"dev: ocean: Some[^\n]*? eye ([-\d.]+)"
        previous, later = samples(before, height), samples(after, height)
        require(event and previous and previous[-1] < 0 and later and later[0] > 1 and later[-1] < 0,
                "Missing evacuation and reflooding at a stationary observer")
        require(max(samples(field, r"pressure ([\d.]+)")) > 103000., "Missing return of pressure")
    elif name == "clap":
        require("Sea hover true" in log and "command: hero keys rmb" in log and
                any(v > 90 for v in samples(log, r"ocean contact: Blast speed ([\d.]+)")),
                "Did not transmit the charged ability into the liquid")
    elif name == "lakefilm":
        require(log.count("ocean glide: complete") == 3 and min(eye) < -1. and eye[-1] > 1.
                and max(samples(field, r"hc ([\d.]+)")) > .9 and "g 1.354 " in field,
                "Missed the descent through Titan's liquid or the return")
    elif name == "floe":
        require("ocean glide: complete" in log and any(.05 < f < .95 for f in samples(field, r"ice ([\d.]+)")),
                "Missed drifting polar ice")
    elif name == "icefield":
        pack = samples(field, r"ice ([\d.]+)")
        require(any(0.05 < f < 0.95 for f in pack) and max(pack) > 0.99 and min(eye) < -1.,
                "Missing floes, underwater view or compact pack")
    elif name == "presets":
        shown = samples(field, r"display ([\d.]+)")
        require(shown and min(shown) == 0.0 and shown[-1] == 1. and any(0 < v < 1 for v in shown),
                "Did not fade water out and back in")
        require("silent, cleared water voices" in log, "No silence after hiding water")
        require(min(eye) < -1. and samples(log, r"command: wait (\d+)"), "Did not submerge")
        for preset in ("Low", "Ultra", "High"):
            require(f"command: preset {preset}" in log, "Missing graphics preset " + preset)
    elif name == "sunset":
        require(any(h > 5 for h in waves) and min(waves) < 1.2, "Missing glint comparisons")
        data = (folder / "frame.perf").read_text(encoding="utf8")
        require(re.search(r"^glint\s+frames", data, re.M), "Missing sunset timing")
    elif name == "eclipse":
        direct = samples(field, r"star ([\d.]+)")
        require(min(direct) < 0.01 and max(direct) > 0.99 and max(tide) - min(tide) > 8.,
                "Missing shadow, daylight or large tide")
        # The moon's natural climate keeps water liquid under the eclipse.
        # Only the scripted heat pulse should make this interface boil.
        snaps = stills(log)
        for shot in ("sea24", "shadow", "boil", "warm", "under24"):
            state = snaps[shot + ".png"]
            values = {key: float(state.split(" " + key + " ", 1)[1].split()[0])
                      for key in ("K", "boil_k", "freeze_k", "gas", "Hs", "ice", "star")}
            require("seed 5857091652716720877 " in state, "Wrong moon for thermal check")
            if shot == "boil":
                require(values["K"] > values["boil_k"] and values["gas"] == 1 and values["Hs"] > 0.06,
                        "Boiling ocean did not move during the 349 K heat pulse")
            else:
                require(values["freeze_k"] < values["K"] < values["boil_k"]
                        and values["gas"] == 0 and values["ice"] == 0, "Wrong phase at " + shot)
            if shot in ("shadow", "boil", "warm"):
                require(values["star"] < 0.01, "Thermal comparison moved out of shadow")
            print(f"{shot} at {values['K']:.2f} K, boiling point {values['boil_k']:.2f} K, "
                  f"gas {values['gas']:.3f}, Hs {values['Hs']:.3f} m")
        # The gas reading describes the surface phase. It does not make
        # the droplets light up once the star is behind the parent body.
        for shot in ("sea24", "shadow", "boil", "warm", "cloud"):
            require(max(surface_light(folder, shot).mean) < 10, "Glowing water during eclipse at " + shot)
        for shot in ("day", "moved"):
            require(min(surface_light(folder, shot).mean) > 35, "Missing direct light at " + shot)
    elif name == "lakes":
        dives = "\n".join(s for s in states if float(s.split(" eye ")[1].split()[0]) < -1.
                          and float(s.split(" column ")[1].split()[0]) > 2.)
        density = samples(dives, r"rho ([\d.]+)")
        require(density and min(density) < 600 and max(density) > 1000 and "hc 1.000" in dives,
                "Did not dive in both generated seas")
    elif name == "film":
        require(log.count("ocean glide: complete") == 2 and min(eye) < -4. and eye[-1] > 1.,
                "Missing crossing along camera path")
    elif name == "lighting":
        require(min(eye) < -1.0 and max(eye) > 0.5, "Missing opposite side of interface")
    elif name == "scale":
        require(max(eye) > 4e6 and min(eye) < 6, "Missing surface or high orbit")
    elif name in ("shower", "rain"):
        rain = samples(log, r"ocean rain: ([\d.]+)")
        require(rain and max(rain) > (0.995 if name == "rain" else 0.005), "No rain at surface")
        if name == "shower":
            require("ocean rain:" not in log.rsplit("command: switch ShowRain off", 1)[-1],
                    "Rain stuck on after it was disabled")
    elif name == "chemistry":
        kinds = {s.split(" seed ")[1].split()[0] for s in states if float(s.split(" column ")[1].split()[0]) > 0}
        require(len(kinds) >= 6, "Did not visit six wet worlds")
        temp = samples(field, r"K ([\d.]+)")
        require(min(temp) < 83 and max(temp) > 400 and "ice 1.000" in field, "Incomplete thermal range")
    elif name == "nitrogen":
        require(min(samples(field, r"K ([\d.]+)")) < 83 and min(eye) < -1., "No cryogenic dive")
    elif name == "gale":
        require(max(waves) > 10.0 and "wind 38.000" in field, "Gale never developed")
    elif name in ("save", "restore"):
        fleet = (folder.parent / "save" / "fleet.cfg").read_text(encoding="utf8")
        require("OceanProbe" in fleet and "LandedPos" in fleet and "Earth" in fleet,
                "No landing in the test fleet")
        if name == "restore":
            require("restored 1 spacecraft" in log and "ship take OceanProbe" in log,
                    "Could not restore the landing")
    seq = re.search(r"ocean sequence (\d+) (\d+) @D@/(\S+?);", route)
    if name in ("foamzoom", "surfzoom"):
        foam_approach(folder, log, name == "foamzoom")
    if name == "caps":
        coverage(folder, route)
        recording(folder / "listener.wav", True)
    elif seq:
        count, step, dirname = seq.groups()
        frames = sorted((folder / dirname).glob("*.png"))
        require(len(frames) == int(count), "Dropped sequence frames")
        for i, frame in enumerate(frames):
            require(frame.stem == f"{i:05}" and frame.stat().st_size > 40, f"Bad sequence at {i}")
            png_size(frame, size)
        if name in ("pole", "polarwind", "polarice", "dateline", "face"):
            crossing(frames)
        peak = recording(folder / "film.wav", name not in ("bayzoom", "tidefilm", "tidemask"), int(count) * int(step) / 60.)
        if name == "ripples":
            require("ocean glide: complete" in log, "No completed flight")
            ripple_flight(frames)
        elif name == "glitter":
            glint_motion(frames)
        elif name == "dome":
            require("ocean glide: complete" in log, "Did not clear the waterline")
            dome(frames, log)
        elif name == "bayzoom":
            require(peak == 0, "Near field surf audible from 8 km away")
            bay_zoom(frames)
        elif name == "breaker":
            crest_edges(frames)
        elif name == "tidemask":
            require(peak == 0, "Near field surf audible over 30 km up")
            tide_mask(frames, frame_samples(log))
        elif name == "tidefilm":
            require(peak == 0, "Near field surf audible over 30 km up")
            tide_film(frames, tide, frame_samples(log))
    elif name in ("orbital", "cloudrange"):
        if name == "cloudrange":
            cloud_range(folder)
        # This entire launch remains at least 31 km from the water. The
        # live output allocates its stream only within the audible range.
        require("ocean audio: recording" not in log and "ocean audio: depth" not in log and
                not (folder / "listener.wav").exists(), "Local surf started in orbit")
    else:
        sound = folder / "listener.wav"
        if not sound.exists() and (folder / "ocean.wav").exists():
            sound = folder / "ocean.wav"
        recording(sound, "pause" not in route)
    print(f"{name} passed. {len(files)} shots, {len(states)} logged samples, "
          f"Hs {min(waves):.3f} to {max(waves):.3f} m. Inspect the pictures and listen to the recording.")


if __name__ == "__main__":
    check(Path(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4] if len(sys.argv) > 4 else None)
