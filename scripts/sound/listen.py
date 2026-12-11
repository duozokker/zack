"""Ask Earshot's listening models to describe and match every cue in Zack's palette.

Usage:
    python scripts/sound/listen.py

Runs `earshot.api.describe` and `earshot.api.match` on each rendered take and writes
`scripts/sound/listen.json`. The listening models are weak on very short (35-65 ms) damped cues and often label them as
percussive hits (wooden block, snare); treat verdicts as evidence alongside spectral
measurements and catalogue provenance, never as a substitute for a human ear.
"""

from __future__ import annotations

import json
import os
import warnings

warnings.filterwarnings("ignore")

HERE = os.path.dirname(os.path.abspath(__file__))

INTENT: dict[str, str] = {
    "press": "a light tap on thick glass",
    "toggle": "a quiet switch click",
    "complete": "a warm tap on glass and wood",
    "clear": "a light dry glass and wood tap",
    "drop": "a glass set down on a wooden table",
    "copy": "two soft taps on glass",
    "success": "two warm taps on thick glass",
    "error": "two muted low wooden knocks",
}


def main() -> None:
    from earshot import api

    with open(os.path.join(HERE, "palette.json"), encoding="utf-8") as fh:
        pal = json.load(fh)

    rows = []
    print("| Cue | Intended | Match (z) | Heard as (top three) |")
    print("| --- | --- | --- | --- |")
    for name in pal["map"]:
        role = name.split("_")[0]
        take = os.path.join(HERE, "takes", f"{name}.wav")
        words = INTENT[role]
        desc = api.describe(take)
        tags = [
            (t.get("term") or t.get("tag") or t.get("text"), round(float(t.get("z", 0.0)), 2))
            for t in desc["top_tags"][:3]
        ]
        m = api.match(take, [words])
        row = {
            "name": name,
            "role": role,
            "intent": words,
            "z": round(float(m["z"]), 2),
            "verdict": m["verdict"],
            "heard_as": tags,
        }
        rows.append(row)
        heard = ", ".join(f"{t} ({z:+.1f})" for t, z in tags)
        print(f"| {name} | {words} | {m['verdict']} ({m['z']:+.1f}) | {heard} |", flush=True)

    with open(os.path.join(HERE, "listen.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rows, fh, indent=2)
        fh.write("\n")


if __name__ == "__main__":
    main()
