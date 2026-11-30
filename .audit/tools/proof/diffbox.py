"""python -I diffbox.py A.png B.png [OUT.png]: where two pictures differ (clusters of pixels), and a magnified crop of both round the last cluster."""
import sys
from PIL import Image

a, b = Image.open(sys.argv[1]).convert("RGB"), Image.open(sys.argv[2]).convert("RGB")
assert a.size == b.size
pa, pb = a.load(), b.load()
pts = [(x, y) for y in range(a.size[1]) for x in range(a.size[0]) if pa[x, y] != pb[x, y]]
print(len(pts), "pixels differ")
# Clusters: boxes of points within 24 px of each other.
boxes = []
for x, y in pts:
    for box in boxes:
        if box[0] - 24 <= x <= box[2] + 24 and box[1] - 24 <= y <= box[3] + 24:
            box[0], box[1], box[2], box[3], box[4] = min(box[0], x), min(box[1], y), max(box[2], x), max(box[3], y), box[4] + 1
            break
    else:
        boxes.append([x, y, x, y, 1])
for box in boxes:
    worst = max(max(abs(p - q) for p, q in zip(pa[x, y], pb[x, y])) for x, y in pts if box[0] <= x <= box[2] and box[1] <= y <= box[3])
    print("  x %d-%d y %d-%d: %d pixels, worst %d levels" % (box[0], box[2], box[1], box[3], box[4], worst))
if len(sys.argv) > 3 and boxes:
    x0, y0, x1, y1, _ = boxes[-1]
    crop = (max(x0 - 40, 0), max(y0 - 30, 0), min(x1 + 40, a.size[0]), min(y1 + 30, a.size[1]))
    ca, cb = a.crop(crop), b.crop(crop)
    w, h = ca.size
    out = Image.new("RGB", (w * 2 + 4, h), (255, 0, 255))
    out.paste(ca, (0, 0)); out.paste(cb, (w + 4, 0))
    out = out.resize((out.size[0] * 5, out.size[1] * 5), Image.NEAREST)
    out.save(sys.argv[3])
    print("crop", crop, "saved")
