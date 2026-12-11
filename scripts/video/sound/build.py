"""Build the Zack video sound palette with Earshot.

Usage:
    /tmp/zack-earshot-venv/bin/python scripts/video/sound/build.py

Writes Earshot recipes into scripts/video/sound/recipes/, renders each cue via
`earshot make --recipe ...`, applies DC-blocking, smooth edge fades, band
shaping and 32 kHz 16-bit mono resampling, writes final WAVs into
scripts/video/sound/cues/, and writes scripts/video/sound/palette.json.

Every cue is independently replaceable in palette.json.
"""
import json
import os
import shutil
import subprocess
import sys

import numpy as np
import soundfile as sf
import soxr
from scipy.signal import butter, sosfilt

HERE = os.path.dirname(os.path.abspath(__file__))
EARSHOT = os.environ.get(
    "EARSHOT_BIN",
    os.path.join(os.path.dirname(sys.executable), "earshot"),
)
SR_OUT = 32000


def L(sound, **kw):
    """Recipe layer with >= 40 Hz highpass to prevent DC offset on short slices."""
    kw["highpass"] = max(kw.get("highpass", 40), 40)
    return dict(sound=sound, **kw)


def recipes():
    return {
        "cut": dict(
            says="a soft low breathy air whoosh on a video cut",
            dur=0.26,
            target_rms_db=-29.0,
            peak_window=(-25.0, -16.0),
            lp_hz=1100,
            fade_in_ms=65.0,
            fade_out_ms=110.0,
            role="scene-transition",
            layers=[
                L("whoosh/airy", seed=0, pitch=-7.0, cut=[0.04, 0.30], decay=0.24, highpass=55, lowpass=1200, gain=0.0),
                L("whoosh/low", seed=0, pitch=-3.0, cut=[0.35, 0.61], decay=0.24, highpass=45, lowpass=650, gain=-5.0),
            ],
        ),
        "arrive": dict(
            says="two soft rising notes signaling a handover arriving",
            dur=0.34,
            target_rms_db=-25.5,
            peak_window=(-20.0, -12.0),
            lp_hz=4200,
            fade_in_ms=4.0,
            fade_out_ms=90.0,
            role="handover-arrival",
            layers=[
                L("open/lift", seed=0, pitch=-2.0, cut=[0, 0.34], decay=0.30, highpass=120, lowpass=3800, gain=0.0),
            ],
        ),
        "wake": dict(
            says="two gentle ascending notes as an agent wakes up",
            dur=0.28,
            target_rms_db=-25.5,
            peak_window=(-20.0, -12.0),
            lp_hz=4800,
            fade_in_ms=3.0,
            fade_out_ms=75.0,
            role="agent-wake",
            layers=[
                L("notify/lift", seed=0, pitch=1.0, cut=[0, 0.28], decay=0.25, highpass=160, lowpass=4400, gain=0.0),
                L("tick/glass", seed=2, pitch=2.0, cut=[0, 0.04], decay=0.035, lowpass=5000, gain=-12.0),
            ],
        ),
        "brain_bed": dict(
            says="a quiet dark atmospheric metallic harmonic bed under a 3D visual",
            dur=6.2,
            target_rms_db=-33.0,
            peak_window=(-30.0, -21.0),
            lp_hz=680,
            fade_in_ms=1350.0,
            fade_out_ms=1750.0,
            role="3d-shot-bed",
            layers=[
                L("swell/gong", seed=0, pitch=-5.0, cut=[0.2, 6.4], highpass=45, lowpass=750, gain=0.0),
                L("swell/air", seed=0, pitch=-8.0, cut=[0.0, 2.75], highpass=60, lowpass=550, gain=-11.0, at=0.8),
                L("swell/air", seed=1, pitch=-10.0, cut=[0.0, 2.75], highpass=60, lowpass=500, gain=-12.0, at=2.8),
            ],
        ),
        "end_resolve": dict(
            says="a calm low harmonic tone settling on an end card",
            dur=0.82,
            target_rms_db=-26.5,
            peak_window=(-22.0, -13.0),
            lp_hz=2600,
            fade_in_ms=28.0,
            fade_out_ms=380.0,
            role="endcard-resolve",
            layers=[
                L("success/done", seed=0, pitch=-7.0, cut=[0, 0.71], decay=0.68, highpass=80, lowpass=2400, gain=0.0),
            ],
        ),
    }


def run(cmd):
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode:
        raise SystemExit(f"{' '.join(cmd)}\n{r.stdout}\n{r.stderr}")
    return r.stdout


