#!/usr/bin/env python3
"""The same proof as prove-update.py on Windows: a Zack that its setup installed replaces itself with a
newer one, while its command goes on running, also in a folder with spaces and umlauts. It refuses a feed
somebody else signed, and leaves a copy alone that is not exactly what was installed. After each case it is
uninstalled, and only what is not from Zack is left.

  scripts/desktop/prove-update.py keys <dir>                      two throwaway keys, as for the others
  scripts/desktop/prove-update-windows.py <dir> <old> <new>       folders with the setup and the .zip,
                                                                  and beside <new> `bad`, which does not start

It uses the registry and the Start menu of whoever runs it, so only on a machine that is thrown away.
"""
import csv
import functools
import http.server
import json
import os
import pathlib
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import winreg

import update_clock

PORT = 47811
TARGET = "windows-x86_64"
SETUP, ZIP = "Zack-windows-x64-setup.exe", "Zack-windows-x64.zip"
APPS = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\io.github.duozokker.zack"


def sh(*cmd, **kw):
    done = subprocess.run([str(c) for c in cmd], text=True, encoding="utf-8", errors="replace", capture_output=True,
                          timeout=240, **kw)
    if done.returncode:
        raise SystemExit(f"{cmd} ended with {done.returncode}: {done.stdout}{done.stderr}")
    return done.stdout


def value(key, name):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as k:
            return winreg.QueryValueEx(k, name)[0]
    except FileNotFoundError:
        return None


def windows():
    """What Windows knows about Zack besides its version."""
    return {"links": value(r"Software\Classes\zack\shell\open\command", ""), "path": value("Environment", "Path"),
            "folder": value(APPS, "InstallLocation")}


def running(name):
    lines = sh("tasklist", "/FO", "CSV", "/NH", "/FI", f"IMAGENAME eq {name}").splitlines()
    return [int(row[1]) for row in csv.reader(lines) if len(row) > 1 and row[0].lower() == name]


def end(name):
    for pid in running(name):
        subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True)


def version(program):
    return sh(program, "--version").split()[1]


def soon(what, seconds):
    until = time.time() + seconds
    while time.time() < until:
        if what():
            return True
        time.sleep(0.5)
    return False


def write(files):
    for path, text in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    return files


def lost(files):
    return [str(p) for p, text in files.items() if not p.exists() or p.read_text() != text]


def inside(root):
    return write({root / "a note.txt": "mine", root / "my tools/run.cmd": "mine too"})


def beside(root):
    """A folder that has a name the updater clears away as soon as it starts."""
    return write({root.parent / ".app.old-4/mine.txt": "mine"})


def changed(root):
    return write({root / "zack.exe": "my own"})


def leftovers(root):
    """What an updater leaves beside the folder. The lock files are empty and stay until the uninstall."""
    found = root.parent.glob(".app.*") if root.parent.exists() else []
    return sorted(p.name for p in found if p.suffix != ".lock")


class Session:
    """An agent that is open: `zack.exe mcp` answers it for as long as it wants."""

    def __init__(self, program, home):
        self.run = subprocess.Popen([program, "mcp"], cwd=home, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                    text=True, encoding="utf-8")
        self.lines = queue.Queue()
        threading.Thread(target=lambda: [self.lines.put(line) for line in self.run.stdout], daemon=True).start()
        self.asked = 0
        hello = {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "proof", "version": "1"}}
        self.ask("initialize", hello)

    def ask(self, method="ping", params=None):
        self.asked += 1
        message = {"jsonrpc": "2.0", "id": self.asked, "method": method, "params": params or {}}
        self.run.stdin.write(json.dumps(message) + "\n")
        self.run.stdin.flush()
        while json.loads(self.lines.get(timeout=20)).get("id") != self.asked:
            pass

    def alive(self, when):
        try:
            self.ask()
        except (OSError, queue.Empty) as e:
            raise SystemExit(f"{when}: the open agent has lost its zack.exe: {e!r}, it ended with {self.run.poll()}")

    def close(self):
        self.run.kill()
        self.run.wait()


def olds(*dirs):
    return [str(p) for d in dirs for p in pathlib.Path(d).glob("zack-old-*.exe")]


