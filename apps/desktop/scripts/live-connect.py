#!/usr/bin/env python3
"""Agents and Team against a running dev server, through the desktop app's real window.

    ZACK_URL=http://localhost:4371 ZACK_DEV_OTP=424242 ZACK_LIVE_EMAIL=toni@example.test \
      apps/desktop/scripts/live-connect.py "$CARGO_TARGET_DIR/debug/zack-desktop" CLIPREAD

  1. Sign-in: the desktop's email-code sign-in returns an app session and leaves no browser
     session behind. The session file is 0600 and says "app": true; the token list shows it
     as the desktop app.
  2. Copy prompt: "Prompt kopieren" copies the same browser-confirmed setup prompt as the
     onboarding endpoint. CLIPREAD (a program that prints the CLIPBOARD text) reads it there.
  3. A CLI starts that flow in a fresh home (HOME set before launch), the scripted owner
     approves in the browser session, and the CLI resumes. Its foreground runner appears
     under Rechner and is paused, resumed and disconnected from there.
  4. A second CLI shows a device code; the desktop approves it (connection.request and
     connection.decide), and that CLI connects.
  4b. A browser authorization (an MCP client's OAuth link) pasted into the code field is shown
     with "Im Browser bestätigen", which hands the link to the browser (xdg-open, recorded by a
     stand-in); the desktop offers no approve, and its app session cannot decide it.
  5. The connections are revoked from the desktop; the CLI's credentials stop working.
  6. Team: invite an invented address, see it listed, withdraw it. Without RESEND_API_KEY the
     dev server only logs the mail (the server must run with NODE_ENV=development).
  6b. An app session unused for 31 days (aged in the database, DATABASE_URL from .env) opens
     the sign-in sheet with the sentence that asks to sign in again; signing in starts a new one.

The window runs under its own Xvfb display with a dead D-Bus address, so the session goes to a
file in a temporary XDG_CONFIG_HOME and never into the system keyring. Every directory is
temporary and removed at the end. Screenshots and trees go to out/live-*.
"""
import http.cookiejar
import json
import os
from pathlib import Path
import re
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request

ROOT = Path(__file__).resolve().parents[3]
OUT = Path(os.environ.get("ZACK_LIVE_OUT", ROOT / "apps/desktop/out"))
URL = os.environ["ZACK_URL"].rstrip("/")
EMAIL = os.environ["ZACK_LIVE_EMAIL"]
OTP = os.environ["ZACK_DEV_OTP"]
DISPLAY = os.environ.get("ZACK_LIVE_DISPLAY", ":137")
CLEARED = ("ZACK_URL", "ZACK_TOKEN", "ZACK_MOCK", "ZACK_PROFILE", "CODEX_HOME", "CLAUDE_CONFIG_DIR",
           "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR",
           "DBUS_SESSION_BUS_ADDRESS", "DISPLAY", "WAYLAND_DISPLAY")


def log(message):
    print(message, flush=True)


class Web:
    """The person in a browser: a cookie session for checks the desktop does not show."""

    def __init__(self):
        self.jar = http.cookiejar.CookieJar()
        self.http = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar))
        self.post("/api/auth/email-otp/send-verification-otp", {"email": EMAIL, "type": "sign-in"})
        self.post("/api/auth/sign-in/email-otp", {"email": EMAIL, "otp": OTP})

    def post(self, path, body, token=None):
        headers = {"content-type": "application/json", "origin": URL}
        if token:
            headers["authorization"] = f"Bearer {token}"
        request = urllib.request.Request(URL + path, json.dumps(body).encode(), headers)
        opener = urllib.request.build_opener() if token else self.http
        try:
            with opener.open(request, timeout=120) as response:
                return response.status, json.loads(response.read() or b"null")
        except urllib.error.HTTPError as error:
            return error.code, json.loads(error.read() or b"null")

    def get(self, path):
        with self.http.open(urllib.request.Request(URL + path, headers={"origin": URL, "accept-language": os.environ.get("ZACK_LANG", "en")}), timeout=120) as response:
            return json.loads(response.read() or b"null")

    def sessions(self):
        return len(self.get("/api/auth/list-sessions"))

    def op(self, name, body=None):
        status, reply = self.post(f"/api/v1/op/{name}", body or {})
        assert status == 200, f"{name}: {status} {reply}"
        return reply["data"]


