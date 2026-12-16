#!/usr/bin/env python3
"""Generate BlueCall icon assets (committed to the repo; run once at asset time).

Outputs:
  assets/tray_rgba.bin                       raw RGBA8 64x64 (embedded at build)
  assets/icons/64x64/status/bluecall-tray.png
  assets/icons/64x64/apps/bluecall.png
  assets/icons/scalable/status/bluecall-tray.svg  (hand-written, kept in repo)
  assets/icons/scalable/apps/bluecall.svg         (hand-written, kept in repo)
"""
from PIL import Image, ImageDraw
import os

OUT = os.path.join(os.path.dirname(__file__), "..", "assets")

NAVY = (18, 22, 56, 255)
NAVY2 = (36, 42, 110, 255)
GREEN = (52, 199, 89, 255)
RED = (255, 69, 58, 255)
WHITE = (243, 245, 255, 255)

def rounded(draw, box, radius, fill):
    draw.rounded_rectangle(box, radius=radius, fill=fill)

def draw_app_icon(size: int) -> Image.Image:
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    s = size
    m = int(s * 0.06)
    # Navy rounded square background
    d.rounded_rectangle((m, m, s - m, s - m), radius=int(s * 0.22), fill=NAVY)
    # subtle inner glow square
    d.rounded_rectangle((m, m, s - m, s - m), radius=int(s * 0.22), outline=NAVY2, width=max(1, s // 32))
    # Pill shape across the middle
    px0, py0 = int(s * 0.16), int(s * 0.34)
    px1, py1 = int(s * 0.84), int(s * 0.62)
    d.rounded_rectangle((px0, py0, px1, py1), radius=int((py1 - py0) / 2), fill=NAVY2)
    # Phone handset: vertical rounded bar + ear/mouth dots
    bx0 = int(s * 0.42)
    bx1 = int(s * 0.55)
    by0 = int(s * 0.30)
    by1 = int(s * 0.66)
    rounded(d, (bx0, by0, bx1, by1), radius=int(s * 0.06), fill=WHITE)
    d.ellipse((int(s * 0.455), int(s * 0.585), int(s * 0.515), int(s * 0.645)), fill=WHITE)
    # Green answer dot, bottom right
    gr = int(s * 0.17)
    gx1 = int(s * 0.80)
    gy1 = int(s * 0.80)
    d.ellipse((gx1 - gr, gy1 - gr, gx1 + gr, gy1 + gr), fill=GREEN)
    return img

def main():
    os.makedirs(os.path.join(OUT, "icons", "64x64", "apps"), exist_ok=True)
    os.makedirs(os.path.join(OUT, "icons", "64x64", "status"), exist_ok=True)
    os.makedirs(os.path.join(OUT, "icons", "scalable", "apps"), exist_ok=True)
    os.makedirs(os.path.join(OUT, "icons", "scalable", "status"), exist_ok=True)

    # Raw RGBA for the tray (embedded in the binary)
    img = draw_app_icon(64)
    with open(os.path.join(OUT, "tray_rgba.bin"), "wb") as f:
        f.write(img.tobytes())

    img.save(os.path.join(OUT, "icons", "64x64", "apps", "bluecall.png"))
    tray = draw_app_icon(64)
    tray.save(os.path.join(OUT, "icons", "64x64", "status", "bluecall-tray.png"))
    print("assets generated under", OUT)

if __name__ == "__main__":
    main()
