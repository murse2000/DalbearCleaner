#!/usr/bin/env python3
"""Generate DalbearCleaner application icons (moon bear mascot).

Outputs:
  assets/icon.ico           multi-size icon (16..256)
  assets/icon_cleaning.ico  muted "cleaning" variant
  assets/icon.png           256px preview (transparent)
  assets/icon_cleaning.png  256px preview (transparent)
  assets/icon-preview.png   contact sheet on light/dark backgrounds
"""

from __future__ import annotations

import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
ICON_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
MASTER = 1024

NORMAL = {
    "bg_a": (18, 33, 74),
    "bg_b": (54, 128, 222),
    "bear": (255, 233, 196),
    "bear_inner_ear": (236, 178, 140),
    "muzzle": (255, 248, 234),
    "eye": (27, 36, 64),
    "nose": (27, 36, 64),
    "cheek": (244, 160, 132, 140),
    "moon": (255, 209, 102),
    "sparkle": (255, 255, 255, 225),
}

CLEANING = {
    "bg_a": (45, 58, 82),
    "bg_b": (116, 137, 170),
    "bear": (229, 233, 240),
    "bear_inner_ear": (196, 184, 178),
    "muzzle": (243, 245, 249),
    "eye": (56, 66, 88),
    "nose": (56, 66, 88),
    "cheek": (190, 170, 172, 110),
    "moon": (205, 216, 232),
    "sparkle": (232, 240, 250, 210),
}


def lerp(a: int, b: int, t: float) -> int:
    return round(a + (b - a) * t)


def make_gradient(size: int, color_a: tuple[int, int, int], color_b: tuple[int, int, int]) -> Image.Image:
    n = 64
    small = Image.new("RGB", (n, n))
    px = small.load()
    for y in range(n):
        for x in range(n):
            t = (x + y) / (2 * (n - 1))
            px[x, y] = (
                lerp(color_a[0], color_b[0], t),
                lerp(color_a[1], color_b[1], t),
                lerp(color_a[2], color_b[2], t),
            )
    return small.resize((size, size), Image.Resampling.BICUBIC)


def circle(draw: ImageDraw.ImageDraw, cx: float, cy: float, r: float, **kwargs) -> None:
    draw.ellipse([cx - r, cy - r, cx + r, cy + r], **kwargs)


def ellipse(draw: ImageDraw.ImageDraw, cx: float, cy: float, rx: float, ry: float, **kwargs) -> None:
    draw.ellipse([cx - rx, cy - ry, cx + rx, cy + ry], **kwargs)


def sparkle(draw: ImageDraw.ImageDraw, cx: float, cy: float, r: float, fill) -> None:
    k = 0.24 * r
    pts = [
        (cx, cy - r), (cx + k, cy - k), (cx + r, cy), (cx + k, cy + k),
        (cx, cy + r), (cx - k, cy + k), (cx - r, cy), (cx - k, cy - k),
    ]
    draw.polygon(pts, fill=fill)


def draw_moon(layer: Image.Image, cx: float, cy: float, r: float, cut_dx: float, cut_dy: float, cut_r: float, color) -> None:
    mask = Image.new("L", layer.size, 0)
    md = ImageDraw.Draw(mask)
    md.ellipse([cx - r, cy - r, cx + r, cy + r], fill=255)
    md.ellipse([cx + cut_dx - cut_r, cy + cut_dy - cut_r, cx + cut_dx + cut_r, cy + cut_dy + cut_r], fill=0)
    gold = Image.new("RGBA", layer.size, color + (0,))
    gold.putalpha(mask)
    layer.alpha_composite(gold)