class Case:
    def __init__(self, at, old, new, home, signer="ours", place=None, foreign=None):
        self.at, self.new, self.signer, self.foreign = at, new, signer, foreign
        self.env = {**os.environ, "APPDATA": str(home / "Jörg K Roaming"), "ZACK_UPDATE_PROOF": "1", "RUST_LOG": "info",
                    "ZACK_HOME": str(home / "zack home")}
        pathlib.Path(self.env["APPDATA"]).mkdir()
        self.home = home
        around = place or pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs/Zack"
        self.root = around / "app"
        self.program = self.root / "zack-app.exe"
        print(sh(old / SETUP, "--quiet", "--no-launch", *(["--root", place] if place else []), env=self.env).strip())
        if olds(tempfile.gettempdir()):
            raise SystemExit(f"the setup leaves {olds(tempfile.gettempdir())}")
        self.before = version(self.program)
        self.mine = write({around / "notes.txt": "mine", around / ".app.notes": "mine"})
        if foreign:
            self.mine |= foreign(self.root)
        self.knew = windows()

    def publish(self, package, number, sequence):
        served = self.home / "served"
        served.mkdir(exist_ok=True)
        file = served / ZIP
        shutil.copy(package / ZIP, file)
        sh("rune-update-sign", "manifest", "--app", "zack", "--artifact", "desktop", "--channel", "stable",
           "--version", number, "--sequence", str(sequence), "--target", f"{TARGET}={file}@http://127.0.0.1:{PORT}/{ZIP}",
           "--key-file", self.at / self.signer, "-o", served / "latest.json")
        return served

    def serve(self):
        self.after = (self.at / "new-version").read_text().strip()
        served = self.publish(self.new, self.after, 2)
        asked = self.asked = []

        class Feed(http.server.SimpleHTTPRequestHandler):
            def log_message(self, _format, *args):
                asked.append(str(args[0]).split()[1])

        feed = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), functools.partial(Feed, directory=served))
        threading.Thread(target=feed.serve_forever, daemon=True).start()
        return feed

    def start(self, name):
        self.log = self.at / f"app-{name}.log"
        log = open(self.log, "w")
        return subprocess.Popen([self.program, "--mock"], env=self.env, cwd=self.home, stdout=log, stderr=log)

    def has_window(self, pid):
        return update_clock.eyes()([pid])

    def said(self, what):
        lines = self.log.read_text(encoding="utf-8", errors="replace").splitlines()
        return [line for line in lines if what in line]

    def uninstall(self):
        sh(self.program, "--uninstall", "--quiet", "--root", self.root, env=self.env)
        ours = [self.program, self.root / "zack-files.json"] + ([] if self.foreign is changed else [self.root / "zack.exe"])
        if not soon(lambda: value(APPS, "InstallLocation") is None and not self.program.exists(), 60):
            raise SystemExit("the uninstall did not end")
        time.sleep(1)
        # A receipt stays only with files that are not from Zack.
        if [p for p in ours if p.exists()] and not (self.foreign in (inside, changed)):
            raise SystemExit(f"still there: {ours}")
        kept = {".app.old-4"} if self.foreign is beside else set()
        if set(leftovers(self.root)) - {".app.notes"} != kept:
            raise SystemExit(f"beside the folder is still {leftovers(self.root)}")
        now = windows()
        if any(now[k] for k in ("links", "folder")) or str(self.root).lower() in (now["path"] or "").lower():
            raise SystemExit(f"Windows still knows {now}")
        if lost(self.mine):
            raise SystemExit(f"lost: {lost(self.mine)}")


def journal(case):
    """What the updater did when, to see what takes the time."""
    for log in pathlib.Path(case.env["APPDATA"]).glob("zack-app/updates/**/apply.log"):
        print(log.read_text(encoding="utf-8", errors="replace").strip())


def logs(case):
    """What the updater wrote, for whoever reads a failure."""
    for log in pathlib.Path(case.env["APPDATA"]).glob("zack-app/updates/**/apply*"):
        print(f"--- {log.name}", log.read_text(encoding="utf-8", errors="replace"), sep="\n")
    print("--- app", case.log.read_text(encoding="utf-8", errors="replace"), sep="\n")


