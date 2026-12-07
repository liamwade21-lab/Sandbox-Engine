"""Throw's cost table from throw_scenes.sh runs: python -I throw_table.py DIR [DIR...]

Per `perf` segment: frames, the real frame time (wall clock between the segment's `perf` commands in the log over its
frames: under `timing frame` perf.rs's own frame times are the fixed 1/60 s), the main thread's CPU time, the sum of
every pass's GPU time, each Throw pass's GPU time and the wgpu object counts. Several DIRs (runs of one exe) are listed
one after another.
"""
import glob, os, re, sys
from datetime import datetime


def stamp(line):
    return datetime.fromisoformat(line.split()[0].rstrip("Z")[:26])


def wall_ms(log):
    """Segment name -> real ms a frame, from the log's `command: perf NAME` lines and the perf line's frame count."""
    lines = [l for l in open(log, encoding="utf-8", errors="replace") if l[:2] == "20"]
    marks = [(stamp(l), l.split("command: perf ")[1].strip()) for l in lines if "command: perf " in l]
    frames = {}
    for l in lines:
        m = re.search(r"perf: (\S+)\tframes (\d+)", l)
        if m:
            frames[m.group(1)] = int(m.group(2))
    out = {}
    for (t0, name), (t1, _) in zip(marks, marks[1:]):
        if name in frames:
            out[name] = (t1 - t0).total_seconds() * 1000.0 / frames[name]
    return out


for d in sys.argv[1:]:
    print(f"== {d}")
    print(f"{'segment':12} {'frames':>6} {'real ms':>8} {'cpu_main':>8} {'gpu sum':>8}  throw passes (gpu ms)  | wgpu now / peak")
    for perf in sorted(glob.glob(os.path.join(d, "*.perf")), key=os.path.getmtime):
        walls = wall_ms(perf[:-5] + ".png.log")
        for line in open(perf, encoding="utf-8"):
            p = line.rstrip("\n").split("\t")
            kv = {x.rsplit(" ", 1)[0]: x.rsplit(" ", 1)[1] for x in p[1:] if " " in x}
            gpu = {k: float(v) for k, v in kv.items() if k.endswith("/elapsed_gpu")}
            throw = ", ".join(f"{k.split('/')[0][6:]} {v:.2f}" for k, v in gpu.items() if k.startswith("throw_"))
            counts = [x for x in p if x.startswith("wgpu")]
            short = lambda s: "/".join(re.findall(r"(\d+) ", s))
            print(f"{p[0]:12} {kv.get('frames', '?'):>6} {walls.get(p[0], float('nan')):8.2f} {float(kv.get('cpu_main', 'nan')):8.2f} "
                  f"{sum(gpu.values()):8.2f}  {throw or '-'}  | {short(counts[0]) if counts else ''} / {short(counts[1]) if len(counts) > 1 else ''}")
