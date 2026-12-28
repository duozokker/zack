#!/usr/bin/env python3
"""Draws the app icon and makes every icon file from it.

    python3 scripts/desktop/icons.py            write docs/brand and the icons of the app and the web
    python3 scripts/desktop/icons.py --check    fail if a file is missing or not from this drawing

A scaled picture of metal tiles is mud below 100 pixels, so those sizes are drawn for their pixels.
Needs Pillow, numpy and scipy. The results are committed, so builds do not run this.
"""
import functools
import io
import re
import struct
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

sys.dont_write_bytecode = True
import icon_art as art  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
BRAND = ROOT / "docs/brand"
OUT = "crates/zack-app/assets/icon"
WEB = "crates/zack-server/src/web"
# The name a Linux desktop looks the icon up by, the one `zack-app --install-linux` registers.
LINUX = "zack-app"

# macOS draws icons on a 1024 grid where the plate is 824 wide. The brand file is all plate.
GRID, PLATE = 1024, 824
# (type, pixels) of an .icns: 16 to 512 points, each at 1x and 2x. 16 and 32 points have no picture
# for 1x: macOS 26 puts every app that has one on a grey plate there, even if iconutil made the file.
# Without it, macOS scales a large one down: softer than a drawn one, but no plate.
ICNS = [
    (b"ic11", 32), (b"ic12", 64), (b"ic07", 128), (b"ic13", 256), (b"ic08", 256), (b"ic14", 512),
    (b"ic09", 512), (b"ic10", 1024),
]
ICO = [16, 20, 24, 32, 40, 48, 64, 256]
HICOLOR = [16, 24, 32, 48, 64, 128, 256, 512]
FAVICON = [16, 32, 48]
# Width of the plate: widths of the tiles, gap, how much of the liquid metal is left.
DRAWN = {
    16: ([3, 2, 2, 2, 3], 0, 0),
    20: ([3, 3, 2, 3, 3], 0, 0),
    24: ([3, 3, 2, 3, 3], 1, 0),
    26: ([4, 4, 4, 4, 4], 0, 0),  # a Mac's 16 points at 2x
    32: ([4, 4, 4, 4, 4], 1, 0),
    40: ([3, 3, 3, 4, 3, 3, 3], 1, 0),
    48: ([4, 4, 4, 4, 4, 4, 4], 1, .5),
    52: ([6, 6, 4, 6, 6], 2, 0),  # a Mac's 32 points at 2x
    64: ([6, 5, 5, 6, 5, 5, 6], 1, .7),
    144: ([12, 12, 12, 12, 12, 12, 12], 3, .8),  # 48 points at three pixels each
}


def png(im):
    out = io.BytesIO()
    im.save(out, "PNG", optimize=True)
    return out.getvalue()


def scaled(im, size):
    return im if im.width == size else im.resize((size, size), Image.LANCZOS, reducing_gap=3.0)


@functools.cache
def drawn(size):
    return art.small(size, *DRAWN[size])


def sized(full, size):
    return drawn(size) if size in DRAWN else scaled(full, size)


def mac(full, size):
    """On the grid of macOS, with the shadow Apple's template has: 10 down, 28 soft, 30 percent."""
    edge = (GRID - PLATE) // 2
    big = Image.new("RGBA", (GRID, GRID))
    big.paste(full.resize((PLATE, PLATE), Image.LANCZOS), (edge, edge))
    shade = Image.new("L", (GRID, GRID))
    shade.paste(big.getchannel("A").point(lambda a: a * .3), (0, 10))
    shadow = Image.new("RGBA", (GRID, GRID))
    shadow.putalpha(shade.filter(ImageFilter.GaussianBlur(14)))
    plate = {32: 26, 64: 52}.get(size)
    if not plate:
        return scaled(Image.alpha_composite(shadow, big), size)
    im = Image.new("RGBA", (size, size))
    im.paste(drawn(plate), ((size - plate) // 2,) * 2)
    return Image.alpha_composite(scaled(shadow, size), im)


def icns(full):
    body, pngs = b"", {size: png(mac(full, size)) for size in {size for _, size in ICNS}}
    for kind, size in ICNS:
        data = pngs[size]
        body += kind + struct.pack(">I", len(data) + 8) + data
    return b"icns" + struct.pack(">I", len(body) + 8) + body


def ico(full, sizes):
    images = [png(sized(full, s)) for s in sizes]
    head, at = struct.pack("<HHH", 0, 1, len(sizes)), 6 + 16 * len(sizes)
    for size, data in zip(sizes, images):
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), at)
        at += len(data)
    return head + b"".join(images)


