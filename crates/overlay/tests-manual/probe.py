"""Manual-test helper: looks at the real screen while the overlay runs over moving-bar.

  python probe.py <out_dir> [--grab <s>[,<s>...]] [--click <s>]

--grab: at those times (seconds from start) save a screenshot of the moving-bar window
        (frame bounds plus a 12 px margin) as <out_dir>/grab_<s>.png and print what the
        middle row and the corners look like.
--click: at that time left-click the centre of the moving-bar client area (through the
        overlay), then put the mouse pointer back.

Needs Pillow. Run it right after starting moving-bar.
"""
import ctypes
import sys
import time
from ctypes import wintypes

from PIL import ImageGrab

user32 = ctypes.windll.user32
dwmapi = ctypes.windll.dwmapi
user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
user32.FindWindowW.restype = wintypes.HWND


def window():
    hwnd = user32.FindWindowW("FsOverlayMovingBar", None)
    if not hwnd:
        raise SystemExit("moving-bar is not running")
    return hwnd


def rects(hwnd):
    bounds = wintypes.RECT()
    dwmapi.DwmGetWindowAttribute(wintypes.HWND(hwnd), 9, ctypes.byref(bounds), ctypes.sizeof(bounds))
    client = wintypes.RECT()
    user32.GetClientRect(wintypes.HWND(hwnd), ctypes.byref(client))
    origin = wintypes.POINT(0, 0)
    user32.ClientToScreen(wintypes.HWND(hwnd), ctypes.byref(origin))
    return bounds, (origin.x, origin.y, client.right, client.bottom)


def runs(values):
    out = []
    for i, v in enumerate(values):
        if out and out[-1][2] == v:
            out[-1][1] = i
        else:
            out.append([i, i, v])
    return [(a, b, v) for a, b, v in out]


def grab(out_dir, label):
    hwnd = window()
    bounds, (cx, cy, cw, ch) = rects(hwnd)
    margin = 12
    box = (bounds.left - margin, bounds.top - margin, bounds.right + margin, bounds.bottom + margin)
    image = ImageGrab.grab(bbox=box, include_layered_windows=True, all_screens=True).convert("RGB")
    path = f"{out_dir}/grab_{label}.png"
    image.save(path)
    ox, oy = cx - box[0], cy - box[1]
    row = runs([image.getpixel((ox + x, oy + ch // 2)) for x in range(cw)])
    greys = sorted({v[0] for _, _, v in row})
    print(f"grab {label}: {path} client {cw}x{ch} at ({cx},{cy}); middle row has {len(row)} runs, grey levels {greys[:40]}")
    print("  corners (tl, tr, bl, br, 20 px in):", [image.getpixel((ox + x, oy + y)) for x, y in ((4, 4), (cw - 5, 4), (4, ch - 5), (cw - 5, ch - 5))])
    print("  very corners (bl, br):", image.getpixel((ox, oy + ch - 1)), image.getpixel((ox + cw - 1, oy + ch - 1)))
    # A capture border would be a yellow line just around the window frame.
    ring = [image.getpixel((x, margin - 2)) for x in range(margin, image.width - margin, 7)]
    ring += [image.getpixel((margin - 2, y)) for y in range(margin, image.height - margin, 7)]
    ring += [image.getpixel((x, margin + 1)) for x in range(margin + 10, image.width - margin - 10, 7)]
    yellow = sum(1 for r, g, b in ring if r > 200 and g > 150 and b < 90)
    print(f"  yellow pixels on the frame ring: {yellow} of {len(ring)}")
    # Top-left 200x200 of the client area, for looking at the stats panel.
    image.crop((ox, oy, ox + min(cw, 260), oy + min(ch, 220))).save(f"{out_dir}/grab_{label}_corner.png")


def click():
    hwnd = window()
    _, (cx, cy, cw, ch) = rects(hwnd)
    old = wintypes.POINT()
    user32.GetCursorPos(ctypes.byref(old))
    user32.SetCursorPos(cx + cw // 2, cy + ch // 2)
    time.sleep(0.05)
    user32.mouse_event(0x0002, 0, 0, 0, 0)
    user32.mouse_event(0x0004, 0, 0, 0, 0)
    time.sleep(0.05)
    user32.SetCursorPos(old.x, old.y)
    print(f"clicked at ({cx + cw // 2},{cy + ch // 2})")


def main():
    out_dir = sys.argv[1]
    events = []
    args = sys.argv[2:]
    while args:
        flag, value = args[0], args[1]
        args = args[2:]
        if flag == "--grab":
            events += [(float(s), "grab", s) for s in value.split(",")]
        elif flag == "--click":
            events.append((float(value), "click", value))
    start = time.time()
    for at, kind, label in sorted(events):
        time.sleep(max(0.0, start + at - time.time()))
        if kind == "grab":
            grab(out_dir, label)
        else:
            click()


if __name__ == "__main__":
    main()