def render_icon(size: int, palette: dict, cleaning: bool = False) -> Image.Image:
    ss = 4
    s = size * ss
    k = s / MASTER
    detail = size >= 32

    def sc(v: float) -> float:
        return v * k

    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))

    # Rounded-square gradient background
    bg = make_gradient(s, palette["bg_a"], palette["bg_b"]).convert("RGBA")
    mask = Image.new("L", (s, s), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, s - 1, s - 1], radius=sc(232), fill=255)
    img = Image.composite(bg, Image.new("RGBA", (s, s), (0, 0, 0, 0)), mask)
    img.putalpha(mask)

    # Crescent moon (top-right, behind the bear)
    moon_layer = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    draw_moon(moon_layer, sc(778), sc(376), sc(196), sc(-56), sc(-46), sc(166), palette["moon"])
    img.alpha_composite(moon_layer)

    draw = ImageDraw.Draw(img, "RGBA")

    if detail:
        sparkle(draw, sc(196), sc(238), sc(56), palette["sparkle"])
        sparkle(draw, sc(184), sc(342), sc(26), palette["sparkle"])
        if size >= 48:
            sparkle(draw, sc(852), sc(676), sc(42), palette["sparkle"])
            sparkle(draw, sc(888), sc(588), sc(20), palette["sparkle"])

    # Bear ears
    bear = palette["bear"]
    circle(draw, sc(302), sc(332), sc(118), fill=bear)
    circle(draw, sc(698), sc(332), sc(118), fill=bear)
    circle(draw, sc(304), sc(338), sc(62), fill=palette["bear_inner_ear"])
    circle(draw, sc(696), sc(338), sc(62), fill=palette["bear_inner_ear"])

    # Head
    ellipse(draw, sc(496), sc(574), sc(318), sc(300), fill=bear)

    # Cheeks, muzzle, mouth (detail sizes only)
    if detail:
        ellipse(draw, sc(292), sc(676), sc(64), sc(38), fill=palette["cheek"])
        ellipse(draw, sc(704), sc(676), sc(64), sc(38), fill=palette["cheek"])
        ellipse(draw, sc(498), sc(692), sc(152), sc(108), fill=palette["muzzle"])
        # Mouth
        draw.line([(sc(498), sc(690)), (sc(498), sc(724))], fill=palette["eye"], width=max(1, round(sc(13))))
        draw.arc([sc(408), sc(682), sc(498), sc(772)], start=0, end=95, fill=palette["eye"], width=max(1, round(sc(13))))
        draw.arc([sc(498), sc(682), sc(588), sc(772)], start=85, end=180, fill=palette["eye"], width=max(1, round(sc(13))))

        # Eyes with highlights
        circle(draw, sc(392), sc(566), sc(38), fill=palette["eye"])
        circle(draw, sc(604), sc(566), sc(38), fill=palette["eye"])
        circle(draw, sc(379), sc(552), sc(12), fill=(255, 255, 255, 235))
        circle(draw, sc(591), sc(552), sc(12), fill=(255, 255, 255, 235))

        # Nose (rounded triangle-ish)
        nx, ny = sc(498), sc(656)
        draw.polygon(
            [(nx - sc(44), ny - sc(16)), (nx + sc(44), ny - sc(16)), (nx, ny + sc(40))],
            fill=palette["nose"],
        )
        circle(draw, nx - sc(32), ny - sc(8), sc(20), fill=palette["nose"])
        circle(draw, nx + sc(32), ny - sc(8), sc(20), fill=palette["nose"])
    else:
        # Simplified small-size face: big eyes and nose only
        circle(draw, sc(386), sc(580), sc(52), fill=palette["eye"])
        circle(draw, sc(606), sc(580), sc(52), fill=palette["eye"])
        if size >= 20:
            circle(draw, sc(368), sc(560), sc(15), fill=(255, 255, 255, 230))
            circle(draw, sc(588), sc(560), sc(15), fill=(255, 255, 255, 230))
        ellipse(draw, sc(496), sc(676), sc(62), sc(42), fill=palette["nose"])

    out = img.resize((size, size), Image.Resampling.LANCZOS)
    return out


def write_ico(path: Path, images: dict[int, Image.Image]) -> None:
    sizes = sorted(images)
    blobs: list[bytes] = []
    for size in sizes:
        im = images[size].convert("RGBA")
        if size >= 256:
            buf = io.BytesIO()
            im.save(buf, format="PNG", optimize=True)
            blobs.append(buf.getvalue())
        else:
            w = h = size
            px = im.load()
            xor_rows = []
            for y in range(h - 1, -1, -1):
                row = bytearray()
                for x in range(w):
                    r, g, b, a = px[x, y]
                    row += bytes((b, g, r, a))
                xor_rows.append(bytes(row))
            xor_data = b"".join(xor_rows)
            and_stride = ((w + 31) // 32) * 4
            and_data = bytes(and_stride * h)
            header = struct.pack(
                "<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, len(xor_data) + len(and_data), 0, 0, 0, 0
            )
            blobs.append(header + xor_data + and_data)

    offset = 6 + 16 * len(sizes)
    directory = bytearray()
    for size, blob in zip(sizes, blobs):
        dim = 0 if size >= 256 else size
        directory += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)

    with open(path, "wb") as f:
        f.write(struct.pack("<HHH", 0, 1, len(sizes)))
        f.write(directory)
        for blob in blobs:
            f.write(blob)


def make_contact_sheet(normal: Image.Image, cleaning: Image.Image) -> Image.Image:
    sizes = [128, 64, 48, 32, 24, 16]
    pad = 24
    width = 860
    row_h = 176
    sheet = Image.new("RGB", (width, row_h * 2), (243, 244, 246))
    light = ImageDraw.Draw(sheet)
    light.rectangle([0, row_h, width, row_h * 2], fill=(24, 26, 32))
    for row, bg_img in enumerate([(243, 244, 246), (24, 26, 32)]):
        x = pad
        base = row * row_h
        for sz in sizes:
            ic = (normal if row == 0 else cleaning).resize((sz, sz), Image.Resampling.LANCZOS)
            y = base + (row_h - sz) // 2
            sheet.paste(ic, (x, y), ic)
            x += sz + 28
        big = (normal if row == 0 else cleaning).resize((140, 140), Image.Resampling.LANCZOS)
        sheet.paste(big, (width - 140 - pad, base + 18), big)
    return sheet


def main() -> None:
    ASSETS.mkdir(exist_ok=True)
    normal_imgs = {sz: render_icon(sz, NORMAL, cleaning=False) for sz in ICON_SIZES}
    clean_imgs = {sz: render_icon(sz, CLEANING, cleaning=True) for sz in ICON_SIZES}

    write_ico(ASSETS / "icon.ico", normal_imgs)
    write_ico(ASSETS / "icon_cleaning.ico", clean_imgs)

    normal_256 = render_icon(256, NORMAL)
    clean_256 = render_icon(256, CLEANING, cleaning=True)
    normal_256.save(ASSETS / "icon.png")
    clean_256.save(ASSETS / "icon_cleaning.png")

    sheet = make_contact_sheet(normal_256, clean_256)
    sheet.save(ASSETS / "icon-preview.png")
    print("icons written:", ", ".join(p.name for p in sorted(ASSETS.glob("icon*"))))


if __name__ == "__main__":
    main()
