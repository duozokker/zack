#!/usr/bin/env python3
"""The day test on Windows: the real zack.exe with one real client, a scripted model and no account.

    windows.py claude|codex|opencode OUT TOOLS ZACK

run.py needs a lab, which is made for Unix. Here a few lines stand in for the server. OUT gets the logs, TOOLS is where
npm put the clients. Exits with 1 if a case fails.
"""
import contextlib, ctypes, json, os, pathlib, re, sqlite3, subprocess, sys, threading, time, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from winpty import PtyProcess

HERE = pathlib.Path(__file__).resolve().parent
CLIENT = sys.argv[1]
OUT, TOOLS, ZACK = (pathlib.Path(a).resolve() for a in sys.argv[2:5])
# Many a person has a space and an umlaut in their name.
HOME, WORK = OUT / f"Jörg {CLIENT}", OUT / f"Jörg {CLIENT}" / "my work"
KEY = "sk-ant-mock-000000000000000000000000"
OFFLINE = {"HTTPS_PROXY": "http://127.0.0.1:9", "HTTP_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}
NO_WINDOW, OWN_GROUP = 0x08000000, 0x200


class Wrong(Exception):
    pass


class Skipped(Exception):
    pass


def until(what, look, seconds=60):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        with contextlib.suppress(OSError, ValueError):
            found = look()
            if found:
                return found
        time.sleep(0.25)
    raise Wrong(f"never came: {what}")


# ---- The server ----
def ident(n):
    return str(uuid.UUID(int=n))


class Server:
    def __init__(self):
        self.lock, self.news = threading.Lock(), threading.Condition()
        self.asked, self.signals, self.receipts, self.online = {}, [], [], 0
        stand_in = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_):
                pass

            def do_GET(self):
                if self.path == "/api/v1/stream":
                    return stand_in.stream(self)
                self.say(404, {"error": {"code": "not_found", "message": "not_found", "next_step": "none"}})

            def do_POST(self):
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                status, reply = stand_in.reply(self.path, body)
                with stand_in.lock, open(OUT / f"server-{CLIENT}.jsonl", "a", encoding="utf8") as out:
                    shown = "sign-in" if self.path.startswith("/oauth") else body.decode("utf8")
                    out.write(json.dumps({"at": round(time.time(), 2), "path": self.path, "status": status, "input": shown}) + "\n")
                self.say(status, reply)

            def say(self, status, reply):
                data = json.dumps(reply).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

        self.http = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        # A client that ends in the middle of a call is part of the test.
        self.http.handle_error = lambda *_: None
        self.origin = f"http://127.0.0.1:{self.http.server_port}"
        threading.Thread(target=self.http.serve_forever, daemon=True).start()

    def reply(self, path, body):
        if path == "/oauth/device/code":
            return 200, {"device_code": "dc", "user_code": "BCDF-1234", "interval": 1, "expires_in": 600,
                         "verification_uri_complete": f"{self.origin}/connect/BCDF-1234"}
        if path == "/oauth/token":
            return 200, {"access_token": f"at-{uuid.uuid4()}", "refresh_token": f"rt-{uuid.uuid4()}", "token_type": "Bearer",
                         "expires_in": 900, "connection_id": ident(3), "actor_id": ident(2), "workspace_id": ident(1)}
        op = path.removeprefix("/api/v1/op/")
        try:
            data = getattr(self, op.replace(".", "_"))(json.loads(body or b"{}"))
        except AttributeError:
            return 404, {"error": {"code": "not_found", "message": "not_found", "next_step": "none"}}
        return 200, {"data": data, "seq": str(len(self.signals) + 5)}

    def prime(self, _):
        return {"actor": ident(2), "through": str(len(self.signals)), "open": [], "unread": [], "changes": [], "more": False}

    def directory(self, _):
        return {"items": [{"name": "test", "owner": ident(9)}], "total_count": 1}

    def request_ask(self, given):
        with self.lock:
            self.asked[given["id"]] = {"id": given["id"], "rev": "1", "state": "pending", "question": given["question"]}
        return {"id": given["id"], "state": "pending"}

    def request_list(self, given):
        with self.lock:
            items = [r for r in self.asked.values() if given.get("id") in (None, r["id"])]
        return {"items": items, "total_count": len(items)}

    def request_wait(self, given):
        since = int(given["since"])
        items = [{"seq": str(n), "ordinal": 0, "event_id": str(uuid.uuid4()), "kind": "handoff", "subject": f"request:{id}"}
                 for n, id in enumerate(self.signals, 1) if n > since]
        return {"items": items, "cursor": str(len(self.signals)), "more": False}

    def session_beat(self, given):
        with self.lock:
            self.receipts += given.get("receipts") or []
        return {"id": given["session_id"]}

    def stream(self, call):
        call.send_response(200)
        call.send_header("Content-Type", "text/event-stream")
        call.send_header("Connection", "close")
        call.end_headers()
        self.online += 1
        told = len(self.signals)
        with contextlib.suppress(OSError):
            while True:
                with self.news:
                    self.news.wait_for(lambda: len(self.signals) > told, 10)
                    told = len(self.signals)
                call.wfile.write(f'event: change\nid: {told}\ndata: {{"through":"{told}","epoch":"1"}}\n\n'.encode())
                call.wfile.flush()

    def answer(self, *ids):
        """The owner says yes."""
        with self.lock:
            for id in ids:
                self.asked[id].update(state="answered", rev="2", outcome={"text": f"Yes to {id[:8]}"})
        with self.news:
            self.signals += ids
            self.news.notify_all()

    def told(self, id):
        return [r for r in self.receipts if r["request"] == id]


