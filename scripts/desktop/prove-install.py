#!/usr/bin/env python3
"""Installs Zack the way a person does, with the line from the website, uses it and removes it again.

  scripts/desktop/prove-install.py <packages> <zack-server> <zack>

<packages> holds Zack-macos.zip or Zack-linux-x64.tar.gz. The server, the release and its key live only
as long as this runs. DATABASE_URL is an empty Postgres of its own, with `psql` on PATH.

It works in the real home of this user, with the real launchd or systemd, because that is what it is
about. So it only runs on a computer made for it (CI=true). Linux needs a display and a user manager.

A path that the package, the installer, the app and the way out do not agree on ends this with an error.
"""
import base64
import functools
import hashlib
import html
import http.client
import http.server
import json
import os
import pathlib
import platform
import plistlib
import re
import shutil
import signal
import ssl
import stat
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import uuid

MAC = sys.platform == "darwin"
REPO = pathlib.Path(__file__).resolve().parents[2]
HOME = pathlib.Path.home().resolve()
OWNER = "mara@example.test"
TITLE = "Two guests were charged twice"
ID = "io.github.duozokker.zack"
DATA = HOME / ("Library/Application Support/zack-app" if MAC else ".local/share/zack-app")
ROOT = HOME / ".config/zack"
BUNDLE = pathlib.Path("/Applications/Zack.app")
SHELL = ["zsh", "-lc"] if MAC else ["sh", "-lc"]
# What a person had before, in files that Zack writes into.
MINE = {".codex/config.toml": '# mine\nmodel = "local"\n', ".cursor/mcp.json": '{\n  "theme": "blue"\n}\n'}
# Everywhere that Zack or its app put something.
PLACES = [HOME / p for p in (
    ".config/zack", ".config/systemd", ".config/opencode", ".codex", ".cursor", ".claude", ".claude.json", ".gemini",
    ".hermes", ".agents", ".profile", ".zprofile", ".local/bin", ".local/lib", ".local/share/applications",
    ".local/share/icons", "Library/LaunchAgents", "Applications")] + ([BUNDLE] if MAC else [])
# The desktop writes these about all apps.
CACHES = ("mimeinfo.cache", "icon-theme.cache")


def fail(text):
    raise SystemExit(f"FAIL  {text}")


def check(good, text):
    print(("ok    " if good else "FAIL  ") + text, flush=True)
    if not good:
        raise SystemExit(1)


def run(*cmd, **kw):
    return subprocess.run([str(c) for c in cmd], text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, **kw)


def sh(*cmd, **kw):
    done = run(*cmd, **kw)
    if done.returncode:
        fail(f"{' '.join(map(str, cmd))[:200]}\n{done.stdout}")
    return done.stdout


def quiet(text):
    """For the log, which everybody can read. The codes are only good here, but no log should hold one."""
    return re.sub(r"(?m)^(Code |.*Sign-in code for \S+ )\S+", r"\1…", text)


def soon(what, test, seconds=30):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if value := test():
            return value
        time.sleep(0.25)
    fail(f"{what}, not within {seconds} s")


# ---- The website, with a release and a person ----

def sign(work):
    release, key = work / "release", work / "release.pem"
    names = sorted(p.name for p in release.iterdir() if not p.name.startswith("SHA256SUMS"))
    sums = [f"{hashlib.sha256((release / n).read_bytes()).hexdigest()}  {n}\n" for n in names]
    (release / "SHA256SUMS").write_text("".join(sums))
    sh("openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", release / "SHA256SUMS",
       "-out", release / "SHA256SUMS.sig")
    sh("sh", REPO / "scripts/sshsig.sh", key, release / "SHA256SUMS")


