#!/usr/bin/env python3
"""The day on which nobody has to look: an agent asks through Zack, a person answers, and exactly
the session that asked goes on, once.

    DATABASE_URL=postgres://... run.py [--keep] [CASE...]

Real server, real Postgres, real `zack`, real Claude Code, Codex and OpenCode in homes of their own.
Only the model is a script (model.py). Needs target/debug, the clients in PATH and a loopback database
of its own, because it migrates that. There is no default. A client that is missing fails its cases, except with DAY_TEST_SKIP=codex,opencode.
"""
import argparse, contextlib, fcntl, html, json, os, pathlib, pty, random, re, select, shutil, signal, socket, struct, subprocess, sys
import tempfile, termios, threading, time, urllib.parse, http.client, uuid
from concurrent.futures import ThreadPoolExecutor

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent
BIN = pathlib.Path(os.environ.get("ZACK_BIN_DIR", REPO / "target/debug")).resolve()
WAIT = float(os.environ.get("DAY_TEST_WAIT", "90"))
OFFLINE = {"HTTPS_PROXY": "http://127.0.0.1:9", "HTTP_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}
KEY = "sk-ant-mock-000000000000000000000000"
CASES = {}


def case(needs):
    def add(work):
        CASES[work.__name__] = (needs, work)
        return work
    return add


class Wrong(Exception):
    pass


def until(what, look, seconds=None):
    end = time.monotonic() + (seconds or WAIT)
    while True:
        found = look()
        if found:
            return found
        if time.monotonic() > end:
            raise Wrong(f"never came: {what}")
        time.sleep(0.25)


def lines(path):
    with contextlib.suppress(FileNotFoundError):
        return [json.loads(l) for l in path.read_text().splitlines() if l.endswith("}")]
    return []


class Terminal:
    """A client in a terminal of its own. `close` is what closing the window does."""

    def __init__(self, day, name, command, env, cwd, bucket=None):
        self.log = day.dir / f"{name}.screen"
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(cwd)
            os.execvpe(command[0], command, env)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 50, 140, 0, 0))
        self.over = False
        (day.open if bucket is None else bucket).append(self)
        threading.Thread(target=self.pump, daemon=True).start()

    def pump(self):
        with open(self.log, "ab", 0) as out:
            while not self.over:
                if not select.select([self.fd], [], [], 0.2)[0]:
                    continue
                try:
                    got = os.read(self.fd, 65536)
                except OSError:
                    return
                out.write(got)
                # Where is the cursor, and what are you?
                if b"\x1b[6n" in got:
                    os.write(self.fd, b"\x1b[1;1R")
                if b"\x1b[c" in got:
                    os.write(self.fd, b"\x1b[?1;2c")

    def text(self):
        raw = self.log.read_bytes().decode("utf8", "ignore")
        return re.sub(r"\x1b\[[0-9;?>=]*[a-zA-Z]|\x1b\][^\x07]*\x07", " ", raw)

    def child(self, word):
        """Whether a program below this one was started with that argument."""
        below = {self.pid}
        for _ in range(4):
            for entry in pathlib.Path("/proc").glob("[0-9]*"):
                with contextlib.suppress(OSError, IndexError):
                    if int((entry / "stat").read_text().rsplit(")", 1)[1].split()[1]) in below:
                        below.add(int(entry.name))
                        if word.encode() in (entry / "cmdline").read_bytes().split(b"\0"):
                            return True
        return False

    def say(self, text):
        os.write(self.fd, text.encode())
        time.sleep(1)
        os.write(self.fd, b"\r")

    def close(self):
        if self.over:
            return
        self.over = True
        with contextlib.suppress(ProcessLookupError):
            os.killpg(self.pid, signal.SIGHUP)
        end = time.monotonic() + 10
        while time.monotonic() < end:
            with contextlib.suppress(ChildProcessError):
                if os.waitpid(self.pid, os.WNOHANG)[0] == 0:
                    time.sleep(0.1)
                    continue
            break
        else:
            os.killpg(self.pid, signal.SIGKILL)
            os.waitpid(self.pid, 0)
        os.close(self.fd)


