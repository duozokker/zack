#!/usr/bin/env python3
"""Exercise the Rune debug binary and retain screenshots and semantic trees under out/."""
import argparse
import base64
import datetime
import json
import os
from pathlib import Path
import subprocess
import tempfile
import wave

ROOT = Path(__file__).resolve().parents[1]


def key(time, name, **mods):
    return {"t": time, "type": "key", "name": name, **mods}


def tap(time, target):
    return {"t": time, "type": "tap", "key": target}


def typing(time, text):
    return {"t": time, "type": "type", "text": text, "every": 0.01}


def pointer(time, action, x, y):
    return {"t": time, "type": action, "x": x, "y": y}


def drag(source, destination, *, start=0.25, release=True):
    events = [
        {"t": start, "type": "down", "key": source},
        {"t": start + 0.2, "type": "move", "key": destination},
    ]
    if release:
        events.append({"t": start + 0.45, "type": "up", "key": destination})
    return events


def task_selection_scenes(capture, keys, texts):
    select = [key(0.25, "a", ctrl=True)]
    selected = capture("selected-today", scene="today", events=select)
    assert "selection-clear" in keys(selected)
    assert any(value and "ausgewählt" in value for value in texts(selected))
    cleared = capture("selection-escape", scene="today", events=[*select, key(0.6, "Escape")])
    assert "selection-clear" not in keys(cleared)
    extend = [key(0.25, "Down", shift=True)]
    ranged = capture("range-today", scene="today", events=extend)
    assert "2 ausgewählt" in texts(ranged)
    restored = capture("range-undo", scene="today", events=[*extend, key(0.55, "Delete"), key(1.0, "z", ctrl=True)], at=1.6)
    assert {"task-48", "task-51"} <= keys(restored).keys()
    shift_click = [{"t": 0.2, "hold": "shift"}, tap(0.35, "task-51"), {"t": 0.5, "hold": ""}]
    clicked = capture("shift-click-today", scene="today", events=shift_click)
    assert "2 ausgewählt" in texts(clicked) and "close-panel" not in keys(clicked)
    ring = capture("selected-ring-only-one", scene="today", events=[*shift_click, tap(0.65, "check-51")], at=1.7)
    assert "task-48" in keys(ring) and "task-51" not in keys(ring)
    toggled = capture("toggle-today", scene="today", events=[
        *shift_click, {"t": 0.65, "hold": "ctrl"}, tap(0.8, "task-48"), {"t": 0.95, "hold": ""},
    ])
    assert "1 ausgewählt" in texts(toggled) and "close-panel" not in keys(toggled)
    landed = capture("selected-drag-backlog", scene="today", events=[
        *shift_click, *drag("task-51", "nav-backlog", start=0.65), tap(1.35, "nav-backlog"),
    ], at=1.8)
    assert {"task-48", "task-51", "activity-undo"} <= keys(landed).keys()
    dropped = capture("selection-backlog-shortcut", scene="backlog", events=[*select, key(0.55, "w")], at=1.3)
    assert {"activity-undo", "list-empty"} <= keys(dropped).keys()
    side = keys(capture("selection-narrow-side", scene="project", size="900x1000", events=[
        *select, *drag("task-48", "project-side-tab-sales", start=0.65),
    ], at=1.8))
    assert {"project-side-sales", "activity-undo"} <= side.keys()
    assert side["task-48"]["rect"][1] < side["task-49"]["rect"][1] < side["task-59"]["rect"][1] < 900
    english = capture("range-today-en", scene="today", events=extend, extra_env={"ZACK_LANG":"en"})
    assert "2 selected" in texts(english)
    for language in ("de", "en"):
        empty = capture(f"empty-workspace-{language}", scene="empty-workspace",
                        events=[tap(0.2, "nav-today"), key(0.55, "a", ctrl=True)],
                        extra_env={"ZACK_LANG": language})
        assert "list-empty" in keys(empty) and "selection-clear" not in keys(empty)


def board_drag_scene(capture, keys, texts):
    board = capture("board-dragged-done", scene="board", events=drag("board-37", "board-done-drop"))
    assert "board-37" not in keys(board) and "Erledigt · Z-37" in texts(board)


def wiki_drag_scene(capture, keys):
    wiki = keys(capture("wiki-dragged", scene="wiki-page", events=[
        {"t": 0.2, "type": "drag", "key": "doc-onboarding", "to": "doc-farnquadrat-handbuch", "dur": 0.6},
    ], at=1.6))
    assert wiki["doc-onboarding"]["rect"][1] > wiki["doc-bereitschaft"]["rect"][1]


def task_drag_write_scenes(capture, keys, texts):
    done = capture("task-drop-done-project", scene="alle", size="1280x1000", events=[
        tap(0.2, "filter-status"), tap(0.6, "pick-7"),
        *drag("task-43", "project-firma", start=0.95),
    ], at=1.75)
    row = keys(done)["task-43"]["path"]
    assert any(node["path"].startswith(row + "/") and node.get("text") == "Firma" for node in done)
    assert "Nach Firma verschoben · Z-43" in texts(done) and "activity-undo" in keys(done)

    released = capture("task-drop-planned-pinboard", scene="backlog", events=[
        *drag("task-37", "nav-today"), tap(0.95, "nav-today"),
        *drag("task-37", "nav-pinnwand", start=1.3), tap(2.0, "nav-pinnwand"),
    ], at=2.4)
    assert "task-37" in keys(released) and "Zurück an die Pinnwand · Z-37" in texts(released)

    for mode, complete in [("click", tap(0.65, "check-47")), ("key", key(0.65, "x"))]:
        completed = capture(f"task-big-completed-{mode}", scene="project", size="1280x1000", events=[
            tap(0.25, "project-tonregal"), complete,
        ])
        assert "task-47" not in keys(completed) and "Erledigt · Z-47" in texts(completed)


def task_drag_scenes(capture, keys, texts):
    def inside(tree, child, parent):
        return tree[child]["path"].startswith(tree[parent]["path"] + "/")

    project = "project-firma"
    rail_size = "1280x1000"
    home = keys(capture("task-drop-baseline", scene="today", size=rail_size))
    held = keys(capture("task-drop-held-project", scene="today", size=rail_size,
                        events=drag("task-48", project, release=False), at=0.6))
    assert held[project]["fill"] != home[project]["fill"], "Project highlights under the held task"
    stale = keys(capture("task-drop-escape", scene="today", size=rail_size, events=[
        *drag("task-48", project, release=False), key(0.65, "Escape"),
        {"t": 0.8, "type": "up", "key": project},
    ]))
    assert stale[project]["fill"] == home[project]["fill"]
    assert "task-48" in stale and "activity-undo" not in stale

    for source, prefix, scene, setup, destination in [
        ("task-48", "project", "today", [], "project-farnquadrat"),
        ("task-58", "compact-project", "project", [tap(0.18, "rail-toggle")], "project-farnquadrat"),
    ]:
        events = [*setup, *drag(source, project, start=0.6), tap(1.25, project)]
        landed = keys(capture(f"task-drop-{prefix}", scene=scene, size=rail_size, events=events, at=1.6))
        assert source in landed and "activity-undo" in landed
        restored = keys(capture(f"task-drop-{prefix}-undo", scene=scene, size=rail_size, events=[
            *events, key(1.6, "z", ctrl=True), tap(1.85, destination),
        ], at=2.15))
        assert source in restored and "activity-undo" not in restored

    for scene, source, destination in [
        ("today", "task-48", "backlog"),
        ("backlog", "task-37", "today"),
        ("pinnwand", "task-57", "today"),
    ]:
        compact = scene == "pinnwand"
        events = [tap(0.15, "rail-toggle")] if compact else []
        events += drag(source, f"nav-{destination}", start=0.4 if compact else 0.25)
        landed = keys(capture(f"task-drop-{scene}-to-{destination}", scene=scene, events=[
            *events, tap(0.95, f"nav-{destination}"),
        ]))
        assert source in landed and "activity-undo" in landed
        restored = keys(capture(f"task-drop-{scene}-undo", scene=scene, events=[
            *events, key(0.95, "z", ctrl=True),
        ]))
        assert source in restored and "activity-undo" not in restored

    draft = keys(capture("task-drop-draft-backlog", scene="today", events=[
        *drag("task-53", "nav-backlog"), tap(0.95, "nav-backlog"),
    ]))
    assert "task-53" in draft and "activity-undo" in draft

    team = drag("team-48", "person-jonas")
    landed = keys(capture("task-drop-team-person", scene="team", events=team))
    assert inside(landed, "team-48", "person-jonas") and "activity-undo" in landed
    restored = keys(capture("task-drop-team-undo", scene="team", events=[*team, key(0.95, "z", ctrl=True)]))
    assert inside(restored, "team-48", "person-toni") and "activity-undo" not in restored
    refusal = capture("task-drop-team-refusal", scene="team", events=drag("team-48", "agent-claude-toni"))
    assert inside(keys(refusal), "team-48", "person-toni") and "activity-undo" not in keys(refusal)
    assert "Schwere Aufgaben brauchen einen Menschen" in texts(refusal)
    agent = keys(capture("task-drop-team-agent", scene="team", events=[
        *drag("team-47", "person-jonas"),
        *drag("team-47", "agent-claude-toni", start=0.95),
    ], at=1.6))
    assert inside(agent, "team-47", "agent-claude-toni") and "activity-undo" in agent

    moved = keys(capture("task-drop-project-side", scene="project", size="900x700", events=[
        *drag("task-48", "project-side-tab-sales"),
    ]))
    assert inside(moved, "task-48", "project-side-sales") and "activity-undo" in moved
    board_drag_scene(capture, keys, texts)
    wiki_drag_scene(capture, keys)
    pipeline = keys(capture("task-drop-idea-pipeline", scene="ideas-pipeline", events=[
        *drag("pipeline-card-1", "pipeline-col-auswahl"),
    ]))
    assert inside(pipeline, "pipeline-card-1", "pipeline-col-auswahl") and "activity-undo" in pipeline
    print("Task drag smoke scenes passed")


def inbox_link_scenes(capture, keys, texts):
    """Requests opened by their id (`zack://inbox/<id>`, a notification, the Keys page)."""
    for lang in ("de", "en"):
        env = {"ZACK_LANG": lang}
        done = "Erledigt" if lang == "de" else "Done"
        # The takeover's link opens its card on top, with one primary "done" and "cannot".
        link = capture(f"inbox-annahme-link-{lang}", scene="inbox-annahme-link", extra_env=env)
        assert {"card-a-takeover", "card-opened", "request-task"} <= keys(link).keys(), lang
        assert done in texts(link), lang
        # A key review opened by its request id: its own card, on top and open (K4).
        key_link = capture(f"inbox-annahme-schluessel-{lang}", scene="inbox-annahme-schluessel", extra_env=env)
        assert {"card-a-key-0", "card-opened"} <= keys(key_link).keys(), lang
        # An answered approval's link says what happened; declined, it says so.
        settled = capture(f"inbox-annahme-erledigt-{lang}", scene="inbox-annahme-erledigt", extra_env=env)
        assert {"inbox-linked", "inbox-linked-close"} <= keys(settled).keys(), lang
        newsletter = "Newsletter an die Liste B senden" if lang == "de" else "Send the newsletter to list B"
        assert newsletter in texts(settled), lang
        assert ("Abgelehnt" if lang == "de" else "Declined") in texts(settled), lang
        # A waiting takeover not among the loaded cards: its ordinary card, on top and open.
        unloaded = capture(f"inbox-annahme-offen-{lang}", scene="inbox-annahme-offen", extra_env=env)
        assert {"card-link:5d1e2f30-7a4b-4c5d-8e6f-000000000007", "card-opened"} <= keys(unloaded).keys(), lang
        assert done in texts(unloaded), lang
        # A takeover that ran out: what the agent did instead, nothing to answer.
        expired = capture(f"inbox-annahme-abgelaufen-{lang}", scene="inbox-annahme-abgelaufen", extra_env=env)
        assert "inbox-linked" in keys(expired), lang
        instead = "Ich lasse die alte Domain aktiv." if lang == "de" else "I’ll keep the old domain active."
        assert any(instead in (t or "") for t in texts(expired)), lang
        assert done not in texts(expired), lang
        # A hand-over Toni only reads (Mara decides): read-only, no card to answer.
        fremd = capture(f"inbox-annahme-fremd-{lang}", scene="inbox-annahme-fremd", extra_env=env)
        assert {"inbox-linked", "inbox-linked-close"} <= keys(fremd).keys(), lang
        assert not any((k or "").startswith("card-link:") for k in keys(fremd)), lang
        assert any(("nicht von dir" if lang == "de" else "not yours") in (t or "") for t in texts(fremd)), lang
    print("Inbox link smoke scenes passed")


def file_search_escape_scenes(capture, keys, texts, out):
    def drop(t, target, *paths, hover=0.25):
        position = {"key": target} if isinstance(target, str) else {"at": target}
        return {"t": t, "drop_files": {
            **position, "paths": [str(path) for path in paths], "hover": hover,
        }}

    def refused(tree):
        assert any((text or "").startswith("Hier lassen sich keine Dateien ablegen:") for text in texts(tree))
        assert "transcript-dialog" not in keys(tree)

    with tempfile.TemporaryDirectory(dir=out) as folder:
        folder = Path(folder)
        notes = folder / "Proben.txt"
        notes.write_text("Toni und das Team beginnen die Probe.", encoding="utf-8")
        replacement = folder / "Neue-Probe.vtt"
        replacement.write_text("WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nDie zweite Probe beginnt.\n", encoding="utf-8")
        env = folder / ".env"
        env.write_text("FIXTURE_KEY=fixture-only\nSECOND_FIXTURE=fixture-only\n", encoding="utf-8")
        icon = folder / "Probe.png"
        icon.write_bytes(base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAFgAAAA0CAIAAACBwWhCAAAAcElEQVR4nO3ZQQ0AIAwEwTrgiQ/c4AQ1aAUNhKR9TLICLvO96GPqFukLigQCBAgQIECAAAECxCeItrZuIECAAAECBAgQIECAAAECBAgQIECAKBEIECBAgAABAsQzRPr7WiQQIECAAAECBAgQIEB87QD7Mz2RoD3BAQAAAABJRU5ErkJggg=="
        ))
        audio = folder / "Probe.wav"
        with wave.open(str(audio), "wb") as wav:
            wav.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
            wav.writeframes(bytes(1600))
        comment = [tap(0.25, "comment-input"), typing(0.4, "Unfertiger Kommentar")]
        for kind, file in [("png", icon), ("text", notes)]:
            tree = capture(f"file-refused-comment-{kind}", scene="detail", size="1280x800", events=[
                *comment, drop(0.9, "comment-input", file)
            ])
            refused(tree)
            assert keys(tree)["comment-input"]["text"] == "Unfertiger Kommentar"
            assert keys(tree)["comment-input"]["focused"]

        refused(capture("file-refused-sidebar", scene="today", events=[drop(0.3, "nav-today", notes)]))
        for scene, target in [("today", "task-48"), ("meetings", "meetings-list")]:
            tree = capture(f"file-transcript-{scene}", scene=scene, events=[drop(0.3, target, notes)])
            assert "transcript-dialog" in keys(tree) and "Proben.txt" in texts(tree)

        tree = capture("file-transcript-dialog", scene="transcript", events=[
            drop(0.25, "transcript-dialog", notes), drop(0.95, "transcript-dialog", replacement)
        ], at=1.65)
        assert "Neue-Probe.vtt" in texts(tree) and "Proben.txt" not in texts(tree)

        tree = capture("file-transcript-audio", scene="transcript", events=[
            drop(0.35, "transcript-dialog", audio)
        ])
        assert "composer-input" in keys(tree) and "Probe.wav" in texts(tree)
        assert "transcript-dialog" not in keys(tree)

        hover = {"t": 0.3, "drag_files": {"key": "keys-add", "paths": [str(env)]}}
        tree = keys(capture("file-keys-hover", scene="schluessel", events=[hover], at=0.8))
        assert "file-drop-hint" in tree and "key-add" not in tree

        tree = capture("file-keys", scene="schluessel", events=[drop(0.35, "keys-add", env)])
        assert "key-add-block" in keys(tree) and {"FIXTURE_KEY", "SECOND_FIXTURE"} <= texts(tree)
        assert "fixture-only" not in json.dumps(tree)
        tree = capture("file-keys-dialog", scene="schluessel-neu", events=[drop(0.35, "key-add", env)])
        assert "key-add-block" in keys(tree) and "FIXTURE_KEY" in texts(tree)
        tree = capture("file-keys-binary", scene="schluessel", events=[drop(0.35, "keys-add", icon)])
        assert "key-add" not in keys(tree)
        assert any((text or "").startswith("Keine Schlüssel gefunden.") for text in texts(tree))

        tree = keys(capture("file-wiki", scene="wiki-page", events=[drop(0.35, [570, 245], icon, notes)]))
        image = next(node for k, node in tree.items() if k and k.startswith("wiki-image-mock-file-"))
        file = next(node for k, node in tree.items() if k and k.startswith("wiki-file-mock-file-"))
        assert image["rect"][1] < file["rect"][1]
        refused(capture("file-wiki-home-refused", scene="wiki", events=[drop(0.35, "wiki-home", notes)]))

    for scene, focus, query in [
        ("today", None, "Z-48"),
        ("schluessel", "keys-search", "Z-71"),
        ("detail", "comment-input", "Z-48"),
    ]:
        setup = [tap(0.25, focus)] if focus else []
        events = [*setup, key(0.5, "f", cmd=True), typing(0.8, query)]
        tree = capture(f"find-{scene}", scene=scene, events=events)
        found = keys(tree)
        assert found["palette-input"]["focused"] and found["palette-input"]["text"] == query
        assert any(node["path"].startswith(found["palette-results"]["path"] + "/")
                   and node.get("text") == query for node in tree)
        if focus:
            tree = keys(capture(f"find-return-{scene}", scene=scene, events=[*events, key(1.3, "Escape")], at=1.8))
            assert "palette" not in tree and tree[focus]["focused"]

    escape_review_scenes(capture, keys, texts, out, check_drop=False)