def publish(work, packages, cli):
    """The files of a release under their names, signed with a key of this run, on https://localhost."""
    machine = {"arm64": "aarch64", "aarch64": "aarch64"}.get(platform.machine(), "x86_64")
    release = work / "release"
    release.mkdir()
    package = "Zack-macos.zip" if MAC else "Zack-linux-x64.tar.gz"
    shutil.copy(packages / package, release)
    shutil.copy(cli, release / f"zack-{machine}-{'apple-darwin' if MAC else 'unknown-linux-gnu'}")
    key = work / "release.pem"
    sh("openssl", "genpkey", "-algorithm", "ed25519", "-out", key)
    sign(work)
    sh("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=localhost",
       "-addext", "subjectAltName=DNS:localhost", "-keyout", work / "tls.key", "-out", work / "tls.pem")

    class Files(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *_):
            pass

    files = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Files, directory=release))
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(work / "tls.pem", work / "tls.key")
    files.socket = tls.wrap_socket(files.socket, server_side=True)
    threading.Thread(target=files.serve_forever, daemon=True).start()
    return f"https://localhost:{files.server_address[1]}", sh("openssl", "pkey", "-in", key, "-pubout")


class Website:
    def __init__(self, work, server, base, key):
        self.log, self.cookie, workspace = work / "server.log", "", str(uuid.uuid4())
        db = os.environ["DATABASE_URL"]
        role = db + ("&" if "?" in db else "?") + "options[role]=zack_runtime"
        with open(self.log, "wb") as log:
            self.process = subprocess.Popen([server], stdin=subprocess.DEVNULL, stdout=log, stderr=log, cwd=work, env={
                "PATH": "/usr/bin:/bin", "NO_COLOR": "1", "DATABASE_URL": role, "MIGRATION_DATABASE_URL": db,
                "MIGRATIONS_DIR": str(REPO / "migrations"), "ZACK_WORKSPACE_ID": workspace, "ZACK_DEV_MODE": "1",
                "ZACK_BIND_ADDR": "127.0.0.1:0", "ZACK_RELEASE_BASE_URL": base, "ZACK_RELEASE_PUBLIC_KEY": key,
                "ZACK_REQUEST_SECRET_KEY": base64.b64encode(os.urandom(32)).decode()})
        self.port = int(self.said(r"listening address=127\.0\.0\.1:(\d+)"))
        self.origin = f"http://127.0.0.1:{self.port}"
        sh("psql", db, "-qv", "ON_ERROR_STOP=1", "-c",
           f"INSERT INTO workspaces(id,slug) VALUES('{workspace}','studio-{workspace}')")
        asked = self.ask("POST", "/api/auth/email", {"email": OWNER})
        code = self.said(rf"Sign-in code for {re.escape(OWNER)}: (\w+)")
        self.ask("POST", "/api/auth/verify", {"challenge_id": asked["challenge_id"], "code": code})
        self.ask("POST", "/api/v1/op/issue.create",
                 {"id": str(uuid.uuid4()), "fields": {"title": TITLE, "body": "Both on Tuesday."}, "mode": "commit"})

    def said(self, pattern):
        found = lambda: re.search(pattern, self.log.read_text())
        try:
            return soon("the server is up", found)[1]
        except SystemExit:
            print(quiet(self.log.read_text())[-2000:])
            raise

    def http(self, method, path, body=None, kind="application/json"):
        link = http.client.HTTPConnection("127.0.0.1", self.port, timeout=40)
        link.request(method, path, body=body, headers={
            "Origin": self.origin, "Cookie": self.cookie, "Content-Type": kind, "Idempotency-Key": str(uuid.uuid4())})
        reply = link.getresponse()
        if new := reply.getheader("set-cookie"):
            self.cookie = new.split(";")[0]
        return reply.status, reply.read().decode()

    def ask(self, method, path, data):
        status, body = self.http(method, path, json.dumps(data))
        if status not in (200, 202):
            fail(f"{path}: HTTP {status} {body}")
        return json.loads(body)

    def approve(self, path, code):
        """The person reads the page and presses the button. With a `code` nothing listens on that computer, so
        the person types it. Without one the page leads the browser back to the command, which listens here."""
        _, page = self.http("GET", path)
        check(('name="code"' in page) == bool(code), f"the page asks for {'the' if code else 'no'} code")
        token = html.unescape(re.search(r'name="csrf" value="([^"]*)"', page)[1])
        form = urllib.parse.urlencode({"csrf": token, "action": "approve", "code": code})
        status, body = self.http("POST", path, form, "application/x-www-form-urlencoded")
        # Never the page itself: it holds the code that the command waits for.
        title = re.search(r"<h1>([^<]*)", body) or re.search(r"<title>([^<]*)", body)
        answer = f"HTTP {status}, {title[1] if title else 'no title'}"
        if code:
            check(status == 303, f"the sign-in is approved in the browser ({answer})")
            return
        back = re.search(r'href="(http://127\.0\.0\.1:\d+/zack\?[^"]+)"', body)
        check(status == 200 and back, f"the page leads the browser back to the command ({answer})")
        to = urllib.parse.urlsplit(html.unescape(back[1]))
        link = http.client.HTTPConnection("127.0.0.1", to.port, timeout=40)
        link.request("GET", f"{to.path}?{to.query}")
        reply = link.getresponse()
        check(reply.status == 303 and reply.getheader("location") == self.origin + path,
              f"the command answers and sends the browser to the page of the sign-in (HTTP {reply.status})")
        status, body = self.http("GET", path)
        check(status == 200 and "Zack is connected" in body, f"that page says that Zack is connected (HTTP {status})")