class Window:
    """The desktop app in a real window, driven through Rune's --inspect-socket."""

    def __init__(self, binary, work, name):
        self.sock_path = work / f"{name}.sock"
        env = {k: v for k, v in os.environ.items() if k not in CLEARED}
        env.update({
            "DISPLAY": DISPLAY,
            "HOME": str(work / "desk-home"),
            "XDG_CONFIG_HOME": str(work / "desk"),
            "XDG_RUNTIME_DIR": str(work / "run"),
            "DBUS_SESSION_BUS_ADDRESS": f"unix:path={work}/no-bus",
            "ZACK_URL": URL,
            # Links the app opens are recorded, not shown in a browser.
            "PATH": f"{work}/bin:{env.get('PATH', '')}",
        })
        self.log = (OUT / f"live-{name}.log").open("w")
        self.process = subprocess.Popen([str(binary), "--inspect-socket", str(self.sock_path)],
                                        env=env, stdout=self.log, stderr=subprocess.STDOUT)
        deadline = time.time() + 60
        while not self.sock_path.exists():
            assert self.process.poll() is None, f"desktop exited, see out/live-{name}.log"
            assert time.time() < deadline, "no inspect socket"
            time.sleep(0.2)
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.connect(str(self.sock_path))
        self.reader = self.sock.makefile("r", encoding="utf-8")
        self.next_id = 0
        self.rpc("hello")

    def rpc(self, method, **params):
        self.next_id += 1
        self.sock.sendall((json.dumps({"jsonrpc": "2.0", "id": self.next_id, "method": method,
                                       "params": params}) + "\n").encode())
        reply = json.loads(self.reader.readline())
        if "error" in reply:
            raise RuntimeError(f"{method} {params}: {reply['error']}")
        return reply["result"]

    def elements(self):
        tree = self.rpc("tree")["tree"]
        return tree["elements"] if isinstance(tree, dict) else tree

    def wait(self, timeout=30, **condition):
        return self.rpc("wait", timeout=timeout, **condition)

    def tap(self, key, timeout=30):
        """Taps an element, scrolling its list with the wheel until it is in view."""
        self.wait(key=key, timeout=timeout)
        sign = 1.0
        last = None
        for _ in range(20):
            try:
                self.rpc("input", event={"t": 0, "type": "tap", "key": key})
                return
            except RuntimeError as error:
                numbers = re.findall(r"\[([-\d., ]+)\]", str(error))
                if "is not shown" not in str(error) or len(numbers) < 2:
                    raise
                box, clip = ([float(n) for n in group.split(",")] for group in numbers[-2:])
                off = (box[1] + box[3] / 2) - (clip[1] + clip[3] / 2)
                if last is not None and abs(off) >= abs(last):
                    sign = -sign
                last = off
                step = max(-500.0, min(500.0, off))
                self.rpc("input", event={"t": 0, "type": "wheel", "x": clip[0] + clip[2] / 2,
                                         "y": clip[1] + clip[3] / 2, "dx": 0, "dy": -sign * step})
                self.wait(idle=True, timeout=10)
        raise AssertionError(f"could not scroll {key} into view")

    def type(self, text):
        self.rpc("input", event={"t": 0, "type": "type", "text": text, "every": 0.0})

    def key(self, name):
        self.rpc("input", event={"t": 0, "type": "key", "name": name})

    def texts(self):
        return [node.get("text") or "" for node in self.elements()]

    def keys(self):
        return {node.get("key") for node in self.elements()}

    def until(self, test, what, timeout=40):
        deadline = time.time() + timeout
        while time.time() < deadline:
            if test(self):
                return
            time.sleep(0.4)
        raise AssertionError(f"timed out: {what}")

    def snap(self, name):
        self.wait(idle=True, timeout=20)
        self.rpc("snap", path=str(OUT / f"live-{name}.png"))
        (OUT / f"live-{name}.json").write_text(json.dumps({"elements": self.elements()}, ensure_ascii=False))

    def close(self):
        self.process.terminate()
        try:
            self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()
        self.log.close()


def has_text(fragment):
    return lambda w: any(fragment in t for t in w.texts())


def has_key(key):
    return lambda w: key in w.keys()


def cli(home, *args, extra=None):
    """The zack CLI with its own fresh home: HOME is set before the process starts."""
    env = {k: v for k, v in os.environ.items() if k not in CLEARED}
    env.update({"HOME": str(home), "ZACK_KEYCHAIN": "off", "ZACK_RUNNER": "off", **(extra or {})})
    return subprocess.run(["bun", str(ROOT / "packages/cli/src/main.ts"), *args], env=env,
                          stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=180)