def updates(case, name):
    """The new version arrives, alone, whole, and with everything Windows knew."""
    feed = case.serve()
    helper = subprocess.Popen([case.root / "zack.exe", "wait", "600"], cwd=case.home, stdout=subprocess.DEVNULL)
    session = Session(case.root / "zack.exe", case.home)
    first = case.start(name)
    clock = update_clock.Clock(update_clock.eyes(), first.pid, case.log,
                               lambda: [p for p in running("zack-app.exe") if p != first.pid])

    def new_runs():
        pids = running("zack-app.exe")
        return first.poll() is not None and len(pids) == 1 and pids != [first.pid]

    try:
        if not soon(lambda: new_runs() and version(case.program) == case.after, 180):
            raise SystemExit(f"{name}: the update did not arrive")
        clock.tell(name)
        # The updater looks after itself a little longer than the new version needs to start.
        if not soon(lambda: value(APPS, "DisplayVersion") == case.after, 30):
            raise SystemExit(f"{name}: Apps still has {value(APPS, 'DisplayVersion')}")
        if not new_runs():
            raise SystemExit(f"{name}: running are {running('zack-app.exe')}")
        if helper.poll() is not None:
            raise SystemExit(f"{name}: the update ended the command that was running")
        session.alive(name)
        said = sh(case.root / "zack.exe").split()[1]
        if said != case.after or windows() != case.knew or lost(case.mine):
            raise SystemExit(f"{name}: zack {said}, {windows()}, lost {lost(case.mine)}")
        journal(case)
        print(f"{name}: {case.before} -> {case.after}, asked for {case.asked}, left beside {leftovers(case.root)}")
        # The folder before stays while the command runs from it, and is not in the way of the next update.
        helper.kill()
        helper.wait()
        session.close()
        end("zack-app.exe")
        time.sleep(1)
        case.start(name + "-again")
        if not soon(lambda: leftovers(case.root) == [".app.notes"], 30):
            raise SystemExit(f"{name}: nobody cleaned up {leftovers(case.root)}")
        if case.said("in the way"):
            raise SystemExit(f"{name}: {case.said('in the way')}")
        files = json.loads((case.root / "zack-files.json").read_text(encoding="utf-8"))
        if files["version"] != case.after or "zack.exe" not in files["files"]:
            raise SystemExit(f"{name}: the receipt says {files}")
    except SystemExit:
        logs(case)
        raise
    finally:
        clock.end.set()
        helper.kill()
        session.close()
        end("zack-app.exe")
        feed.shutdown()
        feed.server_close()


def stays(case, name, named=None):
    """The old version stays as it is. `named`: it offers the download and says what is in the way."""
    feed = case.serve()
    first = case.start(name)
    try:
        came = soon(lambda: case.said("offer: ") if named else case.asked, 40)
        time.sleep(4)
        offers = case.said("offer: ")
        if not came or first.poll() is not None or running("zack-app.exe") != [first.pid]:
            raise SystemExit(f"{name}: it did not go on, running are {running('zack-app.exe')}")
        if version(case.program) != case.before or lost(case.mine) or windows() != case.knew:
            raise SystemExit(f"{name}: something changed, lost {lost(case.mine)}")
        if named and ("Download(" not in offers[-1] or named not in offers[-1]):
            raise SystemExit(f"{name}: it says {offers}")
        if not named and (offers or set(case.asked) != {"/latest.json"}):
            raise SystemExit(f"{name}: a foreign signature got further than its first file: {case.asked} {offers}")
        print(f"{name}: stays {case.before}, asked for {case.asked}", *offers, sep="\n  ")
    except SystemExit:
        logs(case)
        raise
    finally:
        end("zack-app.exe")
        feed.shutdown()
        feed.server_close()