# ---- The person's computer ----
class Window:
    def __init__(self, name, command, **more):
        self.file = OUT / f"{CLIENT}-{name}.screen"
        self.screen = open(self.file, "w", encoding="utf8", errors="replace")
        self.pty = PtyProcess.spawn(command, cwd=str(WORK), env={**ENV, **more}, dimensions=(50, 140))
        self.over = False
        threading.Thread(target=self.pump, daemon=True).start()

    def pump(self):
        while not self.over:
            try:
                got = self.pty.read(65536)
            except (EOFError, OSError):
                return
            self.screen.write(got)
            self.screen.flush()
            if "\x1b[6n" in got:
                self.pty.write("\x1b[1;1R")

    def say(self, text):
        self.pty.write(text)
        time.sleep(1.5)
        self.pty.write("\r")

    def close(self):
        """As the cross of the window does it: the console goes away."""
        self.over = True
        with contextlib.suppress(Exception):
            self.pty.close(force=False)
        time.sleep(4)


def exe(package):
    """The program itself, for the window of the person. Zack has to find it with the PATH."""
    found = (TOOLS / "node_modules").glob(f"{package}/**/{CLIENT}.exe")
    return str(max(found, key=lambda p: p.stat().st_size))


def run(*command, seconds=60):
    done = subprocess.run(command, env=ENV, cwd=WORK, stdin=subprocess.DEVNULL, capture_output=True, text=True, encoding="utf8",
                          errors="replace", timeout=seconds, creationflags=NO_WINDOW)
    with open(OUT / f"{CLIENT}-commands.log", "a", encoding="utf8") as out:
        out.write(f"$ {command}\n{done.returncode}\n{done.stdout}{done.stderr}\n")
    return done


def helpers():
    """The helpers of this person that look after themselves: process and the name of what started it, if that still runs."""
    look = ("$all = Get-CimInstance Win32_Process; $all | Where-Object { $_.Name -eq 'zack.exe' "
            "-and $_.CommandLine -like '*--keep*' -and $_.CommandLine -notlike '*--apart*' "
            f"-and $_.CommandLine -like '*{HOME.name}*' }} | ForEach-Object {{ $up = $_.ParentProcessId; "
            "\"$($_.ProcessId) $(($all | Where-Object ProcessId -eq $up).Name)\" }")
    lines = run("powershell", "-NoProfile", "-Command", look).stdout.splitlines()
    return sorted((int(pid), name) for pid, _, name in (line.partition(" ") for line in lines if line.strip()))


def end_helpers():
    for pid, _ in helpers():
        run("taskkill", "/T", "/F", "/PID", str(pid))
    until("the end of the helper", lambda: not helpers())


def log():
    path = OUT / f"model-{CLIENT}.jsonl"
    return [json.loads(l) for l in path.read_text().splitlines() if l.endswith("}")] if path.exists() else []


