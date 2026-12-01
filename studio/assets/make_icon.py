"""Draws FoleyStudio's icon: the teal tile of the app's header, a sound's waveform, and the
timeline's playhead.

    uv run --with pillow python studio/assets/make_icon.py

Writes icon.ico (every size Windows asks for, each drawn for its size: small sizes get fewer,
bolder bars so they stay readable) and icon.png (256 px, for the window and the header).
"""

import os

from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
TEAL_TOP, TEAL_BOTTOM = (0x52, 0xE3, 0xD1), (0x22, 0xB0, 0x9F)
INK = (0x00, 0x23, 0x1F)
WHITE = (0xFF, 0xFF, 0xFF)
SS = 8   # drawn this many times larger, then scaled down


def draw(size):
    S = size * SS
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    # The tile: a rounded square with a soft top-to-bottom gradient.
    margin = 0 if size <= 24 else round(S * 0.04)
    radius = round(S * (0.2 if size <= 24 else 0.22))
    grad = Image.new("RGBA", (S, S))
    gd = ImageDraw.Draw(grad)
    for y in range(S):
        t = y / (S - 1)
        gd.line([(0, y), (S, y)], fill=tuple(round(a + (b - a) * t) for a, b in zip(TEAL_TOP, TEAL_BOTTOM)) + (255,))
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle([margin, margin, S - 1 - margin, S - 1 - margin], radius=radius, fill=255)
    img.paste(grad, (0, 0), mask)
    d = ImageDraw.Draw(img)

    # The waveform: an impact, loud in the middle-left, fading out.
    if size <= 20:
        heights = [0.30, 0.62, 0.92, 0.55, 0.32]
    elif size <= 32:
        heights = [0.24, 0.48, 0.86, 0.66, 0.40, 0.28, 0.38]
    else:
        heights = [0.16, 0.30, 0.56, 0.90, 0.70, 0.46, 0.30, 0.40, 0.22]
    n = len(heights)
    left, right = S * 0.17, S * 0.83
    pitch = (right - left) / n
    bar_w = pitch * (0.62 if size <= 24 else 0.56)
    mid, tall = S * 0.54, S * 0.58
    split = 4 if n == 9 else 3   # the playhead goes between bars split - 1 and split
    room = S * (0.022 if size > 24 else 0.0)   # a little air either side of it
    for i, h in enumerate(heights):
        cx = left + pitch * (i + 0.5) + (room if i >= split else -room)
        half = max(bar_w / 2, h * tall / 2)
        d.rounded_rectangle([cx - bar_w / 2, mid - half, cx + bar_w / 2, mid + half], radius=bar_w / 2, fill=INK)

    # The playhead: a white line with the timeline's handle on top, in the gap after the loudest bar.
    px = left + pitch * split
    line_w = max(S * 0.034, SS * 1.0)
    top, bottom = S * 0.19, S * 0.84
    d.rectangle([px - line_w / 2, top, px + line_w / 2, bottom], fill=WHITE)
    hw = max(S * 0.062, SS * 1.6)
    hh = S * 0.06
    d.polygon([(px - hw, top - hh * 0.9), (px + hw, top - hh * 0.9), (px + hw, top + hh * 0.2), (px, top + hh * 1.1),
               (px - hw, top + hh * 0.2)], fill=WHITE)
    return img.resize((size, size), Image.LANCZOS)


sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
images = {s: draw(s) for s in sizes}
images[256].save(os.path.join(HERE, "icon.png"))
images[256].save(os.path.join(HERE, "icon.ico"), sizes=[(s, s) for s in sizes],
                 append_images=[images[s] for s in sizes if s != 256])
# A strip of every size, to look at.
strip = Image.new("RGBA", (sum(sizes) + 12 * len(sizes), 256 + 24), (13, 14, 17, 255))
x = 12
for s in sizes:
    strip.paste(images[s], (x, 12 + (256 - s)), images[s])
    x += s + 12
strip.save(os.path.join(HERE, "icon_preview.png"))
print("wrote", os.path.join(HERE, "icon.ico"))