# ---- What is on this computer ----

def tree():
    """Every path in PLACES with its kind, mode and content."""
    found = {}

    def look(path):
        try:
            meta = path.lstat()
        except FileNotFoundError:
            return
        if stat.S_ISLNK(meta.st_mode):
            found[str(path)] = f"-> {os.readlink(path)}"
        elif stat.S_ISDIR(meta.st_mode):
            found[str(path)] = f"folder {meta.st_mode & 0o777:o}"
            for name in sorted(os.listdir(path)):
                look(path / name)
        elif stat.S_ISREG(meta.st_mode) and path.name not in CACHES:
            found[str(path)] = f"{meta.st_mode & 0o777:o} {hashlib.sha256(path.read_bytes()).hexdigest()[:16]}"

    for place in PLACES:
        look(place)
    return found


def differ(old, new):
    names = sorted(n for n in old.keys() | new.keys() if old.get(n) != new.get(n))
    return "".join(f"\n        {n}: {old.get(n)} now {new.get(n)}" for n in names)


def installed(all_files):
    """Without what changes while Zack runs: the sign-in and the listener's own files."""
    live = tuple(str(ROOT / p) for p in ("profiles", "app", "daemon", "wakes", "asks"))
    return {n: v for n, v in all_files.items() if not n.startswith(live)}


def programs(name):
    """Running programs of that name, by process, with the file each was started from."""
    found = {}
    for line in sh("ps", "-axww", "-o", "pid=", "-o", "comm=").splitlines():
        pid, _, path = line.strip().partition(" ")
        if pathlib.Path(path.strip()).name != name:
            continue
        try:
            found[int(pid)] = pathlib.Path(path.strip() if MAC else os.readlink(f"/proc/{pid}/exe"))
        except OSError:
            pass
    return found


def app_home():
    return BUNDLE if MAC else HOME / ".local/lib/zack-app"


def apps():
    """The processes of the installed app. Another copy is none of our business."""
    return [pid for pid, path in programs("zack-app").items() if app_home() in path.parents]


def app():
    return apps()[0] if len(apps()) == 1 else None


def quit_app():
    for pid in apps():
        os.kill(pid, signal.SIGTERM)
    soon("the app is closed", lambda: not apps())


def app_runs(how):
    pid = soon(f"the installed app runs, {how}", app)
    time.sleep(5)
    check(app() == pid, f"the installed app runs, {how}")