def escape_review_scenes(capture, keys, texts, out, *, check_drop=True, forms_only=False):
    if check_drop:
        with tempfile.TemporaryDirectory(dir=out) as folder:
            env_file = Path(folder) / ".env"
            env_file.write_text("FIXTURE_KEY=fixture-only\nSECOND_FIXTURE=fixture-only\n", encoding="utf-8")
            tree = capture("review-keys-drop", scene="schluessel", events=[
                {"t": 0.35, "drop_files": {"key": "keys-add", "paths": [str(env_file)], "hover": 0.25}}
            ])
            assert "key-add-block" in keys(tree) and {"FIXTURE_KEY", "SECOND_FIXTURE"} <= texts(tree)
            assert "fixture-only" not in json.dumps(tree)

    comment = [tap(0.25, "comment-input"), typing(0.4, "Unfertiger Kommentar")]
    tree = keys(capture("escape-comment", scene="detail", events=[*comment, key(1.05, "Escape")]))
    assert tree["comment-input"]["text"] == "Unfertiger Kommentar" and not tree["comment-input"]["focused"]
    for field in (() if forms_only else ("title", "body")):
        tree = capture(f"escape-task-{field}", scene="detail", events=[
            tap(0.3, f"edit-task-{field}"), key(0.45, "a", cmd=True),
            typing(0.6, "Text aus der Probe"), key(1.05, "Escape"),
        ])
        assert "Text aus der Probe" in texts(tree) and "detail-overlay" in keys(tree)
        assert f"task-{field}-input" not in keys(tree)

    tree = keys(capture("escape-composer", scene="composer", events=[
        tap(0.3, "composer-input"), typing(0.5, "Neue Aufgabe aus der Probe"),
        key(1.0, "Escape"),
    ], at=1.6))
    assert tree["composer-input"]["text"] == "Neue Aufgabe aus der Probe"

    tree = keys(capture("escape-time-note", scene="zeit-day", size="1180x1050", events=[
        key(0.25, "j"), key(0.45, "Enter"), tap(0.85, "entry-form-desc"),
        key(0.95, "End"), typing(1.1, " Probe ergänzt"), key(1.6, "Escape"),
    ], at=2.1))
    assert tree["entry-form-desc"]["text"].endswith("Probe ergänzt")
    assert not tree["entry-form-desc"]["focused"]

    tree = keys(capture("escape-wiki", scene="wiki-page", events=[
        tap(0.3, "wiki-title"), key(0.55, "Enter"), typing(0.75, "Probenzusatz"),
        key(1.05, "Escape"),
    ]))
    assert "Probenzusatz" in tree["wiki-body"]["text"] and not tree["wiki-body"]["focused"]

    tree = keys(capture("escape-keys-draft", scene="schluessel-neu", events=[
        tap(0.25, "key-add-name"), typing(0.45, "FIXTURE_EDIT"),
        tap(0.8, "key-add-value"), typing(1.0, "fixture-only"), key(1.4, "Escape"),
    ], at=1.9))
    assert "key-add" in tree and tree["key-add-name"]["text"] == "FIXTURE_EDIT"
    assert not tree["key-add-value"]["focused"] and "fixture-only" not in json.dumps(tree)

    tree = keys(capture("escape-quick-idea", scene="ideas-quick", events=[
        tap(0.25, "quick-idea-title"), key(0.35, "a", cmd=True), typing(0.45, "Idee aus der Probe"),
        tap(0.85, "quick-idea-summary"), typing(1.05, "Notiz zur Probe"), key(1.45, "Escape"),
    ], at=1.95))
    assert tree["quick-idea-title"]["text"] == "Idee aus der Probe"
    assert tree["quick-idea-summary"]["text"] == "Notiz zur Probe"
    assert not tree["quick-idea-summary"]["focused"]

    if forms_only:
        return

    timer = [key(0.3, "f", cmd=True), typing(0.65, "Timer starten"), key(1.05, "Enter")]
    tree = keys(capture("escape-settings-timer-stack", scene="settings",
                        events=[*timer, key(1.55, "Escape")], at=2.15))
    assert "settings" in tree and "quick-start" not in tree

    tree = keys(capture("find-click-outside", scene="settings", events=[
        *timer, typing(1.45, "Probe vorbereiten"), key(1.85, "f", cmd=True),
        pointer(2.2, "tap", 55, 75),
    ], at=2.8))
    assert "settings" in tree and "palette" not in tree
    assert tree["quick-line-input"]["text"] == "Probe vorbereiten"

    context = {"t": 0.3, "type": "secondary-click", "key": "task-48"}
    tree = keys(capture("find-context-before", scene="today", events=[context], at=0.65))
    assert "context-0" in tree
    tree = keys(capture("find-from-context", scene="today", events=[
        context,
        key(0.7, "f", cmd=True), typing(1.0, "Z-48"),
    ], at=1.55))
    assert "context-0" not in tree
    assert tree["palette-input"]["focused"] and tree["palette-input"]["text"] == "Z-48"

    print("File drop, Find, and Escape smoke scenes passed")


def dismissal_review_scenes(capture, keys, texts, out):
    tree = capture("review-time-settings-draft", scene="zeit-settings", size="1180x1050", events=[
        {"t": 0.3, "type": "scroll", "x": 590, "y": 550, "dy": -940},
        tap(0.85, "client-add-btn"), typing(1.2, "Kunde aus der Probe"),
        key(1.65, "Escape"),
    ], at=2.15)
    assert keys(tree)["client-name-input"]["text"] == "Kunde aus der Probe"

    tree = keys(capture("review-task-editor-stack", scene="detail", size="1180x1050", events=[
        tap(0.3, "task-more"), tap(0.65, "task-options"),
        typing(1.0, "Antwort aus der Probe"),
        tap(1.45, "field-due"), tap(1.85, "pick-6"),
        key(2.25, "Escape"), key(2.6, "Escape"),
    ], at=3.1))
    assert "panel-due-input" not in tree
    assert tree["panel-option-0"]["text"] == "Antwort aus der Probe"

    tree = keys(capture("review-dirty-backdrop", scene="zeit-day", size="1180x1050", events=[
        key(0.25, "j"), key(0.45, "Enter"), tap(0.85, "entry-form-desc"),
        key(0.95, "End"), typing(1.1, " Probe ergänzt"),
        pointer(1.6, "tap", 55, 75),
    ], at=2.1))
    assert tree["entry-form-desc"]["text"].endswith("Probe ergänzt")
    assert not tree["entry-form-desc"]["focused"]

    with tempfile.TemporaryDirectory(dir=out) as folder:
        env_file = Path(folder) / ".env"
        env_file.write_text("FIXTURE_KEY=fixture-only\n", encoding="utf-8")
        tree = capture("review-keys-drop-pending", scene="schluessel-pending", events=[
            {"t": 0.35, "drop_files": {"key": "keys-add", "paths": [str(env_file)], "hover": 0.25}},
            tap(0.95, "key-add-save"),
        ])
        assert "key-add-block" in keys(tree) and "FIXTURE_KEY" in texts(tree)
        assert "fixture-only" not in json.dumps(tree)

    print("Four dismissal and file-drop review scenes passed")


def bulk_picker_scenes(capture, keys):
    size = "1180x1050"
    bulk = [
        tap(0.3, "zeit-select-toggle"), tap(0.65, "entry-sel-te-1"),
        tap(1.0, "bulk-text"), typing(1.3, "Sammelnotiz aus der Probe"),
        tap(1.8, "bulk-project"),
    ]
    def show_bulk(name, *events, at):
        return keys(capture(name, scene="zeit-day", size=size, events=[*bulk, *events], at=at))

    tree = show_bulk("baseline-bulk-project-open", at=2.2)
    assert any(k and k.startswith("bulk-proj-") for k in tree) and "bulk-desc-input" not in tree
    tree = show_bulk("baseline-bulk-project-dismissed", key(2.2, "Escape"), at=2.75)
    assert "zeit-bulk-bar" in tree and not any(k and k.startswith("bulk-proj-") for k in tree)
    tree = show_bulk("baseline-bulk-description-restored", key(2.2, "Escape"), tap(2.55, "bulk-text"), at=3.0)
    assert tree["bulk-desc-input"]["text"] == "Sammelnotiz aus der Probe"

def draft_baseline_scenes(capture, keys, texts, out):
    size = "1180x1050"
    bulk_picker_scenes(capture, keys)

    def scroll(time, delta):
        return {"t": time, "type": "scroll", "x": 590, "y": 550, "dy": delta}

    tree = capture("baseline-preferences-saved", scene="zeit-settings", size=size, events=[
        tap(0.3, "pref-target-hours"), key(0.55, "a", cmd=True), typing(0.7, "6"),
        tap(1.05, "pref-save-btn"), key(1.55, "Escape"),
    ], at=2.05)
    assert "Erinnerungen gespeichert" in texts(tree) and "time-settings-modal" not in keys(tree)

    tree = capture("baseline-workspace-saved", scene="zeit-settings", size=size, events=[
        scroll(0.3, -550), tap(0.85, "ts-currency"), key(1.05, "a", cmd=True), typing(1.2, "CHF"),
        tap(1.65, "ts-save-workspace"), key(2.15, "Escape"),
    ], at=2.65)
    assert "Zeiteinstellungen gespeichert" in texts(tree) and "time-settings-modal" not in keys(tree)

    tree = keys(capture("baseline-preferences-undone", scene="zeit-settings", size=size, events=[
        tap(0.3, "pref-target-hours"), typing(0.65, "7"),
        key(1.0, "z", cmd=True), key(1.35, "Escape"),
    ], at=1.95))
    assert "time-settings-modal" not in tree

    evidence = [
        scroll(0.3, -850), tap(0.85, "idea-fold-evidence"),
        tap(1.2, "idea-ev-toggle"), typing(1.5, "Beobachtung aus der Probe"),
        scroll(2.05, -350),
    ]
    tree = keys(capture("baseline-evidence-typed", scene="ideas-detail", size=size, events=evidence, at=2.6))
    assert tree["evidence-text"]["text"] == "Beobachtung aus der Probe"
    tree = keys(capture("baseline-evidence-cancelled", scene="ideas-detail", size=size, events=[
        *evidence, tap(2.65, "ev-cancel"), key(3.05, "Escape"),
    ], at=3.65))
    assert "idea-back-btn" not in tree

    escape_review_scenes(capture, keys, texts, out, check_drop=False, forms_only=True)
    print("Draft baseline and Escape form smoke scenes passed")

def ace_sheet_menu(capture, keys):
    ace = capture("object-menu-win-in-ace-detail", scene="asse-detail", size="1280x1800",
                  events=[{"t": 0.3, "type": "secondary-click", "key": "asse-win-w-1"}, tap(0.7, "context-0")], at=1.3)
    assert "asse-win-dialog" in keys(ace)


def menu_lifetime_scenes(capture, keys):
    ace_sheet_menu(capture, keys)
    origin = "key-bundle-bergbahn-dev"
    filtered = capture("object-menu-search-removed", scene="schluessel-viele", size="1280x1200",
                       events=[{"t": 0.3, "type": "secondary-click", "key": origin},
                               {"t": 0.5, "focus_key": "context-0", "wait_s": 1},
                               {"t": 0.7, "focus_key": "keys-search"},
                               {"t": 0.9, "paste": "keine-treffer-xy"}], at=1.5)
    live = keys(n for n in filtered if not n.get("exiting"))
    assert "keys-no-match" in live and origin not in live and "context-menu" not in live
    earlier = capture("object-menu-earlier-meeting", scene="meeting", size="1280x2200",
                      events=[{"t": 0.3, "type": "secondary-click", "key": "meeting-earlier"}])
    assert [n["label"] for n in earlier if n.get("role") == "menuitem" and not n.get("inert")] == ["Öffnen"]
    print("Three menu lifetime scenes passed")


def key_collection_menu_scene(capture, keys):
    opened = capture("object-menu-key-in-collection", scene="schluessel-sammlung", size="1280x1100",
                     events=[{"t": 0.3, "type": "secondary-click", "key": "key-sheet-row-LANTERN_REGION"},
                             tap(0.7, "context-0")], at=1.3)
    current = keys(n for n in opened if not n.get("exiting"))
    assert current["key-sheet"]["label"] == "LANTERN_REGION"
    assert "key-open-bundle" in current and "context-menu" not in current

def object_project_scenes(capture, keys, texts):
    key_collection_menu_scene(capture, keys)

    similar = capture("object-menu-idea-in-dialog", scene="ideas-start", size="1280x1200",
                      events=[key(0.2, "i"), typing(0.5, "Glasurkatalog"),
                              {"t": 1.0, "type": "secondary-click", "key": "quick-similar-1"}], at=1.5)
    assert any(n.get("role") == "menuitem" and not n.get("inert") for n in similar)

    linked = capture("object-menu-task-in-detail", scene="detail", size="1280x2200",
                     events=[{"t": 0.3, "type": "secondary-click", "key": "link-51"}])
    assert any(n.get("role") == "menuitem" and not n.get("inert") for n in linked)

    ace_sheet_menu(capture, keys)
    approval = capture("object-menu-key-approval", scene="schluessel-key", size="1280x1200",
                       events=[{"t": 0.1, "type": "wheel", "x": 640, "y": 550, "dy": -1300},
                               {"t": 0.6, "type": "secondary-click", "key": "key-grant-grant-1"}])
    assert any(n.get("role") == "menuitem" and n.get("label") == "Beenden" for n in approval)

    for scene, target, expected in [
        ("ideas", "wand-open-1", "Öffnen"),
        ("ideas-pipeline", "pipeline-card-1", "Öffnen"),
        ("asse", "asse-ov-product-11111111-1111-4111-8111-000000000001", "Zahl eintragen"),
        ("ideas-playbooks", "pb-actions-grundausstattung", "Kopieren"),
        ("ideas-experiments", "exp-conclude-exp-1", "Auswerten"),
        ("heute-routinen", "asse-routine-run-r-1", "Jetzt ausführen"),
        ("meeting", "proposal-accept-p-messplan", "Annehmen"),
        ("schluessel", "key-bundle-lantern-test", "verwalten"),
        ("meetings", "meeting-row-m-weekly", "Öffnen"),
    ]:
        tree = capture(f"object-menu-{scene}", scene=scene, size="1280x1800",
                       events=[{"t": 0.3, "type": "secondary-click", "key": target}])
        assert "context-menu" in keys(tree), scene
        assert any(expected in (n.get("label") or "") for n in tree if n.get("role") == "menuitem"), scene

    source, target = "project-open-glutbogen", "project-open-farnquadrat"
    def projects(name, events):
        tree = capture(f"placement-{name}", scene="projects", size="1280x1100", events=events, at=2)
        return keys(n for n in tree if not n.get("exiting"))

    baseline = projects("baseline", [])
    x, y, w, h = baseline[target]["rect"]
    def move(events, fraction, start):
        return [*events, {"t": start, "type": "down", "key": source},
                pointer(start + 0.2, "move", x+w/2, y+h*fraction),
                pointer(start + 0.45, "up", x+w/2, y+h*fraction)]
    reordered = projects("reorder", move([], 0.12, 0.2))
    assert reordered[source]["rect"][1] < reordered[target]["rect"][1]
    nest = move([], 0.5, 0.2)
    nested = projects("nest", nest)
    assert nested[source]["rect"][0] > nested[target]["rect"][0]
    detached = projects("unnest", move(nest, 0.88, 1.0))
    assert detached[source]["rect"][0] == detached[target]["rect"][0]
    dialog = projects("dialog", [tap(0.2, "project-menu-flockentakt-brennplan"), tap(0.55, "project-move")])
    escaped = projects("escape", [
        {"t": 0.2, "type": "down", "key": source},
        {"t": 0.4, "type": "move", "key": target},
        key(0.6, "Escape"), {"t": 0.8, "type": "up", "key": target},
    ])
    assert escaped[source]["rect"] == baseline[source]["rect"] and "activity-undo" not in escaped
    restored = projects("undo", [*nest, key(1.0, "z", ctrl=True)])
    assert restored[source]["rect"] == baseline[source]["rect"]
    assert {"project-move-dialog", "place-top-level", "place-before", "place-inside", "place-after"} <= dialog.keys()
    keyboard = projects("keyboard-top", [
        tap(0.2, "project-menu-flockentakt-brennplan"), tap(0.45, "project-move"),
        key(0.7, "Tab"), key(0.9, "Tab"), key(1.1, "Tab"), key(1.3, "Enter"),
    ])
    assert "project-move-dialog" not in keyboard and "activity-undo" in keyboard
    assert keyboard["project-open-flockentakt-brennplan"]["rect"][0] == keyboard[target]["rect"][0]



