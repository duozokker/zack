#!/usr/bin/env python3
"""An installed Zack updates itself from a signed feed, and refuses a feed somebody else signed. A copy
with a file in it that Zack did not bring stays as it is and offers the download instead, and so does one
with something foreign where the updater would clean up. On Linux such files, and a link somebody made
to Zack, also survive a second install and the uninstall.

  scripts/desktop/prove-update.py keys <dir>              two throwaway keys; prints the public one
  scripts/desktop/prove-update.py run <dir> <old> <new>   packages: .tar.zst on Linux, .zip on macOS

Build both packages from development builds with ZACK_UPDATE_PUBLIC_KEY=<the printed key> and
ZACK_UPDATE_FEED=http://127.0.0.1:47811/latest.json. Release builds refuse a feed without TLS.
Needs `rune-update-sign` on PATH, and a display.
"""
import functools
import http.server
import os
import pathlib
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

import update_clock

PORT = 47811
MAC = sys.platform == "darwin"
ARCH = {"arm64": "aarch64", "aarch64": "aarch64"}.get(platform.machine(), "x86_64")
KEY = f"darwin-{ARCH}" if MAC else f"linux-{ARCH}-zst"


def sh(*cmd, **kw):
    return subprocess.run([str(c) for c in cmd], check=True, text=True, capture_output=True, **kw).stdout


def keys(at):
    at.mkdir(parents=True, exist_ok=True)
    made = {n: sh("rune-update-sign", "keygen", "--out", at / n) for n in ("ours", "theirs")}
    print(re.search(r"[A-Za-z0-9+/]{43}=", made["ours"]).group())


def version(binary, env):
    return sh(binary, "--version", env=env).split()[1]


def install(package, home, env):
    """Puts the package where a person would have it, and returns the program."""
    if MAC:
        sh("ditto", "-x", "-k", package, home / "Applications")
        return home / "Applications/Zack.app/Contents/MacOS/zack-app"
    unpacked = home / "download"
    unpacked.mkdir()
    sh("tar", "-C", unpacked, "--zstd", "-xf", package)
    print(sh(unpacked / "bin/zack-app", "--install-linux", env=env).strip())
    return home / ".local/lib/zack-app/app/bin/zack-app"


def write(files):
    for path, text in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    return files


def updates(home):
    data = home / ("Library/Application Support" if MAC else ".local/share") / "zack-app"
    return data / "updates" / KEY


def around(program, home):
    """What a person has near Zack. It is none of Zack's business and no reason not to update. Neither is
    a download that was cut off, nor words in a file that is only there to be locked."""
    root = program.parents[2] if MAC else program.parents[1]
    files = write({root.parent / "notes.txt": "mine", root.parent / "tools/run.sh": "mine too",
                   updates(home) / "store.lock": "mine", updates(home) / "work-1.lock": "mine",
                   updates(home) / "work-1/stage-99999999-1/half": "half"})
    if not MAC:
        icon = root.parents[2] / "share/icons/hicolor/64x64/apps/zack-app.png"
        assert icon.exists(), icon
        files |= write({icon: "my own icon"})
    return files


def inside(program):
    """Files in Zack's own folder that Zack did not bring. The first one, by name, comes first."""
    if MAC:
        return write({program.parents[1] / "Resources/a note.txt": "mine"})
    root = program.parents[1]
    return write({root / "a note.txt": "mine", root / "bin/my tools/run.sh": "mine too"})


def beside(program):
    """A folder that has a name the updater clears away as soon as it starts."""
    root = program.parents[2] if MAC else program.parents[1]
    at = root.parent / f".zack.updates-{os.getuid()}"
    return write({at / "stage-notes/mine.txt": "mine", at / "ready-photos/mine.txt": "mine"})


def lost(files):
    return [str(p) for p, text in files.items() if not p.exists() or p.read_text() != text]


def running(binary):
    lines = sh("ps", "-axww", "-o", "pid=,args=").splitlines()
    return [int(line.split()[0]) for line in lines if str(binary) in line and "--mock" in line]