def dots():
    """The rectangles of the wordmark: x, y, width, height, radius."""
    for rect in re.findall(r"<rect[^>]*>", (BRAND / "wordmark.svg").read_text()):
        at = dict(re.findall(r'\b(\w+)="([\d.]+)"', rect))
        yield [float(at.get(k, 0)) for k in ("x", "y", "width", "height", "rx")]


def background(k):
    """What the disk image shows behind the app and the Applications folder, `k` pixels a point.

    Finder writes the names below the icons in black over a picture, so this one is light."""
    s, w, h = 4, 640, 400  # drawn 4 times larger, then scaled down
    im = Image.new("RGB", (w * k * s, h * k * s), "#F3F4F6")
    d = ImageDraw.Draw(im)
    u = k * s
    size = 28 / 76
    left = (w - 344.95 * size) / 2
    for x, y, dw, dh, r in dots():
        x, y = left + x * size, 56 + y * size
        box = [v * u for v in (x, y, x + dw * size, y + dh * size)]
        d.rounded_rectangle(box, r * size * u, fill="#16181D")
    # From the app to the folder. The icons stand at 176 and 464, 210 down, 112 wide.
    ink, y = "#A3A8B3", 210
    d.line([v * u for v in (290, y, 350, y)], fill=ink, width=2 * u)
    for end in (y - 8, y + 8):
        d.line([v * u for v in (342, end, 350, y)], fill=ink, width=2 * u)
    for x, cy in ((290, y), (350, y), (342, y - 8), (342, y + 8)):
        d.ellipse([v * u for v in (x - 1, cy - 1, x + 1, cy + 1)], fill=ink)
    return im.resize((w * k, h * k), Image.LANCZOS)


def svg(full):
    """A flat drawing of the same icon: every tile has the colors its metal has on average."""
    def color(box):
        return "#%02x%02x%02x" % full.convert("RGB").resize((1, 1), Image.BOX, box).getpixel((0, 0))
    fills, rects = [], []
    for i, (x, y) in enumerate(art.CELLS[:-1]):
        top, low = color((x + 8, y + 8, x + 82, y + 45)), color((x + 8, y + 45, x + 82, y + 82))
        fills.append(f'<linearGradient id="t{i}" x2="0" y2="1"><stop offset=".2" stop-color="{top}"/>'
                     f'<stop offset=".8" stop-color="{low}"/></linearGradient>')
        rects.append(f'<rect x="{x}" y="{y}" width="90" height="90" rx="17" fill="url(#t{i})"/>')
    x, y = art.CELLS[-1]
    # The plate of icon_art.py, one curve a corner.
    r, h = 296, 85
    plate = (f"M{r} 0H{1024 - r}C{1024 - h} 0 1024 {h} 1024 {r}V{1024 - r}C1024 {1024 - h} {1024 - h} 1024 {1024 - r} 1024"
             f"H{r}C{h} 1024 0 {1024 - h} 0 {1024 - r}V{r}C0 {h} {h} 0 {r} 0Z")
    newline = "\n    "
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" role="img" aria-label="Zack">
  <title>Zack</title>
  <defs>
    <linearGradient id="ground" x2=".11" y2="1"><stop stop-color="#53637f"/><stop offset=".35" stop-color="#343c53"/><stop offset=".7" stop-color="#1d1f29"/><stop offset="1" stop-color="#18181e"/></linearGradient>
    <radialGradient id="glow" gradientUnits="userSpaceOnUse" cx="{x + 45}" cy="{y + 45}" r="760"><stop stop-color="#a8431f"/><stop offset=".25" stop-color="#8c3a22" stop-opacity=".9"/><stop offset=".5" stop-color="#6b3431" stop-opacity=".6"/><stop offset=".75" stop-color="#573440" stop-opacity=".25"/><stop offset="1" stop-color="#4a3040" stop-opacity="0"/></radialGradient>
    <radialGradient id="halo" gradientUnits="userSpaceOnUse" cx="{x + 45}" cy="{y + 45}" r="130"><stop offset=".3" stop-color="#ff6a2b" stop-opacity=".9"/><stop offset=".5" stop-color="#ff6a2b" stop-opacity=".4"/><stop offset=".75" stop-color="#ff6a2b" stop-opacity=".1"/><stop offset="1" stop-color="#ff6a2b" stop-opacity="0"/></radialGradient>
    <linearGradient id="lit" x2="0" y2="1"><stop stop-color="#ffb27c"/><stop offset=".42" stop-color="#ff7a35"/><stop offset="1" stop-color="#e8481a"/></linearGradient>
    <linearGradient id="rim" x2="0" y2="1"><stop stop-color="#fff" stop-opacity=".5"/><stop offset="1" stop-color="#fff" stop-opacity=".12"/></linearGradient>
    {newline.join(fills)}
  </defs>
  <path d="{plate}" fill="url(#ground)"/>
  <path d="{plate}" fill="url(#glow)"/>
  <path d="{plate}" fill="none" stroke="url(#rim)" stroke-width="4" transform="translate(2 2) scale(.99609)"/>
  <circle cx="{x + 45}" cy="{y + 45}" r="130" fill="url(#halo)"/>
  <g>{"".join(rects)}</g>
  <rect x="{x}" y="{y}" width="90" height="90" rx="17" fill="url(#lit)"/>
