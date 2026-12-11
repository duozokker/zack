#!/usr/bin/env python3
"""Ideen against a running dev server, through the desktop app's real window.

    ZACK_URL=http://localhost:4371 ZACK_DEV_OTP=424242 ZACK_LIVE_EMAIL=toni@example.test \
      apps/desktop/scripts/live-ideen.py "$CARGO_TARGET_DIR/debug/zack-desktop"

Signs in with the email code, turns the workspace's Ideen area on (and back off at the end if
it was off), then, all with invented data:

  1. capture: I opens the quick capture, the idea is saved and its page opens;
  2. review: the idea moves to Auswahl on the decision bar and gets a rating under "Bewerten";
  3. experiment: "Aus Vorlage starten" under Experimente starts one from a template.

Each step is checked against the server through a browser session. The experiment's tasks are
deleted and the idea archived at the end. Use only a local database. Screenshots go to
out/live-ideen-*.
"""
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

spec = importlib.util.spec_from_file_location("live_connect", Path(__file__).with_name("live-connect.py"))
live = importlib.util.module_from_spec(spec)
spec.loader.exec_module(live)
Web, Window, has_key, has_text, log = live.Web, live.Window, live.has_key, live.has_text, live.log

STAMP = time.strftime("%H%M%S")
TITLE = f"Leihregal für Werkzeug im Probehof {STAMP}"
SUMMARY = "Nachbarn leihen selten gebrauchtes Werkzeug statt es zu kaufen."


def main():
    binary = Path(sys.argv[1]).resolve()
    live.OUT.mkdir(exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="zack-live-ideen-"))
    os.chmod(work, 0o700)
    for name in ("run", "desk-home", "bin"):
        (work / name).mkdir(mode=0o700)
    (work / "bin/xdg-open").write_text("#!/bin/sh\nexit 0\n")
    os.chmod(work / "bin/xdg-open", 0o700)
    xvfb = subprocess.Popen(["Xvfb", live.DISPLAY, "-screen", "0", "1440x1000x24", "-nolisten", "tcp"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    desk = None
    web = None
    was_on = None
    num = None
    try:
        time.sleep(1.5)
        assert xvfb.poll() is None, f"Xvfb could not start on {live.DISPLAY}"
        web = Web()
        areas = {a["id"]: a["enabled"] for a in web.op("area.list")}
        was_on = areas.get("ideas")
        if not was_on:
            web.op("area.set", {"area": "ideas", "enabled": True})

        desk = Window(binary, work, "ideen")
        desk.tap("login-email", timeout=60)
        desk.type(live.EMAIL)
        desk.key("Enter")
        desk.tap("login-code")
        desk.type(live.OTP)
        desk.key("Enter")
        desk.wait(key="nav-ideen", timeout=60)
        log("PASS 0 signed in; Ideen is in the navigation")

        # 1. Capture from anywhere with I.
        desk.key("i")
        desk.wait(key="quick-idea-dialog")
        desk.tap("quick-idea-title")
        desk.type(TITLE)
        desk.tap("quick-idea-summary")
        desk.type(SUMMARY)
        desk.tap("quick-idea-submit")
        desk.wait(key="idea-back-btn", timeout=40)
        idea = next(i for i in web.op("idea.list", {"query": STAMP}) if i["title"] == TITLE)
        num = idea["num"]
        assert idea["stage"] == "funke", idea["stage"]
        desk.until(has_text(TITLE), "the new idea's page")
        desk.snap("ideen-captured")
        log(f"PASS 1 capture: I-{num} saved as Funke, its page open")

        # 2. Review: move it to Auswahl, rate it.
        desk.tap("idea-stage-auswahl")
        desk.until(lambda w: web.op("idea.get", {"id": num})["stage"] == "auswahl", "stage Auswahl on the server")
        desk.tap("idea-fold-ratings")
        for key in ("rate-wert-4", "rate-aufwand-2", "rate-sicherheit-3"):
            desk.tap(key)
            time.sleep(0.6)

        def rated(_):
            mine = web.op("idea.get", {"id": num})["ratings"].get("myRating") or {}
            return (mine.get("wert"), mine.get("aufwand"), mine.get("sicherheit")) == (4, 2, 3)

        desk.until(rated, "rating on the server")
        desk.until(has_text("1 Stimme"), "one vote under Bewerten")
        desk.snap("ideen-reviewed")
        log("PASS 2 review: moved to Auswahl, rated Wert 4 · Aufwand 2 · Sicherheit 3")

        # 3. Start an experiment from a template.
        playbook = min(web.op("playbook.list"), key=lambda p: len(p.get("steps") or []))
        desk.tap("idea-fold-experiments")
        desk.tap("idea-exp-new")
        desk.wait(key="start-exp-dialog")
        desk.tap(f"pick-pb-{playbook['slug']}")
        desk.wait(key="exp-start-submit")
        desk.tap("exp-start-submit")
        time.sleep(1.5)
        if has_key("exp-override-warning")(desk):
            desk.tap("exp-override-warning")
            desk.tap("exp-start-submit")
        desk.until(lambda w: not has_key("start-exp-dialog")(w), "experiment dialog closed")
        running = [e for e in web.op("experiment.list", {"idea": num}) if e["state"] == "laeuft"]
        assert running, "no running experiment on the server"
        steps = len(playbook.get("steps") or [])
        assert running[0]["tasksTotal"] == steps, (running[0]["tasksTotal"], steps)
        desk.until(has_text(running[0]["title"]), "experiment on the idea page")
        desk.snap("ideen-experiment")
        log(f"PASS 3 experiment: „{running[0]['title']}“ running from {playbook['name']}, {steps} tasks")
    finally:
        if web and num is not None:
            # A task goes to the trash before it can be deleted.
            for task in web.op("idea.get", {"id": num}).get("tasks") or []:
                web.op("task.status", {"id": task["num"], "status": "trash"})
                web.op("task.delete", {"id": task["num"], "time": "delete"})
            web.op("idea.archive", {"id": num})
        if web and was_on is False:
            web.post("/api/v1/op/area.set", {"area": "ideas", "enabled": False})
        if desk:
            desk.close()
        xvfb.terminate()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
