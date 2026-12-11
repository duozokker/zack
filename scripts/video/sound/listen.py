"""Run Earshot's listening models (describe + match) on every cue in palette.json."""
import json
import os
import warnings

warnings.filterwarnings("ignore")
HERE = os.path.dirname(os.path.abspath(__file__))

INTENT = {
    "cut": "a soft low whoosh of air",
    "arrive": "two gentle rising notification notes",
    "wake": "a light rising chime signal",
    "brain_bed": "a quiet dark ambient swell",
    "end_resolve": "a calm low resonant tone",
}


def main():
    from earshot import api

    with open(os.path.join(HERE, "palette.json"), encoding="utf-8") as fh:
        pal = json.load(fh)
    print("| Cue | Intended | Match (z) | Heard as (top 3) |")
    print("| --- | --- | --- | --- |")
    for name, info in pal["cues"].items():
        if name not in INTENT:
            continue
        path = os.path.join(HERE, info["files"][0])
        words = INTENT[name]
        desc = api.describe(path)
        tags = [
            (t.get("term") or t.get("tag") or t.get("text"), t.get("z"))
            for t in desc["top_tags"][:3]
        ]
        m = api.match(path, [words])
        heard = ", ".join(f"{t} ({z:+.1f})" for t, z in tags)
        print(f"| {name} | {words} | {m['verdict']} (z {m['z']:+.1f}) | {heard} |", flush=True)


if __name__ == "__main__":
    main()