def app_shows_the_workspace():
    def there():
        files = [p for p in DATA.rglob("*") if p.is_file() and "sqlite" in p.name]
        return any(TITLE.encode() in p.read_bytes() for p in files)

    soon("the app has the issue from the server", there, 60)
    check(True, "the app has the issue from the server, with the sign-in of the install line")


def listener():
    """The background service as the system sees it."""
    if MAC:
        plists = list((HOME / "Library/LaunchAgents").glob(f"{ID}.listener.*.plist"))
        check(len(plists) == 1, f"one launch agent is there: {[p.name for p in plists]}")
        label = plistlib.loads(plists[0].read_bytes())["Label"]
        target = f"gui/{os.getuid()}/{label}"
        running = lambda: re.search(r"^\s*state = running$", run("launchctl", "print", target).stdout, re.M)
        soon("launchd runs the listener", running)
        check(True, "launchd loaded the listener and runs it")
        return lambda: run("launchctl", "print", target).returncode != 0
    units = list((HOME / ".config/systemd/user").glob("zack-*.service"))
    check(len(units) == 1, f"one unit is there: {[u.name for u in units]}")
    ask = lambda *what: run("systemctl", "--user", *what, units[0].name).stdout.strip()
    soon("systemd runs the listener", lambda: ask("is-active") == "active")
    check(ask("is-enabled") == "enabled", "systemd runs the listener, also after a restart")
    return lambda: ask("is-active") != "active" and "could not be found" in ask("status")


def doctor():
    done = run(*SHELL, "command -v zack && zack doctor", env=person())
    print(done.stdout)
    check(done.returncode == 0 and str(HOME / ".local/bin/zack") in done.stdout,
          "zack doctor finds no fault, by its name in a new terminal")


# ---- The person ----

def person(**more):
    """Without what a build machine adds, so that the installer has to do its part."""
    path = "/usr/bin:/bin:/usr/sbin:/sbin" if MAC else os.environ["PATH"]
    path = [p for p in path.split(":") if pathlib.Path(p) != HOME / ".local/bin"]
    names = ("HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "LANG", "DISPLAY", "XAUTHORITY", "XDG_RUNTIME_DIR",
             "DBUS_SESSION_BUS_ADDRESS")
    return {**{n: os.environ[n] for n in names if n in os.environ}, "PATH": ":".join(path), **more}


def attended(site, work, command, env, typed=False):
    """Runs a command in a terminal. The person approves the sign-in if it asks for one."""
    said = work / "said.txt"
    with open(said, "wb") as out:
        child = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=out, stderr=out, cwd=env["HOME"], env=env)
    asked, until = False, time.monotonic() + 180
    while child.poll() is None and time.monotonic() < until:
        link = re.search(r"http://127\.0\.0\.1:\d+(/connect/\S+)\nCode (\S+)\n", said.read_text())
        if link and not asked:
            asked = True
            site.approve(link[1], link[2] if typed else "")
        time.sleep(0.1)
    if child.poll() is None:
        child.kill()
        child.wait()
    text = said.read_text()
    print(quiet(text), flush=True)
    return child.returncode, text, asked


def line(site, work, *args, good=True):
    """The line from the website."""
    end = f" -s -- {' '.join(args)}" if args else ""
    command = f"curl -fsSL {site.origin}/install.sh | sh{end}"
    print(f"\n$ {command}", flush=True)
    # The system trusts no certificate for localhost, so curl gets this one.
    env = person(CURL_CA_BUNDLE=str(work / "tls.pem"))
    status, text, asked = attended(site, work, ["sh", "-c", command], env)
    check((status == 0) == good, f"the line ends {'well' if good else 'with an error'} (status {status})")
    return text, asked


