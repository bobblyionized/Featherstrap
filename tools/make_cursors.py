"""Draws Featherstrap's built-in cursor presets.

Roblox's arrow cursor files are 64x64 PNGs whose hot spot (the pixel that clicks) is the
centre, (32, 32). Every preset here is drawn around that point. Each preset gets two files:
ArrowCursor.png (over something you can click) and ArrowFarCursor.png (everything else,
drawn a little fainter, as Roblox's own pair is).

Run:  python tools/make_cursors.py
"""
from pathlib import Path

from PIL import Image, ImageDraw

SIZE = 64
SCALE = 8  # supersampling
C = SIZE * SCALE // 2
OUT = Path(__file__).resolve().parent.parent / "data" / "cursors"

WHITE = (255, 255, 255, 255)
INK = (16, 22, 34, 255)


def canvas():
    im = Image.new("RGBA", (SIZE * SCALE, SIZE * SCALE), (0, 0, 0, 0))
    return im, ImageDraw.Draw(im)


def s(v):
    return int(round(v * SCALE))


def finish(im, name):
    small = im.resize((SIZE, SIZE), Image.LANCZOS)
    folder = OUT / name
    folder.mkdir(parents=True, exist_ok=True)
    small.save(folder / "ArrowCursor.png")
    far = small.copy()
    alpha = far.split()[3].point(lambda a: int(a * 0.72))
    far.putalpha(alpha)
    far.save(folder / "ArrowFarCursor.png")


def circle(d, r, fill, outline=None, width=0):
    d.ellipse([C - s(r), C - s(r), C + s(r), C + s(r)], fill=fill, outline=outline, width=s(width) if width else 0)


def dot():
    im, d = canvas()
    circle(d, 6.2, INK)
    circle(d, 4.6, WHITE)
    finish(im, "dot")


def ring():
    im, d = canvas()
    circle(d, 11.2, None, INK, 4.6)
    circle(d, 10.2, None, WHITE, 2.6)
    circle(d, 2.6, INK)
    circle(d, 1.6, WHITE)
    finish(im, "ring")


def bar(d, x0, y0, x1, y1, grow, colour):
    d.rounded_rectangle([C + s(x0 - grow), C + s(y0 - grow), C + s(x1 + grow), C + s(y1 + grow)], radius=s(1.2 + grow), fill=colour)


def crosshair():
    im, d = canvas()
    arms = [(-1.1, -15, 1.1, -5), (-1.1, 5, 1.1, 15), (-15, -1.1, -5, 1.1), (5, -1.1, 15, 1.1)]
    for a in arms:
        bar(d, *a, 1.1, INK)
    circle(d, 2.5, INK)
    for a in arms:
        bar(d, *a, 0, WHITE)
    circle(d, 1.4, WHITE)
    finish(im, "crosshair")


def arrow(name, length, fill, edge, edge_width):
    """A classic pointer whose tip is the hot spot."""
    im, d = canvas()
    L = length
    # Outline of an arrow pointing up-left, tip at the origin.
    shape = [(0, 0), (0, L), (L * 0.27, L * 0.74), (L * 0.45, L * 1.12), (L * 0.60, L * 1.05), (L * 0.42, L * 0.68), (L * 0.72, L * 0.68)]
    pts = [(C + s(x), C + s(y)) for x, y in shape]
    d.polygon(pts, fill=edge)
    d.line(pts + [pts[0]], fill=edge, width=s(edge_width * 2), joint="curve")
    d.polygon(pts, fill=fill)
    finish(im, name)


if __name__ == "__main__":
    dot()
    ring()
    crosshair()
    arrow("arrow", 20, WHITE, INK, 1.3)
    arrow("arrow-large", 28, WHITE, INK, 1.6)
    arrow("arrow-dark", 20, INK, WHITE, 1.3)
    print("wrote", sorted(p.name for p in OUT.iterdir()))