def attempt(at, old, new, signer, wait, foreign=None):
    """Whether exactly the new version runs in the end, whether exactly the old one still does,
    what the feed was asked for, and what the app said."""
    with tempfile.TemporaryDirectory(prefix="zack-update-") as home:
        home = pathlib.Path(home).resolve()
        env = {**os.environ, "HOME": str(home), "ZACK_UPDATE_PROOF": "1", "RUST_LOG": "info"}
        for name in [n for n in env if n.startswith("XDG_") and n != "XDG_RUNTIME_DIR"]:
            del env[name]
        (home / "Applications").mkdir()
        # Exactly the link Zack would make, but made by somebody.
        link = home / ".local/bin/zack-app"
        if foreign and not MAC:
            link.parent.mkdir(parents=True)
            link.symlink_to(home / ".local/lib/zack-app/app/bin/zack-app")
        program = install(old, home, env)
        before = version(program, env)
        mine = around(program, home)
        if foreign:
            mine |= foreign(program)
        copies = lambda: sorted(home.rglob("Zack.app" if MAC else "bin/zack-app"))
        installed = copies()
        served = home / "served"
        served.mkdir()
        file = served / new.name
        shutil.copy(new, file)
        after = re.search(r"\d+\.\d+\.\d+", (at / "new-version").read_text()).group()
        sh("rune-update-sign", "manifest", "--app", "zack", "--artifact", "desktop",
           "--channel", "stable", "--version", after, "--sequence", "2",
           "--target", f"{KEY}={file}@http://127.0.0.1:{PORT}/{new.name}",
           "--key-file", at / signer, "-o", served / "latest.json")
        asked = []

        class Feed(http.server.SimpleHTTPRequestHandler):
            def log_message(self, _format, *args):
                asked.append(str(args[0]).split()[1])

        feed = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), functools.partial(Feed, directory=served))
        threading.Thread(target=feed.serve_forever, daemon=True).start()
        said = at / f"app-{signer}{'-' + foreign.__name__ if foreign else ''}.log"
        log = open(said, "w")
        # Before the start, building what looks at windows takes a while on a Mac.
        look = update_clock.eyes() if signer == "ours" and not foreign else None
        first = subprocess.Popen([program, "--mock"], env=env, stdout=log, stderr=log)
        clock = None
        if signer == "ours" and not foreign:
            clock = update_clock.Clock(look, first.pid, said, lambda: [p for p in running(program) if p != first.pid])
        began = time.time()
        done, told = False, None
        # The good case is over when the new version runs. The others wait for what has to happen, on a
        # slow machine longer than `wait`, and a little more for what must not.
        while not done and time.time() < began + (180 if clock else 120):
            if not clock and time.time() > began + wait and told and time.time() > told + 5:
                break
            time.sleep(0.5)
            if not told and ("offer: " in said.read_text() if foreign else asked):
                told = time.time()
            first.poll()
            others = [p for p in running(program) if p != first.pid]
            done = first.returncode is not None and bool(others) and version(program, env) == after
        if clock:
            clock.tell("update")
            # The updater decides within five seconds whether the new version stays.
            time.sleep(8)
            for journal in sorted(updates(home).parent.rglob("apply.log")):
                print(journal.read_text().strip())
        now = version(program, env)
        # Before anything is ended here, or the numbers say nothing.
        time.sleep(1)
        first_gone = first.poll() is not None
        alive = running(program)
        for pid in alive:
            subprocess.run(["kill", str(pid)])
        feed.shutdown()
        feed.server_close()
        time.sleep(1)
        print(f"signed by {signer}{', foreign files ' + foreign.__name__ if foreign else ''}: {before} -> {now}, asked for {asked}, "
              f"first process {'gone' if first_gone else 'still there'}, running {len(alive)}")
        # The updater takes a version back that shows nothing in time. Then the old one runs again.
        done = done and now == after and first_gone and len(alive) == 1 and alive != [first.pid]
        same = now == before and alive == [first.pid]
        if done and copies() != installed:
            raise SystemExit(f"the update left another copy: {copies()}, before: {installed}")
        gone = lost(mine)
        if not MAC:
            mine |= inside(program)
            print(sh(home / "download/bin/zack-app", "--install-linux", env=env).strip())
            gone += lost(mine)
            print(sh(program, "--uninstall-linux", env=env).strip())
            gone += lost(mine)
            if program.exists():
                raise SystemExit("the program is still there after the uninstall")
            if link.is_symlink() != bool(foreign):
                raise SystemExit("a link Zack made is still there, or one it did not make is gone")
        if gone:
            raise SystemExit(f"lost: {gone}")
        return done, same, asked, said.read_text()


def run(at, old, new):
    ok, *_ = attempt(at, old, new, "ours", 180)
    if not ok:
        raise SystemExit("the update did not arrive, or did not leave exactly the new version running")
    for foreign, named in ((inside, "a note.txt"), (beside, ".zack.updates-")):
        _, same, _, said = attempt(at, old, new, "ours", 25, foreign)
        offers = [line for line in said.splitlines() if line.startswith("offer: ")]
        print(*offers, sep="\n")
        if not same or not offers or "Download(" not in offers[-1] or named not in offers[-1]:
            raise SystemExit(f"with foreign files {foreign.__name__} it did not stay as it is and offer the download")
    _, same, asked, _ = attempt(at, old, new, "theirs", 12)
    if not same or not asked or any(a != "/latest.json" for a in asked):
        raise SystemExit("a feed with a foreign signature got further than its first file")
    print("ok")


if __name__ == "__main__":
    at = pathlib.Path(sys.argv[2])
    if sys.argv[1] == "keys":
        keys(at)
    else:
        run(at, pathlib.Path(sys.argv[3]), pathlib.Path(sys.argv[4]))
