#!/usr/bin/env python3
"""Temporary: draw the Inbox in both languages without a window. Usage: i18n-shots.py <zack-app> <out>."""

import json
import os
import subprocess
import sys

APP, OUT = sys.argv[1], sys.argv[2]
os.makedirs(OUT, exist_ok=True)


def key(name, **more):
    return dict(type="key", name=name, **more)


GERMAN = [key("k", cmd=True), dict(type="type", text="Sprache: Deutsch", every=0.01), key("Enter")]


def shot(name, lang, theme, size, extra=()):
    events, at = [], 0.05
    for step in (GERMAN if lang == "de" else []) + list(extra):
        events.append(dict(step, t=round(at, 3)))
        at += 0.3
    args = [APP, "--mock", "--scene", f"theme-{theme}", "--size", size, "--chrome"]
    args += ["--snap", f"{OUT}/{name}.png", "--tree", f"{OUT}/{name}.tree.json"]
    if events:
        with open(f"{OUT}/{name}.script.json", "w") as f:
            json.dump(events, f)
        args += ["--script", f"{OUT}/{name}.script.json", "--at", f"{at + 0.8:.2f}"]
    run = subprocess.run(args, capture_output=True, text=True, timeout=120)
    print(name, run.returncode, run.stderr[-400:], flush=True)


SIZES = {"1440": "1440x900", "960": "960x600"}
for lang in ("de", "en"):
    for width, size in SIZES.items():
        for theme, short in (("light", "light"), ("obsidian", "dark")):
            shot(f"inbox-{lang}-{width}-{short}", lang, theme, size)
j = key("j")
for state, steps in (("single", [j]), ("keys", [j, j]), ("multi", [j, j, j]), ("empty", [key("Enter")] * 4)):
    shot(f"inbox-de-960-light-{state}", "de", "light", SIZES["960"], steps)