def database_url():
    url = os.environ.get("DATABASE_URL")
    if not url:
        for line in (ROOT / ".env").read_text().splitlines():
            if line.startswith("DATABASE_URL="):
                url = line.split("=", 1)[1].strip().strip('"')
    assert url, "DATABASE_URL is needed to age the app session"
    return url


def age_token(token_id, days):
    """Moves an app session's last use back by `days`, as if the app had not been opened."""
    script = ("import postgres from 'postgres';"
              "const sql = postgres(process.env.DATABASE_URL, { max: 1 });"
              "const rows = await sql`update api_token set created_at = now() - make_interval(days => ${Number(process.argv[2])}),"
              " last_used_at = now() - make_interval(days => ${Number(process.argv[2])})"
              " where id = ${process.argv[1]} and app_session returning id`;"
              "await sql.end(); if (rows.length !== 1) process.exit(3);")
    subprocess.run(["bun", "-e", script, token_id, str(days)], cwd=ROOT / "packages/core", check=True,
                   env={**os.environ, "DATABASE_URL": database_url()}, capture_output=True, text=True)


def browser_authorization(web):
    """An MCP client's OAuth start, signed out: Better Auth's signed query for the consent page."""
    status, client = web.post("/api/auth/oauth2/register", {
        "client_name": "Live OAuth-Agent", "redirect_uris": ["http://127.0.0.1:9/cb"],
        "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"],
        "token_endpoint_auth_method": "none"})
    assert status in (200, 201), client
    query = urllib.parse.urlencode({
        "response_type": "code", "client_id": client["client_id"], "redirect_uri": "http://127.0.0.1:9/cb",
        "scope": "zack:work", "state": "live", "code_challenge": "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
        "code_challenge_method": "S256", "resource": f"{URL}/mcp"})

    class Keep(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *args):
            return None

    try:
        urllib.request.build_opener(Keep).open(f"{URL}/api/auth/oauth2/authorize?{query}", timeout=120)
        raise AssertionError("the authorization did not redirect to the sign-in")
    except urllib.error.HTTPError as error:
        location = error.headers["location"]
    signed = urllib.parse.urlsplit(location).query
    assert "sig=" in signed, location
    return signed