def over_ssh(site, work, cli):
    """The person sits at another computer, so nothing listens on this one. In a home of its own."""
    home = work / "far"
    (home / ".claude").mkdir(parents=True)
    env = person(HOME=str(home), SSH_CONNECTION="192.0.2.1 50000 192.0.2.2 22")
    command = [cli, "connect", "--url", site.origin, "--label", "far", "--no-daemon"]
    print("\n$ zack connect, over SSH", flush=True)
    status, text, asked = attended(site, work, command, env, typed=True)
    check(status == 0 and asked and f"Connected to {site.origin}" in text,
          f"with the typed code the command ends signed in (status {status})")


def handler():
    """The app that this Mac starts for a zack:// link right now."""
    return sh("osascript", "-l", "JavaScript", "-e", 'ObjC.import("AppKit"); const app = $.NSWorkspace.sharedWorkspace'
              '.URLForApplicationToOpenURL($.NSURL.URLWithString("zack://inbox")); app.isNil() ? "none" : app.path.js').strip()


def links_lead_here(when):
    now = handler()
    check(now == str(BUNDLE), f"zack:// links lead to the installed app {when} ({now})")


def other_app(work, packages, name):
    """The app as another version of it would be. Returns where it is."""
    new = work / name
    new.mkdir()
    sh("ditto", "-x", "-k", packages / "Zack-macos.zip", new)
    info = new / "Zack.app/Contents/Info.plist"
    info.write_bytes(info.read_bytes() + b"\n" * len(name))
    sh("codesign", "--force", "--sign", "-", new / "Zack.app")
    return new / "Zack.app"


def another_version(site, work, packages):
    """The next release, by the line from the website, while the app is open. Nobody opens the new one."""
    package = work / "release/Zack-macos.zip"
    package.unlink()
    sh("ditto", "-c", "-k", "--keepParent", other_app(work, packages, "next"), package)
    sign(work)
    place = BUNDLE.stat().st_ino
    said, _ = line(site, work)
    links_lead_here("right after another version came")
    check("Links to Zack" not in said, "the installer registered the app")
    check(BUNDLE.stat().st_ino != place, "that version is in its place")
    by_link()


def by_link():
    """A zack:// link starts the installed app."""
    quit_app()
    if MAC:
        sh("open", "zack://inbox")
    else:
        entry = f"{ID}.desktop"
        check(sh("xdg-mime", "query", "default", "x-scheme-handler/zack").strip() == entry, "zack:// belongs to Zack")
        text = (HOME / ".local/share/applications" / entry).read_text()
        words = re.search(r"^Exec=(.*)$", text, re.M)[1].replace('"', "").split()
        subprocess.Popen([w.replace("%u", "zack://inbox").replace("%U", "zack://inbox") for w in words],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=person(), start_new_session=True)
    app_runs("started by a zack:// link")


def update(work, packages):
    """The app replaces itself, and nothing tells the installer. prove-update.py proves the update, this one
    makes only what is left afterwards: another program in the same place."""
    quit_app()
    if MAC:
        new = other_app(work, packages, "updated")
        shutil.rmtree(BUNDLE)
        sh("ditto", new, BUNDLE)
        # The updater does this after its swap, too.
        sh("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister", "-f", BUNDLE)
    else:
        new = work / "new"
        new.mkdir()
        sh("tar", "-C", new, "-xzf", packages / "Zack-linux-x64.tar.gz")
        with open(new / "Zack/bin/zack-app", "ab") as program:
            program.write(b"\n")
        print(sh(new / "Zack/bin/zack-app", "--install-linux", env=person()).strip())
    by_link()


# ---- What earlier versions left ----

