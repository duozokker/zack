#!/usr/bin/env python3
"""Every icon file of the desktop app, made from docs/brand. Nothing is redrawn, only scaled.

    python3 scripts/desktop/icons.py            write crates/zack-app/assets/icon
    python3 scripts/desktop/icons.py --check    fail if a file is missing or not from this drawing

Needs Pillow. The results are committed, so builds do not run this.
"""
import io
import re
import struct
import sys
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
BRAND = ROOT / "docs/brand"
OUT = ROOT / "crates/zack-app/assets/icon"
# The name a Linux desktop looks the icon up by, the one `zack-app --install-linux` registers.
LINUX = "zack-app"

# macOS draws icons on a 1024 grid where the plate is 824 wide. The brand file is all plate.
GRID, PLATE = 1024, 824
# (type, pixels) of an .icns: 16 to 512 points, each at 1x and 2x.
ICNS = [
    (b"ic04", 16), (b"ic11", 32), (b"ic05", 32), (b"ic12", 64), (b"ic07", 128),
    (b"ic13", 256), (b"ic08", 256), (b"ic14", 512), (b"ic09", 512), (b"ic10", 1024),
]
ICO = [16, 20, 24, 32, 40, 48, 64, 256]
HICOLOR = [16, 24, 32, 48, 64, 128, 256, 512]


def png(im):
    out = io.BytesIO()
    im.save(out, "PNG", optimize=True)
    return out.getvalue()


def scaled(im, size):
    return im if im.width == size else im.resize((size, size), Image.LANCZOS, reducing_gap=3.0)


def packed(channel):
    """The run lengths of .icns: up to 128 bytes as they are, or one byte 3 to 130 times."""
    out, plain, i = bytearray(), bytearray(), 0

    def flush():
        for at in range(0, len(plain), 128):
            part = plain[at:at + 128]
            out.append(len(part) - 1)
            out.extend(part)
        plain.clear()

    while i < len(channel):
        n = 1
        while n < 130 and i + n < len(channel) and channel[i + n] == channel[i]:
            n += 1
        if n >= 3:
            flush()
            out += bytes([n + 125, channel[i]])
        else:
            plain.extend(channel[i:i + n])
        i += n
    flush()
    return bytes(out)


def argb(im):
    r, g, b, a = im.convert("RGBA").split()
    return b"ARGB" + b"".join(packed(c.tobytes()) for c in (a, r, g, b))


def icns(im):
    body = b""
    for kind, size in ICNS:
        # The two smallest at 1x have to be ARGB. Finder shows a PNG there as noise.
        data = (argb if kind in (b"ic04", b"ic05") else png)(scaled(im, size))
        body += kind + struct.pack(">I", len(data) + 8) + data
    return b"icns" + struct.pack(">I", len(body) + 8) + body


def ico(im):
    images = [png(scaled(im, s)) for s in ICO]
    head, at = struct.pack("<HHH", 0, 1, len(ICO)), 6 + 16 * len(ICO)
    for size, data in zip(ICO, images):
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


def files():
    full = Image.open(BRAND / "app-icon-1024.png").convert("RGBA")
    mac = Image.new("RGBA", (GRID, GRID))
    edge = (GRID - PLATE) // 2
    mac.paste(full.resize((PLATE, PLATE), Image.LANCZOS), (edge, edge))
    yield "zack.icns", icns(mac)
    yield "zack.ico", ico(full)
    yield "notification-icon.png", png(scaled(full, 256))
    for size in HICOLOR:
        yield f"hicolor/{size}x{size}/apps/{LINUX}.png", png(scaled(full, size))
    yield f"hicolor/scalable/apps/{LINUX}.svg", (BRAND / "app-icon.svg").read_bytes()
    for k, name in ((1, "dmg.png"), (2, "dmg@2x.png")):
        yield name, png(background(k))


def pictures(name, data):
    """Every image in a file, so a check does not depend on the version of zlib."""
    if name.endswith(".svg"):
        return data
    starts = [m.start() for m in re.finditer(rb"\x89PNG\r\n\x1a\n", data)]
    found = [Image.open(io.BytesIO(data[s:])).convert("RGBA") for s in starts]
    return [(i.size, i.tobytes()) for i in found]


def main():
    check, bad = "--check" in sys.argv, []
    for name, data in files():
        path = OUT / name
        if check:
            if not path.is_file() or pictures(name, path.read_bytes()) != pictures(name, data):
                bad.append(name)
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        print(f"{len(data):>8}  {path.relative_to(ROOT)}")
    if bad:
        raise SystemExit("not from docs/brand, run scripts/desktop/icons.py: " + ", ".join(bad))


main()
