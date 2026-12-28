#!/usr/bin/env python3
"""An installed Zack updates itself from a signed feed, and refuses a feed somebody else signed. A copy
with a file in it that Zack did not bring stays as it is and offers the download instead. On Linux such
files also survive a second install and the uninstall.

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


def around(program):
    """What a person has near Zack. It is none of Zack's business and no reason not to update."""
    root = program.parents[2] if MAC else program.parents[1]
    files = write({root.parent / "notes.txt": "mine", root.parent / "tools/run.sh": "mine too"})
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


def lost(files):
    return [str(p) for p, text in files.items() if not p.exists() or p.read_text() != text]


def running(binary):
    lines = sh("ps", "-axww", "-o", "pid=,args=").splitlines()
    return [int(line.split()[0]) for line in lines if str(binary) in line and "--mock" in line]


def attempt(at, old, new, signer, wait, foreign=False):
    """Whether exactly the new version runs after `wait` seconds at most, whether exactly the old one
    still does, what the feed was asked for, and what the app said."""
    with tempfile.TemporaryDirectory(prefix="zack-update-") as home:
        home = pathlib.Path(home).resolve()
        env = {**os.environ, "HOME": str(home), "ZACK_UPDATE_PROOF": "1", "RUST_LOG": "info"}
        for name in [n for n in env if n.startswith("XDG_") and n != "XDG_RUNTIME_DIR"]:
            del env[name]
        (home / "Applications").mkdir()
        program = install(old, home, env)
        before = version(program, env)
        mine = around(program)
        if foreign:
            mine |= inside(program)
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
        said = at / f"app-{signer}{'-foreign' if foreign else ''}.log"
        log = open(said, "w")
        first = subprocess.Popen([program, "--mock"], env=env, stdout=log, stderr=log)
        end = time.time() + wait
        done = False
        while time.time() < end and not done:
            time.sleep(0.5)
            first.poll()
            others = [p for p in running(program) if p != first.pid]
            done = first.returncode is not None and bool(others) and version(program, env) == after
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
        print(f"signed by {signer}{', a foreign file' if foreign else ''}: {before} -> {now}, asked for {asked}, "
              f"first process {'gone' if first_gone else 'still there'}, running {len(alive)}")
        done = done and first_gone and len(alive) == 1 and alive != [first.pid]
        same = now == before and alive == [first.pid]
        gone = lost(mine)
        if not MAC:
            mine |= inside(program)
            print(sh(home / "download/bin/zack-app", "--install-linux", env=env).strip())
            gone += lost(mine)
            print(sh(program, "--uninstall-linux", env=env).strip())
            gone += lost(mine)
            if program.exists():
                raise SystemExit("the program is still there after the uninstall")
        if gone:
            raise SystemExit(f"lost: {gone}")
        return done, same, asked, said.read_text()


def run(at, old, new):
    ok, *_ = attempt(at, old, new, "ours", 60)
    if not ok:
        raise SystemExit("the update did not arrive, or did not leave exactly the new version running")
    _, same, _, said = attempt(at, old, new, "ours", 25, foreign=True)
    offers = [line for line in said.splitlines() if line.startswith("offer: ")]
    print(*offers, sep="\n")
    if not same or not offers or "Download(" not in offers[-1] or "a note.txt" not in offers[-1]:
        raise SystemExit("a copy with a foreign file in it did not stay as it is and offer the download")
    _, same, asked, _ = attempt(at, old, new, "theirs", 12)
    if not same or not asked or any(a != "/latest.json" for a in asked):
        raise SystemExit("a feed with a foreign signature got further than its first file")
    print("ok")


at = pathlib.Path(sys.argv[2])
if sys.argv[1] == "keys":
    keys(at)
else:
    run(at, pathlib.Path(sys.argv[3]), pathlib.Path(sys.argv[4]))