RELEASES = "https://github.com/duozokker/zack/releases/download"
V1 = "desktop-v0.6.1/Zack-0.6.1-49010681583-1-" + ("macos-universal.zip" if MAC else "linux-x64.tar.gz")
CHIP = "aarch64" if platform.machine() in ("arm64", "aarch64") else "x86_64"
V010 = f"v2-desktop-0.1.0/zack-v2-0.1.0-{CHIP}-{'apple-darwin' if MAC else 'unknown-linux-gnu'}.tar.gz"
DRAFT = (HOME / "Library/Application Support" if MAC else HOME / ".config") / "zack/desktop-wiki-drafts.json"
MENU = HOME / f".local/share/applications/{ID}.desktop"
TRASH = HOME / (".Trash" if MAC else ".local/share/Trash/files")
DOWNLOADS = HOME / "Downloads"
OLDER = re.compile(r"(\d+) older cop(?:y|ies) of Zack")


def fetch(name, into):
    into.mkdir(parents=True, exist_ok=True)
    file = into.parent / pathlib.Path(name).name
    if not file.exists():
        sh("curl", "-fsSL", "--retry", "3", "-o", file, f"{RELEASES}/{name}")
    sh(*(["ditto", "-x", "-k", file, into] if name.endswith(".zip") else ["tar", "-xzf", file, "-C", into]))


def earlier(work):
    """The real files of version 1 and 0.1.0 where people had them. Returns what has to go, and what is
    somebody else's and has to stay."""
    for place in ([BUNDLE.parent, HOME / "Applications"] if MAC else []) + [DOWNLOADS]:
        fetch(V1, work / "v1" / place.name)
        place.mkdir(exist_ok=True)
        shutil.move(work / "v1" / place.name / ("Zack.app" if MAC else "Zack"), place)
    fetch(V010, work / "v010" / "new")
    [folder] = (work / "v010" / "new").iterdir()
    command = HOME / ".local/bin/zack"
    command.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(folder / "zack", command)
    checkout = HOME / "code/zack"
    (checkout / ".git").mkdir(parents=True)
    (checkout / ".git/HEAD").write_text("ref: refs/heads/main\n")
    (checkout / "target/release").mkdir(parents=True)
    shutil.copy(folder / "zack-app", checkout / "target/release")
    gone = [DOWNLOADS / folder.name]
    shutil.move(folder, DOWNLOADS)
    DRAFT.parent.mkdir(parents=True, exist_ok=True)
    text = {"base": "Before", "mine": "Not sent yet", "sent": None}
    draft = {"doc": "d1", "slug": "notes", "base": "1", "title": text, "body": None, "at": "2026-12-01T10:00:00Z"}
    DRAFT.write_text(json.dumps([draft], indent=2))
    stay = [checkout, DRAFT]
    if MAC:
        other = HOME / "Desktop/Zack.app/Contents"
        other.mkdir(parents=True)
        (other / "Info.plist").write_bytes(plistlib.dumps({"CFBundleIdentifier": "org.example.zack", "CFBundleName": "Zack"}))
        stay.append(other.parent)
        gone += [HOME / "Applications/Zack.app", DOWNLOADS / "Zack.app"]
    else:
        MENU.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(DOWNLOADS / f"Zack/{ID}.desktop", MENU)
        gone.append(DOWNLOADS / "Zack")
    return gone, stay


def old_app(start):
    """An open window of version 1."""
    if MAC:
        sh("open", start)
    else:
        subprocess.Popen([start], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=person(), start_new_session=True)
    soon("version 1 runs", lambda: programs("zack-desktop"))
    time.sleep(5)
    check(bool(programs("zack-desktop")), "version 1 is open")


def known_apps():
    """What Spotlight shows for the identifier, and what the system would start for it."""
    tool = 'ObjC.import("AppKit"); JSON.stringify(ObjC.deepUnwrap($.NSWorkspace.sharedWorkspace' \
           f'.URLsForApplicationsWithBundleIdentifier("{ID}").valueForKey("path")))'
    found = run("mdfind", f"kMDItemCFBundleIdentifier == '{ID}'").stdout.split("\n")
    return sorted({p for p in found if p}), json.loads(sh("osascript", "-l", "JavaScript", "-e", tool))


