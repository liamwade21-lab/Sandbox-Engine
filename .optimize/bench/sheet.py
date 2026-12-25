"""A contact sheet of pictures: python -I .optimize/bench/sheet.py OUT.jpg COLUMNS WIDTH a.png b.png ... (NAME=path labels one).
A crop can be given as path@x0,y0,x1,y1 in shares of the picture (0..1)."""
import os, sys
from PIL import Image, ImageDraw
out, cols, width = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
tiles = []
for a in sys.argv[4:]:
    name, path = a.split('=', 1) if '=' in a else (os.path.splitext(os.path.basename(a))[0], a)
    path, _, crop = path.partition('@')
    try:
        im = Image.open(path).convert('RGB')
    except Exception as e:
        print('missing', path, e)
        continue
    if crop:
        x0, y0, x1, y1 = (float(v) for v in crop.split(','))
        im = im.crop((int(x0 * im.width), int(y0 * im.height), int(x1 * im.width), int(y1 * im.height)))
    im = im.resize((width, round(im.height * width / im.width)), Image.LANCZOS)
    ImageDraw.Draw(im).text((6, 4), name, fill=(255, 255, 0))
    tiles.append(im)
rows = (len(tiles) + cols - 1) // cols
h = max(t.height for t in tiles)
sheet = Image.new('RGB', (cols * width, rows * h))
for i, t in enumerate(tiles):
    sheet.paste(t, ((i % cols) * width, (i // cols) * h))
sheet.save(out, quality=88)
print(out, sheet.size)