def context_draft_merge_scenes(capture, keys, texts, out):
    add_draft = [
        tap(0.3, "key-add-name"), typing(0.6, "FIXTURE_KEY"),
        {"t": 1.1, "type": "secondary-click", "key": "key-add-name"},
    ]
    capture("merge-add-keys-menu-open", scene="schluessel-neu", events=add_draft, at=1.5)
    assert json.loads((out / "merge-add-keys-menu-open.json").read_text()).get("popupMenu")
    # The native popup owns Escape and returns a dismissal to Rune. Headless scripts
    # express that host reply with menu-cancel.
    tree = capture("merge-add-keys-menu-escape", scene="schluessel-neu",
                   events=[*add_draft, {"t": 1.7, "type": "menu-cancel"}], at=2.2)
    assert not json.loads((out / "merge-add-keys-menu-escape.json").read_text()).get("popupMenu")
    assert keys(tree)["key-add-name"]["text"] == "FIXTURE_KEY"

    right_click = {"t": 0.3, "type": "secondary-click", "key": "task-48"}
    tree = keys(capture("merge-find-from-context", scene="today", events=[
        right_click, {"t": 0.5, "focus_key": "context-0", "wait_s": 1},
        key(0.75, "f", cmd=True), typing(1.05, "Z-48"),
    ], at=1.65))
    assert "context-menu" not in tree
    assert tree["palette-input"]["focused"] and tree["palette-input"]["text"] == "Z-48"

    key_collection_menu_scene(capture, keys)
    collection_draft = [
        tap(0.3, "key-purpose"), key(0.55, "End"), typing(0.7, " Probe ergänzt"),
        {"t": 1.1, "type": "secondary-click", "key": "key-sheet-row-LANTERN_REGION"},
        {"t": 1.4, "focus_key": "context-0", "wait_s": 1},
    ]
    for name, dismiss in [
        ("escape", key(1.7, "Escape")),
        ("backdrop", pointer(1.7, "tap", 55, 75)),
    ]:
        tree = keys(capture(f"merge-menu-{name}-keeps-collection", scene="schluessel-sammlung",
                            size="1280x1100", events=[*collection_draft, dismiss], at=2.2))
        assert "context-menu" not in tree and tree["key-purpose"]["text"].endswith("Probe ergänzt")

    bulk_picker_scenes(capture, keys)
    with tempfile.TemporaryDirectory(dir=out) as folder:
        env_file = Path(folder) / ".env"
        env_file.write_text("FIXTURE_KEY=fixture-only\n", encoding="utf-8")
        tree = capture("merge-keys-drop", scene="schluessel", events=[
            {"t": 0.35, "drop_files": {"key": "keys-add", "paths": [str(env_file)], "hover": 0.25}},
        ])
        assert "key-add-block" in keys(tree) and "FIXTURE_KEY" in texts(tree)
        assert "fixture-only" not in json.dumps(tree)
    print("Context menu, draft dismissal and Keys drop merge smoke scenes passed")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--out", type=Path, default=ROOT / "out")
    parser.add_argument("--english-only", action="store_true")
    parser.add_argument("--task-selection", action="store_true")
    parser.add_argument("--task-drag", action="store_true", help="Run only task drops and nearby drag scenes")
    parser.add_argument("--inbox-links", action="store_true", help="Run only requests opened by their id")
    parser.add_argument("--file-search-escape", action="store_true",
                        help="Run only file drops, task Find and draft Escape scenes")
    parser.add_argument("--escape-review", action="store_true",
                        help="Run the focused Escape, Find and Add Keys regression scenes")
    parser.add_argument("--dismissal-review", action="store_true",
                        help="Run the four draft dismissal and pending-write drop scenes")
    parser.add_argument("--draft-baseline-review", action="store_true",
                        help="Run the baseline dismissal regressions and previous Escape form scenes")
    parser.add_argument("--object-projects", action="store_true")
    parser.add_argument("--menu-lifetime", action="store_true")
    parser.add_argument("--context-draft-merge", action="store_true")
    options = parser.parse_args()
    binary = options.binary.resolve()
    out = options.out.resolve()
    out.mkdir(exist_ok=True, parents=True)
    env = {**os.environ, "ZACK_LANG": "de"}
    for name in ("ZACK_URL", "ZACK_TOKEN", "ZACK_MOCK"):
        env.pop(name, None)

    static_german = set()

    def capture(name, *, scene=None, events=None, at=1.5, extra_env=None, realtime=False, size=None, settle=True):
        output = out / name
        args = [str(binary), "--mock", "--scale", "1", "--snap", f"{output}.png",
                "--tree", f"{output}.json"]
        if (options.file_search_escape or options.escape_review or options.dismissal_review
                or options.draft_baseline_review or options.context_draft_merge):
            args += ["--fps", "12"]
        elif options.task_drag or options.task_selection or options.object_projects or options.menu_lifetime:
            args += ["--fps", "30"]
        if settle:
            args += ["--settle"]
        if realtime:
            args += ["--realtime"]
        if size:
            args += ["--size", size]
        if scene:
            args += ["--scene", scene]
        if events:
            script = Path(f"{output}.script.json")
            script.write_text(json.dumps({"events": events}), encoding="utf-8")
            args += ["--script", str(script), "--at", str(at)]
        with tempfile.TemporaryDirectory(dir=out) as config, Path(f"{output}.log").open("w") as log:
            subprocess.run(args, cwd=ROOT, env={**env, "HOME": config, "XDG_CONFIG_HOME": config, **(extra_env or {})},
                           stdout=log, stderr=subprocess.STDOUT, check=True,
                           timeout=float(os.environ.get("ZACK_SMOKE_TIMEOUT", "60")))
        if scene and not events and not extra_env and not size:
            static_german.add(scene)
        return json.loads(Path(f"{output}.json").read_text())["elements"]

    def keys(tree):
        return {node.get("key"): node for node in tree}

    def texts(tree):
        return {node.get("text") for node in tree}

    def registered_scenes(language):
        names = subprocess.check_output(
            [str(binary), "--mock", "--list-scenes"],
            cwd=ROOT, env={**env, "ZACK_LANG": language}, text=True,
        ).splitlines()
        assert names, "No mock scenes reported by the binary"
        return names

    def playbook_footer(language, save, cancel):
        tree = keys(capture(f"ideas-playbook-new-{language}", scene="ideas-playbooks",
                            events=[tap(0.45, "playbook-new-btn")],
                            size="900x700", extra_env={"ZACK_LANG": language}))
        dialog = tree["playbook-dialog"]["rect"]
        for key, label in [("pb-save", save), ("pb-cancel", cancel)]:
            button = tree[key]
            assert button["label"] == label
            _, y, _, h = button["rect"]
            assert h >= 32 and y + h <= dialog[1] + dialog[3] - 18, (language, key)

    def experiment_footer(language, cancel, save, start):
        tree = keys(capture(f"ideas-experiment-narrow-{language}", scene="ideas-prototype-start",
                            events=[key(0.2, "Escape"), tap(0.55, "idea-cta-start")],
                            size="900x700", extra_env={"ZACK_LANG": language}))
        _, top, _, height = tree["start-exp-dialog"]["rect"]
        for target, label in [
            ("exp-cancel", cancel), ("exp-draft-save", save), ("exp-start-submit", start)
        ]:
            button = tree[target]
            assert button["label"] == label
            _, y, _, h = button["rect"]
            assert h >= 32 and y + h <= top + height - 18, (language, target)

    def replacement_consent(language, notice):
        tree = capture(f"agents-consent-replacement-{language}", scene="agents", events=[
            tap(0.2, "enter-code"), typing(0.4, "repl-ace1"), key(0.8, "Enter"),
        ], at=1.4, size="1180x1400", extra_env={"ZACK_LANG": language})
        assert notice in texts(tree)
        assert {"consent-approve", "consent-decline", "consent-agent-claude-toni"} <= keys(tree).keys()

    def archive_columns(tree):
        semantic = keys(tree)
        title_x, _, title_w, _ = semantic["archive-title-heading"]["rect"]
        stage_x = semantic["arch-sort-stage"]["rect"][0]
        evidence_x, _, evidence_w, _ = semantic["archive-evidence-4"]["rect"]
        ratings_x, _, ratings_w, _ = semantic["archive-ratings-4"]["rect"]
        votes_x = semantic["arch-sort-votes"]["rect"][0]
        assert title_x + title_w <= stage_x
        assert evidence_x + evidence_w <= ratings_x
        assert ratings_x + ratings_w <= votes_x

    def english_scenes():
        expected_text = {
            "agents": {"Your agents"},
            "setup": {"Sign in to Zack", "Send code"},
            "today": {"Transcript / audio", "Drafts awaiting you"},
            "composer": {"Answer options", "Create"},
            "settings": {"Interface sounds"},
            "verlauf": {"Agents only", "All projects"},
            "wiki-slash": {"Numbered list", "New subpage"},
            "ideas": {"Filter and sort", "1 commitment", "1 experiment"},
            "ideas-archive": {"V / E / C"},
            "asse": {"Record a win", "Paying client"},
            "schluessel": {"Keys", "Just for you"},
            "meetings": {"Add transcript", "Fetch now"},
            "update-ready": {"Update available"},
            "zeit-day": {"My time", "Team", "Billing", "Report", "Submit week"},
            "zeit-billing": {"Unbilled"},
            "zeit-empty": {"No time logged."},
            "zeit-error": {"Zack is currently unreachable."},
            "zeit-member": {"My time", "Report"},
            "zeit-inbox": {"Approve week", "Do the hours look right?", "Noted"},
        }
        expected_keys = {
            "zeit-week": {"zeit-page", "week-grid"},
            "zeit-calendar": {"zeit-page", "calendar-scroll"},
            "zeit-report": {"zeit-page", "report-table"},
            "zeit-settings": {"time-settings-modal"},
            "zeit-inbox": {"inbox-week-approve"},
            "zeit-timer": {"shell-timer-running", "zeit-running-card"},
        }
        scenes = registered_scenes("en")
        for scene in scenes:
            tree = capture(f"{scene}-en", scene=scene, extra_env={"ZACK_LANG": "en"})
            assert tree, scene
            semantic = keys(tree)
            assert expected_text.get(scene, set()) <= texts(tree), scene
            assert expected_keys.get(scene, set()) <= semantic.keys(), scene
            for key, label in {"nav-today": "Today", "nav-zeit": "Time", "rail-new-task": "New task"}.items():
                if key in semantic:
                    assert semantic[key]["label"] == label, (scene, key)
            if scene == "ideas-archive":
                archive_columns(tree)
            if scene == "composer":
                assert semantic["composer-input"]["label"] == "Task title"
                assert semantic["create-task"]["label"] == "Create"
            if scene == "zeit-off":
                assert "nav-zeit" not in semantic
        playbook_footer("en", "Save", "Cancel")
        experiment_footer("en", "Cancel", "Save as draft", "Start experiment")
        replacement_consent("en", "This replaces the agent’s existing connection when it finishes connecting.")
        print(f"{len(scenes)} English scenes captured. {out}")

    if options.task_selection:
        task_selection_scenes(capture, keys, texts)
        return

    if options.context_draft_merge:
        live_keys = lambda tree: keys(n for n in tree if not n.get("exiting"))
        context_draft_merge_scenes(capture, live_keys, texts, out)
        return

    if options.menu_lifetime:
        menu_lifetime_scenes(capture, keys)
        return

    if options.object_projects:
        object_project_scenes(capture, keys, texts)
        return

    if options.english_only:
        english_scenes()
        return

    if options.inbox_links:
        inbox_link_scenes(capture, keys, texts)
        return
    if options.draft_baseline_review:
        live_keys = lambda tree: keys(n for n in tree if not n.get("exiting"))
        draft_baseline_scenes(capture, live_keys, texts, out)
        return
    if options.dismissal_review:
        live_keys = lambda tree: keys(n for n in tree if not n.get("exiting"))
        dismissal_review_scenes(capture, live_keys, texts, out)
        return
    if options.escape_review:
        live_keys = lambda tree: keys(n for n in tree if not n.get("exiting"))
        escape_review_scenes(capture, live_keys, texts, out)
        return
    if options.file_search_escape:
        live_keys = lambda tree: keys(n for n in tree if not n.get("exiting"))
        file_search_escape_scenes(capture, live_keys, texts, out)
        return

    if options.task_drag:
        env["ZACK_LANG"] = "de"
        # Outgoing rows may still be fading where they were before the drop.
        live_keys = lambda tree: keys(n for n in tree if not n.get("exiting"))
        task_drag_write_scenes(capture, live_keys, texts)
        task_drag_scenes(capture, live_keys, texts)
        return

    scenes = ("today", "inbox", "backlog", "pinnwand", "project", "alle", "board", "team",
              "verlauf", "wiki", "composer", "palette", "detail", "picker", "setup", "agents", "settings", "projects", "timeline", "graph",
              "transcript", "transcript-paste", "table", "trash", "help",
              "wiki-page", "wiki-edit", "wiki-slash", "wiki-versions", "wiki-conflict", "wiki-empty",
              "wiki-memory", "wiki-playbook", "wiki-agent-draft", "wiki-archive-view", "wiki-import-view",
              "ideas", "ideas-pipeline", "ideas-matrix", "ideas-experiments", "ideas-archive",
              "ideas-playbooks", "ideas-detail", "ideas-empty", "ideas-error", "ideas-quick",
              "ideas-decision", "ideas-inbox", "ideas-prototype-start",
              "asse", "asse-produkte", "asse-kontakte", "asse-hebel", "asse-matrix",
              "asse-erfolge", "heute-routinen", "asse-detail", "asse-empty", "asse-error")
    open_settings = tap(0.2, "settings-open")
    settings_en = keys(capture("language-settings-en", scene="empty-workspace",
                               events=[open_settings], extra_env={"ZACK_LANG": ""}))
    settings_de = keys(capture("language-settings-de", scene="empty-workspace",
                               events=[open_settings, tap(0.65, "settings-language-de")],
                               extra_env={"ZACK_LANG": ""}))
    for settings, personal, device, sign_out, today, time, new_task in [
        (settings_en, "default", "Device", "Sign out", "Today", "Time", "New task"),
        (settings_de, "de", "Gerät", "Abmelden", "Heute", "Zeit", "Neue Aufgabe"),
    ]:
        assert settings["settings-sign-out"]["label"] == sign_out
        assert settings["nav-today"]["label"] == today
        assert settings["nav-zeit"]["label"] == time
        assert settings["rail-new-task"]["label"] == new_task
        choices = [settings[f"settings-language-{code}"] for code in ("en", "de", "default")]
        selected = settings[f"settings-language-{personal}"]
        assert all(selected["fill"] != choice["fill"] for choice in choices if choice is not selected)
        workspace = settings["settings-workspace-language-en"]
        auto = settings["settings-workspace-language-auto"]
        assert workspace["fill"] != auto["fill"] and auto["label"] == device
        assert settings["settings-handle"]["rect"][1] < selected["rect"][1] < settings["settings-sign-out"]["rect"][1]

    scroll_to_areas = {"t": 0.1, "type": "wheel", "key": "settings-content", "dy": -260}
    area_tree = capture("areas-wiki-off", scene="settings",
                        events=[scroll_to_areas, tap(0.45, "area-wiki"), key(0.75, "Escape")])
    assert "nav-wiki" not in keys(area_tree)
    # With Asse off its rail entry goes; the routines under Heute stay, without a lever
    asse_off = capture("areas-asse-off", scene="settings",
                       events=[scroll_to_areas, tap(0.45, "area-asse"), key(0.65, "Escape"), key(0.8, "g"), key(0.9, "h"), tap(1.2, "heute-routinen")],
                       at=1.8)
    assert "nav-asse" not in keys(asse_off) and "asse-routinen-page" in keys(asse_off)
    for scene in scenes:
        tree = capture(scene, scene=scene)
        if scene == "today":
            assert "Töpferei Flockentakt zur Übergabe schreiben" in texts(tree)
            assert any(node.get("label") == "Agent" for node in tree)
        if scene == "pinnwand":
            assert {"task-57", "task-59", "claim-57"} <= keys(tree).keys()
        if scene == "wiki":
            assert "Zuletzt bearbeitet" in texts(tree) and "Projekte" in texts(tree)
            assert "wiki-recent-onboarding" in keys(tree)
            assert {"doc-onboarding", "doc-architektur", "wiki-search", "wiki-new"} <= keys(tree).keys()
            # The quiet memory views sit at the foot of the tree.
            assert {"wiki-view-archive", "wiki-view-import"} <= keys(tree).keys()
            assert "Ruhend & Verblasst" in texts(tree) and "Import-Prüfung (4)" in texts(tree)
        if scene == "wiki-page":
            # Unified live rich editor: Mermaid draws natively; image and attachment come from the file store.
            assert {"wiki-body", "wiki-mermaid", "wiki-image-mock-skizze", "wiki-file-mock-lastenheft",
                    "doc-open-browser", "wiki-project", "wiki-pin", "wiki-copy-link"} <= keys(tree).keys()
            assert "Diagramme zeichnet Zack im Browser." not in texts(tree)
        if scene == "wiki-edit":
            assert {"wiki-body", "wiki-format-bar", "wiki-fmt-bold", "wiki-fmt-block"} <= keys(tree).keys()
        if scene == "wiki-slash":
            assert {"wiki-slash", "wiki-slash-0"} <= keys(tree).keys()
            assert {"Grundlagen", "Hervorheben"} <= texts(tree)
        if scene == "wiki-versions":
            assert {"wiki-version-0", "wiki-version-1"} <= keys(tree).keys()
            assert any("· aktuell" in (node.get("text") or "") for node in tree)
        if scene == "wiki-conflict":
            assert "Jonas Weber hat die Seite geändert, während du geschrieben hast." in texts(tree)
        if scene == "wiki-empty":
            assert "wiki-first" in keys(tree) and "wiki-new" not in keys(tree)
        if scene == "wiki-memory":
            assert {"wiki-memory-chips", "wiki-suggestions", "wiki-stand", "wiki-notes", "wiki-verlauf", "wiki-verlauf-add"} <= keys(tree).keys()
            assert "wiki-fixed-toggle" in keys(tree) and "wiki-fixed" not in keys(tree)
            fixed = capture("wiki-festgehalten", scene=scene, events=[tap(0.1, "wiki-fixed-toggle")])
            assert "wiki-fixed" in keys(fixed)
            assert {"Fest: Agents schlagen nur vor", "Lösen", "Seite festgehalten: Agents schlagen nur noch vor."} <= texts(fixed)
            assert {"Wissensseite", "Stand", "Vorgeschlagener Stand", "Verlauf (3)"} <= texts(tree)
        if scene == "wiki-playbook":
            assert {"wiki-playbook", "wiki-playbook-step-0", "wiki-playbook-step-2", "wiki-due", "wiki-playbook-run"} <= keys(tree).keys()
            assert {"Playbook · Ablauf", "Braucht Freigabe", "Stimmt dieser Stand noch? Die Prüfzeit ist abgelaufen."} <= texts(tree)
        if scene == "wiki-agent-draft":
            assert {"wiki-agent-draft", "wiki-approve", "wiki-reject"} <= keys(tree).keys()
        if scene == "wiki-archive-view":
            assert {"wiki-dormant-messestand", "wiki-wake-messestand", "wiki-fading-bereitschaft",
                    "wiki-fading-release-prozess", "wiki-periods", "wiki-period-pages"} <= keys(tree).keys()
        if scene == "wiki-import-view":
            assert {"wiki-import-head", "wiki-import-revert", "wiki-import-page-farnquadrat-handbuch",
                    "wiki-import-page-onboarding", "wiki-import-tasks", "wiki-import-sidecar"} <= keys(tree).keys()
        if scene == "verlauf":
            assert any("hat Z-43 erledigt" in (node.get("text") or "") for node in tree)
        if scene == "palette":
            assert "palette-0" in keys(tree)
        if scene == "project":
            assert {"project-stand", "project-tab-timeline", "product-columns"} <= keys(tree).keys()
        if scene == "projects":
            assert {"new-project", "project-open-farnquadrat"} <= keys(tree).keys()
        if scene == "graph":
            assert {"graph-canvas", "graph-node-42", "graph-node-49", "graph-new-link"} <= keys(tree).keys()
        if scene == "timeline":
            assert {"timeline-new", "timeline-entry-demo-timeline-0", "timeline-zoom-1"} <= keys(tree).keys()
        if scene == "settings":
            assert {"settings-name", "settings-handle", "notification-test", "ui-sounds", "settings-version"} <= keys(tree).keys()
            assert keys(tree)["settings-version"]["label"] == "Zack 1.4.0", keys(tree)["settings-version"]
        if scene == "settings":
            assert {"workspace-areas", "area-time", "area-wiki", "area-slack"} <= keys(tree).keys()
        if scene == "agents":
            assert {"copy-prompt", "new-agent", "new-token-claude-toni"} <= keys(tree).keys()
        if scene == "picker":
            assert "pick-0" in keys(tree)
        if scene == "help":
            assert {"keyboard-help", "help-close", "keys-Wiki", "key-time.toggle"} <= keys(tree).keys()
            assert "Transkript ablegen" in texts(tree)
        if scene == "table":
            table = keys(tree)
            assert {"alle-table", "table-sort-0", "table-sort-8"} <= table.keys()
            assert table["alle-table"]["rect"][2] == max(720, table["table-viewport"]["rect"][2])
        if scene == "trash":
            assert "toggle-trash" in keys(tree)
            assert "Der Papierkorb ist leer." in texts(tree)
        if scene == "team":
            assert "Aktive Agent-Läufe" in texts(tree)
        if scene == "transcript":
            assert {"transcript-file", "transcript-paste"} <= keys(tree).keys()
            assert "Zuletzt abgelegt" in texts(tree)
        if scene == "transcript-paste":
            fields = keys(tree)
            assert {"transcript-text", "transcript-title", "transcript-submit"} <= fields.keys()
            assert "Mara: Ich schaue mir das Transkript an." in fields["transcript-text"]["text"]
        if scene == "inbox":
            # Z-42's expiry notice, question and assignment are one card. People come before
            # agents, then the earlier date (`order.ts`): the expired Z-37 is on top, the
            # agents' suggestion and draft at the back. Its options sit under it, numbered.
            # The draft Toni's own agent proposes is Notiert (`ownAgentDraft`).
            assert "5 Karten warten auf dich" in texts(tree)
            assert {"card-inbox-37", "inbox-tab-pile", "inbox-tab-notiert", "inbox-option-1", "inbox-option-2"} <= keys(tree).keys()
            assert {"Verlängern", "Weg damit"} <= texts(tree)
        if scene == "ideas":
            assert {"ideas-tabs", "idea-tab-wand", "idea-tab-archiv", "idea-tab-more", "wand-filters",
                    "wand-capture-title", "wand-card-1"} <= keys(tree).keys()
            assert "idea-tab-pipeline" not in keys(tree)
            assert {"Ideen", "Filtern und sortieren"} <= texts(tree)
        if scene == "ideas-pipeline":
            assert {"pipeline-col-funke", "pipeline-col-auswahl", "pipeline-col-validierung", "pipeline-col-entschieden"} <= keys(tree).keys()
        if scene == "ideas-matrix":
            assert "ideas-matrix" in keys(tree)
        if scene == "ideas-experiments":
            assert "experiments-view" in keys(tree)
        if scene == "ideas-archive":
            assert "archive-view" in keys(tree)
            assert "W / A / S" in texts(tree)
            archive_columns(tree)
        if scene == "ideas-playbooks":
            assert "playbooks-view" in keys(tree)
            assert not any((k or "").startswith("pb-copy-") for k in keys(tree))
        if scene == "ideas-detail":
            assert {"idea-detail-1", "idea-back-btn", "idea-copy-link", "idea-verdict", "idea-fold-ratings",
                    "idea-fold-assumptions", "idea-decide-bauen", "idea-decide-more"} <= keys(tree).keys()
            assert {"Urteil", "Als Projekt starten"} <= texts(tree)
            assert keys(tree)["idea-decide-more"].get("label") == "Anders entscheiden"
        if scene == "ideas-empty":
            assert "wand-empty" in keys(tree)
        if scene == "ideas-error":
            assert "ideas-error" in keys(tree)
        if scene == "ideas-quick":
            assert "quick-idea-dialog" in keys(tree)
        if scene == "ideas-decision":
            assert "decision-dialog" in keys(tree)
        if scene == "ideas-inbox":
            assert "card-idea-exp-due-1" in keys(tree)
            assert {"Experiment auswerten", "Auswerten"} <= texts(tree)
        if scene == "ideas-prototype-start":
            assert {"start-draft-dialog", "start-draft-confirm"} <= keys(tree).keys()
        if scene == "asse":
            assert {"asse-overview", "asse-tabs", "asse-capture-win", "asse-ov-products"} <= keys(tree).keys()
            # Three views and "Mehr Ansichten", as the web; no map
            assert {"asse-tab-ueberblick", "asse-tab-kontakte", "asse-tab-erfolge", "asse-tab-more"} <= keys(tree).keys()
            assert "asse-tab-produkte" not in keys(tree) and "asse-tab-karte" not in keys(tree)
            assert "Was schon geklappt hat" in texts(tree)
        if scene == "asse-produkte":
            assert {"asse-table", "asse-create-open", "asse-search", "asse-filter-status"} <= keys(tree).keys()
            assert "Glasurfächer" in texts(tree)
        if scene == "asse-kontakte":
            assert "Marla Eibensteg" in texts(tree)
        if scene == "asse-hebel":
            assert {"asse-view-list", "asse-view-matrix", "asse-open-routinen"} <= keys(tree).keys()
            assert "Werkstatttipp" in texts(tree)
        if scene == "asse-matrix":
            assert "asse-matrix" in keys(tree) and "Wert" in texts(tree) and "Aufwand" in texts(tree)
        if scene == "asse-erfolge":
            assert {"asse-wins-wall", "asse-wins-filter-kind", "asse-wins-filter-of"} <= keys(tree).keys()
        if scene == "heute-routinen":
            assert {"asse-routinen-page", "asse-routine-new", "asse-routine-r-1", "heute-routinen"} <= keys(tree).keys()
            assert "Zu Heute" in texts(tree)
            assert "Mo, Di, Mi, Do, Fr · 09:15 Uhr" in texts(tree)
        if scene == "asse-detail":
            assert {"asse-detail-sheet", "asse-detail-edit", "asse-metric-open", "asse-detail-connect"} <= keys(tree).keys()
        if scene == "asse-empty":
            assert {"asse-ov-wins-empty", "asse-ov-products-empty", "asse-ov-routines-empty", "asse-ov-contacts-empty"} <= keys(tree).keys()
        if scene == "asse-error":
            assert "asse-overview-error" in keys(tree)
            assert "Der Überblick konnte nicht geladen werden. Lade die Seite neu." in texts(tree)

    navigated = capture("shell-compact-table", events=[
        key(0.1, "["), key(0.3, "g"), key(0.5, "e"),
    ])
    assert {"rail-toggle", "alle-table", "nav-agents", "nav-projekte", "settings-open", "view-graph"} <= keys(navigated).keys()
    assert keys(navigated)["rail-toggle"]["label"] == "Seitenleiste ausklappen"

    helped = capture("shell-help", events=[key(0.1, "?", shift=True)], size="420x680")
    # Help reads the one shortcut table: groups, rows by action id, the web's G K for Agents.
    assert {"keyboard-help", "keys-Navigation", "keys-Inbox", "key-nav.agents", "key-palette"} <= keys(helped).keys()
    shell_palette = capture("shell-palette", events=[
        key(0.1, "k", ctrl=True), typing(0.4, "Alle: Graph"),
    ], size="420x680")
    assert "Alle: Graph" in texts(shell_palette)
    for tree, dialog in [(helped, "keyboard-help"), (shell_palette, "palette")]:
        x, _, width, _ = keys(tree)[dialog]["rect"]
        assert 0 < x and x + width < 420

    context = capture("shell-task-commands", scene="detail", events=[
        key(0.15, "k", ctrl=True),
    ])
    assert {"Priorität ändern …", "Auf morgen setzen", "Fällig setzen …", "Für Tag einplanen …", "Zuweisen …"} <= texts(context)
    assert "Wieder öffnen" not in texts(context)

    # The web's capture commands: a date in the query offers it as the due date, a name as
    # the assignee, a past range opens Verlauf, a person shows their open work.
    due = capture("palette-due", scene="detail", events=[key(0.15, "k", ctrl=True), typing(0.4, "übermorgen")], at=1.2)
    assert "Fällig setzen: Übermorgen" in texts(due)
    assign = capture("palette-assign", scene="detail", events=[key(0.15, "k", ctrl=True), typing(0.4, "lea")], at=1.2)
    assert "Zuweisen an Lea Sommer" in texts(assign)
    people = capture("palette-people", scene="today", events=[key(0.15, "k", ctrl=True), typing(0.4, "Mara")], at=1.2)
    assert "Personen" in texts(people) and "Mara Lindqvist" in texts(people)
    ranged = capture("palette-history-range", scene="today", events=[
        key(0.15, "k", ctrl=True), typing(0.4, "letzte woche"), key(1.0, "Enter"),
    ], at=1.8)
    assert "history-range" in keys(ranged), sorted(k for k in keys(ranged) if k and k.startswith("history"))
    trash = keys(capture("palette-trash", scene="today", events=[
        # The selected task's "In den Papierkorb" comes first, as on the web; the command is next.
        key(0.15, "k", ctrl=True), typing(0.4, "Papierkorb"), key(0.8, "Down"), key(0.95, "Enter"),
    ], at=1.6))
    assert "trash-section" in trash and "palette-input" not in trash

    selected = keys(capture("today-selected", events=[key(0.1, "Down")], at=0.25))
    assert selected["task-51"]["fill"] != selected["task-48"]["fill"]
    assert selected["task-51"]["fill"] > selected["task-48"]["fill"]

    completed = keys(capture("today-completed", events=[key(0.1, "Down"), key(0.25, "x")]))
    assert "task-51" not in completed and "task-48" in completed

    reverted = capture("today-undo", events=[
        key(0.1, "Down"), key(0.25, "x"), key(0.6, "z"),
    ])
    assert "task-51" in keys(reverted)
    assert "Rückgängig gemacht." in texts(reverted)

    # Sample the actual entrance 300 ms after the shortcut, with no layout settling.
    # The window is opaque on Linux, so its PNG alpha cannot tell us the sheet's alpha.
    opened = keys(capture("composer-opaque", events=[key(0.1, "n", ctrl=True)], at=0.4, settle=False))
    sheet = opened["composer"]
    scrim = opened["composer-overlay"]
    assert (
        sheet["opacity"] == sheet["layerOpacity"] == scrim["opacity"] == scrim["layerOpacity"] == 1
        and sheet["fill"].endswith("ff")
    ), (sheet, scrim)

    created = capture("composer-created", events=[
        key(0.1, "t", ctrl=True), typing(0.25, "Pilotnotiz #farnquadrat !hoch"),
        key(0.7, "Enter", ctrl=True), typing(0.85, "Nachtrag"), key(1.05, "Enter"),
    ])
    assert {"task-60", "task-61"} <= keys(created).keys()
    assert {"Pilotnotiz", "Nachtrag"} <= texts(created)
    assert "composer" not in keys(created)

    composed = capture("composer-fields", events=[
        key(0.1, "c"), typing(0.3, "Kundenstand #far"),
        key(0.55, "Tab"), typing(0.65, " /sales !high "),
        tap(0.95, "composer-body"), typing(1.05, "Erste Zeile"),
        key(1.25, "Enter"), typing(1.35, "Zweite Zeile"),
        tap(1.65, "compose-options"), typing(1.8, "Ja"),
        tap(2.0, "compose-option-1"), typing(2.13, "Nein"),
        tap(2.4, "create-task"),
    ], at=3.0)
    assert "Kundenstand" in texts(composed)
    assert "Angelegt · Z-60" in texts(composed)

    pasted = capture("transcript-submitted", events=[
        key(0.1, "t"), tap(0.35, "transcript-paste"),
        typing(0.5, "Mara schreibt die Zusammenfassung."),
        tap(0.95, "transcript-submit"),
    ], at=1.5)
    assert "transcript-dialog" not in keys(pasted)
    with tempfile.TemporaryDirectory(dir=out) as files:
        subtitle = Path(files).resolve() / "Team_Runde.srt"
        subtitle.write_text("1\n00:00:01,000 --> 00:00:02,000\nDer Rollout beginnt.\n")
        picked = capture("transcript-picked", events=[
            key(0.1, "t"), tap(0.35, "transcript-file"),
            {"t": 0.6, "type": "file-dialog", "path": str(subtitle)},
        ])
        assert "Team_Runde.srt" in texts(picked)
        assert any(node.get("text") == "3 Wörter" for node in picked)
    assert any("Keine neuen Aufgaben gefunden" in (node.get("text") or "") for node in pasted)
    recorded = capture("voice-recorded", events=[
        key(0.1, "c"), tap(0.4, "record-voice"), tap(1.0, "record-voice"),
        tap(1.55, "preview-voice"),
    ], at=2.15, realtime=True)
    assert {"preview-voice", "preview-position", "discard-voice"} <= keys(recorded).keys()
    assert "Speichern" in texts(recorded)

    drag = [
        pointer(0.1, "down", 560, 250),
        pointer(0.2, "move", 625, 253),
        pointer(0.25, "move", 760, 257),
        pointer(0.28, "up", 779, 258),
    ]
    # A swipe to the right takes the card's right-hand option (Z-37: Verlängern); Z takes it back.
    dismissed = keys(capture("inbox-swiped", scene="inbox", events=drag))
    assert "card-inbox-37" not in dismissed and "card-inbox-42" in dismissed
    undone = keys(capture("inbox-undone", scene="inbox", events=drag + [key(0.85, "z")]))
    assert "card-inbox-37" in undone

    # → extends Z-37 and Z-42; extending Z-42 clears only its expiry notice, so its question
    # stays as a card of its own, behind the others. ↓ moves through the pile to it (three
    # cards: the own agent's draft is Notiert), and 1 answers it: the question and the
    # assignment go together.
    through = [key(0.1, "Right"), key(0.3, "Right")] + [key(0.5 + 0.12 * step, "Down") for step in range(3)]
    extended = keys(capture("inbox-extended", scene="inbox", events=through))
    assert "card-inbox-42-answer" in extended and "inbox-empty" not in extended
    answered = capture("inbox-answered", scene="inbox", events=through + [key(1.1, "1")])
    assert "card-inbox-42-answer" not in keys(answered) and "3 Karten warten auf dich" in texts(answered)

    # ↓ only moves a card behind the others; ↑ brings it back.
    later = keys(capture("inbox-later", scene="inbox", events=[key(0.1, "Down")]))
    assert "card-inbox-42" in later and "card-inbox-37" not in later
    back = keys(capture("inbox-back", scene="inbox", events=[key(0.1, "Down"), key(0.3, "Up")]))
    assert "card-inbox-37" in back

    # An agent's question: after the person's card, on top, answered with one key; the pile
    # says where the answer went.
    report = Path(os.environ["ZACK_SMOKE_REPORT"]) if os.environ.get("ZACK_SMOKE_REPORT") else None
    question = capture("inbox-fragen", scene="inbox-fragen")
    assert "card-in-r1" in keys(question)
    assert {"Welche Variante der Startseite soll ich bauen?", "Breit mit Seitenleiste", "Empfohlen",
            "Etwas anderes …", "claude-toni", "Dein Agent", "Lichtpunkt"} <= texts(question)
    assert any((text or "").startswith("Ohne Antwort bis") for text in texts(question))
    assert {"answer-1", "answer-2", "answer-3", "request-reply-open"} <= keys(question).keys()
    by_key = capture("inbox-fragen-taste", scene="inbox-fragen", events=[key(0.1, "2")])
    assert "card-in-r1" not in keys(by_key) and "inbox-receipt" in keys(by_key)
    assert "„Breit mit Seitenleiste“ · claude-toni arbeitet weiter" in texts(by_key)
    # Enter sends the recommended answer, as on the web; D opens the card in place and closes
    # it again; R opens the free answer.
    entered = capture("inbox-enter", scene="inbox-fragen", events=[key(0.1, "Enter")])
    assert "card-in-r1" not in keys(entered)
    assert "„Breit mit Seitenleiste“ · claude-toni arbeitet weiter" in texts(entered)
    opened = capture("inbox-open", scene="inbox-fragen", events=[key(0.1, "d")])
    assert {"card-in-r1", "card-opened"} <= keys(opened).keys()
    assert {"Warum du das siehst", "Warum gefragt", "Was blockiert ist", "Ohne Antwort"} <= texts(opened)
    closed = keys(capture("inbox-closed", scene="inbox-fragen", events=[key(0.1, "d"), key(0.4, "d")]))
    assert "card-opened" not in closed and "card-in-r1" in closed
    replied = capture("inbox-reply", scene="inbox-fragen", events=[
        key(0.1, "r"), typing(0.3, "Erst schmal, später breit"), key(0.9, "Enter")])
    assert "card-in-r1" not in keys(replied)
    assert "„Erst schmal, später breit“ · claude-toni arbeitet weiter" in texts(replied)
    # A click on the card (no travel) opens it as well.
    clicked = keys(capture("inbox-click", scene="inbox-fragen", events=[
        pointer(0.1, "down", 700, 260), pointer(0.2, "up", 700, 260)]))
    assert "card-opened" in clicked
    answered_scene = capture("inbox-antwort", scene="inbox-antwort")
    assert "inbox-receipt" in keys(answered_scene)
    # An approval shows the bound values; the first → only arms it.
    approval = capture("inbox-freigabe", scene="inbox-antwort", events=[key(0.1, "Right")])
    assert {"approval-facts", "card-in-r2"} <= keys(approval).keys()
    assert {"einkauf@hafenblick.example", "Nochmal →"} <= texts(approval)
    # What agents noted for their own work is apart from the pile, and not counted; each row
    # has the card's own options, the header the web's "Alle festschreiben".
    notiert = capture("inbox-notiert", scene="inbox-notiert")
    assert {"inbox-records", "records-keep-all", "record-in-77", "record-keep-in-77", "record-drop-in-77"} <= keys(notiert).keys()
    assert {"Alle festschreiben", "8 Karten warten auf dich", "Festschreiben"} <= texts(notiert)
    kept = keys(capture("inbox-festgeschrieben", scene="inbox-notiert", events=[tap(0.1, "records-keep-all")]))
    assert "record-in-77" not in kept and "inbox-records" in kept
    one = keys(capture("inbox-notiert-zeile", scene="inbox-notiert", events=[tap(0.1, "record-keep-in-77")]))
    assert "record-in-77" not in one and "record-in-78" in one
    # A clarification: Enter takes the first step and is consumed; a second Enter in the same
    # turn finds the next question not yet on screen and answers nothing.
    steps = capture("inbox-klaeren", scene="inbox-klaeren", events=[key(0.1, "Enter"), key(0.1, "Enter")])
    assert "card-in-r1" in keys(steps) and "answers-1" in keys(steps) and "inbox-receipt" not in keys(steps)
    assert {"Frage 2 von 2", "Mit Seitenleiste?"} <= texts(steps)
    done = capture("inbox-geklaert", scene="inbox-klaeren", events=[key(0.1, "Enter"), key(0.6, "Enter")])
    assert "card-in-r1" not in keys(done) and "„Breit“, „Nein“ · claude-toni arbeitet weiter" in texts(done)
    # An approval with a value that did not arrive says so and cannot be granted.
    broken = capture("inbox-unvollstaendig", scene="inbox-unvollstaendig", events=[key(0.1, "Right"), key(0.4, "Right")])
    assert {"card-in-r2", "approval-incomplete"} <= keys(broken).keys() and "inbox-receipt" not in keys(broken)
    # A typed credential does not survive a project opened from the rail (tall enough that the
    # rail's projects stay in view below its areas).
    away = capture("inbox-zugang-weg", scene="inbox-zugang", size="1180x860", events=[
        tap(0.1, "request-credential"), typing(0.2, "geheim-123"), tap(0.6, "project-lichtpunkt"), tap(1.0, "nav-inbox")])
    assert "card-in-r4" in keys(away) and "request-credential" not in keys(away)
    escaped = capture("inbox-zugang-esc", scene="inbox-zugang", events=[
        tap(0.1, "request-credential"), typing(0.2, "geheim-123"), key(0.6, "Escape")])
    assert "card-in-r4" in keys(escaped) and not keys(escaped)["request-credential"]["focused"]
    assert "geheim-123" not in json.dumps(escaped)
    # ... nor Einstellungen opened over it and closed again.
    covered = capture("inbox-zugang-modal", scene="inbox-zugang", events=[
        tap(0.1, "request-credential"), typing(0.2, "geheim-123"), tap(0.6, "settings-open"), key(1.0, "Escape")])
    assert "card-in-r4" in keys(covered) and "request-credential" not in keys(covered)
    # As on the web, Notiert is a tab, not a key.
    switched = keys(capture("inbox-n", scene="inbox-fragen", events=[tap(0.1, "inbox-tab-notiert")]))
    assert "inbox-records" in switched
    # A person, your agent and a colleague's agent side by side.
    senders = capture("inbox-absender", scene="inbox-absender", size="1560x820")
    assert {"Mara Lindqvist", "claude-toni", "Dein Agent", "codex-mara", "Agent von Mara Lindqvist"} <= texts(senders)
    # The assigned task, takeover and two key requests need a reply. Group the thirty
    # agent drafts under Notiert and exclude withdrawn questions from the waiting count.
    for lang, waiting, tab, noted in (("de", "4 Karten warten auf dich", "Für dich · 4", "Notiert · 16"),
                                      ("en", "4 cards wait for you", "For you · 4", "Noted · 16")):
        pile = capture(f"inbox-annahme-{lang}", scene="inbox-annahme", extra_env={"ZACK_LANG": lang})
        assert {waiting, tab, noted} <= texts(pile), lang
        assert "card-a-key-0" in keys(pile) and not any((k or "").startswith("card-a-d-") for k in keys(pile))
        bundle = texts(capture(f"inbox-annahme-notiert-{lang}", scene="inbox-annahme-notiert", extra_env={"ZACK_LANG": lang}))
        assert ("30 Entwürfe von @notes-toni" if lang == "de" else "30 drafts from @notes-toni") in bundle, lang
    inbox_link_scenes(capture, keys, texts)
    # The full pile: 54 rows, eight cards; the count is the server's.
    stapel = capture("inbox-stapel", scene="inbox-stapel")
    assert {"8 Karten warten auf dich", "Für dich · 8"} <= texts(stapel)
    # A burst, opened: every draft with a box; three ticked change the options.
    burst = capture("inbox-burst", scene="inbox-burst")
    assert {"burst-drafts", "burst-tick-all", "inbox-option-1", "inbox-option-2", "inbox-option-3"} <= keys(burst).keys()
    assert {"25 Entwürfe von @codex-mara", "3 übernehmen", "Rest verwerfen", "Auswahl aufheben",
            "3 ausgewählt, 22 weitere offen."} <= texts(burst)
    # 1 takes the three in one step: the card stays, with the rest; Z brings all three back.
    taken = capture("inbox-burst-genommen", scene="inbox-burst", events=[key(0.1, "1")])
    assert "22 Entwürfe von @codex-mara" in texts(taken) and "8 Karten warten auf dich" in texts(taken)
    undone = capture("inbox-burst-zurueck", scene="inbox-burst", events=[key(0.1, "1"), key(0.5, "z")])
    assert "25 Entwürfe von @codex-mara" in texts(undone)
    # ← arms "Rest verwerfen", a second ← discards the 22 others; the three stay as the card.
    dropped = capture("inbox-burst-rest", scene="inbox-burst", events=[key(0.1, "Left"), key(0.4, "Left")])
    assert "3 Entwürfe von @codex-mara" in texts(dropped)
    # The key request: the keys grouped by collection, each group with when it applies; a box
    # carries what the server offered (collection/NAME); approving some.
    keyed = capture("inbox-schluessel", scene="inbox-schluessel")
    assert {"key-review", "key-tick-lantern-test/LANTERN_TEST_TOKEN", "key-tick-lantern-webhooks/LANTERN_WEBHOOK_SECRET",
            "request-decline-open"} <= keys(keyed).keys()
    assert {"Alle freigeben", "Ablehnen", "Sammlung lantern-test", "gilt sofort", "Sammlung lantern-webhooks",
            "gilt, wenn auch Jonas Weber zustimmt", "Rechner"} <= texts(keyed)
    some = capture("inbox-schluessel-teil", scene="inbox-schluessel",
                   events=[tap(0.1, "key-tick-lantern-webhooks/LANTERN_WEBHOOK_SECRET")])
    assert "1 von 2 freigeben" in texts(some)
    declined = capture("inbox-schluessel-nein", scene="inbox-schluessel", events=[
        key(0.1, "r"), typing(0.3, "Bitte erst morgen"), key(0.9, "Enter")])
    assert "card-in-k1" not in keys(declined) and "7 Karten warten auf dich" in texts(declined)
    # The wiki digest: its lines, each decided in place. Only the nightly correction is taken
    # over here, and only where it is seen whole; the hints (unbacked, alike tasks) and the
    # overflow line do not count.
    def inside(node, frame):
        x, y, w, h = node["rect"]
        fx, fy, fw, fh = frame
        return fx <= x and fy <= y and x + w <= fx + fw + 0.5 and y + h <= fy + fh + 0.5

    def ends_before(text, buttons):
        return text["rect"][0] + text["rect"][2] <= buttons["rect"][0] + 0.5

    digest = capture("inbox-digest", scene="inbox-digest")
    assert {"digest-lines", "digest-settle-d-3", "digest-settle-d-4", "digest-open-d-1", "digest-correction-d-0",
            "digest-settle-d-0", "digest-open-d-6", "digest-task-d-7", "digest-more"} <= keys(digest).keys()
    assert "digest-settle-d-1" not in keys(digest) and "digest-settle-d-6" not in keys(digest)
    # The first correction's line, its passage, replacement and quote, lie within the card's
    # visible content beside its "Übernehmen"; the long one (a quote of many lines) gets "Ansehen".
    shown = keys(digest)
    visible = shown["card-content-in-d1"]["rect"]
    assert inside(shown["digest-line-d-0"], visible), (shown["digest-line-d-0"]["rect"], visible)
    assert "digest-open-d-8" in shown and "digest-settle-d-8" not in shown
    assert {"5 Punkte im Wiki", "Stimmt noch", "Aufwecken", "Übernommen", "Übernehmen", "Ansehen", "Prüfen",
            "Steht im Stand", "Wird zu", "Laut Angebot Q1", "Nicht belegt", "Doppelt?",
            "Und 3 weitere Punkte – sie kommen in den nächsten Tagen."} <= texts(digest)
    verified = capture("inbox-digest-bestaetigt", scene="inbox-digest", events=[
        {"t": 0.1, "type": "wheel", "key": "digest-lines", "dy": -1100}, tap(0.5, "digest-settle-d-3")], at=1.8)
    assert {"4 Punkte im Wiki", "Bestätigt"} <= texts(verified)
    corrected = capture("inbox-digest-korrektur", scene="inbox-digest", events=[tap(0.1, "digest-settle-d-0")])
    assert "4 Punkte im Wiki" in texts(corrected) and "digest-settle-d-0" not in keys(corrected)
    # The long correction: "Ansehen" opens the card with it first, read from its top; its
    # "Übernehmen" sits under the quote.
    looked = capture("inbox-digest-lang", scene="inbox-digest", events=[
        {"t": 0.1, "type": "wheel", "key": "digest-lines", "dy": -300}, tap(0.5, "digest-open-d-8")], at=1.8)
    shown = keys(looked)
    assert {"digest-correction-d-8", "digest-settle-d-8"} <= shown.keys() and "digest-open-d-8" not in shown
    assert shown["digest-line-d-8"]["rect"][1] < shown["digest-line-d-0"]["rect"][1], "the long one comes first"
    assert shown["digest-settle-d-8"]["rect"][1] >= shown["digest-correction-d-8"]["rect"][1] + shown["digest-correction-d-8"]["rect"][3]
    end = capture("inbox-digest-lang-ende", scene="inbox-digest", events=[
        {"t": 0.1, "type": "wheel", "key": "digest-lines", "dy": -300}, tap(0.5, "digest-open-d-8"),
        {"t": 1.2, "type": "wheel", "key": "digest-correction-d-8", "dy": -200}], at=2.4)
    assert "digest-settle-d-8" in keys(end)
    taken = capture("inbox-digest-lang-uebernommen", scene="inbox-digest", events=[
        {"t": 0.1, "type": "wheel", "key": "digest-lines", "dy": -300}, tap(0.5, "digest-open-d-8"),
        {"t": 1.2, "type": "wheel", "key": "digest-correction-d-8", "dy": -200}, tap(1.6, "digest-settle-d-8")], at=2.4)
    assert "4 Punkte im Wiki" in texts(taken) and "digest-settle-d-8" not in keys(taken)
    # The smallest window has no room for a correction on the stack: both open the card.
    small = keys(capture("inbox-digest-klein", scene="inbox-digest", size="820x560"))
    assert {"digest-open-d-0", "digest-open-d-8"} <= small.keys() and "digest-settle-d-0" not in small
    # "Ansehen" on an ordinary suggestion opens the page at its suggestions.
    seen = keys(capture("inbox-digest-ansehen", scene="inbox-digest", events=[
        {"t": 0.1, "type": "wheel", "key": "digest-lines", "dy": -900}, tap(0.5, "digest-open-d-1")], at=1.8))
    assert {"wiki-suggestions", "wiki-suggestion-sug-4"} <= seen.keys() and "digest-lines" not in seen
    # Notiert: the own agent's assignment and page change, an ended key grant, a withdrawn question.
    noted = capture("inbox-stapel-notiert", scene="inbox-stapel-notiert")
    assert {"record-in-380", "record-in-e1", "record-in-w1", "records-keep-all", "record-in-c1",
            "doc-change-before-in-c1", "doc-change-after-in-c1", "record-drop-in-c1"} <= keys(noted).keys()
    assert {"Alle abhaken", "Gesehen", "Gelesen", "Passt", "Zurücknehmen", "Vorher", "Jetzt",
            "Quelle: eigene Seite · Geändert: Stand"} <= texts(noted)
    assert any("Auf deiner Liste" in (text or "") for text in texts(noted))
    # Each record's title and meta line end before its buttons, also in the smallest window.
    for name, size in (("inbox-stapel-notiert", None), ("inbox-notiert-klein", "820x560")):
        shown = keys(noted) if size is None else keys(capture(name, scene="inbox-stapel-notiert", size=size))
        rows = [key[len("record-meta-"):] for key in shown if key and key.startswith("record-meta-")]
        assert {"in-79", "in-c1", "in-380"} <= set(rows), rows
        for row in rows:
            assert ends_before(shown[f"record-meta-{row}"], shown[f"record-actions-{row}"]), (name, row)
    reverted = keys(capture("inbox-zurueckgenommen", scene="inbox-stapel-notiert", events=[tap(0.1, "record-drop-in-c1")]))
    assert "record-in-c1" not in reverted and "record-in-380" in reverted
    # Schlüssel: collections with their keys; a key's sheet, a collection's sheet, adding.
    page = capture("schluessel", scene="schluessel")
    assert {"key-bundle-lantern-test", "key-row-lantern-test-LANTERN_TEST_TOKEN", "key-bundle-personal", "keys-add"} <= keys(page).keys()
    assert {"Schlüssel", "6 Schlüssel · 1 Freigabe läuft", "Nur für dich", "noch kein Wert"} <= texts(page)
    sheet = capture("schluessel-key", scene="schluessel-key")
    assert {"key-value", "key-reveal", "key-copy", "key-new-value", "key-revoke-person-mara", "key-grant-grant-1", "key-end-grant-1", "key-erase"} <= keys(sheet).keys()
    assert {"Anzeigen", "Kopieren", "Freigaben", "Frühere Werte"} <= texts(sheet)
    # The demo has no values: "Anzeigen" says so instead of showing anything.
    refused = capture("schluessel-anzeigen", scene="schluessel-key", events=[tap(0.1, "key-reveal")])
    assert "In der Demo gibt es keine Werte zum Anzeigen." in texts(refused)
    ended = capture("schluessel-beendet", scene="schluessel-key", events=[
        {"t": 0.1, "type": "scroll", "x": 590, "y": 450, "dy": -500}, tap(0.6, "key-end-grant-1")])
    assert "key-grant-grant-1" not in keys(ended) and "Gerade hat niemand eine Freigabe." in texts(ended)
    confirm = capture("schluessel-loeschen", scene="schluessel-key", events=[
        {"t": 0.1, "type": "scroll", "x": 590, "y": 450, "dy": -1500}, tap(0.6, "key-erase")])
    assert "key-erase-confirm" in keys(confirm)
    collection = capture("schluessel-sammlung", scene="schluessel-sammlung")
    assert {"key-purpose", "key-always-ask", "key-sheet-row-LANTERN_REGION"} <= keys(collection).keys()
    capture("schluessel-neu", scene="schluessel-neu")
    pasted = capture("schluessel-env", scene="schluessel-env")
    assert {"key-add-entry-LANTERN_TEST_TOKEN", "key-add-entry-LANTERN_ARCHIVE_KEY", "key-add-replace-LANTERN_TEST_TOKEN"} <= keys(pasted).keys()
    assert "key-add-entry-LANTERN_PENDING" not in keys(pasted)
    assert "Ohne Wert übersprungen: LANTERN_PENDING." in texts(pasted)
    assert "1 speichern" in texts(pasted)
    # Large key store (83 collections): collapsed rows, open on click, `/` focuses search,
    # search opens matching collections with matching keys, no-match empty state, Esc clears.
    many = capture("schluessel-viele", scene="schluessel-viele")
    assert {"keys-search", "key-bundle-bergbahn-dev", "key-bundle-manage-bergbahn-dev"} <= keys(many).keys()
    assert "key-row-bergbahn-dev-DATABASE_URL" not in keys(many)
    many_open = capture("schluessel-viele-offen", scene="schluessel-viele",
                        events=[tap(0.15, "key-bundle-bergbahn-dev")], at=1.0)
    assert "key-row-bergbahn-dev-DATABASE_URL" in keys(many_open)
    many_match = capture("schluessel-viele-suche", scene="schluessel-viele",
                         events=[key(0.15, "/"), typing(0.3, "orchard zahlung")], at=1.2)
    assert {"keys-search-count", "key-row-orchard-dev-STRIPE_SECRET_KEY"} <= keys(many_match).keys()
    assert "key-row-orchard-dev-DATABASE_URL" not in keys(many_match)
    many_empty = capture("schluessel-viele-leer", scene="schluessel-viele",
                         events=[key(0.15, "/"), typing(0.3, "gibt-es-nicht-999")], at=1.2)
    assert {"keys-no-match", "keys-clear-search"} <= keys(many_empty).keys()
    many_cleared = capture("schluessel-viele-geleert", scene="schluessel-viele",
                           events=[key(0.15, "/"), typing(0.3, "orchard"), key(0.8, "Escape")], at=1.3)
    assert "keys-search-count" not in keys(many_cleared) and "key-bundle-bergbahn-dev" in keys(many_cleared)
    # A typed value goes to the (demo) server and nowhere else: not into the tree, not into
    # the log, and the new key opens on its sheet.
    made_up = "zz-erfunden-7319"
    saved = capture("schluessel-gespeichert", scene="schluessel-neu", events=[
        tap(0.1, "key-add-name"), typing(0.2, "neuer test key"), tap(0.6, "key-add-value"), typing(0.7, made_up),
        key(1.1, "Enter")], at=1.7)
    assert "key-sheet" in keys(saved) and "NEUER_TEST_KEY" in texts(saved)
    for name in ("schluessel-gespeichert", "schluessel-env", "schluessel-anzeigen"):
        for suffix in (".json", ".log"):
            written = (out / f"{name}{suffix}").read_text()
            assert made_up not in written and "demo-eins" not in written, name
    policy = capture("agent-policy", scene="agents", size="1280x2000", events=[
        tap(0.2, "agent-policy-claude-toni"),
        typing(0.45, "Schreibt Testnotizen"),
        tap(0.85, "agent-capability-tags"), typing(1.05, "testnotiz"),
        tap(1.3, "agent-capability-allowed"), typing(1.5, "testnotiz"),
        tap(1.75, "agent-capability-save"),
        tap(2.1, "action-policy-send-external-never"),
    ], at=2.7)
    assert {"Gespeichert.", "Extern senden"} <= texts(policy)
    assert "testnotiz" in texts(policy)
    assert keys(policy)["action-policy-send-external-never"]["fill"] != keys(policy)["action-policy-send-external-self"]["fill"]

    preset = capture("agent-autonomy", scene="agents", size="1280x2000", events=[
        tap(0.2, "autonomy-approval"), tap(0.5, "agent-policy-claude-toni"),
    ], at=1.1)
    assert keys(preset)["autonomy-approval"]["fill"] != keys(preset)["autonomy-safe"]["fill"]
    assert keys(preset)["action-policy-send-external-self"]["focusable"] is False

    stand = capture("task-stand", scene="detail", size="1180x1700", events=[
        tap(0.2, "stand-edit"), typing(0.45, "Pilot prüfen"),
        tap(0.7, "stand-done"), typing(0.9, "Liste erstellt"),
        tap(1.15, "stand-next"), typing(1.35, "Liste teilen"),
        tap(1.6, "stand-where"), typing(1.8, "Projektordner"),
        tap(2.05, "stand-open"), typing(2.25, "Datum"),
        tap(2.5, "stand-save"),
    ], at=3.0)
    assert {"Stand · übernommen", "Nächster Schritt · Liste teilen"} <= texts(stand)
    assert "stand-save" not in keys(stand)

    def linked_title_fits(tree, *, short):
        rows = keys(tree)
        chip, remove = rows["link-51"], rows["unlink-51"]
        title = next(node for node in tree if node["path"].startswith(f"{chip['path']}/") and node.get("text"))
        link_x, _, link_width, _ = chip["rect"]
        remove_x, _, remove_width, _ = remove["rect"]
        text_x, _, text_width, _ = title["rect"]
        assert remove_width == 32
        assert text_x + text_width <= link_x + link_width < remove_x
        assert title["textSize"][0] <= text_width + 0.1
        assert title["text"].startswith("Z-51 ")
        if short:
            assert title["text"] == "Z-51 Übergabe"
        else:
            assert "zur Übergabe schreiben" in chip["label"]

    linked_title_fits(stand, short=False)
    short_link = capture("task-short-link", scene="detail-short-link", size="1180x950")
    linked_title_fits(short_link, short=True)

    shared = capture("inbox-shared-handoff", scene="inbox-shared-handoff")
    assert {"Bis Mitternacht erlauben", "lichtplan"} <= texts(shared)
    detail = capture("inbox-shared-detail", scene="inbox-shared-handoff", events=[key(0.1, "d")])
    assert {"Warum der Auftrag nötig ist", "Empfänger", "@claude-toni", "Vermittlungsstatus", "Erwarteter Beleg"} <= texts(detail)
    assert "Was der Agent währenddessen tut" not in texts(detail)
    granted = capture("inbox-shared-allowed", scene="inbox-shared-handoff", events=[
        key(0.25, "3"), key(0.55, "3"),
    ], at=1.1)
    assert "card-in-r1" not in keys(granted)

    # Meetings, behind their switch: off, there is no way in (no rail entry, no palette command,
    # no Settings row); on, an owner reaches them from Settings → Workspace.
    assert "settings-meetings" not in keys(capture("settings-meetings-aus", scene="settings"))
    assert "settings-meetings" in keys(capture("settings-meetings", scene="settings-meetings"))
    listed = capture("meetings", scene="meetings")
    assert {"meetings-google", "meetings-slack-toggle", "meetings-external-ask", "meetings-retention-90",
            "meeting-row-m-weekly", "meeting-row-m-verwaist", "meeting-delete-m-verwaist", "meetings-add"} <= keys(listed).keys()
    assert "nav-meetings" not in keys(listed)
    assert {"Privates Meeting einer Person, die nicht mehr dabei ist", "wartet auf Auswertung"} <= texts(listed)
    assert any("Bis sie es teilt, bekommt niemand sonst seinen Inhalt" in (t or "") for t in texts(listed))
    # A departed person's private meeting: only its label, and deleted in two steps.
    gone = capture("meetings-geloescht", scene="meetings", events=[
        {"t": 0.1, "type": "scroll", "x": 590, "y": 450, "dy": -3000}, tap(0.5, "meeting-delete-m-verwaist"),
        tap(0.8, "meeting-delete-m-verwaist")], at=1.4)
    assert "meeting-row-m-verwaist" not in keys(gone)
    # One meeting: the proposals in full and editable, the quote under each; accepting one with
    # the person's own title sends that title, and the task carries it.
    one = capture("meeting", scene="meeting")
    assert {"proposal-title-p-messplan", "proposal-body-p-messplan", "proposal-body-p-raster", "proposal-title-p-start",
            "proposal-accept-p-messplan", "proposals-discard-all", "meeting-back"} <= keys(one).keys()
    # "Alle annehmen" only where the whole list is in view at once: not in this window, in a tall one.
    assert "proposals-accept-all" not in keys(one)
    assert "proposals-accept-all" in keys(capture("meeting-hoch", scene="meeting", size="1440x1700"))
    assert "„Mara: Ich schreibe den Messplan bis Freitag.“" in texts(one)
    accepted = capture("meeting-angenommen", scene="meeting", events=[
        tap(0.1, "proposal-title-p-messplan"), key(0.2, "End"), typing(0.3, " (Entwurf eins)"),
        tap(0.9, "proposal-accept-p-messplan")], at=1.6)
    assert "proposal-p-messplan" not in keys(accepted)
    assert {"proposal-p-raster", "proposal-p-start"} <= keys(accepted).keys()
    assert "Messplan für den Pilot schreiben (Entwurf eins)" in texts(accepted)
    # Sharing is said before it is done, and cannot be taken back.
    asked = capture("meeting-teilen", scene="meeting", events=[
        {"t": 0.1, "type": "scroll", "x": 590, "y": 450, "dy": -4000}, tap(0.5, "meeting-share")], at=1.0)
    assert {"meeting-share-confirm", "meeting-share-cancel"} <= keys(asked).keys()
    assert any("Das lässt sich nicht zurücknehmen." in (t or "") for t in texts(asked))
    shared = capture("meeting-geteilt", scene="meeting", events=[
        {"t": 0.1, "type": "scroll", "x": 590, "y": 450, "dy": -4000}, tap(0.5, "meeting-share"),
        tap(0.9, "meeting-share-confirm")], at=1.5)
    assert "meeting-share" not in keys(shared) and "Das ganze Team: das Meeting, sein Text und die Vorschläge." in texts(shared)
    # A meeting Zack asks about: evaluate or skip, nothing else.
    ask = capture("meeting-fragen", scene="meeting-fragen")
    assert {"meeting-read", "meeting-skip"} <= keys(ask).keys() and "proposals-accept-all" not in keys(ask)
    # The Inbox card: collapsed, only "Details" and "Alle verwerfen"; accepting only next to the
    # full, editable list.
    card = capture("inbox-meeting", scene="inbox-meeting")
    assert "card-row-m-weekly" in keys(card) and "3 Vorschläge aus „Weekly Lichtpunkt“" in texts(card)
    assert "Alle verwerfen" in texts(card) and not {"Annehmen", "Alle annehmen"} & texts(card)
    assert not any((k or "").startswith("proposal-title-") for k in keys(card))
    opened = capture("inbox-meeting-offen", scene="inbox-meeting-offen")
    assert {"proposal-title-p-messplan", "proposal-accept-p-messplan", "proposals-discard-all"} <= keys(opened).keys()
    assert "proposals-accept-all" not in keys(opened)
    # Opened, the hint keeps what accepting means and drops the way to the details.
    assert "Was du annimmst, sieht das Team." in texts(opened)
    assert not any("(D)" in (t or "") for t in texts(opened))
    tall = capture("inbox-meeting-offen-hoch", scene="inbox-meeting-offen", size="1440x1700")
    assert "proposals-accept-all" in keys(tall)
    asking = capture("inbox-meeting-fragen", scene="inbox-meeting-fragen")
    assert {"Abstimmung mit Hafenblick", "Externe waren dabei. Auswerten?", "Auswerten", "Verwerfen"} <= texts(asking)
    read = capture("inbox-meeting-ausgewertet", scene="inbox-meeting-fragen", events=[key(0.1, "1")])
    assert "card-row-m-hafenblick" not in keys(read)
    # A pasted transcript becomes the person's own meeting and opens on its page.
    pasted_meeting = capture("transcript-meeting", scene="transcript-meeting")
    assert "transcript-instruction" not in keys(pasted_meeting)
    added = capture("transcript-meeting-neu", scene="transcript-meeting", events=[tap(0.1, "transcript-submit")], at=0.8)
    assert {"meeting-page", "meeting-back"} <= keys(added).keys() and "Abstimmung Lichtpunkt" in texts(added)
    # The Agents screen: hand-overs to stop, the own open requests to withdraw with a reason.
    log = capture("agents-uebergaben", scene="agents-uebergaben", events=[
        {"t": 0.1, "type": "scroll", "x": 590, "y": 450, "dy": -1000}], at=0.6)
    assert {"handoffs-in", "handoffs-out", "handoff-stop-h-staging", "handoff-stop-h-messplan"} <= keys(log).keys()
    assert "handoff-stop-h-export" not in keys(log)
    assert {"Stoppen", "Lieferung sperren", "Ziel · lichtpunkt/staging-db", "Selbst, außer Geld bewegen und endgültig löschen"} <= texts(log)
    # A question between agents shows its replies as one thread, in either language.
    for lang, title, side in (("de", "Verlauf · 3 Antworten", "schließt ab"), ("en", "Thread · 3 replies", "settles it")):
        thread = capture(f"agents-verlauf-{lang}", scene="agents-uebergaben", events=[
            {"t": 0.1, "type": "scroll", "x": 590, "y": 450, "dy": -1000}], at=0.6, extra_env={"ZACK_LANG": lang})
        assert "handoff-thread-h-postgres" in keys(thread), lang
        assert title in texts(thread) and any(side in (text or "") for text in texts(thread)), lang
    withdrawing = capture("agents-rueckzug", scene="agents-uebergaben", events=[
        {"t": 0.1, "type": "scroll", "x": 590, "y": 450, "dy": -1000}, tap(0.4, "handoffs-out"),
        tap(0.7, "handoff-withdraw-q-vorlage"), typing(0.9, "Hat sich erledigt")], at=1.5)
    assert {"handoff-reason", "handoff-withdraw-confirm", "handoff-withdraw-cancel"} <= keys(withdrawing).keys()
    withdrawn = capture("agents-zurueckgezogen", scene="agents-uebergaben", events=[
        {"t": 0.1, "type": "scroll", "x": 590, "y": 450, "dy": -1000}, tap(0.4, "handoffs-out"),
        tap(0.7, "handoff-withdraw-q-vorlage"), typing(0.9, "Hat sich erledigt"), key(1.4, "Enter")], at=2.0)
    assert "handoff-q-vorlage" not in keys(withdrawn) and "handoff-q-raster" in keys(withdrawn)
    # Meeting content stays on screen and in the tree; it never reaches a log.
    for name in ("meetings", "meeting", "meeting-angenommen", "meeting-geteilt", "inbox-meeting-offen",
                 "inbox-meeting-ausgewertet", "transcript-meeting-neu"):
        written = (out / f"{name}.log").read_text()
        for content in ("Messplan", "Lichtpunkt", "Hafenblick", "Kim Haas", "Mara:", "Entwurf eins", "Ich schreibe den Messplan"):
            assert content not in written, (name, content)
    if report:
        report.mkdir(parents=True, exist_ok=True)
        for name in ("inbox-fragen", "inbox-open", "inbox-antwort", "inbox-freigabe", "inbox-notiert",
                     "inbox-absender", "inbox-reply", "inbox-stapel", "inbox-burst", "inbox-burst-genommen",
                     "inbox-burst-rest", "inbox-schluessel", "inbox-schluessel-teil", "inbox-digest",
                     "inbox-digest-bestaetigt", "inbox-digest-korrektur", "inbox-digest-ansehen",
                     "inbox-digest-lang", "inbox-digest-lang-ende", "inbox-digest-klein",
                     "inbox-stapel-notiert", "inbox-notiert-klein", "inbox-zurueckgenommen", "schluessel", "schluessel-key",
                     "schluessel-sammlung", "schluessel-neu", "schluessel-env", "schluessel-loeschen",
                     "meetings", "meeting", "meeting-angenommen", "meeting-teilen", "meeting-fragen", "inbox-meeting",
                     "inbox-meeting-offen", "inbox-meeting-offen-hoch", "inbox-meeting-fragen", "settings-meetings", "transcript-meeting",
                     "agents-uebergaben", "agents-rueckzug"):
            (report / f"{name}.png").write_bytes((out / f"{name}.png").read_bytes())

    claimed = keys(capture("pinnwand-claimed", scene="pinnwand", events=[tap(0.1, "claim-57")]))
    assert "task-57" not in claimed and "task-59" in claimed

    # Z-58 is fourth: ↓ three times, then its third option "Weitergeben …" opens the picker.
    passed = keys(capture("inbox-passed", scene="inbox", events=[
        key(0.1, "Down"), key(0.25, "Down"), key(0.4, "Down"), key(0.6, "3"), key(0.9, "2")]))
    assert "card-inbox-58" not in passed and "picker" not in passed

    pulled = keys(capture("backlog-pulled", scene="backlog", events=[key(0.1, "h")]))
    assert "task-37" not in pulled and "task-42" in pulled

    shifted = capture("board-shifted", scene="board", events=[
        key(0.15, "Down"), key(0.35, "Right", shift=True),
    ])
    assert any("Z-37" in (caption or "") for caption in texts(shifted))
    assert "board-done-drop" in keys(shifted)
    board_drag_scene(capture, keys, texts)
    restored = capture("trash-restored", scene="trash", events=[
        key(0.15, "w"), tap(0.4, "trash-restore-37"),
        typing(0.55, "Wird wieder gebraucht."), key(0.95, "Enter"),
    ])
    assert "task-37" in keys(restored)
    assert "Zurückgeholt · Z-37" in texts(restored)

    commented = capture("detail-commented", events=[
        key(0.1, "Enter"), tap(0.55, "comment-input"),
        typing(0.67, "Zugang geprüft."), key(0.95, "Enter", ctrl=True),
    ])
    assert "Zugang geprüft." in texts(commented)

    edited = capture("detail-edited", scene="detail", events=[
        tap(0.3, "edit-task-title"), key(0.5, "a", ctrl=True),
        typing(0.65, "Neuer Pilottitel"), key(0.9, "Enter"),
        tap(1.15, "task-more"),
    ])
    assert any((title or "").endswith("Neuer Pilottitel") for title in texts(edited))
    assert "task-options" in keys(edited)

    # Day planning: D opens "Einplanen für" on the selected task; a day plans it, undo names it.
    planned = capture("plan-morgen", events=[key(0.1, "Down"), key(0.25, "d"), tap(0.6, "pick-1")], at=1.2)
    assert any((text or "").startswith("Eingeplant für Morgen") for text in texts(planned))
    picker = capture("plan-picker", scene="detail-team", events=[key(0.15, "d")], at=0.6)
    assert {"Einplanen für", "Heute", "Morgen", "Kein Tag (Backlog)", "Datum"} <= texts(picker)
    # A day in plain words: the demo reads "übermorgen" (the server's time.parse reads many more).
    today = datetime.date.today()
    weekday = today.weekday()
    days = [today, today + datetime.timedelta(1), today + datetime.timedelta((11 - weekday) % 7 or 7),
            today + datetime.timedelta(7 - weekday)]
    custom = len(dict.fromkeys(days)) + 1
    worded = capture("plan-worte", scene="detail-team", events=[
        key(0.15, "d"), tap(0.5, f"pick-{custom}"), typing(0.8, "übermorgen"), key(1.3, "Enter")], at=1.9)
    assert "field-plan" in keys(worded) and "panel-due-input" not in keys(worded)
    # Dictation into the comment field: press, speak (the demo's sine), press again.
    dictated = capture("diktat", scene="detail-team", events=[tap(0.3, "dictate-comment"), tap(1.0, "dictate-comment")], at=2.4)
    assert any("Angebot für die Werkstatt bis Freitag prüfen" in (text or "") for text in texts(dictated))
    listening = capture("diktat-laeuft", scene="composer-team", events=[tap(0.3, "dictate-title")], at=1.4)
    assert "dictate-title" in keys(listening) and "dictate-body" in keys(listening)
    assert any((text or "").startswith("Diktat beenden") for text in
               (node.get("label") for node in listening if node.get("key") == "dictate-title"))
    if report:
        for name in ("plan-picker", "plan-worte", "diktat", "diktat-laeuft"):
            (report / f"{name}.png").write_bytes((out / f"{name}.png").read_bytes())

    def body(tree):
        return next(node.get("text") or "" for node in tree if node.get("key") == "wiki-body")

    # 1-step N creates "Neue Seite" with title selected; typing replaces it and updates the slug.
    created = keys(capture("wiki-created", scene="wiki", events=[
        key(0.1, "n"), typing(0.4, "Release Checkliste"), key(0.85, "s", ctrl=True),
    ]))
    assert {"doc-release-checkliste", "wiki-body", "wiki-title"} <= created.keys()
    # "Neue Unterseite" in the page menu creates a subpage of the open page: it sits indented under it.
    sub = capture("wiki-subpage", scene="wiki-page", events=[
        tap(0.1, "wiki-more"), tap(0.35, "wiki-page-child"), typing(0.7, "Unterseite Probe"), key(1.15, "s", ctrl=True),
    ], at=1.6)
    rows = keys(sub)

    def title_x(row, text):
        x, y, w, h = rows[row]["rect"]
        return next(n["rect"][0] for n in sub if n.get("text") == text
                    and x <= n["rect"][0] < x + w and y <= n["rect"][1] < y + h)
    assert rows["doc-unterseite-probe"]["rect"][1] == rows["doc-architektur"]["rect"][1] + rows["doc-architektur"]["rect"][3] + 1
    assert title_x("doc-unterseite-probe", "Unterseite Probe") > title_x("doc-architektur", "Architektur")

    # Typing autosaves 700 ms later; Ctrl+S saves at once.
    saved = keys(capture("wiki-saved", scene="wiki-page", events=[
        tap(0.1, "wiki-title"), key(0.2, "End"), typing(0.3, " und Betrieb"), key(0.55, "s", ctrl=True),
    ], at=0.8))
    assert saved["wiki-status"]["text"] == "Gespeichert" and "doc-architektur" in saved

    # The palette starts a new page (1-step); a wiki hit and a zack:// link open the page natively.
    started = keys(capture("wiki-palette-new", scene="today", events=[
        key(0.1, "k", ctrl=True), typing(0.3, "Neue Seite im"), key(0.7, "Enter"),
    ]))
    assert "wiki-title" in started and "nav-wiki" in started
    search = [key(0.1, "k", ctrl=True), typing(0.3, "onboarding")]
    listed = capture("wiki-palette-search", scene="today", events=search, at=1.0)
    title = next(node["rect"] for node in listed if node.get("text") == "Onboarding")
    row = next(node["key"] for node in listed if (node.get("key") or "").startswith("palette-")
               and node["key"][8:].isdigit() and node["rect"][1] <= title[1] < node["rect"][1] + node["rect"][3])
    found = keys(capture("wiki-palette-hit", scene="today", events=search + [tap(1.0, row)], at=1.8))
    assert "wiki-article" in found and "palette-input" not in found
    linked = keys(capture("wiki-link", scene="today", events=[{"t": 0.2, "open_url": "zack://wiki/architektur"}], at=1.2))
    assert "wiki-body" in linked and "wiki-article" in linked, sorted(k for k in linked if k and k.startswith("wiki"))

    # A long title wraps instead of scrolling, and a newline in it becomes a space, as on the web.
    titled = keys(capture("wiki-long-title", scene="wiki-page", events=[
        tap(0.1, "wiki-title"), key(0.2, "End"), typing(0.3, " und alles, was dazugehört,"),
        key(0.8, "Enter", shift=True), typing(0.9, "auch wenn der Titel nicht in eine Zeile passt"),
    ]))
    assert "\n" not in titled["wiki-title"]["text"] and "dazugehört, auch" in titled["wiki-title"]["text"], titled["wiki-title"]["text"]
    assert titled["wiki-title"]["rect"][3] > 90, titled["wiki-title"]["rect"]

    # The slash menu inserts an interactive native table with active table toolbar.
    table = keys(capture("wiki-slash-table", scene="wiki-page", events=[
        tap(0.1, "wiki-title"), key(0.2, "Enter"), key(0.3, "Enter"), key(0.35, "Up"),
        typing(0.4, "/tab"), key(0.75, "Enter"),
    ]))
    assert any(k and k.startswith("wiki-table-bar-") for k in table), sorted(k for k in table if k and "table" in k)

    # A plain Return in the body starts a new line instead of submitting.
    lines = capture("wiki-newline", scene="wiki-page", events=[
        tap(0.1, "wiki-title"), key(0.2, "Enter"), typing(0.3, "Zeile eins"), key(0.55, "Enter"), typing(0.6, "Zeile zwei"),
    ])
    assert body(lines).startswith("Zeile eins\nZeile zwei"), body(lines)[:80]

    # Link picker (`[[`) filters pages/tasks and inserts a rich link on Enter.
    picked_link = capture("wiki-link-picker", scene="wiki-page", events=[
        tap(0.1, "wiki-title"), key(0.2, "Enter"), typing(0.3, "[[On"), key(0.75, "Enter"),
    ])
    assert body(picked_link).startswith("Onboarding "), body(picked_link)[:60]

    # Pinning shows under Angeheftet; unpinning can be undone with Z.
    pinned = keys(capture("wiki-pinned", scene="wiki-page", events=[tap(0.15, "wiki-pin")]))
    assert "doc-pin-architektur" in pinned
    unpinned_undo = keys(capture("wiki-unpin-undo", scene="wiki-page", events=[
        tap(0.15, "wiki-pin"), tap(0.45, "wiki-pin"), key(0.85, "z"),
    ]))
    assert "doc-pin-architektur" in unpinned_undo

    # Backlinks ("Verlinkt von") show pages linking to the open page.
    backlinks = keys(capture("wiki-backlinks", scene="wiki-page", events=[tap(0.15, "doc-release-prozess")]))
    assert {"wiki-backlinks", "wiki-backlink-architektur"} <= backlinks.keys()

    # Move picker ("Verschieben …") lists destinations and moves cleanly.
    move_open = keys(capture("wiki-move-picker", scene="wiki-page", events=[
        tap(0.15, "wiki-more"), tap(0.4, "wiki-page-move"),
    ]))
    assert {"wiki-move-dialog", "wiki-move-opt-0"} <= move_open.keys()
    assert move_open["wiki-move-opt-0"]["rect"][3] >= 30

    # Ctrl+Shift+Up moves the open page above its sibling, with an undo toast.
    moved = capture("wiki-moved", scene="wiki-page", events=[
        tap(0.1, "doc-bereitschaft"), key(0.5, "Up", ctrl=True, shift=True),
    ])
    rows = keys(moved)
    assert rows["doc-bereitschaft"]["rect"][1] < rows["doc-architektur"]["rect"][1]
    assert "Verschoben" in texts(moved) and "activity-undo" in rows
    unmoved = keys(capture("wiki-unmoved", scene="wiki-page", events=[
        tap(0.1, "doc-bereitschaft"), key(0.5, "Up", ctrl=True, shift=True), tap(0.9, "activity-undo"),
    ]))
    assert unmoved["doc-bereitschaft"]["rect"][1] > unmoved["doc-architektur"]["rect"][1]

    wiki_drag_scene(capture, keys)

    # Archiving takes the subtree; Z brings it back.
    archived = capture("wiki-archived", scene="wiki-page", events=[
        tap(0.1, "doc-menu-farnquadrat-handbuch"), tap(0.4, "wiki-row-archive"),
    ])
    assert "„Farnquadrat-Handbuch“ und 2 Unterseiten archiviert" in texts(archived)
    assert "doc-architektur" not in keys(archived)
    restored = capture("wiki-restored", scene="wiki-page", events=[
        tap(0.1, "doc-menu-farnquadrat-handbuch"), tap(0.4, "wiki-row-archive"), key(0.8, "z"),
    ])
    assert "Rückgängig gemacht." in texts(restored) and "doc-architektur" in keys(restored)

    # The project picker moves the page to "Allgemein".
    general = keys(capture("wiki-general", scene="wiki-page", events=[
        tap(0.1, "doc-bereitschaft"), tap(0.5, "wiki-project"), tap(0.8, "wiki-project-none"),
    ]))
    assert general["doc-bereitschaft"]["rect"][1] < general["doc-farnquadrat-handbuch"]["rect"][1]

    # A version opens as a preview, restores, and the restore can be undone.
    previewed = keys(capture("wiki-previewed", scene="wiki-versions", events=[tap(0.2, "wiki-version-1")]))
    assert {"wiki-preview", "wiki-restore"} <= previewed.keys() and "wiki-versions-sheet" not in previewed
    reverted = capture("wiki-reverted", scene="wiki-versions", events=[
        tap(0.2, "wiki-version-1"), tap(0.5, "wiki-restore"), key(1.0, "z"),
    ])
    assert "Rückgängig gemacht." in texts(reverted)

    # The conflict banner takes the newer version.
    theirs = capture("wiki-theirs", scene="wiki-conflict", events=[tap(0.2, "wiki-take-theirs")])
    assert "wiki-conflict" not in keys(theirs) and "Jonas hat hier inzwischen" in body(theirs)

    # Search: instant title hit, "Im Text" hit with snippet, and empty answer.
    found = keys(capture("wiki-found", scene="wiki", events=[tap(0.1, "wiki-search"), typing(0.2, "Arch")]))
    assert "hit-architektur" in found
    in_text = capture("wiki-search-text", scene="wiki", events=[tap(0.1, "wiki-search"), typing(0.2, "Pultnummer")], at=1.2)
    assert "hit-architektur" in keys(in_text) and "Im Text" in texts(in_text)
    nothing = capture("wiki-nothing", scene="wiki", events=[tap(0.1, "wiki-search"), typing(0.2, "zzz")])
    assert "Nichts gefunden für „zzz“. Versuch ein anderes Wort." in texts(nothing)

    # Files: slash `/bild`, pasted PNG, and dropped image upload & insert native widgets.
    icon = str(ROOT / "assets/icon/icon-512.png")
    uploaded = keys(capture("wiki-uploaded", scene="wiki-page", events=[
        tap(0.1, "wiki-title"), key(0.2, "Enter"), key(0.3, "Enter"), key(0.35, "Up"),
        typing(0.4, "/bild"), key(0.7, "Enter"),
        {"t": 0.85, "type": "file-dialog", "paths": [icon, str(ROOT / "Cargo.toml")]},
    ], at=1.8))
    assert any(k and k.startswith("wiki-image-mock-file-") for k in uploaded)
    assert any(k and k.startswith("wiki-file-mock-file-") for k in uploaded)
    pasted = keys(capture("wiki-pasted", scene="wiki-page", events=[
        tap(0.1, "wiki-title"), key(0.2, "Enter"), {"t": 0.4, "type": "paste", "png": icon},
    ]))
    assert any(k and k.startswith("wiki-image-mock-file-") for k in pasted)
    dropped = keys(capture("wiki-dropped", scene="wiki-page", events=[
        {"t": 0.2, "drop_files": {"paths": [icon], "key": "wiki-editor", "hover": 0.2}},
    ]))
    assert any(k and k.startswith("wiki-image-mock-file-") for k in dropped)
    with tempfile.TemporaryDirectory(dir=out) as files:
        subtitle = Path(files).resolve() / "Team_Runde.srt"
        subtitle.write_text("1\n00:00:01,000 --> 00:00:02,000\nDer Rollout beginnt.\n")
        captured = capture("wiki-drop-refused", scene="wiki", events=[
            {"t": 0.2, "drop_files": {"paths": [str(subtitle)], "key": "wiki-home", "hover": 0.2}},
        ])
        assert "transcript-dialog" not in keys(captured)
        assert any((text or "").startswith("Hier lassen sich keine Dateien ablegen:") for text in texts(captured))

    # Narrow (900x700): the tree is a drawer, and Wiki Home stays full-height (never collapsed).
    narrow = keys(capture("wiki-narrow", scene="wiki-page", size="900x700"))
    assert "wiki-drawer" in narrow and "wiki-aside" not in narrow
    narrow_home = keys(capture("wiki-narrow-home", scene="wiki", size="900x700"))
    assert "wiki-recent-onboarding" in narrow_home and narrow_home["wiki-recent-onboarding"]["rect"][3] >= 70

    with tempfile.TemporaryDirectory(dir=out) as config:
        setup = keys(capture("setup-email", scene="setup", events=[
            tap(0.1, "login-email"), typing(0.25, "toni@example.test"),
        ], extra_env={"XDG_CONFIG_HOME": config, "ZACK_URL": "http://127.0.0.1:1"}))
        assert "login-email" in setup and "server-url" not in setup
        assert not (Path(config) / "zack/desktop-session.json").exists()

    agent_created = capture("agent-created", scene="agents", events=[
        key(0.1, "n"), typing(0.3, "QA Agent"), key(0.62, "Enter"),
    ])
    assert "qa-agent" in texts(agent_created)

    # The connect panel puts the agent's token controls below the usual viewport.
    agent_secret = capture("agent-secret", scene="agents", size="1280x1200", events=[
        tap(0.1, "new-token-claude-toni"), typing(0.4, "Laptop"),
        key(0.75, "Enter"),
    ])
    assert "token-created" in keys(agent_secret)
    assert "DEMO · Kein Zugangsschlüssel" not in texts(agent_secret)
    assert "token-reveal" in keys(agent_secret)
    agent_revoked = capture("agent-revoked", scene="agents", size="1280x1200", events=[
        tap(0.1, "new-token-claude-toni"), typing(0.4, "Laptop"),
        key(0.75, "Enter"), key(0.85, "Escape"),
        tap(1.0, "revoke-demo-token-61"), tap(1.25, "revoke-demo-token-61"),
    ])
    assert "„Laptop“ widerrufen." in texts(agent_revoked)
    assert not any(n.get("key") == "revoke-demo-token-61" and not n.get("exiting") for n in agent_revoked)

    history_diff = capture("history-change", scene="verlauf", events=[
        tap(0.2, "history-diff-h-2"),
    ])
    assert {"Vorher · In Arbeit", "Nachher · Erledigt"} <= texts(history_diff)
    history_reverted = capture("history-reverted", scene="verlauf", events=[
        tap(0.2, "history-revert-h-2"), tap(0.85, "history-revert-confirm"),
    ])
    assert "Rückgängig gemacht." in texts(history_reverted)
    assert "event-revert-h-2" in keys(history_reverted)

    for name, scene, actions, surface in [
        ("update-surface", "update-ready", [], "desktop-update"),
        ("project-create-surface", "projects", [tap(0.1, "new-project")], "project-create-form"),
        ("project-edit-surface", "projects", [tap(0.1, "project-menu-farnquadrat"),
                                              tap(0.3, "project-edit")], "project-details-dialog"),
    ]:
        card = keys(capture(name, scene=scene, events=actions, at=0.8, settle=False))[surface]
        assert card["fill"].endswith("ff") and card["opacity"] == card["layerOpacity"] == 1, (name, card)

    project_created = capture("project-created", scene="projects", events=[
        tap(0.1, "new-project"), typing(0.35, "Projekt Probe"), key(0.7, "Enter"),
    ])
    assert "project-open-projekt-probe" in keys(project_created)

    def context(time, target):
        return {"t": time, "type": "secondary-click", "key": target}

    # 1-step subpage creation from tree + and narrow page menu opens the new page with title focused.
    sub_created = keys(capture("wiki-subpage-created", scene="wiki-page", events=[
        tap(0.15, "doc-add-farnquadrat-handbuch"), typing(0.45, "Betriebsplan"), key(0.85, "s", ctrl=True),
    ]))
    assert "doc-betriebsplan" in sub_created and sub_created["wiki-title"]["text"] == "Betriebsplan"

    narrow_drawer = keys(capture("wiki-narrow-drawer", scene="wiki-page", size="900x700", events=[
        tap(0.2, "wiki-drawer"),
    ]))
    assert "wiki-drawer-sheet" in narrow_drawer and "doc-architektur" in narrow_drawer

    ancestor_archived = keys(capture("wiki-context-archive-ancestor", scene="wiki-page", events=[
        context(0.2, "wiki-crumb-farnquadrat-handbuch"), key(0.45, "End"), key(0.65, "Enter"),
    ]))
    assert "doc-farnquadrat-handbuch" not in ancestor_archived
    assert "doc-architektur" not in ancestor_archived

    # "Archiv (n)" at the end of the tree lists the archived page with its subpage; Wiederherstellen
    # brings both back (as on the web).
    archive_list = capture("wiki-archive-list", scene="wiki-page", events=[
        context(0.2, "wiki-crumb-farnquadrat-handbuch"), key(0.45, "End"), key(0.65, "Enter"),
        tap(1.1, "wiki-archive"),
    ], at=1.6)
    listed = keys(archive_list)
    assert {"wiki-archive-sheet", "wiki-archived-farnquadrat-handbuch", "wiki-archive-restore-farnquadrat-handbuch"} <= listed.keys()
    assert any("mit 1 Unterseite" in t or "Unterseiten" in t for t in texts(archive_list) if t)
    restored = keys(capture("wiki-archive-restored", scene="wiki-page", events=[
        context(0.2, "wiki-crumb-farnquadrat-handbuch"), key(0.45, "End"), key(0.65, "Enter"),
        tap(1.1, "wiki-archive"), tap(1.5, "wiki-archive-restore-farnquadrat-handbuch"),
    ], at=2.0))
    assert "doc-farnquadrat-handbuch" in restored and "wiki-archive-sheet" not in restored

    menus = [
        ("task", "today", "task-48"),
        ("project", "projects", "project-open-farnquadrat"),
        ("project-rail", "today", "project-farnquadrat"),
        ("project-header", "project", "project-header-edit"),
        ("wiki", "wiki", "doc-onboarding"),
        ("wiki-collection", "wiki", "wiki-section-farnquadrat"),
        ("person", "team", "person-toni"),
        ("agent", "agents", "agent-claude-toni"),
        ("token", "agents", "token-row-demo-token"),
        ("inbox", "inbox", "card-inbox-37"),
        ("timeline", "timeline", "timeline-entry-demo-timeline-0"),
        ("history", "verlauf", "history-row-h-2"),
    ]
    for name, scene, target in menus:
        # Agents is long: its tokens sit below a default window's fold. The rail's projects
        # sit below its areas, so that menu needs a taller window too.
        size = {"agents": "1280x2600"}.get(scene) or ("1180x860" if name == "project-rail" else None)
        menu = capture(f"context-{name}", scene=scene, events=[context(0.3, target)], size=size)
        assert {"context-menu", "context-0"} <= keys(menu).keys(), name
        assert {"Link kopieren", "ID kopieren", "Im Browser öffnen"} <= texts(menu), name

    keyboard_menu = capture("context-keyboard", scene="projects", events=[
        tap(0.1, "new-project"), typing(0.35, "Projekt Probe"), key(0.7, "Enter"),
        key(1.0, "F10", shift=True),
    ])
    assert "context-menu" in keys(keyboard_menu)
    task_menu = capture("context-task-selection", scene="today", events=[
        key(0.1, "Down"), key(0.4, "F10", shift=True), tap(0.7, "context-0"),
    ])
    assert any(node.get("text") == "Z-51" and "/task-panel/" in node.get("path", "")
               for node in task_menu), "Shift+F10 must open the selected task's menu"

    project_menu_escape = capture("context-project-escape", scene="projects", events=[
        context(0.3, "project-open-farnquadrat"), key(0.8, "Escape"),
    ])
    assert "context-menu" not in keys(project_menu_escape)

    archived = capture("project-archived", scene="projects", events=[
        tap(0.1, "project-menu-farnquadrat"), tap(0.32, "project-archive-farnquadrat"),
        tap(0.55, "project-confirm"), tap(0.8, "project-archive-view"),
    ])
    assert "restore-project-farnquadrat" in keys(archived)
    restored = capture("project-restored", scene="projects", at=2.0, events=[
        tap(0.1, "project-menu-farnquadrat"), tap(0.32, "project-archive-farnquadrat"),
        tap(0.55, "project-confirm"), tap(0.8, "project-archive-view"),
        tap(1.05, "restore-project-farnquadrat"), tap(1.4, "project-archive-back"),
    ])
    assert "project-open-farnquadrat" in keys(restored)
    assert "project-action-dialog" not in keys(restored), "restoring needs no confirmation, as on the web"

    sales_draft = capture("project-sales-draft", scene="project", events=[
        tap(0.1, "project-add-sales"), typing(0.4, "Pilotnotiz"),
        key(0.75, "1", ctrl=True), key(1.0, "n", ctrl=True),
    ])
    assert "Sales" in keys(sales_draft)["compose-side"]["label"]

    # What sits above a project's tabs (its Asse, the idea it came from) pushes the new entry's
    # form down, so the window is taller.
    timeline_added = capture("timeline-added", scene="timeline", size="1180x1000", events=[
        tap(0.15, "timeline-new"), typing(0.4, "Pilotnotiz"),
        tap(0.7, "timeline-level-3"), tap(1.0, "timeline-add"),
    ])
    assert "Pilotnotiz" in texts(timeline_added)

    profile_rejected = capture("profile-rejected", scene="settings", events=[
        tap(0.2, "settings-handle"), key(0.35, "End"),
        key(0.42, "Backspace"), key(0.49, "Backspace"), key(0.56, "Backspace"),
        key(0.63, "Backspace"), key(0.70, "Backspace"),
        typing(0.78, "mara"), tap(1.05, "settings-save"),
    ])
    errors = [node for node in profile_rejected if node.get("text") == "Dieses Kürzel ist bereits vergeben."]
    assert len(errors) == 1 and "/settings-content/" in errors[0]["path"]

    graph_selected = capture("graph-selected", scene="graph", events=[
        tap(0.1, "graph-select-42"),
    ])
    assert {"graph-new-link", "graph-unlink-42-49-blocks"} <= keys(graph_selected).keys()

    graph_undone = capture("graph-undone", scene="table", events=[
        tap(0.1, "view-graph"), tap(0.4, "graph-select-42"),
        tap(0.7, "graph-unlink-42-49-blocks"), key(1.05, "z"),
    ])
    assert "Rückgängig gemacht." in texts(graph_undone)
    assert {"activity-toast", "graph-unlink-42-49-blocks"} <= keys(graph_undone).keys()

    agent_command = capture("agent-command", events=[
        key(0.15, "k", ctrl=True), typing(0.4, "Neuer Agent"), key(0.75, "Enter"),
    ])
    assert {"agents", "agent-name"} <= keys(agent_command).keys()
    project_command = capture("project-command", events=[
        key(0.15, "g"), key(0.3, "p"), key(0.5, "n", shift=True),
    ])
    assert {"projects", "project-name"} <= keys(project_command).keys()

    # Asse navigation (G S), creation, win capture via palette, the view switch, routines and deep links.
    asse_gs = capture("asse-gs", events=[key(0.15, "g"), key(0.3, "s")])
    assert "asse-overview" in keys(asse_gs)

    asse_created = capture("asse-created", scene="asse-produkte", events=[
        tap(0.1, "asse-create-open"), typing(0.3, "Postfach-Router"), key(0.7, "Enter"),
    ])
    assert "asse-detail-sheet" in keys(asse_created)
    assert "Postfach-Router" in texts(asse_created)

    asse_win_palette = capture("asse-win-palette", events=[
        key(0.1, "k", ctrl=True), typing(0.3, "Erfolg festhalten"), key(0.75, "Enter"),
        typing(0.95, "Erster Kunde hat verlängert."), key(1.5, "Enter"),
    ], at=2.0)
    assert "asse-win-dialog" not in keys(asse_win_palette)
    assert "Erfolg festgehalten." in texts(asse_win_palette)

    # "Mehr Ansichten" unfolds Produkte and Hebel; the open one names the lit segment
    asse_more = capture("asse-more", scene="asse", events=[tap(0.15, "asse-tab-more"), tap(0.5, "asse-tab-hebel")], at=1.0)
    assert {"asse-view-matrix", "asse-tab-more"} <= keys(asse_more).keys() and "asse-tab-hebel" not in keys(asse_more)
    assert "Hebel" in texts(asse_more)

    # Heute's "Routinen" link swaps the day's tasks for the routines
    heute_routines = capture("heute-routinen-link", events=[key(0.1, "g"), key(0.2, "h"), tap(0.5, "heute-routinen")], at=1.0)
    assert "asse-routinen-page" in keys(heute_routines)

    asse_routine_hist = capture("asse-routine-runs", scene="heute-routinen", events=[
        tap(0.15, "asse-routine-toggle-r-1"),
        tap(0.5, "asse-routine-runs-r-1"),
    ])
    assert "Pausiert" in texts(asse_routine_hist)
    assert "Übersprungen · Aufgabe noch offen" in texts(asse_routine_hist)

    # An old map link lands on the overview, as on the web
    asse_link = capture("asse-deeplink", events=[
        {"t": 0.15, "open_url": "zack://asse/karte"},
    ], at=0.8)
    assert "asse-overview" in keys(asse_link)

    asse_narrow = capture("asse-narrow-900", scene="asse", size="900x760")
    assert "asse-overview" in keys(asse_narrow)


    # Zeit (time tracking) scenes, layouts, role checks, narrow window & interactive timer flows
    zeit_scenes = (
        "zeit-day", "zeit-week", "zeit-calendar", "zeit-report",
        "zeit-team", "zeit-billing", "zeit-settings", "zeit-timer",
        "zeit-empty", "zeit-error", "zeit-member", "zeit-inbox", "zeit-off",
    )
    for zs in zeit_scenes:
        ztree = capture(zs, scene=zs)
        if zs == "zeit-day":
            assert {"zeit-page", "zeit-tabs", "zeit-die-zeile", "zeit-week-strip", "zeit-hand-in"} <= keys(ztree).keys()
            assert {"Meine Zeit", "Team", "Abrechnung", "Auswertung", "Woche einreichen"} <= texts(ztree)
        if zs == "zeit-week":
            assert {"zeit-page", "zeit-layout-raster", "week-grid"} <= keys(ztree).keys()
        if zs == "zeit-calendar":
            assert {"zeit-page", "zeit-layout-kalender", "calendar-scroll"} <= keys(ztree).keys()
        if zs == "zeit-report":
            assert {"zeit-page", "report-table"} <= keys(ztree).keys()
        if zs == "zeit-team":
            assert {"zeit-page", "team-freigaben", "approval-card-tw-jonas-prev", "approval-card-approve"} <= keys(ztree).keys()
        if zs == "zeit-billing":
            assert {"zeit-page", "billing-hero", "billing-invoices"} <= keys(ztree).keys()
            assert "Offen zur Abrechnung" in texts(ztree)
        if zs == "zeit-settings":
            assert {"time-settings-modal"} <= keys(ztree).keys()
        if zs == "zeit-timer":
            assert {"shell-timer-running", "zeit-running-card"} <= keys(ztree).keys()
        if zs == "zeit-empty":
            assert "Nichts erfasst." in texts(ztree)
        if zs == "zeit-error":
            assert "Zack ist gerade nicht erreichbar." in texts(ztree)
        if zs == "zeit-member":
            assert {"Meine Zeit", "Auswertung"} <= texts(ztree)
            # The sidebar has its own Team entry; only the Zeit tabs must hide Team and Abrechnung.
            assert not {"zeit-tab-team", "zeit-tab-abrechnung"} & keys(ztree).keys()
        if zs == "zeit-inbox":
            assert {"inbox-time", "inbox-time-inbox-tw-jonas", "inbox-week-approve", "inbox-time-noted",
                    "inbox-runaway-keep-inbox-runaway", "inbox-time-read-inbox-budget"} <= keys(ztree).keys()
            assert {"Woche freigeben", "Stunden stimmen?", "Notiert"} <= texts(ztree)
        if zs == "zeit-off":
            # The area is off: no rail entry, no timer, no time commands.
            assert not {"nav-zeit", "rail-timer", "shell-timer-start", "shell-timer-running"} & keys(ztree).keys()

    # Interactive Zeit flows: g z navigation, Die Zeile starts timer, Shift+T stops timer
    zeit_nav = capture("zeit-nav-gz", events=[key(0.1, "g"), key(0.25, "z")])
    assert "zeit-page" in keys(zeit_nav) and "zeit-die-zeile" in keys(zeit_nav)

    zeit_line_start = capture("zeit-line-started", scene="zeit-day", events=[
        tap(0.1, "zeit-line"), typing(0.25, "Angebot Flockentakt"), key(0.85, "Enter"),
    ], at=1.6)
    assert {"shell-timer-running", "zeit-running-card"} <= keys(zeit_line_start).keys()

    zeit_stopped = capture("zeit-timer-stopped", scene="zeit-timer", events=[
        key(0.15, "t", shift=True),
    ], at=1.2)
    assert "shell-timer-start" in keys(zeit_stopped) and "zeit-running-card" not in keys(zeit_stopped)

    # Narrow ~900px window check on Zeit
    zeit_narrow = capture("zeit-narrow", scene="zeit-day", size="900x760")
    assert {"zeit-page", "zeit-die-zeile", "zeit-week-strip"} <= keys(zeit_narrow).keys()

    # The line while typing: what Enter does, and rows that match by plain words; ↓ picks a row
    zeit_typing = capture("zeit-line-typing", scene="zeit-day", events=[
        tap(0.1, "zeit-line"), typing(0.25, "Flockentakt"),
    ], at=1.4)
    assert {"zeit-line-preview", "zeit-line-matches", "zeit-match-0"} <= keys(zeit_typing).keys()
    zeit_row = capture("zeit-line-row", scene="zeit-day", events=[
        tap(0.1, "zeit-line"), typing(0.25, "Flockentakt"), key(1.0, "Down"), key(1.2, "Enter"),
    ], at=1.8)
    assert {"shell-timer-running", "zeit-running-card"} <= keys(zeit_row).keys()

    # Shift+T is the same line, with capsules before typing and the preview while typing
    quick = capture("zeit-quick-line", scene="zeit-day", events=[
        key(0.1, "t", shift=True), typing(0.4, "2h gestern Angebot"),
    ], at=1.4)
    assert {"quick-start", "quick-line-preview"} <= keys(quick).keys()

    # No weekly target by default: plain sums, no Saldo
    assert not any((t or "").startswith("Saldo") for t in texts(capture("zeit-plain-week", scene="zeit-day")))

    # Abrechnung: a client opens its invoice as the server drafts it, with the agent handoff
    billing_open = capture("zeit-billing-invoice", scene="zeit-billing", events=[
        tap(0.2, "billing-client-client-flimmerhut"),
    ], at=1.2)
    assert {"billing-draft-client-flimmerhut", "billing-send-agent"} <= keys(billing_open).keys()

    # The wiki as memory: a person edits the Stand, takes an agent's suggestion, writes a Verlauf
    # entry, confirms a due playbook, publishes an agent's draft, wakes a sleeping project, and in
    # the import review takes one fact and reverts the whole batch.
    tall = "1280x1700"
    memory_page = capture("wiki-memory-tall", scene="wiki-memory", size=tall)
    apply = next(k for k in keys(memory_page) if k and k.startswith("wiki-suggestion-apply-"))
    initial_stand = keys(memory_page)["wiki-stand-text"]["text"]
    suggestion = keys(memory_page)[apply.replace("suggestion-apply-", "suggestion-stand-")]["text"]
    stand = capture("wiki-memory-stand", scene="wiki-memory", size=tall, events=[
        tap(0.1, "wiki-stand-edit"), typing(0.4, " Neu aus der Probe."), tap(1.0, "wiki-stand-save"),
    ], at=1.5)
    assert keys(stand)["wiki-stand-text"]["text"] == initial_stand + " Neu aus der Probe."
    assert "wiki-stand-input" not in keys(stand)
    taken = capture("wiki-memory-suggestion", scene="wiki-memory", size=tall, events=[tap(0.2, apply)], at=1.0)
    assert apply not in keys(taken)
    assert keys(taken)["wiki-stand-text"]["text"] == suggestion
    entry = capture("wiki-memory-entry", scene="wiki-memory", size=tall, events=[
        tap(0.1, "wiki-verlauf-add"), tap(0.3, "wiki-entry-kind-1"), tap(0.4, "wiki-entry-source"),
        typing(0.5, "Probe 09.12."), tap(0.9, "wiki-entry-text"), typing(1.0, "Die Probe hat einen Eintrag geschrieben."),
        tap(1.7, "wiki-entry-save"),
    ], at=2.2)
    assert "Die Probe hat einen Eintrag geschrieben." in texts(entry) and "Verlauf (4)" in texts(entry)
    assert "wiki-entry-form" not in keys(entry)
    confirmed = capture("wiki-playbook-confirmed", scene="wiki-playbook", size=tall, events=[tap(0.2, "wiki-verify")], at=1.0)
    assert "wiki-due" not in keys(confirmed) and "wiki-verified" in keys(confirmed)
    published = capture("wiki-draft-published", scene="wiki-agent-draft", events=[tap(0.2, "wiki-approve")], at=1.0)
    assert "wiki-agent-draft" not in keys(published)
    woken = capture("wiki-archive-woken", scene="wiki-archive-view", events=[tap(0.2, "wiki-wake-messestand")], at=1.0)
    assert "wiki-dormant-messestand" not in keys(woken) and "Keine ruhenden Projekte." in texts(woken)
    review = capture("wiki-import-tall", scene="wiki-import-view", size=tall)
    accept = next(k for k in keys(review) if k and k.startswith("wiki-import-accept-") and "-all-" not in k)
    accepted = capture("wiki-import-accepted", scene="wiki-import-view", size=tall, events=[tap(0.2, accept)], at=1.0)
    assert accept not in keys(accepted) and "Übernommen" in texts(accepted)
    reverted = capture("wiki-import-reverted", scene="wiki-import-view", events=[tap(0.2, "wiki-import-revert")], at=1.0)
    assert "wiki-import-empty" in keys(reverted) and "wiki-view-import" not in keys(reverted)

    # Pick a recent task: the first Zuletzt capsule starts its timer
    zeit_recent = capture("zeit-recent-pick", scene="zeit-day", events=[tap(0.2, "zeit-cap-0")], at=1.4)
    assert {"shell-timer-running", "zeit-running-card"} <= keys(zeit_recent).keys()

    # Correct an entry from the keyboard: j focuses the first row, Enter opens it in place
    zeit_edit = capture("zeit-entry-edit", scene="zeit-day", events=[key(0.2, "j"), key(0.4, "Enter")], at=1.2)
    assert {"entry-form-desc", "entry-form-submit"} <= keys(zeit_edit).keys()
    zeit_fixed = capture("zeit-entry-fixed", scene="zeit-day", events=[
        key(0.2, "j"), key(0.4, "Enter"), key(1.0, "End"),
        typing(1.15, " und Zugang geprüft"), key(1.6, "Enter"),
    ], at=2.2)
    assert any("und Zugang geprüft" in (t or "") for t in texts(zeit_fixed)) and "entry-form-submit" not in keys(zeit_fixed)

    # Submit a week: the last open week with time offers itself, one click hands it in
    zeit_submit = capture("zeit-week-submit", scene="zeit-day", events=[tap(0.4, "zeit-submit-week")], at=1.4)
    assert "zeit-hand-in" not in keys(zeit_submit) and any((t or "").endswith(" eingereicht") for t in texts(zeit_submit))

    # The time area off also hides its help rows and palette commands
    off_help = capture("zeit-off-help", scene="zeit-off", events=[key(0.2, "?", shift=True)], at=1.0)
    assert "key-time.toggle" not in keys(off_help) and "Timer starten oder stoppen" not in texts(off_help)
    off_palette = capture("zeit-off-palette", scene="zeit-off", events=[key(0.15, "k", ctrl=True), typing(0.4, "Timer")], at=1.0)
    assert not {"Timer starten", "Zeit nachtragen"} & texts(off_palette)

    # Agents: the large panel stays above the list at every agent count.
    tall = "1280x2600"
    for count in (0, 1, 4):
        panel = capture(f"agents-connect-{count}", scene="agents", size=tall,
                        extra_env={"ZACK_MOCK_AGENT_CONNECTIONS": str(count)})
        nodes = keys(panel)
        assert "connect-hero" in nodes and "Einen Agent verbinden" in texts(panel)
        assert sum(bool(key and key.startswith("connection-connection-")) for key in nodes) == count
        if count:
            assert "Wecker aktiv" in texts(panel)
            assert not {"hooks-connection-1-codex", "hooks-connection-1-claude-code"} & nodes.keys()
        if count > 1:
            assert "hooks-connection-2-codex" in nodes
    # Approve a code an agent showed: who, what, how long
    consent = capture("agents-consent", scene="agents", events=[
        tap(0.2, "enter-code"), typing(0.4, "abcd-efgh"), key(0.8, "Enter"),
    ], at=1.4, size=tall)
    assert {"consent-approve", "consent-decline", "consent-access-work", "consent-days-90", "consent-name"} <= keys(consent).keys()  # gitleaks:allow (fake test value)
    approved = capture("agents-approved", scene="agents", events=[
        tap(0.2, "enter-code"), typing(0.4, "abcd-efgh"), key(0.8, "Enter"), tap(1.3, "consent-approve"),
    ], at=1.9, size=tall)
    assert "Verbunden" in texts(approved)
    replacement_consent("de", "Diese Freigabe ersetzt die bestehende Verbindung, sobald der Agent sich verbindet.")
    # A browser authorization's link: shown, and confirmed in the browser, never approved here
    browser = capture("agents-consent-browser", scene="agents", events=[
        tap(0.2, "enter-code"), typing(0.4, "https://zack.example.test/verbinden?client_id=c&exp=9&sig=s"),
        key(1.0, "Enter"),
    ], at=1.6, size=tall)
    assert "consent-browser" in keys(browser) and "consent-approve" not in keys(browser)
    assert "Im Browser bestätigen" in texts(browser)
    # A connection's access, capabilities and work from others
    changed = capture("agents-connection-edit", scene="agents", events=[
        tap(0.2, "access-connection-1-read"), tap(0.6, "capabilities-connection-1"),
    ], at=1.2, size=tall)
    assert {"capability-text", "capabilities-save"} <= keys(changed).keys()
    # Machines, the default for agent tasks, delivery, background AI
    runner = capture("agents-runner", scene="agents", events=[
        tap(0.2, "runner-default"), tap(0.5, "delivery-claude-toni"), tap(0.8, "delivery-claude-toni-slack"),
    ], at=1.3, size=tall)
    assert {"worker-worker-1", "worker-pause-worker-1", "worker-stop-worker-1", "default-scope-personal",
            "default-scope-workspace", "default-agent-claude-toni", "default-harness", "delivery-destination",
            "delivery-slack-user", "background-ai", "ai-budget", "ai-tier-smart"} <= keys(runner).keys()
    paused = capture("agents-runner-paused", scene="agents", events=[tap(0.2, "worker-pause-worker-1")], at=1.0, size=tall)
    assert "Fortsetzen" in texts(paused)
    # Team: the owner's invitations
    team = capture("team-invites", scene="team-invites", events=[
        tap(0.3, "invite-open"), typing(0.5, "neu-zwei@example.test"),
    ], at=1.2, size=tall)
    assert {"invitations", "invitation-invitation-1", "invite-resend-invitation-1",
            "invite-withdraw-invitation-1", "invite-email", "invite-language-en", "invite-send"} <= keys(team).keys()
    sent = capture("team-invite-sent", scene="team-invites", events=[
        tap(0.3, "invite-open"), typing(0.5, "neu-zwei@example.test"), tap(1.0, "invite-send"),
    ], at=1.6, size=tall)
    assert "neu-zwei@example.test" in texts(sent) and "invite-form" not in keys(sent)
    # Task panel: an uncertain run, the dispatch and the retained output
    runner_task = capture("detail-runner", scene="detail-runner", events=[
        tap(0.4, "dispatch-pick"), tap(0.6, "run-output-mock-run-51"),
    ], at=1.4, size=tall)
    assert {"uncertain-run", "run-acknowledge", "dispatch-agent", "dispatch-worker-1-claude"} <= keys(runner_task).keys()
    assert any("Compiling zack-desktop" in (t or "") for t in texts(runner_task))
    waiting = capture("detail-waiting", scene="detail-waiting", size=tall)
    assert {"run-answer-mock-run-47", "run-resume-mock-run-47"} <= keys(waiting).keys()

    # Ideen: G D, the pipeline behind "Mehr Ansichten", I to capture, a deep link, the pipeline's
    # keys and undo, the folded sections, the inbox card and a narrow window.
    ideas_gd = capture("ideas-gd", scene="ideas-start", events=[
        key(0.15, "g"), key(0.3, "d"), tap(0.6, "idea-tab-more"), tap(0.9, "idea-tab-pipeline"),
    ])
    assert "pipeline-col-funke" in keys(ideas_gd)

    ideas_off = capture("ideas-off", scene="ideas-off", events=[key(0.15, "g"), key(0.3, "d"), key(0.5, "i")])
    assert "nav-ideen" not in keys(ideas_off) and "quick-idea-dialog" not in keys(ideas_off)
    ideas_off_help = capture("ideas-off-help", scene="ideas-off", size="1280x2000",
                             events=[key(0.15, "?", shift=True)])
    assert "Idee festhalten" not in texts(ideas_off_help)
    ideas_on_help = capture("ideas-on-help", scene="ideas-start", size="1280x2000", events=[key(0.15, "?", shift=True)])
    assert "Idee festhalten" in texts(ideas_on_help)

    ideas_folds = capture("ideas-detail-unfolded", scene="ideas-detail", events=[
        tap(0.2, "idea-decide-more"), tap(0.5, "idea-fold-ratings"),
    ])
    assert {"idea-decide-parken", "idea-decide-verwerfen", "Wert"} <= keys(ideas_folds).keys() | texts(ideas_folds)

    playbook_more = capture("ideas-playbook-actions", scene="ideas-playbooks", events=[
        tap(0.2, "pb-actions-grundausstattung"), tap(0.5, "pb-steps-grundausstattung"),
    ])
    assert {"pb-copy-grundausstattung", "pb-edit-grundausstattung"} <= keys(playbook_more).keys()
    playbook_footer("de", "Speichern", "Abbrechen")
    experiment_footer("de", "Abbrechen", "Als Entwurf speichern", "Experiment starten")

    ideas_quick = capture("ideas-quick-create", scene="ideas-start", events=[
        key(0.15, "i"), typing(0.35, "Neue Idee für Webgruppen"), tap(0.85, "quick-idea-submit"),
    ])
    assert "idea-back-btn" in keys(ideas_quick)
    assert any("Neue Idee für Webgruppen" in (t or "") for t in texts(ideas_quick))

    ideas_link = keys(capture("ideas-deeplink", scene="ideas-start", events=[
        {"t": 0.2, "open_url": "zack://ideen/I-1"},
    ], at=1.2))
    assert {"idea-detail-1", "idea-back-btn"} <= ideas_link.keys()

    ideas_pipe_shift = capture("ideas-pipeline-shift", scene="ideas-pipeline", events=[
        key(0.15, "Down"), key(0.35, "Right", shift=True),
    ])
    assert "activity-toast" in keys(ideas_pipe_shift)

    ideas_pipe_undo = capture("ideas-pipeline-undo", scene="ideas-pipeline", events=[
        key(0.15, "Down"), key(0.35, "Right", shift=True), key(0.75, "z"),
    ])
    assert "Rückgängig gemacht." in texts(ideas_pipe_undo)

    ideas_palette = capture("ideas-palette", scene="ideas-start", events=[
        key(0.15, "k", ctrl=True), typing(0.4, "Idee festhalten"), key(0.8, "Enter"),
    ])
    assert "quick-idea-dialog" in keys(ideas_palette)

    # 1 takes the card's first option ("Auswerten"), O opens what the card is about.
    ideas_inbox_open = keys(capture("ideas-inbox-open", scene="ideas-inbox", events=[
        key(0.2, "1"),
    ]))
    assert "idea-detail-1" in ideas_inbox_open
    ideas_inbox_o = keys(capture("ideas-inbox-o", scene="ideas-inbox", events=[key(0.2, "o")]))
    assert "idea-detail-1" in ideas_inbox_o

    proto_started = capture("ideas-prototype-started", scene="ideas-prototype-start", events=[
        tap(0.3, "start-draft-confirm"),
    ])
    assert "start-draft-dialog" not in keys(proto_started)
    assert "Experiment gestartet" in texts(proto_started)

    for narrow_scene in ("ideas", "ideas-pipeline", "ideas-matrix", "ideas-detail"):
        narrow_tree = capture(f"{narrow_scene}-narrow", scene=narrow_scene, size="900x700")
        assert len(narrow_tree) > 0

    for scene in registered_scenes("de"):
        if scene not in static_german:
            assert capture(f"{scene}-de", scene=scene), scene
    print(f"{len(static_german)} German scenes captured and all scripted smoke assertions passed. {out}")
    english_scenes()


if __name__ == "__main__":
    main()
