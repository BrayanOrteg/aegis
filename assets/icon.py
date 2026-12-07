"""Draws aegis.ico (needs Pillow): a halftone wave, as on the panel.

    python assets/icon.py
"""

from pathlib import Path

from PIL import Image, ImageDraw

BG, EDGE = (0x14, 0x08, 0x1E, 255), (0xC0, 0x30, 0xFF, 255)
CYAN, PURPLE, PINK = (0x38, 0xE8, 0xFF), (0xC0, 0x30, 0xFF), (0xFF, 0x2E, 0x63)


def mix(t):
    a, b, t = (CYAN, PURPLE, t * 2) if t < 0.5 else (PURPLE, PINK, t * 2 - 1)
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b)) + (255,)


def draw(size):
    k = 8  # drawn large, then reduced
    s = size * k
    im = Image.new("RGBA", (s, s))
    d = ImageDraw.Draw(im)
    line = max(k, s // 32)
    d.rounded_rectangle((0, 0, s - 1, s - 1), s * 0.22, BG, EDGE, line)
    # fewer, larger dots where there is no room for more
    heights = [1, 2, 3] if size < 32 else [2, 3, 2, 3, 5]
    n, rows = len(heights), max(heights)
    pad = s * 0.2
    step = (s - 2 * pad) / n
    for i, h in enumerate(heights):
        for j in range(h):
            x = pad + step * (i + 0.5)
            y = s - pad - step * (j + 0.5)
            r = step * (0.42 if j < h - 1 or size < 32 else 0.3)
            d.ellipse((x - r, y - r, x + r, y + r), mix(j / max(1, rows - 1)))
    return im.resize((size, size), Image.LANCZOS)


sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
images = [draw(n) for n in sizes]
out = Path(__file__).with_name("aegis.ico")
images[-1].save(out, sizes=[(n, n) for n in sizes], append_images=images[:-1])
