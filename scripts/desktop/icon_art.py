"""Draws the app icon: a Z of metal tiles, one of them lit, because somebody needs you.

`dark()` is the icon, `light()` the same for a light ground. Both return the pieces (ground, tiles,
lit tile) and `whole()` puts them on the plate. The liquid metal of the dark one is a picture of its own,
docs/brand/app-icon-metal.png. Everything else is calculated, in linear light, at twice the size.

Needs numpy and scipy. Only icons.py uses this.
"""
import functools
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import gaussian_filter, zoom

METAL = Path(__file__).resolve().parents[2] / "docs/brand/app-icon-metal.png"
N, SS = 1024, 2
S = N * SS
# The Z of the wordmark, 7 by 7. The last tile is the lit one.
Z = ["#######", "#######", "    ###", "  ###  ", "###    ", "#######", "#######"]
CELLS = [(161 + 102 * c, 161 + 102 * r) for r, row in enumerate(Z) for c, x in enumerate(row) if x == "#"]
TILE, ROUND, LIT = 90, 17, len(CELLS) - 1

yy, xx = np.mgrid[0:S, 0:S].astype(np.float32)
xx, yy = (xx + .5) / SS, (yy + .5) / SS


def lin(c):
    c = np.array([int(c[i:i + 2], 16) for i in (1, 3, 5)], np.float32) / 255 if isinstance(c, str) else c
    return np.where(c <= .04045, c / 12.92, ((c + .055) / 1.055) ** 2.4)


def enc(c):
    c = np.clip(c, 0, 1)
    return np.where(c <= .0031308, c * 12.92, 1.055 * c ** (1 / 2.4) - .055)


