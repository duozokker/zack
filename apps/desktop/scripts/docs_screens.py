#!/usr/bin/env python3
"""Capture the screenshots in apps/desktop/docs from the mock workspace.

    cargo build --locked
    python3 scripts/docs_screens.py target/debug/zack-desktop [name ...]

Every image comes from the headless binary with `--mock`, so the data is the
invented demo workspace and the run needs no server. The sign-in screen uses a fresh local profile.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import math
import struct
import wave

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"


def key(time, name, **mods):
    return {"t": time, "type": "key", "name": name, **mods}


def tap(time, target):
    return {"t": time, "type": "tap", "key": target}


def typing(time, text):
    return {"t": time, "type": "type", "text": text, "every": 0.01}


def menu(target):
    return [{"t": 0.3, "type": "secondary-click", "key": target}]


def drag(source, destination, start=0.25):
    return [
        {"t": start, "type": "down", "key": source},
        {"t": start + 0.2, "type": "move", "key": destination},
    ]


# name: (scene, size, events, at)
SHOTS = {
    "sign-in": ("setup", None, None, None),
    "today": ("today", None, None, None),
    "inbox": ("inbox", None, None, None),
    "inbox-question": ("inbox-fragen", None, None, None),
    "inbox-open": ("inbox-fragen", None, [key(0.1, "d")], None),
    "inbox-records": ("inbox-notiert", None, None, None),
    "inbox-shared-handoff": ("inbox-shared-handoff", None, None, None),
    "pinnwand": ("pinnwand", None, None, None),
    "board": ("board", None, None, None),
    "table": ("table", "1180x860", None, None),
    "detail": ("detail", None, None, None),
    "composer": ("composer", None, None, None),
    "palette": ("palette", None, None, None),
    "shortcuts": ("help", None, None, None),
    "team": ("team", None, None, None),
    "verlauf": ("verlauf", None, None, None),
    "projects": ("projects", None, None, None),
    "project": ("project", None, None, None),
    "timeline": ("timeline", None, None, None),
    "graph": ("graph", None, None, None),
    "transcript": ("transcript", None, None, None),
    "agents": ("agents", None, None, None),
    "settings": ("settings", None, None, None),
    "areas": ("settings", "1180x1200", [
        {"t": 0.1, "type": "wheel", "key": "settings-content", "dy": -195},
    ], 0.8),
    "update-notice": ("update-ready", None, None, None),
    "update-running": ("update-restarting", None, None, None),
    "update-settings": ("settings", "1180x1800", [
        {"t": 0.1, "type": "wheel", "key": "settings-content", "dy": -140},
    ], 0.8),
    "wiki": ("wiki-page", None, None, None),
    "wiki-edit": ("wiki-edit", None, None, None),
    "wiki-slash": ("wiki-slash", None, None, None),
    "wiki-long": ("wiki-page", None, [
        tap(0.1, "wiki-title"), key(0.2, "End"), typing(0.3, " und alles, was dazugehört,"),
        key(0.8, "Enter", shift=True), typing(0.9, "auch wenn der Titel nicht in eine Zeile passt"),
    ], 1.5),
    "wiki-versions": ("wiki-versions", None, None, None),
    "wiki-conflict": ("wiki-conflict", None, None, None),
    "wiki-narrow": ("wiki-page", "900x700", None, None),
    "ideas": ("ideas", None, None, None),
    "ideas-pipeline": ("ideas-pipeline", None, None, None),
    "ideas-detail": ("ideas-detail", None, None, None),
    "asse": ("asse", None, None, None),
    "routinen": ("heute-routinen", None, None, None),
    "zeit": ("zeit-day", None, None, None),
    "zeit-billing": ("zeit-billing", None, None, None),
    "context-task": ("today", None, menu("task-48"), 0.65),
    "context-project-rail": ("today", "1180x860", menu("project-farnquadrat"), 0.65),
    "context-project": ("projects", None, menu("project-open-farnquadrat"), 0.65),
    "context-project-header": ("project", None, menu("project-header-edit"), 0.65),
    "context-person": ("team", None, menu("person-toni"), 0.65),
    "context-inbox": ("inbox", None, menu("card-inbox-37"), 0.65),
    "context-agent": ("agents", "1180x940", menu("agent-claude-toni"), 0.65),
    "context-token": ("agents", "1180x1420", [
        {"t": 0.1, "type": "wheel", "key": "agents-list", "dy": -280},
        {"t": 0.5, "type": "secondary-click", "key": "token-row-demo-token"},
    ], 0.85),
    "context-wiki": ("wiki", None, menu("doc-onboarding"), 0.65),
    "context-history": ("verlauf", None, menu("history-row-h-1"), 0.65),
    "context-timeline": ("timeline", None, menu("timeline-entry-demo-timeline-0"), 0.65),
    "voice": ("composer", None, None, 2.8),
    "context-wiki-collection": ("wiki", None, menu("wiki-section-__general"), 0.65),
    "project-add": ("projects", None, [tap(0.2, "new-project")], 0.9),
    "project-edit": ("project", None, [tap(0.2, "project-header-edit")], 0.9),
    "project-archived": ("projects", "1180x900", [
        tap(0.1, "project-menu-farnquadrat"), tap(0.32, "project-archive-farnquadrat"),
        tap(0.55, "project-confirm"), tap(0.8, "project-archive-view"),
    ], 1.5),
    "task-drop": ("today", "1280x1000", drag("task-48", "project-firma"), 0.6),
    "task-stand": ("detail", "1180x1700", [
        tap(0.2, "stand-edit"), typing(0.45, "Pilot prüfen"),
        tap(0.7, "stand-done"), typing(0.9, "Liste erstellt"),
        tap(1.15, "stand-next"), typing(1.35, "Liste teilen"),
        tap(1.6, "stand-where"), typing(1.8, "Projektordner"),
        tap(2.05, "stand-open"), typing(2.25, "Datum"),
        tap(2.5, "stand-save"),
    ], 3.0),
    "agent-policy": ("agents", "1280x2000", [
        tap(0.2, "agent-policy-claude-toni"),
        typing(0.45, "Dokumentiert die Lichtwechsel für Gastspiele"),
        tap(1.20, "agent-capability-tags"), typing(1.4, "lichtplan probennotiz"),
        tap(1.7, "agent-capability-allowed"), typing(1.9, "lichtplan"),
        tap(2.2, "agent-capability-save"),
        tap(2.6, "action-policy-send-external-never"),
        tap(3.0, "agent-policy-claude-toni"), tap(3.3, "agent-policy-claude-toni"),
    ], 3.7),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("binary", type=Path)
    parser.add_argument("names", nargs="*")
    options = parser.parse_args()
    names = options.names or list(SHOTS)
    env = {**os.environ, "ZACK_LANG": "de"}
    for name in ("ZACK_URL", "ZACK_TOKEN", "ZACK_MOCK"):
        env.pop(name, None)
    with tempfile.TemporaryDirectory() as work:
        for name in names:
            scene, size, events, at = SHOTS[name]
            shot_env = {**env, "ZACK_URL": "https://zack.farnquadrat.example"} if scene == "agents" else env
            args = [str(options.binary.resolve()), "--mock", "--scale", "1", "--settle",
                    "--scene", scene, "--snap", str(DOCS / f"{name}.png")]
            if name == "voice":
                # Load a six-second clip, pause, then seek to the middle via the real player.
                path = Path(work, "Sprachnotiz.wav")
                rate = 8000
                cycle = struct.pack("<80h", *(int(2400 * math.sin(2 * math.pi * i / 80)) for i in range(80)))
                with wave.open(str(path), "wb") as clip:
                    clip.setparams((1, 2, rate, 0, "NONE", ""))
                    clip.writeframes(cycle * (6 * rate // 80))
                events = [
                    tap(0.2, "pick-voice"), {"t": 0.45, "type": "file-dialog", "path": str(path)},
                    tap(0.8, "preview-voice"), tap(1.7, "preview-voice"), tap(2.1, "preview-position"),
                    {"t": 2.4, "type": "move", "x": 260, "y": 260},
                ]
                args.append("--realtime")
            if size:
                args += ["--size", size]
            if events:
                script = Path(work, f"{name}.json")
                script.write_text(json.dumps({"events": events}), encoding="utf-8")
                args += ["--script", str(script), "--at", str(at or 1.5)]
            # A fresh home per shot: nothing from a real session leaks in.
            home = tempfile.mkdtemp(dir=work)
            subprocess.run(args, cwd=ROOT, env={**shot_env, "HOME": home, "XDG_CONFIG_HOME": home},
                           stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT, check=True, timeout=120)
            print(f"docs/{name}.png")


if __name__ == "__main__":
    main()
