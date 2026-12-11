"""Measure every cue in Zack's UI sound palette as browsers and desktop play it.

Usage:
    python scripts/sound/measure.py

Measures each cue cut out of `scripts/sound/zack-ui.wav` at the offset and duration in
`scripts/sound/palette.json`, multiplied by its role gain. Checks against Zack's all-day
quiet targets, writes `scripts/sound/measurements.json`, and exits non-zero on any miss.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys

import numpy as np
import soundfile as sf
from scipy.signal import find_peaks

HERE = os.path.dirname(os.path.abspath(__file__))

# role: ((dur_min_ms, dur_max_ms), (peak_min_dbfs, peak_max_dbfs), (attack_min_ms, attack_max_ms), t40_max_ms)
TARGETS: dict[str, tuple[tuple[float, float], tuple[float, float], tuple[float, float], float | None]] = {
    "press": ((30, 55), (-24.0, -20.0), (0.8, 5.0), 48.0),
    "toggle": ((30, 55), (-24.0, -20.0), (0.8, 5.0), 48.0),
    "complete": ((45, 85), (-22.0, -18.0), (0.8, 6.0), 75.0),
    "clear": ((40, 70), (-23.0, -19.0), (0.8, 5.5), 60.0),
    "drop": ((40, 70), (-23.0, -19.0), (0.8, 6.0), 60.0),
    "copy": ((75, 130), (-21.0, -17.0), (0.8, 6.0), None),
    "success": ((95, 160), (-21.0, -17.0), (0.8, 6.0), None),
    "error": ((85, 145), (-21.0, -17.0), (0.8, 7.0), None),
}

VARIANT_RMS_SPREAD_MAX_DB = 1.5


def db(x: float) -> float:
    return float(20.0 * np.log10(max(float(x), 1e-12)))


def role_of(name: str) -> str:
    return name.split("_")[0]


def analyze(y: np.ndarray, sr: int, gain: float = 1.0) -> dict[str, object]:
    y = np.asarray(y, np.float64)
    if y.ndim == 2:
        y = y.mean(1)
    a = np.abs(y)
    pk = float(a.max()) or 1e-12
    ip = int(a.argmax())
    on = int(np.argmax(a > pk * 0.01))
    rise = int(np.argmax(a >= pk * 10 ** (-1 / 20)))
    win = max(1, int(round(sr * 0.001)))
    env = np.sqrt(np.convolve(y * y, np.ones(win) / win, mode="same"))
    above = np.nonzero(env > env.max() * 0.01)[0]
    t40 = (above[-1] - on) / sr * 1000.0 if len(above) else 0.0
    end = on + int(round(t40 / 1000.0 * sr)) + 1
    act = y[on : max(end, on + win)]

    n = 1 << 16
    w = np.hanning(len(y))
    spec = np.abs(np.fft.rfft(y * w, n)) ** 2
    freqs = np.fft.rfftfreq(n, 1.0 / sr)
    total_power = float(spec.sum()) or 1e-30
    centroid = float((spec * freqs).sum() / total_power)
    low_share = float(spec[freqs < 500].sum() / total_power)
    mid_share = float(spec[(freqs >= 500) & (freqs < 4000)].sum() / total_power)
    high_share = float(spec[freqs >= 4000].sum() / total_power)

    # -12 dB spectral band (frequencies holding main energy)
    dbs = 10.0 * np.log10(spec + 1e-30)
    peak_db = float(dbs.max())
    in_band = freqs[dbs >= peak_db - 18.0]
    band_hz = [int(round(float(in_band[0]))), int(round(float(in_band[-1])))] if len(in_band) else [0, 0]

    peaks, _ = find_peaks(dbs, distance=max(1, int(120.0 / (freqs[1] - freqs[0]))))
    top = sorted(peaks, key=lambda i: -dbs[i])[:4]
    head = float(a[: max(1, int(sr * 0.0005))].max())
    tail = float(a[-max(1, int(sr * 0.001)) :].max())

    # Approximate momentary K-weighted-like loudness (active RMS after gain)
    rms_out = db(float(np.sqrt(np.mean(act**2))) * gain)
    full_rms_out = db(float(np.sqrt(np.mean(y**2))) * gain)

    return {
        "dur_ms": round(len(y) / sr * 1000.0, 1),
        "attack_ms": round((rise - on) / sr * 1000.0, 2),
        "peak_at_ms": round((ip - on) / sr * 1000.0, 2),
        "t40_ms": round(float(t40), 1),
        "peak_dbfs": round(db(pk * gain), 2),
        "rms_dbfs": round(rms_out, 2),
        "full_rms_dbfs": round(full_rms_out, 2),
        "dc": round(float(y.mean()), 5),
        "head_db": round(db(head / pk), 1),
        "tail_db": round(db(tail / pk), 1),
        "centroid_hz": int(round(centroid)),
        "band_18db_hz": band_hz,
        "partials_hz": sorted(int(round(float(freqs[i]))) for i in top),
        "band_shares": {
            "below_500hz": round(low_share, 3),
            "500_to_4000hz": round(mid_share, 3),
            "above_4000hz": round(high_share, 3),
        },
    }


def check(role: str, m: dict[str, object]) -> list[str]:
    (d0, d1), (p0, p1), (a0, a1), t40max = TARGETS[role]
    misses: list[str] = []
    if not d0 <= float(m["dur_ms"]) <= d1:
        misses.append(f"duration {m['dur_ms']} ms outside {d0}-{d1}")
    if not p0 <= float(m["peak_dbfs"]) <= p1:
        misses.append(f"peak {m['peak_dbfs']} dBFS outside {p0} to {p1}")
    if not a0 <= float(m["attack_ms"]) <= a1:
        misses.append(f"attack {m['attack_ms']} ms outside {a0}-{a1}")
    if t40max is not None and float(m["t40_ms"]) > t40max:
        misses.append(f"tail above -40 dB until {m['t40_ms']} ms (> {t40max})")
    if abs(float(m["dc"])) > 0.002:
        misses.append(f"DC offset {m['dc']}")
    if float(m["head_db"]) > -6.0 and float(m["attack_ms"]) > 0.2:
        misses.append(f"loud start edge ({m['head_db']} dB re peak)")
    if float(m["tail_db"]) > -45.0:
        misses.append(f"end click ({m['tail_db']} dB re peak)")
    return misses


def spectrogram(wav: str, out_png: str) -> None:
    os.makedirs(os.path.dirname(out_png), exist_ok=True)
    subprocess.run(
        [
            "ffmpeg",
            "-v",
            "error",
            "-y",
            "-i",
            wav,
            "-lavfi",
            "showspectrumpic=s=1120x340:legend=1:scale=log:color=intensity:fscale=lin:gain=2",
            out_png,
        ],
        check=True,
    )


def main(argv: list[str]) -> int:
    with open(os.path.join(HERE, "palette.json"), encoding="utf-8") as fh:
        pal = json.load(fh)
    sprite_path = os.path.join(HERE, pal["sprite"])
    sprite, sr = sf.read(sprite_path, always_2d=False)

    rows = []
    for name, (off, dur) in pal["map"].items():
        role = role_of(name)
        g = pal["gains"][role]
        a = int(round(off / 1000.0 * sr))
        b = int(round((off + dur) / 1000.0 * sr))
        m = analyze(sprite[a:b], sr, g)
        if role in ("copy", "success", "error"):
            m["attack_ms"] = analyze(sprite[a : a + int(0.04 * sr)], sr, g)["attack_ms"]
        take_path = os.path.join(HERE, "takes", f"{name}.wav")
        if os.path.isfile(take_path):
            yt, srt = sf.read(take_path)
            mt = analyze(yt, srt, g)
            m["take_peak_dbfs"] = mt["peak_dbfs"]
            m["take_centroid_hz"] = mt["centroid_hz"]
        m["name"] = name
        m["role"] = role
        m["gain"] = g
        m["misses"] = check(role, m)
        rows.append(m)

    spread_misses: list[str] = []
    spreads: dict[str, float] = {}
    for role in TARGETS:
        vals = [float(r["rms_dbfs"]) for r in rows if r["role"] == role]
        if len(vals) > 1:
            spread = round(max(vals) - min(vals), 2)
            spreads[role] = spread
            if spread > VARIANT_RMS_SPREAD_MAX_DB:
                spread_misses.append(f"{role} variants differ by {spread} dB RMS (> {VARIANT_RMS_SPREAD_MAX_DB})")

    result = {
        "sprite": pal["sprite"],
        "sprite_bytes": os.path.getsize(sprite_path),
        "sample_rate": sr,
        "variant_rms_spread_db": spreads,
        "cues": rows,
        "misses": spread_misses,
    }
    with open(os.path.join(HERE, "measurements.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(result, fh, indent=2)
        fh.write("\n")

    if len(argv) >= 2 and argv[0] == "--spectrogram":
        spectrogram(sprite_path, argv[1])

    print(
        f"Sprite `{result['sprite']}`: {result['sprite_bytes'] / 1024:.1f} KiB ({result['sprite_bytes']} B), "
        f"{sr} Hz mono. Variant RMS spreads: {spreads}\n"
    )
    print(
        "| Cue | Role | Gain | Length | Attack | Tail < -40 dB | Peak out | RMS out | Centroid | Band (-18 dB) | Main partials (Hz) | DC | End edge | Misses |"
    )
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- | ---: | ---: | --- |")
    for r in rows:
        band = f"{r['band_18db_hz'][0]}-{r['band_18db_hz'][1]} Hz"
        partials = " / ".join(map(str, r["partials_hz"]))
        misses_str = "; ".join(r["misses"]) or "none"
        print(
            f"| {r['name']} | {r['role']} | {r['gain']:.4f} | {r['dur_ms']} ms | {r['attack_ms']} ms | "
            f"{r['t40_ms']} ms | {r['peak_dbfs']} dBFS | {r['rms_dbfs']} dBFS | {r['centroid_hz']} Hz | "
            f"{band} | {partials} | {r['dc']} | {r['tail_db']} dB | {misses_str} |"
        )
    if spread_misses:
        print("\nPalette misses:", "; ".join(spread_misses))

    bad = sum(len(r["misses"]) for r in rows) + len(spread_misses)
    print(f"\n{bad} misses")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