class Machine:
    """One home with one connection, one listener and its clients."""

    def __init__(self, day, who, agent=None, label=None):
        self.day, self.who = day, who
        self.label = label or f"agent-{who}"
        self.agent = agent or day.env["agents"][f"agent-{who}"]
        self.home = pathlib.Path(self.agent["home"])
        self.work = pathlib.Path(self.agent["workdir"])
        self.codex_home = day.dir / f"codex-{who}"
        self.listener = None
        self.open = []
        self.path = f"{day.tools}:{os.environ['PATH']}"
        # What a service manager hands on: next to nothing. The clients read the rest from their files.
        self.env = {"PATH": self.path, "HOME": str(self.home), "LANG": "C.UTF-8", "TERM": "xterm-256color",
                    "ZACK_HOME": self.agent["zack_home"], **OFFLINE}
        self.zack = {"command": str(BIN / "zack"), "args": ["mcp"], "env": {"ZACK_HOME": self.agent["zack_home"]}}
        self.claude_files()
        self.codex_files()
        self.opencode_files()

    def claude_files(self):
        known = {"hasTrustDialogAccepted": True, "hasCompletedProjectOnboarding": True}
        state = {"hasCompletedOnboarding": True, "theme": "dark", "projects": {str(self.work): known},
                 "customApiKeyResponses": {"approved": [KEY[-20:]], "rejected": []}, "mcpServers": {"zack": self.zack}}
        (self.home / ".claude.json").write_text(json.dumps(state))
        (self.home / ".claude").mkdir(exist_ok=True)
        (self.home / ".claude/settings.json").write_text(json.dumps({
            "permissions": {"allow": ["mcp__zack"], "defaultMode": "default"},
            "env": {"ANTHROPIC_BASE_URL": self.day.model, "ENABLE_TOOL_SEARCH": "false", "ANTHROPIC_API_KEY": KEY, "DISABLE_AUTOUPDATER": "1",
                    "DISABLE_TELEMETRY": "1", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", **OFFLINE}}))

    def codex_files(self):
        self.codex_home.mkdir(exist_ok=True)
        (self.codex_home / "config.toml").write_text(f'''model = "gpt-5.5"
model_provider = "mock"
approval_policy = "never"
sandbox_mode = "read-only"
[model_providers.mock]
name = "mock"
base_url = "{self.day.model}/v1"
wire_api = "responses"
[projects."{self.work}"]
trust_level = "trusted"
[tui]
screen_reader_detection_done = true
[mcp_servers.zack]
command = "{BIN / 'zack'}"
args = ["mcp"]
env = {{ ZACK_HOME = "{self.agent['zack_home']}" }}
default_tools_approval_mode = "approve"
[notice.model_migrations]
"gpt-5.5" = "gpt-6-sol"
''')

    def opencode_files(self):
        folder = self.home / ".config/opencode"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "opencode.json").write_text(json.dumps({
            "$schema": "https://opencode.ai/config.json", "model": "fixture/local",
            "provider": {"fixture": {"npm": "@ai-sdk/anthropic", "name": "fixture",
                                     "options": {"baseURL": f"{self.day.model}/v1", "apiKey": "local"},
                                     "models": {"local": {"name": "local"}}}},
            "mcp": {"zack": {"type": "local", "command": [self.zack["command"], "mcp"], "enabled": True,
                             "environment": self.zack["env"]}}}))

    # -- The listener --
    def listen(self):
        if self.listener and self.listener.poll() is None and self.status().get("online"):
            return
        log = open(self.day.dir / f"listener-{self.who}.log", "ab")
        self.listener = subprocess.Popen([str(BIN / "zack"), "daemon", "--foreground"], env=self.env, cwd=self.home,
                                         stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        until("the listener", lambda: self.status().get("online"))

    def status(self):
        path = pathlib.Path(self.agent["zack_home"]) / f"daemon-{self.agent['profile_id']}.sock"
        with contextlib.suppress(OSError, ValueError), socket.socket(socket.AF_UNIX) as line:
            line.settimeout(5)
            line.connect(str(path))
            line.sendall(b'{"type":"status"}\n')
            return json.loads(line.makefile().readline())
        return {}

    def stop(self):
        """Clean shutdown of the listener (e.g. laptop goes offline)."""
        if not self.listener:
            return
        if self.listener.poll() is None:
            self.listener.terminate()
            try:
                self.listener.wait(5)
            except subprocess.TimeoutExpired:
                self.listener.kill()
                self.listener.wait()
        self.listener = None

    def kill(self):
        """As the power supply would do it."""
        if not self.listener:
            return
        if self.listener.poll() is None:
            self.listener.kill()
            self.listener.wait()
        self.listener = None

    def close_open(self):
        for window in self.open:
            with contextlib.suppress(Exception):
                window.close()
        self.open.clear()

    # -- Clients --
    def claude(self, name, words, *args):
        window = Terminal(self.day, name, ["claude", *args], self.env, self.work, bucket=self.open)
        # Claude Code takes words before its tools are there.
        until("the tools of Claude Code", lambda: window.child("mcp"))
        time.sleep(3)
        window.say(words)
        return window

    def codex(self, name, *args):
        return Terminal(self.day, name, ["codex", *args], {**self.env, "CODEX_HOME": str(self.codex_home)},
                        self.work, bucket=self.open)

    def run(self, *command, **env):
        done = subprocess.run(command, env={**self.env, **env}, cwd=self.work, stdin=subprocess.DEVNULL,
                              capture_output=True, text=True, timeout=WAIT)
        if done.returncode:
            raise Wrong(f"{command[0]} ended with {done.returncode}: {(done.stdout + done.stderr)[-800:]}")
        return done.stdout


class Server:
    """An OpenCode server that somebody started for themselves, without the background service."""

    def __init__(self, day, agent, **env):
        with socket.socket() as free:
            free.bind(("127.0.0.1", 0))
            port = str(free.getsockname()[1])
        self.agent, self.url, self.password = agent, f"http://127.0.0.1:{port}", uuid.uuid4().hex
        log = open(day.dir / f"opencode-{port}.log", "ab")
        self.process = subprocess.Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", port],
                                        env={**agent.env, **env, "OPENCODE_PASSWORD": self.password}, cwd=agent.work,
                                        stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        day.open.append(self)

        def up():
            with contextlib.suppress(OSError):
                socket.create_connection(("127.0.0.1", int(port)), 1).close()
                return True

        until("the OpenCode server", up)

    def say(self, words):
        """A new session that is told this. Returns its id."""
        call = lambda path, body: self.agent.run("opencode", "--server", self.url, "api", "POST", path, "--data",
                                                 json.dumps(body), OPENCODE_PASSWORD=self.password)
        session = json.loads(call("/api/session", {"location": {"directory": str(self.agent.work)}}))["data"]["id"]
        call(f"/api/session/{session}/prompt", {"text": words})
        return session

    def close(self):
        if self.process.poll() is None:
            self.process.terminate()
            self.process.wait(10)


def schema():
    """Migrates an empty database, as the first start of a server does."""
    url = os.environ["DATABASE_URL"]
    env = {"PATH": "/usr/bin:/bin", "NO_COLOR": "1", "DATABASE_URL": url, "MIGRATIONS_DIR": str(REPO / "migrations"),
           "ZACK_WORKSPACE_ID": str(uuid.uuid4()), "ZACK_DEV_MODE": "1", "ZACK_BIND_ADDR": "127.0.0.1:0"}
    server = subprocess.Popen([str(BIN / "zack-server")], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    out = []
    timer = threading.Timer(60, server.kill)
    timer.start()
    for line in server.stdout:
        out.append(line)
        if "listening" in line:
            break
    timer.cancel()
    server.terminate()
    server.wait()
    return "".join(out)


class Day:
    def __init__(self, folder):
        self.dir, self.open, self.machines = folder, [], []

    def start(self):
        folder = self.dir
        self.log = folder / "model.jsonl"
        port = folder / "model.port"
        self.lab = None
        self.fake = subprocess.Popen([sys.executable, "-I", str(HERE / "model.py"), str(self.log), str(port)],
                                     start_new_session=True)
        until("the model", lambda: port.exists() and port.read_text().strip())
        self.model = f"http://127.0.0.1:{port.read_text().strip()}"
        # The clients by their plain names and nothing else, as in a normal PATH.
        self.tools = folder / "bin"
        self.tools.mkdir()
        self.missing = set()
        for name in ("claude", "codex", "opencode"):
            found = os.environ.get(f"DAY_TEST_{name.upper()}") or shutil.which(name)
            if found:
                (self.tools / name).symlink_to(os.path.realpath(found))
            else:
                self.missing.add(name)
        said = schema()
        lab = folder / "lab"
        started = subprocess.run([str(REPO / "scripts/lab-env.sh"), "start", str(lab)], stdout=subprocess.DEVNULL)
        if started.returncode:
            raise Wrong(f"The server did not start:\n{said[-2000:]}")
        self.lab = lab
        self.env = json.loads((self.lab / "env.json").read_text())
        self.cookie = json.loads((self.lab / ".operator/state.json").read_text())["cookie"]
        self.a, self.b = Machine(self, "a"), Machine(self, "b")
        self.owner_id = self.owner("directory", {"actor": self.a.agent["actor"]})["items"][0]["owner"]

    def connect(self, who, label=None):
        """Connect another isolated home via real `zack connect`, approved on the real page."""
        label = label or f"agent-{who}"
        home = self.dir / f"h-{who}"
        work = self.dir / f"w-{who}"
        zack_home = home / ".config/zack"
        for d in (home / ".claude", work, zack_home):
            d.mkdir(parents=True, exist_ok=True)
        env = {"PATH": f"{self.tools}:{os.environ['PATH']}", "HOME": str(home), "LANG": "C.UTF-8",
               "TERM": "xterm-256color", "ZACK_HOME": str(zack_home), **OFFLINE}
        out = self.dir / f"connect-{who}.log"
        with open(out, "wb") as log:
            child = subprocess.Popen(
                [str(BIN / "zack"), "connect", "--url", self.env["origin"], "--label", label, "--no-daemon"],
                stdin=subprocess.DEVNULL, stdout=log, stderr=log, env=env, cwd=home)
        found = until("the connect link", lambda: re.search(r"Open http://127\.0\.0\.1:\d+(/connect/\S+)\n", out.read_text())
                      or (child.poll() is not None and "EXITED"))
        if found == "EXITED":
            raise Wrong(f"zack connect ({who}) exited early:\n{out.read_text()}")
        path = found[1]
        _, _, page_raw = self.http_raw("GET", path)
        page = page_raw.decode("utf-8", "replace")
        csrf = html.unescape(re.search(r'name="csrf" value="([^"]*)"', page)[1])
        form = {"csrf": csrf, "action": "approve"}
        if 'name="code"' in page:
            cm = until("the connect code", lambda: re.search(r"(?m)^Code (\S+)\s*$", out.read_text()), seconds=5)
            form["code"] = cm[1]
        status, _, body = self.http_raw("POST", path, urllib.parse.urlencode(form), "application/x-www-form-urlencoded")
        if status == 200:
            back = re.search(r'href="(http://127\.0\.0\.1:\d+/zack\?[^"]+)"', body.decode("utf-8", "replace"))
            if not back:
                child.kill()
                raise Wrong(f"zack connect ({who}) had no loopback link (HTTP 200)")
            to = urllib.parse.urlsplit(html.unescape(back[1]))
            cb = http.client.HTTPConnection("127.0.0.1", to.port, timeout=20)
            try:
                cb.request("GET", f"{to.path}?{to.query}")
                cb.getresponse().read()
            finally:
                cb.close()
        elif status != 303:
            child.kill()
            raise Wrong(f"zack connect ({who}) approval failed: HTTP {status}")
        if child.wait(timeout=30) != 0:
            raise Wrong(f"zack connect ({who}) failed:\n{out.read_text()}")
        profiles = list((zack_home / "profiles").glob("*/profile.json"))
        if len(profiles) != 1:
            raise Wrong(f"zack connect ({who}): expected 1 profile, got {len(profiles)}")
        prof = json.loads(profiles[0].read_text())
        agent = {"home": str(home), "zack_home": str(zack_home), "profile_id": prof["profile_id"],
                 "actor": prof["actor_id"], "connection": prof["connection_id"], "workdir": str(work)}
        machine = Machine(self, who, agent=agent, label=label)
        self.machines.append(machine)
        return machine

    def check_model(self):
        """Self-check model.py: system/developer notes must neither hide a wake nor count as one."""
        origin = urllib.parse.urlsplit(self.model)
        tools = [{"name": "mcp__zack__zack_request", "input_schema": {"type": "object"}}]
        a, b = str(uuid.uuid4()), str(uuid.uuid4())

        def call(messages):
            before = len(lines(self.log))
            link = http.client.HTTPConnection(origin.hostname, origin.port, timeout=15)
            try:
                body = json.dumps({"model": "mock", "stream": True, "tools": tools, "messages": messages})
                link.request("POST", "/v1/messages", body, {"Content-Type": "application/json", "session-id": "check-model"})
                link.getresponse().read()
            finally:
                link.close()
            return lines(self.log)[before:][-1]

        # 1. Trailing system note after a two-request wake must still wake and read all answered requests.
        r1 = call([
            {"role": "user", "content": f"Zack: requests {a}, {b} changed. Read them with request.list."},
            {"role": "system", "content": "The following agent types are no longer available. This is ambient context."},
        ])
        if not r1.get("wake") or r1.get("call") != {"op": "request.list", "input": {"answered": True}}:
            raise Wrong(f"model self-check failed (system after wake): {r1}")
        # 2. Trailing developer note after tool_result must not look like a second wake.
        r2 = call([
            {"role": "user", "content": f"Zack: request {a} changed. Read it with request.list."},
            {"role": "assistant", "content": [{"type": "tool_use", "id": "t1", "name": "mcp__zack__zack_request", "input": {"op": "request.list", "input": {"id": a}}}]},
            {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": '{"state":"answered"}'}]},
            {"role": "developer", "content": "Ambient note after tool result"},
        ])
        if r2.get("wake") or r2.get("call"):
            raise Wrong(f"model self-check failed (developer after tool_result): {r2}")
        # 3. Wake text inside a system message alone must not count as a wake.
        r3 = call([{"role": "system", "content": f"Zack: request {a} changed. Read it with request.list."}])
        if r3.get("wake") or r3.get("call"):
            raise Wrong(f"model self-check failed (system-only wake): {r3}")
        # 4. System note after a completed turn must not trigger a wake.
        r4 = call([
            {"role": "user", "content": "Hello"},
            {"role": "assistant", "content": [{"type": "text", "text": "ok"}]},
            {"role": "system", "content": "Ambient note"},
        ])
        if r4.get("wake") or r4.get("call"):
            raise Wrong(f"model self-check failed (system after assistant): {r4}")

    def close(self):
        for m in [getattr(self, "a", None), getattr(self, "b", None), *self.machines]:
            if m:
                m.close_open()
                with contextlib.suppress(Exception):
                    m.stop()
        for terminal in self.open:
            with contextlib.suppress(Exception):
                terminal.close()
        # Everything that a client left behind has one of our homes in its environment.
        for entry in pathlib.Path("/proc").iterdir():
            if entry.name.isdigit() and int(entry.name) != os.getpid():
                with contextlib.suppress(OSError):
                    if f"={self.dir}/".encode() in (entry / "environ").read_bytes():
                        os.kill(int(entry.name), signal.SIGTERM)
        self.fake.kill()
        if self.lab:
            subprocess.run([str(REPO / "scripts/lab-env.sh"), "stop", str(self.lab)], check=False)

    # -- The owner, in the browser --
    def http_raw(self, method, path, body=None, content_type="application/json"):
        origin = urllib.parse.urlsplit(self.env["origin"])
        link = http.client.HTTPConnection(origin.hostname, origin.port, timeout=40)
        try:
            headers = {"Origin": self.env["origin"], "Cookie": self.cookie,
                       "Idempotency-Key": f"owner-{uuid.uuid4()}"}
            if body is not None:
                headers["Content-Type"] = content_type
            link.request(method, path, body, headers)
            reply = link.getresponse()
            return reply.status, {k.lower(): v for k, v in reply.getheaders()}, reply.read()
        finally:
            link.close()

    def http_page(self, path):
        cur = path
        for _ in range(4):
            status, headers, raw = self.http_raw("GET", cur)
            if status in (301, 302, 303, 307, 308) and headers.get("location"):
                loc = headers["location"]
                cur = loc if loc.startswith("/") else urllib.parse.urlsplit(loc).path
                continue
            return status, raw.decode("utf-8", "replace")
        return status, raw.decode("utf-8", "replace")

    def http(self, method, path, body=None):
        status, _, raw = self.http_raw(method, path, None if body is None else json.dumps(body))
        data = json.loads(raw)
        if status not in (200, 202):
            raise Wrong(f"{path}: HTTP {status} {data}")
        return data

    def owner_raw(self, op, data):
        status, _, raw = self.http_raw("POST", f"/api/v1/op/{op}", json.dumps(data))
        return status, json.loads(raw)

    def owner(self, op, data):
        return self.http("POST", f"/api/v1/op/{op}", data)["data"]

    def request(self, id):
        return (self.owner("request.list", {"id": id})["items"] or [None])[0]

    def answer(self, id, text="Yes"):
        now = self.request(id)
        return self.owner("request.answer", {"id": id, "expected": now["rev"], "reply": {"type": "answer", "text": text}})

    def receipts(self, id):
        """Every receipt for this request across agent_session rows, read the way the app reads it."""
        found, cursor = [], None
        while True:
            page = self.http("GET", "/api/v1/sync?since=0&limit=500" + (f"&cursor={cursor}" if cursor else ""))
            for row in page["objects"]:
                if row["kind"] == "agent_session":
                    for receipt in row["data"].get("receipts", []):
                        if receipt["request"] == id:
                            found.append({**receipt, "actor": row["data"]["actor"], "session": row["data"]})
            if not page["more"]:
                return found
            cursor = urllib.parse.quote(page["cursor"])

    def receipt(self, id):
        """What the card in the app shows, read the way the app reads it."""
        found = self.receipts(id)
        return found[0] if found else None

    # -- What the model saw --
    def wakes(self, id, since=0):
        """Turns that began with the line for this request, by session."""
        return [l for l in lines(self.log)[since:] if l["call"] and l["call"].get("op") == "request.list"
                and l["call"]["input"].get("id") == id]

    def starts(self, session, since=0):
        """Wake starts received by one session since log line `since`."""
        return [l for l in lines(self.log)[since:] if l.get("wake") and l.get("session") == session]

    def heard(self, text, since=0, session=None):
        """Tool results that contained `text` since log line `since`."""
        return [l for l in lines(self.log)[since:] if l.get("heard") and text in l["heard"]
                and (session is None or l.get("session") == session)]

    def ask(self, id=None, to=None, key=None, issue=None, deadline=None, fallback=None):
        """The words that make the model ask the owner."""
        id = id or str(uuid.uuid4())
        soon = deadline or time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 7200))
        payload = {"id": id, "to": to or self.owner_id, "question": "Publish the price page?",
                   "options": ["Yes", "No"], "deadline": soon}
        if issue:
            payload["issue"] = issue
        if fallback:
            payload["fallback"] = fallback
        call = {"name": "zack_request", "arguments": {
            "op": "request.ask", "idempotency_key": key or f"ask-{uuid.uuid4()}", "input": payload}}
        return id, "DO " + json.dumps(call)

    def asked(self, id):
        return until("the question", lambda: self.request(id))

    def once(self, id, state, client, since=0):
        """Exactly one turn, and the card tells what happened."""
        until("the wake-up", lambda: self.wakes(id, since=since))
        until("the word that it works again", lambda: (self.receipt(id) or {}).get("working_at"))
        # A second one would come within the time the listener needs to look again.
        time.sleep(6)
        count = len(self.wakes(id, since=since))
        if count != 1:
            raise Wrong(f"{count} turns for one answer")
        card = self.receipt(id)
        if (card["state"], card["client"]) != (state, client):
            raise Wrong(f"the card says {card['state']} in {card['client']}, expected {state} in {client}")
        return card

    def never(self, id, seconds=12, since=0, session=None):
        time.sleep(seconds)
        if self.wakes(id, since=since) or (session and self.starts(session, since=since)):
            raise Wrong("a session was woken that nobody may wake")


class Lane:
    """One isolated execution lane with its own Machine `a` and open terminal list."""

    def __init__(self, day, a, b):
        self.day, self.a, self.b, self.open = day, a, b, []

    def __getattr__(self, name):
        return getattr(self.day, name)

    def close_open(self):
        self.a.close_open()
        for window in self.open:
            with contextlib.suppress(Exception):
                window.close()
        self.open.clear()


@case("claude")
def claude_idle(day):
    """The window is open and quiet."""
    id, words = day.ask()
    day.a.claude("claude-idle", words)
    day.asked(id)
    time.sleep(3)
    day.answer(id)
    day.once(id, "delivered", "claude")


@case("claude")
def claude_busy(day):
    """The answer comes while the session works on something else."""
    id, words = day.ask()
    window = day.a.claude("claude-busy", words)
    day.asked(id)
    time.sleep(3)
    window.say("THINK 12")
    time.sleep(3)
    day.answer(id)
    day.once(id, "delivered", "claude")


@case("claude")
def claude_asks_in_its_window(day):
    """A permission that Claude Code asks for in its window is a card, as long as it stands there."""
    call = {"name": "Bash", "arguments": {"command": "touch /tmp/never", "description": "Touch a file"}}
    window = day.a.claude("claude-window", "DO " + json.dumps(call))

    def card():
        cards = day.owner("inbox.list", {})["items"]
        return next((c for c in cards if "needs a permission" in json.dumps(c)), None)

    found = until("the card", card)
    if "Nothing can be approved here." not in json.dumps(found):
        raise Wrong(f"the card says something else: {found}")
    with contextlib.suppress(Wrong):
        day.answer(found["id"])
        raise SystemError("a notice took an answer")
    os.write(window.fd, b"\x1b")
    until("the end of the card", lambda: not card())


@case("claude")
def claude_closed(day):
    """The window was closed long before the answer."""
    id, words = day.ask()
    window = day.a.claude("claude-closed", words)
    day.asked(id)
    time.sleep(3)
    window.close()
    time.sleep(2)
    day.answer(id)
    day.once(id, "resumed", "claude")


@contextlib.contextmanager
def rewritten(path, change):
    """Another content for a while."""
    old = path.read_text()
    path.write_text(change(old))
    try:
        yield
    finally:
        path.write_text(old)


def limits(day, client, loose, strict, start):
    """A session that may not write a file still may not after the wake, whatever the settings beside it allow. The same
    session without those limits can, so that the test proves something. `start` runs one to its end."""
    with loose:
        for name, args in (("free", None), ("strict", strict)):
            mark, before = day.dir / f"{client}-{name}.touched", len(lines(day.log))
            mark.unlink(missing_ok=True)
            id, words = day.ask()
            start(id, name, words, args)
            day.asked(id)
            day.answer(id, f"THEN touch {mark}")
            day.once(id, "resumed", client)
            if mark.exists() != (name == "free"):
                raise Wrong(f"the {name} session {'wrote' if mark.exists() else 'could not write'} a file")
    # What the strict session heard about its try.
    said = lines(day.log)[before:]
    tried = next((n for n, l in enumerate(said) if l["call"] and str(mark) in json.dumps(l["call"])), None)
    if tried is None:
        return ""  # Its tool was not even there.
    return next((l["heard"] for l in said[tried + 1:] if l["heard"]), "")


@case("claude")
def claude_keeps_its_limits(day):
    settings = day.a.home / ".claude/settings.json"
    free = lambda old: json.dumps({**json.loads(old), "skipDangerousModePermissionPrompt": True, "permissions": {
        "allow": ["mcp__zack"], "defaultMode": "bypassPermissions"}})

    def start(id, name, words, args):
        window = day.a.claude(f"limits-{name}", words, *(args or []))
        day.asked(id)
        time.sleep(3)
        window.close()
        time.sleep(2)

    limits(day, "claude", rewritten(settings, free), ["--permission-mode", "manual"], start)
    # The mode allows everything, and the tool is off.
    limits(day, "claude", rewritten(settings, free), ["--disallowedTools", "Bash"], start)


@case("claude")
def claude_unknown_limits(day):
    """Rules that changed since, or that Zack does not know: nobody is started, and the card says so."""
    rules = day.dir / "rules.json"
    rules.write_text(json.dumps({"permissions": {"deny": ["Bash"]}}))
    id, words = day.ask()
    window = day.a.claude("unknown-limits", words, "--settings", str(rules))
    day.asked(id)
    time.sleep(3)
    window.close()
    rules.write_text("{}")
    day.answer(id)
    until("the card", lambda: (day.receipt(id) or {}).get("state") == "open_session")
    day.never(id)
    # The person opens it, and the answer is there.
    session = next(l["session"] for l in lines(day.log) if id in l["said"])
    window = Terminal(day, "unknown-opened", ["claude", "--resume", session], day.a.env, day.a.work)
    until("the word that it works again", lambda: (day.receipt(id) or {}).get("working_at"))


@case("claude")
def many_answers(day):
    """Eight answers are one start, and the session reads all of them once."""
    asked = [day.ask() for _ in range(8)]
    window = day.a.claude("many", asked[0][1])
    day.asked(asked[0][0])
    session = next(l["session"] for l in lines(day.log) if asked[0][0] in l["said"] and l["session"])
    for id, words in asked[1:]:
        window.say(words)
        day.asked(id)
    time.sleep(3)
    window.close()
    time.sleep(2)
    before = len(lines(day.log))
    tokens = []
    for i, (id, _) in enumerate(asked):
        tok = f"ANS_MANY_{i}_{uuid.uuid4().hex[:6]}"
        tokens.append((id, tok))
        day.answer(id, tok)
    for id, _ in asked:
        until("the word that it works again", lambda id=id: (day.receipt(id) or {}).get("working_at"))
    time.sleep(6)
    starts = day.starts(session, since=before)
    if len(starts) != 1:
        raise Wrong(f"expected 1 start for 8 answers, saw {len(starts)}")
    for id, tok in tokens:
        seen = day.heard(tok, since=before, session=session)
        if len(seen) != 1:
            raise Wrong(f"answer {tok} for {id} read {len(seen)} times, expected 1")


@case("claude")
def two_answers(day):
    """Two answers at once for one session are one start, and each answer is read once."""
    id1, w1 = day.ask()
    id2, w2 = day.ask()
    window = day.a.claude("two-answers", w1)
    day.asked(id1)
    session = next(l["session"] for l in lines(day.log) if id1 in l["said"] and l["session"])
    window.say(w2)
    day.asked(id2)
    time.sleep(3)
    window.close()
    time.sleep(2)
    before = len(lines(day.log))
    ans1, ans2 = f"ANS_TWO1_{uuid.uuid4().hex[:8]}", f"ANS_TWO2_{uuid.uuid4().hex[:8]}"
    barrier, errs = threading.Barrier(2), []

    def send(rid, text):
        try:
            barrier.wait(5)
            day.answer(rid, text)
        except Exception as e:
            errs.append(e)

    threads = [threading.Thread(target=send, args=(id1, ans1)), threading.Thread(target=send, args=(id2, ans2))]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    if errs:
        raise Wrong(f"concurrent answers failed: {errs}")
    for rid in (id1, id2):
        until("the word that it works again", lambda rid=rid: (day.receipt(rid) or {}).get("working_at"))
    time.sleep(6)
    starts = day.starts(session, since=before)
    if len(starts) != 1:
        raise Wrong(f"expected 1 start for two simultaneous answers, saw {len(starts)}")
    for rid, tok in ((id1, ans1), (id2, ans2)):
        seen = day.heard(tok, since=before, session=session)
        if len(seen) != 1:
            raise Wrong(f"answer {tok} for {rid} read {len(seen)} times, expected 1")
        card = day.receipt(rid)
        if (card["state"], card["client"]) != ("resumed", "claude"):
            raise Wrong(f"card for {rid} says {card['state']} in {card['client']}, expected resumed in claude")


@case("claude")
def claude_hosted(day):
    """A hosted/SDK runner (`claude -p`) is never resumed behind its host and gets one honest card."""
    id, words = day.ask()
    sid = str(uuid.uuid4())
    day.a.run("claude", "-p", words, "--session-id", sid, "--permission-mode", "bypassPermissions")
    day.asked(id)
    before = len(lines(day.log))
    day.answer(id, f"ANS_HOSTED_{uuid.uuid4().hex[:8]}")
    card = until("the open_session card", lambda: (c := day.receipt(id)) and c["state"] == "open_session" and c)
    day.never(id, seconds=8, since=before, session=sid)
    all_cards = day.receipts(id)
    if len(all_cards) != 1:
        raise Wrong(f"expected 1 card receipt, saw {len(all_cards)}: {all_cards}")
    if card.get("why") != "hosted" or card.get("working_at"):
        raise Wrong(f"unexpected hosted card receipt: {card}")


@case("claude")
def two_agents(day):
    """Two distinct agents ask and are answered together: each wakes once with its own answer."""
    peer = day.connect(f"p{uuid.uuid4().hex[:5]}")
    try:
        peer.listen()
        id1, w1 = day.ask()
        id2, w2 = day.ask()
        win1 = day.a.claude("two-agents-1", w1)
        win2 = peer.claude("two-agents-2", w2)
        day.asked(id1)
        day.asked(id2)
        s1 = next(l["session"] for l in lines(day.log) if id1 in l["said"] and l["session"])
        s2 = next(l["session"] for l in lines(day.log) if id2 in l["said"] and l["session"])
        time.sleep(3)
        win1.close()
        win2.close()
        time.sleep(2)
        before = len(lines(day.log))
        ans1, ans2 = f"ANS_AG1_{uuid.uuid4().hex[:8]}", f"ANS_AG2_{uuid.uuid4().hex[:8]}"
        barrier, errs = threading.Barrier(2), []

        def send(rid, text):
            try:
                barrier.wait(5)
                day.answer(rid, text)
            except Exception as e:
                errs.append(e)

        threads = [threading.Thread(target=send, args=(id1, ans1)), threading.Thread(target=send, args=(id2, ans2))]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        if errs:
            raise Wrong(f"concurrent answers failed: {errs}")
        c1 = day.once(id1, "resumed", "claude", since=before)
        c2 = day.once(id2, "resumed", "claude", since=before)
        if c1["actor"] != day.a.agent["actor"] or c2["actor"] != peer.agent["actor"]:
            raise Wrong(f"wrong actor on receipts: {c1['actor']} / {c2['actor']}")
        if not day.heard(ans1, since=before, session=s1) or not day.heard(ans2, since=before, session=s2):
            raise Wrong("an agent did not read its own answer")
        if day.heard(ans2, since=before, session=s1) or day.heard(ans1, since=before, session=s2):
            raise Wrong("cross-agent answer leak between sessions")
    finally:
        peer.close_open()
        peer.stop()


@case("claude")
def offline_machine(day):
    """Machine goes offline while owner answers and workspace activity moves on; catches up once on return."""
    id, words = day.ask()
    window = day.a.claude("offline", words)
    day.asked(id)
    session = next(l["session"] for l in lines(day.log) if id in l["said"] and l["session"])
    time.sleep(3)
    window.close()
    time.sleep(2)
    day.a.stop()
    try:
        before = len(lines(day.log))
        ans = f"ANS_OFFLINE_{uuid.uuid4().hex[:8]}"
        day.answer(id, ans)
        for i in range(8):
            day.owner("issue.create", {"id": str(uuid.uuid4()), "fields": {"title": f"Offline gap {i}"}, "mode": "commit"})
        time.sleep(2)
        day.a.listen()
        day.once(id, "resumed", "claude", since=before)
        if not day.heard(ans, since=before, session=session):
            raise Wrong(f"offline machine woke without reading {ans}")
    finally:
        day.a.listen()


@case("claude")
def second_machine(day):
    """Another machine signed in as the same agent stays quiet while the asking machine resumes once."""
    twin = day.connect(f"t{uuid.uuid4().hex[:5]}", label=day.a.label)
    if twin.agent["actor"] != day.a.agent["actor"]:
        raise Wrong(f"second machine got a different actor: {twin.agent['actor']} != {day.a.agent['actor']}")
    try:
        twin.listen()
        ping = f"HELLO_TWIN_{uuid.uuid4().hex[:8]}"
        other = twin.claude("second-other", ping)
        other_sid = until("the idle session on machine 2",
                          lambda: next((l["session"] for l in reversed(lines(day.log)) if ping in l["said"] and l["session"]), None))
        id, words = day.ask()
        asker = day.a.claude("second-asker", words)
        day.asked(id)
        asker_sid = next(l["session"] for l in lines(day.log) if id in l["said"] and l["session"])
        time.sleep(3)
        asker.close()
        time.sleep(2)
        before = len(lines(day.log))
        ans = f"ANS_SECOND_{uuid.uuid4().hex[:8]}"
        day.answer(id, ans)
        day.once(id, "resumed", "claude", since=before)
        if not day.heard(ans, since=before, session=asker_sid):
            raise Wrong(f"asking session {asker_sid} did not read {ans}")
        if day.starts(other_sid, since=before) or id in other.text():
            raise Wrong("the second machine with the same agent was woken")
    finally:
        twin.close_open()
        twin.stop()


@case("claude")
def changed_answer(day):
    """Answers are final (second answer and stop return 409 invalid_transition); changed mind is a comment."""
    issue_id = str(uuid.uuid4())
    day.owner("issue.create", {"id": issue_id, "fields": {"title": "Deploy region decision"}, "mode": "commit"})
    id, words = day.ask(issue=issue_id)
    window = day.a.claude("changed", words)
    day.asked(id)
    session = next(l["session"] for l in lines(day.log) if id in l["said"] and l["session"])
    time.sleep(3)
    window.close()
    time.sleep(2)
    day.a.stop()
    try:
        before = len(lines(day.log))
        ans_final = f"ANS_FINAL_{uuid.uuid4().hex[:8]}"
        ans_rejected = f"ANS_REJECTED_{uuid.uuid4().hex[:8]}"
        answered = day.answer(id, ans_final)
        st_edit, body_edit = day.owner_raw(
            "request.answer", {"id": id, "expected": answered["rev"], "reply": {"type": "answer", "text": ans_rejected}}
        )
        st_stop, body_stop = day.owner_raw(
            "request.stop", {"id": id, "expected": answered["rev"], "reason": "Withdraw answer"}
        )
        if st_edit != 409 or body_edit.get("error", {}).get("code") != "invalid_transition":
            raise Wrong(f"second answer was not refused with 409 invalid_transition: HTTP {st_edit} {body_edit}")
        if st_stop != 409 or body_stop.get("error", {}).get("code") != "invalid_transition":
            raise Wrong(f"stop on answered ask was not refused with 409 invalid_transition: HTTP {st_stop} {body_stop}")
        note = f"Changed mind: use eu-central-1 ({uuid.uuid4().hex[:8]})"
        day.owner("issue.comment", {"id": str(uuid.uuid4()), "issue": issue_id, "body": note})
        issue_after = day.owner("issue.get", {"ref": f"issue:{issue_id}"})
        if note not in json.dumps(issue_after):
            raise Wrong("changed-mind comment was not stored on the linked issue")
        day.a.listen()
        day.once(id, "resumed", "claude", since=before)
        if not day.heard(ans_final, since=before, session=session):
            raise Wrong(f"session did not read original final answer {ans_final}")
        if day.heard(ans_rejected, since=before):
            raise Wrong(f"rejected answer {ans_rejected} leaked to session")
    finally:
        day.a.listen()


@case("claude")
def late_answer(day):
    """After deadline passes and the agent reads the fallback, a late answer does not wake it and the card says so."""
    # Start Claude first so startup time cannot push a short deadline into the past.
    window = day.a.claude("late-answer", f"READY_LATE_{uuid.uuid4().hex[:6]}")
    time.sleep(2)
    due = time.time() + 6
    soon = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(due))
    id, words = day.ask(deadline=soon, fallback="Keep default timeout")
    window.say(words)
    day.asked(id)
    session = next(l["session"] for l in lines(day.log) if id in l["said"] and l["session"])
    time.sleep(max(1.0, due - time.time() + 2.0))
    read_call = {"name": "zack_request", "arguments": {"op": "request.list", "input": {"id": id}}}
    window.say("DO " + json.dumps(read_call))
    until("the fallback receipt", lambda: (day.receipt(id) or {}).get("fallback") is True)
    before = len(lines(day.log))
    day.answer(id, f"ANS_LATE_{uuid.uuid4().hex[:8]}")
    day.never(id, seconds=8, since=before, session=session)
    if (day.request(id) or {}).get("state") != "answered":
        raise Wrong(f"late answer state was {(day.request(id) or {}).get('state')}, expected answered")
    if not (day.receipt(id) or {}).get("fallback"):
        raise Wrong(f"fallback receipt disappeared after late answer: {day.receipt(id)}")
    status, page = day.http_page(f"/requests/{id}")
    if status != 200 or "This answer came too late" not in page:
        raise Wrong(f"card page did not state answer came too late (HTTP {status})")


@case("claude")
def asked_again_by_another(day):
    """A second session sends the same question under the same key. The first one still gets the answer, and only once."""
    id, words = day.ask(key=f"same-{uuid.uuid4()}")
    first = day.a.claude("again-first", words)
    day.asked(id)
    second = day.a.claude("again-second", words)
    time.sleep(6)
    first.close()
    time.sleep(2)
    day.answer(id)
    day.once(id, "resumed", "claude")
    third = day.a.claude("again-third", words)
    time.sleep(6)
    third.close()
    second.close()
    time.sleep(8)
    if len(day.wakes(id)) != 1:
        raise Wrong("whoever asked again was started too")


@case("claude")
def claude_withdrawn(day):
    """The owner takes the question back. There is no answer, so nobody goes on."""
    id, words = day.ask()
    window = day.a.claude("claude-withdrawn", words)
    day.asked(id)
    time.sleep(3)
    window.close()
    time.sleep(2)
    day.owner("request.stop", {"id": id, "expected": day.request(id)["rev"], "reason": "Not needed any more"})
    day.never(id)
    if day.receipt(id):
        raise Wrong("the card says something about a session that got no answer")


@case("claude")
def two_sessions(day):
    """Two sessions of one connection. One is closed, and only that one asked."""
    other = day.a.claude("two-other", "Hello")
    id, words = day.ask()
    window = day.a.claude("two-asker", words)
    day.asked(id)
    time.sleep(3)
    window.close()
    time.sleep(2)
    day.answer(id)
    day.once(id, "resumed", "claude")
    if id in other.text():
        raise Wrong("the other window got the answer")


@case("claude")
def after_clear(day):
    """After /clear the window shows another session. The one that asked is closed."""
    id, words = day.ask()
    window = day.a.claude("clear", words)
    day.asked(id)
    time.sleep(3)
    window.say("/clear")
    time.sleep(3)
    window.say("Hello")
    time.sleep(3)
    day.answer(id)
    day.once(id, "resumed", "claude")


@case("claude")
def listener_killed(day):
    """The listener dies on the way, wherever that is. Nothing is lost, and nothing happens twice."""
    seed = os.environ.get("ZACK_SEED") or str(os.getpid())
    print(f"      ZACK_SEED={seed}", flush=True)
    dice = random.Random(seed)
    for delay in (dice.uniform(0.2, 1.4), dice.uniform(1.4, 2.2), dice.uniform(2.2, 5)):
        id, words = day.ask()
        window = day.a.claude(f"killed-{delay:.2f}", words)
        day.asked(id)
        time.sleep(3)
        window.close()
        time.sleep(1)
        day.answer(id)
        time.sleep(delay)
        day.a.kill()
        time.sleep(1)
        day.a.listen()
        day.once(id, "resumed", "claude")


@case("codex")
def codex_with_daemon(day):
    """The Codex terminal uses its own background process."""
    id, words = day.ask()
    day.a.codex("codex-daemon", words)
    day.asked(id)
    time.sleep(3)
    day.answer(id)
    day.once(id, "delivered", "codex")


@case("codex")
def codex_without_daemon(day):
    id, words = day.ask()
    day.b.run("codex", "exec", "--skip-git-repo-check", words, CODEX_HOME=str(day.b.codex_home))
    day.asked(id)
    day.answer(id)
    day.once(id, "resumed", "codex")


@case("codex")
def codex_keeps_its_limits(day):
    free = lambda old: old.replace('sandbox_mode = "read-only"', 'sandbox_mode = "danger-full-access"')
    start = lambda id, name, words, args: day.b.run("codex", "exec", "--skip-git-repo-check", *(args or []), words,
                                                CODEX_HOME=str(day.b.codex_home))
    heard = limits(day, "codex", rewritten(day.b.codex_home / "config.toml", free), ["--sandbox", "read-only"], start)
    # A sandbox that does not start writes nothing either, and that proves nothing.
    if "bwrap:" in heard:
        raise Wrong(f"sandbox did not start: {heard}")
    if "Read-only file system" not in heard:
        raise Wrong(f"nobody refused the write: {heard}")


@case("codex")
def codex_unknown_limits(day):
    """Codex notes its sandbox and nothing else. Whoever switched off a tool gets a card, on both ways, and no file."""
    home = day.b.codex_home
    (home / "strict.config.toml").write_text("[features]\nshell_tool = false\n")
    free = lambda old: old.replace('sandbox_mode = "read-only"', 'sandbox_mode = "danger-full-access"')
    ways = {"disable": ["--disable", "shell_tool"], "config": ["-c", "features.shell_tool=false"], "profile": ["-p", "strict"]}
    codex = lambda *words: day.b.run("codex", *words, CODEX_HOME=str(home))
    asked = []

    def ask(name, args):
        id, words = day.ask()
        codex("exec", "--skip-git-repo-check", *args, words)
        day.asked(id)
        asked.append((id, day.dir / f"codex-{name}.touched"))

    with rewritten(home / "config.toml", free):
        for name, args in ways.items():
            ask(name, args)
        for id, mark in asked:
            day.answer(id, f"THEN touch {mark}")
        # The background process would take the next ones over, with its own settings.
        codex("app-server", "daemon", "start")
        try:
            for name, args in ways.items():
                ask(f"queue-{name}", args)
            for id, mark in asked[len(ways):]:
                day.answer(id, f"THEN touch {mark}")
            for id, _ in asked:
                until("the card", lambda: (day.receipt(id) or {}).get("state") == "open_session")
            day.never(asked[-1][0])
        finally:
            codex("app-server", "daemon", "stop")
    for id, mark in asked:
        if day.wakes(id) or mark.exists():
            raise Wrong(f"{mark.stem} was started without its limits")
        if (day.receipt(id) or {}).get("why") != "settings":
            raise Wrong(f"the card does not say why: {day.receipt(id)}")


@case("opencode")
def opencode_keeps_its_limits(day):
    config = day.b.home / ".config/opencode/opencode.json"
    strict = day.dir / "strict-opencode.json"
    rules = {"*": "deny", "zack*": "allow", "execute": "allow"}
    strict.write_text(json.dumps({**json.loads(config.read_text()), "permission": rules}))

    def start(id, name, words, args):
        server = Server(day, day.b, **(args or {}))
        server.say(words)
        day.asked(id)
        time.sleep(3)
        server.close()
        time.sleep(2)

    limits(day, "opencode", contextlib.nullcontext(), {"OPENCODE_CONFIG": str(strict)}, start)


@case("opencode")
def opencode_own_server(day):
    """The session is in a server of its own, with its own port and password."""
    id, words = day.ask()
    Server(day, day.b).say(words)
    day.asked(id)
    time.sleep(3)
    day.answer(id)
    day.once(id, "delivered", "opencode")


@case("opencode")
def opencode_stopped(day):
    """That server ended long before the answer, and there is no background service."""
    id, words = day.ask()
    server = Server(day, day.b)
    server.say(words)
    day.asked(id)
    time.sleep(3)
    server.close()
    time.sleep(2)
    day.answer(id)
    day.once(id, "resumed", "opencode")
    if day.b.run("opencode", "service", "status").strip() != "stopped":
        raise Wrong("Zack started a background service that nobody asked for")


@case("opencode")
def opencode(day):
    """OpenCode's own server holds the session."""
    # The usual port can belong to somebody else on this computer.
    with socket.socket() as free:
        free.bind(("127.0.0.1", 0))
        port = free.getsockname()[1]
    day.a.run("opencode", "service", "set", "port", str(port))
    day.a.run("opencode", "service", "start")
    session = json.loads(day.a.run("opencode", "api", "POST", "/api/session", "--data", "{}"))
    session = (session.get("data") or session)["id"]
    id, words = day.ask()
    body = json.dumps({"text": words})
    day.a.run("opencode", "api", "POST", f"/api/session/{session}/prompt", "--data", body)
    day.asked(id)
    time.sleep(3)
    day.answer(id)
    day.once(id, "delivered", "opencode")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--keep", action="store_true", help="keep the folder with all logs")
    parser.add_argument("cases", nargs="*", metavar="CASE", help=", ".join(CASES))
    options = parser.parse_args()
    if unknown := set(options.cases) - set(CASES):
        parser.error(f"unknown: {', '.join(sorted(unknown))}")
    if not os.environ.get("DATABASE_URL"):
        parser.error("DATABASE_URL must name a database of its own. This migrates it.")
    args = options.cases
    skip = set(filter(None, os.environ.get("DAY_TEST_SKIP", "").split(",")))
    folder = pathlib.Path(tempfile.mkdtemp(prefix="zack-day-"))
    day, failed = None, []
    # Whoever stops this early leaves nothing running either.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    try:
        day = Day(folder)
        day.start()
        day.check_model()
        day.a.listen()
        day.b.listen()
        todo = [(name, needs, work) for name, (needs, work) in CASES.items()
                if (not args or name in args) and needs not in skip]
        claude_todo = [item for item in todo if item[1] == "claude"]
        other_todo = [item for item in todo if item[1] != "claude"]
        print_lock = threading.Lock()

        def run_one(lane, name, needs, work):
            began = time.monotonic()
            try:
                if needs in day.missing:
                    raise Wrong(f"{needs} is not installed")
                work(lane)
                with print_lock:
                    print(f"pass  {name}  {time.monotonic() - began:.0f} s", flush=True)
            except Exception as why:
                # One broken case must not hide the others.
                with print_lock:
                    failed.append(name)
                    print(f"FAIL  {name}  {why if isinstance(why, Wrong) else repr(why)}", flush=True)
            finally:
                lane.close_open()

        # Run independent Claude cases across isolated lanes in parallel so day (claude) stays well under 10 minutes.
        if claude_todo:
            # Schedule slowest cases first so parallel lanes balance cleanly.
            slow = ("claude_asks_in_its_window", "claude_keeps_its_limits", "listener_killed",
                    "asked_again_by_another", "after_clear", "claude_busy", "many_answers")
            order = {n: i for i, n in enumerate(slow)}
            claude_todo.sort(key=lambda item: order.get(item[0], len(slow)))
            width = min(3, len(claude_todo))
            extra = [day.connect(f"l{i}") for i in range(1, width)]
            for m in extra:
                m.listen()
            lanes = [Lane(day, day.a, day.b), *(Lane(day, m, day.b) for m in extra)]
            buckets = [claude_todo[i::width] for i in range(width)]

            def drain(lane, items):
                for name, needs, work in items:
                    run_one(lane, name, needs, work)

            try:
                with ThreadPoolExecutor(max_workers=width) as pool:
                    futs = [pool.submit(drain, lane, items) for lane, items in zip(lanes, buckets)]
                    for f in futs:
                        f.result()
            finally:
                for m in extra:
                    m.stop()

        if other_todo:
            lane = Lane(day, day.a, day.b)
            for name, needs, work in other_todo:
                run_one(lane, name, needs, work)
    finally:
        if day:
            day.close()
        if failed or options.keep:
            print(f"Everything about it is in {folder}")
        else:
            shutil.rmtree(folder, ignore_errors=True)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
