#!/usr/bin/env python3
"""Asse against a running dev server, through the desktop app's real window.

    ZACK_URL=http://localhost:4371 ZACK_DEV_OTP=424242 ZACK_LIVE_EMAIL=toni@example.test \
      apps/desktop/scripts/live-asse.py "$CARGO_TARGET_DIR/debug/zack-desktop"

Signs in with the email code, turns the workspace's Asse area on (and back off at the end if
it was off), then, all with invented data:

  1. a product: created from "Mehr Ansichten → Produkte", its summary edited in the detail;
  2. a contact: created under Kontakte, its relationship edited;
  3. a win: captured from the Asse header, its sentence edited on the Erfolge wall;
  4. a recurring task: created under Heute → Routinen, its title edited.

Each step is checked against the server through a browser session. Everything created is
archived or removed at the end. Use only a local database. Screenshots go to out/live-asse-*.
"""
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

spec = importlib.util.spec_from_file_location("live_connect", Path(__file__).with_name("live-connect.py"))
live = importlib.util.module_from_spec(spec)
spec.loader.exec_module(live)
Web, Window, has_key, has_text, log = live.Web, live.Window, live.has_key, live.has_text, live.log

STAMP = time.strftime("%H%M%S")
PRODUCT = f"Kerzenwerkstatt Probe {STAMP}"
CONTACT = f"Mira Testfeld {STAMP}"
WIN = f"Die Probewerkstatt hat zum ersten Mal ausverkauft ({STAMP})"
ROUTINE = f"Lager der Probewerkstatt zählen {STAMP}"


def append(desk, key, text):
    desk.tap(key)
    desk.key("End")
    desk.type(text)