def may_look():
    """Whether macOS lets this terminal look into Downloads without a question. Zack asks the same way."""
    script = (REPO / "crates/zack-cli/src/tidy/mac.js").read_text()
    rights = ["kTCCServiceSystemPolicyDownloadsFolder", "kTCCServiceSystemPolicyAllFiles"]
    answer = json.loads(sh("osascript", "-l", "JavaScript", "-e", script, "allowed", *rights))
    print("macOS lets this terminal look into Downloads, everywhere:", answer, flush=True)
    return any(answer)


def one_zack_is_left(gone, stay, what):
    check(not [p for p in gone if os.path.lexists(p)], "every older copy is away from its place")
    check(what == {p: digest_of(p) for p in stay}, "the draft, the checkout and the app of somebody else are as they were")
    names = run(*SHELL, "which -a zack", env=person()).stdout.split()
    check(names == [str(HOME / ".local/bin/zack")], f"a new terminal knows one zack: {names}")
    if MAC:
        closed = {str(p) for p in stay}

        def one():
            spotlight, system = ([p for p in known if p not in closed] for known in known_apps())
            return spotlight in ([], [str(BUNDLE)]) and system == [str(BUNDLE)]
        soon("the system knows one Zack", one, 60)
        check(True, f"the system knows one Zack. Spotlight, LaunchServices: {known_apps()}")
        links_lead_here("with the older copies in the Trash")
    else:
        text = MENU.read_text()
        check(str(app_home()) in text and "zack-desktop" not in text, "the menu starts the new app")


def digest_of(path):
    files = [path] if path.is_file() else sorted(p for p in path.rglob("*") if p.is_file())
    return hashlib.sha256(b"".join(str(p).encode() + p.read_bytes() for p in files)).hexdigest()


