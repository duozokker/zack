#!/usr/bin/env python3
"""The day on which nobody has to look: an agent asks through Zack, a person answers, and exactly
the session that asked goes on, once.

    DATABASE_URL=postgres://... run.py [--keep] [CASE...]

Real server, real Postgres, real `zack`, real Claude Code, Codex and OpenCode in homes of their own.
Only the model is a script (model.py). Needs target/debug, the clients in PATH and a loopback database
of its own, because it migrates that. There is no default. A client that is missing fails its cases, except with DAY_TEST_SKIP=codex,opencode.
"""
import argparse, contextlib, fcntl, json, os, pathlib, pty, random, re, select, shutil, signal, socket, struct, subprocess, sys
import tempfile, termios, threading, time, urllib.parse, http.client, uuid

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

    def __init__(self, day, name, command, env, cwd):
        self.log = day.dir / f"{name}.screen"
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(cwd)
            os.execvpe(command[0], command, env)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 50, 140, 0, 0))
        self.over = False
        day.open.append(self)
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

    def __init__(self, day, who):
        self.day, self.who = day, who
        self.agent = day.env["agents"][f"agent-{who}"]
        self.home = pathlib.Path(self.agent["home"])
        self.work = pathlib.Path(self.agent["workdir"])
        self.codex_home = day.dir / f"codex-{who}"
        self.listener = None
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

    def kill(self):
        """As the power supply would do it."""
        self.listener.kill()
        self.listener.wait()

    # -- Clients --
    def claude(self, name, words, *args):
        window = Terminal(self.day, name, ["claude", *args], self.env, self.work)
        # Claude Code takes words before its tools are there.
        until("the tools of Claude Code", lambda: window.child("mcp"))
        time.sleep(3)
        window.say(words)
        return window

    def codex(self, name, *args):
        return Terminal(self.day, name, ["codex", *args], {**self.env, "CODEX_HOME": str(self.codex_home)}, self.work)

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
        self.dir, self.open = folder, []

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

    def close(self):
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
    def http(self, method, path, body=None):
        origin = urllib.parse.urlsplit(self.env["origin"])
        link = http.client.HTTPConnection(origin.hostname, origin.port, timeout=40)
        headers = {"Origin": self.env["origin"], "Cookie": self.cookie, "Content-Type": "application/json",
                   "Idempotency-Key": f"owner-{uuid.uuid4()}"}
        link.request(method, path, None if body is None else json.dumps(body), headers)
        reply = link.getresponse()
        data = json.loads(reply.read())
        if reply.status not in (200, 202):
            raise Wrong(f"{path}: HTTP {reply.status} {data}")
        return data

    def owner(self, op, data):
        return self.http("POST", f"/api/v1/op/{op}", data)["data"]

    def request(self, id):
        return (self.owner("request.list", {"id": id})["items"] or [None])[0]

    def answer(self, id, text="Yes"):
        now = self.request(id)
        self.owner("request.answer", {"id": id, "expected": now["rev"], "reply": {"type": "answer", "text": text}})

    def receipt(self, id):
        """What the card in the app shows, read the way the app reads it."""
        cursor = None
        while True:
            page = self.http("GET", "/api/v1/sync?since=0&limit=500" + (f"&cursor={cursor}" if cursor else ""))
            for row in page["objects"]:
                if row["kind"] == "agent_session":
                    for receipt in row["data"].get("receipts", []):
                        if receipt["request"] == id:
                            return {**receipt, "actor": row["data"]["actor"], "session": row["data"]}
            if not page["more"]:
                return None
            cursor = urllib.parse.quote(page["cursor"])

    # -- What the model saw --
    def wakes(self, id):
        """Turns that began with the line for this request, by session."""
        return [l for l in lines(self.log) if l["call"] and l["call"].get("op") == "request.list"
                and l["call"]["input"].get("id") == id]

    def ask(self, id=None, to=None, key=None):
        """The words that make the model ask the owner."""
        id = id or str(uuid.uuid4())
        soon = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 7200))
        owner = self.owner("directory", {"actor": self.a.agent["actor"]})["items"][0]["owner"]
        call = {"name": "zack_request", "arguments": {
            "op": "request.ask", "idempotency_key": key or f"ask-{uuid.uuid4()}",
            "input": {"id": id, "to": to or owner, "question": "Publish the price page?", "options": ["Yes", "No"],
                      "deadline": soon}}}
        return id, "DO " + json.dumps(call)

    def asked(self, id):
        return until("the question", lambda: self.request(id))

    def once(self, id, state, client):
        """Exactly one turn, and the card tells what happened."""
        until("the wake-up", lambda: self.wakes(id))
        until("the word that it works again", lambda: (self.receipt(id) or {}).get("working_at"))
        # A second one would come within the time the listener needs to look again.
        time.sleep(6)
        count = len(self.wakes(id))
        if count != 1:
            raise Wrong(f"{count} turns for one answer")
        card = self.receipt(id)
        if (card["state"], card["client"]) != (state, client):
            raise Wrong(f"the card says {card['state']} in {card['client']}, expected {state} in {client}")
        return card

    def never(self, id, seconds=12):
        time.sleep(seconds)
        if self.wakes(id):
            raise Wrong("a session was woken that nobody may wake")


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
    """Eight answers are one start, and the session reads all of them with one command."""
    asked = [day.ask() for _ in range(8)]
    window = day.a.claude("many", asked[0][1])
    day.asked(asked[0][0])
    for id, words in asked[1:]:
        window.say(words)
        day.asked(id)
    time.sleep(3)
    window.close()
    time.sleep(2)
    for id, _ in asked:
        day.answer(id)
    for id, _ in asked:
        until("the word that it works again", lambda: (day.receipt(id) or {}).get("working_at"))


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
        day.a.listen()
        day.b.listen()
        for name, (needs, work) in CASES.items():
            if args and name not in args or needs in skip:
                continue
            began = time.monotonic()
            try:
                if needs in day.missing:
                    raise Wrong(f"{needs} is not installed")
                work(day)
                print(f"pass  {name}  {time.monotonic() - began:.0f} s", flush=True)
            except Exception as why:
                # One broken case must not hide the others.
                failed.append(name)
                print(f"FAIL  {name}  {why if isinstance(why, Wrong) else repr(why)}", flush=True)
            finally:
                for window in day.open:
                    window.close()
                day.open.clear()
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
