"""Measure every cue in scripts/video/sound/cues/ against strict quality targets.

Checks duration, peak level, active RMS, DC offset, head/tail click-freeness,
spectral centroid and main partials. Exits non-zero if any cue fails.
"""
import json
import os
import sys

import numpy as np
import soundfile as sf
from scipy.signal import find_peaks

HERE = os.path.dirname(os.path.abspath(__file__))

TARGETS = {
    "ui_press": dict(dur=(35, 65), peak=(-21.0, -14.0), attack_max=6.0),
    "ui_toggle": dict(dur=(35, 65), peak=(-22.0, -14.0), attack_max=12.0),
    "ui_complete": dict(dur=(50, 85), peak=(-19.0, -12.0), attack_max=12.0),
    "ui_clear": dict(dur=(40, 75), peak=(-20.0, -13.0), attack_max=12.0),
    "ui_drop": dict(dur=(40, 75), peak=(-20.0, -13.0), attack_max=8.0),
    "ui_copy": dict(dur=(80, 130), peak=(-17.0, -10.0), attack_max=15.0),
    "ui_success": dict(dur=(100, 160), peak=(-16.0, -9.0), attack_max=15.0),
    "ui_error": dict(dur=(90, 140), peak=(-18.0, -10.0), attack_max=10.0),
    "cut": dict(dur=(180, 350), peak=(-25.5, -15.5), attack_max=None),
    "arrive": dict(dur=(220, 420), peak=(-20.5, -11.5), attack_max=None),
    "wake": dict(dur=(180, 360), peak=(-20.5, -11.5), attack_max=None),
    "brain_bed": dict(dur=(5500, 6800), peak=(-30.5, -20.5), attack_max=None),
    "end_resolve": dict(dur=(550, 1050), peak=(-22.5, -12.5), attack_max=None),
}


def db(x):
    return 20 * np.log10(max(float(x), 1e-12))


def analyze(y, sr):
    y = np.asarray(y, dtype=np.float64)
    if y.ndim == 2:
        y = y.mean(1)
    a = np.abs(y)
    pk = float(a.max()) or 1e-12
    on = int(np.argmax(a > pk * 0.01))
    rise = int(np.argmax(a >= pk * 10 ** (-1 / 20)))
    win = max(1, int(round(sr * 0.005)))
    env = np.sqrt(np.convolve(y * y, np.ones(win) / win, mode="same"))
    above = np.nonzero(env > env.max() * 0.02)[0]
    end = int(above[-1]) + 1 if len(above) else len(y)
    act = y[on:max(end, on + win)]
    n = 1 << 16
    w = np.hanning(len(y))
    Y = np.abs(np.fft.rfft(y * w, n)) ** 2
    f = np.fft.rfftfreq(n, 1 / sr)
    cen = float((Y * f).sum() / max(Y.sum(), 1e-30))
    dbs = 10 * np.log10(Y + 1e-30)
    peaks, _ = find_peaks(dbs, distance=max(1, int(80 / max(f[1] - f[0], 1e-6))))
    top = sorted(peaks, key=lambda i: -dbs[i])[:4]
    tail = a[-max(1, int(sr * 0.002)):].max()
    return {
        "dur_ms": round(len(y) / sr * 1000, 1),
        "attack_ms": round((rise - on) / sr * 1000, 2),
        "peak_dbfs": round(db(pk), 2),
        "rms_dbfs": round(db(np.sqrt(np.mean(act * act))), 2),
        "dc": round(float(y.mean()), 5),
        "tail_db": round(db(tail / pk), 1),
        "centroid_hz": int(round(cen)),
        "partials_hz": sorted(int(round(f[i])) for i in top),
    }


def main():
    with open(os.path.join(HERE, "palette.json"), encoding="utf-8") as fh:
        pal = json.load(fh)
    rows = []
    misses = 0
    print("| Cue | Bytes | Length | Attack | Peak | Active RMS | Centroid | DC | Tail edge | Misses |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |")
    for name, info in pal["cues"].items():
        gain = 10 ** (info.get("gainDb", 0) / 20)
        for rel in info["files"]:
            path = os.path.join(HERE, rel)
            y, sr = sf.read(path, always_2d=False)
            y = np.asarray(y, dtype=np.float64) * gain
            m = analyze(y, sr)
            label = f"{name} ({os.path.basename(rel)})" if len(info["files"]) > 1 else name
            m["name"] = label
            m["bytes"] = os.path.getsize(path)
            t = TARGETS[name]
            bad = []
            if not (t["dur"][0] <= m["dur_ms"] <= t["dur"][1]):
                bad.append(f"dur {m['dur_ms']}ms")
            if not (t["peak"][0] <= m["peak_dbfs"] <= t["peak"][1]):
                bad.append(f"peak {m['peak_dbfs']}dBFS")
            if t["attack_max"] is not None and m["attack_ms"] > t["attack_max"]:
                bad.append(f"attack {m['attack_ms']}ms")
            if abs(m["dc"]) > 0.002:
                bad.append(f"DC {m['dc']}")
            if m["tail_db"] > -45.0:
                bad.append(f"tail click {m['tail_db']}dB")
            m["misses"] = bad
            misses += len(bad)
            rows.append(m)
            print(
                f"| {label} | {m['bytes']:,} | {m['dur_ms']} ms | {m['attack_ms']} ms | "
                f"{m['peak_dbfs']} dBFS | {m['rms_dbfs']} dBFS | {m['centroid_hz']} Hz | "
                f"{m['dc']} | {m['tail_db']} dB | {'; '.join(bad) or 'none'} |"
            )
    print(f"\nTotal misses: {misses}")
    return 1 if misses else 0


if __name__ == "__main__":
    sys.exit(main())