def active_rms(y, sr):
    a = np.abs(y)
    pk = float(a.max()) or 1e-12
    on = int(np.argmax(a > pk * 0.01))
    win = max(1, int(sr * 0.005))
    env = np.sqrt(np.convolve(y * y, np.ones(win) / win, mode="same"))
    above = np.nonzero(env > env.max() * 0.02)[0]
    end = int(above[-1]) + 1 if len(above) else len(y)
    seg = y[on:max(end, on + win)]
    return float(np.sqrt(np.mean(seg * seg))), pk


def shape_audio(y, sr, lp_hz, fade_in_ms, fade_out_ms, target_rms_db, peak_window):
    y = np.asarray(y, dtype=np.float64)
    if y.ndim == 2:
        y = y.mean(axis=1)
    # 2nd-order 35 Hz high-pass to eliminate DC offset.
    y = sosfilt(butter(2, 35, btype="highpass", fs=sr, output="sos"), y)
    if lp_hz and lp_hz < sr * 0.45:
        y = sosfilt(butter(2, lp_hz, btype="lowpass", fs=sr, output="sos"), y)
    # Resample to 32 kHz with high-quality soxr.
    if sr != SR_OUT:
        y = soxr.resample(y, sr, SR_OUT, quality="VHQ")
        sr = SR_OUT
    # Smooth half-cosine fades at head & tail so there are zero edge clicks.
    n_in = min(len(y) // 3, max(1, int(round(fade_in_ms / 1000 * sr))))
    n_out = min(len(y) // 2, max(1, int(round(fade_out_ms / 1000 * sr))))
    if n_in > 1:
        y[:n_in] *= 0.5 * (1 - np.cos(np.linspace(0, np.pi, n_in)))
    if n_out > 1:
        y[-n_out:] *= 0.5 * (1 + np.cos(np.linspace(0, np.pi, n_out)))
    # Remove any tiny residual DC after windowing.
    y -= np.mean(y)
    # Compute normalized gain so active RMS hits target while peak stays strictly inside window.
    rms, pk = active_rms(y, sr)
    g = (10 ** (target_rms_db / 20)) / max(rms, 1e-12)
    p_lo, p_hi = peak_window
    pk_db = 20 * np.log10(max(pk * g, 1e-12))
    if pk_db > p_hi - 0.5:
        g = (10 ** ((p_hi - 0.5) / 20)) / max(pk, 1e-12)
    elif pk_db < p_lo + 0.5:
        g = (10 ** ((p_lo + 0.5) / 20)) / max(pk, 1e-12)
    y = np.clip(y * g, -0.98, 0.98)
    return y, sr


def main():
    recipes_dir = os.path.join(HERE, "recipes")
    cues_dir = os.path.join(HERE, "cues")
    tmp_dir = "/tmp/zack-earshot-takes"
    os.makedirs(recipes_dir, exist_ok=True)
    os.makedirs(cues_dir, exist_ok=True)
    os.makedirs(tmp_dir, exist_ok=True)

    spec = recipes()
    pal_path = os.path.join(HERE, "palette.json")
    with open(pal_path, encoding="utf-8") as fh:
        palette = json.load(fh)

    try:
        for name, cfg in spec.items():
            rec = {
                "name": f"zack_{name}",
                "says": cfg["says"],
                "dur": cfg["dur"],
                "layers": cfg["layers"],
            }
            rp = os.path.join(recipes_dir, f"{name}.json")
            with open(rp, "w", encoding="utf-8", newline="\n") as fh:
                json.dump(rec, fh, indent=2)
                fh.write("\n")
            take = os.path.join(tmp_dir, f"{name}.wav")
            run([EARSHOT, "make", "--recipe", rp, "-o", take, "--mono"])
            y, sr = sf.read(take, always_2d=False)
            y_out, sr_out = shape_audio(
                y,
                sr,
                lp_hz=cfg["lp_hz"],
                fade_in_ms=cfg["fade_in_ms"],
                fade_out_ms=cfg["fade_out_ms"],
                target_rms_db=cfg["target_rms_db"],
                peak_window=cfg["peak_window"],
            )
            out_wav = os.path.join(cues_dir, f"{name}.wav")
            sf.write(out_wav, y_out, sr_out, subtype="PCM_16")
            palette["cues"][name] = {
                "bus": "film",
                "files": [f"cues/{name}.wav"],
                "gainDb": 0,
                "durMs": round(len(y_out) / sr_out * 1000, 1),
                "role": f"film:{cfg['role']}",
                "says": cfg["says"],
            }
            print(f"[sound] built {name}: {palette['cues'][name]['durMs']} ms ({os.path.getsize(out_wav)} bytes)")
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)

    with open(pal_path, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(palette, fh, indent=2)
        fh.write("\n")
    print(f"[sound] updated {pal_path}")


if __name__ == "__main__":
    main()