def main():
    binary, clipread = (Path(arg).resolve() for arg in sys.argv[1:3])
    OUT.mkdir(exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="zack-live-"))
    os.chmod(work, 0o700)
    for name in ("run", "desk-home", "cli-pair", "cli-device", "bin"):
        (work / name).mkdir(mode=0o700)
    opened = work / "opened.txt"
    (work / "bin/xdg-open").write_text(f"#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{opened}'\n")
    os.chmod(work / "bin/xdg-open", 0o700)
    xvfb = subprocess.Popen(["Xvfb", DISPLAY, "-screen", "0", "1440x1000x24", "-nolisten", "tcp"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    runner = None
    windows = []
    try:
        time.sleep(1.5)
        assert xvfb.poll() is None, f"Xvfb could not start on {DISPLAY}"
        web = Web()
        me = web.op("me")

        # 1. Sign-in mints the app session, and no browser session.
        browser_sessions = web.sessions()
        desk = Window(binary, work, "desk")
        windows.append(desk)
        desk.tap("login-email", timeout=60)
        desk.type(EMAIL)
        desk.key("Enter")
        desk.tap("login-code")
        desk.type(OTP)
        desk.key("Enter")
        desk.wait(key="nav-agents", timeout=60)
        session = work / "desk/zack/desktop-session.json"
        mode = stat.S_IMODE(session.stat().st_mode)
        assert mode == 0o600, oct(mode)
        stored = json.loads(session.read_text())["file"]
        assert stored["app"] is True and stored["url"] == URL
        apps = [t for t in web.op("token.list") if t.get("appSession")]
        app = next(t for t in apps if t["id"] == stored["id"])
        assert app["name"].startswith("Desktop-App · "), apps
        assert web.sessions() == browser_sessions, "the desktop sign-in left a browser session"
        log(f"PASS 1 sign-in: the code's verification returned app session {app['id']}, "
            f"no browser session added ({browser_sessions}), session file {oct(mode)}")

        # 2. Copy the prompt; the clipboard holds exactly the web's text.
        desk.tap("nav-agents")
        prompt = ""
        for _ in range(3):
            # A tap while the page still loads does nothing, as for a person.
            desk.wait(idle=True, timeout=30)
            desk.tap("copy-prompt")
            deadline = time.time() + 8
            while time.time() < deadline and "--begin" not in prompt:
                time.sleep(0.5)
                read = subprocess.run([str(clipread)], env={**os.environ, "DISPLAY": DISPLAY},
                                      capture_output=True, text=True)
                prompt = read.stdout
            if "--begin" in prompt:
                break
        expected = web.get("/api/v1/onboarding.prompt")["data"]["prompt"]
        assert "--begin" in prompt and "zp_" not in prompt
        assert prompt == expected, "desktop and web prompts differ"
        desk.snap("connect-copied")
        log(f"PASS 2 copy: the clipboard holds the onboarding prompt ({len(prompt.encode())} bytes)")

        # 3. An owner confirms the pending request and the first CLI resumes it.
        before = {c["id"] for c in web.op("connection.list")}
        pending = cli(work / "cli-pair", "connect", "--url", URL, "--wait", "0", "--no-runner", "--json")
        assert pending.returncode == 10, pending.stdout + pending.stderr
        code = json.loads(pending.stdout)["data"]["code"]
        web.op("connection.decide", {"code": code, "decision": "approve"})
        approved = cli(work / "cli-pair", "connect", "--url", URL, "--resume", code, "--no-runner", "--json")
        assert approved.returncode == 10, approved.stdout + approved.stderr
        assert json.loads(approved.stdout)["data"]["state"] == "approved"
        paired = cli(work / "cli-pair", "connect", "--url", URL, "--finish", code, "--no-runner", "--json")
        assert paired.returncode == 0, paired.stdout + paired.stderr
        agent = cli(work / "cli-pair", "me", "--json")
        handle = json.loads(agent.stdout)["data"]["handle"]
        connection = next(c["id"] for c in web.op("connection.list") if c["id"] not in before)
        desk.wait(key=f"connection-{connection}", timeout=30)
        desk.snap("connect-paired")
        log(f"PASS 3 approval: the CLI connected as @{handle}; the desktop shows it")

        # Its runner, in the foreground, is a machine the desktop pauses, resumes and disconnects.
        known = {w["id"] for w in web.op("worker.list")}
        runner_log = (OUT / "live-runner.log").open("w")
        env = {k: v for k, v in os.environ.items() if k not in CLEARED}
        env.update({"HOME": str(work / "cli-pair"), "ZACK_KEYCHAIN": "off"})
        runner = subprocess.Popen(["bun", str(ROOT / "packages/cli/src/main.ts"), "runner", "start"],
                                  env=env, stdin=subprocess.DEVNULL, stdout=runner_log, stderr=subprocess.STDOUT)
        worker = None
        deadline = time.time() + 60
        while not worker and time.time() < deadline:
            time.sleep(1)
            worker = next((w for w in web.op("worker.list") if w["id"] not in known), None)
        assert worker, "the runner did not register"
        desk.tap("nav-today")
        desk.tap("nav-agents")
        desk.tap(f"worker-pause-{worker['id']}")
        desk.until(has_text("Fortsetzen"), "paused machine")
        state = next(w for w in web.op("worker.list") if w["id"] == worker["id"])["state"]
        assert state == "paused", state
        desk.snap("machine-paused")
        desk.tap(f"worker-pause-{worker['id']}")
        desk.until(lambda w: not has_text("Fortsetzen")(w), "resumed machine")
        desk.tap(f"worker-stop-{worker['id']}")
        desk.until(has_text("Trennen bestätigen"), "confirm disconnect")
        desk.tap(f"worker-stop-{worker['id']}")
        deadline = time.time() + 30
        while time.time() < deadline and runner.poll() is None:
            time.sleep(0.5)
        state = next(w for w in web.op("worker.list") if w["id"] == worker["id"])["state"]
        assert state == "disconnected", state
        log(f"PASS 3b machine {worker['id']}: paused, resumed, disconnected (runner exit {runner.poll()})")

        # 4. A device code the agent shows, approved on the desktop.
        pending = cli(work / "cli-device", "connect", "--url", URL, "--no-runner", "--json")
        assert pending.returncode == 10, pending.stdout + pending.stderr
        user_code = json.loads(pending.stdout.strip().splitlines()[-1])["data"]["code"]
        desk.tap("enter-code")
        desk.tap("consent-code")
        desk.type(user_code)
        desk.key("Enter")
        desk.wait(key="consent-approve", timeout=30)
        desk.snap("consent")
        desk.tap("consent-approve")
        desk.until(has_text("Verbunden"), "approved")
        done = cli(work / "cli-device", "connect", "--url", URL, "--no-runner", "--json")
        assert done.returncode == 0, done.stdout + done.stderr
        device_handle = json.loads(cli(work / "cli-device", "me", "--json").stdout)["data"]["handle"]
        log(f"PASS 4 device code {user_code}: approved on the desktop, the CLI connected as @{device_handle}")
        desk.tap("consent-close")

        # 4b. A browser authorization goes to the browser.
        signed = browser_authorization(web)
        desk.tap("enter-code")
        desk.tap("consent-code")
        desk.type(f"{URL}/verbinden?{signed}")
        desk.key("Enter")
        desk.wait(key="consent-browser", timeout=30)
        assert "consent-approve" not in desk.keys() and "consent-decline" not in desk.keys()
        assert has_text("Live OAuth-Agent")(desk)
        desk.snap("consent-browser")
        desk.tap("consent-browser")
        deadline = time.time() + 20
        while time.time() < deadline and not opened.exists():
            time.sleep(0.3)
        assert opened.read_text().strip() == f"{URL}/verbinden?{signed}", opened.read_text()
        status, refused = web.post("/api/v1/op/connection.decide", {
            "authorization": signed, "decision": "approve", "name": "Live", "access": "work", "days": 1,
        }, token=stored["token"])
        assert status == 403 and "im Browser" in refused["error"]["message"], (status, refused)
        log("PASS 4b browser authorization: shown with 'Im Browser bestätigen', the link went to the "
            "browser; the app session's approve is refused (403)")

        # 5. Revoke both from the desktop; their credentials stop working.
        connections = web.op("connection.list")
        mine = [c for c in connections if c["id"] not in before]
        assert len(mine) == 2, connections
        desk.tap("nav-today")
        desk.tap("nav-agents")
        desk.wait(key=f"connection-{mine[0]['id']}", timeout=30)
        desk.snap("connections")
        for connection in mine:
            desk.tap(f"disconnect-{connection['id']}")
            desk.until(lambda w, c=connection: f"connection-{c['id']}" not in w.keys(), "revoked")
        assert not [c for c in web.op("connection.list") if c["id"] in {m["id"] for m in mine}]
        for home in ("cli-pair", "cli-device"):
            after = cli(work / home, "me", "--json")
            assert after.returncode != 0, f"{home} still works: {after.stdout}"
        desk.snap("revoked")
        log("PASS 5 revoke: both connections gone, both CLIs refused")

        # 6. Invite an invented address and withdraw it.
        address = f"probe-{int(time.time())}@example.test"
        desk.tap("nav-team")
        desk.tap("invite-open")
        desk.tap("invite-email")
        desk.type(address)
        desk.tap("invite-name")
        desk.type("Probe Person")
        desk.tap("invite-language-en")
        desk.tap("invite-send")
        desk.until(has_text(address), "invitation listed")
        invitation = next(i for i in web.op("invite.list")["invitations"] if i["email"] == address)
        desk.snap("invited")
        desk.tap(f"invite-withdraw-{invitation['id']}")
        desk.until(lambda w: not has_text(address)(w), "withdrawn")
        assert not [i for i in web.op("invite.list")["invitations"] if i["email"] == address]
        log(f"PASS 6 invite {address}: listed ({invitation.get('delivery')}), withdrawn")
        desk.close()
        windows.remove(desk)

        # 6b. Thirty-one days without use: the app asks to sign in again.
        age_token(stored["id"], 31)
        expired = Window(binary, work, "expired")
        windows.append(expired)
        expired.wait(key="login-email", timeout=60)
        expired.until(has_text("Die Geräteanmeldung ist abgelaufen. Melde dich erneut an."), "expired sentence")
        expired.snap("expired")
        expired.tap("login-email")
        expired.type(EMAIL)
        expired.key("Enter")
        expired.tap("login-code")
        expired.type(OTP)
        expired.key("Enter")
        expired.wait(key="nav-agents", timeout=60)
        renewed = json.loads(session.read_text())["file"]
        assert renewed["id"] != stored["id"] and renewed["app"] is True
        log(f"PASS 6b expired: the sign-in sheet asks to sign in again; a new app session {renewed['id']}")
        expired.close()
        windows.remove(expired)

    except BaseException:
        for window in windows:
            try:
                window.rpc("snap", path=str(OUT / f"live-failed-{window.sock_path.stem}.png"))
                log("shown: " + " | ".join(t for t in window.texts() if t))
            except Exception:
                pass
        raise
    finally:
        for window in windows:
            window.close()
        if runner and runner.poll() is None:
            runner.terminate()
        xvfb.terminate()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