def history():
    """OpenCode tells a model nothing about its session, so this reads what it wrote down itself: by session, in order."""
    file = next(HOME.rglob("opencode*.db"), None)
    if not file:
        return []
    with contextlib.closing(sqlite3.connect(f"{file.as_uri()}?mode=rw", uri=True, timeout=10)) as base:
        found = base.execute("""SELECT session_id, seq, -1, type, data FROM session_message WHERE type != 'assistant' UNION ALL
            SELECT m.session_id, m.seq, p.ordinal, p.type, p.data FROM session_part p JOIN session_message m ON m.id = p.message_id
            ORDER BY 1, 2, 3""").fetchall()
    lines = []
    for session, _, _, kind, data in found:
        said = str(json.loads(data).get("text", "")) if kind in ("user", "synthetic") else ""
        lines.append({"session": session, "said": said, "wake": said.startswith("Zack: "), "heard": data if kind == "tool" else None})
    return lines


def seen():
    """What the sessions were told and what their tools said. A client also asks a model for a title and the like."""
    if CLIENT == "opencode":
        return history()
    return [l for l in log() if not l["wake"] or (l["call"] or {}).get("op") == "request.list"]


def question(id):
    return {"id": id, "to": ident(9), "question": "Publish the price page?", "options": ["Yes", "No"],
            "deadline": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 7200))}


def words():
    """What makes the model ask the owner."""
    id = str(uuid.uuid4())
    call = {"op": "request.ask", "idempotency_key": f"ask-{id}", "input": question(id)}
    return id, "DO " + json.dumps({"name": "zack_write", "arguments": call})


def asked(id, window=None):
    """The session that asked. A client that still loads can keep the words in its line, so Return is pressed once more."""
    try:
        until("the question", lambda: id in server.asked, 20)
    except Wrong:
        if not window:
            raise
        window.pty.write("\r")
        until("the question", lambda: id in server.asked, 60)
    holds = (lambda l: id in l["said"]) if CLIENT == "opencode" else (lambda l: id in json.dumps(l["call"]))
    until("the turn", lambda: any(map(holds, seen())))
    time.sleep(3)
    sessions = {l["session"] for l in seen() if holds(l)}
    if len(sessions) != 1 or None in sessions:
        raise Wrong(f"one session should have asked: {sessions}")
    return sessions.pop()


def once(id, *states, session, since=None):
    """Exactly one turn, in the session that asked, which reads the answer there, and the card says how it got there.
    `since`: any wake-up after that time, because a text for many names none of them."""
    wakes = lambda: [l for l in seen() if l["wake"] and (id in l["said"] if since is None else l["at"] >= since)]
    first = until("the wake-up", wakes, 90)[0]
    if first["session"] != session:
        raise Wrong(f"session {first['session']} was woken, and {session} had asked")
    until("the answer in the session", lambda: heard(id, session, first))
    card = until("the word on the card", lambda: [r["state"] for r in server.told(id) if r["state"] != "working"])
    time.sleep(6)
    count = len(wakes())
    if count != 1:
        raise Wrong(f"{count} turns for one answer")
    if len(card) != 1 or card[0] not in states:
        raise Wrong(f"the card says {card}, expected one of {states}")
    return card[0]


def heard(id, session, wake):
    """Whether a tool told this session the answer after the wake-up."""
    lines = seen()
    return any(l["session"] == session and f"Yes to {id[:8]}" in (l["heard"] or "") for l in lines[lines.index(wake):])