def smooth(a, b, v):
    t = np.clip((v - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def ramp(t, stops):
    at, colors = [p for p, _ in stops], [lin(c) for _, c in stops]
    return np.stack([np.interp(t, at, [c[i] for c in colors]) for i in range(3)], -1).astype(np.float32)


def over(below, color, a):
    return below * (1 - a[..., None]) + color * a[..., None]


def spot(x, y, r, p=2.0):
    return np.exp(-((np.hypot(xx - x, yy - y) / r) ** p))


def blur(mask, down, r):
    return gaussian_filter(np.roll(mask, down * SS, 0), r * SS)


def corner(x, y, half, r, n, part=np.s_[:]):
    """Distance to a square with round corners, below 0 inside. n = 2 is a circle, more is softer."""
    qx, qy = np.abs(xx[part] - x) - half + r, np.abs(yy[part] - y) - half + r
    a, b = np.maximum(qx, 0), np.maximum(qy, 0)
    return (a ** n + b ** n) ** (1 / n) + np.minimum(np.maximum(qx, qy), 0) - r


PLATE = corner(512, 512, 512, 296, 2.62)
OWN = np.full((S, S), -1, np.int16)
D = np.full((S, S), 1e3, np.float32)
for i, (x, y) in enumerate(CELLS):
    part = np.s_[(y - 30) * SS:(y + 120) * SS, (x - 30) * SS:(x + 120) * SS]
    d = corner(x + 45, y + 45, TILE / 2, ROUND, 2, part)
    D[part], OWN[part] = np.where(d < D[part], d, D[part]), np.where(d < D[part], i, OWN[part])
TILES = 1 - smooth(-.6, .6, D)
ONE = TILES * (OWN == LIT)
gy, gx = np.gradient(D, 1 / SS)
g = np.maximum(np.hypot(gx, gy), 1e-4)
NX, NY = gx / g, gy / g
FROM_LIGHT = np.clip(NX * -.55 + NY * -.835, 0, 1) ** 1.5  # above, a little to the left


def edge(at, width):
    return np.exp(-(np.abs(D + at) / width) ** 2)


def light_up(ground, tiles, reach=1.0):
    """The lit tile throws its light on the ground and on the edges of its neighbours."""
    x, y = CELLS[LIT]
    c = lin("#FF6A2B")
    near = blur(ONE, 0, 30) * 1.5 + blur(ONE, 0, 10) * .6
    ground = ground + (near * .85 + spot(x + 45, y + 45, 330 * reach, 1.5) * .34)[..., None] * c
    tiles = tiles + (near * .55 * (.35 + edge(2.5, 3)))[..., None] * c
    face = ramp(np.clip((yy - y) / 90, 0, 1), [(0, "#FFC793"), (.42, "#FF7A35"), (1, "#E8481A")])
    face = face + spot(x + 45, y + 38, 34)[..., None] * np.array([.32, .16, .05], np.float32)
    face = face + (FROM_LIGHT * edge(1.7, 1.6) * .8)[..., None]
    return ground, tiles, face


@functools.cache
def night():
    ground = ramp(np.clip((yy * .9 + xx * .1) / 1024, 0, 1), [(0, "#2A3140"), (.35, "#12161F"), (1, "#050609")])
    return ground + spot(130, -60, 640)[..., None] * lin("#7E9BCB") * .30


def dark():
    ground = night() * (1 - np.clip(blur(TILES, 7, 8) * .6, 0, 1)[..., None])
    metal = Image.open(METAL).convert("RGB").resize((S, S), Image.LANCZOS)
    metal = lin(np.asarray(metal, np.float32) / 255)
    return light_up(ground, over(ground, metal, 1 - smooth(-1.9, -.7, D)))


def light():
    ground = ramp(np.clip(yy / 1024, 0, 1), [(0, "#FFFFFF"), (.6, "#EEF1F6"), (1, "#D5DBE6")])
    ground = ground * (1 - spot(1000, 1040, 520)[..., None] * (1 - lin("#C3D2EE")) * .5)
    ground = ground * (1 - np.clip((blur(TILES, 11, 13) + blur(TILES, 3, 3) * .7) * .38, 0, 1)[..., None])

    # A wavy surface that mirrors a studio, and every tile is a little pillow of its own.
    def waves(k, seed):
        z = zoom(np.random.default_rng(seed).normal(size=(k, k)).astype(np.float32), S / (k - 4), order=3)
        c = (z.shape[0] - S) // 2
        return z[c:c + S, c:c + S]
    wy, wx = np.gradient(gaussian_filter(waves(16, 47) + .35 * waves(32, 48), 3 * SS))
    k, pillow = 100 * SS * .55 * .75, (1 - np.clip(-D / 15, 0, 1)) ** 2 * 1.1
    tilt = np.tanh((wy * k + NY * pillow) * .75 + (wx * k + NX * pillow) * .35) * .5 + .5
    steel = ramp(tilt, [(0, "#D5DEEC"), (.12, "#8E9AB0"), (.26, "#3A4354"), (.42, "#131822"), (.58, "#0A0D13"),
                        (.70, "#262E3C"), (.82, "#76839B"), (.91, "#DCE5F3"), (1, "#4B566A")])
    steel = steel * (1 - .5 * edge(.9, 1.4))[..., None] + (FROM_LIGHT * edge(2.2, 1.5) * .5)[..., None]
    return light_up(ground, steel, reach=.7)


def picture(color, alpha=None):
    noise = (np.random.default_rng(3).random((S, S))[..., None] - .5) / 255  # no bands in the gradient
    a = np.ones((S, S), np.float32) if alpha is None else alpha
    p = np.dstack([np.clip(enc(color) + noise, 0, 1) * a[..., None], a])
    p = p.reshape(N, SS, N, SS, 4).mean((1, 3))
    p[..., :3] /= np.maximum(p[..., 3:], 1e-6)
    return Image.fromarray((np.clip(p, 0, 1) * 255 + .5).astype(np.uint8), "RGBA")


def shrunk(a, size):
    return np.asarray(Image.fromarray(a.astype(np.float32)).resize((size, size), Image.BOX))


def small(size, columns, gap, metal=0.0):
    """The dark icon drawn for a few pixels: every tile begins and ends on one, nothing is blurred.

    `columns` are the widths of the tiles, and the heights of the rows. With five of them the Z has
    one tile where the large one has two. `metal` is how much the tiles keep of the liquid metal."""
    z = Z if len(columns) == 7 else ["#####", "   ##", " ### ", "##   ", "#####"]
    left = (size - sum(columns) - gap * (len(columns) - 1)) // 2
    at = [left + sum(columns[:i]) + gap * i for i in range(len(columns))]
    ground = np.stack([shrunk(night()[..., i], size) for i in range(3)], -1)
    middle, far = at[-1] + columns[-1] / 2, np.arange(size) + .5
    far = np.hypot(far - middle, far[:, None] - middle) / size
    glow = np.exp(-(far / .32) ** 1.5) * .34 + np.exp(-(far / (.45 * columns[-1] / size + .04)) ** 2) * .25
    img = (ground + glow[..., None] * lin("#FF6A2B")) * .8
    cells = [(c, r) for r, row in enumerate(z) for c, x in enumerate(row) if x == "#"]
    picture = Image.open(METAL).convert("RGB")
    for c, r in cells:
        w, h = columns[c], columns[r]
        down = ((np.arange(h) + .5) / h)[:, None, None]
        face = lin("#FFFFFF") * (1 - down) + lin("#BFCADF") * down
        if (c, r) == cells[-1]:
            face = lin("#FF9A55") * (1 - down) + lin("#FF5A1E") * down
        elif metal:
            x, y = CELLS[cells.index((c, r))]
            tile = picture.resize((w, h), Image.BOX, (x + 4, y + 4, x + 86, y + 86))
            face = face * (1 - metal) + lin(np.asarray(tile, np.float32) / 255) * metal
        img[at[r]:at[r] + h, at[c]:at[c] + w] = face
    inside = shrunk(1 - smooth(-.75, .75, PLATE), size)
    rim = shrunk(np.clip(1 + PLATE * size / 1024, 0, 1) * (PLATE < 0) * (.03 + .16 * np.clip(1 - yy / 1024, 0, 1) ** 1.5), size)
    img = np.dstack([enc(img + rim[..., None]), inside])
    return Image.fromarray((np.clip(img, 0, 1) * 255 + .5).astype(np.uint8), "RGBA")


def square(pieces):
    """Without the plate, up to all four corners, for systems that cut the corners themselves."""
    ground, tiles, lit = pieces
    return picture(over(over(ground, tiles, TILES), lit, ONE)).convert("RGB")


def whole(pieces, day=False):
    """The finished icon on its plate, with a hairline along the edge, brighter above."""
    ground, tiles, lit = pieces
    line = np.exp(-(np.abs(PLATE + 2.2) / 1.7) ** 2)
    img = over(over(ground, tiles, TILES), lit, ONE)
    img = img + (line * (.10 + .55 * np.clip(1 - yy / 1024, 0, 1) ** 1.5) * (.6 if day else .55))[..., None]
    if day:
        img = img * (1 - (line * .10 * (yy / 1024))[..., None])
    return picture(img, 1 - smooth(-.75, .75, PLATE))