</svg>
'''.encode()


def files():
    """Every path below the repository with its content."""
    night, day = art.dark(), art.light()
    full = art.whole(night)
    yield "docs/brand/app-icon-1024.png", png(full)
    yield "docs/brand/app-icon-light-1024.png", png(art.whole(day, day=True))
    vector = svg(full)
    yield "docs/brand/app-icon.svg", vector
    yield f"{WEB}/favicon.ico", ico(full, FAVICON)
    yield f"{WEB}/apple-touch-icon.png", png(scaled(art.square(night), 180))
    for size in (192, 512):
        yield f"{WEB}/icon-{size}.png", png(scaled(full, size))
    yield f"{OUT}/zack.icns", icns(full)
    yield f"{OUT}/zack.ico", ico(full, ICO)
    yield f"{OUT}/notification-icon.png", png(drawn(144))
    for size in HICOLOR:
        yield f"{OUT}/hicolor/{size}x{size}/apps/{LINUX}.png", png(sized(full, size))
    yield f"{OUT}/hicolor/scalable/apps/{LINUX}.svg", vector
    for k, name in ((1, "dmg.png"), (2, "dmg@2x.png")):
        yield f"{OUT}/{name}", png(background(k))


def pictures(name, data):
    """What has to be equal and what may differ by a hair, for every image in a file.

    So a check does not depend on the version of zlib."""
    if name.endswith(".svg"):
        color = r"#([0-9a-f]{6})\b"
        text = data.decode()
        return [(re.sub(color, "#", text), np.array([list(bytes.fromhex(c)) for c in re.findall(color, text)], float))]
    starts = [m.start() for m in re.finditer(rb"\x89PNG\r\n\x1a\n", data)]
    found = [Image.open(io.BytesIO(data[s:])).convert("RGBA") for s in starts]
    return [(i.size, seen(i)) for i in found]


def seen(im):
    """The colors as strong as they show. What is nearly clear may have any color."""
    a = np.asarray(im).astype(float)
    return np.dstack([a[..., :3] * a[..., 3:] / 255, a[..., 3]])


def same(a, b):
    """Equal, except for the last bit that another processor may round the other way."""
    return [i[0] for i in a] == [i[0] for i in b] and all(abs(i[1] - j[1]).max() <= 2 for i, j in zip(a, b))


def main():
    check, bad = "--check" in sys.argv, []
    for name, data in files():
        path = ROOT / name
        if check:
            if not path.is_file() or not same(pictures(name, path.read_bytes()), pictures(name, data)):
                bad.append(name)
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        print(f"{len(data):>8}  {name}")
    if bad:
        raise SystemExit("not from this drawing, run scripts/desktop/icons.py: " + ", ".join(bad))


main()
