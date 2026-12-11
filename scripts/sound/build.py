"""Build Zack's UI sound palette ("Glut im Glas") with Earshot.

Usage (from repo root, with Earshot + hash-pinned render deps in a temp venv):
    uv venv -p 3.12 /tmp/earshot-venv
    uv pip install -p /tmp/earshot-venv/bin/python --require-hashes -r scripts/sound/requirements-render.txt
    uv pip install -p /tmp/earshot-venv/bin/python --no-deps \
      "earshot @ git+https://github.com/Leonxlnx/earshot.git@7a7f7c5c70d4a763a1eca4b3666af7c77e313f97"

    /tmp/earshot-venv/bin/python scripts/sound/build.py --check   # verify committed sprite + maps match
    /tmp/earshot-venv/bin/python scripts/sound/build.py           # rebuild takes, sprite and maps from recipes/

What this does:
1. Reads the committed Earshot JSON recipes in `scripts/sound/recipes/<cue>.json` as read-only inputs
   (pass `--write-recipes` only when intentionally regenerating recipes from `cues_spec()`).
2. Renders each 48 kHz mono take with `earshot make --recipe ... -o ... --mono`.
3. Packs all takes into one 48 kHz sprite with `earshot pack ... --gap 0.02 --mono`.
4. Applies a 2nd-order 30 Hz causal DC-blocking high-pass and a 2nd-order 5.5 kHz warm smoked-glass
   low-pass, resamples to 24 kHz 16-bit PCM mono WAV with soxr (VHQ), and computes per-role linear
   gains aiming at an all-day quiet RMS (clamped inside each role's peak window with 0.5 dB margin).
5. In default mode, writes `scripts/sound/zack-ui.wav` and `scripts/sound/palette.json`, and syncs both
   into `apps/web` and `apps/desktop` so web and desktop ship byte-identical audio and gains.
   In `--check` mode, renders into a temporary directory and verifies byte-for-byte equality against
   the committed WAV and JSON maps without touching the working tree.

Provenance: every layer is a catalogue design from Earshot 1.0.0 (MIT License, Copyright (c) 2026
Leon Lin, commit 7a7f7c5c70d4a763a1eca4b3666af7c77e313f97), learned from public-domain recordings
or synthesized by Earshot. Nothing is copied from any other product.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile

import numpy as np
import soundfile as sf
import soxr
from scipy.signal import butter, sosfilt

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
EARSHOT = os.environ.get(
    "EARSHOT_BIN",
    os.path.join(os.path.dirname(sys.executable), "earshot"),
)

SR_OUT = 24000
GAP = 0.02
SPRITE_NAME = "zack-ui.wav"

# Output level targets per role: ((peak_min_dbfs, peak_max_dbfs), active_rms_aim_dbfs).
# Mixed ~3.5-4.5 dB quieter than a marketing website so cues stay unobtrusive all day
# alongside music, calls, and colleagues.
LEVEL: dict[str, tuple[tuple[float, float], float]] = {
    "press": ((-24.0, -20.0), -35.0),
    "toggle": ((-24.0, -20.0), -35.0),
    "complete": ((-22.0, -18.0), -33.0),
    "clear": ((-23.0, -19.0), -34.0),
    "drop": ((-23.0, -19.0), -34.0),
    "copy": ((-21.0, -17.0), -32.5),
    "success": ((-21.0, -17.0), -32.5),
    "error": ((-21.0, -17.0), -32.5),
}

# Subtle engine detune (+- cents) for cues that may repeat during a work session.
DETUNE_CENTS: dict[str, int] = {
    "press": 12,
    "toggle": 10,
    "complete": 12,
    "clear": 12,
    "drop": 14,
    "copy": 0,
    "success": 0,
    "error": 0,
}

ORDER = [
    "press_1",
    "press_2",
    "toggle",
    "complete_1",
    "complete_2",
    "clear_1",
    "clear_2",
    "drop",
    "copy",
    "success",
    "error",
]


def layer(sound: str, **kw: object) -> dict[str, object]:
    """Build one Earshot recipe layer with at least a 40 Hz high-pass to prevent DC offset."""
    hp = kw.get("highpass", 40)
    kw["highpass"] = max(int(hp), 40)
    return {"sound": sound, **kw}


def cues_spec() -> dict[str, dict[str, object]]:
    """Smoked glass and warm wood/felt: soft attack, non-melodic, fast damp."""

    def smoked_glass(
        seed: int = 0,
        pitch: float = -6.0,
        length: float = 0.045,
        lp: int = 4200,
        hp: int = 240,
        gain: float = 0.0,
        at: float = 0.0,
        fade_in: float = 0.0012,
    ) -> dict[str, object]:
        return layer(
            "tick/glass",
            seed=seed,
            pitch=pitch,
            cut=[0, length],
            fade_in=fade_in,
            decay=length * 0.85,
            highpass=hp,
            lowpass=lp,
            gain=gain,
            at=at,
        )

    def glass_body(
        seed: int = 0,
        pitch: float = 0.0,
        length: float = 0.04,
        lp: int = 3200,
        gain: float = -6.0,
        at: float = 0.0,
        fade_in: float = 0.001,
    ) -> dict[str, object]:
        return layer(
            "tap/glass",
            seed=seed,
            pitch=pitch,
            cut=[0, length],
            fade_in=fade_in,
            decay=length * 0.85,
            highpass=60,
            lowpass=lp,
            gain=gain,
            at=at,
        )

    def warm_wood(
        seed: int = 0,
        pitch: float = -2.0,
        length: float = 0.04,
        lp: int = 3600,
        hp: int = 180,
        gain: float = -8.0,
        at: float = 0.0,
        fade_in: float = 0.001,
    ) -> dict[str, object]:
        return layer(
            "tick/wood",
            seed=seed,
            pitch=pitch,
            cut=[0, length],
            fade_in=fade_in,
            decay=length * 0.85,
            highpass=hp,
            lowpass=lp,
            gain=gain,
            at=at,
        )

    def desk_glass(
        seed: int = 0,
        pitch: float = -3.0,
        length: float = 0.055,
        lp: int = 4000,
        gain: float = 0.0,
        at: float = 0.0,
        fade_in: float = 0.0012,
    ) -> dict[str, object]:
        return layer(
            "glass/set",
            seed=seed,
            pitch=pitch,
            cut=[0, length],
            fade_in=fade_in,
            decay=length * 0.8,
            highpass=90,
            lowpass=lp,
            gain=gain,
            at=at,
        )

    cues: dict[str, dict[str, object]] = {}

    # 1. press: primary chrome button press — short, clean smoked-glass tap with light wood warmth
    for idx, (seed, pitch) in enumerate([(0, -5.0), (1, -5.4)], start=1):
        cues[f"press_{idx}"] = {
            "says": "a soft damped tap on smoked glass",
            "dur": 0.045,
            "layers": [
                smoked_glass(seed=seed, pitch=pitch, length=0.045, lp=4600, hp=220, gain=0.0, fade_in=0.0006),
                glass_body(seed=seed, pitch=0.0, length=0.038, lp=3600, gain=-10.0, fade_in=0.0006),
                warm_wood(seed=seed, pitch=-2.0, length=0.036, lp=3600, hp=200, gain=-8.0, fade_in=0.0006),
            ],
        }

    # 2. toggle: switch flip — soft mechanical glass-and-latch detent
    cues["toggle"] = {
        "says": "a quiet soft switch detent on glass and wood",
        "dur": 0.044,
        "layers": [
            layer(
                "toggle/latch",
                seed=1,
                pitch=-2.0,
                cut=[0, 0.044],
                fade_in=0.0008,
                decay=0.034,
                highpass=140,
                lowpass=4200,
                gain=0.0,
            ),
            warm_wood(seed=0, pitch=-4.0, length=0.038, lp=3200, gain=-7.0, fade_in=0.0008),
        ],
    }

    # 3. complete: ticking off a task — warm smoked glass settling cleanly onto wood, 2 variants
    for idx, (seed, pitch) in enumerate([(0, -4.5), (2, -4.9)], start=1):
        cues[f"complete_{idx}"] = {
            "says": "a warm damped glass tap settling on wood",
            "dur": 0.064,
            "layers": [
                smoked_glass(seed=seed, pitch=pitch, length=0.064, lp=4600, hp=200, gain=0.0, fade_in=0.0008),
                glass_body(seed=seed, pitch=0.0, length=0.052, lp=3200, gain=-9.0, fade_in=0.0008),
                warm_wood(seed=seed, pitch=-3.0, length=0.045, lp=3400, gain=-6.5, fade_in=0.0008),
            ],
        }

    # 4. clear: answering or clearing an Inbox card — lighter, drier smoked glass tap, 2 variants
    for idx, (seed, pitch) in enumerate([(1, -3.5), (3, -3.9)], start=1):
        cues[f"clear_{idx}"] = {
            "says": "a light dry glass and wood tap clearing a card",
            "dur": 0.052,
            "layers": [
                smoked_glass(seed=seed, pitch=pitch, length=0.052, lp=4800, hp=340, gain=0.0, fade_in=0.0008),
                warm_wood(seed=seed, pitch=-1.0, length=0.042, lp=3800, hp=240, gain=-5.5, fade_in=0.0008),
            ],
        }

    # 5. drop: settling a dragged task/card/page — soft smoked glass set down on a wooden desk
    cues["drop"] = {
        "says": "a glass piece set softly onto a wooden desk",
        "dur": 0.055,
        "layers": [
            desk_glass(seed=0, pitch=-3.0, length=0.055, lp=4200, gain=0.0, fade_in=0.0008),
            warm_wood(seed=1, pitch=-5.0, length=0.046, lp=2800, hp=120, gain=-5.0, fade_in=0.0008),
        ],
    }

    # 6. copy: copying a prompt / link / code — crisp soft two-part smoked glass double-tap (unison)
    cues["copy"] = {
        "says": "two tiny soft taps on smoked glass",
        "dur": 0.104,
        "layers": [
            smoked_glass(seed=0, pitch=-3.5, length=0.044, lp=4800, hp=320, gain=0.0, at=0.0, fade_in=0.0006),
            warm_wood(seed=0, pitch=-1.5, length=0.036, lp=3800, gain=-7.5, at=0.0, fade_in=0.0006),
            smoked_glass(seed=1, pitch=-3.5, length=0.05, lp=4000, hp=320, gain=-5.0, at=0.052, fade_in=0.0008),
            warm_wood(seed=1, pitch=-1.5, length=0.04, lp=3200, gain=-10.0, at=0.052, fade_in=0.0008),
        ],
    }

    # 7. success: completion after something that took a moment — warm two-part glass settle (non-melodic)
    cues["success"] = {
        "says": "a warm tap on thick glass followed by its soft damped settle",
        "dur": 0.132,
        "layers": [
            smoked_glass(seed=0, pitch=-5.5, length=0.06, lp=4400, hp=200, gain=0.0, at=0.0, fade_in=0.0008),
            glass_body(seed=0, pitch=0.0, length=0.05, lp=3200, gain=-9.5, at=0.0, fade_in=0.0008),
            smoked_glass(seed=2, pitch=-5.5, length=0.064, lp=3000, hp=200, gain=-6.0, at=0.064, fade_in=0.001),
            warm_wood(seed=1, pitch=-4.0, length=0.05, lp=2800, gain=-8.0, at=0.064, fade_in=0.001),
        ],
    }

    # 8. error: an error that needs attention — muted low double-knock on wood, no alarm or buzz
    cues["error"] = {
        "says": "two muted low wooden knocks",
        "dur": 0.114,
        "layers": [
            layer(
                "knock/soft",
                seed=0,
                pitch=-3.0,
                cut=[0, 0.052],
                fade_in=0.0018,
                decay=0.042,
                highpass=70,
                lowpass=1900,
                gain=0.0,
                at=0.0,
            ),
            layer(
                "knock/soft",
                seed=1,
                pitch=-4.0,
                cut=[0, 0.056],
                fade_in=0.002,
                decay=0.044,
                highpass=70,
                lowpass=1500,
                gain=-3.0,
                at=0.056,
            ),
        ],
    }

    return cues


def run(cmd: list[str]) -> str:
    proc = subprocess.run(cmd, cwd=HERE, capture_output=True, text=True)
    if proc.returncode:
        raise SystemExit(f"{' '.join(cmd)}\n{proc.stdout}\n{proc.stderr}")
    return proc.stdout


def active_rms(y: np.ndarray, sr: int) -> tuple[float, float]:
    a = np.abs(y)
    pk = float(a.max())
    if pk <= 0.0:
        return 1e-12, 1e-12
    on = int(np.argmax(a > pk * 0.01))
    win = max(1, int(round(sr * 0.001)))
    env = np.sqrt(np.convolve(y * y, np.ones(win) / win, mode="same"))
    above = np.nonzero(env > env.max() * 0.01)[0]
    end = int(above[-1]) + 1 if len(above) else len(y)
    return float(np.sqrt(np.mean(y[on : max(end, on + win)] ** 2))), pk


def role_of(name: str) -> str:
    return name.split("_")[0]


def write_json(path: str, data: object) -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(data, fh, indent=2)
        fh.write("\n")


def render_from_recipes(
    recipes_dir: str,
    takes_dir: str,
    build_dir: str,
    sprite_out: str,
) -> tuple[dict[str, object], dict[str, object]]:
    os.makedirs(takes_dir, exist_ok=True)
    os.makedirs(build_dir, exist_ok=True)

    made_with: dict[str, str] = {}
    says: dict[str, str] = {}

    for name in ORDER:
        recipe_path = os.path.join(recipes_dir, f"{name}.json")
        if not os.path.isfile(recipe_path):
            raise SystemExit(
                f"Missing recipe {recipe_path}. Run with --write-recipes to generate from cues_spec()."
            )
        with open(recipe_path, encoding="utf-8") as fh:
            recipe = json.load(fh)
        says[name] = str(recipe.get("says", ""))
        take_path = os.path.join(takes_dir, f"{name}.wav")
        out = run(
            [
                EARSHOT,
                "make",
                "--recipe",
                os.path.abspath(recipe_path),
                "-o",
                os.path.abspath(take_path),
                "--mono",
            ]
        )
        made_with[name] = out.strip().splitlines()[0]
        print(out.strip())

    takes = [os.path.abspath(os.path.join(takes_dir, f"{n}.wav")) for n in ORDER]
    packed_48k = os.path.join(build_dir, "sprite-48k.wav")
    print(
        run(
            [
                EARSHOT,
                "pack",
                *takes,
                "-o",
                os.path.abspath(packed_48k),
                "--gap",
                str(GAP),
                "--mono",
            ]
        ).strip()
    )

    with open(os.path.splitext(packed_48k)[0] + ".json", encoding="utf-8") as fh:
        smap = json.load(fh)["sprite"]

    y, sr = sf.read(packed_48k)
    y = y if y.ndim == 1 else y.mean(1)
    # 30 Hz causal DC block + gentle 2nd-order 5.5 kHz warm smoked-glass low-pass
    y = sosfilt(butter(2, 30, "highpass", fs=sr, output="sos"), y)
    y = sosfilt(butter(2, 5500, "lowpass", fs=sr, output="sos"), y)
    y_out = soxr.resample(y, sr, SR_OUT, quality="VHQ")

    os.makedirs(os.path.dirname(sprite_out), exist_ok=True)
    sf.write(sprite_out, y_out, SR_OUT, subtype="PCM_16")
    # Re-read the exact 16-bit PCM quantized samples that browsers and desktop play
    y_quant, _ = sf.read(sprite_out)

    gains: dict[str, float] = {}
    for role, ((p0, p1), aim) in LEVEL.items():
        names = [n for n in ORDER if role_of(n) == role]
        rms_list, pk_list = [], []
        for n in names:
            off, dur = smap[n][:2]
            a = int(round(off / 1000 * SR_OUT))
            b = int(round((off + dur) / 1000 * SR_OUT))
            r, p = active_rms(y_quant[a:b], SR_OUT)
            rms_list.append(r)
            pk_list.append(p)
        g = 10 ** (aim / 20) / float(np.mean(rms_list))
        hi = 10 ** ((p1 - 0.5) / 20) / max(pk_list)
        lo = 10 ** ((p0 + 0.5) / 20) / min(pk_list)
        gains[role] = round(float(min(max(g, lo), hi)), 4)

    roles: dict[str, object] = {}
    for role in LEVEL:
        names = [n for n in ORDER if role_of(n) == role]
        roles[role] = {
            "variants": [
                {"name": n, "offset_ms": smap[n][0], "duration_ms": smap[n][1]}
                for n in names
            ],
            "gain": gains[role],
            "detune_cents": DETUNE_CENTS[role],
        }

    palette: dict[str, object] = {
        "name": "zack-ui",
        "material": "Smoked glass and warm wood/felt (Glut im Glas)",
        "sprite": SPRITE_NAME,
        "sample_rate": SR_OUT,
        "format": f"WAV, 16-bit PCM, {SR_OUT} Hz, mono",
        "bytes": os.path.getsize(sprite_out),
        "map": {n: smap[n][:2] for n in ORDER},
        "gains": gains,
        "detune_cents": DETUNE_CENTS,
        "roles": roles,
        "says": says,
        "made_with": made_with,
    }
    runtime_palette: dict[str, object] = {
        "sprite": SPRITE_NAME,
        "sampleRate": SR_OUT,
        "map": palette["map"],
        "gains": palette["gains"],
        "detuneCents": palette["detune_cents"],
    }
    return palette, runtime_palette


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        h.update(fh.read())
    return h.hexdigest()


def verify_against_committed(
    generated_wav: str,
    palette: dict[str, object],
    runtime_palette: dict[str, object],
) -> None:
    expected_sha = sha256_file(generated_wav)
    with open(generated_wav, "rb") as fh:
        generated_bytes = fh.read()

    wav_targets = [
        os.path.join(HERE, SPRITE_NAME),
        os.path.join(REPO, "apps", "web", "public", "sound", SPRITE_NAME),
        os.path.join(REPO, "apps", "desktop", "assets", "sound", SPRITE_NAME),
    ]
    mismatches: list[str] = []
    for target in wav_targets:
        if not os.path.isfile(target):
            mismatches.append(f"missing WAV: {target}")
            continue
        with open(target, "rb") as fh:
            committed = fh.read()
        if committed != generated_bytes:
            mismatches.append(
                f"WAV mismatch at {target}: committed sha256={sha256_file(target)} != generated {expected_sha}"
            )

    palette_path = os.path.join(HERE, "palette.json")
    with open(palette_path, encoding="utf-8") as fh:
        committed_palette = json.load(fh)
    # `made_with` embeds the output take path; compare all structural & acoustic fields.
    cmp_gen = {k: v for k, v in palette.items() if k != "made_with"}
    cmp_com = {k: v for k, v in committed_palette.items() if k != "made_with"}
    if cmp_com != cmp_gen:
        mismatches.append(f"palette.json mismatch at {palette_path}")

    for target in (
        os.path.join(REPO, "apps", "web", "src", "settings", "sound-palette.json"),
        os.path.join(REPO, "apps", "desktop", "assets", "sound", "palette.json"),
    ):
        with open(target, encoding="utf-8") as fh:
            committed_rt = json.load(fh)
        if committed_rt != runtime_palette:
            mismatches.append(f"runtime map mismatch at {target}")

    if mismatches:
        raise SystemExit("Reproducibility check FAILED:\n  - " + "\n  - ".join(mismatches))

    print(
        f"CHECK OK: {len(generated_bytes)} bytes (sha256 {expected_sha[:16]}...) "
        f"match scripts/sound, apps/web, and apps/desktop byte-for-byte; all maps match."
    )


def main() -> None:
    parser = argparse.ArgumentParser(description="Build or verify Zack's UI sound palette.")
    parser.add_argument(
        "--check",
        action="store_true",
        help="Render from read-only recipes into a temp dir and verify committed WAV + maps match.",
    )
    parser.add_argument(
        "--write-recipes",
        action="store_true",
        help="Explicitly regenerate scripts/sound/recipes/*.json from cues_spec() before building.",
    )
    args = parser.parse_args()

    if not os.path.isfile(EARSHOT):
        raise SystemExit(
            f"Earshot CLI not found at {EARSHOT}. Set EARSHOT_BIN or run from the Earshot venv."
        )

    recipes_dir = os.path.join(HERE, "recipes")
    if args.write_recipes:
        if args.check:
            raise SystemExit("--write-recipes cannot be combined with --check")
        os.makedirs(recipes_dir, exist_ok=True)
        cues = cues_spec()
        for name in ORDER:
            recipe = {"name": f"zack_{name}", **cues[name]}
            write_json(os.path.join(recipes_dir, f"{name}.json"), recipe)

    if args.check:
        with tempfile.TemporaryDirectory(prefix="zack-sound-check-") as tmp:
            takes_dir = os.path.join(tmp, "takes")
            build_dir = os.path.join(tmp, "build")
            sprite_out = os.path.join(tmp, SPRITE_NAME)
            palette, runtime_palette = render_from_recipes(
                recipes_dir, takes_dir, build_dir, sprite_out
            )
            verify_against_committed(sprite_out, palette, runtime_palette)
        return

    takes_dir = os.path.join(HERE, "takes")
    build_dir = os.path.join(HERE, "build")
    sprite_path = os.path.join(HERE, SPRITE_NAME)
    palette, runtime_palette = render_from_recipes(
        recipes_dir, takes_dir, build_dir, sprite_path
    )

    palette_path = os.path.join(HERE, "palette.json")
    write_json(palette_path, palette)

    # Sync sprite and palette map into both apps (runtime ships only these small files)
    web_wav = os.path.join(REPO, "apps", "web", "public", "sound", SPRITE_NAME)
    web_pal = os.path.join(REPO, "apps", "web", "src", "settings", "sound-palette.json")
    desk_wav = os.path.join(REPO, "apps", "desktop", "assets", "sound", SPRITE_NAME)
    desk_pal = os.path.join(REPO, "apps", "desktop", "assets", "sound", "palette.json")

    for dst in (web_wav, desk_wav):
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copy2(sprite_path, dst)

    for dst in (web_pal, desk_pal):
        write_json(dst, runtime_palette)

    # Clean intermediate 48k packed build file so only recipes, takes, sprite and map remain
    shutil.rmtree(build_dir, ignore_errors=True)

    print(
        f"zack-ui: {int(palette['bytes']) / 1024:.1f} KiB ({palette['bytes']} bytes), "
        f"gains {palette['gains']}"
    )


if __name__ == "__main__":
    main()
