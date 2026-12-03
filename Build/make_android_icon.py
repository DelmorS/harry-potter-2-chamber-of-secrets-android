#!/usr/bin/env python3
"""Builds the Android launcher icon from the retail Game.ico (Hedwig, 64x64 at most).

The game's icon is not shipped in the repo; run this against a retail install:

    python Build/make_android_icon.py "<install>/System/Game.ico"

Writes the adaptive icon layers (Android 8+, minSdk 26) as drawable-<density>/ic_launcher_{foreground,
background}.png: the owl centred on the foreground layer and a blurred, enlarged copy of it as the
background, so launcher masks (circle, squircle) never cut into the owl. These PNGs override the
placeholder vectors in drawable/ and are gitignored: game artwork must not be committed. Requires Pillow.
"""
import sys
from pathlib import Path

from PIL import Image, ImageFilter

RES = Path(__file__).resolve().parent.parent / "Android/app/src/main/res"
DENSITIES = {"mdpi": 1.0, "hdpi": 1.5, "xhdpi": 2.0, "xxhdpi": 3.0, "xxxhdpi": 4.0}
ADAPTIVE_DP = 108  # full adaptive layer
OWL_DP = 76        # owl square inside it; masks show a ~72 dp circle at least


def load_icon(path):
    ico = Image.open(path)
    best = max(ico.info.get("sizes", {ico.size}))
    ico.size = best
    ico.load()
    return ico.convert("RGBA")


def upscale(img, size):
    # Integer nearest-neighbour first keeps the pixel art crisp, then a smooth resample to size.
    factor = max(1, -(-size * 2 // img.width))
    big = img.resize((img.width * factor, img.height * factor), Image.NEAREST)
    return big.resize((size, size), Image.LANCZOS)


def main():
    owl = load_icon(sys.argv[1])
    for name, scale in DENSITIES.items():
        out = RES / f"drawable-{name}"
        out.mkdir(parents=True, exist_ok=True)
        layer = round(ADAPTIVE_DP * scale)
        inner = round(OWL_DP * scale)
        fg = Image.new("RGBA", (layer, layer), (0, 0, 0, 0))
        fg.paste(upscale(owl, inner), ((layer - inner) // 2, (layer - inner) // 2))
        fg.save(out / "ic_launcher_foreground.png")
        bg = upscale(owl, round(layer * 1.6)).filter(ImageFilter.GaussianBlur(layer / 14))
        off = (bg.width - layer) // 2
        bg = bg.crop((off, off, off + layer, off + layer)).convert("RGB")
        bg = Image.blend(bg, Image.new("RGB", bg.size, (24, 12, 48)), 0.35)
        bg.save(out / "ic_launcher_background.png")


if __name__ == "__main__":
    main()
