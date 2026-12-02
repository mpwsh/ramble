#!/usr/bin/env python3
"""Draws Ramble's icon and writes it in every format the platforms want.

The icon is geometry (five white sound bars on a slate rounded square),
so it is drawn here at any size rather than scaled from a bitmap. Every
platform gets the same shape; what differs is how much of the canvas it
fills and whether it casts a shadow:

- crates/desktop/assets/icon.png      256 px, the window icon (Slint)
- crates/desktop/assets/icon.ico      16-256 px, embedded in ramble.exe:
                                      each size drawn on its own, the
                                      small ones without the shadow
- packaging/linux/ramble.png          512 px, for the .desktop entry
- packaging/macos/Ramble.icns         16-1024 px, on Apple's grid: 100 px
                                      in from each side of 1024, like
                                      Finder's

The tray's icons (tray.png, tray-rec.png) are separate: a disc reads
better at tray size.

Run it by hand when the icon changes and commit the output; builds do
not run it. Needs Pillow:  python3 scripts/icons.py
"""

from pathlib import Path

import math

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
SLATE = (52, 58, 74, 255)
WHITE = (255, 255, 255, 255)
# On a 256 grid: bar centres, and how far each reaches above and below
# the middle. Bars are 21 wide with round ends.
BARS = [(61, 22), (94, 41), (127.5, 62), (161, 41), (194, 22)]
BAR_WIDTH = 21
# From 24 px down five bars blur into one: three, wider and further
# apart, read as the same sound wave.
BARS_SMALL = [(70, 34), (128, 64), (186, 34)]
BAR_WIDTH_SMALL = 34
SUPERSAMPLE = 4


def draw(size, margin=0.0):
    """The icon at `size` px; `margin` is the share of each side left empty."""
    big = size * SUPERSAMPLE
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    inset = big * margin
    disc = big - 2 * inset
    # The disc spans 246 of 256 px in the original drawing.
    pad = disc * 5 / 256
    d.ellipse([inset + pad, inset + pad, big - inset - pad, big - inset - pad], fill=SLATE)
    unit = disc / 256
    mid = inset + 128 * unit
    w = BAR_WIDTH * unit
    for cx, reach in BARS:
        x = inset + cx * unit
        d.rounded_rectangle(
            [x - w / 2, mid - reach * unit, x + w / 2, mid + reach * unit],
            radius=w / 2,
            fill=WHITE,
        )
    return img.resize((size, size), Image.LANCZOS)


def squircle(box, n=5.0, steps=720):
    """The points of a superellipse filling `box`: Apple's icon outline
    is a continuous-corner square, close to this curve at n = 5."""
    x0, y0, x1, y1 = box
    cx, cy, a, b = (x0 + x1) / 2, (y0 + y1) / 2, (x1 - x0) / 2, (y1 - y0) / 2
    pts = []
    for i in range(steps):
        t = 2 * math.pi * i / steps
        c, s = math.cos(t), math.sin(t)
        pts.append((cx + a * math.copysign(abs(c) ** (2 / n), c),
                    cy + b * math.copysign(abs(s) ** (2 / n), s)))
    return pts


def draw_square(size, inset, shadow=True):
    """The icon at `size` px: the rounded square `inset` in from each
    side of a 1024 grid. With `shadow`, it sits a little high and casts
    one below; without (small sizes, where a blur is only mud), it is
    centred."""
    big = size * SUPERSAMPLE
    k = big / 1024
    lift = 8 if shadow else 0
    box = [inset * k, (inset - lift) * k, (1024 - inset) * k, (1024 - inset - lift) * k]
    outline = squircle(box)

    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    if shadow:
        # The shape, blurred, a little lower.
        layer = Image.new("RGBA", (big, big), (0, 0, 0, 0))
        ImageDraw.Draw(layer).polygon(
            [(x, y + 12 * k) for x, y in outline], fill=(0, 0, 0, 90)
        )
        img = layer.filter(ImageFilter.GaussianBlur(14 * k))

    # The face: slate, one step lighter at the top, as light falls on it.
    face = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    top, bottom = (70, 78, 98), SLATE[:3]
    grad = Image.new("RGBA", (1, big))
    for y in range(big):
        f = min(max((y - box[1]) / (box[3] - box[1]), 0), 1)
        grad.putpixel((0, y), tuple(round(t + (b_ - t) * f) for t, b_ in zip(top, bottom)) + (255,))
    grad = grad.resize((big, big))
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).polygon(outline, fill=255)
    face.paste(grad, (0, 0), mask)
    # A hairline of light along the top edge, so it reads as a surface.
    rim = Image.new("L", (big, big), 0)
    ImageDraw.Draw(rim).polygon(outline, fill=40)
    inner = Image.new("L", (big, big), 0)
    ImageDraw.Draw(inner).polygon([(x, y + 3 * k) for x, y in squircle(
        [box[0] + 2 * k, box[1] + 2 * k, box[2] - 2 * k, box[3] - 2 * k])], fill=255)
    rim = Image.composite(Image.new("L", (big, big), 0), rim, inner)
    face.paste(Image.new("RGBA", (big, big), (255, 255, 255, 255)), (0, 0), rim)
    img.alpha_composite(face)

    # The bars, on the 256 grid of the round icon, scaled to the face.
    d = ImageDraw.Draw(img)
    side = box[2] - box[0]
    unit = side * 0.92 / 256
    cx = (box[0] + box[2]) / 2
    cy = (box[1] + box[3]) / 2
    bars, width = (BARS_SMALL, BAR_WIDTH_SMALL) if size <= 24 else (BARS, BAR_WIDTH)
    w = width * unit
    for bx, reach in bars:
        x = cx + (bx - 128) * unit
        d.rounded_rectangle(
            [x - w / 2, cy - reach * unit, x + w / 2, cy + reach * unit],
            radius=w / 2,
            fill=WHITE,
        )
    return img.resize((size, size), Image.LANCZOS)


def draw_mac(size):
    """macOS: on Apple's grid, 824 of 1024, with its shadow."""
    return draw_square(size, 100)


def draw_desktop(size):
    """Windows and Linux: no grid to keep to, so the shape fills the
    canvas but for room for its shadow; from 32 px down, edge to edge
    but a pixel, and no shadow."""
    if size <= 32:
        return draw_square(size, 1024 / size, shadow=False)
    return draw_square(size, 40)


def main():
    assets = ROOT / "crates" / "desktop" / "assets"
    draw_desktop(256).save(assets / "icon.png", optimize=True)
    ico_sizes = (16, 24, 32, 48, 64, 128, 256)
    largest, *rest = [draw_desktop(n) for n in reversed(ico_sizes)]
    largest.save(assets / "icon.ico", sizes=[(n, n) for n in ico_sizes], append_images=rest)
    draw_desktop(512).save(ROOT / "packaging" / "linux" / "ramble.png", optimize=True)
    draw_mac(1024).save(ROOT / "packaging" / "macos" / "Ramble.icns")
    for p in (assets / "icon.png", assets / "icon.ico", ROOT / "packaging/linux/ramble.png",
              ROOT / "packaging/macos/Ramble.icns"):
        print(f"{p.relative_to(ROOT)}: {p.stat().st_size} bytes")


if __name__ == "__main__":
    main()