def main():
    import sys
    binary = Path(sys.argv[1]).resolve()
    live.OUT.mkdir(exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="zack-live-asse-"))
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
    created = {"assets": [], "wins": [], "routines": [], "project": None}
    try:
        time.sleep(1.5)
        assert xvfb.poll() is None, f"Xvfb could not start on {live.DISPLAY}"
        web = Web()
        areas = {a["id"]: a["enabled"] for a in web.op("area.list")}
        was_on = areas.get("asse")
        if not was_on:
            web.op("area.set", {"area": "asse", "enabled": True})
        if not web.op("project.list"):
            project = web.op("project.create", {"name": f"Probewerkstatt {STAMP}"})
            created["project"] = project["slug"]

        desk = Window(binary, work, "asse")
        desk.tap("login-email", timeout=60)
        desk.type(live.EMAIL)
        desk.key("Enter")
        desk.tap("login-code")
        desk.type(live.OTP)
        desk.key("Enter")
        desk.wait(key="nav-asse", timeout=60)
        log("PASS 0 signed in; Asse is in the navigation")

        # 1. A product, from the rare views behind "Mehr Ansichten".
        desk.tap("nav-asse")
        desk.wait(key="asse-tab-more", timeout=30)
        desk.tap("asse-tab-more")
        desk.tap("asse-tab-produkte")
        desk.wait(idle=True, timeout=20)
        desk.tap("asse-create-open")
        desk.tap("asse-inline-title")
        desk.type(PRODUCT)
        desk.key("Enter")
        desk.wait(key="asse-detail-edit", timeout=30)
        product = next(a for a in web.op("asset.list", {"kind": "produkt"}) if a["title"] == PRODUCT)
        created["assets"].append(product["id"])
        desk.tap("asse-detail-edit")
        append(desk, "asse-edit-summary", "Handgegossene Kerzen in kleiner Auflage.")
        desk.tap("asse-edit-save")
        desk.until(lambda w: not has_key("asse-edit-form")(w), "product edit saved")
        got = web.op("asset.get", {"id": product["id"]})
        assert got["summary"].endswith("Handgegossene Kerzen in kleiner Auflage."), got
        desk.until(has_text("Handgegossene Kerzen in kleiner Auflage."), "summary on the detail")
        desk.snap("asse-product")
        log(f"PASS 1 product {product['id']}: created and its summary edited")
        desk.tap("asse-detail-close")

        # 2. A contact.
        desk.tap("asse-tab-kontakte")
        desk.wait(idle=True, timeout=20)
        desk.tap("asse-create-open")
        desk.tap("asse-inline-title")
        desk.type(CONTACT)
        desk.key("Enter")
        desk.wait(key="asse-detail-edit", timeout=30)
        contact = next(a for a in web.op("asset.list", {"kind": "kontakt"}) if a["title"] == CONTACT)
        created["assets"].append(contact["id"])
        desk.tap("asse-detail-edit")
        append(desk, "asse-edit-relationship", "Kennt die Märkte in der Gegend.")
        desk.tap("asse-edit-save")
        desk.until(lambda w: not has_key("asse-edit-form")(w), "contact edit saved")
        got = web.op("asset.get", {"id": contact["id"]})
        assert "Kennt die Märkte in der Gegend." in (got.get("relationship") or ""), got
        desk.snap("asse-contact")
        log(f"PASS 2 contact {contact['id']}: created and its relationship edited")
        desk.tap("asse-detail-close")

        # 3. A win, captured from the header and edited on the wall.
        desk.tap("asse-tab-erfolge")
        desk.wait(idle=True, timeout=20)
        desk.tap("asse-capture-win")
        desk.tap("asse-win-sentence")
        desk.type(WIN)
        desk.tap("asse-win-save")
        desk.until(lambda w: not has_key("asse-win-dialog")(w), "win saved")
        win = next(w for w in web.op("win.list") if w["sentence"] == WIN)
        created["wins"].append(win["id"])
        desk.tap(f"asse-win-edit-{win['id']}")
        append(desk, "asse-win-sentence", " Zweite Auflage geplant.")
        desk.tap("asse-win-save")
        desk.until(lambda w: not has_key("asse-win-dialog")(w), "win edit saved")
        edited = next(w for w in web.op("win.list") if w["id"] == win["id"])
        assert edited["sentence"] == WIN + " Zweite Auflage geplant.", edited
        desk.until(has_text("Zweite Auflage geplant."), "edited win on the wall")
        desk.snap("asse-win")
        log(f"PASS 3 win {win['id']}: captured and its sentence edited")

        # 4. A recurring task, under Heute.
        desk.tap("nav-today")
        desk.tap("heute-routinen")
        desk.wait(key="asse-routine-new", timeout=30)
        desk.tap("asse-routine-new")
        desk.tap("asse-routine-title")
        desk.type(ROUTINE)
        desk.tap("asse-routine-save")
        desk.until(lambda w: not has_key("asse-routine-form")(w), "routine saved")
        routine = next(r for r in web.op("routine.list") if r["title"] == ROUTINE)
        created["routines"].append(routine["id"])
        desk.tap(f"asse-routine-edit-{routine['id']}")
        append(desk, "asse-routine-title", " (Regal B)")
        desk.tap("asse-routine-save")
        desk.until(lambda w: not has_key("asse-routine-form")(w), "routine edit saved")
        edited = next(r for r in web.op("routine.list") if r["id"] == routine["id"])
        assert edited["title"] == ROUTINE + " (Regal B)", edited
        desk.until(has_text(ROUTINE + " (Regal B)"), "edited routine under Heute")
        desk.snap("asse-routine")
        log(f"PASS 4 routine {routine['id']}: created under Heute and its title edited")
    finally:
        if web:
            for rid in created["routines"]:
                web.post("/api/v1/op/routine.remove", {"id": rid})
            for wid in created["wins"]:
                web.post("/api/v1/op/win.remove", {"id": wid})
            for aid in created["assets"]:
                web.post("/api/v1/op/asset.archive", {"id": aid})
            if created["project"]:
                web.post("/api/v1/op/project.archive", {"slug": created["project"]})
            if was_on is False:
                web.post("/api/v1/op/area.set", {"area": "asse", "enabled": False})
        if desk:
            desk.close()
        xvfb.terminate()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