def one_zack(site, work, packages):
    print("\n---- A computer with version 1 and 0.1.0 on it ----", flush=True)
    before = set(os.listdir(TRASH)) if TRASH.exists() else set()
    trash = lambda: sorted(set(os.listdir(TRASH)) - before) if TRASH.exists() else []
    gone, stay = earlier(work)
    look = not MAC or may_look()
    if not look:
        stay += [p for p in gone if p.parent == DOWNLOADS]
        gone = [p for p in gone if p not in stay]
    what = {p: digest_of(p) for p in stay}
    old_app(BUNDLE if MAC else DOWNLOADS / "Zack/zack-desktop")
    said, _ = line(site, work)
    if MAC:
        check(not programs("zack-desktop"), "version 1 was asked to quit and did")
    else:
        # Nobody can ask a window on Linux to close like a person does, so it stays until it is closed.
        check("still open: " + str(DOWNLOADS / "Zack") in said, "the open version 1 stays and is named")
        for pid in programs("zack-desktop"):
            os.kill(pid, signal.SIGTERM)
        soon("version 1 is closed", lambda: not programs("zack-desktop"))
        doctor()
    count = (5 if look else 3) if MAC else 2
    check(OLDER.search(said) and int(OLDER.search(said)[1]) == count, f"it says that {count} copies are in the Trash")
    print("In the Trash:", trash(), flush=True)
    check(len(trash()) == (count if MAC else 4), "the Trash has them all")
    one_zack_is_left(gone, stay, what)
    for command in (lambda: line(site, work)[0], lambda: run(*SHELL, "zack doctor", env=person()).stdout):
        said = command()
        if not look:
            check("in the Trash." not in said, "once more, and there is nothing to move")
            continue
        check("older" not in said.lower() and "another app" not in said.split("Zack is in")[0], "once more, and it has nothing to say")

    if not look:
        check("macOS would ask you first" in said, "zack doctor names the place where it did not look")

    print("\n---- The same from the app, as after a disk image ----", flush=True)
    quit_app()
    (DATA / "tidied").unlink(missing_ok=True)
    place = HOME / "Applications/Zack.app" if MAC else DOWNLOADS / "Zack"
    fetch(V1, work / "again")
    shutil.move(work / "again" / place.name, place)
    n = len(trash())
    if MAC:
        sh("open", BUNDLE)
    else:
        subprocess.Popen([app_home() / "app/bin/zack-app"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=person(),
                         start_new_session=True)
    soon("the app moved the older copy", lambda: not place.exists(), 60)
    check(len(trash()) == n + 1, "the app moved the older copy to the Trash by itself")
    soon("the app remembers that", (DATA / "tidied").exists)
    one_zack_is_left(gone, stay, what)
    quit_app()
    line(site, work, "--uninstall")
    for path in stay:
        shutil.rmtree(path) if path.is_dir() else path.unlink()


def prove(work, packages, server, cli):
    for name, text in MINE.items():
        path = HOME / name
        if path.exists():
            fail(f"{path} is somebody's")
        path.parent.mkdir(exist_ok=True)
        path.write_text(text)
    before = tree()
    if DATA.exists() or ROOT.exists() or BUNDLE.exists():
        fail("Zack is on this computer already")
    site = Website(work, server, *publish(work, packages, cli))
    try:
        over_ssh(site, work, cli)
        text, asked = line(site, work)
        check(asked and f"Connected to {site.origin}" in text, "the first run signs in")
        app_runs("opened by the install line")
        app_shows_the_workspace()
        if MAC:
            sh("codesign", "--verify", "--deep", "--strict", BUNDLE)
            check(True, "the signature of the app is valid")
        gone = listener()
        doctor()
        command = HOME / ".local/bin/zack"
        inside = lambda: command.is_symlink() and app_home() in command.resolve(strict=True).parents
        check(inside(), "the command is a link into the app")
        check(str(command) in (HOME / ".cursor/mcp.json").read_text(), "agents start that link")

        if MAC:
            links_lead_here("before the second run")
            place = BUNDLE.stat().st_ino
        once = installed(tree())
        _, asked = line(site, work)
        if MAC:
            links_lead_here("right after the second run")
            check(BUNDLE.stat().st_ino == place, "the same app stays where it is")
        changed = differ(once, installed(tree()))
        check(not asked and not changed, f"the second run changes nothing and asks nothing{changed}")
        listener()
        app_runs("still, after the second run")
        by_link()
        if MAC:
            another_version(site, work, packages)

        update(work, packages)
        doctor()
        check(inside(), "the command still is the one of the app")
        quit_app()
        # Somebody protected a folder. Nothing may be gone but the connection, and the next try finishes.
        if not MAC:
            locked = HOME / ".local/share/applications"
            locked.chmod(0o555)
            said, _ = line(site, work, "--uninstall", good=False)
            locked.chmod(0o755)
            check(str(locked) in said and "Zack is removed" not in said, "it names the folder that cannot be changed")
            check(inside() and (app_home() / "app/bin/zack-app").exists(), "the app and the command are there for a second try")
        said, _ = line(site, work, "--uninstall")
        check(said.endswith("Zack is removed\n") and str(DATA) in said, "it says what it did and where the app's data is")
        left = differ(before, tree())
        check(not left, f"everything else is as it was before{left}")
        soon("the listener is gone", gone)
        check(not programs("zack"), "no listener runs any more")
        check(run(*SHELL, "command -v zack", env=person()).returncode != 0, "a new terminal knows no zack")
        one_zack(site, work, packages)
    except BaseException:
        print(f"\nThe server said last:\n{quiet(site.log.read_text())[-3000:]}")
        raise
    finally:
        site.process.terminate()


if __name__ == "__main__":
    if os.environ.get("CI") != "true":
        raise SystemExit("This changes the real home of this user, so it only runs on a computer made for it (CI=true).")
    with tempfile.TemporaryDirectory(prefix="prove-install-") as made:
        prove(pathlib.Path(made).resolve(), *(pathlib.Path(p).resolve() for p in sys.argv[1:4]))
    print("\nok")