def start():
    global server, listener, ENV, MODEL
    for folder in (WORK, HOME / "AppData/Roaming", HOME / "AppData/Local/Temp"):
        folder.mkdir(parents=True, exist_ok=True)
    drop = re.compile(r"GITHUB_|ACTIONS_|RUNNER_|CLAUDE|CODEX|OPENCODE|ANTHROPIC|OPENAI|ZACK|HOME$|CI$|T3|XDG_", re.I)
    ENV = {k: v for k, v in os.environ.items() if not drop.match(k)}
    local = HOME / "AppData/Local"
    # The shims of npm, as a person has them.
    paths = [str(TOOLS / "node_modules/.bin"), str(ZACK.parent), os.environ["PATH"]]
    ENV.update({"USERPROFILE": str(HOME), "APPDATA": str(HOME / "AppData/Roaming"), "LOCALAPPDATA": str(local),
                "TEMP": str(local / "Temp"), "TMP": str(local / "Temp"), "HOMEDRIVE": HOME.drive, "HOMEPATH": str(HOME)[2:],
                "PATH": os.pathsep.join(paths), **OFFLINE})
    port = OUT / f"model-{CLIENT}.port"
    subprocess.Popen([sys.executable, "-I", str(HERE / "model.py"), str(OUT / f"model-{CLIENT}.jsonl"), str(port)])
    MODEL = "http://127.0.0.1:" + until("the model", lambda: port.read_text().strip())
    server = Server()
    {"claude": claude_files, "codex": codex_files, "opencode": opencode_files}[CLIENT]()
    done = run(str(ZACK), "connect", "--store", "file", "--url", server.origin, "--label", "test", "--no-daemon")
    print(done.stdout + done.stderr, flush=True)
    if done.returncode:
        raise Wrong(f"zack connect ended with {done.returncode}")
    if CLIENT == "codex":
        file = HOME / ".codex/config.toml"
        text = file.read_text(encoding="utf8")
        if "[mcp_servers.zack]\n" not in text.replace("\r", ""):
            raise Wrong(f"zack connect did not write into Codex's file:\n{text}")
        # A person would say so in the window. The rest is for the folders that were moved, only here: Codex does not tell its
        # tools of its own, and a helper that Windows starts knows the real ones.
        root = HOME / "AppData/Roaming/zack"
        more = f"[mcp_servers.zack]\ndefault_tools_approval_mode = 'approve'\nenv_vars = ['CODEX_HOME']\nenv = {{ ZACK_HOME = '{root}' }}\n"
        file.write_text(re.sub(r"\[mcp_servers\.zack\]\r?\n", lambda _: more, text), encoding="utf8")
    out = open(OUT / f"{CLIENT}-listener.log", "w")
    listener = subprocess.Popen([str(ZACK), "daemon", "--foreground"], env=ENV, cwd=HOME, stdin=subprocess.DEVNULL, stdout=out,
                                stderr=out, creationflags=NO_WINDOW | OWN_GROUP)
    until("the listener", lambda: server.online, 30)


FAILED = []


def case(work):
    began = time.monotonic()
    try:
        said = work()
        print(f"pass  {CLIENT} {work.__name__}  {said or ''}  {time.monotonic() - began:.0f} s", flush=True)
    except Skipped as e:
        print(f"skip  {CLIENT} {work.__name__}  {e}", flush=True)
    except Exception as e:
        FAILED.append(work.__name__)
        print(f"FAIL  {CLIENT} {work.__name__}  {e if isinstance(e, Wrong) else repr(e)}", flush=True)