def broken(case, name):
    """A version that does not start: the old one comes back and does not try it again, also not after
     the next start. A newer one arrives all the same."""
    feed = case.serve()
    case.publish(case.new.parent / "bad", (case.at / "bad-version").read_text().strip(), 2)
    feeds = lambda n: case.asked.count("/latest.json") == n
    once = ["/latest.json", f"/{ZIP}", "/latest.json"]

    def replaced():
        return first.poll() is not None and len(running("zack-app.exe")) == 1

    try:
        first = case.start(name)
        if not soon(lambda: replaced() and feeds(2), 120) or version(case.program) != case.before or case.asked != once:
            raise SystemExit(f"{name}: it did not go back: {version(case.program)}, asked for {case.asked}")
        end("zack-app.exe")
        case.start(name)
        soon(lambda: feeds(3), 60)
        time.sleep(8)
        if version(case.program) != case.before or case.asked != once + ["/latest.json"] or case.said("offer: "):
            raise SystemExit(f"{name}: it was tried again, asked for {case.asked}")
        end("zack-app.exe")
        case.publish(case.new, case.after, 3)
        first = case.start(name)
        if not soon(lambda: replaced() and value(APPS, "DisplayVersion") == case.after, 120):
            raise SystemExit(f"{name}: the newer one does not arrive, asked for {case.asked}")
        time.sleep(8)
        if not replaced() or version(case.program) != case.after:
            raise SystemExit(f"{name}: the newer one did not stay")
        print(f"{name}: {case.before} -> back -> {case.after}, asked for {case.asked}")
    except SystemExit:
        logs(case)
        raise
    finally:
        end("zack-app.exe")
        feed.shutdown()
        feed.server_close()


def again(case, name):
    """The setup of the new version over the old one, and the uninstall, both while agents are open."""
    first = Session(case.root / "zack.exe", case.home)
    app = case.start(name)
    if not soon(lambda: case.has_window(app.pid), 30):
        raise SystemExit(f"{name}: Zack does not open")
    print(sh(case.new / SETUP, "--quiet", "--no-launch", env=case.env).strip())
    case.after = (case.at / "new-version").read_text().strip()
    first.alive(f"{name}, after the setup")
    said = sh(case.root / "zack.exe").split()[1]
    if app.poll() is None or said != case.after or version(case.program) != case.after:
        raise SystemExit(f"{name}: the window is {app.poll()}, zack {said}")
    around, temp = case.root.parent, tempfile.gettempdir()
    if len(olds(around)) != 1:
        raise SystemExit(f"{name}: beside the folder are {olds(around)}")
    second = Session(case.root / "zack.exe", case.home)
    first.close()
    app = case.start(name + "-next")
    if not soon(lambda: not olds(around, temp), 30):
        raise SystemExit(f"{name}: the old command stays: {olds(around, temp)}")
    end("zack-app.exe")
    case.uninstall()
    second.alive(f"{name}, after the uninstall")
    second.close()
    print(f"{name}: {case.before} -> {case.after} and uninstalled, both agents went on. Until the next setup stays {olds(around, temp)}")


def run(at, old, new):
    cases = [
        ("update", updates, {}, {}),
        ("again", again, {}, {}),
        ("broken", broken, {}, {}),
        ("umlauts", updates, {"place": "Jörg Müller (Büro)/OneDrive - Straße & Co/Zack"}, {}),
        ("inside", stays, {"foreign": inside}, {"named": "a note.txt"}),
        ("changed", stays, {"foreign": changed}, {"named": "zack.exe"}),
        ("beside", stays, {"foreign": beside}, {"named": ".app.old-4"}),
        ("theirs", stays, {"signer": "theirs"}, {}),
    ]
    for name, proof, how, want in cases:
        with tempfile.TemporaryDirectory(prefix="zack-update-", ignore_cleanup_errors=True) as home:
            home = pathlib.Path(home).resolve()
            if "place" in how:
                how["place"] = home / how["place"]
            case = Case(at, old, new, home, **how)
            proof(case, name, **want)
            if case.foreign is changed:
                # Without its command Zack cannot disconnect the agents, and says so before it goes.
                done = subprocess.run([case.program, "--uninstall-cleanup", "--quiet", "--root", case.root], env=case.env,
                                      capture_output=True, text=True)
                if done.returncode == 0 or "zack.exe" not in done.stderr or not case.program.exists():
                    raise SystemExit(f"{name}: the uninstall went on: {done}")
                write({case.root / "zack.exe": "my own"})
                sh(old / SETUP, "--uninstall-cleanup", "--quiet", "--anyway", "--root", case.root, env=case.env)
                if case.program.exists() or lost(case.mine):
                    raise SystemExit(f"{name}: not removed all the same, or lost {lost(case.mine)}")
            elif proof is not again:
                case.uninstall()
        shutil.rmtree(pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs/Zack", ignore_errors=True)
    print("ok")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    run(*map(pathlib.Path, sys.argv[1:4]))