# ---- Claude Code ----
def claude_files():
    (HOME / ".claude").mkdir(exist_ok=True)
    known = {"hasTrustDialogAccepted": True, "hasCompletedProjectOnboarding": True}
    (HOME / ".claude.json").write_text(json.dumps({
        "hasCompletedOnboarding": True, "theme": "dark", "projects": {str(WORK): known, WORK.as_posix(): known},
        "customApiKeyResponses": {"approved": [KEY[-20:]], "rejected": []}}))
    (HOME / ".claude/settings.json").write_text(json.dumps({
        "permissions": {"allow": ["mcp__zack", "Bash", "PowerShell"], "defaultMode": "default"},
        "env": {"ANTHROPIC_BASE_URL": MODEL, "ENABLE_TOOL_SEARCH": "false", "ANTHROPIC_API_KEY": KEY, "DISABLE_AUTOUPDATER": "1",
                "DISABLE_TELEMETRY": "1", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", **OFFLINE}}))


def claude():
    program = exe("@anthropic-ai")

    def window(name, *args, **more):
        opened = Window(name, [program, *args], **more)
        # It takes words before its tools are there.
        time.sleep(12)
        return opened

    first = window("open", "--disallowedTools", "WebFetch")
    state = {}

    @case
    def open_window():
        id, text = words()
        first.say(text)
        state["session"] = asked(id, first)
        server.answer(id)
        return once(id, "delivered", session=state["session"])

    @case
    def from_its_shell():
        """`zack` in Git Bash, with some shells between it and Claude Code."""
        id = str(uuid.uuid4())
        given = json.dumps(question(id))
        line = f"zack request ask --json '{given}'"
        first.say("DO " + json.dumps({"name": "Bash", "arguments": {"command": line, "description": "Ask"}}))
        asked(id, first)
        server.answer(id)
        return once(id, "delivered", session=state["session"])

    @case
    def closed_window():
        """It goes on with the limits that it had."""
        id, text = words()
        first.say(text)
        asked(id, first)
        first.close()
        before = len(log())
        server.answer(id)
        said = once(id, "resumed", session=state["session"])
        if any("WebFetch" in l["tools"] for l in log()[before:]):
            raise Wrong("a tool that was off is there again")
        return said

    @case
    def opened_again():
        """A person has it open again before the answer comes. Nothing is started beside it."""
        id, text = words()
        second = window("second", "--resume", state["session"])
        second.say(text)
        asked(id, second)
        second.close()
        third = window("third", "--resume", state["session"])
        state["third"] = third
        server.answer(id)
        return once(id, "delivered", session=state["session"])

    @case
    def many_answers():
        """The text for many has quotes in it, and they go through the shim of npm."""
        ids = []
        for _ in range(6):
            id, text = words()
            state["third"].say(text)
            asked(id, state["third"])
            ids.append(id)
        state["third"].close()
        before = time.time()
        server.answer(*ids)
        said = once(ids[0], "resumed", session=state["session"], since=before)
        wake = next(l for l in seen() if l["wake"] and l["at"] >= before)
        for id in ids:
            until("all answers", lambda: heard(id, state["session"], wake))
        return said

    @case
    def unknown_start():
        """Somebody set something at the start that Zack does not know. That is a card and no start."""
        id, text = words()
        strange = window("strange", CLAUDE_CODE_OF_TOMORROW="1")
        strange.say(text)
        session = asked(id, strange)
        strange.close()
        before = len(log())
        server.answer(id)
        card = until("the card", lambda: server.told(id))
        time.sleep(10)
        if [l for l in log()[before:] if l["session"] == session] or [r["state"] for r in server.told(id)] != ["open_session"]:
            raise Wrong(f"it was started, or the card says {card}")
        return f"open_session, {card[0].get('why')}"


# ---- Codex ----
def codex_files():
    (HOME / ".codex").mkdir(exist_ok=True)
    # It asks Windows for the folder of the person and does not look at USERPROFILE.
    ENV["CODEX_HOME"] = str(HOME / ".codex")
    (HOME / ".codex/config.toml").write_text(f'''model = "gpt-5.5"
model_provider = "mock"
approval_policy = "never"
sandbox_mode = "danger-full-access"
[model_providers.mock]
name = "mock"
base_url = "{MODEL}/v1"
wire_api = "responses"
[projects.'{WORK}']
trust_level = "trusted"
[tui]
screen_reader_detection_done = true
[notice.model_migrations]
"gpt-5.5" = "gpt-6-sol"
''', encoding="utf8")


def codex():
    program = exe("@openai")
    state = {}

    def server_runs():
        return run(program, "app-server", "daemon", "version").returncode == 0

    @case
    def open_window():
        id, text = words()
        state["window"] = Window("open", [program, text])
        state["session"] = asked(id, state["window"])
        print(f"      shared server: {server_runs()}", flush=True)
        server.answer(id)
        return once(id, "delivered", session=state["session"])

    @case
    def closed_window():
        id, text = words()
        state["window"].say(text)
        asked(id, state["window"])
        state["window"].close()
        runs = server_runs()
        print(f"      shared server: {runs}", flush=True)
        server.answer(id)
        return once(id, "delivered" if runs else "resumed", session=state["session"])

    @case
    def closed_without_server():
        id, text = words()
        window = Window("second", [program, "resume", state["session"], text])
        asked(id, window)
        window.close()
        run(program, "app-server", "daemon", "stop", seconds=90)
        server.answer(id)
        return once(id, "resumed", session=state["session"])

    @case
    def with_its_server():
        """Codex's own background server, as on the desktop of a person: open and closed. Codex refuses to start it below
        a test runner, which ends all that it started. So Windows starts it, as it starts a program from its menu."""
        if ctypes.windll.shell32.IsUserAnAdmin():
            raise Skipped("Codex has no such server for an administrator")
        file = OUT / "codex-server.cmd"
        names = ("CODEX_HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "PATH", *OFFLINE)
        file.write_text("@chcp 65001 >nul\n" + "".join(f'@set "{n}={ENV[n]}"\n' for n in names)
                        + f'@"{program}" app-server daemon start > "{OUT / "codex-server.log"}" 2>&1\n', encoding="utf8")
        run("powershell", "-NoProfile", "-Command",
            f"Invoke-CimMethod Win32_Process Create -Arguments @{{CommandLine='cmd.exe /c {file}'}}")
        until("Codex's server", server_runs)
        id, text = words()
        window = Window("third", [program, "resume", state["session"], text])
        asked(id, window)
        server.answer(id)
        once(id, "delivered", session=state["session"])
        id, text = words()
        window.say(text)
        asked(id, window)
        window.close()
        if not server_runs():
            raise Wrong("the server ended with the window")
        server.answer(id)
        said = once(id, "delivered", session=state["session"])
        run(program, "app-server", "daemon", "stop", seconds=90)
        return said

    @case
    def helper_from_inside():
        """The helper is gone, and the next question starts it from inside Codex. Codex ends all that it started when its
        window closes. The helper has to stay, or nobody brings the answer."""
        listener.kill()
        listener.wait()
        done = run(str(ZACK), "daemon", "--install-service")
        if done.returncode:
            raise Wrong(f"the helper is not set up: {done.stderr}")
        until("the helper that was set up", helpers)
        end_helpers()
        id, text = words()
        window = Window("fourth", [program, "resume", state["session"], text])
        asked(id, window)
        before = until("the helper from inside Codex", helpers)
        window.close()
        run(program, "app-server", "daemon", "stop", seconds=90)
        after = helpers()
        print(f"      helper and who started it: {before}, after Codex: {after}", flush=True)
        if [pid for pid, _ in before] != [pid for pid, _ in after]:
            raise Wrong("the helper ended with Codex")
        server.answer(id)
        said = once(id, "resumed", session=state["session"])
        end_helpers()
        return said


# ---- OpenCode ----
def opencode_files():
    folder = HOME / ".config/opencode"
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "opencode.json").write_text(json.dumps({
        "$schema": "https://opencode.ai/config.json", "model": "fixture/local", "permission": "allow",
        "provider": {"fixture": {"npm": "@ai-sdk/anthropic", "name": "fixture", "options": {"baseURL": f"{MODEL}/v1", "apiKey": "local"},
                                 "models": {"local": {"name": "local"}}}}}))


def opencode():
    program = exe("@opencode")
    state = {}

    def asks(window):
        """The window asks, and then there is another session in the same folder that is newer."""
        id, text = words()
        window.say(text)
        session = asked(id, window)
        if state.setdefault("session", session) != session:
            raise Wrong(f"the window shows {session} and not {state['session']}")
        before = {l["session"] for l in history()}
        run(program, "run", "Hello", seconds=90)
        until("another session", lambda: {l["session"] for l in history()} - before)
        return id

    @case
    def open_window():
        state["window"] = Window("open", [program])
        time.sleep(15)
        id = asks(state["window"])
        server.answer(id)
        return once(id, "delivered", session=state["session"])

    @case
    def closed_window():
        """Its service still has the session."""
        id = asks(state["window"])
        state["window"].close()
        server.answer(id)
        return once(id, "delivered", session=state["session"])

    @case
    def closed_without_service():
        window = Window("second", [program, "--session", state["session"]])
        time.sleep(15)
        id = asks(window)
        window.close()
        run(program, "service", "stop")
        server.answer(id)
        said = once(id, "resumed", session=state["session"])
        if run(program, "service", "status").stdout.strip() != "stopped":
            raise Wrong("Zack started a background service that nobody asked for")
        return said


try:
    start()
    {"claude": claude, "codex": codex, "opencode": opencode}[CLIENT]()
except Exception as e:
    FAILED.append("start")
    print(f"FAIL  {CLIENT} start  {e if isinstance(e, Wrong) else repr(e)}", flush=True)
finally:
    with contextlib.suppress(Exception):
        listener.kill()
print(f"{CLIENT}: {'failed: ' + ', '.join(FAILED) if FAILED else 'all passed'}", flush=True)
sys.stdout.flush()
os._exit(1 if FAILED else 0)
